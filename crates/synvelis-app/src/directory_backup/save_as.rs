//! Explicit new-identity Save As. Project-bound state requires opt-in
//! migration and evidence for both the original and the independent fork.
//! Copy/revalidation workers never hold live App authority. Only the
//! existing owner-thread project switch may adopt a verified independent copy.

use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use rand::{RngCore, rngs::OsRng};

use serde::Deserialize;
use synvelis_project::{
    CounterIdGenerator, FrozenSaveInput, ProjectController, SnapshotEnvelope,
    controller::ProjectRevisionLease, store::raw_asset_roots::RawAssetMaintenanceLease,
};

use super::{
    DirectoryBundleStore, ErrorBody, Failure, FileErrorKind, FileProof, FollowMode, Inventory,
    PathBuf, Project, ProjectId, ProjectRevision, RECORDING_RETIREMENTS_SIDECAR, RecordingRegistry,
    RecordingRetirementLedger, Result, RootedDir, Roots, SavedState, SnapshotCancel,
    SnapshotResolver, SynvelisApp, Value, codes, destination, file_proof, fs, interrupted,
    inventory, json, open_backup_source,
    picture_profile::{ForkPictureKind, PictureProof},
    plan, relative, same_directory,
};

#[path = "save_as/plugin.rs"]
mod plugin;
#[path = "save_as/proof.rs"]
mod proof;
#[path = "save_as/publish.rs"]
mod publish;
#[path = "save_as/roots.rs"]
mod roots;
use proof::BundleProof;
use publish::Draft;
use roots::{ForkPlan, Migration};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Begin {
    project_id: String,
    expected_revision: u64,
    owner_epoch: u64,
    expected_saved_revision: u64,
    expected_head: String,
    new_project_id: Option<ProjectId>,
    #[serde(default)]
    migrate_identity: bool,
    destination: PathBuf,
}

struct ForkInput {
    source: RootedDir,
    source_path: PathBuf,
    destination: PathBuf,
    saved: SavedState,
    live: FrozenSaveInput,
    new_id: ProjectId,
    migration: Option<Migration>,
    owner: ProjectRevisionLease,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JobId {
    job: u64,
}

#[derive(Default)]
pub(crate) struct DirectorySaveAs {
    next: u64,
    active: Option<Job>,
}

impl DirectorySaveAs {
    pub(crate) fn retire_current_owner(&mut self) {
        if let Some(job) = &mut self.active
            && !matches!(&job.phase, Phase::Terminal(_))
        {
            job.cancel.cancel();
            job.phase = Phase::Terminal(json!({
                "state":"not-switched", "reason":"source-retired", "switched":false,
            }));
        }
    }
}

impl Drop for DirectorySaveAs {
    fn drop(&mut self) {
        if let Some(job) = &self.active {
            job.cancel.cancel();
        }
    }
}

struct Job {
    id: u64,
    source: String,
    project: ProjectId,
    revision: ProjectRevision,
    watermark: u128,
    owner_epoch: u64,
    saved: SavedState,
    lease: ProjectRevisionLease,
    cancel: SnapshotCancel,
    phase: Phase,
}

type Worker<T> = Receiver<Result<T>>;

enum Phase {
    Copying(Worker<Box<PreparedFork>>),
    Verified(Box<PreparedFork>),
    Rechecking(Worker<Adoption>),
    Terminal(Value),
}

struct PreparedFork {
    source: BundleProof,
    destination: BundleProof,
    picture_kind: Option<ForkPictureKind>,
    project: Project,
    retirements: RecordingRetirementLedger,
    saved: SavedState,
    receipt: Value,
}

impl PreparedFork {
    fn verify_destination(&mut self, cancelled: &dyn Fn() -> bool) -> Result<()> {
        self.destination.verify(cancelled)?;
        let store = DirectoryBundleStore::open_existing(&self.destination.path)
            .map_err(|_| Failure::new("reopen-failed"))?;
        let mut controller = ProjectController::new(
            Project::new(self.project.project_id, "fork readback"),
            Box::new(CounterIdGenerator::new(1)),
        );
        controller
            .load(&store)
            .map_err(|_| Failure::new("reopen-failed"))?;
        self.verify_loaded_candidate(&controller)?;
        if controller.live().variant_sets.is_empty() {
            let readback = plan(
                &self.destination.root,
                self.project.project_id,
                &self.saved,
                None,
                cancelled,
            )?;
            if let Some(state) = &readback.plugin_state {
                state.reopen(&store)?;
            }
        } else {
            roots::verify_reopened_branches(&self.destination, controller.live(), cancelled)?;
        }
        if let Some(kind) = self.picture_kind
            && controller.live().picture.is_some()
        {
            let mut picture = PictureProof::default();
            picture.verify(&self.destination.root, controller.live(), cancelled)?;
            if picture.fork_kind() != Some(kind) {
                return Err(Failure::new("unsupported-project-profile"));
            }
        }
        Ok(())
    }

    fn reopen_in_fresh_app(&mut self, cancelled: &dyn Fn() -> bool) -> Result<()> {
        interrupted(cancelled)?;
        let path = self
            .destination
            .path
            .to_str()
            .ok_or(Failure::new("invalid-destination"))?;
        let mut app = SynvelisApp::new_with_local_bundle_imports(
            ruviform_ui::BackendReport::unavailable("save-as", "headless project verification"),
        );
        app.project_open(path)
            .map_err(|_| Failure::new("app-reopen-failed"))?;
        self.verify_loaded_candidate(app.workspace().session().controller())?;
        // A regular App open materializes the new owner's VCS view from HEAD.
        let snapshot = format!("snapshots/{}", self.saved.head);
        let proof = self
            .destination
            .files
            .get(&snapshot)
            .ok_or(Failure::new("missing-saved-snapshot"))?
            .clone();
        self.destination.expect("main.json".into(), proof);
        self.verify_destination(cancelled)
    }

    fn recheck_before_switch(
        mut self: Box<Self>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Adoption> {
        let store = DirectoryBundleStore::open_existing(&self.source.path)
            .map_err(|_| Failure::new("source-unavailable"))?;
        let lease = store
            .try_acquire_raw_asset_maintenance_lease()
            .map_err(|_| Failure::new("source-busy"))?
            .ok_or(Failure::new("source-busy"))?;
        self.source.verify(cancelled)?;
        self.verify_destination(cancelled)?;
        self.source.verify(cancelled)?;
        if !lease.still_ours() {
            return Err(Failure::new("source-basis-changed"));
        }
        Ok(Adoption {
            prepared: self,
            lease,
        })
    }

    fn verify_loaded_candidate(&self, controller: &ProjectController) -> Result<()> {
        if !same_directory(&self.destination.root, &self.destination.path)?
            || controller.live() != &self.project
            || controller.saved() != Some(&self.saved)
            || controller.live_revision() != self.saved.revision
            || controller.peek_raw_id() != self.project.id_watermark
            || confirmed_retirements(controller)? != &self.retirements
            || controller.history_states().next().is_some()
        {
            return Err(Failure::new("destination-changed"));
        }
        check_bound_roots(&self.destination.root, &self.destination.entries)
    }
}

// Keep the source writer lease across the worker-to-owner handoff. A
// verified copy waiting for the user's decision holds no filesystem lock.
struct Adoption {
    prepared: Box<PreparedFork>,
    lease: RawAssetMaintenanceLease,
}

impl Adoption {
    fn verify_switch_basis(&self) -> Result<()> {
        if !self.lease.still_ours() {
            return Err(Failure::new("source-basis-changed"));
        }
        self.prepared.source.check_stamps()?;
        self.prepared.destination.check_stamps()
    }

    fn switch(self, app: &mut SynvelisApp) -> Result<Value> {
        self.verify_switch_basis()?;
        let path = self
            .prepared
            .destination
            .path
            .to_str()
            .ok_or(Failure::new("invalid-destination"))?;
        let project = app
            .project_open_inner_with_authority(
                path,
                crate::composition::ProjectEngineReattachOperation::Open,
                |candidate| {
                    self.prepared
                        .verify_loaded_candidate(candidate)
                        .and_then(|()| self.verify_switch_basis())
                        .map_err(|error| crate::AppError::store(error.reason))
                },
            )
            .map_err(|_| Failure::new("reopen-failed"))?;
        Ok(
            json!({"state":"switched","switched":true,"project":project,"receipt":self.prepared.receipt}),
        )
    }
}

fn check_without_migration(controller: &ProjectController) -> Result<()> {
    if controller.has_recording_retirement_authority()
        || controller.live().recording != RecordingRegistry::default()
    {
        return Err(Failure::new("unsupported-retirement-profile"));
    }
    Roots::default().add_for_save_as(controller.live())
}

fn confirmed_retirements(controller: &ProjectController) -> Result<&RecordingRetirementLedger> {
    controller
        .resolved_recording_retirements()
        .map_err(|_| Failure::new("unconfirmed-retirement-ledger"))
}

fn require_absent_root(root: &RootedDir, name: &str, reason: &'static str) -> Result<()> {
    match root.metadata(&relative(name)?, FollowMode::NoFollow) {
        Err(error) if error.kind() == FileErrorKind::NotFound => Ok(()),
        _ => Err(Failure::new(reason)),
    }
}

fn check_bound_roots(root: &RootedDir, expected: &Inventory) -> Result<()> {
    for (name, reason) in [
        (
            RECORDING_RETIREMENTS_SIDECAR,
            "unsupported-retirement-profile",
        ),
        ("plugin-state", "unsupported-opaque-profile"),
        ("branch-content", "unsupported-branch-profile"),
    ] {
        if !expected.contains_key(name) {
            require_absent_root(root, name, reason)?;
        }
    }
    Ok(())
}

fn prepare_fork(input: ForkInput, cancelled: &dyn Fn() -> bool) -> Result<Box<PreparedFork>> {
    let ForkInput {
        source,
        source_path,
        destination: target_path,
        saved: expected_saved,
        live,
        new_id,
        migration,
        owner: owner_lease,
    } = input;
    interrupted(cancelled)?;
    if !owner_lease.is_live() {
        return Err(Failure::new("stale-source-or-identity"));
    }
    if !same_directory(&source, &source_path)? {
        return Err(Failure::new("source-changed"));
    }
    let destination_path = destination(&source, &target_path)?;
    let frozen = live
        .prepare()
        .map_err(|_| Failure::new("invalid-live-capture"))?;
    let envelope: SnapshotEnvelope =
        serde_json::from_slice(frozen.bytes()).map_err(|_| Failure::new("invalid-live-capture"))?;
    let source_id = frozen.project_id();
    let resolver = SnapshotResolver::new();
    let fixed = resolver
        .capture_project(
            &envelope.project,
            frozen.revision(),
            &SnapshotCancel::new(),
            None,
        )
        .map_err(|_| Failure::new("invalid-live-capture"))?;
    if fixed.identity.digest != frozen.digest() || fixed.identity.project_id != source_id {
        return Err(Failure::new("foreign-live-capture"));
    }
    let source_store = DirectoryBundleStore::open_existing(source.canonical_root())
        .map_err(|_| Failure::new("source-unavailable"))?;
    let lease = source_store
        .try_acquire_raw_asset_maintenance_lease()
        .map_err(|_| Failure::new("source-busy"))?
        .ok_or(Failure::new("source-busy"))?;
    let plan = ForkPlan::inspect(
        &source,
        &expected_saved,
        &fixed,
        migration.as_ref(),
        cancelled,
    )?;
    let mut source = BundleProof::capture(source, source_path, &plan.source, cancelled)?;
    interrupted(cancelled)?;
    if !owner_lease.is_live() || !lease.still_ours() || !same_directory(&source.root, &source.path)?
    {
        return Err(Failure::new("stale-source"));
    }
    fs::create_dir(&destination_path)
        .map_err(|_| Failure::new("destination-reservation-failed"))?;

    let result = (|| {
        let mut target = BundleProof::destination(destination_path)?;
        let draft = Draft::materialize(&source.root, &mut target, &fixed, new_id, plan, cancelled)?;
        target.verify(cancelled)?;
        source.verify(cancelled)?;
        if !lease.still_ours() || !owner_lease.is_live() {
            return Err(Failure::new("source-basis-changed"));
        }
        target.check_stamps()?;
        let mut prepared = draft.publish(source, target, &fixed, cancelled)?;
        prepared.verify_destination(cancelled)?;
        prepared.reopen_in_fresh_app(cancelled)?;
        prepared.source.verify(cancelled)?;
        if !lease.still_ours() {
            return Err(Failure::new("source-basis-changed"));
        }
        Ok(prepared)
    })();
    result.map_err(|mut error: Failure| {
        error.destination_created = true;
        error
    })
}

fn start_worker<T: Send + 'static>(
    run: impl FnOnce() -> Result<T> + Send + 'static,
) -> std::result::Result<Worker<T>, ErrorBody> {
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("synvelis-directory-save-as".into())
        .spawn(move || {
            let _ = sender.send(run());
        })
        .map_err(|_| ErrorBody::new(codes::UNAVAILABLE, "cannot start Save As worker"))?;
    Ok(receiver)
}

fn invalid(message: &str) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, message)
}

fn issue_project_id() -> std::result::Result<ProjectId, ErrorBody> {
    let mut bytes = [0; 16];
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| ErrorBody::new(codes::UNAVAILABLE, "cannot issue a new Project ID"))?;
    Ok(ProjectId::new(u128::from_le_bytes(bytes)))
}

fn job_id(params: &Value) -> std::result::Result<u64, ErrorBody> {
    let job: JobId =
        serde_json::from_value(params.clone()).map_err(|_| invalid("expected Save As job"))?;
    Ok(job.job)
}

fn worker_failure(error: &Failure, adoption: bool) -> Phase {
    Phase::Terminal(json!({
        "state": if adoption { "not-switched" } else { "incomplete" },
        "reason": error.reason,
        "destination_created": adoption || error.destination_created,
        "switched": false,
    }))
}

impl SynvelisApp {
    fn save_as_owner_current(&self, job: &Job) -> bool {
        let session = self.workspace.session();
        let controller = session.controller();
        self.bundle_path.as_deref() == Some(job.source.as_str())
            && self
                .frozen_save_status(&json!({}))
                .ok()
                .and_then(|scope| scope["owner_epoch"].as_u64())
                == Some(job.owner_epoch)
            && controller.live().project_id == job.project
            && controller.live_revision() == job.revision
            && controller.snapshot_id_watermark() == job.watermark
            && controller.saved() == Some(&job.saved)
            && controller.owns_revision_lease(&job.lease)
            && !session.transport().playing
            && session.control().recording().is_none()
            && !self.recorder.active()
            && (controller.live().routing.processors.is_empty()
                || self.plugin_state_capture.is_none())
            && self.ensure_project_import_idle().is_ok()
    }

    pub(crate) fn begin_directory_save_as(
        &mut self,
        params: &Value,
    ) -> std::result::Result<Value, ErrorBody> {
        let input: Begin = serde_json::from_value(params.clone())
            .map_err(|_| invalid("invalid Save As request"))?;
        let session = self.workspace.session();
        let controller = session.controller();
        let project = controller.live().project_id;
        let revision = controller.live_revision();
        let Some(saved) = controller.saved().cloned() else {
            return Err(invalid("selected Saved bundle required"));
        };
        let owner_epoch = self.frozen_save_status(&json!({}))?["owner_epoch"]
            .as_u64()
            .ok_or_else(|| invalid("current source owner unavailable"))?;
        let new_id = input.new_project_id.map_or_else(issue_project_id, Ok)?;
        if input.project_id != project.to_tagged()
            || input.expected_revision != revision.0
            || input.owner_epoch != owner_epoch
            || input.expected_saved_revision != saved.revision.0
            || input.expected_head != saved.head
            || project == new_id
            || new_id.raw() == 0
            || !input.destination.is_absolute()
        {
            return Err(invalid(
                "stale source, invalid destination or repeated project identity",
            ));
        }
        if self
            .directory_save_as
            .active
            .as_ref()
            .is_some_and(|job| !matches!(&job.phase, Phase::Terminal(_)))
        {
            return Err(invalid("another Save As copy or adoption remains active"));
        }
        let migration = if input.migrate_identity {
            Some(Migration {
                retirements: confirmed_retirements(controller)
                    .map_err(Failure::wire)?
                    .clone(),
            })
        } else {
            check_without_migration(controller).map_err(Failure::wire)?;
            None
        };
        if !controller.live().routing.processors.is_empty() && self.plugin_state_capture.is_some() {
            return Err(Failure::new("unverified-runtime-plugin-state").wire());
        }
        if session.transport().playing
            || session.control().recording().is_some()
            || self.recorder.active()
            || self.ensure_project_import_idle().is_err()
        {
            return Err(invalid("stop recording/transport/import before Save As"));
        }
        let source = self
            .bundle_path
            .clone()
            .filter(|_| self.store.is_some())
            .ok_or_else(|| invalid("selected local bundle required"))?;
        let capture = controller
            .freeze_save(revision)
            .map_err(|_| invalid("live capture unavailable"))?;
        let lease = controller.revision_lease();
        let cancel = SnapshotCancel::new();
        let worker_cancel = cancel.clone();
        let worker_source = PathBuf::from(&source);
        let fork = ForkInput {
            source: open_backup_source(&worker_source).map_err(Failure::wire)?,
            source_path: worker_source,
            destination: input.destination,
            saved: saved.clone(),
            live: capture,
            new_id,
            migration,
            owner: lease.clone(),
        };
        let id = self
            .directory_save_as
            .next
            .checked_add(1)
            .ok_or_else(|| invalid("Save As job id exhausted"))?;
        let worker = start_worker(move || prepare_fork(fork, &|| worker_cancel.is_cancelled()))?;
        self.directory_save_as.next = id;
        self.directory_save_as.active = Some(Job {
            id,
            source,
            project,
            revision,
            watermark: controller.snapshot_id_watermark(),
            owner_epoch,
            saved,
            lease,
            cancel,
            phase: Phase::Copying(worker),
        });
        self.directory_save_as_status(&json!({"job":id}))
    }

    pub(crate) fn directory_save_as_status(
        &self,
        params: &Value,
    ) -> std::result::Result<Value, ErrorBody> {
        if params.as_object().is_some_and(serde_json::Map::is_empty) {
            let controller = self.workspace.session().controller();
            let scope = self.frozen_save_status(&json!({}))?;
            let requires_migration = check_without_migration(controller).is_err();
            return Ok(json!({
                "owner_epoch":scope["owner_epoch"],
                "project_id":controller.live().project_id.to_tagged(),
                "revision":controller.live_revision().0,
                "expected_head":controller.saved().map(|state| &state.head),
                "expected_saved_revision":controller.saved().map(|state| state.revision.0),
                "identity_migration_required": requires_migration,
                "candidate_available":self.store.is_some() && !requires_migration,
            }));
        }
        let id = job_id(params)?;
        let job = self
            .directory_save_as
            .active
            .as_ref()
            .filter(|job| job.id == id)
            .ok_or_else(|| invalid("unknown Save As job"))?;
        let mut state = match &job.phase {
            Phase::Copying(_) => json!({"state":"copying", "switched":false}),
            Phase::Verified(prepared) => {
                let mut data = prepared.receipt.clone();
                data["adoption_available"] = json!(self.save_as_owner_current(job));
                data
            }
            Phase::Rechecking(_) => json!({"state":"adopting", "switched":false}),
            Phase::Terminal(state) => state.clone(),
        };
        state["job"] = json!(id);
        state["cancel_requested"] = json!(job.cancel.is_cancelled());
        Ok(state)
    }

    pub(crate) fn keep_directory_save_as(
        &mut self,
        params: &Value,
    ) -> std::result::Result<Value, ErrorBody> {
        let id = job_id(params)?;
        let job = self
            .directory_save_as
            .active
            .as_mut()
            .filter(|job| job.id == id)
            .ok_or_else(|| invalid("unknown Save As job"))?;
        let Phase::Verified(prepared) = &job.phase else {
            return Err(invalid("Save As has no verified copy to keep"));
        };
        job.phase = Phase::Terminal(json!({
            "state":"kept-copy", "switched":false, "receipt":prepared.receipt,
        }));
        self.directory_save_as_status(params)
    }

    pub(crate) fn adopt_directory_save_as(
        &mut self,
        params: &Value,
    ) -> std::result::Result<Value, ErrorBody> {
        let id = job_id(params)?;
        let mut job = self
            .directory_save_as
            .active
            .take()
            .ok_or_else(|| invalid("unknown Save As job"))?;
        let result = (|| {
            if job.id != id || !self.save_as_owner_current(&job) {
                return Err(invalid(
                    "source Saved/Live owner changed; independent copy not switched",
                ));
            }
            if !matches!(&job.phase, Phase::Verified(_)) {
                return Err(invalid("Save As has no verified copy to adopt"));
            }
            let Phase::Verified(prepared) = std::mem::replace(
                &mut job.phase,
                Phase::Terminal(json!({
                    "state":"not-switched", "reason":"worker-unavailable", "switched":false,
                })),
            ) else {
                return Err(invalid("no verified copy"));
            };
            let cancel = job.cancel.clone();
            let worker =
                start_worker(move || prepared.recheck_before_switch(&|| cancel.is_cancelled()))?;
            job.phase = Phase::Rechecking(worker);
            Ok(())
        })();
        self.directory_save_as.active = Some(job);
        result?;
        self.directory_save_as_status(params)
    }

    pub(crate) fn cancel_directory_save_as(
        &mut self,
        params: &Value,
    ) -> std::result::Result<Value, ErrorBody> {
        let id = job_id(params)?;
        let job = self
            .directory_save_as
            .active
            .as_mut()
            .filter(|job| job.id == id)
            .ok_or_else(|| invalid("unknown Save As job"))?;
        job.cancel.cancel();
        if matches!(job.phase, Phase::Verified(_)) {
            job.phase = Phase::Terminal(json!({
                "state":"not-switched", "reason":"cancelled", "switched":false,
            }));
        }
        self.directory_save_as_status(params)
    }

    /// Nonblocking App owner cadence. Only a verified, explicitly requested
    /// adoption that still owns the exact source can switch the workspace.
    pub(crate) fn poll_directory_save_as_job(&mut self) {
        let Some(mut job) = self.directory_save_as.active.take() else {
            return;
        };
        let phase = std::mem::replace(
            &mut job.phase,
            Phase::Terminal(json!({
                "state":"not-switched", "reason":"worker-failed", "switched":false,
            })),
        );
        job.phase = match phase {
            Phase::Copying(worker) => match worker.try_recv() {
                Err(TryRecvError::Empty) => Phase::Copying(worker),
                Ok(Ok(prepared)) if !job.cancel.is_cancelled() => Phase::Verified(prepared),
                Ok(Err(error)) => worker_failure(&error, false),
                _ => Phase::Terminal(
                    json!({"state":"incomplete","reason":"cancelled-or-worker-failed","switched":false}),
                ),
            },
            Phase::Rechecking(worker) => match worker.try_recv() {
                Err(TryRecvError::Empty) => Phase::Rechecking(worker),
                Ok(Err(error)) => worker_failure(&error, true),
                Ok(Ok(adoption))
                    if !job.cancel.is_cancelled() && self.save_as_owner_current(&job) =>
                {
                    match adoption.switch(self) {
                        Ok(state) => Phase::Terminal(state),
                        Err(error) => worker_failure(&error, true),
                    }
                }
                _ => Phase::Terminal(
                    json!({"state":"not-switched","reason":"source-retired-or-cancelled","switched":false}),
                ),
            },
            other => other,
        };
        self.directory_save_as.active = Some(job);
    }
}

#[cfg(test)]
mod tests {
    use super::super::retirement_fixture::{RetiredFixture, SESSION, Temp};
    use super::*;
    #[test]
    fn save_as_final_owner_basis_refuses_late_raw_object_change() {
        use synvelis_project::{Asset, AssetId, Source, SourceId, SourceState};
        let root = Temp::new();
        let source_path = root.0.join("ordinary");
        let dest_path = root.0.join("fork");
        let raw = b"synthetic raw data, no song";
        let digest = FileProof::of(raw).sha256;
        let asset_id = AssetId::new(3);
        let source_id = SourceId::new(4);
        let id = ProjectId::new(1);
        let mut project = Project::new(id, "late object fixture");
        project.assets.insert(
            asset_id,
            Asset {
                id: asset_id,
                digest: digest.clone(),
            },
        );
        project.sources.insert(
            source_id,
            Source {
                id: source_id,
                asset_id,
                content_digest: digest.clone(),
                state: SourceState::Imported,
            },
        );
        project.id_watermark = 5;
        let mut owner = ProjectController::new(project, Box::new(CounterIdGenerator::new(5)));
        let mut store = DirectoryBundleStore::create(&source_path).unwrap();
        let saved = owner.save(&mut store).unwrap();
        let raw_name = format!(
            "media/blobs/sha256/{}",
            digest.strip_prefix("sha256:").unwrap()
        );
        let raw_source = source_path.join(&raw_name);
        fs::create_dir_all(raw_source.parent().unwrap()).unwrap();
        fs::write(&raw_source, raw).unwrap();
        let revision = owner.live_revision();
        let lease = owner.revision_lease();
        let prepared = prepare_fork(
            ForkInput {
                source: open_backup_source(&source_path).unwrap(),
                source_path: source_path.clone(),
                destination: dest_path.clone(),
                saved: saved.clone(),
                live: owner.freeze_save(revision).unwrap(),
                new_id: ProjectId::new(999),
                migration: None,
                owner: lease.clone(),
            },
            &|| false,
        )
        .unwrap();
        assert!(
            store
                .try_acquire_raw_asset_maintenance_lease()
                .unwrap()
                .is_some()
        );
        let ready = prepared.recheck_before_switch(&|| false).unwrap();
        assert!(
            store
                .try_acquire_raw_asset_maintenance_lease()
                .unwrap()
                .is_none()
        );
        let target = dest_path.join(raw_name);
        fs::rename(&target, root.0.join("old-object-held")).unwrap();
        fs::write(&target, vec![0x5a; raw.len()]).unwrap();
        let failure = ready.verify_switch_basis().unwrap_err();
        assert_eq!(failure.reason, "destination-content-changed");
        let lock = source_path.join("HEAD.lock");
        fs::write(&lock, b"token=another-writer\n").unwrap();
        assert_eq!(
            ready.verify_switch_basis().unwrap_err().reason,
            "source-basis-changed"
        );
        drop(ready);
        assert_eq!(fs::read(lock).unwrap(), b"token=another-writer\n");
        assert!(lease.is_live());
        assert_eq!(owner.live_revision(), revision);
        assert_eq!(owner.saved(), Some(&saved));
        assert_eq!(fs::read(raw_source).unwrap(), raw);
    }

    #[test]
    fn save_as_cancel_or_changed_ledger_after_migration_never_publishes_head() {
        use std::cell::Cell;
        for cancel in [true, false] {
            let root = Temp::new();
            let selected = RetiredFixture::new(&root.0, "old", ProjectId::new(1), 1);
            let other = RetiredFixture::new(&root.0, "other", selected.id, 4);
            let target = root.0.join("new-id");
            let original = selected.owner.live().clone();
            let request = ForkInput {
                source: open_backup_source(&selected.source).unwrap(),
                source_path: selected.source.clone(),
                destination: target.clone(),
                saved: selected.saved.clone(),
                live: selected
                    .owner
                    .freeze_save(selected.owner.live_revision())
                    .unwrap(),
                new_id: ProjectId::new(2),
                migration: Some(Migration {
                    retirements: selected
                        .owner
                        .resolved_recording_retirements()
                        .unwrap()
                        .clone(),
                }),
                owner: selected.owner.revision_lease(),
            };
            let fired = Cell::new(false);
            let attempt = prepare_fork(request, &|| {
                if target.join(RECORDING_RETIREMENTS_SIDECAR).is_file() && !fired.replace(true) {
                    if cancel {
                        return true;
                    }
                    fs::write(
                        selected.source.join(RECORDING_RETIREMENTS_SIDECAR),
                        &other.ledger_bytes,
                    )
                    .unwrap();
                }
                false
            });
            let Err(failure) = attempt else {
                panic!("unexpected publication");
            };
            assert!(fired.get());
            assert_eq!(
                failure.reason,
                if cancel {
                    "cancelled"
                } else {
                    "source-basis-changed"
                }
            );
            assert!(failure.destination_created);
            assert!(!target.join("HEAD").exists());
            assert_eq!(selected.owner.live(), &original);
            assert_eq!(selected.owner.saved(), Some(&selected.saved));
            assert_eq!(
                fs::read(selected.source.join("HEAD")).unwrap(),
                selected.head_bytes
            );
            if cancel {
                selected.assert_original_bytes();
            } else {
                assert_eq!(
                    fs::read(selected.source.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap(),
                    other.ledger_bytes
                );
            }
        }
    }

    #[test]
    fn save_as_retired_closed_project_refuses_without_transferring_old_owner() {
        let root = Temp::new();
        let selected = RetiredFixture::new(&root.0, "old", ProjectId::new(1), 1);
        let mut app = SynvelisApp::new(ruviform_ui::BackendReport::available(
            "retired-save-as",
            "test".into(),
        ));
        app.project_open(selected.source.to_str().unwrap()).unwrap();
        assert!(
            app.workspace
                .session()
                .controller()
                .recording_reservation_retired(SESSION, selected.retired.content_hash())
        );
        let before = app.project_info();
        let scope = app.directory_save_as_status(&json!({})).unwrap();
        let destination = root.0.join("foreign-fork");
        let error = app
            .begin_directory_save_as(&json!({
                "project_id":before["project_id"],
                "expected_revision":before["revision"],
                "owner_epoch":scope["owner_epoch"],
                "expected_head":scope["expected_head"],
                "expected_saved_revision":scope["expected_saved_revision"],
                "new_project_id":ProjectId::new(999).to_tagged(),
                "destination":destination,
            }))
            .unwrap_err();
        assert_eq!(error.message, "unsupported-retirement-profile");
        assert!(!destination.exists());
        assert_eq!(app.project_info(), before);
        selected.assert_original_bytes();
    }
}

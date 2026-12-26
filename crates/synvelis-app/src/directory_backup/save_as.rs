//! Explicit new-identity Save As for ordinary media, verified native SMF
//! originals, and independently qualified exclusive picture profiles,
//! without recording retirement or other project-bound opaque roots.
//! Copy/revalidation workers never hold live App authority. Only the
//! existing owner-thread project switch may adopt a verified independent copy.

use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::SystemTime,
};

use ruviform_io_file::rooted::NodeId;

use serde::Deserialize;
use synvelis_project::{
    CounterIdGenerator, FrozenSaveInput, ProjectController, SnapshotEnvelope,
    controller::ProjectRevisionLease,
};

use super::{
    BTreeMap, DirectoryBundleStore, ErrorBody, Failure, FileErrorKind, FileProof, FollowMode,
    Inventory, NodeKind, Path, PathBuf, Project, ProjectId, ProjectRevision,
    RECORDING_RETIREMENTS_SIDECAR, RecordingRegistry, Result, RootedDir, Roots, SavedState,
    SnapshotCancel, SnapshotResolver, SynvelisApp, Value, check_proof, codes, copy_file,
    destination, ensure_destination_parent, file_proof, fs, interrupted, inventory, json,
    open_backup_source,
    picture_profile::{ForkPictureKind, PictureProof},
    plan, relative, rooted, same_directory,
};

#[path = "save_as/picture_source.rs"]
mod picture_source;
use picture_source::PictureSourceProof;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Begin {
    project_id: String,
    expected_revision: u64,
    owner_epoch: u64,
    expected_saved_revision: u64,
    expected_head: String,
    new_project_id: String,
    destination: PathBuf,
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
    owner_epoch: u64,
    saved: SavedState,
    lease: ProjectRevisionLease,
    cancel: SnapshotCancel,
    phase: Phase,
}

type Worker = Receiver<Result<Box<PreparedFork>>>;

enum Phase {
    Copying(Worker),
    Verified(Box<PreparedFork>),
    Rechecking(Worker),
    Terminal(Value),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    identity: NodeId,
    bytes: u64,
    modified: SystemTime,
}

fn stamp(root: &RootedDir, name: &str) -> Result<FileStamp> {
    let info = root
        .metadata(&relative(name)?, FollowMode::NoFollow)
        .map_err(|_| Failure::new("destination-changed"))?;
    if info.kind != NodeKind::File {
        return Err(Failure::new("destination-changed"));
    }
    Ok(FileStamp {
        identity: info.identity,
        bytes: info.byte_len.ok_or(Failure::new("unknown-file-size"))?,
        modified: info
            .modified
            .ok_or(Failure::new("destination-stamp-unavailable"))?,
    })
}

struct PreparedFork {
    source: RootedDir,
    source_path: PathBuf,
    source_head: FileProof,
    source_saved_name: String,
    source_saved_proof: FileProof,
    source_saved_stamp: Option<FileStamp>,
    picture_source: Option<(PictureSourceProof, ForkPictureKind)>,
    destination: RootedDir,
    destination_path: PathBuf,
    project: Project,
    saved: SavedState,
    entries: Inventory,
    proofs: BTreeMap<String, FileProof>,
    stamps: BTreeMap<String, FileStamp>,
    receipt: Value,
}

impl PreparedFork {
    fn verify_source(&mut self, cancelled: &dyn Fn() -> bool) -> Result<()> {
        interrupted(cancelled)?;
        if !same_directory(&self.source, &self.source_path)?
            || file_proof(&self.source, "HEAD", cancelled, None)? != self.source_head
        {
            return Err(Failure::new("source-basis-changed"));
        }
        let before = stamp(&self.source, &self.source_saved_name)
            .map_err(|_| Failure::new("source-basis-changed"))?;
        if file_proof(&self.source, &self.source_saved_name, cancelled, None)?
            != self.source_saved_proof
        {
            return Err(Failure::new("source-basis-changed"));
        }
        let after = stamp(&self.source, &self.source_saved_name)
            .map_err(|_| Failure::new("source-basis-changed"))?;
        if before != after || after.bytes != self.source_saved_proof.bytes {
            return Err(Failure::new("source-basis-changed"));
        }
        self.source_saved_stamp = Some(after);
        // This finite fork does not transfer an old recording owner,
        // retirement claim, or ledger. Even an actual valid ledger
        // appearing with an unchanged HEAD retires this adoption.
        require_no_retirement(&self.source)?;
        require_no_project_bound_roots(&self.source)?;
        if let Some((picture, _)) = &mut self.picture_source {
            picture.verify(&self.source, cancelled)?;
        }
        Ok(())
    }

    fn verify_destination(&mut self, cancelled: &dyn Fn() -> bool) -> Result<()> {
        interrupted(cancelled)?;
        require_no_project_bound_roots(&self.destination)?;
        if !same_directory(&self.destination, &self.destination_path)?
            || inventory(&self.destination, false, cancelled)? != self.entries
        {
            return Err(Failure::new("destination-changed"));
        }
        let mut stamps = BTreeMap::new();
        for (name, expected) in &self.proofs {
            let before = stamp(&self.destination, name)?;
            if file_proof(&self.destination, name, cancelled, None)? != *expected {
                return Err(Failure::new("destination-content-changed"));
            }
            let after = stamp(&self.destination, name)?;
            if before != after || after.bytes != expected.bytes {
                return Err(Failure::new("destination-content-changed"));
            }
            stamps.insert(name.clone(), after);
        }
        self.stamps = stamps;
        let store = DirectoryBundleStore::open_existing(&self.destination_path)
            .map_err(|_| Failure::new("reopen-failed"))?;
        let mut controller = ProjectController::new(
            Project::new(self.project.project_id, "fork readback"),
            Box::new(CounterIdGenerator::new(1)),
        );
        controller
            .load(&store)
            .map_err(|_| Failure::new("reopen-failed"))?;
        if controller.live() != &self.project
            || controller.saved() != Some(&self.saved)
            || controller.has_recording_retirement_authority()
            || controller.history_states().next().is_some()
        {
            return Err(Failure::new("reopen-mismatch"));
        }
        if let Some((_, kind)) = &self.picture_source
            && controller.live().picture.is_some()
        {
            let mut picture = PictureProof::default();
            picture.verify(&self.destination, controller.live(), cancelled)?;
            if picture.fork_kind() != Some(*kind) {
                return Err(Failure::new("unsupported-project-profile"));
            }
        }
        Ok(())
    }

    fn recheck_before_switch(
        mut self: Box<Self>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Box<Self>> {
        let store = DirectoryBundleStore::open_existing(&self.source_path)
            .map_err(|_| Failure::new("source-unavailable"))?;
        let lease = store
            .try_acquire_raw_asset_maintenance_lease()
            .map_err(|_| Failure::new("source-busy"))?
            .ok_or(Failure::new("source-busy"))?;
        self.verify_source(cancelled)?;
        self.verify_destination(cancelled)?;
        self.verify_source(cancelled)?;
        if !lease.still_ours() {
            return Err(Failure::new("source-basis-changed"));
        }
        Ok(self)
    }

    /// Final small owner-thread check. The full streaming revalidation
    /// immediately preceded this transition on the worker; the selected
    /// destination has not been handed to another product owner.
    fn verify_loaded_candidate(&self, controller: &ProjectController) -> Result<()> {
        if !same_directory(&self.destination, &self.destination_path)?
            || controller.live() != &self.project
            || controller.saved() != Some(&self.saved)
        {
            return Err(Failure::new("destination-changed"));
        }
        require_no_retirement(&self.destination)?;
        require_no_project_bound_roots(&self.destination)
    }

    fn verify_switch_basis(&self) -> Result<()> {
        if !same_directory(&self.source, &self.source_path)?
            || file_proof(&self.source, "HEAD", &|| false, None)? != self.source_head
            || Some(
                stamp(&self.source, &self.source_saved_name)
                    .map_err(|_| Failure::new("source-basis-changed"))?,
            ) != self.source_saved_stamp
        {
            return Err(Failure::new("source-basis-changed"));
        }
        require_no_retirement(&self.source)?;
        require_no_project_bound_roots(&self.source)?;
        if let Some((picture, _)) = &self.picture_source {
            picture.check_stamps(&self.source)?;
        }
        require_no_project_bound_roots(&self.destination)?;
        if !same_directory(&self.destination, &self.destination_path)?
            || inventory(&self.destination, false, &|| false)? != self.entries
            || self.stamps.len() != self.proofs.len()
        {
            return Err(Failure::new("destination-changed"));
        }
        // Detect ordinary late writes/replacements without rehashing every
        // large media file on the UI owner thread. Arbitrary external writers
        // are not a cooperating store authority; this is not an FS lock.
        for (name, expected) in &self.stamps {
            if stamp(&self.destination, name)? != *expected {
                return Err(Failure::new("destination-content-changed"));
            }
        }
        for name in ["HEAD".to_owned(), format!("snapshots/{}", self.saved.head)] {
            if self.proofs.get(&name)
                != Some(&file_proof(&self.destination, &name, &|| false, None)?)
            {
                return Err(Failure::new("destination-content-changed"));
            }
        }
        require_no_retirement(&self.destination)?;
        require_no_project_bound_roots(&self.destination)
    }
}

fn require_absent_root(root: &RootedDir, name: &str, reason: &'static str) -> Result<()> {
    match root.metadata(&relative(name)?, FollowMode::NoFollow) {
        Err(error) if error.kind() == FileErrorKind::NotFound => Ok(()),
        _ => Err(Failure::new(reason)),
    }
}

fn require_no_retirement(root: &RootedDir) -> Result<()> {
    require_absent_root(
        root,
        RECORDING_RETIREMENTS_SIDECAR,
        "unsupported-retirement-profile",
    )
}

fn require_no_project_bound_roots(root: &RootedDir) -> Result<()> {
    // A new-identity fork never adopts prior plugin-state or captured
    // branch-content authority; an appearing root is not qualified even
    // with an unchanged Saved HEAD.
    require_absent_root(root, "plugin-state", "unsupported-opaque-profile")?;
    require_absent_root(root, "branch-content", "unsupported-branch-profile")
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one fixed fork publication transaction
fn prepare_fork(
    source: RootedDir,
    source_path: PathBuf,
    target_path: &Path,
    source_id: ProjectId,
    expected_saved: &SavedState,
    live: FrozenSaveInput,
    new_id: ProjectId,
    owner_lease: &ProjectRevisionLease,
    cancelled: &dyn Fn() -> bool,
) -> Result<Box<PreparedFork>> {
    interrupted(cancelled)?;
    if !owner_lease.is_live() || source_id == new_id {
        return Err(Failure::new("stale-source-or-identity"));
    }
    if !same_directory(&source, &source_path)? {
        return Err(Failure::new("source-changed"));
    }
    require_no_retirement(&source)?;
    require_no_project_bound_roots(&source)?;
    let destination_path = destination(&source, target_path)?;
    let frozen = live
        .prepare()
        .map_err(|_| Failure::new("invalid-live-capture"))?;
    let envelope: SnapshotEnvelope =
        serde_json::from_slice(frozen.bytes()).map_err(|_| Failure::new("invalid-live-capture"))?;
    if envelope.project_id != source_id || envelope.project.project_id != source_id {
        return Err(Failure::new("foreign-live-capture"));
    }
    let mut live_roots = Roots::default();
    live_roots.add_for_save_as(&envelope.project)?;
    // Use the same fixed source root validator. It includes the captured
    // Live roots when preparing a fork, so an already committed but
    // not-yet-saved local import can be copied without claiming old stage
    // authority in the new Project.
    let source_store = DirectoryBundleStore::open_existing(source.canonical_root())
        .map_err(|_| Failure::new("source-unavailable"))?;
    let lease = source_store
        .try_acquire_raw_asset_maintenance_lease()
        .map_err(|_| Failure::new("source-busy"))?
        .ok_or(Failure::new("source-busy"))?;
    let plan = plan(
        &source,
        source_id,
        expected_saved,
        Some(&envelope.project),
        cancelled,
    )?;
    if plan.retirement.is_some() {
        return Err(Failure::new("unsupported-retirement-profile"));
    }
    // An exclusive picture fork independently certifies source Saved and
    // captured Live, without copying the historical-only bytes. Retain
    // that exact source evidence and actual container kind through Adopt.
    let mut picture_source = plan
        .picture_fork_kind
        .map(|kind| {
            PictureSourceProof::capture(&source, &plan, cancelled).map(|proof| (proof, kind))
        })
        .transpose()?;
    let source_head = plan
        .metadata
        .get("HEAD")
        .ok_or(Failure::new("source-basis-changed"))?
        .clone();
    let source_saved_name = format!("snapshots/{}", expected_saved.head);
    let source_saved_proof = plan
        .metadata
        .get(&source_saved_name)
        .ok_or(Failure::new("source-basis-changed"))?
        .clone();
    let mut project = envelope.project;
    project.project_id = new_id;
    // Normal no-retirement clone: preserve authored rows and the actual
    // captured allocator watermark. Old owner/ledger is never migrated.
    let _ = SnapshotResolver::new()
        .capture_project(&project, frozen.revision(), &SnapshotCancel::new(), None)
        .map_err(|_| Failure::new("invalid-fork"))?;
    interrupted(cancelled)?;
    if !owner_lease.is_live() || !lease.still_ours() || !same_directory(&source, &source_path)? {
        return Err(Failure::new("stale-source"));
    }
    fs::create_dir(&destination_path)
        .map_err(|_| Failure::new("destination-reservation-failed"))?;

    let result = (|| {
        let dest = rooted(&destination_path)?;
        let mut proofs = BTreeMap::new();
        let mut entries = BTreeMap::from([
            ("HEAD".to_owned(), NodeKind::File),
            ("snapshots".to_owned(), NodeKind::Dir),
        ]);
        if !live_roots.media.is_empty() {
            for name in ["media", "media/blobs", "media/blobs/sha256"] {
                interrupted(cancelled)?;
                ensure_destination_parent(&dest, &destination_path, name)?;
                fs::create_dir(destination_path.join(name))
                    .map_err(|_| Failure::new("destination-directory-failed"))?;
                entries.insert(name.to_owned(), NodeKind::Dir);
            }
        }
        for name in &live_roots.media {
            let proof = copy_file(&source, &dest, &destination_path, name, cancelled)?;
            check_proof(&plan, name, &proof)?;
            if file_proof(&source, name, cancelled, None)? != proof
                || file_proof(&dest, name, cancelled, None)? != proof
            {
                return Err(Failure::new("content-changed"));
            }
            entries.insert(name.clone(), NodeKind::File);
            proofs.insert(name.clone(), proof);
        }
        if !same_directory(&source, &source_path)?
            || inventory(&source, true, cancelled)? != plan.entries
            || file_proof(&source, "HEAD", cancelled, None)? != source_head
            || file_proof(&source, &source_saved_name, cancelled, None)? != source_saved_proof
            || !lease.still_ours()
            || !owner_lease.is_live()
        {
            return Err(Failure::new("source-basis-changed"));
        }
        require_no_retirement(&source)?;
        require_no_project_bound_roots(&source)?;
        require_no_project_bound_roots(&dest)?;
        if let Some((picture, _)) = &mut picture_source {
            picture.verify(&source, cancelled)?;
        }
        interrupted(cancelled)?;
        // The new store's own immutable save publishes the new HEAD only
        // after all required media copied and independently read back.
        let mut store = DirectoryBundleStore::create(&destination_path)
            .map_err(|_| Failure::new("destination-directory-failed"))?;
        let mut fork = ProjectController::new_at_revision(
            project.clone(),
            frozen.revision(),
            Box::new(CounterIdGenerator::new(project.id_watermark)),
        );
        let saved = fork
            .save(&mut store)
            .map_err(|_| Failure::new("fork-save-failed"))?;
        let snapshot_path = format!("snapshots/{}", saved.head);
        proofs.insert("HEAD".into(), file_proof(&dest, "HEAD", cancelled, None)?);
        proofs.insert(
            snapshot_path.clone(),
            file_proof(&dest, &snapshot_path, cancelled, None)?,
        );
        entries.insert(snapshot_path.clone(), NodeKind::File);
        let receipt = json!({
            "state": "verified-copy",
            "switched": false,
            "source_project_id": source_id.to_tagged(),
            "source_revision": frozen.revision().0,
            "source_snapshot_sha256": frozen.digest().to_string(),
            "project_id": new_id.to_tagged(),
            "saved_revision": saved.revision.0,
            "head": saved.head,
            "snapshot_sha256": proofs[&snapshot_path].sha256,
        });
        let mut prepared = Box::new(PreparedFork {
            source,
            source_path,
            source_head,
            source_saved_name,
            source_saved_proof,
            source_saved_stamp: None,
            picture_source,
            destination: dest,
            destination_path,
            project,
            saved,
            entries,
            proofs,
            stamps: BTreeMap::new(),
            receipt,
        });
        prepared.verify_destination(cancelled)?;
        prepared.verify_source(cancelled)?;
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

fn start_worker<F>(run: F) -> std::result::Result<Worker, ErrorBody>
where
    F: FnOnce() -> Result<Box<PreparedFork>> + Send + 'static,
{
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
            && controller.saved() == Some(&job.saved)
            && controller.owns_revision_lease(&job.lease)
            && !controller.has_recording_retirement_authority()
            && !session.transport().playing
            && session.control().recording().is_none()
            && !self.recorder.active()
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
        let new_id = ProjectId::from_tagged(&input.new_project_id)
            .map_err(|_| invalid("new Project ID required"))?;
        if input.project_id != project.to_tagged()
            || input.expected_revision != revision.0
            || input.owner_epoch != owner_epoch
            || input.expected_saved_revision != saved.revision.0
            || input.expected_head != saved.head
            || project == new_id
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
        if controller.has_recording_retirement_authority()
            || controller.live().recording != RecordingRegistry::default()
        {
            return Err(Failure::new("unsupported-retirement-profile").wire());
        }
        Roots::default()
            .add_for_save_as(controller.live())
            .map_err(Failure::wire)?;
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
        let worker_lease = lease.clone();
        let worker_cancel = cancel.clone();
        let worker_source = PathBuf::from(&source);
        let admitted_root = open_backup_source(&worker_source).map_err(Failure::wire)?;
        let worker_saved = saved.clone();
        let id = self
            .directory_save_as
            .next
            .checked_add(1)
            .ok_or_else(|| invalid("Save As job id exhausted"))?;
        let worker = start_worker(move || {
            prepare_fork(
                admitted_root,
                worker_source,
                &input.destination,
                project,
                &worker_saved,
                capture,
                new_id,
                &worker_lease,
                &|| worker_cancel.is_cancelled(),
            )
        })?;
        self.directory_save_as.next = id;
        self.directory_save_as.active = Some(Job {
            id,
            source,
            project,
            revision,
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
            return Ok(json!({
                "owner_epoch":scope["owner_epoch"],
                "project_id":controller.live().project_id.to_tagged(),
                "revision":controller.live_revision().0,
                "expected_head":controller.saved().map(|state| &state.head),
                "expected_saved_revision":controller.saved().map(|state| state.revision.0),
                "candidate_available":self.store.is_some()
                    && !controller.has_recording_retirement_authority()
                    && Roots::default().add_for_save_as(controller.live()).is_ok(),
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
                Ok(Ok(prepared))
                    if !job.cancel.is_cancelled() && self.save_as_owner_current(&job) =>
                {
                    if let Err(error) = prepared.verify_switch_basis() {
                        worker_failure(&error, true)
                    } else if let Some(path) = prepared.destination_path.to_str() {
                        match self.project_open_inner_with_authority(
                            path,
                            crate::composition::ProjectEngineReattachOperation::Open,
                            |candidate| {
                                prepared
                                    .verify_loaded_candidate(candidate)
                                    .map_err(|error| crate::AppError::store(error.reason))
                            },
                        ) {
                            Ok(info) => Phase::Terminal(
                                json!({"state":"switched","switched":true,"project":info,"receipt":prepared.receipt}),
                            ),
                            Err(_) => Phase::Terminal(
                                json!({"state":"not-switched","reason":"reopen-failed","switched":false}),
                            ),
                        }
                    } else {
                        Phase::Terminal(
                            json!({"state":"not-switched","reason":"invalid-destination","switched":false}),
                        )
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
            open_backup_source(&source_path).unwrap(),
            source_path.clone(),
            &dest_path,
            id,
            &saved,
            owner.freeze_save(revision).unwrap(),
            ProjectId::new(999),
            &lease,
            &|| false,
        )
        .unwrap();
        let ready = prepared.recheck_before_switch(&|| false).unwrap();
        let target = dest_path.join(raw_name);
        fs::rename(&target, root.0.join("old-object-held")).unwrap();
        fs::write(&target, vec![0x5a; raw.len()]).unwrap();
        let failure = ready.verify_switch_basis().unwrap_err();
        assert_eq!(failure.reason, "destination-content-changed");
        assert!(lease.is_live());
        assert_eq!(owner.live_revision(), revision);
        assert_eq!(owner.saved(), Some(&saved));
        assert_eq!(fs::read(raw_source).unwrap(), raw);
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

//! Controlled Apply fault boundaries, observed via Live, Undo, and durable journal bytes.

#[path = "fixtures/vcs-w06/mod.rs"]
mod fixture;

use std::fs;
use std::path::Path;

use fixture::{BASS, LEAD, PinnedPlan, Temp, capture, trio, writer};
use synvelis_project::diff::ComparisonDomain::{Arrangement, Media, Routing};
use synvelis_project::merge::{
    ConflictSelection, MergeConflict, MergeOverall, ResolveOutcome, ResolveServices,
    ResolveUnsupported, apply_resolution,
};
use synvelis_project::snapshot::{
    BlobProbe, BlobRead, OpaqueStateRef, OpaqueStateStatus, ReadOnlyProjectProjection,
    SnapshotCompleteness, SnapshotValidation,
};
use synvelis_project::{
    ApplyJournal, ApplyJournalError, ApplyJournalRecord, ApplyJournalState, Asset, AssetId,
    ContentDigest, CounterIdGenerator, DirectoryApplyJournal, DirectoryBundleStore, ProcessorId,
    ProjectController, ProjectRevision, SnapshotCancel, SnapshotResolver,
};

fn journal_bytes(dir: &Path) -> Vec<u8> {
    let paths: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(paths.len(), 1);
    fs::read(&paths[0]).unwrap()
}

struct JournalBoundary<'a> {
    disk: DirectoryApplyJournal,
    cancel_on_pending: Option<&'a SnapshotCancel>,
    reject_terminal: bool,
}

impl ApplyJournal for JournalBoundary<'_> {
    fn load(&mut self, key: &str) -> Result<Option<ApplyJournalRecord>, ApplyJournalError> {
        self.disk.load(key)
    }

    fn store(&mut self, record: ApplyJournalRecord) -> Result<(), ApplyJournalError> {
        let pending = matches!(record.state, ApplyJournalState::Pending);
        if !pending && self.reject_terminal {
            return Err(ApplyJournalError::Io(
                "injected terminal publish failure".into(),
            ));
        }
        self.disk.store(record)?;
        if pending && let Some(cancel) = self.cancel_on_pending {
            cancel.cancel();
        }
        Ok(())
    }
}

#[test]
fn vcsw_fault_03_merge_cancel_after_pending_is_durable() {
    let temp = Temp::new();
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let cancel = SnapshotCancel::new();
    let mut journal = JournalBoundary {
        disk: DirectoryApplyJournal::new(&temp.0),
        cancel_on_pending: Some(&cancel),
        reject_terminal: false,
    };
    let mut controller = writer(&ours);
    let next_id = controller.peek_raw_id();
    let receipt = apply_resolution(
        &mut controller,
        &intent,
        &ResolveServices {
            plans: &plans,
            assets: None,
        },
        &mut journal,
        &cancel,
    );
    assert_eq!(receipt.outcome, ResolveOutcome::Cancelled);
    assert_eq!(controller.live(), &ours);
    assert_eq!(controller.live_revision(), ProjectRevision(0));
    assert_eq!(controller.peek_raw_id(), next_id);
    assert!(!controller.undo().unwrap());
    let record: serde_json::Value = serde_json::from_slice(&journal_bytes(&temp.0)).unwrap();
    assert_eq!(record["state"]["state"], "failed");
    assert_eq!(record["state"]["detail"], "cancelled");
}

#[test]
fn vcsw_fault_04_reopened_apply_with_pending_but_no_history() {
    let temp = Temp::new();
    let dir = temp.0.join("journal");
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let services = ResolveServices {
        plans: &plans,
        assets: None,
    };
    let mut controller = writer(&ours);
    let mut journal = JournalBoundary {
        disk: DirectoryApplyJournal::new(&dir),
        cancel_on_pending: None,
        reject_terminal: true,
    };
    let receipt = apply_resolution(
        &mut controller,
        &intent,
        &services,
        &mut journal,
        &SnapshotCancel::new(),
    );
    assert_eq!(receipt.outcome, ResolveOutcome::CommittedPending);
    let pending = journal_bytes(&dir);
    let record: serde_json::Value = serde_json::from_slice(&pending).unwrap();
    assert_eq!(record["state"]["state"], "pending");
    assert_eq!(controller.live(), &theirs);
    assert_eq!(controller.live_revision(), ProjectRevision(1));
    let mut bundle = DirectoryBundleStore::create(temp.0.join("bundle")).unwrap();
    controller.save(&mut bundle).unwrap();
    assert!(controller.undo().unwrap());
    assert_eq!(controller.live(), &ours);
    assert!(!controller.undo().unwrap());

    let mut reloaded = writer(&ours);
    reloaded.load(&bundle).unwrap();
    let mut reopened = ProjectController::new_at_revision(
        reloaded.live().clone(),
        ProjectRevision(1),
        Box::new(CounterIdGenerator::new(reloaded.live().id_watermark)),
    );
    let mut disk = DirectoryApplyJournal::new(&dir);
    assert_eq!(
        apply_resolution(
            &mut reopened,
            &intent,
            &services,
            &mut disk,
            &SnapshotCancel::new()
        )
        .outcome,
        ResolveOutcome::JournalIndeterminate
    );
    assert_eq!(reopened.live(), &theirs);
    assert_eq!(reopened.live_revision(), ProjectRevision(1));
    assert_eq!(journal_bytes(&dir), pending);
    assert!(!reopened.undo().unwrap());
}

struct AssetEvidence(bool);

impl BlobProbe for AssetEvidence {
    fn probe(&self, _: &str) -> BlobRead {
        if self.0 {
            BlobRead::Present(vec![42])
        } else {
            BlobRead::Absent
        }
    }
}

#[test]
fn vcsw_fault_05_unverifiable_inputs_never_apply_clean_subset() {
    let temp = Temp::new();
    let [mut base, _, _] = trio();
    let asset_id = AssetId::new(3);
    base.assets.insert(
        asset_id,
        Asset {
            id: asset_id,
            digest: ContentDigest::sha256(&[42]).to_string(),
        },
    );
    base.id_watermark = 4;
    let mut theirs = base.clone();
    theirs.tracks.get_mut(&BASS).unwrap().name = "independent change".into();
    let snapshot = |project, present| {
        SnapshotResolver::new()
            .capture_project(
                project,
                ProjectRevision(0),
                &SnapshotCancel::new(),
                Some(&AssetEvidence(present)),
            )
            .unwrap()
    };
    let full = snapshot(&base, true);
    let updated = snapshot(&theirs, true);
    let mut opaque = full.clone();
    let processor = ProcessorId::new(71);
    opaque.opaque_state.push(OpaqueStateRef {
        processor_id: processor,
        descriptor: None,
        status: OpaqueStateStatus::Unknown,
    });
    opaque.completeness = SnapshotCompleteness::Partial;
    opaque.validation = SnapshotValidation::Degraded;
    let mut schema = full.clone();
    schema.identity.schema_version = 5;
    schema.identity.digest = ContentDigest::sha256(b"fixture schema v5");
    schema.projection = ReadOnlyProjectProjection::new(5, base.clone());

    for (input, conflict) in [
        (
            snapshot(&base, false),
            MergeConflict::MissingAsset(asset_id),
        ),
        (opaque, MergeConflict::OpaquePluginState(processor)),
        (schema, MergeConflict::SchemaMismatch),
    ] {
        let plan = PinnedPlan::new(
            [full.clone(), input, updated.clone()],
            &[Arrangement, Media, Routing],
        );
        assert_eq!(plan.plan.overall(), MergeOverall::Conflicted);
        assert_eq!(plan.plan.conflicts(), [conflict]);
        assert_eq!(plan.plan.changes(), []);
        let intent = plan.intent(ConflictSelection::Theirs).unwrap();
        let mut controller = writer(&base);
        let dir = temp.0.join("never-armed");
        let receipt = apply_resolution(
            &mut controller,
            &intent,
            &ResolveServices {
                plans: &plan,
                assets: None,
            },
            &mut DirectoryApplyJournal::new(&dir),
            &SnapshotCancel::new(),
        );
        assert_eq!(
            receipt.outcome,
            ResolveOutcome::Unsupported(ResolveUnsupported::Unverifiable)
        );
        assert_eq!(controller.live(), &base);
        assert_eq!(controller.live().tracks[&LEAD].name, "lead");
        assert_eq!(controller.live().tracks[&BASS].name, "bass");
        assert_eq!(controller.live_revision(), ProjectRevision(0));
        assert!(!controller.undo().unwrap());
        assert!(!dir.exists());
    }
}

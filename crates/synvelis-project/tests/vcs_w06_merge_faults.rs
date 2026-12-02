//! Controlled Apply fault boundaries, observed via Live, Undo, and durable journal bytes.

#[path = "fixtures/vcs-w06/mod.rs"]
mod fixture;

use std::fs;
use std::path::Path;
use std::process::Command;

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
    ProjectRevision, ProjectStore, SnapshotCancel, SnapshotResolver,
};

fn journal_bytes(dir: &Path) -> Vec<u8> {
    let paths: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(paths.len(), 1);
    fs::read(&paths[0]).unwrap()
}

fn git(repo: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=.no-hooks",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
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
    let repo = temp.0.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init"]);
    let tracked = repo.join("project-marker");
    fs::write(&tracked, b"committed").unwrap();
    git(&repo, &["add", "project-marker"]);
    git(&repo, &["commit", "-m", "fixture"]);
    fs::write(&tracked, b"staged").unwrap();
    git(&repo, &["add", "project-marker"]);
    fs::write(&tracked, b"unstaged").unwrap();
    let observe_git = || {
        [
            git(&repo, &["rev-parse", "HEAD"]),
            fs::read(repo.join(".git/HEAD")).unwrap(),
            fs::read(repo.join(".git/index")).unwrap(),
            fs::read(&tracked).unwrap(),
            git(&repo, &["--no-optional-locks", "status", "--porcelain=v1"]),
        ]
    };
    let git_before = observe_git();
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
    let saved = controller.save(&mut bundle).unwrap();
    assert!(controller.undo().unwrap());
    assert_eq!(controller.live(), &ours);
    assert!(!controller.undo().unwrap());

    let mut reopened = writer(&ours);
    reopened.load(&bundle).unwrap();
    assert_eq!(reopened.live(), &theirs);
    assert_eq!(reopened.live_revision(), ProjectRevision(1));
    assert_eq!(reopened.history_states().count(), 0);
    let mut disk = DirectoryApplyJournal::new(&dir);
    assert_eq!(observe_git(), git_before);
    let recover = |reopened: &mut _, disk: &mut DirectoryApplyJournal| {
        apply_resolution(reopened, &intent, &services, disk, &SnapshotCancel::new())
    };
    let recovered = recover(&mut reopened, &mut disk);
    assert_eq!(recovered.outcome, ResolveOutcome::Applied);
    let terminal = journal_bytes(&dir);
    assert_ne!(terminal, pending);
    let record: ApplyJournalRecord = serde_json::from_slice(&terminal).unwrap();
    assert!(matches!(record.state, ApplyJournalState::Applied(_)));
    assert_eq!(recover(&mut reopened, &mut disk), recovered);
    assert_eq!(journal_bytes(&dir), terminal);
    assert_eq!(reopened.live(), &theirs);
    assert_eq!(reopened.live_revision(), ProjectRevision(1));
    assert_eq!(reopened.saved(), Some(&saved));
    assert_eq!(bundle.head().unwrap().as_deref(), Some(saved.head.as_str()));
    assert_eq!(observe_git(), git_before);
    assert!(!reopened.undo().unwrap());
    println!(
        "VCSW-FAULT-04 Applied pending_digest={} terminal_digest={} saved_head={} revision=1 undo=1->0",
        ContentDigest::sha256(&pending),
        ContentDigest::sha256(&terminal),
        saved.head
    );
}

#[test]
fn vcsw_fault_04_reopened_preimage_is_terminal_without_applying() {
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
    let mut bundle = DirectoryBundleStore::create(temp.0.join("bundle")).unwrap();
    let saved = controller.save(&mut bundle).unwrap();
    let cancel = SnapshotCancel::new();
    let mut journal = JournalBoundary {
        disk: DirectoryApplyJournal::new(&dir),
        cancel_on_pending: Some(&cancel),
        reject_terminal: true,
    };
    assert_eq!(
        apply_resolution(&mut controller, &intent, &services, &mut journal, &cancel).outcome,
        ResolveOutcome::Cancelled
    );
    assert_eq!(controller.live(), &ours);
    assert_eq!(controller.live_revision(), ProjectRevision(0));
    let pending = journal_bytes(&dir);
    let record: ApplyJournalRecord = serde_json::from_slice(&pending).unwrap();
    assert_eq!(record.state, ApplyJournalState::Pending);
    let mut reopened = writer(&ours);
    reopened.load(&bundle).unwrap();
    let ids = reopened.peek_raw_id();
    let recover = |reopened: &mut _, journal: &mut dyn ApplyJournal| {
        apply_resolution(
            reopened,
            &intent,
            &services,
            journal,
            &SnapshotCancel::new(),
        )
    };
    assert_eq!(
        recover(&mut reopened, &mut journal).outcome,
        ResolveOutcome::JournalUnavailable
    );
    assert_eq!(journal_bytes(&dir), pending);
    assert_eq!(reopened.live(), &ours);
    assert_eq!(reopened.live_revision(), ProjectRevision(0));
    assert!(!reopened.undo().unwrap());
    let mut disk = DirectoryApplyJournal::new(&dir);
    let rejected = recover(&mut reopened, &mut disk);
    assert_eq!(
        rejected.outcome,
        ResolveOutcome::Failed { rolled_back: true }
    );
    let terminal = journal_bytes(&dir);
    assert_ne!(terminal, pending);
    let record: ApplyJournalRecord = serde_json::from_slice(&terminal).unwrap();
    assert!(matches!(record.state, ApplyJournalState::Failed { .. }));
    assert_eq!(recover(&mut reopened, &mut disk), rejected);
    assert_eq!(journal_bytes(&dir), terminal);
    assert_eq!(reopened.live(), &ours);
    assert_eq!(reopened.live_revision(), ProjectRevision(0));
    assert_eq!(reopened.peek_raw_id(), ids);
    assert_eq!(reopened.saved(), Some(&saved));
    assert_eq!(bundle.head().unwrap().as_deref(), Some(saved.head.as_str()));
    assert!(!reopened.undo().unwrap());
    println!(
        "VCSW-FAULT-04 Failed pending_digest={} terminal_digest={} saved_head={} revision=0 undo=0",
        ContentDigest::sha256(&pending),
        ContentDigest::sha256(&terminal),
        saved.head
    );
}

#[test]
fn vcsw_fault_04_matching_target_is_not_a_whole_postimage() {
    let temp = Temp::new();
    let [base, ours, theirs] = trio();
    let plans = PinnedPlan::new([&base, &ours, &theirs].map(capture), &[Arrangement]);
    let intent = plans.intent(ConflictSelection::Theirs).unwrap();
    let services = ResolveServices {
        plans: &plans,
        assets: None,
    };
    let mut controller = writer(&ours);
    let mut journal = JournalBoundary {
        disk: DirectoryApplyJournal::new(&temp.0),
        cancel_on_pending: None,
        reject_terminal: true,
    };
    let response = apply_resolution(
        &mut controller,
        &intent,
        &services,
        &mut journal,
        &SnapshotCancel::new(),
    );
    assert_eq!(response.outcome, ResolveOutcome::CommittedPending);
    let pending = journal_bytes(&temp.0);
    let mut other = theirs;
    other.name = "Unrelated edit".into();
    let mut reopened = synvelis_project::ProjectController::new_at_revision(
        other.clone(),
        ProjectRevision(1),
        Box::new(CounterIdGenerator::new(other.id_watermark)),
    );
    assert_eq!(
        apply_resolution(
            &mut reopened,
            &intent,
            &services,
            &mut journal.disk,
            &SnapshotCancel::new()
        )
        .outcome,
        ResolveOutcome::JournalIndeterminate
    );
    assert_eq!(reopened.live(), &other);
    assert_eq!(reopened.live_revision(), ProjectRevision(1));
    assert_eq!(journal_bytes(&temp.0), pending);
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

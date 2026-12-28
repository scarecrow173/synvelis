//! Real bundle-sidecar and Controller acceptance for retired recording IDs.
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use synvelis_project::{
    Command, CounterIdGenerator, DirectoryBundleStore, Error, IdGenerator, Operation, Project,
    ProjectController, ProjectId, ProjectOp, ProjectStore, RecordingSession, RecordingSessionId,
    SessionState,
    snapshot::ContentDigest,
    store::recording_reservations::{
        RECORDING_RETIREMENTS_SIDECAR, RecordingRetirementLedger, RetiredRecordingReservation,
    },
};

static SEQ: AtomicU64 = AtomicU64::new(0);
const SESSION: RecordingSessionId = RecordingSessionId::new(2);
const HASH: &str = "0123456789abcdef";

fn root(name: &str) -> PathBuf {
    let path = synvelis_test_support::test_tmp_dir().join(format!(
        "retirement-{name}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn controller() -> ProjectController {
    let mut project = Project::new(ProjectId::new(1), "reservation");
    project.recording.sessions.insert(
        SESSION,
        RecordingSession {
            id: SESSION,
            name: "actual selected session".into(),
            state: SessionState::Closed,
        },
    );
    project.id_watermark = 3;
    ProjectController::new(project, Box::new(CounterIdGenerator::new(3)))
}

fn fixture(name: &str) -> (PathBuf, DirectoryBundleStore, ProjectController) {
    let root = root(name);
    let mut store = DirectoryBundleStore::create(&root).unwrap();
    let mut controller = controller();
    controller.save(&mut store).unwrap();
    (root, store, controller)
}

fn add_track(controller: &mut ProjectController) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op: ProjectOp::AddTrack {
                name: "normal next operation".into(),
            },
        })
        .unwrap();
}

fn entry(ids: Vec<u128>) -> RetiredRecordingReservation {
    RetiredRecordingReservation::new(
        SESSION,
        HASH.into(),
        ContentDigest::sha256(b"synthetic reservation bytes"),
        ids,
    )
    .unwrap()
}

/// Model/replay of an old externally reserved identity, using the real
/// production `AddTrack` operation against its stale allocator position.
/// The selected owner must reject its candidate, not merely advance
/// the ordinary allocator while allowing the old operation to root it.
struct ReplayOldIdentity(u128);

impl Operation for ReplayOldIdentity {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        ProjectOp::AddTrack {
            name: "retired identity".into(),
        }
        .validate(project)
    }

    fn apply(&self, project: &mut Project, _ids: &mut dyn IdGenerator) -> Result<(), Error> {
        ProjectOp::AddTrack {
            name: "retired identity".into(),
        }
        .apply(project, &mut CounterIdGenerator::new(self.0))
    }
}

#[test]
fn durable_retirement_keeps_project_head_and_blocks_reuse_after_history_and_reopen() {
    let (root, mut store, mut owner) = fixture("keep");
    let original_head_bytes = fs::read(root.join("HEAD")).unwrap();
    let original_head = store.head().unwrap().unwrap();
    let original_snapshot = store.read_snapshot(&original_head).unwrap();
    let mut stale = controller();
    stale.load(&store).unwrap();

    add_track(&mut owner);
    let reserved_ids = vec![owner.draw_raw_id(), owner.draw_raw_id()];
    let retired = entry(reserved_ids.clone());
    let before = owner.live().clone();
    let revision = owner.live_revision();
    let history_before: Vec<_> = owner.history_states().cloned().collect();
    let receipt = store
        .persist_recording_retirement(&mut owner, &root, revision, &retired)
        .unwrap();
    let metadata_path = root.join(RECORDING_RETIREMENTS_SIDECAR);
    let metadata = fs::read(&metadata_path).unwrap();
    assert_eq!(receipt.ledger_digest, ContentDigest::sha256(&metadata));
    assert_eq!(&receipt.reservation, &retired);
    assert_eq!(receipt.allocator_floor, reserved_ids[1] + 1);
    assert_eq!(owner.live(), &before);
    assert_eq!(owner.live_revision(), revision);
    assert_eq!(
        owner.history_states().cloned().collect::<Vec<_>>(),
        history_before
    );
    assert_eq!(fs::read(root.join("HEAD")).unwrap(), original_head_bytes);
    assert_eq!(
        store.read_snapshot(&original_head).unwrap(),
        original_snapshot
    );
    assert!(owner.recording_reservation_retired(SESSION, HASH));

    // Same claim is a durable idempotent readback, not a new Project edit.
    assert_eq!(
        store
            .persist_recording_retirement(&mut owner, &root, revision, &retired)
            .unwrap(),
        receipt
    );
    assert_eq!(fs::read(&metadata_path).unwrap(), metadata);
    assert!(owner.undo().unwrap());
    assert!(owner.peek_raw_id() >= receipt.allocator_floor);
    assert!(owner.redo().unwrap());
    assert!(owner.peek_raw_id() >= receipt.allocator_floor);

    // A stale controller loaded before the sidecar changed cannot
    // persist a conflicting bundle view when HEAD itself didn't move.
    assert!(stale.save(&mut store).is_err());
    assert_eq!(fs::read(root.join("HEAD")).unwrap(), original_head_bytes);

    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert!(reopened.recording_reservation_retired(SESSION, HASH));
    assert!(reopened.peek_raw_id() >= receipt.allocator_floor);
    let reopen_revision = reopened.live_revision();
    let reopen_before = reopened.live().clone();
    let refused = reopened.apply(Command {
        expected_revision: reopen_revision,
        op: ReplayOldIdentity(reserved_ids[0]),
    });
    assert!(
        refused.is_err(),
        "retired raw ID must not be adopted by replay"
    );
    assert_eq!(reopened.live(), &reopen_before);
    assert_eq!(reopened.live_revision(), reopen_revision);
    assert!(reopened.peek_raw_id() >= receipt.allocator_floor);

    add_track(&mut reopened);
    assert!(
        reopened
            .live()
            .tracks
            .keys()
            .all(|id| !reserved_ids.contains(&id.raw()))
    );
    reopened.save(&mut store).unwrap();
    let mut again = controller();
    again.load(&store).unwrap();
    assert_eq!(again.live(), reopened.live());
    assert!(again.peek_raw_id() >= receipt.allocator_floor);
    assert_eq!(fs::read(&metadata_path).unwrap(), metadata);
}

#[test]
fn live_fork_reissues_only_negative_claims_under_a_new_owner_before_the_first_head() {
    use synvelis_project::{
        restore::fork_live_project,
        snapshot::{SnapshotCancel, SnapshotResolver},
    };
    let (source, mut store, mut owner) = fixture("fork-source");
    let old = owner.saved().unwrap().clone();
    let reserved = vec![owner.draw_raw_id(), owner.draw_raw_id()];
    let retirement = entry(reserved.clone());
    let revision = owner.live_revision();
    let retired = store
        .persist_recording_retirement(&mut owner, &source, revision, &retirement)
        .unwrap();
    let before = fs::read(source.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap();
    let original = owner.live().clone();
    let original_id = original.project_id;
    let lease = owner.revision_lease();
    let snapshot = SnapshotResolver::new()
        .capture_live(&owner, revision, &SnapshotCancel::new(), None)
        .unwrap();
    let source_branches = synvelis_project::variant::InMemoryBranchContentStore::default();
    let mut target_branches = synvelis_project::variant::InMemoryBranchContentStore::default();
    assert!(
        fork_live_project(
            &snapshot,
            original_id,
            &source_branches,
            &mut target_branches
        )
        .is_err()
    );
    let new_id = ProjectId::new(0x1717);
    let mut fork =
        fork_live_project(&snapshot, new_id, &source_branches, &mut target_branches).unwrap();
    assert!(!fork.owns_revision_lease(&lease));
    assert!(fork.history_states().next().is_none());
    assert_eq!(fork.saved(), None);
    assert_eq!(fork.peek_raw_id(), retired.allocator_floor);
    let target = root("fork-target");
    let mut output = DirectoryBundleStore::create(&target).unwrap();
    output
        .persist_recording_retirement(&mut fork, &target, revision, &retirement)
        .unwrap();
    assert_eq!(output.head().unwrap(), None);
    let saved = fork.save(&mut output).unwrap();
    assert_eq!(saved.revision, revision);
    let bytes = fs::read(target.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap();
    assert_ne!(bytes, before);
    assert!(RecordingRetirementLedger::from_bytes(&bytes, original_id).is_err());
    let bound = RecordingRetirementLedger::from_bytes(&bytes, new_id).unwrap();
    assert_eq!(
        bound.entries(),
        owner.resolved_recording_retirements().unwrap().entries()
    );
    let mut reopened = controller();
    reopened
        .load(&DirectoryBundleStore::open_existing(&target).unwrap())
        .unwrap();
    assert_eq!(reopened.live().project_id, new_id);
    assert_eq!(reopened.saved(), Some(&saved));
    assert!(reopened.recording_reservation_retired(SESSION, HASH));
    for id in reserved {
        assert!(
            reopened
                .apply(Command {
                    expected_revision: revision,
                    op: ReplayOldIdentity(id)
                })
                .is_err()
        );
    }
    add_track(&mut reopened);
    assert!(reopened.undo().unwrap());
    assert!(reopened.redo().unwrap());
    assert!(reopened.peek_raw_id() > retired.allocator_floor);
    assert!(owner.owns_revision_lease(&lease));
    assert_eq!(owner.live(), &original);
    assert_eq!(owner.saved(), Some(&old));
    assert_eq!(
        fs::read(source.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap(),
        before
    );
}

#[test]
fn retired_ids_in_an_older_saved_snapshot_prevent_metadata_publication() {
    let (root, mut store, mut owner) = fixture("old-snapshot");
    add_track(&mut owner);
    let old_track = *owner.live().tracks.keys().next().unwrap();
    owner.save(&mut store).unwrap();
    owner
        .apply(Command {
            expected_revision: owner.live_revision(),
            op: ProjectOp::RemoveTrack {
                track_id: old_track,
            },
        })
        .unwrap();
    owner.save(&mut store).unwrap();
    let mut reopened = controller();
    reopened.load(&store).unwrap();
    assert!(reopened.live().tracks.is_empty());
    assert_eq!(reopened.history_states().count(), 0);

    let revision = reopened.live_revision();
    let before = reopened.live().clone();
    let old_head = fs::read(root.join("HEAD")).unwrap();
    let next = reopened.peek_raw_id();
    let failed = store.persist_recording_retirement(
        &mut reopened,
        &root,
        revision,
        &entry(vec![old_track.raw()]),
    );
    assert!(
        failed.is_err(),
        "a durable historical root owns that raw ID"
    );
    assert_eq!(reopened.live(), &before);
    assert_eq!(reopened.live_revision(), revision);
    assert_eq!(reopened.peek_raw_id(), next);
    assert_eq!(fs::read(root.join("HEAD")).unwrap(), old_head);
    assert!(!root.join(RECORDING_RETIREMENTS_SIDECAR).exists());
}

#[test]
fn stale_foreign_busy_or_unknown_authority_leaves_no_retirement_metadata() {
    let (root, mut store, mut owner) = fixture("negative");
    let ids = vec![owner.draw_raw_id(), owner.draw_raw_id()];
    let retired = entry(ids);
    let before = owner.live().clone();
    let revision = owner.live_revision();
    let raw = owner.peek_raw_id();
    let head = store.head().unwrap();
    let sidecar = root.join(RECORDING_RETIREMENTS_SIDECAR);
    let foreign = self::root("foreign");
    assert!(
        store
            .persist_recording_retirement(&mut owner, &foreign, revision, &retired)
            .is_err()
    );
    assert!(
        store
            .persist_recording_retirement(
                &mut owner,
                &root,
                synvelis_project::ProjectRevision(revision.0 + 1),
                &retired,
            )
            .is_err()
    );
    let busy = store
        .try_acquire_raw_asset_maintenance_lease()
        .unwrap()
        .unwrap();
    assert!(
        store
            .persist_recording_retirement(&mut owner, &root, revision, &retired)
            .is_err()
    );
    drop(busy);
    assert!(!sidecar.exists());

    // A noncanonical entry in the saved snapshot root or a malformed
    // sidecar is unknown, never a proof that the reservation is unused.
    let unknown = root.join("snapshots").join("not-a-snapshot");
    fs::write(&unknown, b"unknown").unwrap();
    assert!(
        store
            .persist_recording_retirement(&mut owner, &root, revision, &retired)
            .is_err()
    );
    fs::remove_file(unknown).unwrap();
    fs::write(&sidecar, b"{broken").unwrap();
    assert!(
        store
            .persist_recording_retirement(&mut owner, &root, revision, &retired)
            .is_err()
    );
    assert_eq!(fs::read(&sidecar).unwrap(), b"{broken");
    assert_eq!(owner.live(), &before);
    assert_eq!(owner.live_revision(), revision);
    assert_eq!(owner.peek_raw_id(), raw);
    assert_eq!(store.head().unwrap(), head);
    let mut reopened = controller();
    let unchanged = reopened.live().clone();
    assert!(reopened.load(&store).is_err());
    assert_eq!(reopened.live(), &unchanged);
}

#[test]
fn ledger_rejects_foreign_identity_duplicates_and_unissuable_ids() {
    assert!(
        RetiredRecordingReservation::new(
            SESSION,
            HASH.into(),
            ContentDigest::sha256(b"r"),
            vec![10, 10],
        )
        .is_err()
    );
    assert!(
        RetiredRecordingReservation::new(
            SESSION,
            HASH.into(),
            ContentDigest::sha256(b"r"),
            vec![synvelis_project::WELL_KNOWN_BASE],
        )
        .is_err()
    );
    let (root, mut store, mut owner) = fixture("ledger");
    let reserved = vec![owner.draw_raw_id(), owner.draw_raw_id()];
    let retired = entry(reserved);
    let revision = owner.live_revision();
    store
        .persist_recording_retirement(&mut owner, &root, revision, &retired)
        .unwrap();
    let bytes = fs::read(root.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap();
    assert!(RecordingRetirementLedger::from_bytes(&bytes, ProjectId::new(999)).is_err());
    let mut corrupt: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let entry = corrupt["retired"][0].clone();
    corrupt["retired"].as_array_mut().unwrap().push(entry);
    assert!(
        RecordingRetirementLedger::from_bytes(
            &serde_json::to_vec(&corrupt).unwrap(),
            ProjectId::new(1)
        )
        .is_err()
    );
}

#[test]
fn stale_cas_and_deferred_snapshot_cannot_publish_retired_identity_under_same_head() {
    let (root, mut store, mut owner) = fixture("head-race");
    let head = store.head().unwrap().unwrap();
    let mut stale = controller();
    stale.load(&store).unwrap();
    // A second owner independently prepares a candidate using the
    // raw identity that the first owner has reserved, while Saved
    // still names the same immutable predecessor.
    let id = owner.draw_raw_id();
    add_track(&mut stale);
    assert!(stale.live().tracks.keys().any(|track| track.raw() == id));
    let frozen = stale
        .freeze_save(stale.live_revision())
        .unwrap()
        .prepare()
        .unwrap();
    let revision = owner.live_revision();
    let entry = entry(vec![id]);
    store
        .persist_recording_retirement(&mut owner, &root, revision, &entry)
        .unwrap();
    assert_eq!(store.head().unwrap().as_deref(), Some(head.as_str()));
    let metadata_path = root.join(RECORDING_RETIREMENTS_SIDECAR);
    let metadata = fs::read(&metadata_path).unwrap();
    // Direct cooperating storage paths must validate under the lock,
    // not depend on the caller's pre-lock sidecar observation.
    assert!(
        store
            .save_cas(
                &owner.live().project_id.to_tagged(),
                Some(&head),
                frozen.revision(),
                frozen.bytes()
            )
            .is_err()
    );
    let staged = store.stage_frozen_save(frozen).unwrap();
    assert!(
        store
            .commit_frozen_save(staged, Some(head.clone()), |_, _| ())
            .is_err()
    );
    assert_eq!(store.head().unwrap().as_deref(), Some(head.as_str()));
    assert!(
        store
            .save_sidecar(RECORDING_RETIREMENTS_SIDECAR, b"{}")
            .is_err()
    );
    assert!(
        store
            .stage_frozen_sidecar(RECORDING_RETIREMENTS_SIDECAR, b"{}")
            .is_err()
    );
    assert_eq!(fs::read(&metadata_path).unwrap(), metadata);
    // A new, correctly loaded owner can still edit and save normally.
    let mut fresh = controller();
    fresh.load(&store).unwrap();
    add_track(&mut fresh);
    assert!(fresh.live().tracks.keys().all(|track| track.raw() != id));
    fresh.save(&mut store).unwrap();
}

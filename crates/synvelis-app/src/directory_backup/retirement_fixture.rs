//! Shared actual Saved/retirement sidecar fixtures for Backup and new-ID
//! Save As. Only synthetic local data; no staged recorder or physical I/O.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use synvelis_project::{
    Command, CounterIdGenerator, DirectoryBundleStore, Error, IdGenerator, Operation, Project,
    ProjectController, ProjectId, ProjectOp, ProjectStore, RecordingSession, RecordingSessionId,
    SavedState, SessionState,
    snapshot::ContentDigest,
    store::recording_reservations::{
        RECORDING_RETIREMENTS_SIDECAR, RecordingRetirementLedger, RetiredRecordingReservation,
    },
};

static SEQ: AtomicU64 = AtomicU64::new(0);
pub(crate) const SESSION: RecordingSessionId = RecordingSessionId::new(2);

pub(crate) struct Temp(pub(crate) PathBuf);

impl Temp {
    pub(crate) fn new() -> Self {
        let base = fs::canonicalize(synvelis_test_support::test_tmp_dir()).unwrap();
        Self(loop {
            let nonce = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("syn1723-{}-{nonce}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => panic!("claim retirement fixture: {error}"),
            }
        })
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct RetiredFixture {
    pub(crate) source: PathBuf,
    pub(crate) owner: ProjectController,
    pub(crate) saved: SavedState,
    pub(crate) id: ProjectId,
    pub(crate) retired: RetiredRecordingReservation,
    pub(crate) floor: u128,
    pub(crate) ledger_bytes: Vec<u8>,
    pub(crate) head_bytes: Vec<u8>,
    pub(crate) snapshot_bytes: Vec<u8>,
}

pub(crate) fn selected_closed_project(id: ProjectId) -> ProjectController {
    let mut project = Project::new(id, "closed reservation fixture");
    project.recording.sessions.insert(
        SESSION,
        RecordingSession {
            id: SESSION,
            name: "closed selected session".into(),
            state: SessionState::Closed,
        },
    );
    project.id_watermark = 3;
    ProjectController::new(project, Box::new(CounterIdGenerator::new(3)))
}

impl RetiredFixture {
    /// Different tags/reservations for the same saved Project give
    /// independently persisted, valid ledger alternatives with unchanged HEAD.
    pub(crate) fn new(parent: &Path, name: &str, id: ProjectId, tag: u32) -> Self {
        let source = parent.join(name);
        let mut store = DirectoryBundleStore::create(&source).unwrap();
        let mut owner = selected_closed_project(id);
        let saved = owner.save(&mut store).unwrap();
        let head_bytes = fs::read(source.join("HEAD")).unwrap();
        let snapshot_bytes = store.read_snapshot(&saved.head).unwrap();
        for _ in 0..tag {
            let _ = owner.draw_raw_id();
        }
        let reserved_ids = vec![owner.draw_raw_id(), owner.draw_raw_id()];
        let retired = RetiredRecordingReservation::new(
            SESSION,
            format!("{tag:016x}"),
            ContentDigest::sha256(&tag.to_le_bytes()),
            reserved_ids,
        )
        .unwrap();
        let revision = owner.live_revision();
        let receipt = store
            .persist_recording_retirement(&mut owner, &source, revision, &retired)
            .unwrap();
        let ledger_bytes = fs::read(source.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap();
        assert_eq!(receipt.ledger_digest, ContentDigest::sha256(&ledger_bytes));
        assert_eq!(fs::read(source.join("HEAD")).unwrap(), head_bytes);
        assert_eq!(store.read_snapshot(&saved.head).unwrap(), snapshot_bytes);
        assert!(owner.recording_reservation_retired(SESSION, retired.content_hash()));
        let parsed = RecordingRetirementLedger::from_bytes(&ledger_bytes, id).unwrap();
        assert_eq!(parsed.entries(), std::slice::from_ref(&retired));
        assert_eq!(parsed.allocator_floor(), receipt.allocator_floor);
        Self {
            source,
            owner,
            saved,
            id,
            retired,
            floor: receipt.allocator_floor,
            ledger_bytes,
            head_bytes,
            snapshot_bytes,
        }
    }

    pub(crate) fn assert_original_bytes(&self) {
        assert_eq!(fs::read(self.source.join("HEAD")).unwrap(), self.head_bytes);
        let store = DirectoryBundleStore::open_existing(&self.source).unwrap();
        assert_eq!(
            store.read_snapshot(&self.saved.head).unwrap(),
            self.snapshot_bytes
        );
        assert_eq!(
            fs::read(self.source.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap(),
            self.ledger_bytes
        );
    }

    pub(crate) fn reopen(&self, dest: &Path) -> ProjectController {
        let store = DirectoryBundleStore::open_existing(dest).unwrap();
        let mut controller = selected_closed_project(self.id);
        controller.load(&store).unwrap();
        controller
    }
}

/// An actual normal track addition forced through a stale allocator, the
/// same production-operation contrast as the recording retirement contract.
pub(crate) struct ReplayOldIdentity(pub(crate) u128);

impl Operation for ReplayOldIdentity {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        ProjectOp::AddTrack {
            name: "old identity".into(),
        }
        .validate(project)
    }

    fn apply(&self, project: &mut Project, _: &mut dyn IdGenerator) -> Result<(), Error> {
        ProjectOp::AddTrack {
            name: "old identity".into(),
        }
        .apply(project, &mut CounterIdGenerator::new(self.0))
    }
}

pub(crate) fn assert_retired_replay_refused(
    controller: &mut ProjectController,
    id: u128,
    floor: u128,
) {
    let before = controller.live().clone();
    let revision = controller.live_revision();
    assert!(
        controller
            .apply(Command {
                expected_revision: revision,
                op: ReplayOldIdentity(id),
            })
            .is_err()
    );
    assert_eq!(controller.live(), &before);
    assert_eq!(controller.live_revision(), revision);
    assert!(controller.peek_raw_id() >= floor);
    controller
        .apply(Command {
            expected_revision: revision,
            op: ProjectOp::AddTrack {
                name: "normal after retirement".into(),
            },
        })
        .unwrap();
    assert!(
        controller
            .live()
            .tracks
            .keys()
            .any(|track| track.raw() >= floor)
    );
}

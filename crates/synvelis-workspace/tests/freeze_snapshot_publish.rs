//! #1046: certified pre-fader WAV bytes can reach the real blob publisher
//! without reopening the private render stage. Scratch publication does not
//! adopt the blob into a Project or assert media-store ownership.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_exec::CancellationToken;
use synvelis_library::{
    BlobPublishError, ContentDigest, DigestAlgorithm, ImportStore, PrincipalId, ProviderContext,
    PublishDurability, StagedBlobPublisher,
};
use synvelis_player::EngineConfig;
use synvelis_player::blob::read_blob_snapshot;
use synvelis_player::error::ResolveError;
use synvelis_player::fixture::write_fixture;
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_project::snapshot::ContentDigest as SnapshotDigest;
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId, ProjectOp,
    ProjectRevision, SourceFrame, SourceRange, StripId, TimeAnchor, TrackId,
};
use synvelis_render::track_freeze::{
    FreezeError, FreezeIntent, FreezeStageError, FreezeWavSnapshot,
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const ENGINE: EngineConfig = EngineConfig {
    sample_rate: 48_000,
    channels: 2,
    block_frames: 64,
};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = synvelis_test_support::test_tmp_dir().join(format!(
            "synvelis-frozen-copy-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn apply(control: &mut ProjectController, op: ProjectOp) {
    control
        .apply(Command {
            expected_revision: control.live_revision(),
            op,
        })
        .unwrap();
}

struct Fixture {
    root: Scratch,
    control: ProjectController,
    track: TrackId,
    strip: StripId,
    original: PathBuf,
    stage_dir: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = Scratch::new();
        let mut control = ProjectController::new(
            Project::new(ProjectId::new(0), "freeze copy"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let input = root.0.join("source.wav");
        write_fixture(&input, 2, ENGINE.sample_rate, 128).unwrap();
        let imported = import_local(
            &mut control,
            &ImportRequest {
                path: input,
                staging_root: root.0.join("import"),
                media_root: root.0.join("original-media"),
                resume: None,
            },
        )
        .unwrap();
        apply(
            &mut control,
            ProjectOp::AddTrack {
                name: "audio".into(),
            },
        );
        let track = *control.live().tracks.keys().next().unwrap();
        apply(&mut control, ProjectOp::AddLane { track_id: track });
        let lane = *control.live().lanes.keys().next().unwrap();
        if control.live().routing.strip_of_track(track).is_none() {
            apply(&mut control, ProjectOp::AddTrackStrip { track_id: track });
        }
        let strip = control.live().routing.strip_of_track(track).unwrap().id;
        apply(
            &mut control,
            ProjectOp::AddClip {
                lane_id: lane,
                source_id: imported.commit.source_id,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Absolute(
                        MediaTimeValue::new(16, 1, ENGINE.sample_rate).unwrap(),
                    ),
                    extent: ClipExtent::Absolute(
                        MediaDuration::new(48, 1, ENGINE.sample_rate).unwrap(),
                    ),
                },
                playback: ClipPlayback {
                    source_region: SourceRange::try_new(
                        SourceFrame::new(16).unwrap(),
                        SourceFrame::new(64).unwrap(),
                    )
                    .unwrap(),
                    mapping: PlaybackMapping::Natural,
                },
            },
        );
        let stage_dir = root.0.join("owned-stage");
        fs::create_dir(&stage_dir).unwrap();
        Self {
            root,
            control,
            track,
            strip,
            original: imported.blob.path,
            stage_dir,
        }
    }

    fn intent(&self, cancel: &CancellationToken) -> FreezeIntent {
        FreezeIntent::prepare(
            &self.control,
            self.root.0.join("original-media"),
            self.track,
            ENGINE,
            cancel,
        )
        .unwrap()
    }

    fn basis(&self) -> (Project, ProjectRevision, u128, usize) {
        (
            self.control.live().clone(),
            self.control.live_revision(),
            self.control.snapshot_id_watermark(),
            self.control.history_states().count(),
        )
    }

    fn unused_name(&self) -> PathBuf {
        self.stage_dir.join("not-a-publish-target.wav")
    }

    fn scratch_import_store(&self) -> ImportStore {
        ImportStore::new(
            self.root.0.join("no-import-jobs"),
            self.root.0.join("owned-scratch-media"),
        )
    }
}

fn publish_and_compare(snapshot: &FreezeWavSnapshot, store: &ImportStore) {
    let wav_sha = snapshot.receipt().wav_sha256;
    assert_eq!(
        SnapshotDigest::sha256(snapshot.as_bytes()).as_bytes(),
        &wav_sha
    );
    let expected = ContentDigest::new(DigestAlgorithm::Sha256, &wav_sha);
    let destination = store.blob_path(&expected);
    let context = ProviderContext::new(PrincipalId::new("freeze-copy-fixture").unwrap());
    let publish = |destination: &Path| {
        StagedBlobPublisher.publish_verified_buffer(
            snapshot.as_bytes(),
            &expected,
            destination,
            PublishDurability::FileSync,
            &context,
        )
    };
    assert_eq!(publish(&destination).unwrap().destination, destination);
    assert!(matches!(
        publish(&destination),
        Err(BlobPublishError::Publish(_))
    ));

    // The same digest address in a separate owned scratch namespace is
    // already occupied by a different valid PCM WAV. A same-byte retry
    // alone cannot distinguish CreateNew refusal from overwriting.
    let occupied_store = ImportStore::new(
        store.staging_root().to_path_buf(),
        store.media_root().join("occupied-scratch"),
    );
    let occupied = occupied_store.blob_path(&expected);
    let occupied_parent = occupied.parent().unwrap();
    fs::create_dir_all(occupied_parent).unwrap();
    let sentinel = write_fixture(&occupied, 1, ENGINE.sample_rate, 32).unwrap();
    assert_ne!(sentinel, snapshot.as_bytes());
    assert!(matches!(
        publish(&occupied),
        Err(BlobPublishError::Publish(_))
    ));
    assert_eq!(fs::read(&occupied).unwrap(), sentinel);
    assert_eq!(only_entry(occupied_parent), occupied);
    assert_eq!(only_entry(destination.parent().unwrap()), destination);
    let (reopened, reopened_sha) = read_blob_snapshot(
        store.media_root(),
        &expected.to_string(),
        snapshot.as_bytes().len(),
        &|| false,
    )
    .unwrap();
    assert_eq!(reopened, snapshot.as_bytes());
    assert_eq!(reopened_sha.as_bytes(), &wav_sha);
    assert!(!store.staging_root().exists());
}

#[test]
fn exact_detached_wav_outlives_its_stage_and_publishes_only_into_scratch() {
    let fixture = Fixture::new();
    let basis = fixture.basis();
    let original = fs::read(&fixture.original).unwrap();
    let store = fixture.scratch_import_store();
    let cancel = CancellationToken::new();
    let intent = fixture.intent(&cancel);
    let destination = fixture.unused_name();
    let copy = {
        let mut stage = intent.stage_wav(&destination, &cancel).unwrap();
        let receipt = stage.receipt().clone();
        let detached = stage
            .detach_for(&fixture.control, receipt.byte_len, &cancel)
            .unwrap();
        assert_eq!(detached.receipt(), &receipt);
        assert_eq!(detached.as_bytes().len() as u64, receipt.byte_len);
        assert_eq!(receipt.frames, 64);
        detached
    };
    assert_eq!(fs::read_dir(&fixture.stage_dir).unwrap().count(), 0);
    assert!(!destination.exists());
    publish_and_compare(&copy, &store);
    assert_eq!(fixture.basis(), basis);
    assert_eq!(fs::read(&fixture.original).unwrap(), original);
}

#[test]
fn stale_cancelled_and_over_budget_requests_return_no_detached_wav() {
    let mut fixture = Fixture::new();
    let cancel = CancellationToken::new();
    let intent = fixture.intent(&cancel);
    let target = fixture.unused_name();
    let mut stage = intent.stage_wav(&target, &cancel).unwrap();
    let cap = stage.receipt().byte_len;
    let basis = fixture.basis();
    let stopped = CancellationToken::new();
    stopped.cancel();
    assert!(matches!(
        stage.detach_for(&fixture.control, cap, &stopped),
        Err(FreezeStageError::Cancelled)
    ));
    assert!(matches!(
        stage.detach_for(&fixture.control, cap - 1, &cancel),
        Err(FreezeStageError::Budget)
    ));
    assert_eq!(fixture.basis(), basis);

    let strip_id = fixture.strip;
    apply(
        &mut fixture.control,
        ProjectOp::SetStripPan { strip_id, pan: 0.5 },
    );
    let edited_basis = fixture.basis();
    assert!(matches!(
        stage.detach_for(&fixture.control, cap, &cancel),
        Err(FreezeStageError::Intent(FreezeError::Stale))
    ));
    assert_eq!(fixture.basis(), edited_basis);
    drop(stage);
    assert_eq!(fs::read_dir(&fixture.stage_dir).unwrap().count(), 0);
    assert!(!fixture.scratch_import_store().media_root().exists());
}

#[test]
fn original_source_drift_cannot_mint_a_detached_wav() {
    let fixture = Fixture::new();
    let cancel = CancellationToken::new();
    let intent = fixture.intent(&cancel);
    let target = fixture.unused_name();
    let mut stage = intent.stage_wav(&target, &cancel).unwrap();
    let basis = fixture.basis();
    let mut edited = fs::read(&fixture.original).unwrap();
    *edited.last_mut().unwrap() ^= 1;
    fs::write(&fixture.original, &edited).unwrap();
    assert!(matches!(
        stage.detach_for(&fixture.control, u64::MAX, &cancel),
        Err(FreezeStageError::Source {
            error: ResolveError::HashMismatch { .. },
            ..
        })
    ));
    assert_eq!(fixture.basis(), basis);
    assert_eq!(fs::read(&fixture.original).unwrap(), edited);
    assert!(!target.exists());
    assert!(!fixture.scratch_import_store().media_root().exists());
}

fn only_entry(directory: &Path) -> PathBuf {
    let mut paths = fs::read_dir(directory).unwrap();
    let first = paths.next().unwrap().unwrap().path();
    assert!(paths.next().is_none());
    first
}

#[cfg(unix)]
#[test]
fn stage_growth_or_drift_cannot_change_bytes_already_detached_for_publication() {
    let fixture = Fixture::new();
    let cancel = CancellationToken::new();
    let intent = fixture.intent(&cancel);
    let target = fixture.unused_name();
    let existing = fixture.root.0.join("existing-output");
    fs::write(&existing, b"keep this separate name").unwrap();
    let mut stage = intent.stage_wav(&target, &cancel).unwrap();
    let cap = stage.receipt().byte_len;
    let copy = stage.detach_for(&fixture.control, cap, &cancel).unwrap();
    let basis = fixture.basis();
    let owned = only_entry(&fixture.stage_dir);
    assert_ne!(owned, target);
    let mut replacement = fs::read(&owned).unwrap();
    assert_eq!(replacement, copy.as_bytes());
    replacement.push(0);
    fs::write(&owned, &replacement).unwrap();
    assert!(matches!(
        stage.detach_for(&fixture.control, cap, &cancel),
        Err(FreezeStageError::Budget)
    ));
    replacement.pop().unwrap();
    *replacement.last_mut().unwrap() ^= 1;
    fs::write(&owned, &replacement).unwrap();
    assert!(matches!(
        stage.detach_for(&fixture.control, cap, &cancel),
        Err(FreezeStageError::Integrity)
    ));
    assert_ne!(replacement, copy.as_bytes());

    // Real publication is fed a stable detached buffer, not a new file open.
    publish_and_compare(&copy, &fixture.scratch_import_store());
    drop(stage);
    assert_eq!(fs::read_dir(&fixture.stage_dir).unwrap().count(), 0);
    assert_eq!(fixture.basis(), basis);
    assert!(!target.exists());
    assert_eq!(fs::read(existing).unwrap(), b"keep this separate name");
}

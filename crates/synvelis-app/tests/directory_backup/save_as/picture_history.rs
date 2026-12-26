//! New-identity classic AVI Save As validates historical source originals
//! independently, without copying an old-only asset into the Live fork.

use super::*;
use synvelis_player::picture::PictureFollower;
use synvelis_project::{
    AssetId, ContentDigest, Project, ProjectController, ProjectRevision, SnapshotEnvelope,
    picture::{PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview},
};
use synvelis_test_support::picture_avi::video_avi;

struct HistoricalPicture {
    fixture: Fixture,
    old_blob: PathBuf,
    old_snapshot: PathBuf,
    old_head: String,
    live_blob: PathBuf,
    live_bytes: Vec<u8>,
    expected: Project,
    revision: ProjectRevision,
}

fn register_avi(
    app: &mut SynvelisApp,
    root: &Path,
    bytes: &[u8],
) -> (AssetId, ContentDigest, PathBuf) {
    let digest = ContentDigest::sha256(bytes);
    let digest_text = digest.to_string();
    let relative =
        PathBuf::from("media/blobs/sha256").join(digest_text.strip_prefix("sha256:").unwrap());
    let path = root.join(&relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::RegisterAsset {
                digest: digest_text.clone(),
            },
            session.revision(),
        )
        .unwrap();
    let id = session
        .project()
        .assets
        .values()
        .find(|asset| asset.digest == digest_text)
        .unwrap()
        .id;
    (id, digest, relative)
}

fn picture(
    asset: AssetId,
    digest: ContentDigest,
    end: i64,
    source_in: i64,
    duration: i64,
    origin: i64,
) -> PictureEditV1 {
    let clock = PictureClock { num: 1, den: 25 };
    PictureEditV1 {
        origin: PictureOrigin::Sample {
            frame: origin,
            rate: 48_000,
        },
        sequence_clock: clock,
        items: vec![PictureItem::Clip(PictureRef {
            asset_id: asset,
            asset_digest: digest,
            stream_id: 0,
            source_time_base: clock,
            source_in,
            duration,
            source_end: end,
            vfr: None,
        })],
    }
}

fn set_picture(app: &mut SynvelisApp, edit: PictureEditV1) {
    let controller = app.workspace_mut().session_mut().controller_mut();
    PictureReview::prepare(controller, Some(edit))
        .unwrap()
        .accept(controller)
        .unwrap();
}

impl HistoricalPicture {
    fn new() -> Self {
        let fixture = Fixture::new(false);
        let old_bytes = video_avi(1, 25, 4, 40_000, [0; 4]);
        let live_bytes = video_avi(1, 25, 6, 40_000, [0; 4]);
        let (old_blob, old_head, live_blob, expected, revision) = {
            let mut service = fixture.service.borrow_mut();
            let app = service.app_mut();
            let (old, old_digest, old_blob) = register_avi(app, &fixture.source, &old_bytes);
            set_picture(app, picture(old, old_digest, 4, 0, 4, 4800));
            app.project_save().unwrap();
            let historical = app.workspace().session().controller();
            let old_head = historical.saved().unwrap().head.clone();
            assert!(historical.live().assets.contains_key(&old));
            let mut follower = PictureFollower::bind(historical).unwrap();
            let req = follower
                .request(historical, 4800 + 3 * 1920, 48_000)
                .unwrap()
                .unwrap();
            assert_eq!(req.target().source_tick, 3);
            follower
                .receive(
                    historical,
                    req.decode_avi(old_bytes, 64, &|| false).unwrap(),
                )
                .unwrap();
            let frame = follower
                .present(historical, 4800 + 3 * 1920, 48_000)
                .unwrap()
                .unwrap();
            assert_eq!(
                frame.plane(0).unwrap().row(0).unwrap()[..4],
                [24, 7, 3, 255]
            );

            // Real Undo, not an artificial removed asset row. Keep its
            // immutable original and Saved historical snapshot on disk.
            let session = app.workspace_mut().session_mut();
            assert!(session.undo().unwrap()); // remove old reference lane
            assert!(session.undo().unwrap()); // remove old asset registration
            assert!(session.project().picture.is_none());
            assert!(!session.project().assets.contains_key(&old));
            assert!(fixture.source.join(&old_blob).is_file());
            // Undo legitimately restores the allocator watermark. Claim one
            // ordinary new track so this fixture has a distinct Live AssetId
            // and verifies old-only content without relying on ID reuse.
            session
                .apply(
                    ProjectOp::AddTrack {
                        name: "ordinary fixture track".into(),
                    },
                    session.revision(),
                )
                .unwrap();

            let (new, digest, live_blob) = register_avi(app, &fixture.source, &live_bytes);
            assert_ne!(new, old);
            assert_ne!(old_blob, live_blob);
            set_picture(app, picture(new, digest, 6, 1, 4, 1000));
            app.project_save().unwrap();
            // Capture a genuinely unsaved trim and origin change in Live.
            let edited = picture(new, digest, 6, 2, 3, 2500);
            set_picture(app, edited.clone());
            let owner = app.workspace().session().controller();
            assert_eq!(owner.live().picture.as_ref(), Some(&edited));
            assert_eq!(owner.live().assets.len(), 1);
            assert!(!owner.live().assets.contains_key(&old));
            assert_ne!(owner.saved().unwrap().revision, owner.live_revision());
            assert_ne!(owner.saved().unwrap().head, old_head);
            let mut expected = owner.live().clone();
            expected.project_id = ProjectId::new(0x1717);
            (
                old_blob,
                old_head,
                live_blob,
                expected,
                owner.live_revision(),
            )
        };
        let source_store = DirectoryBundleStore::open_existing(&fixture.source).unwrap();
        let guard = source_store
            .try_acquire_raw_asset_maintenance_lease()
            .unwrap()
            .unwrap();
        assert!(guard.still_ours());
        drop(guard);
        let old_snapshot = PathBuf::from("snapshots").join(&old_head);
        assert!(fixture.source.join(&old_snapshot).is_file());
        Self {
            fixture,
            old_blob,
            old_snapshot,
            old_head,
            live_blob,
            live_bytes,
            expected,
            revision,
        }
    }

    fn source_info(&self) -> Value {
        self.fixture.service.borrow().app().project_info()
    }

    fn source_head(&self) -> Vec<u8> {
        fs::read(self.fixture.source.join("HEAD")).unwrap()
    }
}

fn assert_new_avi(controller: &ProjectController, bytes: &[u8]) {
    let mut follower = PictureFollower::bind(controller).unwrap();
    let sample = 2500 + 2 * 1920;
    let req = follower
        .request(controller, sample, 48_000)
        .unwrap()
        .unwrap();
    assert_eq!(req.target().source_tick, 4);
    let decoded = req.decode_avi(bytes.to_vec(), 64, &|| false).unwrap();
    follower.receive(controller, decoded).unwrap();
    let frame = follower
        .present(controller, sample, 48_000)
        .unwrap()
        .unwrap();
    assert_eq!(
        frame.pts(),
        ruviform_media_core::MediaTime::new(4, ruviform_media_core::TimeBase::new(1, 25).unwrap())
    );
    assert_eq!(
        frame.plane(0).unwrap().row(0).unwrap()[..4],
        [25, 7, 3, 255]
    );
}

#[test]
fn save_as_classic_avi_validates_historical_only_original_without_copying_it() {
    let mut h = HistoricalPicture::new();
    let before = files(&h.fixture.source);
    let live = h.source_info();
    let history = h
        .fixture
        .service
        .borrow()
        .app()
        .workspace()
        .session()
        .controller()
        .history_states()
        .cloned()
        .collect::<Vec<_>>();
    let destination = h.fixture.root.0.join("historic-classic-avi-copy");
    let job = begin(&mut h.fixture, &destination);
    let prepared = wait_state(&mut h.fixture, job, "verified-copy");
    assert_eq!(prepared["switched"], false);
    assert_eq!(prepared["source_revision"], h.revision.0);
    assert_eq!(prepared["saved_revision"], h.revision.0);
    assert_eq!(prepared["project_id"], h.expected.project_id.to_tagged());
    assert_eq!(h.source_info(), live);
    assert_eq!(files(&h.fixture.source), before);
    assert_eq!(
        h.fixture
            .service
            .borrow()
            .app()
            .workspace()
            .session()
            .controller()
            .history_states()
            .cloned()
            .collect::<Vec<_>>(),
        history
    );

    // Actual independent store readback, without an early App switch or
    // generating extra destination snapshots.
    let store = DirectoryBundleStore::open_existing(&destination).unwrap();
    let head = store.head().unwrap().unwrap();
    assert_ne!(head, h.old_head);
    let envelope: SnapshotEnvelope =
        serde_json::from_slice(&store.read_snapshot(&head).unwrap()).unwrap();
    assert_eq!(envelope.project, h.expected);
    assert_eq!(envelope.project_id, h.expected.project_id);
    assert_eq!(envelope.revision, h.revision);
    assert_eq!(
        fs::read_dir(destination.join("snapshots")).unwrap().count(),
        1
    );
    assert!(!destination.join(&h.old_blob).exists());
    assert!(!destination.join(&h.old_snapshot).exists());
    let new_bytes = fs::read(destination.join(&h.live_blob)).unwrap();
    assert_eq!(new_bytes, h.live_bytes);

    assert_eq!(
        call(
            &mut h.fixture,
            "syn.project.save_as.adopt",
            json!({"job":job})
        )
        .unwrap()["state"],
        "adopting"
    );
    assert_eq!(
        wait_state(&mut h.fixture, job, "switched")["switched"],
        true
    );
    {
        let service = h.fixture.service.borrow();
        let owner = service.app().workspace().session().controller();
        assert_eq!(owner.live(), &h.expected);
        assert_eq!(owner.live_revision(), h.revision);
        assert!(owner.history_states().next().is_none());
        assert!(!owner.has_recording_retirement_authority());
        assert_new_avi(owner, &new_bytes);
    }
    assert_eq!(files(&h.fixture.source), before);

    // Open the verified new root with the original source offline.
    // The test controls this temporary directory; no external source.
    fs::rename(&h.fixture.source, h.fixture.root.0.join("original-offline")).unwrap();
    let mut reopened = make_app();
    reopened
        .project_open(destination.to_str().unwrap())
        .unwrap();
    let owner = reopened.workspace().session().controller();
    assert_eq!(owner.live(), &h.expected);
    assert_eq!(owner.live_revision(), h.revision);
    assert!(owner.history_states().next().is_none());
    assert_new_avi(owner, &fs::read(destination.join(&h.live_blob)).unwrap());
}

#[test]
fn save_as_classic_avi_refuses_missing_or_corrupt_historical_only_original_before_create() {
    for missing in [true, false] {
        let mut h = HistoricalPicture::new();
        let target = h.fixture.source.join(&h.old_blob);
        let expected_reason = if missing {
            fs::remove_file(&target).unwrap();
            "missing-or-nonregular-file"
        } else {
            let mut bytes = fs::read(&target).unwrap();
            bytes[0] = b'!';
            fs::write(&target, bytes).unwrap();
            "unqualified-picture-original"
        };
        let before = files(&h.fixture.source);
        let original = h.source_info();
        let source_head = h.source_head();
        let destination = h.fixture.root.0.join("bad-historical-avi");
        let job = begin(&mut h.fixture, &destination);
        let failure = wait_state(&mut h.fixture, job, "incomplete");
        assert_eq!(failure["reason"], expected_reason, "{failure}");
        assert_eq!(failure["destination_created"], false);
        assert_eq!(failure["switched"], false);
        assert!(!destination.exists());
        assert_eq!(h.source_info(), original);
        assert_eq!(h.source_head(), source_head);
        assert_eq!(files(&h.fixture.source), before);
    }
}

#[test]
fn save_as_classic_avi_refuses_late_historical_only_media_or_snapshot_change_even_with_same_head() {
    for snapshot in [false, true] {
        let mut h = HistoricalPicture::new();
        let original = h.source_info();
        let source_head = h.source_head();
        let destination = h.fixture.root.0.join("late-historical-avi");
        let job = begin(&mut h.fixture, &destination);
        wait_state(&mut h.fixture, job, "verified-copy");
        let dst_before = files(&destination);
        let changed = h.fixture.source.join(if snapshot {
            &h.old_snapshot
        } else {
            &h.old_blob
        });
        let mut bytes = fs::read(&changed).unwrap();
        bytes[0] = b'!';
        fs::write(&changed, &bytes).unwrap();
        let src_after_change = files(&h.fixture.source);
        assert_eq!(h.source_head(), source_head);
        assert_eq!(h.source_info(), original);
        call(
            &mut h.fixture,
            "syn.project.save_as.adopt",
            json!({"job":job}),
        )
        .unwrap();
        let refused = wait_state(&mut h.fixture, job, "not-switched");
        assert_eq!(refused["reason"], "source-basis-changed", "{refused}");
        assert_eq!(refused["switched"], false);
        assert_eq!(h.source_info(), original);
        assert_eq!(h.source_head(), source_head);
        assert_eq!(files(&h.fixture.source), src_after_change);
        assert_eq!(files(&destination), dst_before);
    }
}

//! Actual directory copy of two authored Saved CFR picture editions.
//! Only synthetic 2x2 AVI inputs, never native display.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use synvelis_player::picture::PictureFollower;
use synvelis_project::{
    AssetId, Command, ContentDigest, CounterIdGenerator, Project, ProjectController, ProjectId,
    ProjectOp,
    picture::{
        PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview,
        PtsInterval,
    },
    store::SnapshotEnvelope,
};
use synvelis_test_support::picture_avi::video_avi;

use super::{DirectoryBundleStore, ProjectStore, SavedState, SynvelisApp, backup};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let parent = fs::canonicalize(synvelis_test_support::test_tmp_dir()).unwrap();
        loop {
            let n = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("syn1781-picture-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("reserve fixture: {e}"),
            }
        }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn command(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn blob(root: &Path, digest: ContentDigest) -> PathBuf {
    root.join("media/blobs/sha256")
        .join(digest.to_string().strip_prefix("sha256:").unwrap())
}

fn add_original(c: &mut ProjectController, root: &Path, bytes: &[u8]) -> (AssetId, ContentDigest) {
    let digest = ContentDigest::sha256(bytes);
    let path = blob(root, digest);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    command(
        c,
        ProjectOp::RegisterAsset {
            digest: digest.to_string(),
        },
    );
    let id = *c.live().assets.keys().next_back().unwrap();
    (id, digest)
}

fn edition(
    asset: (AssetId, ContentDigest),
    frames: i64,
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
            asset_id: asset.0,
            asset_digest: asset.1,
            stream_id: 0,
            source_time_base: clock,
            source_in,
            duration,
            source_end: frames,
            vfr: None,
        })],
    }
}

#[derive(Clone, Copy)]
enum HistoricalFacts {
    Exact,
    WrongStream,
    WrongClock,
    WrongEnd,
    Vfr,
}

struct Fixture {
    source: PathBuf,
    old: (AssetId, ContentDigest),
    new: (AssetId, ContentDigest),
    old_bytes: Vec<u8>,
    new_bytes: Vec<u8>,
    first: SavedState,
    current: SavedState,
    first_project: Project,
    current_project: Project,
    controller: ProjectController,
    id: ProjectId,
}
impl Fixture {
    fn new(root: &Path, label: &str, facts: HistoricalFacts) -> Self {
        let id = ProjectId::new(0x1781);
        let source = root.join(label);
        let mut store = DirectoryBundleStore::create(&source).unwrap();
        let mut controller = ProjectController::new(
            Project::new(id, "picture backup"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let old_bytes = video_avi(1, 25, 4, 40_000, [0; 4]);
        let old = add_original(&mut controller, &source, &old_bytes);
        let mut picture = edition(old, 4, 0, 4, 4800);
        let PictureItem::Clip(clip) = &mut picture.items[0] else {
            unreachable!()
        };
        match facts {
            HistoricalFacts::Exact => {}
            HistoricalFacts::WrongStream => clip.stream_id = 2,
            HistoricalFacts::WrongClock => {
                picture.sequence_clock.den = 24;
                clip.source_time_base.den = 24;
            }
            HistoricalFacts::WrongEnd => clip.source_end = 5,
            HistoricalFacts::Vfr => clip.vfr = Some(vec![PtsInterval { start: 0, end: 4 }]),
        }
        PictureReview::prepare(&controller, Some(picture))
            .unwrap()
            .accept(&mut controller)
            .unwrap();
        let first = controller.save(&mut store).unwrap();
        let first_project = controller.live().clone();

        let new_bytes = video_avi(1, 25, 6, 40_000, [0; 4]);
        let new = add_original(&mut controller, &source, &new_bytes);
        PictureReview::prepare(&controller, Some(edition(new, 6, 1, 4, 1000)))
            .unwrap()
            .accept(&mut controller)
            .unwrap();
        command(
            &mut controller,
            ProjectOp::SetProjectName {
                name: "fixed current".into(),
            },
        );
        let current = controller.save(&mut store).unwrap();
        let current_project = controller.live().clone();
        command(
            &mut controller,
            ProjectOp::SetProjectName {
                name: "unsaved live".into(),
            },
        );
        Self {
            source,
            old,
            new,
            old_bytes,
            new_bytes,
            first,
            current,
            first_project,
            current_project,
            controller,
            id,
        }
    }
}

fn check_decoded_frame(c: &ProjectController, bytes: &[u8], sample: i64, pts: i64, red: u8) {
    let mut follower = PictureFollower::bind(c).unwrap();
    let request = follower.request(c, sample, 48_000).unwrap().unwrap();
    assert_eq!(request.target().source_tick, pts);
    let result = request.decode_avi(bytes.to_vec(), 64, &|| false).unwrap();
    follower.receive(c, result).unwrap();
    let frame = follower.present(c, sample, 48_000).unwrap().unwrap();
    assert_eq!(
        frame.pts(),
        ruviform_media_core::MediaTime::new(
            pts,
            ruviform_media_core::TimeBase::new(1, 25).unwrap(),
        )
    );
    assert_eq!(
        frame.plane(0).unwrap().row(0).unwrap()[..4],
        [red, 7, 3, 255]
    );
    assert!(c.live().clips.is_empty() && c.live().tracks.is_empty());
}

#[test]
fn picture_backup_keeps_current_historical_avi_and_actual_picture_frames() {
    let root = Temp::new();
    let f = Fixture::new(&root.0, "source", HistoricalFacts::Exact);
    let target = root.0.join("backup");
    let original_head = fs::read(f.source.join("HEAD")).unwrap();
    let live = f.controller.live().clone();
    let revision = f.controller.live_revision();
    let result = backup(&f.source, &target, f.id, &f.current, &|| false).unwrap();
    assert_eq!(result["state"], "verified");
    assert_eq!(result["profile"], "picture-saved-directory/1");
    assert_eq!(result["head"], f.current.head);
    assert_eq!(result["switched"], false);
    assert_eq!(fs::read(f.source.join("HEAD")).unwrap(), original_head);
    assert_eq!(fs::read(target.join("HEAD")).unwrap(), original_head);
    assert_eq!(f.controller.live(), &live);
    assert_eq!(f.controller.live_revision(), revision);
    let old = fs::read(blob(&target, f.old.1)).unwrap();
    let new = fs::read(blob(&target, f.new.1)).unwrap();
    assert_eq!(old, f.old_bytes);
    assert_eq!(new, f.new_bytes);
    assert_eq!(fs::read(blob(&f.source, f.old.1)).unwrap(), f.old_bytes);
    assert_eq!(fs::read(blob(&f.source, f.new.1)).unwrap(), f.new_bytes);

    // The actual copied local bundle, not the selected source path.
    fs::rename(&f.source, root.0.join("offline")).unwrap();
    let mut app = SynvelisApp::new(ruviform_ui::BackendReport::available(
        "picture-backup",
        "fixture".into(),
    ));
    let info = app.project_open(target.to_str().unwrap()).unwrap();
    assert_eq!(info["project_id"], f.id.to_tagged());
    assert_eq!(info["revision"], f.current.revision.0);
    assert_eq!(app.workspace().session().project(), &f.current_project);
    let copy = DirectoryBundleStore::open_existing(&target).unwrap();
    let mut current = ProjectController::new(
        Project::new(f.id, "placeholder"),
        Box::new(CounterIdGenerator::new(1)),
    );
    current.load(&copy).unwrap();
    assert_eq!(current.live(), &f.current_project);
    check_decoded_frame(&current, &new, 1000 + 3 * 1920, 4, 25);

    let historical: SnapshotEnvelope =
        serde_json::from_slice(&copy.read_snapshot(&f.first.head).unwrap()).unwrap();
    assert_eq!(historical.project, f.first_project);
    let historical =
        ProjectController::new(historical.project, Box::new(CounterIdGenerator::new(100)));
    check_decoded_frame(&historical, &old, 4800 + 3 * 1920, 3, 24);
}

#[test]
fn picture_backup_rechecks_both_copies_of_historical_media_after_head_publication() {
    let root = Temp::new();
    let f = Fixture::new(&root.0, "source", HistoricalFacts::Exact);
    for (kind, path) in [
        ("picture", blob(&f.source, f.old.1)),
        ("snapshot", f.source.join("snapshots").join(&f.first.head)),
    ] {
        let original = fs::read(&path).unwrap();
        let mut changed = original.clone();
        *changed.last_mut().unwrap() ^= 1;
        for at_source in [true, false] {
            let dest = root.0.join(format!("changed-{kind}-{at_source}"));
            let replace = if at_source {
                path.clone()
            } else {
                dest.join(path.strip_prefix(&f.source).unwrap())
            };
            let injected = std::cell::Cell::new(false);
            let result = backup(&f.source, &dest, f.id, &f.current, &|| {
                if dest.join("HEAD").is_file() && !injected.replace(true) {
                    fs::write(&replace, &changed).unwrap();
                }
                false
            });
            assert!(injected.get());
            let error = result.unwrap_err();
            assert_eq!(error.reason, "content-changed");
            assert!(error.destination_created);
            assert_eq!(fs::read(replace).unwrap(), changed);
            if at_source {
                fs::write(&path, &original).unwrap();
            }
        }
    }
}

#[test]
fn picture_backup_refuses_missing_or_corrupt_historical_original() {
    let root = Temp::new();
    let f = Fixture::new(&root.0, "source", HistoricalFacts::Exact);
    let head = fs::read(f.source.join("HEAD")).unwrap();
    let old = blob(&f.source, f.old.1);
    fs::remove_file(&old).unwrap();
    let target = root.0.join("missing");
    let failure = backup(&f.source, &target, f.id, &f.current, &|| false).unwrap_err();
    assert_eq!(failure.reason, "missing-or-nonregular-file");
    assert!(!target.join("HEAD").exists());
    let mut altered = f.old_bytes.clone();
    altered[0] ^= 1;
    fs::write(&old, &altered).unwrap();
    let target = root.0.join("corrupt");
    let failure = backup(&f.source, &target, f.id, &f.current, &|| false).unwrap_err();
    assert_eq!(failure.reason, "unqualified-picture-original");
    assert!(!target.join("HEAD").exists());
    assert_eq!(fs::read(&old).unwrap(), altered);
    assert_eq!(fs::read(f.source.join("HEAD")).unwrap(), head);
}

#[test]
fn picture_backup_refuses_unqualified_historical_stream_clock_end_or_vfr() {
    let root = Temp::new();
    for (i, facts) in [
        HistoricalFacts::WrongStream,
        HistoricalFacts::WrongClock,
        HistoricalFacts::WrongEnd,
        HistoricalFacts::Vfr,
    ]
    .into_iter()
    .enumerate()
    {
        let f = Fixture::new(&root.0, &format!("source-{i}"), facts);
        let target = root.0.join(format!("refusal-{i}"));
        let failure = backup(&f.source, &target, f.id, &f.current, &|| false).unwrap_err();
        assert_eq!(
            failure.reason, "unqualified-picture-original",
            "{failure:?}"
        );
        assert!(!target.join("HEAD").exists());
        assert_eq!(fs::read(blob(&f.source, f.old.1)).unwrap(), f.old_bytes);
        assert_eq!(fs::read(blob(&f.source, f.new.1)).unwrap(), f.new_bytes);
    }
}

#[test]
fn picture_backup_cancel_keeps_source_and_classic_fork_plan_is_read_only() {
    let root = Temp::new();
    let f = Fixture::new(&root.0, "source", HistoricalFacts::Exact);
    let original_head = fs::read(f.source.join("HEAD")).unwrap();
    let source = super::open_backup_source(&f.source).unwrap();
    let candidate = super::plan(
        &source,
        f.id,
        &f.current,
        Some(f.controller.live()),
        &|| false,
    )
    .unwrap();
    assert_eq!(candidate.profile.label(), "picture-saved-directory/1");
    assert_eq!(candidate.required_media.len(), 2);
    let target = root.0.join("cancelled");
    let failure = backup(&f.source, &target, f.id, &f.current, &|| target.exists()).unwrap_err();
    assert_eq!(failure.reason, "cancelled");
    assert!(!target.join("HEAD").exists());
    assert_eq!(fs::read(f.source.join("HEAD")).unwrap(), original_head);
    assert_eq!(fs::read(blob(&f.source, f.old.1)).unwrap(), f.old_bytes);
    assert_eq!(fs::read(blob(&f.source, f.new.1)).unwrap(), f.new_bytes);
}

#[path = "picture_profile_tests/matroska_backup.rs"]
mod matroska_backup;

//! Same-ID Stored picture archive using the existing native Matroska
//! selected-track reader, never a GPUI or playback claim.
use std::sync::atomic::AtomicBool;

use synvelis_player::matroska_picture::{
    MatroskaCfrStep, MatroskaTrackPin, VerifiedMatroskaPicture,
};

use super::*;

#[path = "../../../../synvelis-test-support/fixtures/native_cut_mkv.rs"]
mod native_cut_mkv;
use native_cut_mkv::mixed_native_mkv;

#[derive(Clone, Copy)]
enum MatroskaFacts {
    Exact,
    WrongOrdinal,
    WrongClock,
    WrongEnd,
    Vfr,
}

fn matroska_edition(asset: (AssetId, ContentDigest), facts: MatroskaFacts) -> PictureEditV1 {
    let mut result = edition(asset, 7, 5, 2, 1000);
    let PictureItem::Clip(clip) = &mut result.items[0] else {
        unreachable!()
    };
    clip.stream_id = 1;
    match facts {
        MatroskaFacts::Exact => {}
        // Video ordinal 0 exists but cannot satisfy the selected two-frame
        // source end. Never confuse ordinal with the on-wire TrackNumber.
        MatroskaFacts::WrongOrdinal => clip.stream_id = 0,
        MatroskaFacts::WrongClock => {
            result.sequence_clock.den = 30;
            clip.source_time_base.den = 30;
        }
        MatroskaFacts::WrongEnd => clip.source_end = 8,
        MatroskaFacts::Vfr => clip.vfr = Some(vec![PtsInterval { start: 5, end: 7 }]),
    }
    result
}

struct NativeFixture {
    id: ProjectId,
    source: PathBuf,
    controller: ProjectController,
    first: SavedState,
    current: SavedState,
    historical: Project,
    saved: Project,
    mkv: ContentDigest,
    avi: ContentDigest,
}
impl NativeFixture {
    fn new(root: &Path, label: &str, facts: MatroskaFacts, matroska_first: bool) -> Self {
        let id = ProjectId::new(0x1791);
        let source = root.join(label);
        let mut store = DirectoryBundleStore::create(&source).unwrap();
        let mut controller = ProjectController::new(
            Project::new(id, "native picture backup"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let mkv = add_original(&mut controller, &source, &mixed_native_mkv());
        let avi = add_original(
            &mut controller,
            &source,
            &video_avi(1, 25, 4, 40_000, [0; 4]),
        );
        let native = matroska_edition(mkv, facts);
        let classic = edition(avi, 4, 0, 4, 4800);
        let (first_edition, current_edition) = if matroska_first {
            (native, classic)
        } else {
            (classic, native)
        };
        PictureReview::prepare(&controller, Some(first_edition))
            .unwrap()
            .accept(&mut controller)
            .unwrap();
        let first = controller.save(&mut store).unwrap();
        let historical = controller.live().clone();
        PictureReview::prepare(&controller, Some(current_edition))
            .unwrap()
            .accept(&mut controller)
            .unwrap();
        command(
            &mut controller,
            ProjectOp::SetProjectName {
                name: "fixed native current".into(),
            },
        );
        let current = controller.save(&mut store).unwrap();
        let saved = controller.live().clone();
        command(
            &mut controller,
            ProjectOp::SetProjectName {
                name: "unsaved native live".into(),
            },
        );
        Self {
            id,
            source,
            controller,
            first,
            current,
            historical,
            saved,
            mkv: mkv.1,
            avi: avi.1,
        }
    }
}

fn native_reopened(root: &Path, project: &Project, digest: ContentDigest) {
    let picture = project.picture.as_ref().unwrap();
    let PictureItem::Clip(reference) = &picture.items[0] else {
        panic!()
    };
    assert_eq!(reference.asset_digest, digest);
    assert_eq!(reference.stream_id, 1);
    assert_eq!(
        (
            reference.source_in,
            reference.duration,
            reference.source_end
        ),
        (5, 2, 7)
    );
    let cancel = AtomicBool::new(false);
    let bytes = VerifiedMatroskaPicture::read(&root.join("media"), digest, &cancel).unwrap();
    let track = bytes
        .resolve_video_ordinal(reference.stream_id, &cancel)
        .unwrap();
    assert_eq!(
        track,
        MatroskaTrackPin {
            number: 7,
            uid: 901
        }
    );
    let grid = ruviform_media_core::TimeBase::new(
        reference.source_time_base.num,
        reference.source_time_base.den,
    )
    .unwrap();
    let mut reader = bytes.open_cfr(track, grid, &cancel).unwrap();
    let mut actual = Vec::new();
    let mut eof = false;
    for _ in 0..16 {
        match reader.step().unwrap() {
            MatroskaCfrStep::Progress => {}
            MatroskaCfrStep::Frame(frame) => {
                let plane = frame.source.plane(0).unwrap();
                actual.push((
                    frame.frame_index,
                    frame.source.pts().value(),
                    [plane.row(0).unwrap(), plane.row(1).unwrap()].concat(),
                ));
            }
            MatroskaCfrStep::End => {
                eof = true;
                break;
            }
        }
    }
    assert!(eof);
    assert_eq!(
        actual,
        [
            (5, 200_000_000, vec![20, 20, 230, 230]),
            (6, 240_000_000, vec![230, 230, 20, 20])
        ]
    );
    assert!(project.clips.is_empty() && project.tracks.is_empty());
}

#[test]
fn picture_backup_native_matroska_selected_current_and_historical_frames() {
    let root = Temp::new();
    for (i, native_first) in [false, true].into_iter().enumerate() {
        let f = NativeFixture::new(
            &root.0,
            &format!("source-{i}"),
            MatroskaFacts::Exact,
            native_first,
        );
        let target = root.0.join(format!("copy-{i}"));
        let head = fs::read(f.source.join("HEAD")).unwrap();
        let live = f.controller.live().clone();
        let revision = f.controller.live_revision();
        let receipt = backup(&f.source, &target, f.id, &f.current, &|| false).unwrap();
        assert_eq!(receipt["profile"], "picture-saved-directory/1");
        assert_eq!(receipt["state"], "verified");
        assert_eq!(receipt["head"], f.current.head);
        assert_eq!(receipt["switched"], false);
        assert_eq!(fs::read(target.join("HEAD")).unwrap(), head);
        assert_eq!(fs::read(f.source.join("HEAD")).unwrap(), head);
        assert_eq!(fs::read(blob(&target, f.mkv)).unwrap(), mixed_native_mkv());
        assert_eq!(
            fs::read(blob(&target, f.avi)).unwrap(),
            video_avi(1, 25, 4, 40_000, [0; 4])
        );
        assert_eq!(f.controller.live(), &live);
        assert_eq!(f.controller.live_revision(), revision);
        fs::rename(&f.source, root.0.join(format!("offline-{i}"))).unwrap();
        let copy = DirectoryBundleStore::open_existing(&target).unwrap();
        let historical: SnapshotEnvelope =
            serde_json::from_slice(&copy.read_snapshot(&f.first.head).unwrap()).unwrap();
        assert_eq!(historical.project, f.historical);
        let mut controller = ProjectController::new(
            Project::new(f.id, "placeholder"),
            Box::new(CounterIdGenerator::new(1)),
        );
        controller.load(&copy).unwrap();
        assert_eq!(controller.live(), &f.saved);
        // Native file/track read after actual source moved away. The other
        // edition still decodes with the actual classic picture follower.
        if native_first {
            native_reopened(&target, &historical.project, f.mkv);
            check_decoded_frame(
                &controller,
                &fs::read(blob(&target, f.avi)).unwrap(),
                4800 + 3 * 1920,
                3,
                24,
            );
        } else {
            native_reopened(&target, controller.live(), f.mkv);
            let historical =
                ProjectController::new(historical.project, Box::new(CounterIdGenerator::new(100)));
            check_decoded_frame(
                &historical,
                &fs::read(blob(&target, f.avi)).unwrap(),
                4800 + 3 * 1920,
                3,
                24,
            );
        }
        let mut app = SynvelisApp::new(ruviform_ui::BackendReport::available(
            "native-picture-backup",
            "fixture".into(),
        ));
        app.project_open(target.to_str().unwrap()).unwrap();
        assert_eq!(app.workspace().session().project(), &f.saved);
    }
}

#[test]
fn picture_backup_native_matroska_refuses_mismatched_historical_track_clock_end_and_vfr() {
    let root = Temp::new();
    for (i, facts) in [
        MatroskaFacts::WrongOrdinal,
        MatroskaFacts::WrongClock,
        MatroskaFacts::WrongEnd,
        MatroskaFacts::Vfr,
    ]
    .into_iter()
    .enumerate()
    {
        let f = NativeFixture::new(&root.0, &format!("source-{i}"), facts, true);
        let target = root.0.join(format!("refused-{i}"));
        let problem = backup(&f.source, &target, f.id, &f.current, &|| false).unwrap_err();
        assert_eq!(problem.reason, "unqualified-picture-original");
        assert!(!target.join("HEAD").exists());
        assert_eq!(
            fs::read(blob(&f.source, f.mkv)).unwrap(),
            mixed_native_mkv()
        );
    }
}

#[test]
fn picture_backup_native_matroska_missing_corrupt_original_never_publishes() {
    let root = Temp::new();
    let f = NativeFixture::new(&root.0, "source", MatroskaFacts::Exact, true);
    let path = blob(&f.source, f.mkv);
    let head = fs::read(f.source.join("HEAD")).unwrap();
    fs::remove_file(&path).unwrap();
    let target = root.0.join("missing");
    let problem = backup(&f.source, &target, f.id, &f.current, &|| false).unwrap_err();
    assert_eq!(problem.reason, "missing-or-nonregular-file");
    assert!(!target.join("HEAD").exists());
    let mut corrupted = mixed_native_mkv();
    corrupted[0] ^= 1;
    fs::write(&path, &corrupted).unwrap();
    let target = root.0.join("corrupt");
    let problem = backup(&f.source, &target, f.id, &f.current, &|| false).unwrap_err();
    assert_eq!(problem.reason, "unqualified-picture-original");
    assert!(!target.join("HEAD").exists());
    assert_eq!(fs::read(&path).unwrap(), corrupted);
    assert_eq!(fs::read(f.source.join("HEAD")).unwrap(), head);
}

#[test]
fn picture_save_as_refuses_mixed_classic_matroska_in_saved_or_live_before_create() {
    let root = Temp::new();
    for native_first in [false, true] {
        let f = NativeFixture::new(
            &root.0,
            &format!("refuse-native-{native_first}"),
            MatroskaFacts::Exact,
            native_first,
        );
        let original_head = fs::read(f.source.join("HEAD")).unwrap();
        let source = super::super::open_backup_source(&f.source).unwrap();
        let Err(failure) = super::super::plan(
            &source,
            f.id,
            &f.current,
            Some(f.controller.live()),
            &|| false,
        ) else {
            panic!(
                "a mixed classic AVI and native Matroska history must remain excluded from new-ID Save As"
            );
        };
        assert_eq!(failure.reason, "unsupported-project-profile");
        assert_eq!(fs::read(f.source.join("HEAD")).unwrap(), original_head);
        assert_eq!(
            ContentDigest::sha256(&fs::read(blob(&f.source, f.mkv)).unwrap()),
            f.mkv
        );
        assert_eq!(
            ContentDigest::sha256(&fs::read(blob(&f.source, f.avi)).unwrap()),
            f.avi
        );
    }
}

#[test]
fn picture_backup_rejects_later_historic_native_trim_before_first_actual_pts() {
    let root = Temp::new();
    let id = ProjectId::new(0x1931);
    let source = root.0.join("same-original");
    let mut store = DirectoryBundleStore::create(&source).unwrap();
    let mut controller = ProjectController::new(
        Project::new(id, "native selected trim witness"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let bytes = mixed_native_mkv();
    let asset = add_original(&mut controller, &source, &bytes);
    let good = matroska_edition(asset, MatroskaFacts::Exact);
    PictureReview::prepare(&controller, Some(good.clone()))
        .unwrap()
        .accept(&mut controller)
        .unwrap();
    controller.save(&mut store).unwrap();

    // Same digest, ordinal, clock and exclusive end, but this cut begins
    // before the actual selected first frame (index 5). The authored
    // model's bounds alone do not prove that source interval exists.
    let mut bad = good.clone();
    let PictureItem::Clip(reference) = &mut bad.items[0] else {
        unreachable!()
    };
    reference.source_in = 4;
    assert!(
        synvelis_player::matroska_picture::verify_saved_cfr_matroska_reference(
            reference,
            bytes.clone(),
            64,
            &|| false
        )
        .is_err()
    );
    PictureReview::prepare(&controller, Some(bad))
        .unwrap()
        .accept(&mut controller)
        .unwrap();
    controller.save(&mut store).unwrap();
    // Current valid picture must not hide the invalid older Saved cut.
    PictureReview::prepare(&controller, Some(good))
        .unwrap()
        .accept(&mut controller)
        .unwrap();
    let current = controller.save(&mut store).unwrap();
    let head = fs::read(source.join("HEAD")).unwrap();
    let target = root.0.join("refuse");
    let failed = backup(&source, &target, id, &current, &|| false).unwrap_err();
    assert_eq!(failed.reason, "unqualified-picture-original");
    assert!(!target.exists());
    assert_eq!(fs::read(source.join("HEAD")).unwrap(), head);
    assert_eq!(fs::read(blob(&source, asset.1)).unwrap(), bytes);

    let source_root = super::super::open_backup_source(&source).unwrap();
    let Err(failed) =
        super::super::plan(&source_root, id, &current, Some(controller.live()), &|| {
            false
        })
    else {
        panic!("new identity must not inherit the invalid historical native cut");
    };
    assert_eq!(failed.reason, "unqualified-picture-original");
    assert_eq!(fs::read(source.join("HEAD")).unwrap(), head);
}

#[test]
fn picture_backup_accepts_multiple_valid_native_trims_of_same_selected_original() {
    let root = Temp::new();
    let id = ProjectId::new(0x1932);
    let source = root.0.join("valid-same-original");
    let mut store = DirectoryBundleStore::create(&source).unwrap();
    let mut controller = ProjectController::new(
        Project::new(id, "native valid trim witnesses"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let bytes = mixed_native_mkv();
    let asset = add_original(&mut controller, &source, &bytes);
    for first in [5, 6] {
        let mut good = matroska_edition(asset, MatroskaFacts::Exact);
        let PictureItem::Clip(reference) = &mut good.items[0] else {
            unreachable!()
        };
        reference.source_in = first;
        reference.duration = 1;
        PictureReview::prepare(&controller, Some(good))
            .unwrap()
            .accept(&mut controller)
            .unwrap();
        controller.save(&mut store).unwrap();
    }
    let current = controller.saved().unwrap();
    let target = root.0.join("copy");
    let result = backup(&source, &target, id, current, &|| false).unwrap();
    assert_eq!(result["profile"], "picture-saved-directory/1");
    assert_eq!(fs::read(blob(&target, asset.1)).unwrap(), bytes);
    let source_root = super::super::open_backup_source(&source).unwrap();
    let fork = super::super::plan(&source_root, id, current, Some(controller.live()), &|| {
        false
    })
    .unwrap();
    assert!(matches!(
        fork.picture_fork_kind,
        Some(super::super::picture_profile::ForkPictureKind::NativeMatroska)
    ));
}

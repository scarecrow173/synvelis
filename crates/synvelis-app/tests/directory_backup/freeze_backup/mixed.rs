//! Existing `AppService` same-ID backup with real independent AVI and Freeze V1 proofs.
use super::*;

use synvelis_player::picture::PictureFollower;
use synvelis_project::picture::{
    PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview,
};
use synvelis_test_support::picture_avi::video_avi;

use crate::native_cut_mkv;

#[derive(Clone, Copy)]
enum PictureFacts {
    Exact,
    WrongStream,
    WrongClock,
    WrongEnd,
    Matroska,
}

struct PictureSave {
    digest: ContentDigest,
    head: String,
    sample: i64,
    pts: i64,
    red: u8,
}

fn saved_head(f: &Fixture) -> String {
    DirectoryBundleStore::open_existing(&f.source)
        .unwrap()
        .head()
        .unwrap()
        .unwrap()
}

fn edit_picture(app: &mut SynvelisApp, picture: Option<PictureEditV1>) {
    let session = app.workspace_mut().session_mut();
    let review = PictureReview::prepare(session.controller(), picture).unwrap();
    review.accept(session.controller_mut()).unwrap();
    session.notify_committed_change();
}

fn save_picture(f: &Fixture, first: bool, facts: PictureFacts) -> PictureSave {
    let (frames, source_in, origin, pts, red) = if first {
        (4, 0, 4800, 3, 24)
    } else {
        (6, 1, 1000, 4, 25)
    };
    let bytes = if matches!(facts, PictureFacts::Matroska) {
        native_cut_mkv::mixed_native_mkv()
    } else {
        video_avi(1, 25, u8::try_from(frames).unwrap(), 40_000, [0; 4])
    };
    let digest = ContentDigest::sha256(&bytes);
    let path = cas(&f.source, digest);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, &bytes).unwrap();
    let mut service = f.service.borrow_mut();
    let app = service.app_mut();
    op(
        app,
        ProjectOp::RegisterAsset {
            digest: digest.to_string(),
        },
    );
    let asset_id = *app
        .workspace()
        .session()
        .project()
        .assets
        .keys()
        .next_back()
        .unwrap();
    let mut clock = PictureClock { num: 1, den: 25 };
    let mut reference = PictureRef {
        asset_id,
        asset_digest: digest,
        stream_id: 0,
        source_time_base: clock,
        source_in,
        duration: 4,
        source_end: frames,
        vfr: None,
    };
    match facts {
        PictureFacts::Exact => {}
        PictureFacts::WrongStream => reference.stream_id = 2,
        PictureFacts::WrongClock => {
            clock.den = 24;
            reference.source_time_base = clock;
        }
        PictureFacts::WrongEnd => reference.source_end = frames + 1,
        PictureFacts::Matroska => {
            reference.stream_id = 1;
            reference.source_in = 5;
            reference.duration = 2;
            reference.source_end = 7;
        }
    }
    edit_picture(
        app,
        Some(PictureEditV1 {
            origin: PictureOrigin::Sample {
                frame: origin,
                rate: 48_000,
            },
            sequence_clock: clock,
            items: vec![PictureItem::Clip(reference)],
        }),
    );
    app.project_save().unwrap();
    PictureSave {
        digest,
        head: saved_head(f),
        sample: origin + 3 * 1920,
        pts,
        red,
    }
}

fn paired() -> (FrozenSaves, PictureSave, PictureSave) {
    let frozen = frozen_saves();
    let first = save_picture(&frozen.fixture, true, PictureFacts::Exact);
    let current = save_picture(&frozen.fixture, false, PictureFacts::Exact);
    (frozen, first, current)
}

fn assert_picture(c: &ProjectController, root: &Path, save: &PictureSave) {
    let mut follower = PictureFollower::bind(c).unwrap();
    let request = follower.request(c, save.sample, 48_000).unwrap().unwrap();
    assert_eq!(request.target().digest, save.digest);
    assert_eq!(request.target().source_tick, save.pts);
    let bytes = fs::read(cas(root, save.digest)).unwrap();
    let result = request.decode_avi(bytes, 64, &|| false).unwrap();
    follower.receive(c, result).unwrap();
    let frame = follower.present(c, save.sample, 48_000).unwrap().unwrap();
    assert_eq!(
        frame.pts(),
        ruviform_media_core::MediaTime::new(
            save.pts,
            ruviform_media_core::TimeBase::new(1, 25).unwrap(),
        )
    );
    assert_eq!(
        frame.plane(0).unwrap().row(0).unwrap()[..4],
        [save.red, 7, 3, 255]
    );
}

fn historic(dest: &Path, project_id: ProjectId, head: &str) -> ProjectController {
    let store = DirectoryBundleStore::open_existing(dest).unwrap();
    let saved = SnapshotResolver::new()
        .resolve_recovery(
            &store,
            &SnapshotLocator::Recovery {
                project_id,
                checkpoint: head.to_owned(),
            },
            &SnapshotCancel::new(),
            None,
        )
        .unwrap();
    ProjectController::new_at_revision(
        saved.projection.project().clone(),
        saved.projection.source_revision().unwrap(),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn assert_save_as_refused(f: &mut Fixture) {
    let target = f.root.0.join("mixed-new-id");
    let params = pending_params(f, &target);
    let refused =
        f.rt.dispatch_op("mixed-save-as", "syn.project.save_as.begin", params)
            .into_iter()
            .find_map(|event| {
                if let Event::Result {
                    id,
                    ok,
                    data,
                    error,
                } = event
                    && id == "mixed-save-as"
                {
                    assert!(!ok);
                    assert_eq!(data, None);
                    return error;
                }
                None
            })
            .expect("Save As must refuse the mixed authoring roots");
    assert_eq!(refused.message, "unsupported-project-profile");
    assert_eq!(refused.details.unwrap()["destination_created"], false);
    assert!(!target.exists());
}

fn verified_copy(f: Fixture) -> (OwnedRoot, PathBuf, SynvelisApp) {
    verified_copy_as(f, "picture-freeze-saved-directory/1")
}

fn verified_copy_as(mut f: Fixture, expected_profile: &str) -> (OwnedRoot, PathBuf, SynvelisApp) {
    let dest = f.root.0.join("mixed-copy");
    // Unsaved Live edits must never enter the fixed Saved copy.
    rename(f.service.borrow_mut().app_mut(), "unsaved mixed backup");
    let live = f.service.borrow().app().project_info();
    let project_before = f
        .service
        .borrow()
        .app()
        .workspace()
        .session()
        .project()
        .clone();
    let history: Vec<_> = f
        .service
        .borrow()
        .app()
        .workspace()
        .session()
        .controller()
        .history_states()
        .cloned()
        .collect();
    let before = files(&f.source);
    let params = f.params(&dest);
    let receipt = f.backup(params.clone()).unwrap();
    assert_eq!(receipt["state"], "verified");
    assert_eq!(receipt["profile"], expected_profile);
    assert_eq!(receipt["project_id"], params["project_id"]);
    assert_eq!(receipt["head"], params["expected_head"]);
    assert_eq!(receipt["saved_revision"], params["expected_saved_revision"]);
    assert_eq!(receipt["switched"], false);
    let mut expected = before.clone();
    assert_eq!(
        expected
            .remove("media/.synvelis-import-write.guard")
            .unwrap()
            .as_slice(),
        b""
    );
    assert_eq!(files(&dest), expected);
    assert_save_as_refused(&mut f);
    assert_eq!(f.params(&dest), params);
    assert_eq!(files(&f.source), before);
    assert_eq!(f.service.borrow().app().project_info(), live);
    assert_eq!(
        f.service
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
    assert_eq!(
        f.service.borrow().app().workspace().session().project(),
        &project_before
    );
    let Fixture {
        rt,
        service,
        root,
        source,
    } = f;
    drop(rt);
    drop(service);
    fs::rename(&source, root.0.join("source-offline")).unwrap();
    let mut reopened = make_app();
    let info = reopened.project_open(dest.to_str().unwrap()).unwrap();
    assert_eq!(info["project_id"], params["project_id"]);
    assert_eq!(info["revision"], params["expected_saved_revision"]);
    assert_eq!(files(&dest), expected);
    (root, dest, reopened)
}

#[test]
fn save_as_mixed_avi_and_freeze_reopen_with_the_original_offline() {
    let (frozen, _, picture) = paired();
    let (_root, dest, reopened) = fork_frozen(frozen);
    assert_picture(reopened.workspace().session().controller(), &dest, &picture);
}

#[test]
fn mixed_avi_freeze_same_saved_edition_and_history_reopen() {
    let (
        FrozenSaves {
            fixture,
            track,
            historical_head,
            historical,
            current,
            ..
        },
        first,
        picture,
    ) = paired();
    let (root, dest, reopened) = verified_copy(fixture);
    let c = reopened.workspace().session().controller();
    assert_eq!(c.live().frozen_tracks[&track], current);
    assert_picture(c, &dest, &picture);
    assert_pcm(c, &dest, track, 16, root.0.join("current.wav"));
    let past = historic(&dest, c.live().project_id, &first.head);
    assert_picture(&past, &dest, &first);
    assert_eq!(past.live().frozen_tracks[&track], current);
    assert_pcm(&past, &dest, track, 16, root.0.join("past-mixed.wav"));
    let frozen_only = historic(&dest, c.live().project_id, &historical_head);
    assert!(frozen_only.live().picture.is_none());
    assert_eq!(frozen_only.live().frozen_tracks[&track], historical);
    assert_pcm(
        &frozen_only,
        &dest,
        track,
        0,
        root.0.join("past-freeze.wav"),
    );
}

#[test]
fn mixed_history_picture_then_freeze_never_coexists_in_one_snapshot() {
    let mut picture = None;
    let FrozenSaves {
        fixture,
        track,
        historical_head,
        historical,
        current,
        ..
    } = frozen_saves_after(|f| {
        picture = Some(save_picture(f, true, PictureFacts::Exact));
        // The picture is historical only; no snapshot ever owns both.
        edit_picture(f.service.borrow_mut().app_mut(), None);
    });
    let picture = picture.unwrap();
    let (root, dest, reopened) = verified_copy(fixture);
    let c = reopened.workspace().session().controller();
    assert!(c.live().picture.is_none());
    assert_eq!(c.live().frozen_tracks[&track], current);
    assert_pcm(c, &dest, track, 16, root.0.join("current-only-freeze.wav"));
    let earlier_picture = historic(&dest, c.live().project_id, &picture.head);
    assert!(earlier_picture.live().frozen_tracks.is_empty());
    assert_picture(&earlier_picture, &dest, &picture);
    let earlier_frozen = historic(&dest, c.live().project_id, &historical_head);
    assert!(earlier_frozen.live().picture.is_none());
    assert_eq!(earlier_frozen.live().frozen_tracks[&track], historical);
    assert_pcm(
        &earlier_frozen,
        &dest,
        track,
        0,
        root.0.join("past-only-freeze.wav"),
    );
}

fn refusal(f: &mut Fixture, name: &str, reason: &str) {
    let before = files(&f.source);
    let live = f.service.borrow().app().project_info();
    let dest = f.root.0.join(name);
    let params = f.params(&dest);
    let error = f.backup(params).unwrap_err();
    assert_eq!(error.message, reason);
    let details = error.details.unwrap();
    assert_eq!(details["state"], "incomplete");
    assert_eq!(details["destination_created"], false);
    assert!(!dest.exists());
    assert_eq!(files(&f.source), before);
    assert_eq!(f.service.borrow().app().project_info(), live);
}

#[test]
fn mixed_requires_historical_picture_and_every_freeze_original_and_derived() {
    let (
        FrozenSaves {
            mut fixture,
            raw,
            historical,
            ..
        },
        first,
        _,
    ) = paired();
    for (name, digest) in [
        ("missing-avi", first.digest),
        ("missing-original", raw),
        ("missing-history-derived", historical.artifact_digest),
    ] {
        let blob = cas(&fixture.source, digest);
        let bytes = fs::read(&blob).unwrap();
        fs::remove_file(&blob).unwrap();
        refusal(&mut fixture, name, "missing-or-nonregular-file");
        fs::write(blob, bytes).unwrap();
    }
    let blob = cas(&fixture.source, first.digest);
    let bytes = fs::read(&blob).unwrap();
    let mut altered = bytes.clone();
    altered[0] ^= 1;
    fs::write(&blob, &altered).unwrap();
    refusal(&mut fixture, "corrupt-avi", "unqualified-picture-original");
    fs::write(blob, bytes).unwrap();
    let blob = cas(&fixture.source, historical.artifact_digest);
    let mut bytes = fs::read(&blob).unwrap();
    bytes[0] ^= 1;
    fs::write(blob, bytes).unwrap();
    refusal(
        &mut fixture,
        "corrupt-history-derived",
        "invalid-frozen-output",
    );
}

#[test]
fn mixed_refuses_wrong_historical_picture_metadata_or_known_matroska() {
    for facts in [
        PictureFacts::WrongStream,
        PictureFacts::WrongClock,
        PictureFacts::WrongEnd,
        PictureFacts::Matroska,
    ] {
        let FrozenSaves { mut fixture, .. } = frozen_saves();
        save_picture(&fixture, true, facts);
        save_picture(&fixture, false, PictureFacts::Exact);
        refusal(
            &mut fixture,
            "unsupported-history",
            if matches!(facts, PictureFacts::Matroska) {
                "unsupported-project-profile"
            } else {
                "unqualified-picture-original"
            },
        );
    }
}

#[test]
fn mixed_refuses_third_processor_root_even_with_exact_picture_and_freeze() {
    let (FrozenSaves { mut fixture, .. }, _, _) = paired();
    assert_third_processor_refused(&mut fixture);
}

fn assert_third_processor_refused(fixture: &mut Fixture) {
    {
        let mut service = fixture.service.borrow_mut();
        let app = service.app_mut();
        op(
            app,
            ProjectOp::AddTrack {
                name: "third processor root".into(),
            },
        );
        let track_id = *app
            .workspace()
            .session()
            .project()
            .tracks
            .keys()
            .next_back()
            .unwrap();
        if app
            .workspace()
            .session()
            .project()
            .routing
            .strip_of_track(track_id)
            .is_none()
        {
            op(app, ProjectOp::AddTrackStrip { track_id });
        }
        let strip_id = app
            .workspace()
            .session()
            .project()
            .routing
            .strip_of_track(track_id)
            .unwrap()
            .id;
        op(
            app,
            ProjectOp::InsertProcessor {
                strip_id,
                index: 0,
                name: "Opaque".into(),
                sidechain_input: false,
                binding: ProcessorBinding::Resolved(PluginRef {
                    descriptor: "org.synvelis.test.directory-backup-opaque".into(),
                    version: "0.1.0".into(),
                    capability_revision: 0,
                }),
            },
        );
        app.project_save().unwrap();
    }
    refusal(fixture, "third-root", "unsupported-project-profile");
}

#[test]
fn mixed_refuses_third_actual_native_smf_original_without_new_identity() {
    let (FrozenSaves { mut fixture, .. }, _, _) = paired();
    assert_third_native_smf_refused(&mut fixture);
}

fn assert_third_native_smf_refused(fixture: &mut Fixture) {
    let input = fixture.root.0.join("third-original.mid");
    // A non-musical text metadata event and EOT, genuine native SMPTE division.
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\xe3\x50MTrk\0\0\0\x0a\0\xff\x01\x01A\x81\x70\xff\x2f\0";
    fs::write(&input, bytes).unwrap();
    let imported = fixture
        .rt
        .dispatch_op(
            "mixed-import",
            "syn.project.import_smpte_smf",
            json!({
                "path": input,
                "absolute_origin": {"value": -137, "numerator": 1, "denominator": 1000},
            }),
        )
        .into_iter()
        .find_map(|event| {
            if let Event::Result {
                id,
                ok,
                data,
                error,
                ..
            } = event
                && id == "mixed-import"
            {
                assert!(ok, "{error:?}");
                return data;
            }
            None
        })
        .unwrap();
    assert_eq!(imported["state"], "registered-original");
    assert_eq!(imported["division_raw"], 0xe350);
    assert_eq!(
        fs::read(cas(&fixture.source, ContentDigest::sha256(bytes)))
            .unwrap()
            .as_slice(),
        bytes
    );
    fs::remove_file(&input).unwrap();
    fixture
        .service
        .borrow_mut()
        .app_mut()
        .project_save()
        .unwrap();
    refusal(fixture, "third-native-smf", "unsupported-project-profile");
}

#[path = "mixed/native_matroska.rs"]
mod native_matroska;

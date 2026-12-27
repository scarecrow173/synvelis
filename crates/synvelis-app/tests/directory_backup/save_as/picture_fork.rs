//! Current registered Save As service and a real selected classic AVI.
//! Reference images and ordinary PCM are synthetic fixture bytes.
use super::*;

use ruviform_audio_core::SampleFormat;
use synvelis_player::{
    EngineConfig,
    fixture::{fixture_sample_f32, wav_pcm16},
    picture::{PictureError, PictureFollower},
};
use synvelis_project::{
    AssetId, ClipExtent, ClipPlacement, ClipPlayback, ContentDigest, MediaDuration, MediaTimeValue,
    PlaybackMapping, Project, SnapshotEnvelope, SourceFrame, SourceRange, SourceState, TimeAnchor,
    picture::{
        PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview,
        PtsInterval,
    },
};
use synvelis_render::{
    ExportJob, ExportOutcome, ExportRequest, OfflineRenderSupport, OutputHooks, RenderSnapshot,
    TailPolicy, export,
};
use synvelis_test_support::picture_avi::video_avi;

const SAMPLE: i64 = 1000 + 3 * 1920;
const ENGINE: EngineConfig = EngineConfig {
    sample_rate: 48_000,
    channels: 2,
    block_frames: 64,
};

fn op(app: &mut SynvelisApp, operation: ProjectOp) {
    let session = app.workspace_mut().session_mut();
    session.apply(operation, session.revision()).unwrap();
}

fn blob(root: &Path, digest: ContentDigest) -> PathBuf {
    root.join("media/blobs/sha256")
        .join(digest.to_string().strip_prefix("sha256:").unwrap())
}

fn register(f: &Fixture, bytes: &[u8]) -> (AssetId, ContentDigest) {
    let digest = ContentDigest::sha256(bytes);
    let path = blob(&f.source, digest);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    let mut service = f.service.borrow_mut();
    let app = service.app_mut();
    op(
        app,
        ProjectOp::RegisterAsset {
            digest: digest.to_string(),
        },
    );
    (
        *app.workspace()
            .session()
            .project()
            .assets
            .keys()
            .next_back()
            .unwrap(),
        digest,
    )
}

fn add_audio(f: &Fixture) {
    let (asset_id, digest) = register(f, &wav_pcm16(2, 48_000, 64));
    let mut service = f.service.borrow_mut();
    let app = service.app_mut();
    op(
        app,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: digest.to_string(),
        },
    );
    let source_id = *app
        .workspace()
        .session()
        .project()
        .sources
        .keys()
        .next_back()
        .unwrap();
    op(
        app,
        ProjectOp::SetSourceState {
            source_id,
            state: SourceState::Verified,
        },
    );
    op(
        app,
        ProjectOp::AddTrack {
            name: "ordinary synthetic PCM".into(),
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
    op(app, ProjectOp::AddLane { track_id });
    let lane_id = app.workspace().session().project().tracks[&track_id].lane_ids[0];
    op(
        app,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(16, 1, 48_000).unwrap()),
            },
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(8).unwrap(),
                    SourceFrame::new(24).unwrap(),
                )
                .unwrap(),
            },
        },
    );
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

fn edit(f: &Fixture, next: PictureEditV1) {
    let mut service = f.service.borrow_mut();
    let c = service
        .app_mut()
        .workspace_mut()
        .session_mut()
        .controller_mut();
    PictureReview::prepare(c, Some(next))
        .unwrap()
        .accept(c)
        .unwrap();
}

fn establish_source_guard(f: &Fixture) {
    // Obtain and release the real cooperating writer guard *before*
    // recording source bytes, so the known empty lock file is not
    // mistaken for authored content or an unexpected copy side effect.
    let store = DirectoryBundleStore::open_existing(&f.source).unwrap();
    let lease = store
        .try_acquire_raw_asset_maintenance_lease()
        .unwrap()
        .unwrap();
    assert!(lease.still_ours());
    drop(lease);
}

fn setup() -> (Fixture, ContentDigest, ContentDigest) {
    let f = Fixture::new(false);
    add_audio(&f);
    let old = register(&f, &video_avi(1, 25, 4, 40_000, [0; 4]));
    edit(&f, edition(old, 4, 0, 4, 4800));
    f.service.borrow_mut().app_mut().project_save().unwrap();
    let new = register(&f, &video_avi(1, 25, 6, 40_000, [0; 4]));
    edit(&f, edition(new, 6, 1, 4, 1000));
    rename(
        f.service.borrow_mut().app_mut(),
        "unsaved picture replacement",
    );
    establish_source_guard(&f);
    (f, old.1, new.1)
}

fn assert_ordinary_pcm(app: &SynvelisApp, bundle: &Path, destination: PathBuf) {
    let snapshot =
        RenderSnapshot::freeze(app.workspace().session().controller(), bundle.join("media"));
    let request = ExportRequest {
        engine: ENGINE,
        range_start: 0,
        range_end: 16,
        tail: Some(TailPolicy::None),
        preroll: 0,
        destination,
        replace_existing: true,
        wire_format: SampleFormat::F32,
        inserts: Vec::new(),
        max_block: 64,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    };
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(|planes: &[Vec<f32>]| {
            planes.len() == 2
                && planes.iter().enumerate().all(|(ch, plane)| {
                    plane.len() == 16
                        && plane.iter().enumerate().all(|(frame, sample)| {
                            sample.to_bits() == fixture_sample_f32(ch, frame + 8).to_bits()
                        })
                })
        })),
        ..OutputHooks::default()
    };
    let outcome = export(&snapshot, &request, hooks, &ExportJob::new());
    let ExportOutcome::Completed { receipt } = outcome else {
        panic!("independent ordinary PCM export failed: {outcome:?}");
    };
    assert!(receipt.verified.reopened && receipt.verified.pcm_checked);
    assert_eq!(receipt.frozen_sources.len(), 0);
}

fn assert_independent_store(target: &Path, expected: &Project) {
    let store = DirectoryBundleStore::open_existing(target).unwrap();
    let head = store.head().unwrap().unwrap();
    let envelope: SnapshotEnvelope =
        serde_json::from_slice(&store.read_snapshot(&head).unwrap()).unwrap();
    assert_eq!(envelope.project_id, expected.project_id);
    assert_eq!(&envelope.project, expected);
    assert_eq!(fs::read_dir(target.join("snapshots")).unwrap().count(), 1);
    for forbidden in [
        "staging",
        ".git",
        "library-jobs.json",
        "plugin-state",
        "branch-content",
        "recording-reservation-retirements.json",
        "media/.synvelis-import-write.guard",
    ] {
        assert!(!target.join(forbidden).exists(), "{forbidden}");
    }
}

fn assert_actual_frame(app: &SynvelisApp, bundle: &Path, new: ContentDigest) {
    let c = app.workspace().session().controller();
    let bytes = fs::read(blob(bundle, new)).unwrap();
    assert_eq!(ContentDigest::sha256(&bytes), new);
    let mut follower = PictureFollower::bind(c).unwrap();
    let request = follower.request(c, SAMPLE, 48_000).unwrap().unwrap();
    assert_eq!(request.target().source_tick, 4);
    assert_eq!(request.target().digest, new);
    let result = request.decode_avi(bytes, 64, &|| false).unwrap();
    follower.receive(c, result).unwrap();
    let frame = follower.present(c, SAMPLE, 48_000).unwrap().unwrap();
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
#[allow(clippy::too_many_lines)] // One complete fixed Live -> verified copy -> explicit Adopt lifecycle.
fn save_as_classic_avi_fixed_live_adopts_once_and_reopens_picture_and_pcm_without_source() {
    let (mut f, old, new) = setup();
    let source_before = files(&f.source);
    let info = f.service.borrow().app().project_info();
    let (mut expected, history, mut old_follower, old_result) = {
        let service = f.service.borrow();
        let c = service.app().workspace().session().controller();
        let expected = c.live().clone();
        let saved = c.saved().unwrap();
        let source = DirectoryBundleStore::open_existing(&f.source).unwrap();
        let fixed: SnapshotEnvelope =
            serde_json::from_slice(&source.read_snapshot(&saved.head).unwrap()).unwrap();
        assert_eq!(
            fixed.project.picture,
            Some(edition(
                (
                    fixed
                        .project
                        .assets
                        .values()
                        .find(|a| a.digest == old.to_string())
                        .unwrap()
                        .id,
                    old
                ),
                4,
                0,
                4,
                4800,
            ))
        );
        assert_ne!(fixed.project.picture, expected.picture);
        let history = c.history_states().cloned().collect::<Vec<_>>();
        let follower = PictureFollower::bind(c).unwrap();
        let request = follower.request(c, SAMPLE, 48_000).unwrap().unwrap();
        let result = request
            .decode_avi(fs::read(blob(&f.source, new)).unwrap(), 64, &|| false)
            .unwrap();
        (expected, history, follower, result)
    };
    let edition_digest = expected.picture.as_ref().unwrap().identity().unwrap();
    let new_id = ProjectId::new(0x1717);
    expected.project_id = new_id;
    let dest = f.root.0.join("avi-copy");
    let stale_path = f.root.0.join("stale-copy");
    let stale_params = pending_params(&mut f, &stale_path);
    let job = begin(&mut f, &dest);
    let copy = wait_state(&mut f, job, "verified-copy");
    assert_eq!(copy["switched"], false);
    assert_eq!(copy["project_id"], new_id.to_tagged());
    assert_eq!(copy["source_project_id"], info["project_id"]);
    assert_eq!(copy["source_revision"], info["revision"]);
    assert_eq!(copy["saved_revision"], info["revision"]);
    assert_eq!(f.service.borrow().app().project_info(), info);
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
    assert_eq!(files(&f.source), source_before);
    assert_independent_store(&dest, &expected);
    for digest in [old, new] {
        assert_eq!(
            fs::read(blob(&dest, digest)).unwrap(),
            fs::read(blob(&f.source, digest)).unwrap()
        );
    }
    assert_eq!(
        call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap()["state"],
        "adopting"
    );
    assert_eq!(wait_state(&mut f, job, "switched")["switched"], true);
    {
        let service = f.service.borrow();
        let c = service.app().workspace().session().controller();
        assert_eq!(c.live(), &expected);
        assert_eq!(
            c.live().picture.as_ref().unwrap().identity().unwrap(),
            edition_digest
        );
        assert!(c.history_states().next().is_none());
        assert!(!c.has_recording_retirement_authority());
        assert_eq!(c.saved().unwrap().revision, c.live_revision());
        assert!(matches!(
            old_follower.request(c, SAMPLE, 48_000),
            Err(PictureError::Stale)
        ));
        assert_eq!(
            old_follower.receive(c, old_result),
            Err(PictureError::Stale)
        );
    }
    assert!(call(&mut f, "syn.project.save_as.begin", stale_params).is_err());
    assert!(!f.root.0.join("stale-copy").exists());
    assert_eq!(files(&f.source), source_before);

    fs::rename(&f.source, f.root.0.join("offline")).unwrap();
    assert!(!f.source.exists());
    let mut fresh = make_app();
    let opened = fresh.project_open(dest.to_str().unwrap()).unwrap();
    assert_eq!(opened["project_id"], new_id.to_tagged());
    assert_eq!(fresh.workspace().session().project(), &expected);
    assert_actual_frame(&fresh, &dest, new);
    assert_ordinary_pcm(&fresh, &dest, f.root.0.join("ordinary.wav"));
}

// Only the declared classic CFR reference is within the new profile.
// Every failed worker leaves the current owner and source bytes unchanged.
#[test]
fn save_as_classic_avi_refuses_unqualified_or_changed_live_original_before_create() {
    for case in ["stream", "clock", "end", "vfr", "missing", "corrupt"] {
        let (mut f, _, new) = setup();
        let mut next = f
            .service
            .borrow()
            .app()
            .workspace()
            .session()
            .project()
            .picture
            .clone()
            .unwrap();
        let PictureItem::Clip(clip) = &mut next.items[0] else {
            unreachable!()
        };
        match case {
            "stream" => clip.stream_id = 2,
            "clock" => {
                clip.source_time_base.den = 24;
                next.sequence_clock.den = 24;
            }
            "end" => clip.source_end = 7,
            "vfr" => clip.vfr = Some(vec![PtsInterval { start: 1, end: 5 }]),
            "missing" => fs::remove_file(blob(&f.source, new)).unwrap(),
            "corrupt" => {
                let mut bytes = fs::read(blob(&f.source, new)).unwrap();
                bytes[0] ^= 1;
                fs::write(blob(&f.source, new), bytes).unwrap();
            }
            _ => unreachable!(),
        }
        if !matches!(case, "missing" | "corrupt") {
            edit(&f, next);
        }
        let before = files(&f.source);
        let scope = f.service.borrow().app().project_info();
        let dest = f.root.0.join("refuse-live");
        let job = begin(&mut f, &dest);
        let outcome = wait_state(&mut f, job, "incomplete");
        let reason = if case == "missing" {
            "missing-or-nonregular-file"
        } else {
            "unqualified-picture-original"
        };
        assert_eq!(outcome["reason"], reason, "{case}: {outcome}");
        assert_eq!(outcome["destination_created"], false);
        assert!(!dest.exists());
        assert_eq!(f.service.borrow().app().project_info(), scope);
        assert_eq!(files(&f.source), before);
    }
}

#[test]
fn save_as_classic_avi_preserves_no_overwrite_cancel_and_stale_owner() {
    let (mut f, _, _) = setup();
    let original = f.service.borrow().app().project_info();
    let before = files(&f.source);
    let occupied = f.root.0.join("occupied");
    fs::create_dir(&occupied).unwrap();
    fs::write(occupied.join("keep"), b"existing unrelated directory").unwrap();
    let job = begin(&mut f, &occupied);
    let outcome = wait_state(&mut f, job, "incomplete");
    assert_eq!(outcome["reason"], "destination-exists");
    assert_eq!(outcome["destination_created"], false);
    assert_eq!(
        files(&occupied),
        BTreeMap::from([("keep".into(), b"existing unrelated directory".to_vec())])
    );

    let dest = f.root.0.join("cancel-copy");
    let job = begin(&mut f, &dest);
    wait_state(&mut f, job, "verified-copy");
    let cancelled = call(&mut f, "syn.project.save_as.cancel", json!({"job":job})).unwrap();
    assert_eq!(cancelled["state"], "not-switched");
    assert_eq!(cancelled["reason"], "cancelled");
    assert!(dest.join("HEAD").is_file());
    assert_eq!(f.service.borrow().app().project_info(), original);
    assert_eq!(files(&f.source), before);

    let dest = f.root.0.join("stale-copy");
    let job = begin(&mut f, &dest);
    wait_state(&mut f, job, "verified-copy");
    rename(f.service.borrow_mut().app_mut(), "changed after prepared");
    let changed = f.service.borrow().app().project_info();
    assert!(call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).is_err());
    assert_eq!(
        call(&mut f, "syn.project.save_as.status", json!({"job":job})).unwrap()["adoption_available"],
        false
    );
    assert_eq!(f.service.borrow().app().project_info(), changed);
    assert_eq!(files(&f.source), before);
}

#[test]
fn save_as_classic_avi_never_adopts_changed_destination_or_new_saved_head() {
    let (mut f, _, new) = setup();
    let dest = f.root.0.join("changed-target");
    let before = files(&f.source);
    let info = f.service.borrow().app().project_info();
    let job = begin(&mut f, &dest);
    wait_state(&mut f, job, "verified-copy");
    let mut wrong = fs::read(blob(&dest, new)).unwrap();
    wrong[0] ^= 1;
    fs::write(blob(&dest, new), &wrong).unwrap();
    call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).unwrap();
    let outcome = wait_state(&mut f, job, "not-switched");
    assert_eq!(outcome["reason"], "destination-content-changed");
    assert_eq!(f.service.borrow().app().project_info(), info);
    assert_eq!(files(&f.source), before);
    assert_eq!(fs::read(blob(&dest, new)).unwrap(), wrong);

    let dest = f.root.0.join("saved-head-changed");
    let job = begin(&mut f, &dest);
    wait_state(&mut f, job, "verified-copy");
    let head = fs::read(f.source.join("HEAD")).unwrap();
    f.service.borrow_mut().app_mut().project_save().unwrap();
    assert_ne!(fs::read(f.source.join("HEAD")).unwrap(), head);
    let changed = f.service.borrow().app().project_info();
    let source_after_save = files(&f.source);
    assert!(call(&mut f, "syn.project.save_as.adopt", json!({"job":job})).is_err());
    assert_eq!(f.service.borrow().app().project_info(), changed);
    assert_eq!(files(&f.source), source_after_save);
    assert!(dest.join("HEAD").is_file());
}

fn import_smpte(f: &mut Fixture) {
    let input = f.root.0.join("native-original.mid");
    // Real SMPTE metadata plus EOT; no music.
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\xe3\x50MTrk\0\0\0\x0a\0\xff\x01\x01A\x81\x70\xff\x2f\0";
    fs::write(&input, bytes).unwrap();
    let receipt = call(
        f,
        "syn.project.import_smpte_smf",
        json!({"path":input, "absolute_origin":{"value":-137,"numerator":1,"denominator":1000}}),
    )
    .unwrap();
    assert_eq!(receipt["state"], "registered-original");
    assert_eq!(
        fs::read(blob(&f.source, ContentDigest::sha256(bytes)))
            .unwrap()
            .as_slice(),
        bytes
    );
    fs::remove_file(input).unwrap();
}

#[test]
fn save_as_classic_avi_refuses_native_smf_in_live_or_saved_union() {
    // Live-only native SMF mixed with an otherwise qualified picture.
    let (mut f, _, _) = setup();
    import_smpte(&mut f);
    let before = files(&f.source);
    let info = f.service.borrow().app().project_info();
    let dest = f.root.0.join("live-native-mix");
    let params = pending_params(&mut f, &dest);
    let rejected = call(&mut f, "syn.project.save_as.begin", params).unwrap_err();
    assert_eq!(
        rejected.details.unwrap()["reason"],
        "unsupported-project-profile"
    );
    assert!(!dest.exists());
    assert_eq!(f.service.borrow().app().project_info(), info);
    assert_eq!(files(&f.source), before);

    // Native-only Saved history and a current classic Live picture: the
    // fixed source history still cannot qualify the mixed profile.
    let mut f = Fixture::new(false);
    import_smpte(&mut f);
    {
        let mut service = f.service.borrow_mut();
        let app = service.app_mut();
        app.project_save().unwrap();
        let session = app.workspace_mut().session_mut();
        assert!(session.undo().unwrap());
        assert_eq!(session.project().smpte_smf_imports.len(), 0);
    }
    let avi = register(&f, &video_avi(1, 25, 4, 40_000, [0; 4]));
    edit(&f, edition(avi, 4, 0, 4, 4800));
    establish_source_guard(&f);
    let before = files(&f.source);
    let info = f.service.borrow().app().project_info();
    let dest = f.root.0.join("historical-native-mix");
    let job = begin(&mut f, &dest);
    let rejected = wait_state(&mut f, job, "incomplete");
    assert_eq!(rejected["reason"], "unsupported-project-profile");
    assert_eq!(rejected["destination_created"], false);
    assert!(!dest.exists());
    assert_eq!(f.service.borrow().app().project_info(), info);
    assert_eq!(files(&f.source), before);
}

#[path = "picture_fork/native_matroska.rs"]
mod native_matroska;

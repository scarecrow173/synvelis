//! Explicit audio-clip placement through the actual headless app service.

use std::{fs, path::Path};

use super::*;
use sha2::{Digest as _, Sha256};
use synvelis_player::{
    HeadlessDriver, PumpPolicy,
    fixture::{fixture_sample_f32, wav_pcm16},
    lowering::{EngineConfig, SkippedPlayback, lower},
    resolver::{canonical_format, prepare},
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, LaneId, MediaDuration, MediaTimeValue,
    PlaybackMapping, ProjectOp, SourceFrame, SourceId, SourceRange, SourceState, TimeAnchor,
    TrackId,
};

fn add_target(app: &mut SynvelisApp, name: &str) -> (TrackId, LaneId) {
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::AddTrack { name: name.into() },
            session.revision(),
        )
        .unwrap();
    let track = *session.project().tracks.keys().next_back().unwrap();
    session
        .apply(ProjectOp::AddLane { track_id: track }, session.revision())
        .unwrap();
    (
        track,
        *session.project().tracks[&track].lane_ids.last().unwrap(),
    )
}

fn target_wire(track: TrackId, lane: LaneId, end: i64, rate: u32) -> Value {
    json!({
        "track_id": track.to_tagged(),
        "lane_id": lane.to_tagged(),
        "placement": ClipPlacement {
            anchor: TimeAnchor::Absolute(MediaTimeValue::new(5, 1, rate).unwrap()),
            extent: ClipExtent::Absolute(MediaDuration::new(7, 1, rate).unwrap()),
        },
        "playback": ClipPlayback {
            source_region: SourceRange::try_new(
                SourceFrame::new(2).unwrap(),
                SourceFrame::new(end).unwrap(),
            ).unwrap(),
            mapping: PlaybackMapping::Natural,
        },
    })
}

fn submit(app: &mut SynvelisApp, view: &str, id: u64, locator: &str, target: &Value) {
    action(
        app,
        view,
        json!({
            "action": "import.submit",
            "import_id": id,
            "locator": locator,
            "target": target,
            "allow_full_object": true,
        }),
    );
}

fn pick(app: &mut SynvelisApp, view: &str, filename: &str) -> String {
    let projected = proj(app, view);
    projected["state"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["display_name"] == filename)
        .unwrap()["locator"]
        .as_str()
        .unwrap()
        .to_string()
}

fn assert_original_pcm(app: &SynvelisApp, media: &Path, source: SourceId) {
    let project = app.workspace().session().project();
    let engine = EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 256,
    };
    let lowered = lower(
        project,
        &|id| canonical_format(project, id, media).ok(),
        &engine,
    );
    assert_eq!(lowered.playbacks.len(), 1, "{:?}", lowered.skipped);
    let binding = &lowered.playbacks[0];
    assert_eq!(
        (
            binding.window.engine_start,
            binding.window.engine_len,
            binding.window.source_start
        ),
        (5, 7, 2)
    );
    let reader = prepare(
        project,
        source,
        media,
        &ruviform_media_reader::PrefetchConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: 256,
            block_count: 8,
        },
    )
    .unwrap();
    let mut driver = HeadlessDriver::new(engine);
    driver.activate(&lowered, vec![reader]).unwrap();
    let pcm = driver.run(1, PumpPolicy::Every(1)).unwrap().pcm;
    assert_eq!(pcm.len(), 2);
    for (ch, plane) in pcm.iter().enumerate() {
        for (frame, &actual) in plane.iter().enumerate() {
            let expected = if (5..12).contains(&frame) {
                fixture_sample_f32(ch, 2 + frame - 5)
            } else {
                0.0
            };
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "frame {frame}, channel {ch}"
            );
        }
    }
}

fn setup(tag: &str, rate: u32) -> (SynvelisApp, std::path::PathBuf, std::path::PathBuf, Vec<u8>) {
    let bytes = wav_pcm16(2, rate, 17);
    let (mut app, root, bundle) =
        app_with_local_provider(tag, &[("take.wav", &bytes), ("bad.wav", b"not audio")]);
    app.project_new(bundle.to_str().unwrap(), Some(tag))
        .unwrap();
    (app, root, bundle, bytes)
}

fn counts(app: &SynvelisApp) -> (usize, usize, usize, usize) {
    let project = app.workspace().session().project();
    (
        project.assets.len(),
        project.sources.len(),
        project.clips.len(),
        project.applied_imports.len(),
    )
}

#[test]
#[allow(clippy::too_many_lines)] // one end-to-end import, replay, history and reopened playback
fn explicit_audio_placement_is_atomic_and_reopens_actual_pcm() {
    let (mut app, root, bundle, bytes) = setup("explicit-audio", 48_000);
    let (track, lane) = add_target(&mut app, "audio");
    let (other, other_lane) = add_target(&mut app, "untouched");
    let other_before = app.workspace().session().project().tracks[&other].clone();
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    let locator = pick(&mut app, &view, "take.wav");
    action(
        &mut app,
        &view,
        json!({"action":"entry.pin","locator":locator}),
    );
    assert_eq!(proj(&mut app, &view)["state"]["pin"]["state"], "pinned");
    let revision = app.workspace().session().revision().0;
    let before = counts(&app);
    let target = target_wire(track, lane, 9, 48_000);
    submit(&mut app, &view, 501, &locator, &target);
    let parked = wait_raw_commit_boundary(&app, &import_key(501));
    assert_eq!(parked["pending_commit"], true, "{parked}");
    assert_eq!(app.workspace().session().revision().0, revision);
    assert_eq!(counts(&app), before);
    let job = wait_job(&mut app, &import_key(501));
    assert_eq!(job["terminal"]["kind"], "committed-live", "{job}");
    assert_eq!(app.workspace().session().revision().0, revision + 1);
    assert_eq!(
        counts(&app),
        (before.0 + 1, before.1 + 1, before.2 + 1, before.3 + 1)
    );
    let source = SourceId::from_tagged(job["terminal"]["source_id"].as_str().unwrap()).unwrap();
    let project = app.workspace().session().project();
    assert_eq!(project.sources[&source].state, SourceState::Verified);
    assert_eq!(project.tracks[&other], other_before);
    assert_eq!(
        project.lanes[&other_lane].clip_ids,
        [] as [synvelis_project::ClipId; 0]
    );
    let clip = &project.clips[&project.lanes[&lane].clip_ids[0]];
    assert_eq!(clip.source_id, source);
    assert_eq!(clip.playback.source_region.start().value(), 2);
    assert_eq!(clip.playback.source_region.end().value(), 9);
    let digest = synvelis_library::ContentDigest::new(
        synvelis_library::DigestAlgorithm::Sha256,
        &Sha256::digest(&bytes),
    );
    let blob = bundle.join("media/blobs/sha256").join(digest.hex());
    assert_eq!(job["terminal"]["content_digest"], digest.hex());
    assert_eq!(
        job["terminal"]["byte_len"],
        u64::try_from(bytes.len()).unwrap()
    );
    assert_eq!(fs::read(&blob).unwrap(), bytes);
    assert_eq!(fs::read(root.join("take.wav")).unwrap(), bytes);
    assert_original_pcm(&app, &bundle.join("media"), source);

    {
        let session = app.workspace_mut().session_mut();
        assert!(session.undo().unwrap());
    }
    assert_eq!(counts(&app), before);
    {
        let session = app.workspace_mut().session_mut();
        assert!(session.redo().unwrap());
    }
    assert_original_pcm(&app, &bundle.join("media"), source);
    let replay_revision = app.workspace().session().revision();
    submit(&mut app, &view, 501, &locator, &target);
    let replay = wait_job(&mut app, &import_key(501));
    assert_eq!(replay["terminal"]["kind"], "committed-live", "{replay}");
    assert_eq!(replay["terminal"]["reused"], true);
    assert_eq!(app.workspace().session().revision(), replay_revision);
    let different_target = target_wire(other, other_lane, 9, 48_000);
    submit(&mut app, &view, 501, &locator, &different_target);
    let conflict = wait_job(&mut app, &import_key(501));
    assert_eq!(
        conflict["terminal"]["reason"], "integrity-conflict",
        "{conflict}"
    );
    assert_eq!(app.workspace().session().revision(), replay_revision);

    app.project_save().unwrap();
    drop(app);
    fs::remove_dir_all(&root).unwrap();
    fs::remove_dir_all(bundle.join("staging")).unwrap();
    let mut reopened = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    reopened.project_open(bundle.to_str().unwrap()).unwrap();
    assert_original_pcm(&reopened, &bundle.join("media"), source);
    assert_eq!(fs::read(blob).unwrap(), bytes);
    drop(reopened);
    fs::remove_dir_all(bundle.parent().unwrap()).unwrap();
}

#[test]
#[allow(clippy::too_many_lines)] // finite failure matrix against the same real provider and live writer
fn explicit_audio_rejects_bad_geometry_cancel_stale_and_changed_blob_without_commit() {
    let (mut app, root, bundle, bytes) = setup("audio-reject", 48_000);
    let (track, lane) = add_target(&mut app, "audio");
    let (other, _) = add_target(&mut app, "foreign target");
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    let take = pick(&mut app, &view, "take.wav");
    let bad = pick(&mut app, &view, "bad.wav");
    let target = target_wire(track, lane, 9, 48_000);
    let before = counts(&app);
    let revision = app.workspace().session().revision();
    for (id, locator, invalid, reason) in [
        (510, bad.as_str(), target.clone(), "invalid-media"),
        (
            511,
            take.as_str(),
            target_wire(track, lane, 18, 48_000),
            "invalid-media",
        ),
        (
            512,
            take.as_str(),
            target_wire(other, lane, 9, 48_000),
            "invalid-request",
        ),
    ] {
        submit(&mut app, &view, id, locator, &invalid);
        let terminal = wait_job(&mut app, &import_key(id));
        assert_eq!(terminal["terminal"]["kind"], "failed", "{terminal}");
        assert_eq!(terminal["terminal"]["reason"], reason, "{terminal}");
        assert_eq!(app.workspace().session().revision(), revision);
        assert_eq!(counts(&app), before);
    }
    submit(&mut app, &view, 513, &take, &target);
    let parked = wait_raw_commit_boundary(&app, &import_key(513));
    assert_eq!(parked["pending_commit"], true, "{parked}");
    action(
        &mut app,
        &view,
        json!({"action":"import.cancel", "import_id":513}),
    );
    let cancelled = wait_job(&mut app, &import_key(513));
    assert_eq!(cancelled["terminal"]["kind"], "cancelled", "{cancelled}");
    assert_eq!(app.workspace().session().revision(), revision);
    assert_eq!(counts(&app), before);

    submit(&mut app, &view, 514, &take, &target);
    let parked = wait_raw_commit_boundary(&app, &import_key(514));
    assert_eq!(parked["pending_commit"], true, "{parked}");
    let _ = add_target(&mut app, "move revision");
    let changed_revision = app.workspace().session().revision();
    let stale = wait_job(&mut app, &import_key(514));
    assert_eq!(stale["terminal"]["kind"], "stale-revision", "{stale}");
    assert_eq!(app.workspace().session().revision(), changed_revision);
    assert_eq!(counts(&app), before);

    submit(&mut app, &view, 515, &take, &target);
    let parked = wait_raw_commit_boundary(&app, &import_key(515));
    assert_eq!(parked["pending_commit"], true, "{parked}");
    let digest = synvelis_library::ContentDigest::new(
        synvelis_library::DigestAlgorithm::Sha256,
        &Sha256::digest(&bytes),
    );
    let blob = bundle.join("media/blobs/sha256").join(digest.hex());
    let mut changed = bytes.clone();
    changed[44] ^= 1;
    fs::write(&blob, &changed).unwrap();
    let mismatch = wait_job(&mut app, &import_key(515));
    assert_eq!(
        mismatch["terminal"]["reason"], "integrity-mismatch",
        "{mismatch}"
    );
    assert_eq!(app.workspace().session().revision(), changed_revision);
    assert_eq!(counts(&app), before);
    assert_eq!(fs::read(blob).unwrap(), changed);
    assert_eq!(fs::read(root.join("take.wav")).unwrap(), bytes);
    drop(app);
    fs::remove_dir_all(bundle.parent().unwrap()).unwrap();
}

#[test]
fn native_rate_is_verified_but_mismatched_engine_has_typed_skip() {
    let (mut app, root, bundle, bytes) = setup("audio-native-rate", 44_100);
    let (track, lane) = add_target(&mut app, "audio");
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    let take = pick(&mut app, &view, "take.wav");
    let target = target_wire(track, lane, 9, 44_100);
    submit(&mut app, &view, 520, &take, &target);
    let job = wait_job(&mut app, &import_key(520));
    assert_eq!(job["terminal"]["kind"], "committed-live", "{job}");
    let source = SourceId::from_tagged(job["terminal"]["source_id"].as_str().unwrap()).unwrap();
    let project = app.workspace().session().project();
    assert_eq!(project.sources[&source].state, SourceState::Verified);
    let media = bundle.join("media");
    let format = canonical_format(project, source, &media).unwrap();
    assert_eq!(format.sample_rate.get(), 44_100);
    let engine = EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 256,
    };
    let lowered = lower(
        project,
        &|id| canonical_format(project, id, &media).ok(),
        &engine,
    );
    assert!(lowered.playbacks.is_empty());
    assert!(lowered.skipped.iter().any(|item| matches!(
        item,
        SkippedPlayback::RateMismatch {
            source_rate: 44_100,
            ..
        }
    )));
    assert_eq!(fs::read(root.join("take.wav")).unwrap(), bytes);
    assert_eq!(counts(&app), (1, 1, 1, 1));
    drop(app);
    fs::remove_dir_all(bundle.parent().unwrap()).unwrap();
}

#[test]
fn restored_published_audio_requires_fresh_decode_before_live_commit() {
    use synvelis_library::{
        AssetProvider, LocalFolderProvider, PrincipalId, ProviderDescriptor, ProviderId,
        ProviderRegistry,
    };
    use synvelis_workspace::LibraryBackend;

    let (mut app, root, bundle, bytes) = setup("audio-restart", 48_000);
    let (track, lane) = add_target(&mut app, "audio");
    let view = open_view(&mut app);
    select_and_browse(&mut app, &view);
    let take = pick(&mut app, &view, "take.wav");
    let target = target_wire(track, lane, 9, 48_000);
    let before = counts(&app);
    let revision = app.workspace().session().revision();
    submit(&mut app, &view, 530, &take, &target);
    let parked = wait_raw_commit_boundary(&app, &import_key(530));
    assert_eq!(parked["pending_commit"], true, "{parked}");
    app.project_save().unwrap();
    drop(app);

    // No source file or staged payload survives, but the published
    // content-addressed blob and the exact manifest do.
    fs::remove_file(root.join("take.wav")).unwrap();
    let staging = synvelis_library::ImportStore::new(bundle.join("staging"), bundle.join("media"));
    fs::remove_file(
        staging
            .staging_dir(synvelis_project::ImportId::new(530))
            .join("source.bin"),
    )
    .unwrap();
    let provider = LocalFolderProvider::new(ProviderId::new(1), &root).unwrap();
    let mut registry = ProviderRegistry::new();
    registry
        .register(
            ProviderDescriptor {
                id: provider.id(),
                kind: provider.kind(),
                display_name: "local".into(),
            },
            Arc::new(provider),
        )
        .unwrap();
    let mut reopened = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    reopened.set_library_backend(LibraryBackend {
        registry: Arc::new(registry),
        principal: PrincipalId::new("test").unwrap(),
        cache: None,
    });
    reopened.project_open(bundle.to_str().unwrap()).unwrap();
    let restored = job(&mut reopened, &import_key(530)).unwrap();
    assert_eq!(restored["terminal"]["kind"], "recoverable", "{restored}");
    assert_eq!(restored["terminal"]["reason"], "decode-required");
    assert_eq!(reopened.workspace().session().revision(), revision);
    assert_eq!(counts(&reopened), before);
    let view = open_view(&mut reopened);
    action(
        &mut reopened,
        &view,
        json!({"action":"import.retry", "import_id":530}),
    );
    let committed = wait_job(&mut reopened, &import_key(530));
    assert_eq!(
        committed["terminal"]["kind"], "committed-live",
        "{committed}"
    );
    assert_eq!(reopened.workspace().session().revision().0, revision.0 + 1);
    let source =
        SourceId::from_tagged(committed["terminal"]["source_id"].as_str().unwrap()).unwrap();
    assert_original_pcm(&reopened, &bundle.join("media"), source);
    let digest = synvelis_library::ContentDigest::new(
        synvelis_library::DigestAlgorithm::Sha256,
        &Sha256::digest(&bytes),
    );
    assert_eq!(fs::read(staging.blob_path(&digest)).unwrap(), bytes);
    drop(reopened);
    fs::remove_dir_all(bundle.parent().unwrap()).unwrap();
}

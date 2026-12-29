//! Actual same-ID Saved backup of closed Freeze V1 current/history media.
use super::*;
use crate::save_as::pending_params;

use ruviform_audio_core::SampleFormat;
use synvelis_player::{
    EngineConfig,
    fixture::{fixture_sample_f32, wav_pcm16},
    freeze_wav::prepare_frozen_playback,
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, ContentDigest, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, ProjectController, SourceFrame, SourceRange, SourceState,
    TimeAnchor, TrackId,
    snapshot::{SnapshotCancel, SnapshotLocator, SnapshotResolver},
    track_freeze::FrozenTrack,
};
use synvelis_render::{
    ExportJob, ExportOutcome, ExportRequest, OfflineRenderSupport, OutputHooks, RenderSnapshot,
    TailPolicy, export,
};

const ENGINE: EngineConfig = EngineConfig {
    sample_rate: 48_000,
    channels: 2,
    block_frames: 64,
};

fn op(app: &mut SynvelisApp, operation: ProjectOp) {
    let session = app.workspace_mut().session_mut();
    session.apply(operation, session.revision()).unwrap();
}

fn cas(root: &Path, digest: ContentDigest) -> PathBuf {
    let text = digest.to_string();
    root.join("media/blobs/sha256")
        .join(text.strip_prefix("sha256:").unwrap())
}

fn region(offset: i64) -> ClipPlayback {
    ClipPlayback {
        mapping: PlaybackMapping::Natural,
        source_region: SourceRange::try_new(
            SourceFrame::new(offset).unwrap(),
            SourceFrame::new(offset + 16).unwrap(),
        )
        .unwrap(),
    }
}

struct FrozenSaves {
    fixture: Fixture,
    track: TrackId,
    raw: ContentDigest,
    historical: FrozenTrack,
    historical_head: String,
    current: FrozenTrack,
}

fn frozen_saves() -> FrozenSaves {
    frozen_saves_after(|_| {})
}

#[allow(clippy::too_many_lines)] // One authored current/historical Freeze setup.
fn frozen_saves_after(before_freeze: impl FnOnce(&Fixture)) -> FrozenSaves {
    let fixture = Fixture::new(false);
    before_freeze(&fixture);
    let bytes = wav_pcm16(2, 48_000, 64);
    let raw = ContentDigest::sha256(&bytes);
    let original = cas(&fixture.source, raw);
    fs::create_dir_all(original.parent().unwrap()).unwrap();
    fs::write(&original, &bytes).unwrap();
    let (track, historical, historical_head, current) = {
        let mut service = fixture.service.borrow_mut();
        let app = service.app_mut();
        op(
            app,
            ProjectOp::RegisterAsset {
                digest: raw.to_string(),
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
        op(
            app,
            ProjectOp::RegisterSource {
                asset_id,
                content_digest: raw.to_string(),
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
                name: "closed natural cut".into(),
            },
        );
        let track = *app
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
            .strip_of_track(track)
            .is_none()
        {
            op(app, ProjectOp::AddTrackStrip { track_id: track });
        }
        op(app, ProjectOp::AddLane { track_id: track });
        let lane_id = *app.workspace().session().project().tracks[&track]
            .lane_ids
            .last()
            .unwrap();
        op(
            app,
            ProjectOp::AddClip {
                lane_id,
                source_id,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, 48_000).unwrap()),
                    extent: ClipExtent::Absolute(MediaDuration::new(16, 1, 48_000).unwrap()),
                },
                playback: region(0),
            },
        );
        let clip = *app
            .workspace()
            .session()
            .project()
            .clips
            .keys()
            .next_back()
            .unwrap();
        let job = ExportJob::new();
        app.freeze_track(track, ENGINE, &job).unwrap();
        app.project_save().unwrap();
        let historical = app.workspace().session().project().frozen_tracks[&track].clone();
        let historical_head = DirectoryBundleStore::open_existing(&fixture.source)
            .unwrap()
            .head()
            .unwrap()
            .unwrap();

        app.unfreeze_track(track, &job).unwrap();
        op(
            app,
            ProjectOp::SetClipPlayback {
                clip_id: clip,
                playback: region(16),
            },
        );
        app.freeze_track(track, ENGINE, &job).unwrap();
        app.project_save().unwrap();
        let current = app.workspace().session().project().frozen_tracks[&track].clone();
        assert_ne!(historical.artifact_digest, current.artifact_digest);
        // Unfreeze deliberately retains ordinary derived media roots;
        // the old Frozen binding/facts now exist only in saved history.
        assert_ne!(historical.artifact_source, current.artifact_source);
        assert_eq!(
            app.workspace().session().project().sources[&historical.artifact_source].content_digest,
            historical.artifact_digest.to_string()
        );
        (track, historical, historical_head, current)
    };
    assert_eq!(fs::read(original).unwrap(), bytes);
    FrozenSaves {
        fixture,
        track,
        raw,
        historical,
        historical_head,
        current,
    }
}

// Actual existing frozen playback reader and ordinary reopened export,
// with sample values independent of the producer, from the fixture PCM16.
fn assert_pcm(
    controller: &ProjectController,
    root: &Path,
    track: TrackId,
    offset: usize,
    dest: PathBuf,
) {
    let project = controller.live();
    let binding = &project.frozen_tracks[&track];
    let media = root.join("media");
    let job = ExportJob::new();
    let ready = prepare_frozen_playback(project, binding, &media, &job.cancel).unwrap();
    assert_eq!(
        ready.missing_originals(),
        &[] as &[synvelis_project::SourceId]
    );
    let mut reader = ready.into_reader().unwrap();
    let mut pcm = [[0.0_f32; 16]; 2];
    let [left, right] = &mut pcm;
    assert_eq!(
        reader.read_planar(&mut [left, right], 16).unwrap().frames,
        16
    );
    for (channel, plane) in pcm.iter().enumerate() {
        for (frame, sample) in plane.iter().enumerate() {
            assert_eq!(
                sample.to_bits(),
                fixture_sample_f32(channel, frame + offset).to_bits()
            );
        }
    }
    let snapshot = RenderSnapshot::freeze(controller, &media);
    let request = ExportRequest {
        engine: ENGINE,
        range_start: 0,
        range_end: 16,
        tail: Some(TailPolicy::None),
        preroll: 0,
        destination: dest,
        replace_existing: true,
        wire_format: SampleFormat::F32,
        inserts: Vec::new(),
        max_block: 64,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    };
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(move |planes: &[Vec<f32>]| {
            planes.len() == 2
                && planes.iter().enumerate().all(|(channel, plane)| {
                    plane.len() == 16
                        && plane.iter().enumerate().all(|(frame, sample)| {
                            sample.to_bits()
                                == fixture_sample_f32(channel, frame + offset).to_bits()
                        })
                })
        })),
        ..OutputHooks::default()
    };
    let receipt = match export(&snapshot, &request, hooks, &job) {
        ExportOutcome::Completed { receipt } => receipt,
        error => panic!("copied Frozen export must complete: {error:?}"),
    };
    assert!(receipt.verified.reopened && receipt.verified.pcm_checked);
    assert_eq!(receipt.frozen_sources.len(), 1);
    assert_eq!(receipt.source_map.playback_bindings.len(), 1);
}

#[test]
fn save_as_rebinds_freeze_v1_and_plays_verified_pcm_after_the_source_goes_offline() {
    let _ = fork_frozen(frozen_saves());
}

fn fork_frozen(frozen: FrozenSaves) -> (OwnedRoot, PathBuf, SynvelisApp) {
    use crate::save_as::wire;
    let FrozenSaves {
        mut fixture,
        track,
        current,
        raw,
        ..
    } = frozen;
    rename(
        fixture.service.borrow_mut().app_mut(),
        "unsaved with Freeze",
    );
    let before = files(&fixture.source);
    let original = fixture.service.borrow().app().project_info();
    let target = fixture.root.0.join("forked-freeze");
    let job = wire::begin_migration(&mut fixture.rt, &target);
    let verified = wire::wait(&mut fixture.rt, &fixture.service, job, "verified-copy");
    assert_eq!(fixture.service.borrow().app().project_info(), original);
    assert_eq!(files(&fixture.source), before);
    for digest in [raw, current.artifact_digest] {
        assert_eq!(
            fs::read(cas(&target, digest)).unwrap(),
            fs::read(cas(&fixture.source, digest)).unwrap()
        );
    }
    wire::call(
        &mut fixture.rt,
        "syn.project.save_as.adopt",
        json!({"job":job}),
    )
    .unwrap();
    wire::wait(&mut fixture.rt, &fixture.service, job, "switched");
    assert_eq!(files(&fixture.source), before);
    fs::rename(&fixture.source, fixture.root.0.join("original-offline")).unwrap();
    let mut app = make_app();
    let opened = app.project_open(target.to_str().unwrap()).unwrap();
    assert_eq!(opened["project_id"], verified["project_id"]);
    assert_eq!(opened["name"], "unsaved with Freeze");
    let controller = app.workspace().session().controller();
    let binding = &controller.live().frozen_tracks[&track];
    assert_eq!(binding.cut.project, controller.live().project_id);
    assert_ne!(binding.cut.project, current.cut.project);
    assert_ne!(binding.authoring, current.authoring);
    assert_ne!(binding.recipe, current.recipe);
    assert_eq!(binding.output, current.output);
    assert_eq!(binding.inputs, current.inputs);
    assert_pcm(
        controller,
        &target,
        track,
        16,
        fixture.root.0.join("fork.wav"),
    );
    (fixture.root, target, app)
}

#[test]
#[allow(clippy::too_many_lines)] // Actual saved current/historical Freeze backup lifecycle.
fn directory_backup_frozen_current_and_historic_pcm_reopen_exact() {
    let FrozenSaves {
        mut fixture,
        track,
        raw,
        historical,
        historical_head,
        current,
    } = frozen_saves();
    let dest = fixture.root.0.join("frozen-backup");
    let original = files(&fixture.source);
    let live = fixture.service.borrow().app().project_info();
    let params = fixture.params(&dest);
    let receipt = fixture.backup(params.clone()).unwrap();
    assert_eq!(receipt["state"], "verified");
    assert_eq!(receipt["profile"], "freeze-saved-directory/1");
    assert_eq!(receipt["project_id"], params["project_id"]);
    assert_eq!(receipt["head"], params["expected_head"]);
    assert_eq!(receipt["switched"], false);
    let copied = files(&dest);
    // The existing ordinary backup inventory excludes the transient
    // import-write marker, not any authored source or saved object.
    assert_eq!(
        original["media/.synvelis-import-write.guard"].as_slice(),
        b""
    );
    assert!(!copied.contains_key("media/.synvelis-import-write.guard"));
    let expected_names: Vec<_> = original
        .keys()
        .filter(|name| name.as_str() != "media/.synvelis-import-write.guard")
        .collect();
    assert_eq!(copied.keys().collect::<Vec<_>>(), expected_names);
    for (name, bytes) in &copied {
        assert!(
            original.get(name) == Some(bytes),
            "copied bytes differ: {name}"
        );
    }
    for digest in [raw, historical.artifact_digest, current.artifact_digest] {
        assert_eq!(
            fs::read(cas(&dest, digest)).unwrap(),
            fs::read(cas(&fixture.source, digest)).unwrap()
        );
    }
    assert_eq!(files(&fixture.source), original);
    assert_eq!(fixture.service.borrow().app().project_info(), live);
    // The legacy request lacks approval to rebind Project-owned Freeze cuts.
    let save_as = fixture.root.0.join("freeze-without-migration");
    let save_as_params = pending_params(&mut fixture, &save_as);
    let refused = fixture
        .rt
        .dispatch_op(
            "freeze-save-as",
            "syn.project.save_as.begin",
            save_as_params,
        )
        .into_iter()
        .find_map(|event| {
            if let Event::Result {
                id,
                ok,
                data,
                error,
            } = event
                && id == "freeze-save-as"
            {
                assert!(!ok);
                assert_eq!(data, None);
                return error;
            }
            None
        })
        .expect("Freeze migration requires explicit approval");
    assert_eq!(refused.code, "service_error");
    assert_eq!(refused.message, "unsupported-project-profile");
    let details = refused.details.unwrap();
    assert_eq!(details["reason"], "unsupported-project-profile");
    assert_eq!(details["destination_created"], false);
    assert_eq!(details["state"], "incomplete");
    assert!(!save_as.exists());
    assert_eq!(files(&fixture.source), original);
    assert_eq!(fixture.service.borrow().app().project_info(), live);

    let Fixture {
        rt,
        service,
        root,
        source,
    } = fixture;
    drop(rt);
    drop(service);
    fs::rename(&source, root.0.join("source-offline")).unwrap();
    let mut reopened = make_app();
    let info = reopened.project_open(dest.to_str().unwrap()).unwrap();
    assert_eq!(info["project_id"], params["project_id"]);
    let controller = reopened.workspace().session().controller();
    assert_eq!(controller.live().frozen_tracks[&track], current);
    assert_pcm(controller, &dest, track, 16, root.0.join("current.wav"));

    let store = DirectoryBundleStore::open_existing(&dest).unwrap();
    let saved = SnapshotResolver::new()
        .resolve_recovery(
            &store,
            &SnapshotLocator::Recovery {
                project_id: controller.live().project_id,
                checkpoint: historical_head,
            },
            &SnapshotCancel::new(),
            None,
        )
        .unwrap();
    let historic = ProjectController::new_at_revision(
        saved.projection.project().clone(),
        saved.projection.source_revision().unwrap(),
        Box::new(CounterIdGenerator::new(1)),
    );
    assert_eq!(historic.live().frozen_tracks[&track], historical);
    assert_pcm(&historic, &dest, track, 0, root.0.join("historical.wav"));
    assert_eq!(files(&dest), copied);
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
fn directory_backup_frozen_requires_all_original_and_derived_bytes() {
    let FrozenSaves {
        mut fixture,
        raw,
        historical,
        current,
        ..
    } = frozen_saves();
    for (name, digest, reason) in [
        ("original", raw, "invalid-frozen-original"),
        (
            "history-derived",
            historical.artifact_digest,
            "invalid-frozen-output",
        ),
        (
            "current-derived",
            current.artifact_digest,
            "invalid-frozen-output",
        ),
    ] {
        let blob = cas(&fixture.source, digest);
        let bytes = fs::read(&blob).unwrap();
        fs::remove_file(&blob).unwrap();
        refusal(
            &mut fixture,
            &format!("missing-{name}"),
            "missing-or-nonregular-file",
        );
        let mut corrupt = bytes.clone();
        *corrupt.last_mut().unwrap() ^= 1;
        fs::write(&blob, corrupt).unwrap();
        refusal(&mut fixture, &format!("corrupt-{name}"), reason);
        fs::write(blob, bytes).unwrap();
    }
}

#[test]
fn directory_backup_refuses_foreign_freeze_owner_even_with_identical_pcm() {
    let FrozenSaves {
        mut fixture,
        track,
        current,
        ..
    } = frozen_saves();
    let (_root, _, foreign) = fork_frozen(frozen_saves());
    let other = &foreign.workspace().session().project().frozen_tracks[&track];
    assert_ne!(other.cut.project, current.cut.project);
    assert_eq!(other.output, current.output);
    let head = DirectoryBundleStore::open_existing(&fixture.source)
        .unwrap()
        .head()
        .unwrap()
        .unwrap();
    let file = fixture.source.join("snapshots").join(head);
    let mut snapshot: synvelis_project::SnapshotEnvelope =
        serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    snapshot.project.frozen_tracks.insert(track, other.clone());
    fs::write(file, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    refusal(&mut fixture, "foreign-cut", "invalid-snapshot");
}

#[test]
fn directory_backup_unfreezes_with_original_clips_and_saved_fader_automation() {
    use synvelis_project::{
        AutomationPoint, AutomationRegion, BeatPoint, BeatRange, ConflictPolicy, ControlOwner,
        Interpolation, ParameterRole,
    };
    let FrozenSaves {
        fixture,
        track,
        current,
        ..
    } = frozen_saves();
    let mut expected = {
        let mut service = fixture.service.borrow_mut();
        let app = service.app_mut();
        let project = app.workspace().session().project();
        let strip = project.routing.strip_of_track(track).unwrap().id;
        let target = project
            .control
            .targets
            .values()
            .find(|t| t.owner == ControlOwner::Strip(strip) && t.role == ParameterRole::Fader)
            .unwrap()
            .id;
        op(app, ProjectOp::AddAutomationLane { target });
        let lane = *app
            .workspace()
            .session()
            .project()
            .control
            .lanes
            .keys()
            .next_back()
            .unwrap();
        let start = BeatPoint::new(0, 1).unwrap();
        op(
            app,
            ProjectOp::WriteAutomationRegion {
                lane,
                region: AutomationRegion {
                    range: BeatRange::try_new(start, BeatPoint::new(1, 1).unwrap()).unwrap(),
                    interpolation: Interpolation::Linear,
                    points: vec![AutomationPoint {
                        pos: start,
                        value: 0.5,
                    }],
                },
                policy: ConflictPolicy::Replace,
            },
        );
        app.project_save().unwrap();
        app.workspace().session().project().clone()
    };
    let (_root, dest, mut reopened) = mixed::verified_copy_as(fixture, "freeze-saved-directory/1");
    assert_eq!(reopened.workspace().session().project(), &expected);
    assert_eq!(expected.frozen_tracks.remove(&track), Some(current));
    let before = files(&dest);
    reopened.unfreeze_track(track, &ExportJob::new()).unwrap();
    assert_eq!(reopened.workspace().session().project(), &expected);
    assert_eq!(files(&dest), before);
}

#[path = "freeze_backup/mixed.rs"]
mod mixed;

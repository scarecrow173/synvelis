//! Existing Arrangement composite adopt through the headless App command and real PCM.
use super::*;
use std::fs;

use ruviform_audio_core::SampleFormat;
use synvelis_app::{SessionEngineConfig, SessionRoutingEngine};
use synvelis_player::{
    EngineConfig, PumpPolicy,
    fixture::{fixture_sample_f32, wav_pcm16},
};
use synvelis_project::{
    ClipId, ContentDigest, ControlOwner, LaneId, MusicalRange, ParameterRole, SourceId,
    SourceState, TrackId,
    variant::{ArrangementAdapter, ArrangementDomainMask},
};
use synvelis_render::{
    ExportJob, ExportOutcome, ExportRequest, OfflineRenderSupport, OutputHooks, RenderSnapshot,
    TailPolicy, export,
};
use synvelis_workspace::{EnginePort, ProjectSession};

const ENGINE: EngineConfig = EngineConfig {
    sample_rate: 48_000,
    channels: 2,
    block_frames: 64,
};
const END: usize = 400;
const LIVE_FRAMES: usize = 448;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn register_audio(app: &mut SynvelisApp, media: &Path, bytes: &[u8]) -> (SourceId, PathBuf) {
    let digest = ContentDigest::sha256(bytes).to_string();
    let path = media
        .join("blobs/sha256")
        .join(digest.strip_prefix("sha256:").unwrap());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    apply_op(
        app,
        ProjectOp::RegisterAsset {
            digest: digest.clone(),
        },
    );
    let asset = *app
        .workspace()
        .session()
        .project()
        .assets
        .keys()
        .next_back()
        .unwrap();
    apply_op(
        app,
        ProjectOp::RegisterSource {
            asset_id: asset,
            content_digest: digest,
        },
    );
    let source = *app
        .workspace()
        .session()
        .project()
        .sources
        .keys()
        .next_back()
        .unwrap();
    apply_op(
        app,
        ProjectOp::SetSourceState {
            source_id: source,
            state: SourceState::Verified,
        },
    );
    (source, path)
}

fn add_track(app: &mut SynvelisApp, name: &str) -> (TrackId, LaneId) {
    apply_op(app, ProjectOp::AddTrack { name: name.into() });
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
        apply_op(app, ProjectOp::AddTrackStrip { track_id: track });
    }
    apply_op(app, ProjectOp::AddLane { track_id: track });
    let project = app.workspace().session().project();
    let lane = *project.tracks[&track].lane_ids.last().unwrap();
    let strip = project.routing.strip_of_track(track).unwrap().id;
    let fader = project
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Strip(strip) && target.role == ParameterRole::Fader
        })
        .unwrap()
        .id;
    apply_op(
        app,
        ProjectOp::SetParameterBase {
            target: fader,
            value: 0.5,
        },
    );
    (track, lane)
}

fn add_clip(
    app: &mut SynvelisApp,
    lane: LaneId,
    source: SourceId,
    tick: i64,
    offset: i64,
) -> ClipId {
    apply_op(
        app,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(tick)),
                extent: ClipExtent::Musical(MusicalDuration::new(2).unwrap()),
            },
            playback: ClipPlayback {
                mapping: PlaybackMapping::Natural,
                source_region: SourceRange::try_new(
                    SourceFrame::new(offset).unwrap(),
                    SourceFrame::new(offset + 50).unwrap(),
                )
                .unwrap(),
            },
        },
    );
    *app.workspace()
        .session()
        .project()
        .clips
        .keys()
        .next_back()
        .unwrap()
}

// Independent PCM math: at the fixed 120 BPM / PPQN960 map, two ticks
// are 50 exact 48k frames. The selected and foreign tracks each have
// fader 0.5. No graph plan or render output feeds this oracle.
fn expected(adopted: bool, frames: usize) -> Vec<Vec<f32>> {
    let mut windows = vec![(100, 50), (150, 150), (25, 200), (350, 250)];
    if adopted {
        windows.push((200, 100)); // B1 moves; A1 muted.
    } else {
        windows.extend([(0, 0), (50, 100)]);
    }
    (0..2)
        .map(|channel| {
            (0..frames)
                .map(|frame| {
                    windows.iter().fold(0.0f32, |mix, &(start, offset)| {
                        if (start..start + 50).contains(&frame) {
                            mix + 0.5 * fixture_sample_f32(channel, offset + frame - start)
                        } else {
                            mix
                        }
                    })
                })
                .collect()
        })
        .collect()
}

fn verify_pcm(session: &ProjectSession, media: &Path, path: PathBuf, adopted: bool) {
    // Exercise the actual product revision-to-routing graph preparation
    // from frame zero for each state, not a mock publish callback or a
    // physical device/continuous graph-switch timing measurement.
    let mut engine = SessionRoutingEngine::new(SessionEngineConfig {
        media_root: media.to_owned(),
        engine: ENGINE,
        prefetch: ruviform_media_reader::PrefetchConfig {
            channels: 2,
            sample_rate: 48_000,
            block_frames: 64,
            block_count: 8,
        },
        budget: synvelis_project::BuildBudget {
            max_nodes: 4096,
            max_connections: 16384,
            max_frames: 64,
        },
        mode: synvelis_project::BuildMode::Realtime,
        runtime_instance: synvelis_project::RuntimeInstanceId(1),
        device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    });
    engine.on_project_revision_for_owner(
        session.project(),
        session.revision(),
        &session.controller().baseline_identity(),
    );
    let count = if adopted { 5 } else { 6 };
    assert!(engine.last_prepare_error().is_none());
    let map = engine.source_map().unwrap();
    assert_eq!(map.project_revision, session.revision());
    assert_eq!(map.playback_bindings.len(), count);
    let actual = engine.run(7, PumpPolicy::Every(1)).unwrap().pcm;
    let oracle = expected(adopted, LIVE_FRAMES);
    assert_eq!(actual.len(), oracle.len());
    for (channel, (plane, want)) in actual.iter().zip(&oracle).enumerate() {
        assert_eq!(plane.len(), want.len());
        for (frame, (got, expected)) in plane.iter().zip(want).enumerate() {
            assert_eq!(
                got.to_bits(),
                expected.to_bits(),
                "adopted={adopted} channel={channel} frame={frame}"
            );
        }
    }

    let snapshot = RenderSnapshot::freeze(session.controller(), media);
    let request = ExportRequest {
        engine: ENGINE,
        range_start: 0,
        range_end: u64::try_from(END).unwrap(),
        tail: Some(TailPolicy::None),
        preroll: 0,
        destination: path,
        replace_existing: true,
        wire_format: SampleFormat::F32,
        inserts: Vec::new(),
        max_block: 64,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    };
    let wav = expected(adopted, END);
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(move |planes: &[Vec<f32>]| {
            planes.len() == wav.len()
                && planes.iter().zip(&wav).all(|(got, want)| {
                    got.len() == want.len()
                        && got
                            .iter()
                            .zip(want)
                            .all(|(a, b)| a.to_bits() == b.to_bits())
                })
        })),
        ..OutputHooks::default()
    };
    let receipt = match export(&snapshot, &request, hooks, &ExportJob::new()) {
        ExportOutcome::Completed { receipt } => receipt,
        other => panic!("ordinary arrangement WAV must complete: {other:?}"),
    };
    assert!(receipt.verified.reopened && receipt.verified.pcm_checked);
    assert_eq!(receipt.source_map.playback_bindings.len(), count);
}

#[test]
#[allow(clippy::too_many_lines)] // Composite authoring, one adopt/Undo/Redo/reopen lifecycle.
fn arrangement_composite_adopt_preserves_foreign_pcm_and_one_undo_unit() {
    let root = Scratch(bundle_dir("arrangement-pcm"));
    let bundle = root.0.join("project");
    let media = bundle.join("media");
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "headless".into(),
    ));
    app.project_new(bundle.to_str().unwrap(), Some("arrangement-pcm"))
        .unwrap();
    let tempo = &app.workspace().session().project().tempo_map;
    assert_eq!(tempo.ppqn, 960);
    assert_eq!(tempo.tempo_events.len(), 1);
    assert_eq!(tempo.tempo_events[0].tick, 0);
    assert_eq!(tempo.tempo_events[0].bpm_milli, 120_000);

    let bytes = wav_pcm16(2, 48_000, 512);
    let (source, original) = register_audio(&mut app, &media, &bytes);
    let (a, lane_a) = add_track(&mut app, "selected A");
    let (b, lane_b) = add_track(&mut app, "selected B");
    let (_, lane_foreign) = add_track(&mut app, "foreign");
    let a1 = add_clip(&mut app, lane_a, source, 0, 0);
    let a2 = add_clip(&mut app, lane_a, source, 4, 50);
    let b1 = add_clip(&mut app, lane_b, source, 2, 100);
    let b2 = add_clip(&mut app, lane_b, source, 6, 150);
    let foreign = add_clip(&mut app, lane_foreign, source, 1, 200);
    let outside = add_clip(&mut app, lane_a, source, 14, 250);
    let authored = app.workspace().session().project().clone();
    let scope = VariantScope::Arrangement {
        tracks: vec![a, b],
        time: MusicalRange::try_new(MusicalTick::new(0), MusicalTick::new(12)).unwrap(),
        fields: ArrangementDomainMask {
            clips: true,
            notes: false,
        },
    };
    let adapter = ArrangementAdapter::new();
    let mut store = DirectoryBranchContentStore::new(bundle.join("branch-content"));
    let controller = app.workspace_mut().session_mut().controller_mut();
    let forked = fork_variant_set(
        controller,
        &adapter,
        &mut store,
        &SnapshotResolver::new(),
        scope,
        &SnapshotCancel::new(),
    )
    .unwrap();
    for op in [
        ProjectOp::SetClipMuted {
            clip_id: a1,
            muted: true,
        },
        ProjectOp::MoveClip {
            clip_id: b1,
            anchor: TimeAnchor::Musical(MusicalTick::new(8)),
        },
    ] {
        let revision = controller.live().variant_sets[&forked.variant_set].branches
            [&forked.candidate]
            .content
            .revision();
        edit_branch(
            controller,
            &adapter,
            &mut store,
            &BranchEditIntent {
                variant_set: forked.variant_set,
                branch: forked.candidate,
                expected_branch_revision: revision,
                op,
            },
        )
        .unwrap();
    }
    assert_eq!(controller.live().clips, authored.clips);
    assert_eq!(controller.live().sources, authored.sources);
    let mut fixture = DiffFixture {
        app,
        bundle,
        variant_set: forked.variant_set,
        adopted: forked.adopted,
        candidate: forked.candidate,
    };
    let view = fixture.open_view();
    let pin = fixture.pin(fixture.candidate);
    let session = fixture.app.workspace().session();
    let before = session.project().clone();
    let revision = session.revision();
    verify_pcm(session, &media, root.0.join("before-adopt.wav"), false);

    let response = fixture
        .action(
            &view,
            json!({
                "action": "adopt",
                "approval": "explicit-composite-test",
                "branch": serde_json::to_value(pin.branch).unwrap(),
                "revision": pin.revision.0,
            }),
        )
        .unwrap();
    assert_eq!(response["ok"], json!(true));
    let session = fixture.app.workspace().session();
    let after = session.project().clone();
    assert_eq!(session.revision().0, revision.0 + 1);
    assert_eq!(
        after.variant_sets[&forked.variant_set].adopted,
        forked.candidate
    );
    assert!(after.clips[&a1].muted);
    assert_eq!(
        after.clips[&b1].placement.anchor,
        TimeAnchor::Musical(MusicalTick::new(8))
    );
    for clip in [a2, b2, foreign, outside] {
        assert_eq!(after.clips[&clip], before.clips[&clip]);
    }
    assert_eq!(after.sources, before.sources);
    assert_eq!(after.assets, before.assets);
    verify_pcm(session, &media, root.0.join("adopt.wav"), true);

    let session = fixture.app.workspace_mut().session_mut();
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &before);
    verify_pcm(session, &media, root.0.join("undo.wav"), false);
    assert!(session.redo().unwrap());
    assert_eq!(session.project(), &after);
    verify_pcm(session, &media, root.0.join("redo.wav"), true);
    fixture.app.project_save().unwrap();
    fixture.app.project_reload().unwrap();
    let reloaded = fixture.app.workspace().session();
    assert_eq!(reloaded.project().clips, after.clips);
    assert_eq!(
        reloaded.project().variant_sets[&forked.variant_set].adopted,
        forked.candidate
    );
    assert_eq!(
        reloaded.project().sources[&source].content_digest,
        after.sources[&source].content_digest
    );
    verify_pcm(reloaded, &media, root.0.join("reopened.wav"), true);
    assert_eq!(fs::read(original).unwrap(), bytes);
}

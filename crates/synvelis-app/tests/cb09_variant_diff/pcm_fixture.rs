//! Shared ordinary branch PCM fixture (CB-E2E-01/03); no GUI or device.
use super::*;
use std::fs;

use ruviform_audio_core::SampleFormat;
use synvelis_app::{SessionEngineConfig, SessionRoutingEngine};
use synvelis_player::{EngineConfig, PumpPolicy};
use synvelis_project::{
    ClipId, ContentDigest, ControlOwner, LaneId, ParameterRole, ProjectController, SourceId,
    SourceState, TrackId,
};
use synvelis_render::{
    ExportJob, ExportOutcome, ExportRequest, OfflineRenderSupport, OutputHooks, RenderSnapshot,
    TailPolicy, export,
};
use synvelis_workspace::EnginePort;

const ENGINE: EngineConfig = EngineConfig {
    sample_rate: 48_000,
    channels: 2,
    block_frames: 64,
};

pub(super) struct Scratch(pub(super) PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn register_audio(
    app: &mut SynvelisApp,
    media: &Path,
    bytes: &[u8],
) -> (SourceId, PathBuf) {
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

pub(super) fn add_track(app: &mut SynvelisApp, name: &str) -> (TrackId, LaneId) {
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

pub(super) fn add_clip(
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

pub(super) fn verify_graph_wav(
    controller: &ProjectController,
    media: &Path,
    path: PathBuf,
    end: usize,
    oracle: Vec<Vec<f32>>,
    count: usize,
) {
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
        controller.live(),
        controller.live_revision(),
        &controller.baseline_identity(),
    );
    assert!(engine.last_prepare_error().is_none());
    let map = engine.source_map().unwrap();
    assert_eq!(map.project_revision, controller.live_revision());
    assert_eq!(map.playback_bindings.len(), count);
    let blocks = end.div_ceil(ENGINE.block_frames);
    let actual = engine.run(blocks, PumpPolicy::Every(1)).unwrap().pcm;
    assert_eq!(actual.len(), oracle.len());
    for (channel, (plane, want)) in actual.iter().zip(&oracle).enumerate() {
        assert_eq!(plane.len(), want.len());
        for (frame, (got, expected)) in plane.iter().zip(want).enumerate() {
            assert_eq!(
                got.to_bits(),
                expected.to_bits(),
                "channel={channel} frame={frame} delivery={}",
                path.display()
            );
        }
    }

    let snapshot = RenderSnapshot::freeze(controller, media);
    let request = ExportRequest {
        engine: ENGINE,
        range_start: 0,
        range_end: u64::try_from(end).unwrap(),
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
    let wav: Vec<_> = oracle
        .into_iter()
        .map(|mut plane| {
            plane.truncate(end);
            plane
        })
        .collect();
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
        other => panic!("ordinary fixture WAV must complete: {other:?}"),
    };
    assert!(receipt.verified.reopened && receipt.verified.pcm_checked);
    assert_eq!(receipt.source_map.playback_bindings.len(), count);
}

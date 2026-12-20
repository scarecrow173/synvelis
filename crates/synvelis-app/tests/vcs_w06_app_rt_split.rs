//! VCS-W06 S3 app-adapter split acceptance.
//!
//! One `ProjectSession` revision notification stays on the non-RT
//! control half while the callback half processes independently on a
//! scoped worker thread. The PCM oracle is the deterministic fixture
//! sample law, not engine-internal evidence.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;

use ruviform_media_reader::PrefetchConfig;
use ruviform_ui::BackendReport;

use synvelis_app::{SessionEngineConfig, SynvelisApp, compose_split_routing_engine};
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_project::{
    BuildBudget, BuildMode, ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command,
    MediaDuration, MediaTimeValue, PlaybackMapping, ProjectController, ProjectOp, ProjectRevision,
    RoutingActivationState, RuntimeClockEpochRef, RuntimeInstanceId, SourceFrame, SourceId,
    SourceRange, TimeAnchor,
};
use synvelis_workspace::EnginePort;

const BLOCK_FRAMES: usize = 256;
const TOTAL_BLOCKS: usize = 6;
const TOTAL_FRAMES: usize = BLOCK_FRAMES * TOTAL_BLOCKS;
const CHANNELS: usize = 2;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-vcsw06-app-split-{}-{}-{}",
        name,
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn apply(c: &mut ProjectController, op: ProjectOp) -> ProjectRevision {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap()
}

fn media_placement(start_frame: u64, end_frame: u64, rate: u32) -> ClipPlacement {
    ClipPlacement {
        anchor: TimeAnchor::Absolute(
            MediaTimeValue::new(i64::try_from(start_frame).unwrap(), 1, rate).unwrap(),
        ),
        extent: ClipExtent::Absolute(
            MediaDuration::new(i64::try_from(end_frame - start_frame).unwrap(), 1, rate).unwrap(),
        ),
    }
}

fn natural_playback(offset: i64, frames: i64) -> ClipPlayback {
    ClipPlayback {
        source_region: SourceRange::try_new(
            SourceFrame::new(offset).unwrap(),
            SourceFrame::new(offset + frames).unwrap(),
        )
        .unwrap(),
        mapping: PlaybackMapping::Natural,
    }
}

fn session_config(media_root: PathBuf) -> SessionEngineConfig {
    SessionEngineConfig {
        media_root,
        engine: synvelis_player::lowering::EngineConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: BLOCK_FRAMES,
        },
        prefetch: PrefetchConfig {
            block_frames: BLOCK_FRAMES,
            block_count: 8,
            channels: 2,
            sample_rate: 48_000,
        },
        budget: BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        mode: BuildMode::Realtime,
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    }
}

fn import_stereo(c: &mut ProjectController, root: &Path) -> SourceId {
    let wav = root.join("a.wav");
    write_fixture(&wav, 2, 48_000, TOTAL_FRAMES).unwrap();
    import_local(
        c,
        &ImportRequest {
            path: wav,
            staging_root: root.join("staging"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id
}

fn add_track_strip(c: &mut ProjectController) -> synvelis_project::LaneId {
    apply(c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: track });
    apply(c, ProjectOp::AddLane { track_id: track });
    *c.live().tracks[&track].lane_ids.last().unwrap()
}

fn add_clip(
    c: &mut ProjectController,
    lane: synvelis_project::LaneId,
    source: SourceId,
    start: u64,
    end: u64,
    offset: i64,
) -> ClipId {
    apply(
        c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: media_placement(start, end, 48_000),
            playback: natural_playback(offset, i64::try_from(end - start).unwrap()),
        },
    );
    *c.live().clips.keys().next_back().unwrap()
}

#[test]
fn session_control_revision_and_independent_callback_thread_split() {
    let root = scratch("independent");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    {
        let c = app.workspace_mut().session_mut().controller_mut();
        let source = import_stereo(c, &root);
        let lane = add_track_strip(c);
        add_clip(c, lane, source, 0, TOTAL_FRAMES as u64, 0);
    }

    let split =
        compose_split_routing_engine(&mut app, session_config(root.join("media")), Vec::new())
            .expect("split composition");
    let control = split.control;
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "split-revision".into(),
            },
            revision,
        )
        .unwrap();

    assert_eq!(control.graph_builds(), 1);
    assert_eq!(
        control.last_built_revision(),
        app.workspace().session().revision()
    );
    assert!(control.last_prepare_error().is_none());
    let published = match control.receipt().expect("publish receipt").state {
        RoutingActivationState::Published { generation, .. } => generation,
        ref state => panic!("expected Published, got {state:?}"),
    };
    let device_in = control
        .device_input()
        .expect("published device input boundary");
    let mut pushed = 0_usize;
    for _ in 0..4 {
        pushed += control.pump_prefetch();
    }
    assert!(pushed > 0, "control-plane prefetch did not stage media");

    let mut callback = split.callback;
    let mut pcm = vec![vec![0.0_f32; TOTAL_FRAMES]; CHANNELS];
    let warm_done = AtomicBool::new(false);
    let release = AtomicBool::new(false);
    let mut pump_during_callback = 0_usize;
    let mut collect_during_callback = 0_usize;
    thread::scope(|scope| {
        let pcm = &mut pcm;
        let worker = scope.spawn(|| {
            for block in 0..TOTAL_BLOCKS {
                callback.process(BLOCK_FRAMES).expect("callback process");
                let output = callback
                    .rt()
                    .output_reader(device_in)
                    .expect("master output boundary");
                let start = block * BLOCK_FRAMES;
                for (channel, pcm_channel) in pcm.iter_mut().enumerate().take(CHANNELS) {
                    pcm_channel[start..start + BLOCK_FRAMES]
                        .copy_from_slice(&output.data.channel(channel).unwrap()[..BLOCK_FRAMES]);
                }
                if block == 0 {
                    warm_done.store(true, Ordering::Release);
                    while !release.load(Ordering::Acquire) {
                        thread::yield_now();
                    }
                }
            }
            TOTAL_BLOCKS
        });

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !warm_done.load(Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "callback warm-up did not start"
            );
            thread::yield_now();
        }
        let receipt = control.poll_activation().expect("activation receipt");
        assert!(matches!(
            receipt.state,
            RoutingActivationState::Active { generation, .. } if generation == published
        ));
        pump_during_callback += control.pump_prefetch();
        collect_during_callback += control.collect();
        release.store(true, Ordering::Release);
        let blocks = worker.join().expect("callback worker joins");
        assert_eq!(blocks, TOTAL_BLOCKS);
    });

    for (channel, samples) in pcm.iter().enumerate() {
        for (frame, &actual) in samples.iter().enumerate() {
            assert_eq!(
                actual,
                fixture_sample_f32(channel, frame),
                "PCM mismatch channel={channel} frame={frame}"
            );
        }
    }
    println!(
        "VCSW-FAULT-06-S3-APP-SPLIT revision=session-notification control=prepare/publish/prefetch/collect callback_blocks={TOTAL_BLOCKS} frames={TOTAL_FRAMES} pcm=fixture-sample-oracle activation=Active worker=joined prefetch_pushed={pushed} pump_during_callback={pump_during_callback} collect={collect_during_callback}"
    );
}

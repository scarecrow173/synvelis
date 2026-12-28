//! VCS-W06 S1 — split ownership of the routing control and RT callback halves.
//!
//! The PCM oracle is independent of the engine: the expected signal is the
//! deterministic fixture sample law. The allocator oracle is the thread-local
//! `assert_no_alloc` boundary on the callback thread.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;

use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_graph::PortId;
use ruviform_media_reader::PrefetchConfig;
use synvelis_player::ImportOutcome;
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_player::lowering::EngineConfig;
use synvelis_player::resolver::prepare;
use synvelis_player::routing_engine::{RoutingControl, RoutingDeps, RoutingEngine, RoutingRt};
use synvelis_project::{
    BuildBudget, BuildMode, ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command,
    CounterIdGenerator, MediaDuration, MediaTimeValue, PlaybackMapping, Project, ProjectController,
    ProjectId, ProjectOp, ProjectRevision, RoutingActivationState, RoutingBuildRequestId,
    RoutingCompileRequest, RuntimeClockEpochRef, RuntimeInstanceId, SourceFrame, SourceId,
    SourceRange, TimeAnchor,
};

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

const BLOCK_FRAMES: usize = 256;
const WARM_BLOCKS: usize = 8;
const MEASURED_BLOCKS: usize = 64;
const TOTAL_BLOCKS: usize = WARM_BLOCKS + MEASURED_BLOCKS;
const TOTAL_FRAMES: usize = TOTAL_BLOCKS * BLOCK_FRAMES;
const CHANNELS: usize = 2;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-vcsw06-split-{}-{}-{}",
        name,
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0x760), "vcs-w06-rt-split"),
        Box::new(CounterIdGenerator::new(1)),
    )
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

fn engine() -> EngineConfig {
    EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: BLOCK_FRAMES,
    }
}

fn canonical_format() -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(48_000).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::F32,
    }
}

fn prefetch() -> PrefetchConfig {
    PrefetchConfig {
        block_frames: BLOCK_FRAMES,
        block_count: TOTAL_BLOCKS + 8,
        channels: CHANNELS,
        sample_rate: 48_000,
    }
}

fn request(id: u64, revision: ProjectRevision) -> RoutingCompileRequest {
    RoutingCompileRequest {
        request_id: RoutingBuildRequestId(id),
        expected_project_revision: revision,
        mode: BuildMode::Realtime,
        resource_budget: BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
    }
}

fn import_stereo(
    c: &mut ProjectController,
    root: &Path,
    name: &str,
    frames: usize,
) -> ImportOutcome {
    let wav = root.join(name);
    write_fixture(&wav, 2, 48_000, frames).unwrap();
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

fn prepared_clips(
    project: &Project,
    media_root: &Path,
) -> Vec<synvelis_player::resolver::PreparedClip> {
    project
        .clips
        .values()
        .map(|clip| prepare(project, clip.source_id, media_root, &prefetch()).unwrap())
        .collect()
}

fn deps_for(project: &Project, media_root: &Path) -> RoutingDeps<'static> {
    RoutingDeps {
        canonical_of: &|_| Some(canonical_format()),
        clips: prepared_clips(project, media_root),
        inputs: Vec::new(),
        engine_config_generation: 1,
        source_format_generation: 1,
    }
}

fn process_captured_block(
    rt: &mut RoutingRt,
    device_in: PortId,
    pcm: &mut [Vec<f32>],
    block: usize,
) {
    rt.process(BLOCK_FRAMES).expect("RT process");
    let output = rt.output_reader(device_in).expect("master output");
    let start = block * BLOCK_FRAMES;
    for (channel, pcm_channel) in pcm.iter_mut().enumerate().take(CHANNELS) {
        pcm_channel[start..start + BLOCK_FRAMES]
            .copy_from_slice(&output.data.channel(channel).unwrap()[..BLOCK_FRAMES]);
    }
}

#[test]
fn rt_callback_joins_only_adjacent_master_graph_and_terminal_windows() {
    let mut project = controller();
    let engine = RoutingEngine::new(engine(), RuntimeInstanceId(1), RuntimeClockEpochRef(1));
    let (mut control, mut rt) = engine.split_rt_ownership();
    // The graph clock already advances while the terminal is absent.
    rt.process(17).unwrap();
    assert!(control.observed_callback().is_none());
    let mut publish = |id: u64, control: &mut RoutingControl| {
        if id > 1 {
            add_track_strip(&mut project);
        }
        let revision = project.live_revision();
        let prepared = control
            .prepare(
                &request(id, revision),
                project.live(),
                revision,
                deps_for(project.live(), Path::new(".")),
            )
            .unwrap()
            .expect_built();
        control.publish(prepared, project.live(), revision).unwrap();
    };
    publish(1, &mut control);
    assert!(control.observed_callback().is_none());
    assert_no_alloc::assert_no_alloc(|| rt.process(23).unwrap());
    let first = control.observed_callback().unwrap();
    assert_eq!(
        (first.block.call_start_frame, first.block.call_frames),
        (0, 23)
    );
    assert_eq!(first.device_end.frame(), 23);
    assert_eq!(first.graph.start.value(), 17);
    assert_eq!(first.graph.end.value(), 40);
    assert_eq!(
        first.graph.start.base(),
        ruviform_media_core::TimeBase::sample_rate(48_000).unwrap()
    );
    assert!(first.is_latest());
    assert!(!first.follows(&first));
    rt.process(31).unwrap();
    let next = control.observed_callback().unwrap();
    assert!(next.follows(&first));
    assert_eq!(
        (next.block.call_start_frame, next.block.call_frames),
        (23, 31)
    );
    assert_eq!(next.device_end.frame(), 54);
    assert_eq!(next.graph.start.value(), 40);
    assert!(!first.is_latest());
    control.collect();
    publish(2, &mut control);
    assert!(control.observed_callback().is_none());
    rt.process(3).unwrap();
    let switched = control.observed_callback().unwrap();
    assert_ne!(switched.block.generation, next.block.generation);
    assert_eq!(
        switched.block.generation,
        control.rt_status().active_generation
    );
    assert_eq!(
        (switched.block.call_start_frame, switched.block.call_frames),
        (0, 3)
    );
    assert_eq!(switched.device_end.frame(), 57);
    assert_eq!(switched.graph.start.value(), 71);
    assert!(!switched.follows(&next));
    rt.process(0).unwrap();
    assert!(!switched.is_latest());
    assert!(control.observed_callback().is_none());
    rt.process(1).unwrap();
    let after_zero = control.observed_callback().unwrap();
    assert!(!after_zero.follows(&switched));
    assert!(rt.process(BLOCK_FRAMES + 1).is_err());
    assert!(!after_zero.is_latest());
    assert!(control.observed_callback().is_none());
    rt.process(7).unwrap();
    let after_error = control.observed_callback().unwrap();
    assert!(!after_error.follows(&after_zero));
    assert_eq!(after_error.block.call_start_frame, 4);
    assert_eq!(after_error.device_end.frame(), 65);
    control.collect();
    rt.process(3).unwrap();
    rt.process(5).unwrap();
    let skipped = control.observed_callback().unwrap();
    assert!(!skipped.follows(&after_error));
    assert_eq!(skipped.block.call_start_frame, 14);
    assert_eq!(skipped.device_end.frame(), 73);
}

fn split_at(frame: u64) -> (RoutingControl, RoutingRt) {
    let c = controller();
    let mut engine = RoutingEngine::new(engine(), RuntimeInstanceId(1), RuntimeClockEpochRef(1));
    engine.seek(frame);
    let (mut control, rt) = engine.split_rt_ownership();
    let revision = c.live_revision();
    let prepared = control
        .prepare(
            &request(1, revision),
            c.live(),
            revision,
            deps_for(c.live(), Path::new(".")),
        )
        .unwrap()
        .expect_built();
    control.publish(prepared, c.live(), revision).unwrap();
    (control, rt)
}

#[test]
fn rt_device_retirement_observes_only_the_live_stream_and_complete_reservations() {
    use ruviform_media_core::{ClockEpochId, EngineFrame};

    let (control, mut rt) = split_at(72_003);
    let clock = control.device_reservation_clock().unwrap();
    let epoch = ClockEpochId::new(1);
    assert_eq!(clock.observe(), Some(EngineFrame::new(epoch, 0)));
    assert_no_alloc::assert_no_alloc(|| rt.process(17).unwrap());
    let end = EngineFrame::new(epoch, 17);
    let generation = control.rt_status().active_generation;
    assert_eq!(clock.observe(), Some(end));
    assert_eq!(control.device_reservation_frames(generation, end), Some(17));
    assert_eq!(control.device_reservation_frames(generation + 1, end), None);
    assert_eq!(
        control.device_reservation_frames(generation, EngineFrame::new(ClockEpochId::new(2), 17)),
        None
    );
    assert_no_alloc::assert_no_alloc(|| rt.process(11).unwrap());
    assert_eq!(control.device_reservation_frames(generation, end), None);
    let later = EngineFrame::new(epoch, 28);
    assert_eq!(clock.observe(), Some(later));
    assert_eq!(
        control.device_reservation_frames(generation, later),
        Some(11)
    );
    assert!(rt.process(BLOCK_FRAMES + 1).is_err());
    assert_eq!(clock.observe(), Some(later));
    assert_eq!(control.device_reservation_frames(generation, later), None);
    drop(control);
    assert_eq!(clock.observe(), None);
}

#[test]
fn rt_callback_retains_the_real_seek_origin_and_refuses_foreign_or_overflowing_spans() {
    let (a, mut rt_a) = split_at(72_003);
    let (b, mut rt_b) = split_at(72_003);
    rt_a.process(17).unwrap();
    rt_b.process(17).unwrap();
    let first = a.observed_callback().unwrap();
    assert_eq!(first.graph_epoch, 1);
    assert_eq!(first.graph.start.value(), 72_003);
    assert_eq!(first.graph.end.value(), 72_020);
    assert_eq!(first.block.call_start_frame, 0);
    assert_eq!(first.device_end.frame(), 17);
    let foreign = b.observed_callback().unwrap();
    assert_eq!(first.key, foreign.key);
    assert_eq!(first.block, foreign.block);
    assert!(!first.same_graph(&foreign));
    let input = synvelis_player::routing_engine::MasterReferences::default();
    assert_eq!(rt_a.current_master_head(&first), Some(first.graph.end));
    assert!(rt_b.current_master_head(&first).is_none());
    assert!(rt_b.stage_master_references(&first, input).is_none());
    let old = rt_a.stage_master_references(&first, input).unwrap();
    assert!(rt_a.stage_master_references(&first, input).is_none());
    rt_a.process(31).unwrap();
    let next = a.observed_callback().unwrap();
    assert!(next.follows(&first));
    assert!(!next.follows(&foreign));
    assert!(rt_a.stage_master_references(&first, input).is_none());
    let current = rt_a.stage_master_references(&next, input).unwrap();
    drop(old);
    assert!(rt_a.stage_master_references(&next, input).is_none());
    drop(current);
    assert!(rt_a.stage_master_references(&next, input).is_some());

    let (overflow, mut rt) = split_at(i64::MAX as u64 - 31);
    assert_no_alloc::assert_no_alloc(|| rt.process(32).unwrap());
    assert_eq!(overflow.non_finite_output_frames(), 32);
    assert!(overflow.observed_callback().is_none());
    rt.process(1).unwrap();
    assert!(overflow.observed_callback().is_none());
}

#[test]
fn rt_callback_rejects_plan_retirement_loss_before_and_after_collection() {
    let (mut control, mut rt) = split_at(0);
    rt.process(17).unwrap();
    assert!(control.observed_callback().is_some());
    // Deliberately withhold non-RT collection beyond the plan guard capacity.
    assert_no_alloc::assert_no_alloc(|| {
        for _ in 0..8 {
            rt.process(11).unwrap();
        }
    });
    assert_eq!(control.non_finite_output_frames(), 17 + 8 * 11);
    assert_eq!(control.rt_status().plan_retire_overflows, 0);
    assert!(control.observed_callback().is_none());
    control.collect();
    assert!(control.rt_status().plan_retire_overflows > 0);
    assert!(control.observed_callback().is_none());
}

#[test]
fn rt_split_control_and_callback_halves_have_independent_oracles() {
    let root = scratch("split");
    let mut c = controller();
    let out = import_stereo(&mut c, &root, "a.wav", TOTAL_FRAMES);
    let source = out.commit.source_id;
    let lane = add_track_strip(&mut c);
    add_clip(&mut c, lane, source, 0, TOTAL_FRAMES as u64, 0);
    let media = root.join("media");
    let revision = c.live_revision();

    let engine = RoutingEngine::new(engine(), RuntimeInstanceId(1), RuntimeClockEpochRef(1));
    let (mut control, mut rt) = engine.split_rt_ownership();
    let prepared = control
        .prepare(
            &request(1, revision),
            c.live(),
            revision,
            deps_for(c.live(), &media),
        )
        .unwrap()
        .expect_built();
    let published = control.publish(prepared, c.live(), revision).unwrap();
    let published_generation = match published.state {
        RoutingActivationState::Published { generation, .. } => generation,
        ref state => panic!("publish did not reach Published: {state:?}"),
    };
    let device_in = control.device_input().expect("published master input");

    let mut pushed = 0_usize;
    for _ in 0..4 {
        pushed += control.pump_prefetch();
    }
    assert!(
        pushed >= TOTAL_BLOCKS,
        "prefetch did not stage the fixture: {pushed}/{TOTAL_BLOCKS}"
    );

    let warm_done = AtomicBool::new(false);
    let release = AtomicBool::new(false);
    let mut pcm = vec![vec![0.0_f32; TOTAL_FRAMES]; CHANNELS];
    let mut collect_during_callback = 0_usize;
    let mut pump_during_callback = 0_usize;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    thread::scope(|scope| {
        let worker = scope.spawn(|| {
            assert_no_alloc::permit_alloc(|| {});
            assert_no_alloc::assert_no_alloc(|| {});
            for block in 0..WARM_BLOCKS {
                process_captured_block(&mut rt, device_in, &mut pcm, block);
            }
            warm_done.store(true, Ordering::Release);
            while !release.load(Ordering::Acquire) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "control did not release the callback"
                );
                thread::yield_now();
            }
            assert_no_alloc::assert_no_alloc(|| {
                for block in WARM_BLOCKS..TOTAL_BLOCKS {
                    process_captured_block(&mut rt, device_in, &mut pcm, block);
                }
            });
            TOTAL_BLOCKS
        });

        while !warm_done.load(Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "RT warm-up did not start"
            );
            thread::yield_now();
        }
        let receipt = control.poll_activation().expect("activation receipt");
        assert!(matches!(
            receipt.state,
            RoutingActivationState::Active { generation, .. } if generation == published_generation
        ));
        pump_during_callback += control.pump_prefetch();
        collect_during_callback += control.collect();
        release.store(true, Ordering::Release);
        pump_during_callback += control.pump_prefetch();
        collect_during_callback += control.collect();
        let blocks = worker.join().expect("callback worker joins");
        assert_eq!(blocks, TOTAL_BLOCKS);
        assert_eq!(control.non_finite_output_frames(), TOTAL_FRAMES as u64);
    });

    for (channel, samples) in pcm.iter().enumerate() {
        for (frame, &actual) in samples.iter().enumerate() {
            assert_eq!(
                actual.to_bits(),
                fixture_sample_f32(channel, frame).to_bits(),
                "PCM mismatch channel={channel} frame={frame}"
            );
        }
    }
    let stats = control.stats()[0].1.snapshot();
    assert_eq!(stats.written, TOTAL_FRAMES as u64);
    assert_eq!(stats.underrun, 0);
    assert_eq!(stats.faulted, 0);
    println!(
        "VCSW-FAULT-06-S1-SPLIT control=prepare/publish/prefetch/collect callback_blocks={TOTAL_BLOCKS} frames={TOTAL_FRAMES} pcm=fixture-sample-oracle alloc=thread-local-zero activation=Active worker=joined prefetch_pushed={pushed} collect={collect_during_callback} pump_during_callback={pump_during_callback}"
    );
}

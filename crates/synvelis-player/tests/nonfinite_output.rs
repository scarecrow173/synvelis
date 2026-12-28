//! synvelis#928 independent oracle for the terminal device-output
//! non-finite PCM policy.
//!
//! The expected PCM law is computed independently in this test. The
//! generator upstream of the terminal boundary is deliberately stateful so
//! the oracle also records the documented DSP-state meaning: the terminal
//! seam cannot rewind upstream processing that already ran in the block.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use assert_no_alloc::assert_no_alloc;
use ruviform_audio::typed::{GraphProcessor, NodeIo};
use ruviform_audio_core::{
    AudioFormat, NonFiniteBlockReport, NonFiniteOutcome, NonFinitePolicy, NonFiniteSampleKind,
};
use ruviform_rt::RtContext;
use synvelis_player::lowering::EngineConfig;
use synvelis_player::routing_engine::{RoutingDeps, RoutingEngine};
use synvelis_player::routing_lower::{SemanticOutput, lower_semantic_offline};
use synvelis_player::{
    PumpPolicy, StaticProcessorHost, TerminalNonFiniteConfig, product_terminal_nonfinite_config,
};
use synvelis_project::{
    BuildBudget, BuildMode, Command, CounterIdGenerator, ProcessorBinding, ProcessorId, Project,
    ProjectController, ProjectId, ProjectOp, ProjectRevision, RoutingActivationState,
    RoutingBuildKey, RoutingBuildRequestId, RoutingCompileRequest, RuntimeClockEpochRef,
    RuntimeInstanceId, SourceId, port_capability_generation, routing_fingerprint,
};

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

const BLOCK_FRAMES: usize = 8;
const CHANNELS: usize = 2;

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0x928), "sv928-nonfinite"),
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

fn engine() -> EngineConfig {
    EngineConfig {
        sample_rate: 48_000,
        channels: u16::try_from(CHANNELS).unwrap(),
        block_frames: BLOCK_FRAMES,
    }
}

fn request(id: u64, revision: ProjectRevision) -> RoutingCompileRequest {
    RoutingCompileRequest {
        request_id: RoutingBuildRequestId(id),
        expected_project_revision: revision,
        mode: BuildMode::Realtime,
        resource_budget: BuildBudget {
            max_nodes: 64,
            max_connections: 128,
            max_frames: BLOCK_FRAMES,
        },
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
    }
}

fn canonical(_: SourceId) -> Option<AudioFormat> {
    None
}

fn deps() -> RoutingDeps<'static> {
    RoutingDeps {
        canonical_of: &canonical,
        clips: Vec::new(),
        inputs: Vec::new(),
        engine_config_generation: 1,
        source_format_generation: 1,
    }
}

fn finite_oracle(frame: usize, channel: usize) -> f32 {
    0.25 + f32::from(u8::try_from(frame).unwrap()) * 0.01
        + f32::from(u8::try_from(channel).unwrap()) * 0.1
}

fn injected_kind(frame: usize, channel: usize) -> Option<NonFiniteSampleKind> {
    match (frame, channel) {
        (1, 0) => Some(NonFiniteSampleKind::Nan),
        (2, 1) => Some(NonFiniteSampleKind::PositiveInfinity),
        (3, 0) => Some(NonFiniteSampleKind::NegativeInfinity),
        _ => None,
    }
}

fn injected_value(frame: usize, channel: usize) -> f32 {
    match injected_kind(frame, channel) {
        Some(NonFiniteSampleKind::Nan) => f32::from_bits(0x7fc0_0000),
        Some(NonFiniteSampleKind::PositiveInfinity) => f32::from_bits(0x7f80_0000),
        Some(NonFiniteSampleKind::NegativeInfinity) => f32::from_bits(0xff80_0000),
        _ => finite_oracle(frame, channel),
    }
}

fn samples_with_outcome(events: &[NonFiniteBlockReport], outcome: NonFiniteOutcome) -> usize {
    events
        .iter()
        .filter(|event| event.outcome == outcome)
        .map(|event| event.affected_samples)
        .sum()
}

fn blocks_with_outcome(events: &[NonFiniteBlockReport], outcome: NonFiniteOutcome) -> usize {
    events
        .iter()
        .filter(|event| event.outcome == outcome)
        .count()
}

/// Stateful upstream generator. `process_calls` is the independent proof
/// that upstream DSP/node state advanced before the terminal seam ran.
struct NonFiniteGenerator {
    every_block: bool,
    block: u64,
    process_calls: Arc<AtomicU64>,
}

impl NonFiniteGenerator {
    fn once(process_calls: Arc<AtomicU64>) -> Self {
        Self {
            every_block: false,
            block: 0,
            process_calls,
        }
    }

    fn every_block(process_calls: Arc<AtomicU64>) -> Self {
        Self {
            every_block: true,
            block: 0,
            process_calls,
        }
    }
}

impl GraphProcessor for NonFiniteGenerator {
    fn process(&mut self, io: &mut NodeIo<'_>, _ctx: &RtContext) {
        self.process_calls.fetch_add(1, Ordering::Relaxed);
        let inject = self.every_block || self.block == 0;
        self.block += 1;
        let Some(mut output) = io.output(0) else {
            return;
        };
        for channel in 0..output.channels().min(CHANNELS) {
            let Some(dst) = output.channel_mut(channel) else {
                continue;
            };
            for (frame, sample) in dst.iter_mut().enumerate() {
                *sample = if inject && (self.every_block || frame < BLOCK_FRAMES) {
                    if self.every_block && frame == 0 && channel == 0 {
                        f32::from_bits(0x7fc0_0000)
                    } else if self.every_block {
                        finite_oracle(frame, channel)
                    } else {
                        injected_value(frame, channel)
                    }
                } else {
                    finite_oracle(frame, channel)
                };
            }
        }
    }
}

fn project_with_generator(
    every_block: bool,
) -> (
    ProjectController,
    ProcessorId,
    StaticProcessorHost,
    Arc<AtomicU64>,
) {
    let mut c = controller();
    apply(&mut c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(&mut c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "nonfinite-generator".into(),
            binding: ProcessorBinding::Unresolved {
                descriptor: "test.nonfinite-generator".into(),
            },
            sidechain_input: false,
        },
    );
    let processor_id = *c.live().routing.processors.keys().next_back().unwrap();
    let calls = Arc::new(AtomicU64::new(0));
    let generator = if every_block {
        NonFiniteGenerator::every_block(Arc::clone(&calls))
    } else {
        NonFiniteGenerator::once(Arc::clone(&calls))
    };
    let mut host = StaticProcessorHost::new();
    host.insert(processor_id, Box::new(generator));
    (c, processor_id, host, calls)
}

fn build_engine(
    c: &ProjectController,
    host: StaticProcessorHost,
    config: Option<TerminalNonFiniteConfig>,
) -> RoutingEngine {
    let mut engine = match config {
        Some(config) => RoutingEngine::new_with_non_finite_output(
            engine(),
            RuntimeInstanceId(1),
            RuntimeClockEpochRef(1),
            config,
        )
        .unwrap(),
        None => RoutingEngine::new(engine(), RuntimeInstanceId(1), RuntimeClockEpochRef(1)),
    };
    engine.set_processor_host(Box::new(host));
    let revision = c.live_revision();
    let prepared = engine
        .prepare(&request(1, revision), c.live(), revision, deps())
        .unwrap()
        .expect_built();
    engine.publish(prepared, c.live(), revision).unwrap();
    engine
}

#[test]
fn offline_render_lowering_does_not_include_the_terminal_device_policy() {
    let (c, _processor, _host, _calls) = project_with_generator(false);
    let revision = c.live_revision();
    let key = RoutingBuildKey {
        project_id: c.live().project_id,
        project_revision: revision,
        routing_fingerprint: routing_fingerprint(c.live()),
        capability_generation: port_capability_generation(c.live()),
        engine_config_generation: 1,
        source_format_generation: 1,
        lowering_policy_version: synvelis_project::LOWERING_POLICY_VERSION,
        build_mode: BuildMode::Offline,
        device_clock_epoch: RuntimeClockEpochRef(1),
        runtime_instance: RuntimeInstanceId(1),
    };
    let lowered = lower_semantic_offline(
        c.live(),
        &canonical,
        &engine(),
        &key,
        1,
        &BuildBudget {
            max_nodes: 64,
            max_connections: 128,
            max_frames: BLOCK_FRAMES,
        },
        SemanticOutput::default(),
    )
    .unwrap();
    assert!(lowered.nonfinite_output.is_none());
}

#[test]
fn default_replace_zero_substitutes_nan_and_infinities_at_device_boundary() {
    let (c, _processor, host, calls) = project_with_generator(false);
    let mut engine = build_engine(&c, host, None);

    let report = engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(report.frames, BLOCK_FRAMES as u64);
    assert_eq!(engine.cursor(), BLOCK_FRAMES as u64);
    assert_eq!(report.pcm.len(), CHANNELS);
    for (channel, samples) in report.pcm.iter().enumerate() {
        assert_eq!(samples.len(), BLOCK_FRAMES);
        for (frame, &actual) in samples.iter().enumerate() {
            if injected_kind(frame, channel).is_some() {
                assert_eq!(
                    actual.to_bits(),
                    0.0f32.to_bits(),
                    "frame {frame} channel {channel} must be positive zero"
                );
            } else {
                assert_eq!(
                    actual.to_bits(),
                    finite_oracle(frame, channel).to_bits(),
                    "adjacent finite sample frame {frame} channel {channel} changed"
                );
            }
        }
    }

    let stats = engine.non_finite_stats();
    assert_eq!(stats.affected_blocks, 1);
    assert_eq!(stats.affected_samples, 3);
    assert_eq!(stats.dropped_notifications, 0);
    assert_eq!(engine.non_finite_output_frames(), BLOCK_FRAMES as u64);
    assert_eq!(
        calls.load(Ordering::Relaxed),
        1,
        "the terminal seam must not rewind upstream DSP state"
    );

    let events = engine.drain_non_finite_events();
    assert_eq!(events.len(), 1);
    let event = events[0];
    assert_eq!(event.first_frame, 0);
    assert_eq!(event.frames, BLOCK_FRAMES);
    assert_eq!(event.channels, CHANNELS);
    assert_eq!(event.affected_samples, 3);
    assert_eq!(event.outcome, NonFiniteOutcome::Replaced);
    let first = event.first_sample.unwrap();
    assert_eq!(first.frame, 1);
    assert_eq!(first.channel, 0);
    assert_eq!(first.kind, NonFiniteSampleKind::Nan);
    assert_eq!(samples_with_outcome(&events, NonFiniteOutcome::Replaced), 3);
    assert_eq!(blocks_with_outcome(&events, NonFiniteOutcome::Rejected), 0);
    assert!(matches!(
        engine.receipt().unwrap().state,
        RoutingActivationState::Active { .. }
    ));
}

#[test]
fn configured_reject_substitutes_whole_block_but_preserves_frames_and_position() {
    let (c, _processor, host, calls) = project_with_generator(false);
    let config = TerminalNonFiniteConfig {
        policy: NonFinitePolicy::Reject,
        replacement: 0.125,
        notification_capacity: 4,
    };
    let mut engine = build_engine(&c, host, Some(config));

    let report = engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(report.frames, BLOCK_FRAMES as u64);
    assert_eq!(engine.cursor(), BLOCK_FRAMES as u64);
    for channel in &report.pcm {
        assert_eq!(channel.len(), BLOCK_FRAMES);
        assert!(
            channel
                .iter()
                .all(|sample| sample.to_bits() == 0.0f32.to_bits()),
            "reject must publish predetermined positive-zero silence"
        );
    }

    let stats = engine.non_finite_stats();
    assert_eq!(stats.affected_blocks, 1);
    assert_eq!(stats.affected_samples, 3);
    assert_eq!(engine.non_finite_output_frames(), BLOCK_FRAMES as u64);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    let events = engine.drain_non_finite_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].outcome, NonFiniteOutcome::Rejected);
    assert_eq!(samples_with_outcome(&events, NonFiniteOutcome::Replaced), 0);
    assert_eq!(blocks_with_outcome(&events, NonFiniteOutcome::Rejected), 1);
}

#[test]
fn configured_propagate_preserves_nonfinite_output_for_comparison() {
    let (c, _processor, host, _calls) = project_with_generator(false);
    let config = TerminalNonFiniteConfig {
        policy: NonFinitePolicy::Propagate,
        replacement: 0.0,
        notification_capacity: 4,
    };
    let mut engine = build_engine(&c, host, Some(config));

    let report = engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert!(report.pcm[0][1].is_nan());
    assert_eq!(report.pcm[1][2], f32::INFINITY);
    assert_eq!(report.pcm[0][3], f32::NEG_INFINITY);
    assert_eq!(report.pcm[1][1], finite_oracle(1, 1));
    let stats = engine.non_finite_stats();
    assert_eq!(stats.affected_blocks, 1);
    assert_eq!(stats.affected_samples, 3);
    assert_eq!(engine.non_finite_output_frames(), BLOCK_FRAMES as u64);
    let events = engine.drain_non_finite_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].outcome, NonFiniteOutcome::Propagated);
    assert_eq!(samples_with_outcome(&events, NonFiniteOutcome::Replaced), 0);
    assert_eq!(blocks_with_outcome(&events, NonFiniteOutcome::Rejected), 0);
}

#[test]
fn bounded_notification_ring_drops_new_records_and_counts_loss() {
    let (c, _processor, host, _calls) = project_with_generator(true);
    let config = TerminalNonFiniteConfig {
        policy: NonFinitePolicy::Replace,
        replacement: 0.0,
        notification_capacity: 1,
    };
    let mut engine = build_engine(&c, host, Some(config));

    let report = engine.run(3, PumpPolicy::Every(1)).unwrap();
    assert_eq!(report.frames, (3 * BLOCK_FRAMES) as u64);
    assert_eq!(engine.cursor(), (3 * BLOCK_FRAMES) as u64);
    assert!(
        report
            .pcm
            .iter()
            .all(|channel| channel.iter().all(|sample| sample.is_finite())),
        "replace must keep every device-output sample finite"
    );

    let stats = engine.non_finite_stats();
    assert_eq!(stats.affected_blocks, 3);
    assert_eq!(stats.affected_samples, 3);
    assert_eq!(stats.dropped_notifications, 2);
    assert_eq!(engine.non_finite_output_frames(), (3 * BLOCK_FRAMES) as u64);
    let events = engine.drain_non_finite_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].first_frame, 0);
    assert_eq!(events[0].outcome, NonFiniteOutcome::Replaced);
    assert_eq!(samples_with_outcome(&events, NonFiniteOutcome::Replaced), 1);
}

#[test]
fn output_frame_cursor_and_event_order_continue_across_nonrt_republish() {
    let (mut c, processor, host, calls) = project_with_generator(true);
    let mut engine = build_engine(&c, host, None);

    engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(engine.non_finite_output_frames(), BLOCK_FRAMES as u64);
    let mut total_blocks = 1_usize;

    for (generation, name) in [(2_u64, "republish-two"), (3_u64, "republish-three")] {
        apply(&mut c, ProjectOp::AddTrack { name: name.into() });
        let track = *c.live().tracks.keys().next_back().unwrap();
        apply(&mut c, ProjectOp::AddTrackStrip { track_id: track });
        let mut next_host = StaticProcessorHost::new();
        next_host.insert(
            processor,
            Box::new(NonFiniteGenerator::every_block(Arc::clone(&calls))),
        );
        engine.set_processor_host(Box::new(next_host));
        let revision = c.live_revision();
        let prepared = engine
            .prepare(&request(generation, revision), c.live(), revision, deps())
            .unwrap()
            .expect_built();
        engine.publish(prepared, c.live(), revision).unwrap();

        let mut activated = false;
        for _ in 0..4 {
            engine.run(1, PumpPolicy::Every(1)).unwrap();
            total_blocks += 1;
            activated = matches!(
                engine.receipt().map(|receipt| &receipt.state),
                Some(RoutingActivationState::Active { generation: active, .. })
                    if *active == generation
            );
            if activated {
                break;
            }
        }
        assert!(activated, "generation {generation} did not activate");
    }

    assert_eq!(engine.cursor(), total_blocks as u64 * BLOCK_FRAMES as u64);
    assert_eq!(
        engine.non_finite_output_frames(),
        total_blocks as u64 * BLOCK_FRAMES as u64
    );

    let events = engine.drain_non_finite_events();
    assert_eq!(events.len(), total_blocks);
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.first_frame, index as u64 * BLOCK_FRAMES as u64);
        assert_eq!(event.outcome, NonFiniteOutcome::Replaced);
    }
    assert_eq!(
        engine.non_finite_stats().affected_blocks,
        total_blocks as u64
    );

    let drained = engine.drain_non_finite_events();
    assert_eq!(drained, Vec::new());
}

#[test]
fn invalid_nonfinite_configuration_is_rejected_before_rt_starts() {
    let invalid_replacement = TerminalNonFiniteConfig {
        policy: NonFinitePolicy::Replace,
        replacement: f32::NAN,
        notification_capacity: 1,
    };
    assert!(
        RoutingEngine::new_with_non_finite_output(
            engine(),
            RuntimeInstanceId(1),
            RuntimeClockEpochRef(1),
            invalid_replacement,
        )
        .is_err()
    );
    let zero_capacity = TerminalNonFiniteConfig {
        notification_capacity: 0,
        ..product_terminal_nonfinite_config()
    };
    assert!(
        RoutingEngine::new_with_non_finite_output(
            engine(),
            RuntimeInstanceId(1),
            RuntimeClockEpochRef(1),
            zero_capacity,
        )
        .is_err()
    );
}

#[test]
fn rt_nonfinite_boundary_process_does_not_allocate() {
    let (c, _processor, host, _calls) = project_with_generator(true);
    let config = TerminalNonFiniteConfig {
        policy: NonFinitePolicy::Replace,
        replacement: 0.0,
        notification_capacity: 4,
    };
    let engine = build_engine(&c, host, Some(config));
    let (mut control, mut rt) = engine.split_rt_ownership();
    let device_in = control.device_input().unwrap();

    rt.process(BLOCK_FRAMES).unwrap();
    control.poll_activation();
    let first = control.observed_callback().unwrap();
    assert_no_alloc(|| {
        rt.process(BLOCK_FRAMES).unwrap();
        let output = rt.output_reader(device_in).unwrap();
        assert_eq!(usize::from(output.channels), CHANNELS);
        for channel in 0..CHANNELS {
            let plane = output.data.channel(channel).unwrap();
            assert!(
                plane[..BLOCK_FRAMES]
                    .iter()
                    .all(|sample| sample.is_finite())
            );
        }
    });

    let stats = control.non_finite_stats();
    assert_eq!(stats.affected_blocks, 2);
    assert_eq!(stats.affected_samples, 2);
    let second = control.observed_callback().unwrap();
    assert!(!second.follows(&first));
    assert_eq!(
        control.non_finite_output_frames(),
        (2 * BLOCK_FRAMES) as u64
    );
}

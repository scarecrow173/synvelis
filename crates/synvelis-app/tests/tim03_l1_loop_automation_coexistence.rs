//! TIM-03 production real-ABI loop/transport + automation coexistence matrix.
//!
//! One production composition/run carries two independent chains: a
//! `test_instrument` chain driven by public production transport commands
//! and the committed project tempo map, and a separate `test_gain` chain
//! driven by production project automation through `control_apply_transport`
//! ticks. The test never calls a plugin endpoint directly, never supplies a
//! caller-owned `TransportInfo`, and never seeds the child runner. The two
//! chains are evidence for cross-chain coexistence under one production
//! transport/control clock only; they are not same-plugin simultaneous
//! ordering evidence.

mod common;

use std::env;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::tim03_l1::*;
use ruviform_media_core::{
    InBlockTransportSupport, ScheduleBudget, TransportCommand, TransportSpan,
};
use ruviform_plugin_core::EventKind;
use ruviform_plugin_host::{OutOfProcessSpec, ProcessOutcomeProvenance};
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::{
    PluginHostFailureObserver, compose_routing_engine_with_out_of_process_and_boundaries_observed,
};
use synvelis_app::engine::{
    TransportApplicationCommand, TransportApplicationReport, TransportConversionRole,
};
use synvelis_app::{ProductOutOfProcessPlugin, SessionRoutingEngine, SynvelisApp};
use synvelis_player::driver::PumpPolicy;
use synvelis_player::plugin_state::PluginStateEndpoint;
use synvelis_player::{BoundaryDeclaration, TimingPrecision};
use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange, ConflictPolicy,
    ControlOwner, Interpolation, ParamMapping, ParameterRole, ParameterTargetId,
    PpqnConversionPolicy, ProcessorId, ProjectController, ProjectOp, TargetCapability, ValueKind,
};

const PROJECT_PPQN: u32 = 480;
const ADAPTER_PPQN: u32 = 960;
const TEMPO_BPM_MILLI: u32 = 93_750;
const FRAMES_PER_BEAT_AT_93_75BPM: i64 = 30_720;
const CLICK: f32 = 0.5;
const LOOKAHEAD_BLOCKS: usize = 2;
const FIRST_NORMALIZED: f64 = 0.25;
const SECOND_NORMALIZED: f64 = 0.75;
const FIRST_GAIN: f32 = 0.5;
const SECOND_GAIN: f32 = 1.5;
const LOOP_QUARTER: i64 = 16;
const COEXIST_SOURCE_FRAMES: usize = 520_000;
const GAIN_CLIP_END: u64 = 510_000;

fn beat_ticks(ticks: i64) -> BeatPoint {
    BeatPoint::new(ticks, PROJECT_PPQN).unwrap()
}

/// Returns the exact beat position `offset_frames` after the loop start.
/// After the committed tempo event at tick 1, one host tick is exactly 64
/// frames at 93.750 BPM. Adding the offset to the loop-start beat (rather
/// than reconstructing an absolute position from beat zero) keeps the small
/// initial tempo-transition segment out of the oracle without rounding.
fn loop_relative_beat(loop_start_ticks: i64, offset_frames: i64) -> BeatPoint {
    BeatPoint::new(
        loop_start_ticks * 64 + offset_frames,
        u32::try_from(FRAMES_PER_BEAT_AT_93_75BPM).unwrap(),
    )
    .unwrap()
}

fn boundary_declaration() -> BoundaryDeclaration {
    BoundaryDeclaration {
        precision: TimingPrecision::FrameAccurateEvents,
        in_block: InBlockTransportSupport::Unknown,
        consent: None,
        budget: ScheduleBudget::new(64, 256, 16, 4096),
    }
}

fn append_play_report(
    acc: &mut synvelis_player::driver::PlayReport,
    report: synvelis_player::driver::PlayReport,
) {
    for (out, input) in acc.pcm.iter_mut().zip(report.pcm) {
        out.extend_from_slice(&input);
    }
    acc.crc = acc.crc.wrapping_mul(31).wrapping_add(report.crc);
    acc.frames += report.frames;
}

// This non-RT driver tests the output of two real children. A timed sleep
// can still leave either one in flight, yielding passthrough or silence.
// No call is retried, and completion alone is not the output oracle.
fn wait_for_children(observer: &PluginHostFailureObserver, endpoints: &[PluginStateEndpoint]) {
    let deadline = Instant::now() + Duration::from_secs(5);
    for endpoint in endpoints {
        loop {
            let counters = observer.audio_counters(endpoint.handle).unwrap();
            assert_eq!(
                (
                    counters.dropped_submits,
                    counters.results_dropped,
                    counters.results_failed_observed
                ),
                (0, 0, 0),
                "lost child work for {:?}: {counters:?}",
                endpoint.processor
            );
            if counters.completed_blocks == counters.submitted_blocks {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "pending child {:?}: {counters:?}",
                endpoint.processor
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn assert_observed_calls(
    app: &mut SynvelisApp,
    generation: u64,
    processors: [ProcessorId; 2],
    first_head: u64,
    window: usize,
    blocks: usize,
) {
    app.drain_control_reports();
    let drain = app.last_control_drain().process_outcomes;
    assert_eq!(drain.generation, Some(generation));
    assert_eq!(drain.loss_brackets.len(), processors.len());
    for bracket in &drain.loss_brackets {
        assert_eq!(bracket.outcome_overflows_after, 0, "{bracket:?}");
    }
    for id in processors {
        let mut calls = drain.outcomes.iter().filter(|call| call.processor == id);
        for i in 0..blocks {
            let call = calls.next().expect("missing process outcome");
            assert_eq!(call.generation, generation);
            assert_eq!(call.report.start, first_head + (i * window) as u64);
            assert_eq!(call.report.frames, u32::try_from(window).unwrap());
            assert_eq!(
                call.report.provenance,
                ProcessOutcomeProvenance::Observed,
                "{call:?}"
            );
        }
        assert!(calls.next().is_none());
    }
}

fn conversion_frame(report: &TransportApplicationReport, role: TransportConversionRole) -> i64 {
    report
        .conversions
        .iter()
        .find(|conversion| conversion.role == role)
        .unwrap_or_else(|| panic!("missing {role:?} conversion"))
        .media
        .value()
}

fn conversion_json(report: &TransportApplicationReport) -> Vec<Value> {
    report
        .conversions
        .iter()
        .map(|conversion| {
            json!({
                "role": format!("{:?}", conversion.role),
                "beat": format!("{}/{}", conversion.beat.num(), conversion.beat.den()),
                "media_frame": conversion.media.value(),
            })
        })
        .collect()
}

fn command_json(command: &TransportCommand) -> Value {
    match *command {
        TransportCommand::Play => json!({"kind":"Play"}),
        TransportCommand::Pause => json!({"kind":"Pause"}),
        TransportCommand::Stop => json!({"kind":"Stop"}),
        TransportCommand::Seek(position) => {
            json!({"kind":"Seek","position_frame":position.value()})
        }
        TransportCommand::SetLoop(range) => json!({
            "kind":"SetLoop",
            "start_frame":range.start().value(),
            "end_frame":range.end().value(),
        }),
        TransportCommand::ClearLoop => json!({"kind":"ClearLoop"}),
        _ => json!({"kind":"unknown"}),
    }
}

fn boundary_report_json(report: &TransportApplicationReport) -> Value {
    json!({
        "processor": report.processor.to_tagged(),
        "generation": report.generation,
        "call_start": report.call_start.frame(),
        "window_frames": report.window_frames,
        "tempo_revision": report.tempo_revision,
        "frame_base": "1/48000",
        "conversions": conversion_json(report),
        "commands": report.commands.iter().map(command_json).collect::<Vec<_>>(),
        "loop_wraps": report.loop_wraps.iter().map(|point| json!({
            "offset": point.offset,
            "kind": format!("{:?}", point.kind),
        })).collect::<Vec<_>>(),
        "plan": {
            "policy": format!("{:?}", report.plan.policy),
            "precision": format!("{:?}", report.plan.precision),
            "boundaries": report.plan.boundaries,
        },
    })
}

fn tick_evidence(report: &TransportApplicationReport) -> Value {
    let tick = report
        .automation
        .as_ref()
        .expect("automation tick evidence");
    assert_eq!(tick.evaluated, 1);
    assert_eq!(tick.events, 1);
    assert_eq!(tick.dispatch_errors, 0);
    assert!(!tick.gated);
    assert!(!tick.stale);
    json!({
        "evaluated": tick.evaluated,
        "events": tick.events,
        "dispatch_errors": tick.dispatch_errors,
        "gated": tick.gated,
        "stale": tick.stale,
    })
}

fn plan_snapshot(engine: &SessionRoutingEngine, processor: ProcessorId) -> Vec<Value> {
    engine
        .with_control_dispatch(|dispatch| {
            dispatch.last_plan(processor).map(|plan| {
                plan.events
                    .iter()
                    .filter_map(|event| {
                        let EventKind::ParamValue(param) = event.payload else {
                            return None;
                        };
                        Some(json!({
                            "position_frame": event.position.value(),
                            "source_sequence": event.source_sequence,
                            "param_id": param.param_id.0,
                            "normalized_value": param.value.get(),
                            "plan_generation": plan.generation.get(),
                        }))
                    })
                    .collect::<Vec<_>>()
            })
        })
        .flatten()
        .unwrap_or_default()
}

fn add_gain_automation_target(
    controller: &mut ProjectController,
    processor: ProcessorId,
    loop_start_ticks: i64,
    first_relative_frame: i64,
    second_relative_frame: i64,
) -> ParameterTargetId {
    apply(
        controller,
        ProjectOp::AddParameterTarget {
            name: "coexistence-gain".into(),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id: 0,
                flags_bits: ruviform_plugin_core::ParamFlags::AUTOMATABLE.bits(),
                min_value: 0.0,
                max_value: 2.0,
                default_value: 1.0,
            }),
            base: 0.5,
        },
    );
    let target = controller
        .live()
        .control
        .targets
        .values()
        .find(|target| target.owner == ControlOwner::Processor(processor))
        .unwrap()
        .id;
    apply(controller, ProjectOp::AddAutomationLane { target });
    let lane = *controller
        .live()
        .control
        .lanes
        .values()
        .find(|lane| lane.target == target)
        .map(|lane| &lane.id)
        .unwrap();
    apply(
        controller,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: BeatRange::try_new(BeatPoint::ZERO, BeatPoint::new(20, 1).unwrap()).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![
                    AutomationPoint {
                        pos: loop_relative_beat(loop_start_ticks, first_relative_frame),
                        value: FIRST_NORMALIZED,
                    },
                    AutomationPoint {
                        pos: loop_relative_beat(loop_start_ticks, second_relative_frame),
                        value: SECOND_NORMALIZED,
                    },
                ],
            },
            policy: ConflictPolicy::Replace,
        },
    );
    target
}

#[derive(Clone, Copy)]
struct CoexistenceProject {
    instrument_processor: ProcessorId,
    gain_processor: ProcessorId,
    gain_target: ParameterTargetId,
}

fn build_project(
    app: &mut SynvelisApp,
    root: &std::path::Path,
    instrument_descriptor: &str,
    gain_descriptor: &str,
    loop_start_ticks: i64,
    first_relative_frame: i64,
    second_relative_frame: i64,
) -> CoexistenceProject {
    let controller = app.workspace_mut().session_mut().controller_mut();
    apply(
        controller,
        ProjectOp::SetProjectPpqn {
            old_ppqn: 960,
            new_ppqn: PROJECT_PPQN,
            policy: PpqnConversionPolicy::Exact,
        },
    );
    apply(
        controller,
        ProjectOp::AddTempoEvent {
            tick: 1,
            bpm_milli: TEMPO_BPM_MILLI,
        },
    );

    let (_, instrument_strip, _) = add_track_strip(controller);
    let instrument_processor = insert_processor(
        controller,
        instrument_strip,
        TEST_INSTRUMENT,
        instrument_descriptor,
    );

    let (_, gain_strip, gain_lane) = add_track_strip(controller);
    let gain_processor = insert_gain_processor(controller, gain_strip, gain_descriptor);
    let gain_target = add_gain_automation_target(
        controller,
        gain_processor,
        loop_start_ticks,
        first_relative_frame,
        second_relative_frame,
    );
    let imported = import_constant_stereo_frames(controller, root, COEXIST_SOURCE_FRAMES);
    add_clip(
        controller,
        gain_lane,
        imported.commit.source_id,
        0,
        GAIN_CLIP_END,
        0,
    );
    CoexistenceProject {
        instrument_processor,
        gain_processor,
        gain_target,
    }
}

fn artifact_json(
    probe: &FixtureProbe,
    runner_path: &PathBuf,
    staged_fixture: &PathBuf,
    runner_size: u64,
    runner_sha256: &str,
    staged_size: u64,
    staged_sha256: &str,
) -> Value {
    json!({
        "fixture": {"path": probe.path, "sha256": probe.sha256},
        "runner": {"path": runner_path, "size": runner_size, "sha256": runner_sha256},
        "staged_fixture": {"path": staged_fixture, "size": staged_size, "sha256": staged_sha256},
        "runner_fixture_staging_hash_match": staged_sha256 == probe.sha256,
        "ruviform_resolved_revision": ruviform_revision(),
    })
}

fn loop_geometry(window: usize) -> (i64, i64, usize, usize) {
    let before_ticks = if window == 100 { 25 } else { 24 };
    let after_ticks = if window == 100 { 25 } else { 4 };
    let first = LOOKAHEAD_BLOCKS * window + usize::try_from(before_ticks * 64).unwrap();
    let period = usize::try_from((before_ticks + after_ticks) * 64).unwrap();
    (before_ticks, after_ticks, first, period)
}

fn observed_span_json(engine: &SessionRoutingEngine, processor: ProcessorId) -> Value {
    let span: TransportSpan = engine
        .with_control_dispatch(|dispatch| dispatch.last_observed_span(processor).copied())
        .flatten()
        .expect("observed instrument transport span");
    json!({
        "start_frame": span.start.frame(),
        "status": format!("{:?}", span.ctx.status),
        "position_ticks": span.ctx.position_ticks,
        "loop_ticks": span.ctx.loop_ticks,
        "loop_occurrence": span.ctx.occurrence.get(),
        "transport_generation": span.ctx.transport_generation.get(),
        "plan_generation": span.ctx.plan_generation.get(),
    })
}

struct PcmObservation {
    click_positions: Vec<usize>,
    evidence: Value,
}

fn analyze_pcm(
    report: &synvelis_player::driver::PlayReport,
    window: usize,
    first_offset: usize,
    second_offset: usize,
    expected_clicks: &[usize],
) -> PcmObservation {
    assert_eq!(report.pcm.len(), 2);
    assert_eq!(report.pcm[0].len(), report.pcm[1].len());
    assert_eq!(report.pcm[0].len(), usize::try_from(report.frames).unwrap());
    let mut click_positions = Vec::new();
    let mut max_instrument_nonclick = 0.0_f32;
    let mut max_instrument_click_diff = 0.0_f32;
    let mut max_gain_diff = 0.0_f32;
    let mut compared_gain_frames = 0_usize;
    let measurement_start = LOOKAHEAD_BLOCKS * window;
    let measurement_end = measurement_start + 2 * window;
    for (index, (left, right)) in report.pcm[0].iter().zip(&report.pcm[1]).enumerate() {
        // The master mix is the sum of two independent stereo chains.
        // test_instrument is center/identical (I,I); constant-input
        // test_gain is anti-phase (+G,-G). Therefore I=(L+R)/2 and
        // G=(L-R)/2 reconstruct the two chains without a solo/mute bypass.
        let instrument = (left + right) * 0.5;
        let gain_positive = (left - right) * 0.5;
        let click_diff = (instrument - CLICK).abs();
        if click_diff <= TOLERANCE {
            click_positions.push(index);
            max_instrument_click_diff = max_instrument_click_diff.max(click_diff);
        } else {
            let nonclick = instrument.abs();
            max_instrument_nonclick = max_instrument_nonclick.max(nonclick);
            assert!(
                nonclick <= TOLERANCE,
                "instrument non-click frame {index} was not silent after chain separation: {instrument}"
            );
        }
        if (measurement_start..measurement_end).contains(&index) {
            let measurement_frame = index - measurement_start;
            let (block, in_block) = (measurement_frame / window, measurement_frame % window);
            let expected_gain = if block == 0 {
                if in_block < first_offset {
                    1.0
                } else {
                    FIRST_GAIN
                }
            } else if in_block < second_offset {
                FIRST_GAIN
            } else {
                SECOND_GAIN
            };
            let diff = (gain_positive - INPUT * expected_gain).abs();
            max_gain_diff = max_gain_diff.max(diff);
            assert!(
                diff <= TOLERANCE,
                "gain PCM mismatch at output frame {index} (measurement block {block}, in-block {in_block}): \
                 observed magnitude {gain_positive}, expected {}",
                INPUT * expected_gain
            );
            compared_gain_frames += 1;
        }
    }
    assert_eq!(
        click_positions, expected_clicks,
        "loop-derived click positions differ after independent chain separation"
    );
    PcmObservation {
        click_positions: click_positions.clone(),
        evidence: json!({
            "separation_law": "master L=instrument+gain and R=instrument-gain; instrument=(L+R)/2, positive gain magnitude=(L-R)/2",
            "channel_placement": "test_instrument is center/identical stereo; constant-input test_gain is anti-phase because the imported stereo input is (+0.25,-0.25). No solo/mute or endpoint bypass is used.",
            "independent_click_law": {
                "law": "loop start + before_ticks*64 frames plus L1 lookahead 2*W; the post-wrap click repeats after (before_ticks+after_ticks)*64 frames",
                "host_project_ppqn": PROJECT_PPQN,
                "adapter_projection_ppqn": ADAPTER_PPQN,
                "frames_per_host_tick_at_93_750_bpm": 64,
                "expected_click_frames": expected_clicks,
                "observed_click_frames": click_positions,
                "max_click_amplitude_diff": max_instrument_click_diff,
                "max_nonclick_instrument_magnitude": max_instrument_nonclick,
            },
            "independent_gain_pcm_law": {
                "law": "plain_gain = normalized * 2; the event's own frame and later frames use the new gain",
                "host_normalized_values": [FIRST_NORMALIZED, SECOND_NORMALIZED],
                "plain_gains": [FIRST_GAIN, SECOND_GAIN],
                "measurement_output_range": {"start": measurement_start, "end": measurement_end},
                "measured_physical_blocks": [
                    {"block": 0, "initial_gain": 1.0, "event_offset": first_offset, "post_event_gain": FIRST_GAIN},
                    {"block": 1, "initial_gain": FIRST_GAIN, "event_offset": second_offset, "post_event_gain": SECOND_GAIN},
                ],
                "compared_frames": compared_gain_frames,
                "max_abs_diff_positive_magnitude": max_gain_diff,
                "tolerance": TOLERANCE,
            },
        }),
    }
}

#[expect(clippy::too_many_lines)] // sequential real-ABI coexistence row scenario
fn exercise_positive_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    artifacts: &Value,
    window: usize,
    label: &str,
    first_offset: usize,
) -> Value {
    let second_offset = usize::from(first_offset == 0);
    let first_relative = i64::try_from(first_offset).unwrap();
    let second_relative = i64::try_from(window + second_offset).unwrap();
    let (before_ticks, after_ticks, first_click, period) = loop_geometry(window);
    let second_click = first_click + period;
    let total_blocks = second_click / window + 2;
    let loop_start_ticks = LOOP_QUARTER * i64::from(PROJECT_PPQN) - before_ticks;
    let loop_end_ticks = LOOP_QUARTER * i64::from(PROJECT_PPQN) + after_ticks;
    let root = scratch(&format!(
        "{}-loop-automation-W{window}-O{first_offset}",
        probe.format
    ));
    std::fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        format!("tim03-l1-loop-automation-W{window}-O{first_offset}"),
    ));
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let project = build_project(
        &mut app,
        &root,
        instrument.id,
        probe.gain.id,
        loop_start_ticks,
        first_relative,
        second_relative,
    );
    let observed = compose_routing_engine_with_out_of_process_and_boundaries_observed(
        &mut app,
        session_config_with_block_frames(root.join("media"), window),
        Vec::new(),
        vec![
            ProductOutOfProcessPlugin {
                spec: OutOfProcessSpec::new(instrument, runner.clone()),
                params: Vec::new(),
            },
            ProductOutOfProcessPlugin {
                spec: OutOfProcessSpec::new(probe.gain, runner.clone()),
                params: vec![gain_param()],
            },
        ],
        vec![
            (project.instrument_processor, boundary_declaration()),
            (project.gain_processor, boundary_declaration()),
        ],
    )
    .expect("production instrument/gain coexistence composition");
    let engine = observed.engine;
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: format!("tim03-l1-loop-automation-W{window}-O{first_offset}"),
            },
            revision,
        )
        .unwrap();

    let (generation, _activation) =
        activate_generation_paced(&engine, "loop/automation coexistence activation");
    assert_eq!(engine.control_generation(), Some(generation));
    assert_eq!(engine.control_frame_base(), Some(frame_base()));
    let endpoints = engine.plugin_state_handles(generation);
    assert_eq!(endpoints.len(), 2);
    let run_block = || {
        wait_for_children(&observed.failure_observer, &endpoints);
        let report = engine.run(1, PumpPolicy::Every(1)).unwrap();
        assert_eq!(report.frames, window as u64);
        assert_eq!(report.pcm.len(), 2);
        report
    };
    // Activation may already have produced an initial instrument click. Flush
    // the L1 lookahead pipeline before the measured public transport batch;
    // those frames are not part of the row's positive evidence.
    for _ in 0..4 {
        run_block();
    }
    let _ = engine.control_drain_observations();
    app.drain_control_reports();

    let initial_commands = [
        TransportApplicationCommand::SetLoop {
            start: beat_ticks(loop_start_ticks),
            end: beat_ticks(loop_end_ticks),
        },
        TransportApplicationCommand::Seek(beat_ticks(loop_start_ticks)),
        TransportApplicationCommand::Play,
    ];
    // Align the gain node's transport scheduling clock through the same
    // public window head before installing its automation plan. This gain
    // transport batch is not oracle evidence (test_gain ignores transport);
    // it only keeps absolute media positions in the two independent chains
    // comparable under the shared production clock.
    let gain_initial = engine
        .control_apply_transport(
            app.workspace().session().project(),
            project.gain_processor,
            &initial_commands,
            Some(loop_relative_beat(loop_start_ticks, first_relative)),
        )
        .expect("gain scheduling-clock alignment plus automation application");
    let first = engine
        .control_apply_transport(
            app.workspace().session().project(),
            project.instrument_processor,
            &initial_commands,
            None,
        )
        .expect("instrument loop/transport application");
    assert_eq!(gain_initial.call_start, first.call_start);
    let first_tick = tick_evidence(&gain_initial);
    let first_plan = plan_snapshot(&engine, project.gain_processor);
    let first_head = first.call_start.frame();
    let mut measured = run_block();
    let mut cycles = engine.control_drain_observations();

    let second = engine
        .control_apply_transport(
            app.workspace().session().project(),
            project.gain_processor,
            &[],
            Some(loop_relative_beat(loop_start_ticks, second_relative)),
        )
        .expect("second ordered automation application");
    let second_tick = tick_evidence(&second);
    let second_plan = plan_snapshot(&engine, project.gain_processor);
    let second_head = second.call_start.frame();
    assert_eq!(second_head, first_head + window as u64);
    for _ in 1..total_blocks {
        append_play_report(&mut measured, run_block());
    }
    wait_for_children(&observed.failure_observer, &endpoints);
    cycles.extend(engine.control_drain_observations());
    assert_observed_calls(
        &mut app,
        generation,
        [project.instrument_processor, project.gain_processor],
        first_head,
        window,
        total_blocks,
    );

    let (first_call, first_frame_offset, first_position) =
        find_dispatched(&cycles, project.gain_target, FIRST_NORMALIZED);
    let (second_call, second_frame_offset, second_position) =
        find_dispatched(&cycles, project.gain_target, SECOND_NORMALIZED);
    let loop_start_frame = conversion_frame(&gain_initial, TransportConversionRole::LoopStart);
    let first_automation_frame = if first_relative == 0 {
        // The transport conversion cache records one role per distinct beat.
        // Offset 0 is exactly the loop start, so the shared conversion is
        // reported as LoopStart rather than duplicated as Automation.
        loop_start_frame
    } else {
        conversion_frame(&gain_initial, TransportConversionRole::Automation)
    };
    let second_automation_frame = conversion_frame(&second, TransportConversionRole::Automation);
    assert_eq!(first_automation_frame - loop_start_frame, first_relative);
    assert_eq!(second_automation_frame - loop_start_frame, second_relative);
    let transport_anchor = i64::try_from(first_head).unwrap() - loop_start_frame;
    let first_expected_physical = first_automation_frame + transport_anchor;
    let second_expected_physical = second_automation_frame + transport_anchor;
    assert_eq!(first_position, first_automation_frame);
    assert_eq!(second_position, second_automation_frame);
    assert_eq!(first_call, first_head);
    assert_eq!(second_call, second_head);
    assert_eq!(first_frame_offset, u32::try_from(first_offset).unwrap());
    assert_eq!(second_frame_offset, u32::try_from(second_offset).unwrap());
    assert_eq!(
        first_call + u64::from(first_frame_offset),
        u64::try_from(first_expected_physical).unwrap()
    );
    assert_eq!(
        second_call + u64::from(second_frame_offset),
        u64::try_from(second_expected_physical).unwrap()
    );

    let expected_clicks = vec![first_click, second_click];
    let pcm = analyze_pcm(
        &measured,
        window,
        first_offset,
        second_offset,
        &expected_clicks,
    );
    let span = observed_span_json(&engine, project.instrument_processor);
    assert!(span["loop_occurrence"].as_u64().unwrap() >= 1);
    let first_plan_generation = first_plan[0]["plan_generation"].as_u64().unwrap();
    let second_plan_generation = second_plan[0]["plan_generation"].as_u64().unwrap();
    assert!(second_plan_generation > first_plan_generation);

    json!({
        "schema": "tim03-l1-loop-automation-coexistence/v1",
        "case_id": format!("{}-w{}-offset-{}-loop-automation-coexistence", probe.format, window, label),
        "run_id": format!("{}-w{}-offset-{}-single-production-run", probe.format, window, label),
        "test": format!("tim03_l1_loop_automation_coexistence::{}_loop_automation_coexistence", probe.format),
        "format": probe.format,
        "verdict": "Pass",
        "reason": Value::Null,
        "environment": {"os": env::consts::OS, "arch": env::consts::ARCH},
        "artifacts": artifacts.clone(),
        "production_wiring": {
            "seam": "compose_routing_engine_with_out_of_process_and_boundaries_observed",
            "observed_process_calls_per_chain": total_blocks,
            "generation": generation,
            "instrument_chain": "independent track strip: production SetLoop/Seek/Play -> PluginNode -> real ABI test_instrument",
            "gain_chain": "independent track strip: constant imported media -> real ABI test_gain driven by production ProjectOp automation",
            "automation_path": "ProjectOp::AddParameterTarget/AddAutomationLane/WriteAutomationRegion + control_apply_transport automation tick",
            "transport_path": "TransportApplicationCommand::SetLoop/Seek/Play through control_apply_transport",
            "same_production_transport_control_clock": true,
            "direct_endpoint_injection": false,
            "runner_bypass": false,
            "caller_supplied_transport_info": false,
            "test_only_child_seeding": false,
            "child_argv_env_value_injection": false,
        },
        "block_geometry": {
            "window_frames": window,
            "lookahead_blocks": LOOKAHEAD_BLOCKS,
            "latency_frames": LOOKAHEAD_BLOCKS * window,
            "requested_offset": {"label": label, "numeric": first_offset},
            "second_ordered_offset": second_offset,
            "last_label_interpretation": "last = W-1",
            "classification": "in-window-valid",
            "offset_equal_window_clamped_to_valid": false,
        },
        "clock_correlation": {
            "run_id": format!("{}-w{}-offset-{}-single-production-run", probe.format, window, label),
            "control_generation": generation,
            "tempo_revision": first.tempo_revision,
            "transport_anchor_frames": transport_anchor,
            "initial_call_start": first_head,
            "second_call_start": second_head,
            "window_frames": window,
            "measured_output_frames": measured.frames,
            "correlation_meaning": "both chain observations were produced by one run under one production transport/control clock; this is cross-chain coexistence evidence only",
        },
        "instrument_chain": {
            "chain_id": "instrument-natural-loop-transport",
            "processor": project.instrument_processor.to_tagged(),
            "descriptor": {"id": instrument.id, "name": instrument.name},
            "production_transport_commands": ["SetLoop", "Seek", "Play"],
            "loop_range_host_ticks": {"start": loop_start_ticks, "end": loop_end_ticks},
            "loop_period_frames_at_committed_tempo": (before_ticks + after_ticks) * 64,
            "committed_tempo_map": {
                "project_ppqn": PROJECT_PPQN,
                "adapter_projection_ppqn": ADAPTER_PPQN,
                "tempo_events": [
                    {"tick": 0, "bpm_milli": 120_000},
                    {"tick": 1, "bpm_milli": TEMPO_BPM_MILLI},
                ],
                "revision": first.tempo_revision,
            },
            "boundary_plan_snapshots": {
                "gain_scheduling_alignment": boundary_report_json(&gain_initial),
                "instrument_initial": boundary_report_json(&first),
                "second_control_application": boundary_report_json(&second),
            },
            "observed_transport_span": span,
            "observed_click_positions": pcm.click_positions,
            "expected_click_positions": expected_clicks,
        },
        "gain_chain": {
            "chain_id": "gain-frame-offset-automation",
            "processor": project.gain_processor.to_tagged(),
            "target": project.gain_target.to_tagged(),
            "descriptor": {"id": probe.gain.id, "name": probe.gain.name},
            "automation_region": {
                "interpolation": "Step",
                "range_beats": "0/1..20/1",
                "points": [
                    {"loop_relative_frame": first_relative, "media_frame": first_automation_frame, "normalized": FIRST_NORMALIZED, "plain_gain": FIRST_GAIN},
                    {"loop_relative_frame": second_relative, "media_frame": second_automation_frame, "normalized": SECOND_NORMALIZED, "plain_gain": SECOND_GAIN},
                ],
                "same_window_multi_event_positive": false,
            },
            "control_ticks": {"first": first_tick, "second": second_tick},
            "plan_snapshots": {"first": first_plan, "second": second_plan},
            "control_ledger": {
                "first": {
                    "position_frame": first_position,
                    "call_start": first_call,
                    "frame_offset": first_frame_offset,
                    "reconstructed_physical_frame": first_call + u64::from(first_frame_offset),
                    "expected_physical_frame": first_expected_physical,
                    "transport_anchor_frames": transport_anchor,
                    "dispatch_stage": "Dispatched",
                },
                "second": {
                    "position_frame": second_position,
                    "call_start": second_call,
                    "frame_offset": second_frame_offset,
                    "reconstructed_physical_frame": second_call + u64::from(second_frame_offset),
                    "expected_physical_frame": second_expected_physical,
                    "transport_anchor_frames": transport_anchor,
                    "dispatch_stage": "Dispatched",
                },
                "ordering_judged_in_ledger_and_pcm": true,
                "ordering_limit": "ordered control applications in consecutive process windows; not same-window multi-event ordering",
            },
            "pcm_oracle": pcm.evidence,
        },
        "claim_boundary": {
            "cross_chain_coexistence_non_interference": true,
            "same_plugin_simultaneous_ordering_claimed": false,
            "same_plugin_simultaneous_ordering_reason": "test_instrument has no independently separable automatable gain/voice pair in one plugin instance; the row correlates two separate plugin chains only",
            "natural_loop_and_automation_interpreted_separately": true,
        },
    })
}

fn invalid_offset_row(
    probe: &FixtureProbe,
    artifacts: &Value,
    window: usize,
    label: &str,
    offset: usize,
) -> Value {
    json!({
        "schema": "tim03-l1-loop-automation-coexistence/v1",
        "case_id": format!("{}-w{}-offset-{}-invalid", probe.format, window, label),
        "run_id": Value::Null,
        "test": format!("tim03_l1_loop_automation_coexistence::{}_loop_automation_coexistence", probe.format),
        "format": probe.format,
        "verdict": "NotRun",
        "reason": "typed-invalid-out-of-window: requested offset equals the window length and therefore denotes the next block head, not an in-window frame offset; no clamp was applied",
        "environment": {"os": env::consts::OS, "arch": env::consts::ARCH},
        "artifacts": artifacts.clone(),
        "block_geometry": {
            "window_frames": window,
            "lookahead_blocks": LOOKAHEAD_BLOCKS,
            "latency_frames": LOOKAHEAD_BLOCKS * window,
            "requested_offset": {"label": label, "numeric": offset},
            "last_label_interpretation": "last = W-1",
            "classification": "typed-invalid-out-of-window",
            "offset_equal_window_clamped_to_valid": false,
        },
        "chain_id": ["instrument-natural-loop-transport", "gain-frame-offset-automation"],
    })
}

fn unsupported_same_plugin_rows(
    probe: &FixtureProbe,
    artifacts: &Value,
    window: usize,
) -> Vec<Value> {
    [("same-plugin-simultaneous-ordering", "one plugin instance would need independently separable musical click/voice output and automatable gain ordering in the same instance")]
        .into_iter()
        .map(|(id, meaning)| {
            json!({
                "schema": "tim03-l1-loop-automation-coexistence/v1",
                "case_id": format!("{}-w{}-{}", probe.format, window, id),
                "run_id": Value::Null,
                "test": format!("tim03_l1_loop_automation_coexistence::{}_loop_automation_coexistence", probe.format),
                "format": probe.format,
                "verdict": "Unsupported",
                "reason": format!("current fixture/production topology cannot express {meaning}; cross-chain coexistence evidence is not promoted to same-plugin simultaneous ordering"),
                "environment": {"os": env::consts::OS, "arch": env::consts::ARCH},
                "artifacts": artifacts.clone(),
                "block_geometry": {
                    "window_frames": window,
                    "last_label_interpretation": "last = W-1",
                    "classification": "unsupported-by-current-fixture-topology",
                    "fake_evidence_promoted": false,
                },
                "claim_boundary": {
                    "same_plugin_simultaneous_ordering_claimed": false,
                    "cross_chain_coexistence_not_promoted": true,
                },
            })
        })
        .collect()
}

fn exercise_format(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    assert!(probe.path.is_file());
    let runner = runner_program(runner_env, runner_stem);
    let runner_path = PathBuf::from(&runner);
    let staged_fixture = stage_fixture_sibling(probe, &runner_path);
    let (runner_size, runner_sha256) = file_facts(&runner_path);
    let (staged_size, staged_sha256) = file_facts(&staged_fixture);
    assert_eq!(staged_sha256, probe.sha256);
    assert_eq!(staged_size, probe.path.metadata().unwrap().len());
    let artifacts = artifact_json(
        probe,
        &runner_path,
        &staged_fixture,
        runner_size,
        &runner_sha256,
        staged_size,
        &staged_sha256,
    );

    let mut positive = 0_usize;
    let mut invalid = 0_usize;
    let mut unsupported = 0_usize;
    for window in [100_usize, 128, 256] {
        for (label, offset) in [("0", 0_usize), ("1", 1), ("100", 100), ("last", window - 1)] {
            if offset < window {
                let row = exercise_positive_row(probe, &runner, &artifacts, window, label, offset);
                positive += 1;
                println!("tim03-l1-loop-automation-coexistence-row {row}");
            } else {
                let row = invalid_offset_row(probe, &artifacts, window, label, offset);
                invalid += 1;
                println!("tim03-l1-loop-automation-coexistence-row {row}");
            }
        }
        for row in unsupported_same_plugin_rows(probe, &artifacts, window) {
            unsupported += 1;
            println!("tim03-l1-loop-automation-coexistence-row {row}");
        }
    }
    assert_eq!(positive, 11);
    assert_eq!(invalid, 1);
    assert_eq!(unsupported, 3);
    println!(
        "tim03-l1-loop-automation-coexistence-summary {}",
        json!({
            "schema": "tim03-l1-loop-automation-coexistence-summary/v1",
            "format": probe.format,
            "positive_rows": positive,
            "invalid_not_run_rows": invalid,
            "unsupported_rows": unsupported,
            "zero_test": false,
            "all_rows_ignored_or_skipped": false,
            "same_plugin_simultaneous_ordering_pass_rows": 0,
            "cross_chain_rows": positive,
            "not_run": [
                "arbitrary interior command scheduling",
                "same-window multi-event automation",
                "precision certification/CapabilityMatrix provenance",
                "production scan/registry",
                "endpoint detach receipt",
                "TIM-04 state quality",
                "GUI/EXT-L3/3OS/AudioLens cross-consumer"
            ],
        })
    );
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-tim03-loop-automation-coexistence`)"]
fn vst3_loop_automation_coexistence() {
    let (probe, _library) = load_vst3();
    exercise_format(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-tim03-loop-automation-coexistence`)"]
fn clap_loop_automation_coexistence() {
    let (probe, _library) = load_clap();
    exercise_format(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

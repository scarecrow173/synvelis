//! TIM-03 production real-ABI dedicated fault-isolation oracle.
//!
//! The fault chain and the independent gain chain are separate track
//! strips that mix only at the master. Fault arming is ordinary project
//! automation evaluated through the production control surface; this
//! test never injects endpoint commands, seeds a runner, supplies a
//! caller-owned `TransportInfo`, or arms the child through argv/env.

mod common;

use std::env;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use common::tim03_l1::*;
use ruviform_media_core::{InBlockTransportSupport, ScheduleBudget};
use ruviform_plugin_core::LifecycleState;
use ruviform_plugin_host::{
    FailureCause, HostNotification, OutOfProcessIsolation, OutOfProcessSpec, PluginHandle,
};
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::{
    ObservedRoutingComposition, PluginHostFailureObserver,
    compose_routing_engine_with_out_of_process_and_boundaries_observed,
};
use synvelis_app::engine::{TransportApplicationCommand, TransportConversionRole};
use synvelis_app::{ProductOutOfProcessPlugin, SynvelisApp};
use synvelis_player::driver::PumpPolicy;
use synvelis_player::{BoundaryDeclaration, TimingPrecision};
use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange, ConflictPolicy,
    ControlOwner, Interpolation, ParamMapping, ParameterRole, ParameterTargetId, ProcessorId,
    ProjectController, ProjectOp, TargetCapability, ValueKind,
};

const GAIN_NORMALIZED: f64 = 0.375;
const GAIN_EXPECTED: f32 = 0.75;
const FAULT_NONE_PLAIN: f64 = 0.0;
const FAULT_ABORT_PLAIN: f64 = 1.5;
const FAULT_HANG_PLAIN: f64 = 3.5;
const FAULT_PLAIN_RANGE: f64 = 9.0;
const AUTOMATION_FRAME: i64 = 640;
const COMMAND_TIMEOUT_MS: u64 = 500;
const RT_PROXY_BLOCK_BUDGET_US: u128 = 100_000;
const TEARDOWN_BUDGET_MS: u128 = 3_000;
const HANG_DRAIN_BUDGET_MS: u128 = 1_500;
const POST_FAULT_EXCLUDE_BLOCKS: usize = 3;
const PROBE_BLOCKS: usize = 6;

#[derive(Clone, Copy)]
struct FaultCase {
    mode: &'static str,
    plain: f64,
}

const NONE: FaultCase = FaultCase {
    mode: "none",
    plain: FAULT_NONE_PLAIN,
};
const ABORT: FaultCase = FaultCase {
    mode: "abort",
    plain: FAULT_ABORT_PLAIN,
};
const HANG: FaultCase = FaultCase {
    mode: "hang",
    plain: FAULT_HANG_PLAIN,
};

fn normalized_fault(plain: f64) -> f64 {
    plain / FAULT_PLAIN_RANGE
}

fn automation_beat() -> BeatPoint {
    // Default project tempo is exactly 120 BPM, so one beat is 24_000
    // frames at 48 kHz. 2/75 beat is exactly media frame 640.
    BeatPoint::new(2, 75).unwrap()
}

fn boundary_declaration() -> BoundaryDeclaration {
    BoundaryDeclaration {
        precision: TimingPrecision::FrameAccurateEvents,
        in_block: InBlockTransportSupport::Unknown,
        consent: None,
        budget: ScheduleBudget::new(64, 256, 16, 4096),
    }
}

struct AutomationTargetSpec {
    name: &'static str,
    param_id: u32,
    flags_bits: u32,
    min_value: f64,
    max_value: f64,
    default_value: f64,
    base_normalized: f64,
    armed_normalized: f64,
}

fn add_stepped_target(
    controller: &mut ProjectController,
    processor: ProcessorId,
    spec: &AutomationTargetSpec,
) -> ParameterTargetId {
    apply(
        controller,
        ProjectOp::AddParameterTarget {
            name: spec.name.into(),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id: spec.param_id,
                flags_bits: spec.flags_bits,
                min_value: spec.min_value,
                max_value: spec.max_value,
                default_value: spec.default_value,
            }),
            base: spec.base_normalized,
        },
    );
    let target = controller
        .live()
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Processor(processor)
                && target.capability.as_ref().is_some_and(|capability| {
                    capability.param_id == spec.param_id
                        && (capability.min_value - spec.min_value).abs() <= f64::EPSILON
                        && (capability.max_value - spec.max_value).abs() <= f64::EPSILON
                })
        })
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
                range: BeatRange::try_new(
                    BeatPoint::new(0, 1).unwrap(),
                    BeatPoint::new(2, 1).unwrap(),
                )
                .unwrap(),
                interpolation: Interpolation::Step,
                points: vec![
                    AutomationPoint {
                        pos: BeatPoint::new(0, 1).unwrap(),
                        value: spec.base_normalized,
                    },
                    AutomationPoint {
                        pos: automation_beat(),
                        value: spec.armed_normalized,
                    },
                    AutomationPoint {
                        pos: BeatPoint::new(1, 1).unwrap(),
                        value: spec.armed_normalized,
                    },
                ],
            },
            policy: ConflictPolicy::Replace,
        },
    );
    target
}

#[derive(Clone, Copy)]
struct FaultProject {
    fault_processor: ProcessorId,
    gain_processor: ProcessorId,
    fault_target: ParameterTargetId,
    gain_target: ParameterTargetId,
}

fn build_project(
    app: &mut SynvelisApp,
    root: &std::path::Path,
    fault_descriptor: &str,
    gain_descriptor: &str,
    fault_normalized: f64,
) -> FaultProject {
    let controller = app.workspace_mut().session_mut().controller_mut();
    let (_, fault_strip, _) = add_track_strip(controller);
    let fault_processor = insert_processor(controller, fault_strip, TEST_FAULT, fault_descriptor);
    let fault_target = add_stepped_target(
        controller,
        fault_processor,
        &AutomationTargetSpec {
            name: "fault",
            param_id: 0,
            flags_bits: ruviform_plugin_core::ParamFlags::AUTOMATABLE
                .union(ruviform_plugin_core::ParamFlags::STEPPED)
                .bits(),
            min_value: 0.0,
            max_value: FAULT_PLAIN_RANGE,
            default_value: 0.0,
            base_normalized: 0.0,
            armed_normalized: fault_normalized,
        },
    );

    let (_, gain_strip, gain_lane) = add_track_strip(controller);
    let gain_processor = insert_gain_processor(controller, gain_strip, gain_descriptor);
    let gain_target = add_stepped_target(
        controller,
        gain_processor,
        &AutomationTargetSpec {
            name: "gain",
            param_id: 0,
            flags_bits: ruviform_plugin_core::ParamFlags::AUTOMATABLE.bits(),
            min_value: 0.0,
            max_value: 2.0,
            default_value: 1.0,
            base_normalized: 1.0,
            armed_normalized: GAIN_NORMALIZED,
        },
    );
    let imported = import_constant_stereo(controller, root);
    add_clip(
        controller,
        gain_lane,
        imported.commit.source_id,
        0,
        FIRST_CLIP_END,
        0,
    );
    FaultProject {
        fault_processor,
        gain_processor,
        fault_target,
        gain_target,
    }
}

fn dedicated_spec(
    descriptor: ruviform_plugin_core::PluginDescriptor,
    runner: &std::ffi::OsString,
) -> OutOfProcessSpec {
    let mut spec = OutOfProcessSpec::new(descriptor, runner.clone());
    spec.command_timeout = Duration::from_millis(COMMAND_TIMEOUT_MS);
    spec.isolation = OutOfProcessIsolation::Dedicated;
    spec
}

struct TimedRun {
    report: synvelis_player::driver::PlayReport,
    max_engine_call_us: u128,
    total_engine_call_us: u128,
    calls: usize,
}

fn run_timed(engine: &synvelis_app::SessionRoutingEngine, blocks: usize) -> TimedRun {
    let mut pcm = vec![Vec::new(), Vec::new()];
    let mut crc = 0_u64;
    let mut max_engine_call_us = 0_u128;
    let mut total_engine_call_us = 0_u128;
    for _ in 0..blocks {
        thread::sleep(Duration::from_millis(20));
        let started = Instant::now();
        let one = engine.run(1, PumpPolicy::Every(1)).unwrap();
        let elapsed = started.elapsed().as_micros();
        max_engine_call_us = max_engine_call_us.max(elapsed);
        total_engine_call_us += elapsed;
        assert!(
            elapsed <= RT_PROXY_BLOCK_BUDGET_US,
            "RT proxy engine.run exceeded bounded wall-clock budget: {elapsed} us"
        );
        for (out, input) in pcm.iter_mut().zip(&one.pcm) {
            out.extend_from_slice(input);
        }
        crc = crc.wrapping_mul(31).wrapping_add(one.crc);
    }
    TimedRun {
        report: synvelis_player::driver::PlayReport {
            pcm,
            crc,
            frames: (blocks * BLOCK_FRAMES) as u64,
        },
        max_engine_call_us,
        total_engine_call_us,
        calls: blocks,
    }
}

fn wait_for_failure(
    observer: &PluginHostFailureObserver,
    handle: PluginHandle,
    timeout: Duration,
) -> HostNotification {
    let deadline = Instant::now() + timeout;
    loop {
        match observer.try_recv_notification() {
            Some(notification @ HostNotification::InstanceFailed { handle: failed, .. })
                if failed == handle =>
            {
                return notification;
            }
            Some(notification) => panic!("unexpected failure notification: {notification:?}"),
            None if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
            None => panic!("typed failure notification not observed within {timeout:?}"),
        }
    }
}

fn assert_no_failure_notification(observer: &PluginHostFailureObserver, quiet: Duration) {
    let deadline = Instant::now() + quiet;
    while Instant::now() < deadline {
        assert!(
            observer.try_recv_notification().is_none(),
            "baseline none emitted a failure notification"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn pcm_proof(probe: &TimedRun) -> (Vec<Value>, Vec<usize>) {
    assert_eq!(probe.report.frames, (PROBE_BLOCKS * BLOCK_FRAMES) as u64);
    let mut classes = Vec::new();
    classify_blocks(0, &probe.report.pcm[0], &probe.report.pcm[1], &mut classes);
    let matching = (POST_FAULT_EXCLUDE_BLOCKS..PROBE_BLOCKS)
        .filter(|block| classes[*block]["class"] == json!("input*0.75"))
        .collect::<Vec<_>>();
    assert_eq!(
        matching,
        vec![3, 4, 5],
        "independent gain PCM was not input*0.75 in every post-exclusion block: {classes:?}"
    );
    (classes, matching)
}

fn automation_conversion_frame(report: &synvelis_app::engine::TransportApplicationReport) -> i64 {
    report
        .conversions
        .iter()
        .find(|conversion| conversion.role == TransportConversionRole::Automation)
        .expect("automation conversion evidence")
        .media
        .value()
}

struct CaseContext {
    format: &'static str,
    _library: Box<dyn std::any::Any>,
    fault_descriptor: ruviform_plugin_core::PluginDescriptor,
    gain_descriptor: ruviform_plugin_core::PluginDescriptor,
    runner: std::ffi::OsString,
    runner_path: PathBuf,
    runner_size: u64,
    runner_sha256: String,
    fixture_path: PathBuf,
    fixture_sha256: String,
    staged_fixture: PathBuf,
    staged_size: u64,
    staged_sha256: String,
    root: PathBuf,
    fault_normalized: f64,
}

fn prepare_case(format: &str, case: FaultCase) -> CaseContext {
    let (probe, library) = match format {
        "vst3" => {
            let (probe, library) = load_vst3();
            (probe, Box::new(library) as Box<dyn std::any::Any>)
        }
        "clap" => {
            let (probe, library) = load_clap();
            (probe, Box::new(library) as Box<dyn std::any::Any>)
        }
        other => panic!("unknown format {other}"),
    };
    let (runner_env, runner_stem) = match format {
        "vst3" => (VST3_RUNNER_ENV, VST3_RUNNER_STEM),
        "clap" => (CLAP_RUNNER_ENV, CLAP_RUNNER_STEM),
        other => panic!("unknown format {other}"),
    };
    let runner = runner_program(runner_env, runner_stem);
    let runner_path = PathBuf::from(&runner);
    let staged_fixture = stage_fixture_sibling(&probe, &runner_path);
    let (runner_size, runner_sha256) = file_facts(&runner_path);
    let (staged_size, staged_sha256) = file_facts(&staged_fixture);
    assert_eq!(staged_sha256, probe.sha256);
    CaseContext {
        format: probe.format,
        _library: library,
        fault_descriptor: descriptor_named(&probe, TEST_FAULT),
        gain_descriptor: probe.gain,
        runner,
        runner_path,
        runner_size,
        runner_sha256,
        fixture_path: probe.path,
        fixture_sha256: probe.sha256,
        staged_fixture,
        staged_size,
        staged_sha256,
        root: scratch(&format!("{}-fault-isolation-{}", probe.format, case.mode)),
        fault_normalized: normalized_fault(case.plain),
    }
}

struct LiveCase {
    app: SynvelisApp,
    engine: synvelis_app::SessionRoutingEngine,
    failure_observer: PluginHostFailureObserver,
    report_drain: synvelis_player::PluginReportDrain,
    project: FaultProject,
    generation: u64,
    activation_frames: u64,
    fault_handle: PluginHandle,
    gain_handle: PluginHandle,
}

fn compose_case(context: &CaseContext, case: FaultCase) -> LiveCase {
    std::fs::create_dir_all(context.root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        format!("tim03-l1-fault-isolation-{}-{}", context.format, case.mode),
    ));
    let project = build_project(
        &mut app,
        &context.root,
        context.fault_descriptor.id,
        context.gain_descriptor.id,
        context.fault_normalized,
    );
    let composition = compose_routing_engine_with_out_of_process_and_boundaries_observed(
        &mut app,
        session_config(context.root.join("media")),
        Vec::new(),
        vec![
            ProductOutOfProcessPlugin {
                spec: dedicated_spec(context.fault_descriptor, &context.runner),
                params: vec![fault_param()],
            },
            ProductOutOfProcessPlugin {
                spec: dedicated_spec(context.gain_descriptor, &context.runner),
                params: vec![gain_param()],
            },
        ],
        vec![
            (project.fault_processor, boundary_declaration()),
            (project.gain_processor, boundary_declaration()),
        ],
    )
    .expect("dedicated fault/gain production composition");
    let ObservedRoutingComposition {
        engine,
        failure_observer,
        report_drain,
    } = composition;
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: format!("tim03-l1-fault-isolation-{}-{}", context.format, case.mode),
            },
            revision,
        )
        .unwrap();
    let (generation, activation) = activate_generation(&engine, "fault-isolation activation");
    assert_eq!(engine.control_generation(), Some(generation));
    let endpoints = engine.plugin_state_handles(generation);
    let fault_handle = endpoints
        .iter()
        .find(|endpoint| endpoint.processor == project.fault_processor)
        .expect("fault endpoint")
        .handle;
    let gain_handle = endpoints
        .iter()
        .find(|endpoint| endpoint.processor == project.gain_processor)
        .expect("gain endpoint")
        .handle;
    LiveCase {
        app,
        engine,
        failure_observer,
        report_drain,
        project,
        generation,
        activation_frames: activation.frames,
        fault_handle,
        gain_handle,
    }
}

#[derive(Clone, Copy)]
struct PumpSummary {
    calls: usize,
    max_engine_call_us: u128,
    total_engine_call_us: u128,
}

fn pump_summary(run: &TimedRun) -> PumpSummary {
    PumpSummary {
        calls: run.calls,
        max_engine_call_us: run.max_engine_call_us,
        total_engine_call_us: run.total_engine_call_us,
    }
}

struct ArmEvidence {
    tick_evaluated: usize,
    tick_events: usize,
    tick_dispatch_errors: usize,
    tick_gated: bool,
    tick_stale: bool,
    automation_media_frame: i64,
    transport_anchor_frames: i64,
    expected_physical_frame: i64,
    call_start: u64,
    frame_offset: u32,
}

fn arm_and_drive_initial(live: &LiveCase, fault_normalized: f64) -> (PumpSummary, ArmEvidence) {
    let arming = live
        .engine
        .control_apply_transport(
            live.app.workspace().session().project(),
            live.project.fault_processor,
            &[TransportApplicationCommand::Play],
            Some(automation_beat()),
        )
        .expect("production automation fault arming");
    assert_eq!(
        arming.call_start.frame(),
        u64::try_from(BLOCK_FRAMES * 2).unwrap()
    );
    assert_eq!(automation_conversion_frame(&arming), AUTOMATION_FRAME);
    let automation_tick = arming.automation.expect("automation tick evidence");
    assert_eq!(automation_tick.evaluated, 2);
    assert_eq!(automation_tick.events, 2);
    assert_eq!(automation_tick.dispatch_errors, 0);

    let initial = run_timed(&live.engine, 8);
    let cycles = live.engine.control_drain_observations();
    let (fault_call_start, fault_frame_offset, fault_position) =
        find_dispatched(&cycles, live.project.fault_target, fault_normalized);
    let (gain_call_start, gain_frame_offset, gain_position) =
        find_dispatched(&cycles, live.project.gain_target, GAIN_NORMALIZED);
    assert_eq!(fault_position, AUTOMATION_FRAME);
    assert_eq!(gain_position, AUTOMATION_FRAME);
    assert_eq!(fault_call_start, gain_call_start);
    assert_eq!(fault_frame_offset, gain_frame_offset);
    let transport_anchor_frames = i64::try_from(arming.call_start.frame()).unwrap();
    let expected_physical_frame = AUTOMATION_FRAME + transport_anchor_frames;
    assert_eq!(
        fault_call_start + u64::from(fault_frame_offset),
        u64::try_from(expected_physical_frame).unwrap(),
        "automation media frame does not reconstruct through the production transport anchor"
    );
    (
        pump_summary(&initial),
        ArmEvidence {
            tick_evaluated: automation_tick.evaluated,
            tick_events: automation_tick.events,
            tick_dispatch_errors: automation_tick.dispatch_errors,
            tick_gated: automation_tick.gated,
            tick_stale: automation_tick.stale,
            automation_media_frame: AUTOMATION_FRAME,
            transport_anchor_frames,
            expected_physical_frame,
            call_start: fault_call_start,
            frame_offset: fault_frame_offset,
        },
    )
}
struct FailureObservation {
    production_timeout_probe: Value,
    notification: Option<HostNotification>,
    wait: Value,
}

fn timed_wait_for_failure(
    observer: &PluginHostFailureObserver,
    handle: PluginHandle,
    timeout_ms: u64,
) -> (HostNotification, Value) {
    let started = Instant::now();
    let notification = wait_for_failure(observer, handle, Duration::from_millis(timeout_ms));
    let elapsed_ms = started.elapsed().as_millis();
    (
        notification,
        json!({
            "timeout_ms": timeout_ms,
            "elapsed_ms": elapsed_ms,
            "margin_ms": u128::from(timeout_ms).saturating_sub(elapsed_ms),
        }),
    )
}

fn observe_early_failure(live: &LiveCase, mode: &str) -> FailureObservation {
    if mode == "hang" {
        let drain_started = Instant::now();
        let drain = live
            .engine
            .control_drain_reports(&live.report_drain)
            .expect("production report drain surface");
        let drain_elapsed_ms = drain_started.elapsed().as_millis();
        assert!(
            drain_elapsed_ms <= HANG_DRAIN_BUDGET_MS,
            "production report-drain timeout probe was not bounded: {drain_elapsed_ms} ms"
        );
        let (notification, wait) =
            timed_wait_for_failure(&live.failure_observer, live.fault_handle, 1_000);
        assert_eq!(
            live.failure_observer.lifecycle_state(live.fault_handle),
            Some(LifecycleState::Failed),
            "production report-drain timeout did not converge the hang child to Failed"
        );
        FailureObservation {
            production_timeout_probe: json!({
                "path": "SessionRoutingEngine::control_drain_reports production plugin-output report drain",
                "elapsed_ms": drain_elapsed_ms,
                "budget_ms": HANG_DRAIN_BUDGET_MS,
                "attached": drain.attached,
                "generation_gated": drain.generation_gated,
                "inactive_gated": drain.inactive_gated,
                "drained": drain.drained,
                "unavailable": drain.unavailable,
                "failed": drain.failed,
                "errors": drain.errors.iter().map(|(processor, error)| format!("{processor:?}:{error:?}")).collect::<Vec<_>>(),
                "state_endpoint_used": false,
                "direct_endpoint_injection": false,
            }),
            notification: Some(notification),
            wait,
        }
    } else if mode == "abort" {
        let (notification, wait) =
            timed_wait_for_failure(&live.failure_observer, live.fault_handle, 1_500);
        assert_eq!(
            live.failure_observer.lifecycle_state(live.fault_handle),
            Some(LifecycleState::Failed),
            "dedicated abort notification did not converge the lifecycle mirror to Failed"
        );
        FailureObservation {
            production_timeout_probe: Value::Null,
            notification: Some(notification),
            wait,
        }
    } else {
        FailureObservation {
            production_timeout_probe: Value::Null,
            notification: None,
            wait: Value::Null,
        }
    }
}

struct ProbeOutcome {
    control_us: u128,
    post_pump: PumpSummary,
    pcm_classes: Vec<Value>,
    independent_pcm_blocks: Vec<usize>,
    fault_counters: Option<ruviform_plugin_host::AudioCounterSnapshot>,
    gain_counters: Option<ruviform_plugin_host::AudioCounterSnapshot>,
}

fn run_post_fault_probe(live: &LiveCase) -> ProbeOutcome {
    let control_started = Instant::now();
    live.engine
        .control_apply_transport(
            live.app.workspace().session().project(),
            live.project.gain_processor,
            &[TransportApplicationCommand::Play],
            None,
        )
        .expect("post-fault independent gain control liveness");
    let control_us = control_started.elapsed().as_micros();
    assert!(
        control_us <= RT_PROXY_BLOCK_BUDGET_US,
        "post-fault control call was not bounded: {control_us} us"
    );
    let post_probe = run_timed(&live.engine, PROBE_BLOCKS);
    let _ = live.engine.control_drain_observations();
    let (pcm_classes, independent_pcm_blocks) = pcm_proof(&post_probe);
    let fault_counters = live.failure_observer.audio_counters(live.fault_handle);
    let gain_counters = live.failure_observer.audio_counters(live.gain_handle);
    if let Some(counters) = gain_counters {
        assert_eq!(
            counters.dropped_submits, 0,
            "independent gain branch dropped L1 submits: {counters:?}"
        );
    }
    ProbeOutcome {
        control_us,
        post_pump: pump_summary(&post_probe),
        pcm_classes,
        independent_pcm_blocks,
        fault_counters,
        gain_counters,
    }
}
struct FinalEvidence {
    typed_failure: Value,
    lifecycle_after_teardown: String,
    failure_cause: Value,
    teardown_ms: u128,
}

fn teardown_and_final_failure(
    case: FaultCase,
    live: LiveCase,
    early_notification: Option<HostNotification>,
) -> FinalEvidence {
    let LiveCase {
        app,
        engine,
        failure_observer,
        fault_handle,
        ..
    } = live;
    drop(engine);
    let teardown_started = Instant::now();
    drop(app);
    let teardown_ms = teardown_started.elapsed().as_millis();
    assert!(
        teardown_ms <= TEARDOWN_BUDGET_MS,
        "teardown/destroy was not bounded: {teardown_ms} ms"
    );

    if case.mode == "none" {
        assert_no_failure_notification(&failure_observer, Duration::from_millis(150));
        return FinalEvidence {
            typed_failure: Value::Null,
            lifecycle_after_teardown: format!(
                "{:?}",
                failure_observer.lifecycle_state(fault_handle)
            ),
            failure_cause: Value::Null,
            teardown_ms,
        };
    }

    let notification =
        early_notification.expect("positive fault rows observe failure before teardown");
    let HostNotification::InstanceFailed { exit, cause, .. } = notification else {
        unreachable!()
    };
    if case.mode == "hang" {
        assert_eq!(
            cause,
            FailureCause::Timeout,
            "hang row must converge through typed command timeout"
        );
    }
    FinalEvidence {
        typed_failure: json!({
            "kind": "HostNotification::InstanceFailed",
            "exit": format!("{exit:?}"),
            "cause": format!("{cause:?}"),
            "observed_before_teardown": true,
        }),
        lifecycle_after_teardown: format!("{:?}", failure_observer.lifecycle_state(fault_handle)),
        failure_cause: json!(
            failure_observer
                .failure_cause(fault_handle)
                .map(|cause| format!("{cause:?}"))
        ),
        teardown_ms,
    }
}

fn counters_json(counters: Option<ruviform_plugin_host::AudioCounterSnapshot>) -> Value {
    counters.map_or(Value::Null, |counters| {
        json!({
            "dropped_submits": counters.dropped_submits,
            "dropped_submits_slot_busy": counters.dropped_submits_slot_busy,
            "dropped_submits_chan_full": counters.dropped_submits_chan_full,
            "passthrough_submits": counters.passthrough_submits,
            "results_failed_observed": counters.results_failed_observed,
            "results_dropped": counters.results_dropped,
        })
    })
}

fn artifact_json(context: &CaseContext) -> Value {
    json!({
        "fixture": {"path": context.fixture_path, "sha256": context.fixture_sha256},
        "runner": {"path": context.runner_path, "size": context.runner_size, "sha256": context.runner_sha256},
        "staged_fixture": {"path": context.staged_fixture, "size": context.staged_size, "sha256": context.staged_sha256},
        "runner_fixture_staging_hash_match": context.staged_sha256 == context.fixture_sha256,
    })
}

fn topology_json(project: FaultProject) -> Value {
    json!({
        "shape": "two independent track strips, one fault processor with silent input and one gain processor fed by an independent constant stereo clip, master meter mix only",
        "fault_processor": format!("{:?}", project.fault_processor),
        "gain_processor": format!("{:?}", project.gain_processor),
        "serial_dependency": false,
        "master_mix_only_observation": true,
        "independence_basis": "fault chain has no clip/input material; defined master PCM is therefore the independently computed gain-chain output",
    })
}

fn arming_json(context: &CaseContext, case: FaultCase, arm: &ArmEvidence) -> Value {
    json!({
        "project_ops": ["AddParameterTarget", "AddAutomationLane", "WriteAutomationRegion"],
        "control_surface": "SessionRoutingEngine::control_apply_transport automation tick",
        "parameter_id": 0,
        "descriptor_plain_range": [0.0, FAULT_PLAIN_RANGE],
        "fault_plain_value": case.plain,
        "fault_normalized_value": context.fault_normalized,
        "gain_normalized_value": GAIN_NORMALIZED,
        "automation_media_frame": arm.automation_media_frame,
        "transport_anchor_frames": arm.transport_anchor_frames,
        "expected_physical_frame": arm.expected_physical_frame,
        "automation_call_start": arm.call_start,
        "automation_frame_offset": arm.frame_offset,
        "dispatch_stage": "Dispatched",
        "tick": {
            "evaluated": arm.tick_evaluated,
            "events": arm.tick_events,
            "dispatch_errors": arm.tick_dispatch_errors,
            "gated": arm.tick_gated,
            "stale": arm.tick_stale,
        },
        "direct_endpoint_injection": false,
        "runner_bypass": false,
        "caller_supplied_transport_info": false,
        "child_argv_env_arming": false,
    })
}
fn pump_json(pump: PumpSummary) -> Value {
    json!({
        "calls": pump.calls,
        "max_engine_call_us": pump.max_engine_call_us,
        "total_engine_call_us": pump.total_engine_call_us,
    })
}

fn runtime_json(
    initial: PumpSummary,
    probe: &ProbeOutcome,
    final_evidence: &FinalEvidence,
) -> Value {
    json!({
        "post_fault_control_liveness": {
            "call": "control_apply_transport(gain, Play)",
            "elapsed_us": probe.control_us,
            "budget_us": RT_PROXY_BLOCK_BUDGET_US,
            "bounded": probe.control_us <= RT_PROXY_BLOCK_BUDGET_US,
        },
        "rt_proxy_wall_clock": {
            "initial": pump_json(initial),
            "post_fault_probe": pump_json(probe.post_pump),
            "budget_us_per_block": RT_PROXY_BLOCK_BUDGET_US,
            "note": "bounded headless RT-proxy evidence only; not TIM-03 final RT certification",
        },
        "teardown": {
            "elapsed_ms": final_evidence.teardown_ms,
            "budget_ms": TEARDOWN_BUDGET_MS,
            "bounded": final_evidence.teardown_ms <= TEARDOWN_BUDGET_MS,
        },
    })
}

fn pcm_json(probe: &ProbeOutcome) -> Value {
    json!({
        "input": INPUT,
        "expected_gain": GAIN_EXPECTED,
        "expected_left": INPUT * GAIN_EXPECTED,
        "expected_right": -INPUT * GAIN_EXPECTED,
        "excluded_blocks_after_fault_probe_start": POST_FAULT_EXCLUDE_BLOCKS,
        "exclusion_reason": "two-block L1 lookahead plus one transition block are excluded; blocks 3..=5 post-date the already-armed fault window",
        "matching_blocks": probe.independent_pcm_blocks,
        "classes": probe.pcm_classes,
        "wrong_output_detected": false,
    })
}

struct EvidenceInput<'a> {
    context: &'a CaseContext,
    case: FaultCase,
    project: FaultProject,
    generation: u64,
    activation_frames: u64,
    arm: &'a ArmEvidence,
    initial: PumpSummary,
    failure: &'a FailureObservation,
    probe: &'a ProbeOutcome,
    final_evidence: &'a FinalEvidence,
}

fn print_case_evidence(input: &EvidenceInput<'_>) {
    let context = input.context;
    let case = input.case;
    let runtime = runtime_json(input.initial, input.probe, input.final_evidence);
    println!(
        "tim03-l1-fault-isolation {}",
        json!({
            "schema": "tim03-l1-fault-isolation/v1",
            "case_id": format!("{}-dedicated-{}", context.format, case.mode),
            "format": context.format,
            "isolation_mode": "dedicated",
            "fault_mode": case.mode,
            "test": format!("tim03_l1_fault_isolation::{}_{}_dedicated_isolation", context.format, case.mode),
            "verdict": "Pass",
            "environment": {"os": env::consts::OS, "arch": env::consts::ARCH},
            "dispatch_run_id": "run_e9e66b833704",
            "ruviform_resolved_revision": ruviform_revision(),
            "artifacts": artifact_json(context),
            "topology": topology_json(input.project),
            "production_arming_path": arming_json(context, case, input.arm),
            "activation": {"generation": input.generation, "frames": input.activation_frames},
            "l1_contract": {
                "lookahead_blocks": 2,
                "lookahead_frames": 2 * BLOCK_FRAMES,
                "command_timeout_ms": COMMAND_TIMEOUT_MS,
                "spawn_timeout_ms": 10_000,
            },
            "production_timeout_probe": input.failure.production_timeout_probe,
            "failure_notification_wait": input.failure.wait,
            "typed_failure_observation": input.final_evidence.typed_failure,
            "lifecycle_after_teardown": input.final_evidence.lifecycle_after_teardown,
            "diagnostic_failure_cause": input.final_evidence.failure_cause,
            "audio_counters": {
                "fault": counters_json(input.probe.fault_counters),
                "gain": counters_json(input.probe.gain_counters),
            },
            "parent_survival": true,
            "post_fault_control_liveness": runtime["post_fault_control_liveness"],
            "rt_proxy_wall_clock": runtime["rt_proxy_wall_clock"],
            "teardown": runtime["teardown"],
            "independent_gain_pcm": pcm_json(input.probe),
            "negative_evidence": {
                "parent_death": false,
                "wrong_output": false,
                "silent_pass": false,
                "skip_or_missing_artifact": false,
            }
        })
    );
}

fn exercise_case(format: &str, case: FaultCase) {
    let context = prepare_case(format, case);
    let live = compose_case(&context, case);
    let project = live.project;
    let generation = live.generation;
    let activation_frames = live.activation_frames;
    let (initial, arm) = arm_and_drive_initial(&live, context.fault_normalized);
    let failure = observe_early_failure(&live, case.mode);
    let probe = run_post_fault_probe(&live);
    let final_evidence = teardown_and_final_failure(case, live, failure.notification);
    print_case_evidence(&EvidenceInput {
        context: &context,
        case,
        project,
        generation,
        activation_frames,
        arm: &arm,
        initial,
        failure: &failure,
        probe: &probe,
        final_evidence: &final_evidence,
    });
}

#[test]
#[ignore = "requires canonical TIM-03 real-ABI fixture and L1 runner artifacts"]
fn vst3_none_dedicated_isolation() {
    exercise_case("vst3", NONE);
}

#[test]
#[ignore = "requires canonical TIM-03 real-ABI fixture and L1 runner artifacts"]
fn vst3_abort_dedicated_isolation() {
    exercise_case("vst3", ABORT);
}

#[test]
#[ignore = "requires canonical TIM-03 real-ABI fixture and L1 runner artifacts"]
fn vst3_hang_dedicated_isolation() {
    exercise_case("vst3", HANG);
}

#[test]
#[ignore = "requires canonical TIM-03 real-ABI fixture and L1 runner artifacts"]
fn clap_none_dedicated_isolation() {
    exercise_case("clap", NONE);
}

#[test]
#[ignore = "requires canonical TIM-03 real-ABI fixture and L1 runner artifacts"]
fn clap_abort_dedicated_isolation() {
    exercise_case("clap", ABORT);
}

#[test]
#[ignore = "requires canonical TIM-03 real-ABI fixture and L1 runner artifacts"]
fn clap_hang_dedicated_isolation() {
    exercise_case("clap", HANG);
}

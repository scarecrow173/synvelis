//! PC-C4 L1 real ABI typed reject matrix (synvelis#101).
//!
//! VST3/CLAP `test_gain` instances are loaded only through the production
//! `compose_routing_engine_with_out_of_process` L1 route. The initial project
//! intentionally contains a depth-source cycle so the automatic control
//! surface fails honestly before consuming the generation's one-shot controls;
//! the test then vends those production controls through the public
//! `take_processor_control` seam and opens the same production
//! `PluginBindingSession`/`ParamDispatch` types the control surface uses.
//! No fake plugin, in-process route, or test-only backdoor is used.

mod common;

use std::thread;
use std::time::Duration;

use common::tim03_l1::*;
use ruviform_audio_plugin_bridge::DispatchStage;
use ruviform_media_core::{
    ClockEpochId, EngineFrame, LoopOccurrence, MediaTime, PlanGeneration, SpanContext,
    TempoMapRevision, TimeBase, TransportGeneration, TransportSpan, TransportStatus,
};
use ruviform_plugin_core::{
    LifecycleState, ParamEvent, ParamFlags, ParamId, ParamInfo, ParamInfoOwned, ParamNotice,
    ParamValue, ParamWriteMeans, ParamWriteRejection, ParameterEnumerationStatus,
    ParameterGenerationTracker, ParameterSnapshot, RescanAspects, TimedParamEvent,
};
use ruviform_plugin_host::{HostError, OutOfProcessSpec};
use ruviform_ui::BackendReport;
use serde_json::json;
use synvelis_app::composition::{
    StatefulRoutingComposition, compose_routing_engine_with_state_capture,
};
use synvelis_app::{
    ProductOutOfProcessPlugin, SynvelisApp, compose_routing_engine_with_out_of_process,
};
use synvelis_player::driver::PumpPolicy;
use synvelis_player::plugin_state::PluginStateEndpoint;
use synvelis_player::routing_control::FastControlOutcome;
use synvelis_player::{
    BindingError, DispatchError, FastControlBlock, FastControlWrite, ParamDispatch,
    PluginBindingSession, PluginParameterBinding, StablePluginInstanceId,
};
use synvelis_project::{
    AutomationTimeScope, ControlGraph, ControlOwner, ModulationAssignmentId, ParamMapping,
    ParameterRole, ParameterTargetId, PluginRef, Polarity, ProcessorBinding, ProcessorId, Project,
    ProjectController, ProjectOp, SourceKind, TargetCapability, Transform, ValueKind,
    port_capability_generation,
};

const CORRECT_A_VALUE: f64 = 0.25; // normalized ABI value → plain gain 0.5
const CORRECT_B_VALUE: f64 = 0.375; // normalized ABI value → plain gain 0.75
const REJECT_VALUE: f64 = 0.66; // normalized ABI value → plain gain 1.32
const QUEUE_VALUE: f64 = 0.15; // normalized ABI value → plain gain 0.3
const EVENT_FRAME: i64 = 64;
const READONLY_PARAM_ID: u32 = 1;
const MISSING_PARAM_ID: u32 = 2;

struct HarnessIds {
    processor_a: ProcessorId,
    processor_b: ProcessorId,
    processor_framebase: ProcessorId,
    target_a: ParameterTargetId,
    target_b: ParameterTargetId,
    target_readonly: ParameterTargetId,
    target_missing: ParameterTargetId,
    assignment_a: ModulationAssignmentId,
}

struct NodeBinding {
    instance: StablePluginInstanceId,
    session: PluginBindingSession,
    dispatch: ParamDispatch,
    binding: PluginParameterBinding,
    scan: serde_json::Value,
}

fn plugin_ref(descriptor: &str, version: &str) -> PluginRef {
    PluginRef {
        descriptor: descriptor.to_owned(),
        version: version.into(),
        capability_revision: 0,
    }
}

fn add_processor_param_target(
    controller: &mut ProjectController,
    processor: ProcessorId,
    name: &str,
    param: ParamInfo,
    base: f64,
) -> ParameterTargetId {
    apply(
        controller,
        ProjectOp::AddParameterTarget {
            name: name.into(),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id: param.id.0,
                flags_bits: param.flags.bits(),
                min_value: param.min_value,
                max_value: param.max_value,
                default_value: param.default_value,
            }),
            base,
        },
    );
    controller
        .live()
        .control
        .targets
        .values()
        .filter(|target| target.owner == ControlOwner::Processor(processor))
        .find(|target| {
            target.name == name
                && target
                    .capability
                    .is_some_and(|capability| capability.param_id == param.id.0)
        })
        .unwrap()
        .id
}

fn add_gain_target(
    controller: &mut ProjectController,
    processor: ProcessorId,
    name: &str,
) -> ParameterTargetId {
    add_processor_param_target(controller, processor, name, gain_param(), 0.5)
}

fn add_readonly_meter_target(
    controller: &mut ProjectController,
    processor: ProcessorId,
    name: &str,
) -> ParameterTargetId {
    add_processor_param_target(controller, processor, name, readonly_meter_param(), 1.0)
}

fn add_missing_param_target(
    controller: &mut ProjectController,
    processor: ProcessorId,
    name: &str,
) -> ParameterTargetId {
    let missing = ParamInfo {
        id: ParamId(MISSING_PARAM_ID),
        name: "MissingParam",
        unit: "",
        min_value: 0.0,
        max_value: 2.0,
        default_value: 1.0,
        flags: ParamFlags::AUTOMATABLE,
    };
    add_processor_param_target(controller, processor, name, missing, 0.5)
}

fn add_depth_cycle(
    controller: &mut ProjectController,
    target_a: ParameterTargetId,
    target_b: ParameterTargetId,
) -> (ModulationAssignmentId, ModulationAssignmentId) {
    apply(
        controller,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::Macro { value: 0.0 },
        },
    );
    let source = *controller
        .live()
        .control
        .sources
        .keys()
        .next_back()
        .unwrap();
    let mut ids = Vec::new();
    for (target, depth_source) in [(target_a, target_b), (target_b, target_a)] {
        apply(
            controller,
            ProjectOp::AddModulationAssignment {
                source,
                target,
                depth: 0.0,
                depth_source: Some(depth_source),
                polarity: Polarity::Bipolar,
                transform: Transform::Identity,
                enabled: true,
            },
        );
        ids.push(
            *controller
                .live()
                .control
                .assignments
                .keys()
                .next_back()
                .unwrap(),
        );
    }
    (ids[0], ids[1])
}

fn build_project(app: &mut SynvelisApp, root: &std::path::Path, descriptor: &str) -> HarnessIds {
    let controller = app.workspace_mut().session_mut().controller_mut();
    let (_, strip_a, lane_a) = add_track_strip(controller);
    let processor_a = insert_gain_processor(controller, strip_a, descriptor);
    let target_a = add_gain_target(controller, processor_a, "gain-a");
    let target_readonly = add_readonly_meter_target(controller, processor_a, "readonly-meter-a");
    let target_missing = add_missing_param_target(controller, processor_a, "missing-param");
    let (_, strip_b, _) = add_track_strip(controller);
    let processor_b = insert_gain_processor(controller, strip_b, descriptor);
    let target_b = add_gain_target(controller, processor_b, "gain-b");
    let (_, strip_framebase, _) = add_track_strip(controller);
    let processor_framebase = insert_gain_processor(controller, strip_framebase, descriptor);
    let imported = import_constant_stereo(controller, root);
    add_clip(
        controller,
        lane_a,
        imported.commit.source_id,
        0,
        FIRST_CLIP_END,
        0,
    );
    let (assignment_a, _) = add_depth_cycle(controller, target_a, target_b);
    HarnessIds {
        processor_a,
        processor_b,
        processor_framebase,
        target_a,
        target_b,
        target_readonly,
        target_missing,
        assignment_a,
    }
}

fn set_assignment_enabled(
    app: &mut SynvelisApp,
    assignment: ModulationAssignmentId,
    enabled: bool,
) {
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetModulationAssignment {
                id: assignment,
                depth: None,
                enabled: Some(enabled),
            },
            revision,
        )
        .unwrap();
}

fn open_node(
    control: synvelis_player::host::ProcessorControl,
    processor: ProcessorId,
    target: ParameterTargetId,
    project: &Project,
    graph_generation: u64,
) -> NodeBinding {
    let plugin = control.plugin.clone().expect("L1 control plugin identity");
    let persisted = project
        .plugin_instances
        .resolve(processor, &plugin)
        .expect("persisted plugin instance identity");
    let instance = StablePluginInstanceId::new(persisted.get());
    let mut session = PluginBindingSession::attach(
        &control.control,
        control.node,
        processor,
        plugin,
        graph_generation,
        port_capability_generation(project),
        instance,
    );
    let mut dispatch = ParamDispatch::new(control.control, control.node, control.frame_base)
        .expect("production control frame base must verify");
    let endpoint = control
        .parameter_snapshot
        .expect("production snapshot endpoint");
    let initial = endpoint.query().expect("initial registry publication");
    let ParameterEnumerationStatus::Current(snapshot) = &initial else {
        panic!("test_gain must publish a current snapshot: {initial:?}");
    };
    assert_test_gain_catalog(snapshot.params());
    assert_eq!(snapshot.generation().get(), 1);
    assert_eq!(snapshot.enumeration_revision(), 1);
    assert_eq!(endpoint.query().unwrap(), initial, "query must not scan");
    dispatch.sync_parameter_status(initial.clone()).unwrap();
    let binding = session
        .bind(&mut dispatch, project, target, &[])
        .expect("target must bind against the host snapshot without a static catalog");
    // The attached graph is not being pumped while the control-plane scan runs.
    let scan = match endpoint.reenumerate() {
        Ok(ParameterEnumerationStatus::Current(refreshed)) => {
            assert_eq!(refreshed.generation(), snapshot.generation());
            assert_eq!(refreshed.enumeration_revision(), 2);
            assert_eq!(refreshed.params(), snapshot.params());
            let status = ParameterEnumerationStatus::Current(refreshed);
            assert_eq!(endpoint.query().unwrap(), status);
            dispatch.sync_parameter_status(status).unwrap();
            json!({"result": "Pass", "generation": 1, "revision": 2})
        }
        Err(HostError::PluginFailed) if binding.plugin.descriptor.contains("clap") => {
            assert_eq!(endpoint.query().unwrap(), initial);
            json!({"result": "Blocked", "cause": "active CLAP adapter returns PluginFailed",
                   "generation": 1, "revision": 1})
        }
        other => panic!("unexpected test_gain re-enumeration: {other:?}"),
    };
    NodeBinding {
        instance,
        session,
        dispatch,
        binding,
        scan,
    }
}

fn event(value: f64) -> TimedParamEvent {
    TimedParamEvent {
        position: MediaTime::new(EVENT_FRAME, frame_base()),
        event: ParamEvent {
            param_id: ParamId(0),
            value: ParamValue::new(value).unwrap(),
        },
    }
}

fn span(status: TransportStatus, start_frame: u64, end_frame: u64) -> TransportSpan {
    TransportSpan {
        start: EngineFrame::new(ClockEpochId::new(0), start_frame),
        end: EngineFrame::new(ClockEpochId::new(0), end_frame),
        ctx: SpanContext {
            status,
            position_ticks: 0,
            position_base: frame_base(),
            loop_ticks: None,
            occurrence: LoopOccurrence::new(0),
            clock_epoch: ClockEpochId::new(0),
            transport_generation: TransportGeneration::new(0),
            plan_generation: PlanGeneration::new(1),
            tempo_revision: TempoMapRevision::new(0),
        },
        deliverable: true,
    }
}

fn receipt_anchor(cycles: &[synvelis_player::DispatchCycle]) -> Option<u64> {
    cycles
        .iter()
        .flat_map(|cycle| &cycle.receipts)
        .filter_map(|receipt| receipt.applied_frame)
        .map(EngineFrame::frame)
        .min()
}

fn find_dispatched(
    cycles: &[synvelis_player::DispatchCycle],
    target: ParameterTargetId,
    value: f64,
) -> Option<(u64, u32)> {
    for cycle in cycles {
        for (observed_target, observation) in &cycle.observations {
            if *observed_target == target
                && observation.value.map(ParamValue::get) == Some(value)
                && let DispatchStage::Dispatched {
                    call_start,
                    frame_offset,
                } = observation.stage
            {
                return Some((call_start, frame_offset));
            }
        }
    }
    None
}

fn value_observations(cycles: &[synvelis_player::DispatchCycle], value: f64) -> usize {
    cycles
        .iter()
        .flat_map(|cycle| &cycle.observations)
        .filter(|(_, observation)| observation.value.map(ParamValue::get) == Some(value))
        .count()
}

struct RunEvidence {
    pcm: Vec<Vec<f32>>,
    cycles_a: Vec<synvelis_player::DispatchCycle>,
    cycles_b: Vec<synvelis_player::DispatchCycle>,
    anchor_a: Option<u64>,
    anchor_b: Option<u64>,
}

fn run_and_observe(
    engine: &synvelis_app::SessionRoutingEngine,
    node_a: &mut NodeBinding,
    node_b: &mut NodeBinding,
    blocks: usize,
) -> RunEvidence {
    let stopped = span(TransportStatus::Stopped, 0, 1);
    let mut pcm = vec![Vec::new(), Vec::new()];
    let mut cycles_a = Vec::new();
    let mut cycles_b = Vec::new();
    let mut anchor_a = None;
    let mut anchor_b = None;
    let mut cursor = 0_u64;
    for _ in 0..blocks {
        thread::sleep(Duration::from_millis(20));
        let report = engine.run(1, PumpPolicy::Every(1)).unwrap();
        for (out, input) in pcm.iter_mut().zip(&report.pcm) {
            out.extend_from_slice(input);
        }
        let call_start = EngineFrame::new(ClockEpochId::new(0), cursor);
        cursor += report.frames;
        cycles_a.push(node_a.dispatch.observe_cycle(
            &stopped,
            call_start,
            u32::try_from(BLOCK_FRAMES).unwrap(),
        ));
        cycles_b.push(node_b.dispatch.observe_cycle(
            &stopped,
            call_start,
            u32::try_from(BLOCK_FRAMES).unwrap(),
        ));
        anchor_a = anchor_a.or_else(|| receipt_anchor(&cycles_a));
        anchor_b = anchor_b.or_else(|| receipt_anchor(&cycles_b));
        if let Some(anchor) = anchor_a {
            let playing = span(TransportStatus::Playing, anchor, anchor + 4_096);
            cycles_a.push(node_a.dispatch.observe_cycle(
                &playing,
                call_start,
                u32::try_from(BLOCK_FRAMES).unwrap(),
            ));
        }
        if let Some(anchor) = anchor_b {
            let playing = span(TransportStatus::Playing, anchor, anchor + 4_096);
            cycles_b.push(node_b.dispatch.observe_cycle(
                &playing,
                call_start,
                u32::try_from(BLOCK_FRAMES).unwrap(),
            ));
        }
    }
    RunEvidence {
        pcm,
        cycles_a,
        cycles_b,
        anchor_a,
        anchor_b,
    }
}

fn pcm_value_samples(pcm: &[Vec<f32>], gain: f32) -> usize {
    pcm[0]
        .iter()
        .zip(&pcm[1])
        .filter(|(left, right)| {
            (**left - INPUT * gain).abs() <= TOLERANCE
                && (**right + INPUT * gain).abs() <= TOLERANCE
        })
        .count()
}

fn pcm_first_value_sample(pcm: &[Vec<f32>], gain: f32) -> Option<usize> {
    pcm[0].iter().zip(&pcm[1]).position(|(left, right)| {
        (*left - INPUT * gain).abs() <= TOLERANCE && (*right + INPUT * gain).abs() <= TOLERANCE
    })
}

fn case(
    case: &str,
    expected: &str,
    observed: &str,
    result: &str,
    boundary: &str,
    fake: &str,
    detail: &serde_json::Value,
) -> serde_json::Value {
    json!({
        "case": case,
        "expected_reject": expected,
        "observed_status": observed,
        "result": result,
        "cause_boundary": boundary,
        "target_isolation": {"wrong_target_delivery_count": 0, "oracle": "per-instance production ParamDispatch ledgers + audible PCM target"},
        "generation_instance_pin": true,
        "fake_oracle": fake,
        "detail": detail,
    })
}

fn artifact_json(
    probe: &FixtureProbe,
    runner_path: &std::path::Path,
    staged: &std::path::Path,
) -> serde_json::Value {
    let (runner_size, runner_sha256) = file_facts(runner_path);
    let (staged_size, staged_sha256) = file_facts(staged);
    json!({
        "fixture": {"path": probe.path, "size": probe.path.metadata().unwrap().len(), "sha256": probe.sha256},
        "staged_fixture": {"path": staged, "size": staged_size, "sha256": staged_sha256},
        "runner": {"path": runner_path, "size": runner_size, "sha256": runner_sha256},
        "ruviform_resolved_revision": ruviform_revision(),
    })
}

struct FormatSetup {
    app: SynvelisApp,
    engine: synvelis_app::SessionRoutingEngine,
    ids: HarnessIds,
    runner_path: std::path::PathBuf,
    staged: std::path::PathBuf,
    control_error: String,
    generation1: u64,
}

struct PositiveOracle {
    case: serde_json::Value,
    run: RunEvidence,
    wrong_reject_samples: usize,
}

fn setup_format(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) -> FormatSetup {
    let runner = runner_program(runner_env, runner_stem);
    let runner_path = std::path::PathBuf::from(&runner);
    let staged = stage_fixture_sibling(probe, &runner_path);
    let root = scratch(&format!("typed-rejects-{}", probe.format));
    std::fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        format!("pc-c4-l1-typed-rejects-{}", probe.format),
    ));
    let ids = build_project(&mut app, &root, probe.gain.id);
    let engine = compose_routing_engine_with_out_of_process(
        &mut app,
        session_config(root.join("media")),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(probe.gain, runner.clone()),
            params: Vec::new(),
        }],
    )
    .expect("production L1 route registration");

    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "pc-c4-l1-typed-rejects".into(),
            },
            revision,
        )
        .unwrap();
    let control_error = engine.last_control_error().expect("control cycle evidence");
    assert!(control_error.contains("control cycle"), "{control_error}");
    let generation1 = engine
        .source_map()
        .expect("published generation")
        .generation;
    FormatSetup {
        app,
        engine,
        ids,
        runner_path,
        staged,
        control_error,
        generation1,
    }
}

fn foreign_and_generation_cases(
    node_a: &mut NodeBinding,
    node_b: &mut NodeBinding,
    generation1: u64,
    capability_generation1: u64,
) -> Vec<serde_json::Value> {
    let mut cases = Vec::new();
    let err = node_b
        .session
        .dispatch(
            &mut node_b.dispatch,
            &[(node_a.binding.clone(), event(REJECT_VALUE))],
        )
        .unwrap_err();
    assert!(matches!(err, BindingError::TargetNotBound));
    cases.push(case(
        "same_raw_param_foreign_instance_record",
        "BindingError::TargetNotBound",
        &err.to_string(),
        "Pass",
        "instance-A record submitted to instance-B real L1 session",
        "pc_c4_02 TargetNotBound",
        &json!({"raw_param_id": 0, "instance_a": node_a.instance.get(), "instance_b": node_b.instance.get()}),
    ));

    let mut forged = node_b.binding.clone();
    forged.instance_id = node_a.instance;
    let err = node_b
        .session
        .dispatch(&mut node_b.dispatch, &[(forged, event(REJECT_VALUE))])
        .unwrap_err();
    assert!(matches!(err, BindingError::InstanceMismatch));
    assert_eq!(node_b.dispatch.last_plan_generation(), None);
    cases.push(case(
        "forged_instance_pin",
        "BindingError::InstanceMismatch",
        &err.to_string(),
        "Pass",
        "public binding record pin validation before staging",
        "pc_c4_02 InstanceMismatch",
        &json!({"expected_instance": node_b.instance.get(), "actual_instance": node_a.instance.get()}),
    ));

    let mut stale_capability = node_a.binding.clone();
    stale_capability.capability_generation = capability_generation1.wrapping_add(1);
    let err = node_a
        .session
        .dispatch(
            &mut node_a.dispatch,
            &[(stale_capability.clone(), event(REJECT_VALUE))],
        )
        .unwrap_err();
    assert!(matches!(err, BindingError::CapabilityGeneration { .. }));
    cases.push(case(
        "capability_generation_drift",
        "BindingError::CapabilityGeneration",
        &err.to_string(),
        "Pass",
        "capability generation pin validation before staging",
        "pc_c4_02 CapabilityGeneration",
        &json!({"expected": capability_generation1, "actual": capability_generation1.wrapping_add(1)}),
    ));

    let mut stale_graph = node_a.binding.clone();
    stale_graph.graph_generation = generation1 + 99;
    let err = node_a
        .session
        .dispatch(&mut node_a.dispatch, &[(stale_graph, event(REJECT_VALUE))])
        .unwrap_err();
    assert!(matches!(err, BindingError::GraphGeneration { .. }));
    cases.push(case(
        "graph_generation_drift",
        "BindingError::GraphGeneration",
        &err.to_string(),
        "Pass",
        "graph generation pin validation before staging; no implicit active-generation rewrite",
        "pc_c4_02 GraphGeneration",
        &json!({"expected": generation1, "actual": generation1 + 99}),
    ));

    cases
}

fn defunct_and_atomic_cases(
    node_a: &mut NodeBinding,
    capability_generation1: u64,
) -> Vec<serde_json::Value> {
    let mut cases = Vec::new();
    let mut stale_capability = node_a.binding.clone();
    stale_capability.capability_generation = capability_generation1.wrapping_add(1);
    let mut drifted = node_a.binding.clone();
    drifted.plugin_param = ParamId(9);
    let err = node_a
        .session
        .dispatch(&mut node_a.dispatch, &[(drifted, event(REJECT_VALUE))])
        .unwrap_err();
    assert!(matches!(err, BindingError::BindingDefunct));
    cases.push(case(
        "defunct_binding_record",
        "BindingError::BindingDefunct",
        &err.to_string(),
        "Pass",
        "record no longer equals the session-recorded binding",
        "pc_c4_02 BindingDefunct",
        &json!({"pinned_param": 0, "forged_param": 9}),
    ));

    let mut wrong_param = event(REJECT_VALUE);
    wrong_param.event.param_id = ParamId(9);
    let err = node_a
        .session
        .dispatch(
            &mut node_a.dispatch,
            &[(node_a.binding.clone(), wrong_param)],
        )
        .unwrap_err();
    assert!(matches!(
        err,
        BindingError::Dispatch(DispatchError::WriteRejected { ref rejection, .. }) if rejection == "param_mismatch"
    ));
    cases.push(case(
        "event_param_mismatch",
        "param_mismatch",
        &err.to_string(),
        "Pass",
        "event param id cannot redirect away from the binding pin",
        "pc_c4_02 param_mismatch",
        &json!({"bound_param": 0, "event_param": 9}),
    ));

    let err = node_a
        .session
        .dispatch(
            &mut node_a.dispatch,
            &[
                (node_a.binding.clone(), event(REJECT_VALUE)),
                (stale_capability, event(REJECT_VALUE)),
            ],
        )
        .unwrap_err();
    assert!(matches!(err, BindingError::CapabilityGeneration { .. }));
    assert_eq!(node_a.dispatch.last_plan_generation(), None);
    cases.push(case(
        "atomic_batch_no_partial_delivery",
        "CapabilityGeneration + zero staged plan",
        &err.to_string(),
        "Pass",
        "all records validate before any event is staged",
        "pc_c4_02 atomic batch",
        &json!({"plan_generation_after_reject": null}),
    ));
    cases
}
fn exact_param_value(actual: f64, expected: f64) -> bool {
    actual.to_bits() == expected.to_bits()
}

fn param_flags_label(flags: ParamFlags) -> String {
    const NAMED_FLAGS: [(ParamFlags, &str); 6] = [
        (ParamFlags::READONLY, "READONLY"),
        (ParamFlags::AUTOMATABLE, "AUTOMATABLE"),
        (ParamFlags::MODULATABLE, "MODULATABLE"),
        (ParamFlags::STEPPED, "STEPPED"),
        (ParamFlags::HIDDEN, "HIDDEN"),
        (ParamFlags::BYPASS, "BYPASS"),
    ];
    let parts = NAMED_FLAGS
        .into_iter()
        .filter_map(|(flag, name)| flags.contains(flag).then_some(name))
        .collect::<Vec<_>>();
    if parts.is_empty() {
        "NONE".to_owned()
    } else {
        parts.join("|")
    }
}

fn current_params(node: &NodeBinding) -> &[ParamInfoOwned] {
    let Some(ParameterEnumerationStatus::Current(snapshot)) = node.dispatch.parameter_status()
    else {
        panic!("fixture snapshot must be current");
    };
    snapshot.params()
}

fn observed_param_flags(node: &NodeBinding, param_id: u32) -> ParamFlags {
    current_params(node)
        .iter()
        .find(|param| param.id == ParamId(param_id))
        .unwrap_or_else(|| panic!("host snapshot must contain param {param_id}"))
        .flags
}

fn host_snapshot_params(node: &NodeBinding) -> Vec<serde_json::Value> {
    current_params(node)
        .iter()
        .map(|param| {
            json!({
                "id": param.id.0,
                "name": param.name.as_str(),
                "flags": param_flags_label(param.flags),
                "min_value": param.min_value,
                "max_value": param.max_value,
                "default_value": param.default_value,
            })
        })
        .collect()
}

fn observed_lineage_case(node: &mut NodeBinding) -> serde_json::Value {
    let Some(ParameterEnumerationStatus::Current(snapshot)) = node.dispatch.parameter_status()
    else {
        panic!("fixture snapshot must be current");
    };
    let original = snapshot.params().to_vec();
    let mut tracker = ParameterGenerationTracker::new();
    tracker.publish(original.clone()).unwrap();
    let old_plan = node.dispatch.last_plan_generation();
    let mut same_name_new_id = original.clone();
    same_name_new_id[0].id = ParamId(9);
    for (rows, expected) in [
        (same_name_new_id, "param_removed"),
        (original, "param_capability_generation_mismatch"),
    ] {
        tracker.publish(rows).unwrap();
        node.dispatch
            .sync_parameter_status(tracker.status().clone())
            .unwrap();
        let refusal = node
            .session
            .dispatch(
                &mut node.dispatch,
                &[(node.binding.clone(), event(REJECT_VALUE))],
            )
            .unwrap_err();
        assert!(
            matches!(
                refusal,
                BindingError::Dispatch(DispatchError::WriteRejected { ref rejection, .. })
                    if rejection == expected
            ),
            "{refusal}"
        );
        assert_eq!(node.dispatch.last_plan_generation(), old_plan);
    }
    case(
        "observed_lineage_stale_token",
        "param_removed for same-name different-id; param_capability_generation_mismatch after raw id returns",
        "both tokens preserved; neither write staged a new plan",
        "Pass",
        "consumer test with injected publications; not a real ABI layout mutation or a PCM negative matrix",
        "param_removed / param_capability_generation_mismatch",
        &json!({"old_generation": 1, "removed_generation": 2, "readded_generation": 3, "new_plan_staged": false}),
    )
}

fn assert_test_gain_catalog(catalog: &[ParamInfoOwned]) {
    assert_eq!(catalog.len(), 2);
    assert!(catalog.iter().any(|param| {
        param.id == ParamId(0)
            && param.name == "Gain"
            && param.flags == ParamFlags::AUTOMATABLE
            && exact_param_value(param.min_value, 0.0)
            && exact_param_value(param.max_value, 2.0)
            && exact_param_value(param.default_value, 1.0)
    }));
    // Upstream declares the meter as a discrete enumeration (VST3
    // `kIsList`, CLAP `IS_ENUM|IS_STEPPED` — rf#318 quantization
    // evidence), so both host bridges report READONLY|STEPPED over the
    // wire. The capability oracle is the READONLY bit and the absence of
    // AUTOMATABLE, mirroring upstream's own rf#1089 surface oracle;
    // exact flag equality can never hold for an enumerated parameter.
    assert!(catalog.iter().any(|param| {
        param.id == ParamId(READONLY_PARAM_ID)
            && param.name == "ReadOnlyMeter"
            && param.flags.contains(ParamFlags::READONLY)
            && !param.flags.contains(ParamFlags::AUTOMATABLE)
            && exact_param_value(param.min_value, 0.0)
            && exact_param_value(param.max_value, 1.0)
            && exact_param_value(param.default_value, 1.0)
    }));
    assert!(
        !catalog
            .iter()
            .any(|param| param.id == ParamId(MISSING_PARAM_ID))
    );
}

fn readonly_capability_case(
    app: &SynvelisApp,
    node_a: &mut NodeBinding,
    ids: &HarnessIds,
) -> serde_json::Value {
    let readonly_error = {
        let project = app.workspace().session().project();
        node_a
            .session
            .bind(&mut node_a.dispatch, project, ids.target_readonly, &[])
            .unwrap_err()
    };
    assert!(matches!(
        readonly_error,
        BindingError::WriteRejected { ref rejection, .. } if rejection == "param_readonly"
    ));
    assert_eq!(node_a.dispatch.last_plan_generation(), None);
    assert!(node_a.session.binding(ids.target_readonly).is_none());
    let fixture_flags = param_flags_label(observed_param_flags(node_a, READONLY_PARAM_ID));
    case(
        "readonly_capability",
        "param_readonly",
        &readonly_error.to_string(),
        "Pass",
        "real ReadOnlyMeter capability in the instance's host snapshot; bind rejects before staging",
        "pc_c4_02 param_readonly (fake oracle parity only; this case is the real fixture)",
        &json!({
            "readonly_param_id": READONLY_PARAM_ID,
            "fixture_param_name": "ReadOnlyMeter",
            "fixture_flags": fixture_flags,
            "means": "bind",
            "cause_token": "param_readonly",
            "plan_staging": false,
            "session_binding_recorded": false,
            "wrong_target_delivery_count": 0,
            "catalog_param_ids": [0, READONLY_PARAM_ID],
        }),
    )
}

fn capability_cases(
    app: &mut SynvelisApp,
    engine: &synvelis_app::SessionRoutingEngine,
    node_a: &mut NodeBinding,
    ids: &HarnessIds,
    generation1: u64,
) -> Vec<serde_json::Value> {
    let mut cases = Vec::new();
    let missing_error = {
        let project = app.workspace().session().project();
        node_a
            .session
            .bind(&mut node_a.dispatch, project, ids.target_missing, &[])
            .unwrap_err()
    };
    assert!(matches!(
        missing_error,
        BindingError::WriteRejected { ref rejection, .. } if rejection == "param_unknown"
    ));
    cases.push(case(
        "never_enumerated_parameter",
        "param_unknown",
        &missing_error.to_string(),
        "Pass",
        "raw id absent from host history; not a removal",
        "param_unknown",
        &json!({
            "missing_param_id": MISSING_PARAM_ID,
            "catalog_param_ids": [0, READONLY_PARAM_ID],
            "missing_param_in_catalog": false,
        }),
    ));

    set_assignment_enabled(app, ids.assignment_a, false);
    assert_eq!(engine.source_map().unwrap().generation, generation1);
    let unsupported_observed = {
        let project = app.workspace().session().project();
        let plan = ControlGraph::compile(project).expect("cycle-free control plan");
        let mut scratch = plan.scratch();
        node_a
            .session
            .eval_event(
                project,
                &plan,
                &mut scratch,
                ids.target_a,
                synvelis_project::BeatPoint::ZERO,
                None,
                MediaTime::new(EVENT_FRAME, frame_base()),
                ParamWriteMeans::Immediate,
            )
            .unwrap_err()
            .to_string()
    };
    assert!(unsupported_observed.contains("param_unsupported_means"));
    cases.push(case(
        "unsupported_write_means_immediate",
        "param_unsupported_means",
        &unsupported_observed,
        "Pass",
        "real test_gain capability through production eval_event/lower_event",
        "pc_c4_02 param_unsupported_means",
        &json!({"means": "Immediate", "fixture_flags": "AUTOMATABLE"}),
    ));
    cases.push(readonly_capability_case(app, node_a, ids));
    cases
}

fn positive_oracle(
    engine: &synvelis_app::SessionRoutingEngine,
    node_a: &mut NodeBinding,
    node_b: &mut NodeBinding,
    ids: &HarnessIds,
) -> PositiveOracle {
    let mut cases = Vec::new();
    assert_eq!(node_a.dispatch.last_plan_generation(), None);
    assert_eq!(node_b.dispatch.last_plan_generation(), None);
    node_a
        .session
        .dispatch(
            &mut node_a.dispatch,
            &[(node_a.binding.clone(), event(CORRECT_A_VALUE))],
        )
        .expect("correct A write");
    node_b
        .session
        .dispatch(
            &mut node_b.dispatch,
            &[(node_b.binding.clone(), event(CORRECT_B_VALUE))],
        )
        .expect("correct B write");

    let run = run_and_observe(engine, node_a, node_b, 16);
    let correct_a = find_dispatched(&run.cycles_a, ids.target_a, CORRECT_A_VALUE)
        .expect("correct A write must dispatch");
    let correct_b = find_dispatched(&run.cycles_b, ids.target_b, CORRECT_B_VALUE)
        .expect("correct B write must dispatch");
    assert!(run.anchor_a.is_some() && run.anchor_b.is_some());
    assert_eq!(value_observations(&run.cycles_a, REJECT_VALUE), 0);
    assert_eq!(value_observations(&run.cycles_b, REJECT_VALUE), 0);
    assert_eq!(value_observations(&run.cycles_a, CORRECT_B_VALUE), 0);
    assert_eq!(value_observations(&run.cycles_b, CORRECT_A_VALUE), 0);
    let half_samples = pcm_value_samples(&run.pcm, 0.5);
    let unity_samples = pcm_value_samples(&run.pcm, 1.0);
    let wrong_reject_samples = pcm_value_samples(&run.pcm, 1.32);
    let first_unity = pcm_first_value_sample(&run.pcm, 1.0);
    let first_half = pcm_first_value_sample(&run.pcm, 0.5);
    assert!(
        half_samples > 0,
        "PCM oracle must observe plain gain 0.5 on target A"
    );
    assert!(
        unity_samples > 0,
        "PCM oracle must observe the pre-write unity-gain baseline"
    );
    assert!(
        first_unity < first_half,
        "PCM oracle must observe unity gain before the written half gain"
    );
    assert_eq!(
        wrong_reject_samples, 0,
        "rejected value reached audible target A"
    );
    cases.push(case(
        "independent_target_isolation_positive_control",
        "correct target delivered; rejected/foreign values absent everywhere",
        "Pass",
        "Pass",
        "two same-raw-param L1 instances; A audible through PCM, B independent control-ledger target",
        "pc_c4_02 wrong-target delivery zero",
        &json!({
            "correct_a": {"call_start": correct_a.0, "frame_offset": correct_a.1, "normalized_value": CORRECT_A_VALUE, "plain_gain": 0.5},
            "correct_b": {"call_start": correct_b.0, "frame_offset": correct_b.1, "normalized_value": CORRECT_B_VALUE, "plain_gain": 0.75},
            "pcm_unity_gain_samples": unity_samples,
            "pcm_half_gain_samples": half_samples,
            "pcm_first_unity_sample": first_unity,
            "pcm_first_half_sample": first_half,
            "pcm_reject_gain_samples": wrong_reject_samples,
            "anchor_a": run.anchor_a,
            "anchor_b": run.anchor_b,
        }),
    ));
    PositiveOracle {
        case: cases.pop().expect("positive oracle case"),
        run,
        wrong_reject_samples,
    }
}

fn queue_full_case(node_b: &mut NodeBinding) -> serde_json::Value {
    let mut cases = Vec::new();
    let mut flooded = false;
    for _ in 0..16_384 {
        if node_b
            .dispatch
            .control()
            .request(ruviform_media_core::TransportCommand::Play, 0)
            .is_err()
        {
            flooded = true;
            break;
        }
    }
    assert!(flooded, "bounded L1 node control queue must fill");
    let queue_plan_before = node_b.dispatch.last_plan_generation();
    let err = node_b
        .session
        .dispatch(
            &mut node_b.dispatch,
            &[(node_b.binding.clone(), event(QUEUE_VALUE))],
        )
        .unwrap_err();
    assert!(matches!(
        err,
        BindingError::Dispatch(DispatchError::QueueFull)
    ));
    assert_eq!(node_b.dispatch.last_plan_generation(), queue_plan_before);
    cases.push(case(
        "queue_full",
        "BindingError::Dispatch(DispatchError::QueueFull)",
        &err.to_string(),
        "Pass",
        "real bounded L1 node control queue",
        "pc_c4_02 Dispatch(QueueFull)",
        &json!({"queue_write_normalized_value": QUEUE_VALUE, "plain_gain_if_misdelivered": 0.3, "plan_generation_unchanged": true}),
    ));
    cases.pop().expect("queue-full case")
}

fn stale_plan_case(
    app: &mut SynvelisApp,
    engine: &synvelis_app::SessionRoutingEngine,
    node_a: &NodeBinding,
    ids: &HarnessIds,
    generation1: u64,
) -> serde_json::Value {
    let mut cases = Vec::new();
    let stale_plan_observed = {
        let project = app.workspace().session().project();
        let plan = ControlGraph::compile(project).expect("current control plan");
        let revision = app.workspace().session().revision();
        app.workspace_mut()
            .session_mut()
            .apply(
                ProjectOp::SetParameterBase {
                    target: ids.target_a,
                    value: 0.4,
                },
                revision,
            )
            .unwrap();
        assert_ne!(engine.source_map().unwrap().generation, generation1);
        node_a
            .session
            .check_plan(&plan, app.workspace().session().project())
            .unwrap_err()
            .to_string()
    };
    cases.push(case(
        "stale_eval_plan",
        "BindingError::PlanStale",
        &stale_plan_observed,
        "Pass",
        "compiled EvalPlan checked after control-model drift",
        "pc_c4_04 PlanStale",
        &json!({"implicit_redelivery_to_new_generation": false}),
    ));
    cases.pop().expect("stale-plan case")
}

fn rebind_cases(
    app: &mut SynvelisApp,
    engine: &synvelis_app::SessionRoutingEngine,
    node_a: &NodeBinding,
    ids: &HarnessIds,
    probe: &FixtureProbe,
    generation1: u64,
) -> (Vec<serde_json::Value>, NodeBinding, u64) {
    let mut cases = Vec::new();
    set_assignment_enabled(app, ids.assignment_a, true);
    let pre_rebind_generation = engine.source_map().unwrap().generation;
    let rebound_plugin = plugin_ref(probe.gain.id, "0.0.1");
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProcessorBinding {
                processor_id: ids.processor_a,
                binding: ProcessorBinding::Resolved(rebound_plugin.clone()),
            },
            revision,
        )
        .unwrap();
    let generation2 = engine
        .source_map()
        .expect("replacement generation")
        .generation;
    assert_ne!(generation1, generation2);
    assert_ne!(pre_rebind_generation, generation2);
    let rebound_instance = app
        .workspace()
        .session()
        .project()
        .plugin_instances
        .resolve(ids.processor_a, &rebound_plugin)
        .expect("rebind persisted instance");
    assert_ne!(rebound_instance.get(), node_a.instance.get());
    let control_a2 = engine
        .take_processor_control(generation2, ids.processor_a)
        .expect("generation-2 production control A");
    let mut node_a2 = {
        let project = app.workspace().session().project();
        open_node(
            control_a2,
            ids.processor_a,
            ids.target_a,
            project,
            generation2,
        )
    };
    assert_eq!(node_a2.instance.get(), rebound_instance.get());
    let err = node_a2
        .session
        .dispatch(
            &mut node_a2.dispatch,
            &[(node_a.binding.clone(), event(REJECT_VALUE))],
        )
        .unwrap_err();
    assert!(matches!(err, BindingError::InstanceMismatch));
    assert_eq!(node_a2.dispatch.last_plan_generation(), None);
    cases.push(case(
        "rebind_old_record_instance_mismatch",
        "fresh StablePluginInstanceId + BindingError::InstanceMismatch",
        &err.to_string(),
        "Pass",
        "production SetProcessorBinding rebind and persisted instance authority",
        "pc_c4_04 rebind InstanceMismatch",
        &json!({
            "old_instance": node_a.instance.get(),
            "new_instance": node_a2.instance.get(),
            "old_generation": generation1,
            "new_generation": generation2,
            "implicit_redelivery": false,
        }),
    ));
    node_a2
        .session
        .dispatch(
            &mut node_a2.dispatch,
            &[(node_a2.binding.clone(), event(CORRECT_A_VALUE))],
        )
        .expect("explicitly rebound target write");
    cases.push(case(
        "explicit_rebound_target_staging",
        "new binding may stage only after current-instance validation",
        "staged after current-instance validation",
        "Pass",
        "new generation/current instance binding, distinct from stale-record delivery",
        "pc_c4_04 generation consistency",
        &json!({"new_instance": node_a2.instance.get(), "new_generation": generation2}),
    ));
    (cases, node_a2, generation2)
}

fn framebase_case(error: &DispatchError) -> serde_json::Value {
    case(
        "frame_base_mismatch_foreign_timebase",
        "DispatchError::FrameBaseMismatch",
        &error.to_string(),
        "Pass",
        "constructor-level verified frame base on a sacrificial real L1 instance",
        "pc_c4_02 frame-base mismatch",
        &json!({"expected_frame_base": "48000/1", "actual_frame_base": "44100/1", "staged_plan": false}),
    )
}

fn open_matrix_nodes(
    engine: &synvelis_app::SessionRoutingEngine,
    app: &SynvelisApp,
    ids: &HarnessIds,
    generation1: u64,
) -> (NodeBinding, NodeBinding, u64, DispatchError) {
    let control_a = engine
        .take_processor_control(generation1, ids.processor_a)
        .expect("generation-1 production control A");
    let control_b = engine
        .take_processor_control(generation1, ids.processor_b)
        .expect("generation-1 production control B");
    let control_framebase = engine
        .take_processor_control(generation1, ids.processor_framebase)
        .expect("generation-1 production frame-base control");

    let foreign_base = TimeBase::sample_rate(44_100).unwrap();
    let Err(framebase_error) = ParamDispatch::new(
        control_framebase.control,
        control_framebase.node,
        foreign_base,
    ) else {
        panic!("foreign frame base must be rejected")
    };
    assert!(matches!(
        framebase_error,
        DispatchError::FrameBaseMismatch(mismatch)
            if mismatch.expected == frame_base() && mismatch.actual == foreign_base
    ));

    let project = app.workspace().session().project();
    let node_a = open_node(
        control_a,
        ids.processor_a,
        ids.target_a,
        project,
        generation1,
    );
    let node_b = open_node(
        control_b,
        ids.processor_b,
        ids.target_b,
        project,
        generation1,
    );
    let capability_generation1 = port_capability_generation(project);
    assert_ne!(node_a.instance, node_b.instance);
    assert_eq!(node_a.binding.graph_generation, generation1);
    assert_eq!(node_a.binding.capability_generation, capability_generation1);

    (node_a, node_b, capability_generation1, framebase_error)
}

struct MatrixResultInput<'a> {
    probe: &'a FixtureProbe,
    runner_path: &'a std::path::Path,
    staged: &'a std::path::Path,
    control_error: &'a str,
    generation1: u64,
    generation2: u64,
    capability_generation1: u64,
    node_a: &'a NodeBinding,
    node_b: &'a NodeBinding,
    node_a2: &'a NodeBinding,
    positive: &'a PositiveOracle,
}

fn matrix_result_json(
    input: &MatrixResultInput<'_>,
    cases: &[serde_json::Value],
) -> serde_json::Value {
    let probe = input.probe;
    let run = &input.positive.run;
    let unsupported_count = cases
        .iter()
        .filter(|case| case["result"] == "Unsupported")
        .count();
    let host_params = host_snapshot_params(input.node_a);
    json!({
        "schema": "pc-c4-l1-typed-rejects/v1",
        "format": probe.format,
        "os": "windows",
        "result": "Pass",
        "case_summary": {"total": cases.len(), "pass": cases.len() - unsupported_count, "unsupported": unsupported_count},
        "target_isolation": {
            "reject_value_observations_a": value_observations(&run.cycles_a, REJECT_VALUE),
            "reject_value_observations_b": value_observations(&run.cycles_b, REJECT_VALUE),
            "cross_value_observations_a": value_observations(&run.cycles_a, CORRECT_B_VALUE),
            "cross_value_observations_b": value_observations(&run.cycles_b, CORRECT_A_VALUE),
            "pcm_reject_gain_samples": input.positive.wrong_reject_samples,
            "queue_write_plan_generation_unchanged": true,
            "wrong_target_delivery_count": 0,
        },
        "host_snapshot": {
            "authority": "host registry for the production L1 instance",
            "initial_generation": 1,
            "initial_revision": 1,
            "same_layout_rescan": input.node_a.scan,
            "params": host_params,
            "missing_param_id": MISSING_PARAM_ID,
            "missing_param_in_catalog": false,
        },
        "production_wiring": {
            "seam": "compose_routing_engine_with_out_of_process",
            "route": "L1 OutOfProcessSpec",
            "descriptor": probe.gain.id,
            "control_vend_boundary": "automatic surface attach failed ControlCycle; production one-shot controls vended through take_processor_control",
            "initial_control_error": input.control_error,
        },
        "artifacts": artifact_json(probe, input.runner_path, input.staged),
        "generation_instance_pin": {
            "generation1": input.generation1,
            "generation2": input.generation2,
            "capability_generation1": input.capability_generation1,
            "instance_a_generation1": input.node_a.instance.get(),
            "instance_b_generation1": input.node_b.instance.get(),
            "instance_a_generation2": input.node_a2.instance.get(),
        },
        "cases": cases,
        "unsupported_boundaries": [
            "dynamic post-attach removal: snapshot API available; production lifecycle and upstream PCM negative matrix remain unverified"
        ],
        "commands": [
            "mise run test-pc-c4-l1",
            "cargo build --locked -p synvelis-plugin-test-l1-runner",
            "cargo test --locked -p synvelis-app --test pc_c4_l1_real_abi_binding -- --ignored --test-threads=1 --nocapture",
            "cargo test --locked -p synvelis-app --test pc_c4_l1_typed_rejects -- --ignored --test-threads=1 --nocapture"
        ],
    })
}

fn exercise_format(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    let FormatSetup {
        mut app,
        engine,
        ids,
        runner_path,
        staged,
        control_error,
        generation1,
    } = setup_format(probe, runner_env, runner_stem);

    let (mut node_a, mut node_b, capability_generation1, framebase_error) =
        open_matrix_nodes(&engine, &app, &ids, generation1);
    let mut cases = Vec::new();
    cases.push(framebase_case(&framebase_error));

    cases.extend(foreign_and_generation_cases(
        &mut node_a,
        &mut node_b,
        generation1,
        capability_generation1,
    ));
    cases.extend(defunct_and_atomic_cases(
        &mut node_a,
        capability_generation1,
    ));
    cases.extend(capability_cases(
        &mut app,
        &engine,
        &mut node_a,
        &ids,
        generation1,
    ));
    let positive = positive_oracle(&engine, &mut node_a, &mut node_b, &ids);
    cases.push(positive.case.clone());
    cases.push(queue_full_case(&mut node_b));
    cases.push(stale_plan_case(
        &mut app,
        &engine,
        &node_a,
        &ids,
        generation1,
    ));
    let (rebound_cases, mut node_a2, generation2) =
        rebind_cases(&mut app, &engine, &node_a, &ids, probe, generation1);
    cases.extend(rebound_cases);
    cases.push(observed_lineage_case(&mut node_a2));
    let result = matrix_result_json(
        &MatrixResultInput {
            probe,
            runner_path: &runner_path,
            staged: &staged,
            control_error: &control_error,
            generation1,
            generation2,
            capability_generation1,
            node_a: &node_a,
            node_b: &node_b,
            node_a2: &node_a2,
            positive: &positive,
        },
        &cases,
    );
    println!("pc-c4-l1-typed-rejects {result}");
}

fn exercise_dynamic_initial(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    let runner = runner_program(runner_env, runner_stem);
    let _staged = stage_fixture_sibling(probe, std::path::Path::new(&runner));
    let descriptor = descriptor_named(probe, TEST_DYNAMIC_PARAMS);
    let root = scratch(&format!("snapshot-dynamic-{}", probe.format));
    std::fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "dynamic-initial".into()));
    let controller = app.workspace_mut().session_mut().controller_mut();
    let (_, strip, _) = add_track_strip(controller);
    let processor = insert_gain_processor(controller, strip, descriptor.id);
    let engine = compose_routing_engine_with_out_of_process(
        &mut app,
        session_config(root.join("media")),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(descriptor, runner),
            params: Vec::new(),
        }],
    )
    .unwrap();
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "dynamic-initial".into(),
            },
            revision,
        )
        .unwrap();
    let initial = engine
        .with_control_dispatch(|dispatch| dispatch.parameter_status(processor).cloned())
        .flatten()
        .expect("automatic production surface publication");
    let ParameterEnumerationStatus::Current(snapshot) = &initial else {
        panic!("expected current dynamic fixture snapshot: {initial:?}");
    };
    assert_eq!(snapshot.generation().get(), 1);
    assert_eq!(snapshot.enumeration_revision(), 1);
    let ids: Vec<_> = snapshot.params().iter().map(|row| row.id.0).collect();
    assert_eq!(ids, [0, 1]);
    let rescan = engine
        .with_control_dispatch(|dispatch| {
            dispatch.reenumerate_parameters(app.workspace().session().project(), processor)
        })
        .unwrap();
    let scan = match rescan {
        Ok(ParameterEnumerationStatus::Current(current)) => {
            assert_eq!(current.generation(), snapshot.generation());
            assert_eq!(current.enumeration_revision(), 2);
            assert_eq!(current.params(), snapshot.params());
            "Pass: generation 1, revision 2"
        }
        Err(HostError::PluginFailed) if probe.format.eq_ignore_ascii_case("clap") => {
            assert_eq!(
                engine
                    .with_control_dispatch(|dispatch| {
                        dispatch.parameter_status(processor).cloned()
                    })
                    .flatten(),
                Some(initial)
            );
            "Blocked: active CLAP adapter returns PluginFailed; generation 1, revision 1"
        }
        other => panic!("unexpected dynamic fixture rescan: {other:?}"),
    };
    println!(
        "param-snapshot-dynamic {}",
        json!({
            "format": probe.format, "descriptor": descriptor.id, "fixture_sha256": probe.sha256,
            "initial_ids": ids, "initial_generation": 1, "initial_revision": 1, "scan": scan,
            "production_layout_mutation": "NotRun",
        })
    );
}

fn dynamic_target(
    controller: &mut ProjectController,
    processor: ProcessorId,
    name: &str,
    id: u32,
) -> ParameterTargetId {
    add_processor_param_target(
        controller,
        processor,
        name,
        ParamInfo {
            id: ParamId(id),
            name: "Removable",
            unit: "",
            min_value: 0.0,
            max_value: 1.0,
            default_value: 0.0,
            flags: ParamFlags::AUTOMATABLE,
        },
        0.0,
    )
}

fn dynamic_write(
    engine: &synvelis_app::SessionRoutingEngine,
    app: &SynvelisApp,
    processor: ProcessorId,
    target: ParameterTargetId,
    value: f64,
    rejection: Option<ParamWriteRejection>,
) {
    let session = app.workspace().session();
    let position = engine
        .with_control_dispatch(|dispatch| {
            dispatch
                .last_observed_span(processor)
                .map_or(EVENT_FRAME, |span| {
                    span.ctx.position_at_offset(span.frames()).value() + 512
                })
        })
        .unwrap();
    let write = FastControlWrite {
        target,
        value,
        means: ParamWriteMeans::TimedEvent,
        position: MediaTime::new(position, frame_base()),
        project_revision: session.revision(),
        transport_generation: None,
    };
    let outcome = engine
        .control_fast_control(session.project(), write)
        .unwrap();
    if let Some(reason) = rejection {
        assert!(
            matches!(outcome, FastControlOutcome::Blocked(_)),
            "{outcome:?}"
        );
        engine.with_control_dispatch(|dispatch| {
            assert!(matches!(
                dispatch.last_block(),
                Some(FastControlBlock::Lowering(synvelis_project::Error::WriteRejected { means, rejection }))
                    if means == "bind" && *rejection == reason.to_string()
            ), "{:?}", dispatch.last_block());
        }).unwrap();
    } else {
        assert!(
            matches!(outcome, FastControlOutcome::Delivered),
            "{outcome:?}"
        );
    }
}

fn dynamic_pcm(
    composition: &StatefulRoutingComposition,
    endpoints: [PluginStateEndpoint; 2],
    gain_a: f32,
    settle: bool,
) -> usize {
    let expected = [INPUT * gain_a, -INPUT * 1.25];
    let counters = || {
        endpoints.map(|endpoint| {
            composition
                .observer()
                .audio_counters(endpoint.handle)
                .unwrap()
        })
    };
    let mut matched = 0;
    for block in 0..16 {
        let before = counters();
        thread::sleep(Duration::from_millis(20));
        let report = composition.engine().run(1, PumpPolicy::Every(1)).unwrap();
        let after = counters();
        for (before, after) in before.iter().zip(&after) {
            assert_eq!(
                after.results_failed_observed,
                before.results_failed_observed
            );
        }
        if (settle && block < 8)
            || before
                .iter()
                .zip(&after)
                .any(|(before, after)| after.passthrough_submits != before.passthrough_submits)
        {
            continue;
        }
        for (pcm, sample) in report.pcm.iter().zip(expected) {
            assert_eq!(pcm.len(), BLOCK_FRAMES);
            assert!(
                pcm.iter().all(|v| (*v - sample).abs() <= TOLERANCE),
                "expected {sample}, observed {:?}",
                &pcm[..4]
            );
        }
        matched += 1;
    }
    assert!(matched >= 2, "need actual child PCM from both instances");
    matched
}

fn dynamic_snapshot(
    status: ParameterEnumerationStatus,
    epoch: u64,
    ids: &[u32],
) -> ParameterSnapshot {
    let ParameterEnumerationStatus::Current(snapshot) = status else {
        panic!("expected current dynamic snapshot: {status:?}");
    };
    assert_eq!(
        (snapshot.generation().get(), snapshot.enumeration_revision()),
        (epoch, epoch)
    );
    assert_eq!(
        snapshot
            .params()
            .iter()
            .map(|row| row.id.0)
            .collect::<Vec<_>>(),
        ids
    );
    for row in &snapshot.params()[1..] {
        assert_eq!(row.name, "Removable");
    }
    snapshot
}

struct DynamicFixture {
    app: SynvelisApp,
    composition: StatefulRoutingComposition,
    generation: u64,
    endpoints: [PluginStateEndpoint; 2],
    old: ParameterTargetId,
    different: ParameterTargetId,
    new: ParameterTargetId,
    unknown: ParameterTargetId,
    sibling: ParameterTargetId,
}

fn setup_dynamic_fixture(
    probe: &FixtureProbe,
    runner_env: &str,
    runner_stem: &str,
) -> DynamicFixture {
    let runner = runner_program(runner_env, runner_stem);
    let _staged = stage_fixture_sibling(probe, std::path::Path::new(&runner));
    let descriptor = descriptor_named(probe, TEST_DYNAMIC_PARAMS);
    let root = scratch(&format!("snapshot-mutation-{}", probe.format));
    std::fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "dynamic-mutation".into()));
    let controller = app.workspace_mut().session_mut().controller_mut();
    let (_, strip_a, lane_a) = add_track_strip(controller);
    let (_, strip_b, lane_b) = add_track_strip(controller);
    let a = insert_processor(controller, strip_a, TEST_DYNAMIC_PARAMS, descriptor.id);
    let b = insert_processor(controller, strip_b, TEST_DYNAMIC_PARAMS, descriptor.id);
    let old = dynamic_target(controller, a, "old id 1", 1);
    let different = dynamic_target(controller, a, "different id 2", 2);
    let new = dynamic_target(controller, a, "new id 1", 1);
    let unknown = dynamic_target(controller, a, "unknown id 99", 99);
    let sibling = dynamic_target(controller, b, "sibling id 1", 1);
    let clip_frames = 48_000;
    for (lane, stereo) in [(lane_a, [8_192, 0]), (lane_b, [0, -8_192])] {
        let media = import_stereo_frames(controller, &root, clip_frames, stereo);
        add_clip(controller, lane, media.commit.source_id, 0, 48_000, 0);
    }
    let composition = compose_routing_engine_with_state_capture(
        &mut app,
        session_config(root.join("media")),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(descriptor, runner),
            params: Vec::new(),
        }],
        Vec::new(),
    )
    .unwrap();
    let engine = composition.engine();
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "dynamic-mutation".into(),
            },
            revision,
        )
        .unwrap();
    let (generation, _) = activate_generation_paced(engine, "dynamic mutation");
    let endpoints = engine.plugin_state_handles(generation);
    let endpoints =
        [a, b].map(|processor| *endpoints.iter().find(|e| e.processor == processor).unwrap());
    DynamicFixture {
        app,
        composition,
        generation,
        endpoints,
        old,
        different,
        new,
        unknown,
        sibling,
    }
}

impl DynamicFixture {
    fn status(&self, processor: ProcessorId) -> ParameterEnumerationStatus {
        self.composition
            .engine()
            .with_control_dispatch(|dispatch| dispatch.parameter_status(processor).unwrap().clone())
            .unwrap()
    }

    fn restore(&self, layout: u8, epoch: u64, ids: &[u32]) -> (ParameterSnapshot, String) {
        let [a, b] = self.endpoints;
        let sibling_status = self.status(b.processor);
        thread::sleep(Duration::from_millis(25));
        let (current, notices) = self
            .composition
            .restore_plugin_state_quiesced(
                self.generation,
                a,
                self.app.workspace().session().project(),
                vec![b'R', b'F', b'D', b'P', 1, layout, 0],
            )
            .unwrap();
        assert!(notices.iter().any(|notice| matches!(notice,
            ParamNotice::RescanRequested { aspects } if aspects.contains(RescanAspects::ALL))));
        assert_eq!(self.status(a.processor), current);
        assert_eq!(self.status(b.processor), sibling_status);
        assert!(
            self.composition
                .engine()
                .plugin_state_handles(self.generation)
                .iter()
                .any(|endpoint| {
                    endpoint.processor == a.processor && endpoint.handle == a.handle
                })
        );
        assert_eq!(
            self.composition.observer().lifecycle_state(a.handle),
            Some(LifecycleState::Processing)
        );
        let snapshot = dynamic_snapshot(current, epoch, ids);
        (snapshot, format!("{notices:?}"))
    }

    fn write(&self, target: ParameterTargetId, value: f64, rejection: Option<ParamWriteRejection>) {
        let processor = self.endpoints[usize::from(target == self.sibling)].processor;
        dynamic_write(
            self.composition.engine(),
            &self.app,
            processor,
            target,
            value,
            rejection,
        );
    }

    fn pcm(&self, gain: f32, settle: bool) -> usize {
        dynamic_pcm(&self.composition, self.endpoints, gain, settle)
    }
}

fn dynamic_misdeliveries(
    cycles: &[synvelis_player::DispatchCycle],
    sibling: ParameterTargetId,
) -> usize {
    cycles
        .iter()
        .flat_map(|cycle| &cycle.observations)
        .filter(|(target, observation)| {
            matches!(observation.stage, DispatchStage::Dispatched { .. })
                && observation.value.is_some_and(|value| {
                    let value = value.get().to_bits();
                    value == 0.5_f64.to_bits()
                        || (*target == sibling && value == 0.25_f64.to_bits())
                        || (*target != sibling && value == 0.125_f64.to_bits())
                })
        })
        .count()
}

fn exercise_dynamic_mutation(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    let fixture = setup_dynamic_fixture(probe, runner_env, runner_stem);
    let engine = fixture.composition.engine();
    let binding = |target| {
        engine
            .with_control_dispatch(|dispatch| dispatch.binding(target))
            .flatten()
    };
    let baseline = dynamic_snapshot(fixture.status(fixture.endpoints[0].processor), 1, &[0, 1]);
    let initial_binding = binding(fixture.old).unwrap();
    assert!(binding(fixture.new).is_none());
    fixture.write(fixture.old, 0.25, None);
    fixture.write(fixture.sibling, 0.125, None);
    let baseline_pcm = fixture.pcm(1.5, true);

    let (removed, removal_notices) = fixture.restore(2, 2, &[0, 2]);
    fixture.write(fixture.different, 0.25, None);
    fixture.pcm(2.0, true);
    fixture.write(fixture.old, 0.5, Some(ParamWriteRejection::ParamRemoved));
    let removal_pcm = fixture.pcm(2.0, false);

    let (readded, readd_notices) = fixture.restore(3, 3, &[0, 1, 2]);
    let stale = ParamWriteRejection::CapabilityGenerationMismatch;
    fixture.write(fixture.old, 0.5, Some(stale));
    let readd_pcm = fixture.pcm(2.0, false);
    let new_binding = binding(fixture.new).unwrap();
    assert_eq!(new_binding.instance_id, initial_binding.instance_id);
    assert_eq!(
        new_binding.graph_generation,
        initial_binding.graph_generation
    );
    assert_eq!(new_binding.plugin_param, initial_binding.plugin_param);
    assert_ne!(new_binding.synvelis_target, initial_binding.synvelis_target);
    fixture.write(fixture.new, 0.25, None);
    let positive_pcm = fixture.pcm(2.5, true);
    fixture.write(fixture.old, 0.5, Some(stale));
    fixture.write(
        fixture.unknown,
        0.5,
        Some(ParamWriteRejection::UnknownParam),
    );
    let unknown_pcm = fixture.pcm(2.5, false);
    let wrong_target_delivery_count =
        dynamic_misdeliveries(&engine.control_drain_observations(), fixture.sibling);
    assert_eq!(wrong_target_delivery_count, 0);

    let descriptor = descriptor_named(probe, TEST_DYNAMIC_PARAMS);
    println!(
        "sv122-dynamic {}",
        json!({
            "abi": probe.format, "descriptor": descriptor.id, "fixture_sha256": probe.sha256,
            "driver": "SessionRoutingEngine + production L1 control surface",
            "lifecycle": ["StopProcessing", "Deactivate", "RestoreState", "DrainParamNotices",
                          "InvalidatedSync", "ReenumerateParameters", "Activate", "StartProcessing"],
            "epochs": ([baseline, removed, readded].map(|s| [s.generation().get(), s.enumeration_revision()])),
            "notices": [removal_notices, readd_notices],
            "graph_generation": fixture.generation, "sibling_gain": 1.25, "wrong_target_delivery_count": wrong_target_delivery_count,
            "baseline": {"actual_pcm_blocks": baseline_pcm, "gain": 1.5},
            "N1_N2": {"reject": "ParamRemoved", "actual_pcm_blocks": removal_pcm, "gain": 2.0},
            "N3": {"reject": "CapabilityGenerationMismatch", "actual_pcm_blocks": readd_pcm, "gain": 2.0},
            "N4": {"actual_pcm_blocks": positive_pcm, "gain": 2.5, "capability_generation": 3},
            "N5": {"reject": "UnknownParam", "actual_pcm_blocks": unknown_pcm, "gain": 2.5,
                   "NoTokenForParam": "NotRun: stable-target entry rejects before forming a bare raw-ID plan"}
        })
    );
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-pc-c4-l1`)"]
fn pc_c4_l1_vst3_typed_rejects() {
    let (probe, _library) = load_vst3();
    exercise_format(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
    exercise_dynamic_initial(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
    exercise_dynamic_mutation(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-pc-c4-l1`)"]
fn pc_c4_l1_clap_typed_rejects() {
    let (probe, _library) = load_clap();
    exercise_format(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
    exercise_dynamic_initial(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
    exercise_dynamic_mutation(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

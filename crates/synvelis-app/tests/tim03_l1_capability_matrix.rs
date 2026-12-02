//! Real-ABI TIM-03 certification through production composition.

mod common;

use std::{env, fs};

use common::tim03_l1::*;
use common::tim03_l1_capability::{
    Artifacts, BACKEND, COMMAND, SEAM, digest, dispatched_parameters, emit, git_sha,
};
use ruviform_media_core::{DeliveryPolicy, InBlockTransportSupport, ScheduleBudget};
use ruviform_plugin_core::{EventKind, ParamFlags, PluginDescriptor};
use ruviform_plugin_host::OutOfProcessSpec;
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::compose_routing_engine_with_out_of_process_and_boundaries;
use synvelis_app::engine::{TransportApplicationCommand, TransportApplicationReport};
use synvelis_app::{ProductOutOfProcessPlugin, SessionRoutingEngine, SynvelisApp};
use synvelis_player::{
    BoundaryDeclaration, CapabilityAbi, CapabilityCell, CapabilityCoverage, CapabilityMatrix,
    CapabilityMeasurement, CapabilityScope, MeasurementProvenance, TimingPrecision,
    UnsupportedBoundary,
};
use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange, ConflictPolicy,
    ControlOwner, Interpolation, ParamMapping, ParameterRole, ParameterTargetId, ProcessorId,
    ProjectController, ProjectOp, TargetCapability, ValueKind,
};

const OFFSET: u32 = 100;
const WINDOW: u32 = 256;
const NORMALIZED: f64 = 0.25;
const LOOKAHEAD_BLOCKS: usize = 2;
const ORACLE: &str = "synvelis.rf630.gain-step/v1";
const LAW: &str = "stereo signed PCM at unity before the event; multiply by 2*n from the event frame inclusive; compare the entire 256-frame window after two L1 lookahead blocks";

fn event_beat() -> BeatPoint {
    // 120 BPM at 48 kHz gives 24,000 frames per beat.
    BeatPoint::new(i64::from(OFFSET), 24_000).unwrap()
}

fn add_automation(controller: &mut ProjectController, processor: ProcessorId) -> ParameterTargetId {
    apply(
        controller,
        ProjectOp::AddParameterTarget {
            name: "gain".into(),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id: 0,
                flags_bits: ParamFlags::AUTOMATABLE.bits(),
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
    let lane = controller
        .live()
        .control
        .lanes
        .values()
        .find(|lane| lane.target == target)
        .unwrap()
        .id;
    apply(
        controller,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: BeatRange::try_new(BeatPoint::ZERO, BeatPoint::new(2, 1).unwrap()).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: event_beat(),
                    value: NORMALIZED,
                }],
            },
            policy: ConflictPolicy::Replace,
        },
    );
    target
}

fn pcm_oracle(pcm: &[[f32; BLOCK_FRAMES]; 2]) -> Value {
    let mut max_abs_diff = 0.0_f32;
    for (frame, (&left, &right)) in pcm[0].iter().zip(&pcm[1]).enumerate() {
        let gain = if frame < OFFSET as usize { 1.0 } else { 0.5 };
        let difference = (left - INPUT * gain)
            .abs()
            .max((right + INPUT * gain).abs());
        assert!(
            left.is_finite() && right.is_finite() && difference <= TOLERANCE,
            "frame {frame}: got ({left}, {right}), expected ±{}",
            INPUT * gain
        );
        max_abs_diff = max_abs_diff.max(difference);
    }
    json!({
        "compared_frames_per_channel": BLOCK_FRAMES,
        "observed_stereo_transition": [pcm[0][OFFSET as usize - 1], pcm[0][OFFSET as usize],
                                       pcm[1][OFFSET as usize - 1], pcm[1][OFFSET as usize]],
        "pcm_sha256": digest(&json!(pcm.iter().map(|c| c.iter().map(|s| s.to_bits()).collect::<Vec<_>>()).collect::<Vec<_>>())),
        "max_abs_diff": max_abs_diff,
        "tolerance": TOLERANCE,
    })
}

fn observe(probe: &FixtureProbe, artifacts: &Artifacts, declaration: BoundaryDeclaration) -> Value {
    let expected_claim = declaration.precision;
    let root = scratch(&format!("{}-capability-matrix", probe.format));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "tim03-l1-capability-matrix".into(),
    ));
    let controller = app.workspace_mut().session_mut().controller_mut();
    let (_, strip, lane) = add_track_strip(controller);
    let processor = insert_gain_processor(controller, strip, probe.gain.id);
    let target = add_automation(controller, processor);
    let imported = import_constant_stereo(controller, &root);
    add_clip(
        controller,
        lane,
        imported.commit.source_id,
        0,
        FIRST_CLIP_END,
        0,
    );
    let engine = compose_routing_engine_with_out_of_process_and_boundaries(
        &mut app,
        session_config(root.join("media")),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(probe.gain, artifacts.runner.clone()),
            params: vec![gain_param()],
        }],
        vec![(processor, declaration)],
    )
    .expect("register production L1 gain route");
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName {
                name: "tim03-l1-capability-matrix".into(),
            },
            session.revision(),
        )
        .unwrap();
    let (generation, activation) = activate_generation_paced(&engine, "capability activation");
    let surface = engine.control_report().expect("attached control report");
    assert_eq!(surface.generation, generation);
    assert_eq!(surface.controlled_processors, [processor]);
    assert_eq!(surface.bound_targets, 1);

    let report = engine
        .control_apply_transport(
            app.workspace().session().project(),
            processor,
            &[
                TransportApplicationCommand::Seek(BeatPoint::ZERO),
                TransportApplicationCommand::Play,
            ],
            Some(event_beat()),
        )
        .expect("stage production transport and gain automation");
    let tick = report.automation.as_ref().expect("automation tick");
    assert_eq!(
        (tick.evaluated, tick.events, tick.dispatch_errors),
        (1, 1, 0)
    );
    assert!(!tick.gated && !tick.stale);
    assert_eq!(report.window_frames, WINDOW);
    assert_eq!(report.generation, generation);
    assert_eq!(report.plan.policy, DeliveryPolicy::Exact);
    assert_eq!(report.plan.degradations, []);
    assert_eq!(report.call_start.frame(), activation.frames);
    assert_eq!(report.frame_base, frame_base());

    let wiring = observed_wiring(&engine, &report, expected_claim);
    let (pcm, dispatch) = observed_output(&engine, &report, target);
    json!({"wiring": wiring, "pcm": pcm, "dispatch": dispatch})
}

fn observed_output(
    engine: &SessionRoutingEngine,
    report: &TransportApplicationReport,
    target: ParameterTargetId,
) -> (Value, Value) {
    let played = run_paced(engine, 1 + LOOKAHEAD_BLOCKS);
    let cycles = engine.control_drain_observations();
    let snapshots = dispatched_parameters(&cycles);
    let event = snapshots.first().expect("one dispatched parameter");
    // The control ledger re-publishes the same revision in later snapshots.
    assert!(
        snapshots.iter().all(|snapshot| snapshot == event),
        "{snapshots:?}"
    );
    assert_eq!(
        (
            event.target,
            event.call_start,
            event.frame_offset,
            event.project_frame,
            event.value
        ),
        (
            target,
            report.call_start.frame(),
            OFFSET,
            i64::from(OFFSET),
            Some(NORMALIZED)
        )
    );
    let start = LOOKAHEAD_BLOCKS * BLOCK_FRAMES;
    let pcm = std::array::from_fn(|channel| played.pcm[channel][start..].try_into().unwrap());
    let dispatch = json!({
        "call_start": event.call_start, "frame_offset": event.frame_offset,
        "project_frame": event.project_frame, "normalized_value": event.value,
        "ledger_revision": event.ledger_revision, "snapshots": snapshots.len(),
        "stage": "Dispatched", "unexpected": 0,
    });
    (pcm_oracle(&pcm), dispatch)
}

fn observed_wiring(
    engine: &SessionRoutingEngine,
    report: &TransportApplicationReport,
    expected_claim: TimingPrecision,
) -> Value {
    engine
        .with_control_dispatch(|dispatch| {
            let session = dispatch
                .boundary_session(report.processor)
                .expect("connected boundary session");
            let capability = session.capability();
            let contract = capability.contract();
            let pin = session.provenance();
            assert_eq!(capability.precision(), expected_claim);
            assert_eq!(contract.in_block, InBlockTransportSupport::Unknown);
            assert_eq!(contract.max_frames, WINDOW);
            assert_eq!(pin.graph_generation(), report.generation);
            let plan = dispatch
                .last_plan(report.processor)
                .expect("published parameter plan");
            let [event] = &plan.events[..] else {
                panic!("expected one planned parameter event")
            };
            let EventKind::ParamValue(param) = event.payload else {
                panic!("expected parameter event")
            };
            assert_eq!(param.param_id.0, 0);
            assert_eq!(param.value.get().to_bits(), NORMALIZED.to_bits());
            assert_eq!(event.position.value(), i64::from(OFFSET));
            json!({
                "attached_claim": format!("{:?}", capability.precision()),
                "connect_generation": report.generation,
                "contract": {"min_frames": contract.min_frames, "max_frames": contract.max_frames},
                "runtime_pin": format!("{pin:?}"),
                "boundary_policy": format!("{:?}", report.plan.policy),
                "delivery_shape_not_certification": format!("{:?}", report.plan.precision),
                "parameter_plan_generation": plan.generation.get(),
                "parameter_plan_event_count": plan.events.len(),
                "parameter_id": param.param_id.0,
                "dispatch_errors": report.automation.as_ref().unwrap().dispatch_errors,
            })
        })
        .expect("active dispatch surface")
}

fn descriptor_json(descriptor: PluginDescriptor) -> Value {
    json!({"id": descriptor.id, "name": descriptor.name, "version": descriptor.version,
           "vendor": descriptor.vendor})
}

fn row_template(case: &str, format: &str, family: &str) -> Value {
    json!({
        "schema": "synvelis.tim03.capability-matrix/v1",
        "case_id": format!("{format}.{case}"),
        "plugin": null, "descriptor": null, "format": format,
        "os": env::consts::OS, "arch": env::consts::ARCH, "backend": BACKEND,
        "sample_rate": SAMPLE_RATE, "window_frames": WINDOW, "block_geometry": null,
        "transport_event_family": family, "capability_cell": case,
        "measurement_provenance": null, "oracle": null, "artifacts": null,
        "production_wiring": null, "not_run": null, "unsupported": null,
        "non_claims": ["same-window multi-event", "same-plugin simultaneous ordering",
                       "arbitrary interior transport commands", "offline export", "GUI-L2/EXT-L3"],
    })
}

fn fault_inputs() -> Value {
    json!({
        "oracle": "synvelis.tim03.fault-arming/v1",
        "automation_media_frame": 640,
        "expected_physical_frame": 1152,
        "call_start": 1024,
        "frame_offset": 128,
        "l1_lookahead_frames": 512,
        "mode_effect_block": 1536,
        "measurable_modes": ["rt_alloc", "invalid"],
    })
}

fn fault_provenance(
    probe: &FixtureProbe,
    artifacts: &Artifacts,
    fault_inputs: &Value,
) -> MeasurementProvenance {
    MeasurementProvenance {
        fixture_id: format!("rf630.{}.test_fault", probe.format),
        fixture_path: artifacts_path(&probe.path),
        staged_fixture_path: artifacts_path(&artifacts.staged),
        staged_fixture_sha256: artifacts.staged_sha256.clone(),
        runner_path: artifacts_path(&artifacts.runner_path),
        oracle_id: "synvelis.tim03.fault-arming/v1".into(),
        oracle_input_sha256: digest(fault_inputs),
        observation_sha256: digest(&json!({
            "lane": "mise run test-tim03-fault-isolation",
            "rt_alloc_marker": 200.0,
            "invalid_output": "NaN",
            "mode_effect_block": 1536,
        })),
        ruviform_revision: ruviform_revision(),
        base_revision: git_sha(&["merge-base", "HEAD", "origin/main"]),
        head_revision: git_sha(&["rev-parse", "HEAD"]),
        production_seam: "compose_routing_engine_with_state_capture".into(),
        command: "mise run test-tim03-fault-isolation".into(),
    }
}

type UncoveredRowSpec = (
    &'static str,
    &'static str,
    Option<&'static str>,
    CapabilityMeasurement,
);

fn uncovered_measurements(fault_provenance: &MeasurementProvenance) -> Vec<UncoveredRowSpec> {
    use CapabilityMeasurement::{NotRun, Unknown, Unsupported};
    use UnsupportedBoundary::{Fixture, Product, Upstream};

    let unsupported = |boundary, reason: &str| Unsupported {
        boundary,
        reason: reason.into(),
    };
    vec![
        (
            "arbitrary-interior-command",
            "Transport",
            None,
            unsupported(
                Product,
                "production transport command batch has due frame 0",
            ),
        ),
        (
            "same-window-multi-event",
            "Automation",
            Some(TEST_GAIN),
            unsupported(
                Product,
                "one automation tick evaluates one scalar per target and replaces the live plan",
            ),
        ),
        (
            "same-instant-duplicate",
            "Automation",
            Some(TEST_GAIN),
            unsupported(
                Product,
                "the automation model does not represent duplicate same-target values at one instant",
            ),
        ),
        (
            "same-plugin-simultaneous-ordering",
            "TransportAndAutomation",
            Some(TEST_GAIN),
            unsupported(
                Fixture,
                "test_gain does not consume transport context; no ordering oracle for both inputs",
            ),
        ),
        (
            "object-detach-receipt",
            "Lifecycle",
            Some("test_stateful"),
            unsupported(
                Product,
                "lifecycle evidence does not expose an endpoint object detach receipt",
            ),
        ),
        (
            "production-scan-registry",
            "Discovery",
            None,
            unsupported(
                Product,
                "explicit product registration is not production scan/registry",
            ),
        ),
        ("stateful-timing", "State", Some("test_stateful"), Unknown),
        (
            "fault-timing",
            "Fault",
            Some(TEST_FAULT),
            CapabilityMeasurement::Pass(Box::new(fault_provenance.clone())),
        ),
        (
            "full-fault-matrix",
            "Fault",
            Some(TEST_FAULT),
            Unsupported {
                boundary: Upstream,
                reason: "per-mode dedicated matrix is measured, but the aggregate is not Pass: error status is not exposed by the pinned bridge/production graph on either ABI, and VST3 bad_time tail is not observable; rt_alloc, invalid, permission_denied, abort, exit, hang, none and CLAP bad_time have measured rows".into(),
            },
        ),
        (
            "instrument-timing",
            "MusicalTransport",
            Some(TEST_INSTRUMENT),
            NotRun("gain offset only in this lane".into()),
        ),
        (
            "external-gates",
            "GUI/EXT-L3/3OS/AudioLens",
            None,
            NotRun("separate OS, GUI, ABI and consumer gates".into()),
        ),
    ]
}

fn decorate_uncovered_row(
    row: &mut Value,
    case: &str,
    artifacts: &Artifacts,
    probe: &FixtureProbe,
    fault_inputs: &Value,
    fault_provenance: &MeasurementProvenance,
) {
    if case == "fault-timing" {
        row["oracle"] = json!({
            "id": "synvelis.tim03.fault-arming/v1",
            "input": fault_inputs,
            "resolution": "automation delivery is frame-exact in the ledger; nonfatal mode effects are block-granular after the two-block L1 lookahead",
        });
        row["artifacts"] = artifacts.json(probe);
        row["measurement_provenance"] = json!({
            "fixture_id": fault_provenance.fixture_id,
            "oracle_input_sha256": fault_provenance.oracle_input_sha256,
            "observation_sha256": fault_provenance.observation_sha256,
            "oracle_id": fault_provenance.oracle_id,
            "ruviform_revision": fault_provenance.ruviform_revision,
            "command": fault_provenance.command,
        });
    }
    if case == "full-fault-matrix" {
        row["oracle"] = json!({
            "measured_modes": ["none", "abort", "exit", "hang", "rt_alloc", "invalid", "permission_denied"],
            "abi_specific": {"clap_bad_time": "Pass", "vst3_bad_time": "Unsupported"},
            "unsupported_modes": ["error", "vst3 bad_time"],
            "lane": "mise run test-tim03-fault-isolation",
        });
    }
}

fn uncovered_rows(probe: &FixtureProbe, artifacts: &Artifacts) {
    let fault_inputs = fault_inputs();
    let fault_provenance = fault_provenance(probe, artifacts, &fault_inputs);

    for (case, family, plugin, measurement) in uncovered_measurements(&fault_provenance) {
        let mut row = row_template(case, probe.format, family);
        if let Some(name) = plugin {
            row["plugin"] = json!(name);
            row["descriptor"] = descriptor_json(descriptor_named(probe, name));
        }
        if matches!(&measurement, CapabilityMeasurement::Unknown) {
            row["coverage_reason"] =
                json!("state/fault lifecycle is not a direct exact timing measurement");
        }
        let precision = if matches!(&measurement, CapabilityMeasurement::Unsupported { .. }) {
            TimingPrecision::Unsupported
        } else if matches!(&measurement, CapabilityMeasurement::Pass(_)) {
            TimingPrecision::FrameAccurateEvents
        } else {
            TimingPrecision::Unknown
        };
        decorate_uncovered_row(
            &mut row,
            case,
            artifacts,
            probe,
            &fault_inputs,
            &fault_provenance,
        );
        emit(row, &measurement, precision);
    }
}

fn certify(probe: &FixtureProbe, abi: CapabilityAbi, runner_env: &str, runner_stem: &str) {
    let artifacts = Artifacts::resolve(probe, runner_env, runner_stem);
    let scope = CapabilityScope {
        plugin_id: probe.gain.id.into(),
        plugin_name: probe.gain.name.into(),
        plugin_version: probe.gain.version.into(),
        abi,
        os: env::consts::OS.into(),
        arch: env::consts::ARCH.into(),
        backend: BACKEND.into(),
        sample_rate: SAMPLE_RATE,
        window_frames: WINDOW,
        block_frames: WINDOW,
        coverage: CapabilityCoverage::SingleAutomationOffset(OFFSET),
        fixture_sha256: probe.sha256.clone(),
        runner_sha256: artifacts.runner_sha256.clone(),
    };
    let declaration = |matrix: &CapabilityMatrix| {
        BoundaryDeclaration::from_matrix(
            matrix,
            &scope,
            InBlockTransportSupport::Unknown,
            ScheduleBudget::new(64, 256, 16, 4096),
        )
    };
    let mut matrix = CapabilityMatrix::default();
    let baseline = observe(probe, &artifacts, declaration(&matrix));
    artifacts.assert_unchanged(probe);
    let inputs = json!({
        "sample_rate": SAMPLE_RATE, "window": WINDOW, "offset": OFFSET,
        "input_s16_stereo": [8192, -8192], "source_frames": SOURCE_FRAMES,
        "gain_normalized": NORMALIZED, "tempo_bpm": 120, "lookahead_blocks": LOOKAHEAD_BLOCKS,
        "commands": ["Seek(0)", "Play"],
    });
    let provenance = MeasurementProvenance {
        fixture_id: format!("rf630.{}.{}", probe.format, probe.gain.name),
        fixture_path: artifacts_path(&probe.path),
        staged_fixture_path: artifacts_path(&artifacts.staged),
        staged_fixture_sha256: artifacts.staged_sha256.clone(),
        runner_path: artifacts_path(&artifacts.runner_path),
        oracle_id: ORACLE.into(),
        oracle_input_sha256: digest(&inputs),
        observation_sha256: digest(&json!([baseline["pcm"], baseline["dispatch"]])),
        ruviform_revision: ruviform_revision(),
        base_revision: git_sha(&["merge-base", "HEAD", "origin/main"]),
        head_revision: git_sha(&["rev-parse", "HEAD"]),
        production_seam: SEAM.into(),
        command: COMMAND.into(),
    };
    let measurement = CapabilityMeasurement::Pass(Box::new(provenance.clone()));
    matrix.record(CapabilityCell {
        scope: scope.clone(),
        measurement: measurement.clone(),
    });
    let certified = declaration(&matrix);
    assert_eq!(certified.precision, TimingPrecision::FrameAccurateEvents);
    let repeated = observe(probe, &artifacts, certified);
    artifacts.assert_unchanged(probe);
    assert_eq!(baseline["pcm"]["pcm_sha256"], repeated["pcm"]["pcm_sha256"]);

    let mut row = row_template("gain-single-offset-100", probe.format, "Automation");
    row["plugin"] = json!(probe.gain.name);
    row["descriptor"] = descriptor_json(probe.gain);
    row["block_geometry"] = json!({"window_frames": WINDOW, "block_frames": WINDOW,
                                  "event_offset": OFFSET, "lookahead_blocks": LOOKAHEAD_BLOCKS});
    row["measurement_provenance"] = json!({
        "fixture_id": provenance.fixture_id, "oracle_input_sha256": provenance.oracle_input_sha256,
        "observation_sha256": provenance.observation_sha256, "oracle_id": ORACLE,
        "ruviform_revision": provenance.ruviform_revision, "base_sha": provenance.base_revision,
        "head_sha": provenance.head_revision, "command": COMMAND,
        "canonical_exit_code": null,
        "rf628": {"verdict": "NotRun", "reason": "locked RF628 PCM/MIDI oracles do not specify the RF630 gain automation step; app has no direct audio-test dependency"},
    });
    row["oracle"] = json!({"id": ORACLE, "law": LAW, "input": inputs,
                          "baseline": baseline["pcm"], "certified": repeated["pcm"]});
    row["artifacts"] = artifacts.json(probe);
    row["production_wiring"] = json!({
        "seam": SEAM, "uncertified_baseline": baseline["wiring"], "certified": repeated["wiring"],
        "baseline_dispatch": baseline["dispatch"], "dispatch": repeated["dispatch"],
        "misdelivery": "one target and one plan event; stale-generation and cross-target faults not exercised",
    });
    emit(row, &measurement, TimingPrecision::FrameAccurateEvents);
    uncovered_rows(probe, &artifacts);
}

fn artifacts_path(path: &std::path::Path) -> String {
    path.to_str()
        .expect("artifact path must support UTF-8 provenance")
        .into()
}

#[test]
#[ignore = "artifact-dependent real ABI; run mise run test-tim03-capability-matrix"]
fn clap_certification() {
    let (probe, _library) = load_clap();
    certify(
        &probe,
        CapabilityAbi::Clap,
        CLAP_RUNNER_ENV,
        CLAP_RUNNER_STEM,
    );
}

#[test]
#[ignore = "artifact-dependent real ABI; run mise run test-tim03-capability-matrix"]
fn vst3_certification() {
    let (probe, _library) = load_vst3();
    certify(
        &probe,
        CapabilityAbi::Vst3,
        VST3_RUNNER_ENV,
        VST3_RUNNER_STEM,
    );
}

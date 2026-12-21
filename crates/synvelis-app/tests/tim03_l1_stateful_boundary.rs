//! TIM-03 real-ABI stateful process windows and composition-owned lifecycle.

mod common;

use std::env;
use std::path::{Path, PathBuf};

use common::tim03_l1::*;
use ruviform_audio_plugin_bridge::DispatchStage;
use ruviform_media_core::{InBlockTransportSupport, ScheduleBudget};
use ruviform_plugin_core::{
    LifecycleState, ParamValue, PluginArtifactIdentity, PluginDescriptor, PluginHostMode,
    PluginProvenance, StateCaptureProvenance,
};
use ruviform_plugin_host::{
    EndpointDetachStatus, EndpointDetachToken, EndpointDetachUnknown,
    EndpointDetachUnobservability, HostError, OutOfProcessSpec,
};
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::{
    StatefulRoutingComposition, compose_routing_engine_with_state_capture,
};
use synvelis_app::engine::{
    TransportApplicationCommand, TransportApplicationError, TransportApplicationReport,
    TransportConversionRole,
};
use synvelis_app::{ProductOutOfProcessPlugin, SessionRoutingEngine, SynvelisApp};
use synvelis_player::plugin_state::PluginStateEndpoint;
use synvelis_player::{BoundaryDeclaration, TimingPrecision};
use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange, ConflictPolicy,
    ControlOwner, Interpolation, ParamMapping, ParameterRole, ParameterTargetId,
    PpqnConversionPolicy, ProcessorId, ProjectOp, TargetCapability, ValueKind,
};

const FIXTURE: &str = "test_stateful";
const PPQN: u32 = 480;
const TEMPO: u32 = 93_750;
const LOOP_START_TICKS: i64 = 10;
const LOOP_START_FRAME: i64 = 50 + (LOOP_START_TICKS - 1) * 64;
const LOOKAHEAD: usize = 2;
const BEFORE: f64 = 0.25;
const AFTER: f64 = 0.75;

fn loop_relative(frame: usize) -> BeatPoint {
    BeatPoint::new(
        LOOP_START_TICKS * 64 + i64::try_from(frame).unwrap(),
        PPQN * 64,
    )
    .unwrap()
}

fn add_automation(
    controller: &mut synvelis_project::ProjectController,
    processor: ProcessorId,
    offsets: [usize; 2],
) -> ParameterTargetId {
    apply(
        controller,
        ProjectOp::AddParameterTarget {
            name: "stateful gain".into(),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id: 0,
                flags_bits: gain_param().flags.bits(),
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
        .expect("stateful processor target")
        .id;
    apply(controller, ProjectOp::AddAutomationLane { target });
    let lane = controller
        .live()
        .control
        .lanes
        .values()
        .find(|lane| lane.target == target)
        .expect("stateful automation lane")
        .id;
    apply(
        controller,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: BeatRange::try_new(BeatPoint::ZERO, BeatPoint::new(1, 1).unwrap()).unwrap(),
                interpolation: Interpolation::Step,
                points: offsets
                    .into_iter()
                    .zip([BEFORE, AFTER])
                    .map(|(offset, value)| AutomationPoint {
                        pos: loop_relative(offset),
                        value,
                    })
                    .collect(),
            },
            policy: ConflictPolicy::Replace,
        },
    );
    target
}

struct Fixture<'a> {
    probe: &'a FixtureProbe,
    descriptor: PluginDescriptor,
    runner: PathBuf,
    artifacts: Value,
}

struct Run {
    app: SynvelisApp,
    composition: StatefulRoutingComposition,
    processor: ProcessorId,
    target: Option<ParameterTargetId>,
    generation: u64,
    endpoint: PluginStateEndpoint,
}

fn current_endpoint(
    engine: &SessionRoutingEngine,
    processor: ProcessorId,
    generation: u64,
) -> PluginStateEndpoint {
    assert_eq!(engine.control_generation(), Some(generation));
    let endpoints = engine.plugin_state_handles(generation);
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].processor, processor);
    endpoints[0]
}

fn compose(fixture: &Fixture<'_>, case: &str, window: usize, offsets: Option<[usize; 2]>) -> Run {
    let root = scratch(case);
    std::fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available("gpui", case.to_owned()));
    let controller = app.workspace_mut().session_mut().controller_mut();
    apply(
        controller,
        ProjectOp::SetProjectPpqn {
            old_ppqn: 960,
            new_ppqn: PPQN,
            policy: PpqnConversionPolicy::Exact,
        },
    );
    apply(
        controller,
        ProjectOp::AddTempoEvent {
            tick: 1,
            bpm_milli: TEMPO,
        },
    );
    let (_, strip, lane) = add_track_strip(controller);
    let processor = insert_processor(controller, strip, FIXTURE, fixture.descriptor.id);
    let target = offsets.map(|offsets| add_automation(controller, processor, offsets));
    let imported = import_constant_stereo(controller, &root);
    add_clip(
        controller,
        lane,
        imported.commit.source_id,
        0,
        FIRST_CLIP_END,
        0,
    );

    let composition = compose_routing_engine_with_state_capture(
        &mut app,
        session_config_with_block_frames(root.join("media"), window),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(
                fixture.descriptor,
                fixture.runner.clone().into_os_string(),
            ),
            params: vec![gain_param()],
        }],
        vec![(
            processor,
            BoundaryDeclaration {
                precision: TimingPrecision::FrameAccurateEvents,
                in_block: InBlockTransportSupport::Unknown,
                consent: None,
                budget: ScheduleBudget::new(64, 256, 16, 4096),
            },
        )],
    )
    .expect("production stateful composition");
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName { name: case.into() },
            session.revision(),
        )
        .unwrap();
    let engine = composition.engine();
    let (generation, _) = activate_generation_paced(engine, case);
    let endpoint = current_endpoint(engine, processor, generation);
    run_paced_with_block_frames(engine, 4, window);
    let _ = engine.control_drain_observations();
    Run {
        app,
        composition,
        processor,
        target,
        generation,
        endpoint,
    }
}

fn capture(
    fixture: &Fixture<'_>,
    run: &Run,
    generation: u64,
    endpoint: PluginStateEndpoint,
) -> (PluginProvenance, Value) {
    let observer = run.composition.observer();
    assert_eq!(
        observer.lifecycle_state(endpoint.handle),
        Some(LifecycleState::Processing)
    );
    let (capture, provenance) = run
        .composition
        .capture_plugin_state(generation, endpoint)
        .expect("State on the production-composed host");
    assert!(matches!(
        capture.provenance,
        StateCaptureProvenance::Unverified {
            lifecycle: LifecycleState::Processing
        }
    ));
    assert!(
        !capture.bytes.is_empty(),
        "fixture must return a state payload"
    );
    assert_eq!(
        observer.lifecycle_state(endpoint.handle),
        Some(LifecycleState::Processing)
    );
    assert!(
        provenance
            .descriptor
            .value()
            .unwrap()
            .matches(&fixture.descriptor)
    );
    assert_eq!(
        provenance.abi.value().map(String::as_str),
        Some(fixture.probe.format)
    );
    assert_eq!(
        provenance.host_mode.value(),
        Some(&PluginHostMode::OutOfProcess)
    );
    assert_eq!(
        provenance.artifact.value(),
        Some(&PluginArtifactIdentity::BinarySha256(
            fixture.probe.sha256.clone()
        )),
        "loaded ABI artifact differs from the resolved and staged fixture"
    );
    let evidence = json!({
        "generation": generation,
        "processor": endpoint.processor.to_tagged(),
        "handle": [endpoint.handle.slot(), endpoint.handle.generation()],
        "instance": provenance.instance.value().unwrap().token,
        "descriptor": provenance.descriptor.value().unwrap().id,
        "loaded_fixture_hash_match": true,
        "adapter_revision": provenance.adapter_revision.value().unwrap(),
        "capture_provenance": format!("{:?}", capture.provenance),
        "payload_bytes": capture.bytes.len(),
    });
    (*provenance, evidence)
}

fn boundary(report: &TransportApplicationReport) -> Value {
    json!({
        "generation": report.generation,
        "call_start": report.call_start.frame(),
        "window_frames": report.window_frames,
        "tempo_revision": report.tempo_revision,
        "commands": format!("{:?}", report.commands),
        "conversions": report.conversions.iter().map(|c| json!({
            "role": format!("{:?}", c.role),
            "beat": [c.beat.num(), i64::from(c.beat.den())],
            "media_frame": c.media.value(),
        })).collect::<Vec<_>>(),
        "loop_wraps": format!("{:?}", report.loop_wraps),
        "plan": format!("{:?}", report.plan),
    })
}

fn apply_transport(
    run: &Run,
    commands: &[TransportApplicationCommand],
    offset: Option<usize>,
) -> TransportApplicationReport {
    let report = run
        .composition
        .engine()
        .control_apply_transport(
            run.app.workspace().session().project(),
            run.processor,
            commands,
            offset.map(loop_relative),
        )
        .expect("stateful production transport window");
    assert_eq!(report.plan.degradations.len(), 0);
    assert_eq!(report.generation, run.generation);
    if let Some(offset) = offset {
        let tick = report.automation.as_ref().unwrap();
        assert_eq!(
            (tick.evaluated, tick.events, tick.dispatch_errors),
            (1, 1, 0)
        );
        assert!(!tick.gated && !tick.stale);
        let role = if offset == 0 {
            TransportConversionRole::LoopStart
        } else {
            TransportConversionRole::Automation
        };
        let conversion = report.conversions.iter().find(|c| c.role == role).unwrap();
        assert_eq!(
            conversion.media.value(),
            LOOP_START_FRAME + i64::try_from(offset).unwrap()
        );
    }
    report
}

fn event(
    run: &Run,
    report: &TransportApplicationReport,
    value: f64,
    relative: usize,
    offset: usize,
) -> Value {
    let cycles = run.composition.engine().control_drain_observations();
    let (call, frame_offset, media) = cycles
        .iter()
        .flat_map(|cycle| &cycle.observations)
        .find_map(|(target, observation)| {
            if Some(*target) == run.target
                && observation.value.map(ParamValue::get) == Some(value)
                && let DispatchStage::Dispatched {
                    call_start,
                    frame_offset,
                } = observation.stage
            {
                Some((call_start, frame_offset, observation.position.value()))
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            panic!("no dispatch of {value}; transport={report:?}; ledger={cycles:?}")
        });
    assert_eq!(call, report.call_start.frame());
    assert_eq!(frame_offset as usize, offset);
    assert_eq!(media, LOOP_START_FRAME + i64::try_from(relative).unwrap());
    let plan = run
        .composition
        .engine()
        .with_control_dispatch(|dispatch| {
            let plan = dispatch.last_plan(run.processor).unwrap();
            assert_eq!(plan.events.len(), 1);
            let planned = &plan.events[0];
            assert_eq!(planned.position.value(), media);
            let ruviform_plugin_core::EventKind::ParamValue(param) = planned.payload else {
                panic!("expected a parameter event");
            };
            assert_eq!(param.param_id.0, 0);
            assert_eq!(param.value.get(), value);
            plan.generation.get()
        })
        .unwrap();
    json!({
        "call_start": call,
        "frame_offset": frame_offset,
        "media_frame": media,
        "normalized": value,
        "plan_generation": plan,
        "reconstructed_physical_frame": call + u64::from(frame_offset),
        "expected_physical_frame": report.call_start.frame() + offset as u64,
    })
}

fn assert_pcm(pcm: &[Vec<f32>], expected_len: usize, gain: impl Fn(usize) -> f32) -> f32 {
    assert_eq!(pcm.len(), 2);
    let mut max_error = 0.0_f32;
    for (channel, samples) in pcm.iter().enumerate() {
        assert_eq!(samples.len(), expected_len);
        let input = if channel == 0 { INPUT } else { -INPUT };
        for (frame, sample) in samples.iter().copied().enumerate() {
            let expected = input * gain(frame);
            let error = (sample - expected).abs();
            assert!(
                error <= TOLERANCE,
                "PCM channel {channel} frame {frame}: expected {expected}, observed {sample}"
            );
            max_error = max_error.max(error);
        }
    }
    max_error
}

fn boundary_row(fixture: &Fixture<'_>, case: &str, window: usize, offset: usize) -> Value {
    let second_offset = usize::from(offset == 0);
    let second_relative = window + second_offset;
    let run = compose(fixture, case, window, Some([offset, second_relative]));
    let engine = run.composition.engine();
    let period = if window == 100 { 1600 } else { 4 * window };
    let commands = [
        TransportApplicationCommand::SetLoop {
            start: loop_relative(0),
            end: loop_relative(period),
        },
        TransportApplicationCommand::Seek(loop_relative(0)),
        TransportApplicationCommand::Play,
    ];
    let first = apply_transport(&run, &commands, Some(offset));
    assert_eq!(first.window_frames as usize, window);
    let first_output = run_paced_with_block_frames(engine, 1, window);
    let first_event = event(&run, &first, BEFORE, offset, offset);
    let (_, state) = capture(fixture, &run, run.generation, run.endpoint);

    let second = apply_transport(&run, &[], Some(second_relative));
    assert_eq!(
        second.call_start.frame(),
        first.call_start.frame() + window as u64
    );
    let second_output = run_paced_with_block_frames(engine, 1, window);
    let second_event = event(&run, &second, AFTER, second_relative, second_offset);
    assert!(
        second_event["plan_generation"].as_u64().unwrap()
            > first_event["plan_generation"].as_u64().unwrap()
    );
    let until_wrap = run_paced_with_block_frames(engine, period / window - 2, window);
    let wrap = apply_transport(&run, &[], None);
    assert_eq!(wrap.loop_wraps.len(), 1);
    assert_eq!(wrap.loop_wraps[0].offset, 0);
    assert_eq!(
        wrap.call_start.frame(),
        first.call_start.frame() + period as u64
    );
    let after_wrap = run_paced_with_block_frames(engine, LOOKAHEAD + 2, window);
    let span = engine
        .with_control_dispatch(|dispatch| dispatch.last_observed_span(run.processor).copied())
        .flatten()
        .expect("stateful transport observation");
    assert_eq!(span.ctx.occurrence.get(), 1);
    assert_eq!(
        span.ctx.position_ticks,
        LOOP_START_FRAME + i64::try_from((LOOKAHEAD + 1) * window).unwrap()
    );

    let mut output = first_output.pcm;
    for block in [second_output, until_wrap, after_wrap] {
        for (channel, samples) in output.iter_mut().zip(block.pcm) {
            channel.extend(samples);
        }
    }
    let latency = LOOKAHEAD * window;
    let measured: Vec<_> = output.iter().map(|c| c[latency..].to_vec()).collect();
    let max_error = assert_pcm(&measured, period + 2 * window, |frame| {
        if frame < offset {
            1.0
        } else if frame < second_relative {
            0.5
        } else {
            1.5
        }
    });
    json!({
        "verdict": "Pass",
        "reason": "stereo PCM and event timing agree across ad-hoc State and natural loop wrap",
        "processor": run.processor.to_tagged(),
        "target": run.target.unwrap().to_tagged(),
        "input": {"ppqn": PPQN, "tempo_event": [1, TEMPO], "loop_start_frame": LOOP_START_FRAME,
                  "loop_period_frames": period, "automation_relative_frames": [offset, second_relative]},
        "boundary_snapshots": [boundary(&first), boundary(&second), boundary(&wrap)],
        "event_ledger": [first_event, second_event],
        "state_between_event_windows": state,
        "observed_span": {"loop_occurrence": span.ctx.occurrence.get(), "position_frame": span.ctx.position_ticks},
        "pcm": {"expected_gains": [1.0, 0.5, 1.5], "transition_frames": [offset, second_relative],
                "latency_frames": latency, "compared_frames_per_channel": measured[0].len(),
                "observed_max_abs_error": max_error, "tolerance": TOLERANCE},
    })
}

struct DetachEvidence {
    token: EndpointDetachToken,
    pending_status: String,
    foreign_status: String,
    retired_status: String,
    finalized_status: String,
    replacement_pending_status: String,
}

fn probe_live_detach(run: &Run) -> (EndpointDetachToken, String, String) {
    let token = run
        .composition
        .engine()
        .control_endpoint_detach_token(run.processor)
        .expect("L1 endpoint must expose its detach token");
    let pending = run.composition.observer().endpoint_detach_receipt(token);
    assert_eq!(pending.token, token);
    assert_eq!(
        pending.status,
        EndpointDetachStatus::Unobserved(EndpointDetachUnobservability::ReturnPending)
    );
    let foreign_token = EndpointDetachToken::from_parts(
        token.host_run().wrapping_add(1),
        token.slot(),
        token.instance_generation(),
        token.attach_sequence(),
    );
    let foreign = run
        .composition
        .observer()
        .endpoint_detach_receipt(foreign_token);
    assert_eq!(
        foreign.status,
        EndpointDetachStatus::Unknown(EndpointDetachUnknown::ForeignToken)
    );
    (
        token,
        format!("{:?}", pending.status),
        format!("{:?}", foreign.status),
    )
}

fn probe_retired_detach(run: &Run, token: EndpointDetachToken) -> (String, String) {
    let retired = run.composition.observer().endpoint_detach_receipt(token);
    assert!(
        matches!(
            retired.status,
            EndpointDetachStatus::Success | EndpointDetachStatus::Failure(_)
        ),
        "retired endpoint receipt must close as typed success or failure, got {:?}",
        retired.status
    );
    let finalized = run
        .composition
        .observer()
        .finalize_endpoint_detach_receipt(token);
    assert_eq!(finalized.status, retired.status);
    (
        format!("{:?}", retired.status),
        format!("{:?}", finalized.status),
    )
}

fn probe_replacement_detach(run: &Run, token: EndpointDetachToken) -> String {
    let replacement = run
        .composition
        .engine()
        .control_endpoint_detach_token(run.processor)
        .expect("replacement L1 endpoint must expose its detach token");
    assert_ne!(replacement, token);
    assert_eq!(replacement.slot(), token.slot());
    assert_ne!(
        replacement.instance_generation(),
        token.instance_generation()
    );
    let receipt = run
        .composition
        .observer()
        .endpoint_detach_receipt(replacement);
    assert_eq!(
        receipt.status,
        EndpointDetachStatus::Unobserved(EndpointDetachUnobservability::ReturnPending)
    );
    format!("{:?}", receipt.status)
}

fn detach_json(evidence: &DetachEvidence) -> Value {
    json!({
        "verdict": "Pass",
        "token": {
            "host_run": evidence.token.host_run(),
            "slot": evidence.token.slot(),
            "instance_generation": evidence.token.instance_generation(),
            "attach_sequence": evidence.token.attach_sequence(),
        },
        "pending_status": evidence.pending_status,
        "foreign_status": evidence.foreign_status,
        "retired_status": evidence.retired_status,
        "finalized_status": evidence.finalized_status,
        "replacement_token_distinct": true,
        "replacement_pending_status": evidence.replacement_pending_status,
        "expired_status": "not exercised in production lifecycle; upstream bounded-retention Expired variant is preserved without Synvelis remapping",
        "rt_boundary": "query/finalize run only on the non-RT control/lifecycle plane through PluginHostFailureObserver",
    })
}

/// Uses the same live production composition and locked real ABI fixture as
/// the surrounding lifecycle scenario. The known Distributed topology below
/// comes from this fixture's factory, not from host-observed topology metadata.
#[cfg(target_os = "linux")]
fn verify_selected_vst3_preset_boundary(fixture: &Fixture<'_>, run: &Run) {
    use std::ffi::OsStr;

    use ruviform_io_file::PublishParent;
    use ruviform_plugin_vst3::preset::{PresetClassId, PresetLayout, encode_v1};
    use synvelis_app::plugin_registry::{
        ExplicitPluginArtifact, ExplicitPluginRegistry, PluginArtifactFormat,
    };
    use synvelis_app::vstpreset::Vst3PresetExportError;

    let registry = ExplicitPluginRegistry::load([ExplicitPluginArtifact {
        format: PluginArtifactFormat::Vst3,
        path: fixture.probe.path.clone(),
    }])
    .expect("the explicitly selected locked artifact is already known to the test");
    let entry = registry
        .entries()
        .iter()
        .find(|entry| entry.descriptor.id == fixture.descriptor.id)
        .unwrap();
    let session = run.app.workspace().session();
    let revision = session.revision();
    let selected = session.project().plugin_instances.instances[&run.processor].id;
    let layout = PresetLayout::Distributed;
    let class = PresetClassId([
        0x8d, 0x2f, 0x6b, 0x94, 0xa1, 0xc5, 0x3e, 0x07, 0xf4, 0xb8, 0x9d, 0x26, 0xc7, 0xe3, 0x5a,
        0x81,
    ]);
    let (live, provenance) = run
        .composition
        .capture_plugin_state(run.generation, run.endpoint)
        .unwrap();
    assert_ne!(live.bytes, [] as [u8; 0]);
    let encoded = encode_v1(&live.bytes, class, layout).unwrap();
    let preview = run
        .app
        .inspect_selected_vst3_preset(selected, entry, layout, encoded.as_slice())
        .unwrap();
    assert_eq!(preview.instance_id, selected);
    assert_eq!(preview.component_class_id, class);
    assert_eq!(preview.artifact_digest, fixture.probe.sha256);
    assert_eq!(preview.binding.graph_generation, run.generation);
    assert_eq!(preview.base_revision, revision);
    assert_eq!(Some(&preview.host_instance), provenance.instance.value());

    let dir = scratch("real-vst3-preset-refused");
    let parent = PublishParent::open_selected(&dir).unwrap();
    assert!(matches!(
        run.app.export_selected_vst3_preset(
            selected,
            entry,
            layout,
            &parent,
            OsStr::new("must-not-exist.vstpreset"),
        ),
        Err(Vst3PresetExportError::NotQuiescent)
    ));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    assert_eq!(run.app.workspace().session().revision(), revision);
    assert_eq!(
        current_endpoint(run.composition.engine(), run.processor, run.generation).handle,
        run.endpoint.handle
    );
    assert_eq!(
        run.composition
            .observer()
            .lifecycle_state(run.endpoint.handle),
        Some(LifecycleState::Processing)
    );
    let (after, _) = run
        .composition
        .capture_plugin_state(run.generation, run.endpoint)
        .unwrap();
    assert_eq!(after.bytes, live.bytes);
    drop(parent);
    std::fs::remove_dir(dir).unwrap();
    println!(
        "synvelis-vstpreset-real-vst3 inspection=Pass processing-export-refusal=Pass quiescent-export=NotRun"
    );
}

fn capture_lifecycle_initial(fixture: &Fixture<'_>, run: &Run) -> (PluginProvenance, Value) {
    let state = capture(fixture, run, run.generation, run.endpoint);
    #[cfg(target_os = "linux")]
    if fixture.probe.format == "vst3" {
        verify_selected_vst3_preset_boundary(fixture, run);
    }
    state
}

fn lifecycle_row(fixture: &Fixture<'_>, case: &str, window: usize) -> Value {
    let mut run = compose(fixture, case, window, None);
    let engine = run.composition.engine();
    let (before, initial_state) = capture_lifecycle_initial(fixture, &run);
    let (detach_token, pending_status, foreign_status) = probe_live_detach(&run);
    let session = run.app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::RemoveProcessor {
                processor_id: run.processor,
            },
            session.revision(),
        )
        .unwrap();
    let (unloaded, _) = activate_generation_paced(engine, "unload activation");
    assert!(unloaded > run.generation);
    assert!(engine.plugin_state_handles(unloaded).is_empty());
    assert!(engine.plugin_state_handles(run.generation).is_empty());
    assert_eq!(
        run.composition
            .observer()
            .lifecycle_state(run.endpoint.handle),
        None
    );
    let (retired_status, finalized_status) = probe_retired_detach(&run, detach_token);
    for generation in [run.generation, unloaded] {
        assert!(matches!(
            run.composition
                .capture_plugin_state(generation, run.endpoint),
            Err(HostError::InvalidHandle)
        ));
    }
    let delivery = engine.control_apply_transport(
        run.app.workspace().session().project(),
        run.processor,
        &[TransportApplicationCommand::Play],
        Some(loop_relative(1)),
    );
    assert_eq!(engine.control_frame_base(), None);
    assert!(
        matches!(delivery, Err(TransportApplicationError::NoFrameBase)),
        "{delivery:?}"
    );

    assert!(run.app.workspace_mut().session_mut().undo().unwrap());
    let (reattached, _) = activate_generation_paced(engine, "reattach activation");
    assert!(reattached > unloaded);
    let replacement = current_endpoint(engine, run.processor, reattached);
    assert_ne!(replacement.handle, run.endpoint.handle);
    let replacement_pending_status = probe_replacement_detach(&run, detach_token);
    assert!(engine.plugin_state_handles(unloaded).is_empty());
    assert!(engine.plugin_state_handles(run.generation).is_empty());
    for (generation, endpoint) in [(reattached, run.endpoint), (run.generation, replacement)] {
        assert!(matches!(
            run.composition.capture_plugin_state(generation, endpoint),
            Err(HostError::InvalidHandle)
        ));
    }
    assert_eq!(
        run.composition
            .observer()
            .lifecycle_state(run.endpoint.handle),
        None
    );
    let (after, replacement_state) = capture(fixture, &run, reattached, replacement);
    assert_ne!(before.instance, after.instance);
    assert_eq!(before.descriptor, after.descriptor);
    assert_eq!(before.artifact, after.artifact);
    assert_eq!(before.abi, after.abi);
    assert_eq!(before.host_mode, after.host_mode);
    assert_eq!(before.adapter_revision, after.adapter_revision);
    let output = run_paced_with_block_frames(engine, LOOKAHEAD + 2, window);
    let tail: Vec<_> = output
        .pcm
        .iter()
        .map(|c| c[LOOKAHEAD * window..].to_vec())
        .collect();
    let max_error = assert_pcm(&tail, 2 * window, |_| 1.0);
    json!({
        "verdict": "Pass",
        "reason": "only the active binding can capture State; retired processor transport is rejected",
        "order": ["State", "RemoveProcessor", "observe activation and old handle retirement", "reject delivery",
                  "undo RemoveProcessor", "observe new activation", "reject stale binding pairs", "State", "Process"],
        "initial_state": initial_state,
        "unloaded_generation": unloaded,
        "replacement_state": replacement_state,
        "unload_rejection": {"state": "InvalidHandle", "transport": format!("{delivery:?}")},
        "wrong_old_generation_deliveries": 0,
        "wrong_old_instance_deliveries": 0,
        "replacement_pcm_max_abs_error": max_error,
        "endpoint_object_detach_receipt": detach_json(&DetachEvidence {
            token: detach_token,
            pending_status,
            foreign_status,
            retired_status,
            finalized_status,
            replacement_pending_status,
        })
    })
}

fn evidence_row(
    fixture: &Fixture<'_>,
    case: &str,
    window: usize,
    requested: Option<(&str, usize)>,
    valid: Option<usize>,
    row: &Value,
) -> Value {
    let format = fixture.probe.format;
    let executed = valid.is_some() || requested.is_none();
    let mut evidence = json!({
        "schema": "tim03-l1-stateful-boundary/v1",
        "case_id": case,
        "production_run_id": executed.then_some(case),
        "format": format,
        "test": format!("tim03_l1_stateful_boundary::{format}_stateful_boundary"),
        "window_frames": window,
        "requested_offset": requested.map(|(label, frames)| json!({"label": label, "frames": frames})),
        "valid_offset": valid,
        "artifacts": fixture.artifacts,
        "surface": ["compose_routing_engine_with_state_capture", "ProjectOp", "control_apply_transport",
                    "capture_plugin_state", "SessionRoutingEngine::run"],
    });
    evidence
        .as_object_mut()
        .unwrap()
        .extend(row.as_object().unwrap().clone());
    evidence
}

fn exercise(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    assert!(
        env::var_os("SYNVELIS_TIM03_L1_PLUGIN_DIR").is_none(),
        "the runner must load the verified sibling, not an inherited directory override"
    );
    let runner = PathBuf::from(runner_program(runner_env, runner_stem));
    let staged = stage_fixture_sibling(probe, &runner);
    let runner_facts = file_facts(&runner);
    let staged_facts = file_facts(&staged);
    assert_eq!(staged_facts.1, probe.sha256);
    let facts = |path: &Path, facts: &(u64, String)| json!({"path": path, "size": facts.0, "sha256": facts.1});
    let fixture = Fixture {
        probe,
        descriptor: descriptor_named(probe, FIXTURE),
        artifacts: json!({
            "runner": facts(&runner, &runner_facts),
            "fixture": facts(&probe.path, &file_facts(&probe.path)),
            "staged_fixture": facts(&staged, &staged_facts),
            "resolved_staged_hash_match": true,
            "ruviform_resolved_revision": ruviform_revision(),
        }),
        runner,
    };
    assert_eq!(fixture.artifacts["fixture"]["sha256"], probe.sha256);
    let mut positives = 0;
    let mut rows = Vec::new();
    for window in [100, 128, 256] {
        for (label, offset) in [("0", 0), ("1", 1), ("100", 100), ("last", window - 1)] {
            let case = format!("{}-w{window}-offset-{label}", probe.format);
            let valid = (offset < window).then_some(offset);
            let row = if valid.is_some() {
                positives += 1;
                boundary_row(&fixture, &case, window, offset)
            } else {
                json!({"verdict": "NotRun", "reason": "OffsetOutOfWindow", "clamped": false})
            };
            rows.push(evidence_row(
                &fixture,
                &case,
                window,
                Some((label, offset)),
                valid,
                &row,
            ));
        }
    }
    let window = 256;
    let case = format!("{}-w{window}-state-unload-reattach", probe.format);
    rows.push(evidence_row(
        &fixture,
        &case,
        window,
        None,
        None,
        &lifecycle_row(&fixture, &case, window),
    ));
    assert_eq!(positives, 11);
    assert_eq!(
        file_facts(&fixture.runner),
        runner_facts,
        "runner changed during verification"
    );
    assert_eq!(
        file_facts(&staged),
        staged_facts,
        "staged fixture changed during verification"
    );
    for row in rows {
        println!("tim03-l1-stateful-boundary-row {row}");
    }
    println!("tim03-l1-stateful-boundary-complete {}", probe.format);
}

#[test]
#[ignore = "artifact-dependent L1 lane: run `mise run test-tim03-stateful-boundary`"]
fn vst3_stateful_boundary() {
    let (probe, _library) = load_vst3();
    exercise(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: run `mise run test-tim03-stateful-boundary`"]
fn clap_stateful_boundary() {
    let (probe, _library) = load_clap();
    exercise(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

//! TIM-03 production real-ABI automation/frame-offset finite matrix.
//!
//! The matrix uses only the production project/automation path,
//! production composition, and `control_apply_transport`'s automation
//! tick. It never calls a plugin endpoint directly, never supplies a
//! caller-owned `TransportInfo`, and never seeds the child runner.
//! Cells the production automation model cannot express are reported as
//! unsupported instead of being replaced by fake evidence.

mod common;

use std::env;
use std::path::PathBuf;

use common::tim03_l1::*;
use ruviform_media_core::{InBlockTransportSupport, ScheduleBudget};
use ruviform_plugin_core::EventKind;
use ruviform_plugin_host::OutOfProcessSpec;
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::compose_routing_engine_with_out_of_process_and_boundaries;
use synvelis_app::engine::TransportApplicationCommand;
use synvelis_app::{ProductOutOfProcessPlugin, SynvelisApp};
use synvelis_player::{BoundaryDeclaration, TimingPrecision};
use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange, ConflictPolicy,
    ControlOwner, Interpolation, ParamMapping, ParameterRole, ParameterTargetId, ProcessorId,
    ProjectOp, TargetCapability, ValueKind,
};

const LOOKAHEAD_BLOCKS: usize = 2;
const FRAMES_PER_BEAT_AT_120BPM: i64 = 24_000;
const FIRST_NORMALIZED: f64 = 0.25;
const SECOND_NORMALIZED: f64 = 0.75;
const FIRST_GAIN: f32 = 0.5;
const SECOND_GAIN: f32 = 1.5;

fn beat_for_frame(frame: i64) -> BeatPoint {
    BeatPoint::new(frame, u32::try_from(FRAMES_PER_BEAT_AT_120BPM).unwrap()).unwrap()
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

fn add_matrix_target(
    controller: &mut synvelis_project::ProjectController,
    processor: ProcessorId,
    first_frame: i64,
    second_frame: i64,
) -> ParameterTargetId {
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
                range: BeatRange::try_new(BeatPoint::ZERO, beat_for_frame(48_000)).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![
                    AutomationPoint {
                        pos: beat_for_frame(first_frame),
                        value: FIRST_NORMALIZED,
                    },
                    AutomationPoint {
                        pos: beat_for_frame(second_frame),
                        value: SECOND_NORMALIZED,
                    },
                ],
            },
            policy: ConflictPolicy::Replace,
        },
    );
    target
}

fn build_matrix_project(
    app: &mut SynvelisApp,
    root: &std::path::Path,
    descriptor: &str,
    first_frame: i64,
    second_frame: i64,
) -> (ProcessorId, ParameterTargetId) {
    let controller = app.workspace_mut().session_mut().controller_mut();
    let (_, strip, lane) = add_track_strip(controller);
    let processor = insert_gain_processor(controller, strip, descriptor);
    let target = add_matrix_target(controller, processor, first_frame, second_frame);
    let imported = import_constant_stereo(controller, root);
    add_clip(
        controller,
        lane,
        imported.commit.source_id,
        0,
        FIRST_CLIP_END,
        0,
    );
    (processor, target)
}

fn plan_snapshot(
    engine: &synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
) -> Vec<Value> {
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

fn tick_evidence(report: &synvelis_app::engine::TransportApplicationReport) -> Value {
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

fn compare_measurement_tail(
    report: &synvelis_player::driver::PlayReport,
    transport_head: u64,
    window: usize,
    first_offset: usize,
    second_offset: usize,
) -> Value {
    assert_eq!(report.pcm.len(), 2);
    assert_eq!(report.pcm[0].len(), report.pcm[1].len());
    let head = usize::try_from(transport_head).unwrap();
    let expected_len = head + 4 * window;
    assert_eq!(
        report.pcm[0].len(),
        expected_len,
        "aggregate must cover activation, two measured physical blocks, and the two-block L1 flush"
    );
    let start = head + LOOKAHEAD_BLOCKS * window;
    let end = start + 2 * window;
    let mut compared_frames = 0_usize;
    let mut max_left_diff = 0.0_f32;
    let mut max_right_diff = 0.0_f32;
    for block in 0..2_usize {
        for in_block in 0..window {
            let gain = if block == 0 {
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
            let index = start + block * window + in_block;
            let expected_left = INPUT * gain;
            let expected_right = -INPUT * gain;
            let left_diff = (report.pcm[0][index] - expected_left).abs();
            let right_diff = (report.pcm[1][index] - expected_right).abs();
            max_left_diff = max_left_diff.max(left_diff);
            max_right_diff = max_right_diff.max(right_diff);
            assert!(
                left_diff <= TOLERANCE && right_diff <= TOLERANCE,
                "PCM mismatch at output frame {index} (measurement block {block}, in-block {in_block}): \
                 observed=({},{}) expected=({expected_left},{expected_right})",
                report.pcm[0][index],
                report.pcm[1][index]
            );
            compared_frames += 1;
        }
    }
    json!({
        "law": "test_gain sample-accurate gain law: neutral normalized automation value n maps linearly to plain gain n*2; the event's own frame and later frames use the new gain",
        "host_normalized_values": [FIRST_NORMALIZED, SECOND_NORMALIZED],
        "plain_gains": [FIRST_GAIN, SECOND_GAIN],
        "input": {"left": INPUT, "right": -INPUT},
        "measurement_output_range": {"start": start, "end": end},
        "measured_physical_blocks": [
            {"block": 0, "initial_gain": 1.0, "event_offset": first_offset, "post_event_gain": FIRST_GAIN},
            {"block": 1, "initial_gain": FIRST_GAIN, "event_offset": second_offset, "post_event_gain": SECOND_GAIN},
        ],
        "compared_frames_per_channel": compared_frames,
        "compared_channel_samples": compared_frames * 2,
        "max_abs_diff": {"left": max_left_diff, "right": max_right_diff},
        "tolerance": TOLERANCE,
        "exclusion_rule": "the activation/lookahead/transport-chase prefix before the two measurement blocks is excluded; every sample of the two measurement blocks is compared. The exclusion is not used to hide a transition: both block-local transition offsets are inside the compared tail.",
    })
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

#[expect(clippy::too_many_lines)] // sequential real-ABI matrix row scenario
fn exercise_positive_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    artifacts: &Value,
    window: usize,
    label: &str,
    first_offset: usize,
) -> Value {
    let second_offset = usize::from(first_offset == 0);
    let first_media = i64::try_from(first_offset).unwrap();
    let second_media = i64::try_from(window + second_offset).unwrap();
    let root = scratch(&format!(
        "{}-automation-matrix-W{window}-O{first_offset}",
        probe.format
    ));
    std::fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        format!("tim03-l1-automation-matrix-W{window}-O{first_offset}"),
    ));
    let (processor, target) =
        build_matrix_project(&mut app, &root, probe.gain.id, first_media, second_media);
    let engine = compose_routing_engine_with_out_of_process_and_boundaries(
        &mut app,
        session_config_with_block_frames(root.join("media"), window),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(probe.gain, runner.clone()),
            params: vec![gain_param()],
        }],
        vec![(processor, boundary_declaration())],
    )
    .expect("production L1 gain route registration");
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: format!("tim03-l1-automation-matrix-W{window}-O{first_offset}"),
            },
            revision,
        )
        .unwrap();

    let (generation, activation) =
        activate_generation_paced(&engine, "automation matrix generation activation");
    assert_eq!(engine.control_generation(), Some(generation));
    assert_eq!(engine.control_frame_base(), Some(frame_base()));

    let project = app.workspace().session().project();
    let first = engine
        .control_apply_transport(
            project,
            processor,
            &[
                TransportApplicationCommand::Seek(BeatPoint::ZERO),
                TransportApplicationCommand::Play,
            ],
            Some(beat_for_frame(first_media)),
        )
        .expect("initial transport plus automation application");
    let first_tick = tick_evidence(&first);
    let first_plan = plan_snapshot(&engine, processor);
    let first_head = first.call_start.frame();
    assert_eq!(first_head, activation.frames);
    let first_run = run_paced_with_block_frames(&engine, 1, window);
    let mut cycles = engine.control_drain_observations();

    let second = engine
        .control_apply_transport(project, processor, &[], Some(beat_for_frame(second_media)))
        .expect("second ordered automation application");
    let second_tick = tick_evidence(&second);
    let second_plan = plan_snapshot(&engine, processor);
    let first_plan_generation = first_plan[0]["plan_generation"].as_u64().unwrap();
    let second_plan_generation = second_plan[0]["plan_generation"].as_u64().unwrap();
    assert!(second_plan_generation > first_plan_generation);
    let second_head = second.call_start.frame();
    assert_eq!(second_head, first_head + window as u64);
    let second_run = run_paced_with_block_frames(&engine, 1, window);
    cycles.extend(engine.control_drain_observations());
    let flush = run_paced_with_block_frames(&engine, LOOKAHEAD_BLOCKS, window);
    cycles.extend(engine.control_drain_observations());

    let (first_call, first_frame_offset, first_position) =
        find_dispatched(&cycles, target, FIRST_NORMALIZED);
    let (second_call, second_frame_offset, second_position) =
        find_dispatched(&cycles, target, SECOND_NORMALIZED);
    assert_eq!(first_call, first_head);
    assert_eq!(first_frame_offset, u32::try_from(first_offset).unwrap());
    assert_eq!(first_position, first_media);
    assert_eq!(second_call, second_head);
    assert_eq!(second_frame_offset, u32::try_from(second_offset).unwrap());
    assert_eq!(second_position, second_media);

    let mut pcm = activation;
    append_play_report(&mut pcm, first_run);
    append_play_report(&mut pcm, second_run);
    append_play_report(&mut pcm, flush);
    let pcm_evidence =
        compare_measurement_tail(&pcm, first_head, window, first_offset, second_offset);

    json!({
        "schema": "tim03-l1-automation-frame-matrix/v1",
        "case_id": format!("{}-w{}-offset-{}-ordered-pair", probe.format, window, label),
        "test": format!("tim03_l1_automation_frame_matrix::{}_automation_frame_matrix", probe.format),
        "format": probe.format,
        "verdict": "Pass",
        "reason": Value::Null,
        "environment": {"os": env::consts::OS, "arch": env::consts::ARCH},
        "artifacts": artifacts.clone(),
        "production_wiring": {
            "seam": "compose_routing_engine_with_out_of_process_and_boundaries",
            "automation_path": "ProjectOp::AddParameterTarget/AddAutomationLane/WriteAutomationRegion + control_apply_transport automation tick",
            "generation": generation,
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
        "automation_model": {
            "interpolation": "Step",
            "source_events": [
                {"sequence": 0, "media_frame": first_media, "beat": format!("{}/{}", beat_for_frame(first_media).num(), beat_for_frame(first_media).den()), "normalized": FIRST_NORMALIZED},
                {"sequence": 1, "media_frame": second_media, "beat": format!("{}/{}", beat_for_frame(second_media).num(), beat_for_frame(second_media).den()), "normalized": SECOND_NORMALIZED},
            ],
            "ordering_positive_shape": "two same-parameter events in consecutive process windows; the second control application happens only after the first event's window was observed",
            "same_window_multi_event_positive": false,
            "same_window_multi_event_reason": "the production automation tick evaluates one scalar value per target per tick and ParamDispatch installs one live plan wholesale; this matrix does not fake same-window multi-event automation",
        },
        "transport_coexistence": {
            "kind": "head-public-transport-command",
            "initial_commands": ["Seek(0)", "Play"],
            "initial_call_start": first_head,
            "second_call_start": second_head,
            "first_window_frames": first.window_frames,
            "second_window_frames": second.window_frames,
            "coexistence_scope": "automation non-interference with the public head transport batch only",
            "limit": "test_gain does not consume TransportInfo; this row is not evidence for interior transport ordering or plugin-side transport precision",
        },
        "control_ticks": {"first": first_tick, "second": second_tick},
        "plan_snapshots": {"first": first_plan, "second": second_plan},
        "control_ledger": {
            "first": {
                "position_frame": first_position,
                "call_start": first_call,
                "frame_offset": first_frame_offset,
                "reconstructed_physical_frame": first_call + u64::from(first_frame_offset),
                "expected_physical_frame": first_head + first_offset as u64,
                "block_index": first_call / window as u64,
                "dispatch_stage": "Dispatched",
            },
            "second": {
                "position_frame": second_position,
                "call_start": second_call,
                "frame_offset": second_frame_offset,
                "reconstructed_physical_frame": second_call + u64::from(second_frame_offset),
                "expected_physical_frame": second_head + second_offset as u64,
                "block_index": second_call / window as u64,
                "dispatch_stage": "Dispatched",
            },
            "ordering_judged_in_ledger_and_pcm": true,
            "source_sequence_judgment": "automation region source order 0 then 1 is applied through separate production control applications; each installed single-event plan carries transport-plan source_sequence 0, while increasing plan generations, ordered call_start values, and PCM gain transitions establish the production ordering",
        },
        "pcm_oracle": pcm_evidence,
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
        "schema": "tim03-l1-automation-frame-matrix/v1",
        "case_id": format!("{}-w{}-offset-{}-invalid", probe.format, window, label),
        "test": format!("tim03_l1_automation_frame_matrix::{}_automation_frame_matrix", probe.format),
        "format": probe.format,
        "verdict": "NotRun",
        "reason": "invalid-out-of-window-honest-negative: requested offset equals the window length and therefore denotes the next block head, not an in-window frame offset",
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
    })
}

fn unsupported_model_rows(probe: &FixtureProbe, artifacts: &Value, window: usize) -> Vec<Value> {
    [
        ("same-instant-duplicate", "same-parameter duplicate events at one instant"),
        ("same-window-ordered-events", "multiple same-parameter automation events at distinct offsets inside one process window"),
    ]
    .into_iter()
    .map(|(id, meaning)| {
        json!({
            "schema": "tim03-l1-automation-frame-matrix/v1",
            "case_id": format!("{}-w{}-{}", probe.format, window, id),
            "test": format!("tim03_l1_automation_frame_matrix::{}_automation_frame_matrix", probe.format),
            "format": probe.format,
            "verdict": "Unsupported",
            "reason": format!("production automation model cannot express {meaning}: one automation tick evaluates one scalar value per target, one plugin param can be owned by only one target, and each dispatch installs one live plan wholesale"),
            "environment": {"os": env::consts::OS, "arch": env::consts::ARCH},
            "artifacts": artifacts.clone(),
            "block_geometry": {
                "window_frames": window,
                "last_label_interpretation": "last = W-1",
                "classification": "unsupported-by-current-production-automation-model",
                "fake_evidence_promoted": false,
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
                println!("tim03-l1-automation-frame-matrix-row {row}");
            } else {
                let row = invalid_offset_row(probe, &artifacts, window, label, offset);
                invalid += 1;
                println!("tim03-l1-automation-frame-matrix-row {row}");
            }
        }
        for row in unsupported_model_rows(probe, &artifacts, window) {
            unsupported += 1;
            println!("tim03-l1-automation-frame-matrix-row {row}");
        }
    }
    assert_eq!(positive, 11);
    assert_eq!(invalid, 1);
    assert_eq!(unsupported, 6);
    println!(
        "tim03-l1-automation-frame-matrix-summary {}",
        json!({
            "schema": "tim03-l1-automation-frame-matrix-summary/v1",
            "format": probe.format,
            "positive_rows": positive,
            "invalid_not_run_rows": invalid,
            "unsupported_rows": unsupported,
            "zero_test": false,
            "all_rows_ignored_or_skipped": false,
            "natural_loop_rows": 0,
            "head_transport_coexistence_rows": positive,
            "transport_evidence_limit": "test_gain does not consume TransportInfo; rows prove automation/frame-offset non-interference only",
            "not_run": [
                "TIM-04 state", "precision certification", "arbitrary interior command scheduling",
                "GUI-L2/EXT-L3", "macOS/Linux runtime", "3OS CI", "AudioLens cross-consumer"
            ],
        })
    );
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-tim03-automation-frame-matrix`)"]
fn vst3_automation_frame_matrix() {
    let (probe, _library) = load_vst3();
    exercise_format(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-tim03-automation-frame-matrix`)"]
fn clap_automation_frame_matrix() {
    let (probe, _library) = load_clap();
    exercise_format(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

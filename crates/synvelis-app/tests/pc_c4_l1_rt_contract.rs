//! PC-C4 L1 RT allocation-free/non-blocking contract (synvelis#101).
//!
//! This dedicated integration test drives the production out-of-process
//! composition route with the ruviform#630 `test_gain` VST3/CLAP fixtures.
//! The measured window is the warm steady-state host-side production pump:
//! prefetched clip-input feeding, runtime graph processing, plugin-node
//! control consumption/parameter event dispatch, L1 submit/result handling, and
//! activation observation. Non-RT orchestration (project editing, host
//! construction, spawning, artifact staging, control batch authoring, and
//! report draining) is outside the window. Wall-clock duration is never a
//! verdict input.

mod common;

use std::alloc::System;
use std::fs;
use std::path::{Path, PathBuf};

use common::tim03_l1::*;
use ruviform_media_core::MediaTime;
use ruviform_plugin_core::{ParamFlags, ParamWriteMeans};
use ruviform_plugin_host::OutOfProcessSpec;
use ruviform_ui::BackendReport;
use serde_json::json;
use stats_alloc::{INSTRUMENTED_SYSTEM, Stats, StatsAlloc};
use synvelis_app::composition::compose_routing_engine_with_out_of_process_and_boundaries_observed;
use synvelis_app::{ProductOutOfProcessPlugin, SessionRoutingEngine, SynvelisApp};
use synvelis_player::driver::{PlayReport, PumpPolicy};
use synvelis_player::{FastControlBlockKind, FastControlOutcome, FastControlWrite};
use synvelis_project::{
    AutomationTimeScope, ControlOwner, ParamMapping, ParameterRole, ParameterTargetId, ProcessorId,
    Project, ProjectController, ProjectOp, ProjectRevision, TargetCapability, ValueKind,
};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const WARMUP_PACED_BLOCKS: usize = 16;
// The leading blocks also drain the test harness's PCM capture growth:
// `run_observed` allocates its capture before the run but cloned channel
// vectors grow geometrically inside the first blocks. Starting the window
// after the final growth point keeps that test-harness storage outside the
// production measurement instead of subtracting allocations after the fact.
const MEASUREMENT_LEADING_BLOCKS: usize = 40;
const MEASUREMENT_TOTAL_BLOCKS: usize = 64;
const MEASURED_BLOCKS: usize = MEASUREMENT_TOTAL_BLOCKS - MEASUREMENT_LEADING_BLOCKS;
const STRESS_ROUNDS: usize = 12;
const STRESS_BLOCKS_PER_ROUND: usize = 8;
const CONTROL_WRITE_VALUE: f64 = 0.25;
const STRESS_WRITE_VALUE: f64 = 0.35;
const QUEUE_PROBE_WRITES: usize = 160;
const CLIP_INPUT_FRAMES: u64 = 32_768;
// The RT consumer measurement deliberately excludes non-RT decode/producer
// pumping. This enlarged test-fixture ring is pre-filled before the unpaced run
// (during activation, warm-up, and the paced oracle) so the whole 64-block
// run consumes real clip input without invoking the non-RT producer inside
// the allocation window. It is measurement geometry only; the ClipPlayer RT
// path under test is the production one.
const CLIP_PREFETCH_BLOCKS: usize = 80;

fn add_gain_target(
    controller: &mut ProjectController,
    processor: ProcessorId,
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
                flags_bits: ParamFlags::AUTOMATABLE.bits(),
                min_value: 0.0,
                max_value: 2.0,
                default_value: 1.0,
            }),
            base: 1.0,
        },
    );
    controller
        .live()
        .control
        .targets
        .values()
        .find(|target| target.owner == ControlOwner::Processor(processor))
        .unwrap()
        .id
}

fn build_project(
    app: &mut SynvelisApp,
    root: &Path,
    descriptor: &str,
) -> (ProcessorId, ParameterTargetId) {
    let controller = app.workspace_mut().session_mut().controller_mut();
    let (_, strip, lane) = add_track_strip(controller);
    let processor = insert_gain_processor(controller, strip, descriptor);
    let target = add_gain_target(controller, processor);
    let imported = import_constant_stereo_frames(
        controller,
        root,
        usize::try_from(CLIP_INPUT_FRAMES).unwrap(),
    );
    add_clip(
        controller,
        lane,
        imported.commit.source_id,
        0,
        CLIP_INPUT_FRAMES,
        0,
    );
    (processor, target)
}

fn direct_pump(engine: &SessionRoutingEngine, blocks: usize) -> PlayReport {
    engine
        .with_probe_bridge(|bridge| {
            bridge
                .engine_mut()
                .run_observed(blocks, PumpPolicy::Every(1), &mut |_| {})
        })
        .expect("direct production pump")
}

struct AllocationMeasurement {
    stats: Stats,
    report: PlayReport,
}

fn measure_allocation_window(engine: &SessionRoutingEngine) -> AllocationMeasurement {
    let mut seen = 0_usize;
    let mut start = None;
    let mut end = None;
    let report = engine
        .with_probe_bridge(|bridge| {
            bridge.engine_mut().run_observed(
                MEASUREMENT_TOTAL_BLOCKS,
                PumpPolicy::Every(0),
                &mut |_| {
                    seen += 1;
                    if seen == MEASUREMENT_LEADING_BLOCKS {
                        start = Some(INSTRUMENTED_SYSTEM.stats());
                    }
                    if seen == MEASUREMENT_TOTAL_BLOCKS {
                        end = Some(INSTRUMENTED_SYSTEM.stats());
                    }
                },
            )
        })
        .expect("measured production pump");
    let start = start.expect("measurement window start");
    let end = end.expect("measurement window end");
    AllocationMeasurement {
        stats: end - start,
        report,
    }
}

fn measured_pcm_evidence(report: &PlayReport) -> serde_json::Value {
    let left = &report.pcm[0];
    let right = &report.pcm[1];
    let mut clip_input = 0_usize;
    let mut silent = 0_usize;
    for block in MEASUREMENT_LEADING_BLOCKS..MEASUREMENT_TOTAL_BLOCKS {
        let start = block * BLOCK_FRAMES;
        let end = start + BLOCK_FRAMES;
        if left[start..end]
            .iter()
            .chain(&right[start..end])
            .all(|sample| sample.abs() <= TOLERANCE)
        {
            silent += 1;
        } else {
            clip_input += 1;
        }
    }
    assert_eq!(
        silent, 0,
        "clip-input production pump produced a silent measured block"
    );
    json!({
        "input": "constant stereo media clip — prefetched before the measured window; non-RT decode/producer pumping stays outside it",
        "measured_block_classes": {
            "non_silent_clip_input_or_passthrough": clip_input,
            "silent": silent,
        },
        "delivery_oracle": "separate paced control-ledger oracle below; PCM gain oracle intentionally not claimed because the unpaced L1 measurement legitimately exercises late-result passthrough",
    })
}

fn counter_json(snapshot: ruviform_plugin_host::AudioCounterSnapshot) -> serde_json::Value {
    json!({
        "dropped_submits": snapshot.dropped_submits,
        "dropped_submits_slot_busy": snapshot.dropped_submits_slot_busy,
        "dropped_submits_chan_full": snapshot.dropped_submits_chan_full,
        "passthrough_submits": snapshot.passthrough_submits,
        "results_failed_observed": snapshot.results_failed_observed,
        "results_dropped": snapshot.results_dropped,
    })
}

fn outcome_name(outcome: FastControlOutcome) -> &'static str {
    match outcome {
        FastControlOutcome::Delivered => "Delivered",
        FastControlOutcome::Queued { .. } => "Queued",
        FastControlOutcome::Blocked(FastControlBlockKind::QueueFull) => "Blocked(QueueFull)",
        FastControlOutcome::Blocked(_) => "Blocked(other)",
    }
}

fn write_control(
    engine: &SessionRoutingEngine,
    project: &Project,
    revision: ProjectRevision,
    target: ParameterTargetId,
    value: f64,
    position: i64,
) -> FastControlOutcome {
    engine
        .control_fast_control(
            project,
            FastControlWrite {
                target,
                value,
                means: ParamWriteMeans::TimedEvent,
                position: MediaTime::new(position, frame_base()),
                project_revision: revision,
                transport_generation: None,
            },
        )
        .expect("attached production control surface")
}

fn control_write_at_current_revision(
    app: &SynvelisApp,
    engine: &SessionRoutingEngine,
    target: ParameterTargetId,
    value: f64,
    position: i64,
) -> FastControlOutcome {
    let revision = app.workspace().session().revision();
    let project = app.workspace().session().project();
    write_control(engine, project, revision, target, value, position)
}

const ORACLE_VALUE: f64 = 0.625;
const ORACLE_POSITION: i64 = 1_024;
const ORACLE_RUN_BLOCKS: usize = 8;

struct QueueProbeResult {
    delivered: usize,
    queued: usize,
    full_at: Option<usize>,
}

// Bounded control-queue evidence is collected before activation: the
// production surface queues inactive-generation writes through its
// capacity-checked `enqueue` path. These queued intents are never drained
// by this test (no control tick), so they cannot perturb the later RT
// measurement; activation, warm-up, and all allocation-sensitive work
// still happen after this non-RT setup probe.
fn queue_probe(
    app: &SynvelisApp,
    engine: &SessionRoutingEngine,
    target: ParameterTargetId,
) -> QueueProbeResult {
    let mut delivered = 0_usize;
    let mut queued = 0_usize;
    let mut full_at = None;
    let mut other_blocks = 0_usize;
    for index in 0..QUEUE_PROBE_WRITES {
        let outcome = control_write_at_current_revision(
            app,
            engine,
            target,
            CONTROL_WRITE_VALUE,
            10_000 + i64::try_from(index).unwrap(),
        );
        match outcome {
            FastControlOutcome::Delivered => delivered += 1,
            FastControlOutcome::Queued { .. } => queued += 1,
            FastControlOutcome::Blocked(FastControlBlockKind::QueueFull) => {
                full_at = Some(index);
                break;
            }
            FastControlOutcome::Blocked(_) => other_blocks += 1,
        }
    }
    assert_eq!(
        other_blocks, 0,
        "unexpected typed control block during pre-activation queue probe"
    );
    assert_eq!(delivered, 0);
    assert!(
        queued > 0,
        "pre-activation queue probe never exercised an accepted bounded control write"
    );
    assert_eq!(
        full_at,
        Some(64),
        "production fast-control queue did not refuse write 65 with QueueFull"
    );
    QueueProbeResult {
        delivered,
        queued,
        full_at,
    }
}

// Dispatch delivery oracle, deliberately outside the allocation window:
// report/ledger observation is non-RT and may allocate. This first
// delivered write also starts plugin-node transport; its applied frame is
// the transport anchor used to place the later measured write.
fn delivery_oracle(
    app: &SynvelisApp,
    engine: &SessionRoutingEngine,
    target: ParameterTargetId,
) -> (FastControlOutcome, PlayReport, u64, u32) {
    let outcome =
        control_write_at_current_revision(app, engine, target, ORACLE_VALUE, ORACLE_POSITION);
    assert!(
        matches!(outcome, FastControlOutcome::Delivered),
        "delivery-oracle write was not accepted: {outcome:?}"
    );
    let run = run_paced(engine, ORACLE_RUN_BLOCKS);
    let cycles = engine.control_drain_observations();
    let (call_start, frame_offset, position) = find_dispatched(&cycles, target, ORACLE_VALUE);
    assert_eq!(position, ORACLE_POSITION);
    (outcome, run, call_start, frame_offset)
}

fn stress_phase(
    app: &SynvelisApp,
    engine: &SessionRoutingEngine,
    target: ParameterTargetId,
    write_position: i64,
) -> Vec<serde_json::Value> {
    let mut outcomes = Vec::new();
    for round in 0..STRESS_ROUNDS {
        let _ = direct_pump(engine, STRESS_BLOCKS_PER_ROUND);
        if round == 0 || round == 5 || round == 10 {
            let outcome = control_write_at_current_revision(
                app,
                engine,
                target,
                STRESS_WRITE_VALUE,
                write_position + 4_096 + i64::try_from(round).unwrap(),
            );
            outcomes.push(json!({
                "round": round,
                "outcome": outcome_name(outcome),
            }));
            assert!(
                !matches!(outcome, FastControlOutcome::Blocked(_)),
                "control path blocked instead of remaining live during audio backpressure"
            );
        }
    }
    outcomes
}

fn wiring_json(probe: &FixtureProbe, generation: u64) -> serde_json::Value {
    json!({
        "seam": "compose_routing_engine_with_out_of_process_and_boundaries_observed",
        "canonical_composition_family": "compose_routing_engine_with_out_of_process",
        "route": "L1 OutOfProcessSpec",
        "descriptor": probe.gain.id,
        "descriptor_count": probe.descriptors.len(),
        "activation_generation": generation,
    })
}

fn artifacts_json(
    probe: &FixtureProbe,
    runner_env: &str,
    runner_path: &Path,
    staged_fixture: &Path,
) -> serde_json::Value {
    let (runner_size, runner_sha256) = file_facts(runner_path);
    let (staged_size, staged_sha256) = file_facts(staged_fixture);
    json!({
        "fixture": {
            "path": &probe.path,
            "size": fs::metadata(&probe.path).unwrap().len(),
            "sha256": &probe.sha256,
        },
        "staged_fixture": {
            "path": staged_fixture,
            "size": staged_size,
            "sha256": staged_sha256,
        },
        "runner": {
            "path": runner_path,
            "size": runner_size,
            "sha256": runner_sha256,
            "resolution_env": runner_env,
        },
        "ruviform_resolved_revision": ruviform_revision(),
    })
}

fn boundary_json() -> serde_json::Value {
    json!({
        "mechanism": "stats_alloc::INSTRUMENTED_SYSTEM global allocator in this dedicated test binary",
        "host_process_only": true,
        "warmup": {
            "activation_blocks": 2,
            "paced_blocks": WARMUP_PACED_BLOCKS,
            "leading_unpaced_blocks_inside_run": MEASUREMENT_LEADING_BLOCKS,
        },
        "measured_blocks": MEASURED_BLOCKS,
        "clip_input_fixture": {
            "frames": CLIP_INPUT_FRAMES,
            "prefetch_block_count": CLIP_PREFETCH_BLOCKS,
            "prefetch_geometry_note": "enlarged test fixture ring sustains the 64-block unpaced run; it does not change the production ClipPlayer RT path under test",
        },
        "included": [
            "RoutingEngine RT process pump",
            "ClipPlayer prefetched media input feeding",
            "plugin-node control consumption and due parameter-event dispatch",
            "L1 submit/result legs on the host caller thread",
            "routing activation observation",
        ],
        "excluded": [
            "artifact staging and child process spawn",
            "project composition and plugin instantiation",
            "control batch authoring and non-RT fast_control plan construction",
            "test PCM capture allocation/deallocation and JSON evidence writing",
            "non-RT report draining",
            "media decode and prefetch producer pumping (non-RT by upstream contract; pre-filled before the window)",
        ],
    })
}

fn nonblocking_json(
    baseline: ruviform_plugin_host::AudioCounterSnapshot,
    after_measurement: ruviform_plugin_host::AudioCounterSnapshot,
    after_stress: ruviform_plugin_host::AudioCounterSnapshot,
    stress_outcomes: &[serde_json::Value],
    probe_result: &QueueProbeResult,
) -> serde_json::Value {
    let measurement_passthrough_delta =
        after_measurement.passthrough_submits - baseline.passthrough_submits;
    let measurement_dropped_delta = after_measurement.dropped_submits - baseline.dropped_submits;
    let stress_passthrough_delta =
        after_stress.passthrough_submits - after_measurement.passthrough_submits;
    let stress_dropped_delta = after_stress.dropped_submits - after_measurement.dropped_submits;
    assert!(
        measurement_passthrough_delta + measurement_dropped_delta > 0,
        "unpaced measurement did not exercise late/missing child results or bounded submit refusal"
    );
    assert!(
        stress_dropped_delta > 0,
        "bounded stress pump did not observe a full/busy submit slot refusal"
    );
    assert!(
        stress_passthrough_delta > 0,
        "bounded stress pump did not observe a late/missing child result substitution"
    );
    json!({
        "counters": {
            "baseline": counter_json(baseline),
            "after_measurement": counter_json(after_measurement),
            "after_stress": counter_json(after_stress),
            "measurement_delta": {
                "dropped_submits": measurement_dropped_delta,
                "passthrough_submits": measurement_passthrough_delta,
            },
            "stress_delta": {
                "dropped_submits": stress_dropped_delta,
                "passthrough_submits": stress_passthrough_delta,
            },
        },
        "bounded_submit_queue": {
            "evidence": "dropped_submits increased during a fixed-count unpaced pump; upstream documents this as a busy-slot/full-channel try_push refusal, not a blocking wait",
            "stress_blocks": STRESS_ROUNDS * STRESS_BLOCKS_PER_ROUND,
            "verdict": "Pass",
        },
        "late_or_missing_child_result": {
            "evidence": "passthrough_submits increased; upstream documents this as substituted output when the expected child result is absent",
            "verdict": "Pass",
        },
        "control_liveness": {
            "outcomes_during_backpressure": stress_outcomes,
            "verdict": "Pass",
        },
        "bounded_control_queue": {
            "phase": "pre_activation_inactive_surface",
            "accepted_delivered": probe_result.delivered,
            "accepted_queued": probe_result.queued,
            "defined_queue_full_at_write_index": probe_result.full_at,
            "queue_probe_write_bound": QUEUE_PROBE_WRITES,
            "verdict": "Pass",
        },
        "wall_clock_used_as_pass_evidence": false,
        "upstream_pass_transferred": false,
    })
}

fn write_evidence_file(format: &str, evidence: &serde_json::Value) {
    let evidence_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("evidence")
        .join("sv101");
    fs::create_dir_all(&evidence_dir).unwrap();
    fs::write(
        evidence_dir.join(format!("pc-c4-l1-rt-contract-{format}.json")),
        serde_json::to_string_pretty(evidence).unwrap(),
    )
    .unwrap();
    println!(
        "pc-c4-l1-rt-contract {}",
        serde_json::to_string(evidence).unwrap()
    );
}

// The oracle's first Play anchored transport at the pre-oracle node
// cursor head (within one block; the margin below absorbs that). Place
// the measured write eight blocks after the in-run measurement leading
// edge so its due dispatch is inside the measured window.
fn measured_write_and_window(
    app: &SynvelisApp,
    engine: &SessionRoutingEngine,
    target: ParameterTargetId,
    activation_frames: u64,
    warmup_frames: u64,
    oracle_frames: u64,
) -> (i64, FastControlOutcome, AllocationMeasurement) {
    let transport_anchor = i64::try_from(activation_frames + warmup_frames).unwrap();
    let current_frame = transport_anchor + i64::try_from(oracle_frames).unwrap();
    let write_position = current_frame
        + i64::try_from((MEASUREMENT_LEADING_BLOCKS + 8) * BLOCK_FRAMES).unwrap()
        - transport_anchor;
    let write_outcome =
        control_write_at_current_revision(app, engine, target, CONTROL_WRITE_VALUE, write_position);
    assert!(
        matches!(write_outcome, FastControlOutcome::Delivered),
        "measurement write was not accepted by the active control path: {write_outcome:?}"
    );
    let allocation = measure_allocation_window(engine);
    assert_eq!(
        allocation.stats.allocations, 0,
        "host allocations in measured production pump: {:?}",
        allocation.stats
    );
    assert_eq!(
        allocation.stats.deallocations, 0,
        "host deallocations in measured production pump: {:?}",
        allocation.stats
    );
    assert_eq!(
        allocation.stats.reallocations, 0,
        "host reallocations in measured production pump: {:?}",
        allocation.stats
    );
    (write_position, write_outcome, allocation)
}

struct EvidenceInputs<'a> {
    probe: &'a FixtureProbe,
    runner_env: &'a str,
    runner_path: &'a Path,
    staged_fixture: &'a Path,
    generation: u64,
    write_position: i64,
    write_outcome: FastControlOutcome,
    stats: Stats,
    pcm_json: serde_json::Value,
    oracle_outcome: FastControlOutcome,
    oracle_call_start: u64,
    oracle_frame_offset: u32,
    non_blocking: serde_json::Value,
}

fn evidence_json(input: &EvidenceInputs) -> serde_json::Value {
    let probe = input.probe;
    json!({
        "schema": "pc-c4-l1-rt-contract/v2",
        "format": probe.format,
        "production_wiring": wiring_json(probe, input.generation),
        "artifacts": artifacts_json(probe, input.runner_env, input.runner_path, input.staged_fixture),
        "measurement_boundary": boundary_json(),
        "allocation_free": {
            "control_write": {
                "value": CONTROL_WRITE_VALUE,
                "position_frame": input.write_position,
                "outcome": outcome_name(input.write_outcome),
            },
            "stats": {
                "allocations": input.stats.allocations,
                "deallocations": input.stats.deallocations,
                "reallocations": input.stats.reallocations,
                "bytes_allocated": input.stats.bytes_allocated,
                "bytes_deallocated": input.stats.bytes_deallocated,
                "bytes_reallocated": input.stats.bytes_reallocated,
            },
            "verdict": "Pass",
        },
        "pcm_oracle": input.pcm_json,
        "control_delivery_oracle": {
            "value": ORACLE_VALUE,
            "position_frame": ORACLE_POSITION,
            "outcome": outcome_name(input.oracle_outcome),
            "call_start": input.oracle_call_start,
            "frame_offset": input.oracle_frame_offset,
            "stage": "Dispatched",
            "observation_path": "paced production SessionRoutingEngine::run + control_drain_observations outside the allocation window",
        },
        "non_blocking": input.non_blocking,
    })
}

fn exercise_format(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    let runner = runner_program(runner_env, runner_stem);
    let runner_path = PathBuf::from(&runner);
    let staged_fixture = stage_fixture_sibling(probe, &runner_path);
    let (_, staged_sha256) = file_facts(&staged_fixture);
    assert_eq!(staged_sha256, probe.sha256);

    let root = scratch(&format!("rt-contract-{}", probe.format));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "pc-c4-l1-rt-contract".to_owned(),
    ));
    let (processor, target) = build_project(&mut app, &root, probe.gain.id);
    let mut engine_config = session_config(root.join("media"));
    engine_config.prefetch.block_count = CLIP_PREFETCH_BLOCKS;
    let composition = compose_routing_engine_with_out_of_process_and_boundaries_observed(
        &mut app,
        engine_config,
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(probe.gain, runner.clone()),
            params: vec![gain_param()],
        }],
        Vec::new(),
    )
    .expect("production L1 route registration");
    let engine = composition.engine;
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "pc-c4-l1-rt-contract".into(),
            },
            revision,
        )
        .unwrap();

    let probe_result = queue_probe(&app, &engine, target);
    let (generation, activation_report) =
        activate_generation(&engine, "production activation failed");
    assert_eq!(activation_report.frames, (2 * BLOCK_FRAMES) as u64);
    assert_eq!(engine.control_generation(), Some(generation));
    let endpoint = engine
        .plugin_state_handles(generation)
        .iter()
        .find(|endpoint| endpoint.processor == processor)
        .copied()
        .expect("production generation must vend the processor plugin handle");
    let warmup = run_paced(&engine, WARMUP_PACED_BLOCKS);
    let _ = engine.control_drain_observations();
    let (oracle_outcome, oracle_run, oracle_call_start, oracle_frame_offset) =
        delivery_oracle(&app, &engine, target);
    let baseline = composition
        .failure_observer
        .audio_counters(endpoint.handle)
        .expect("L1 audio counters before measurement");

    let (write_position, write_outcome, allocation) = measured_write_and_window(
        &app,
        &engine,
        target,
        activation_report.frames,
        warmup.frames,
        oracle_run.frames,
    );
    let after_measurement = composition
        .failure_observer
        .audio_counters(endpoint.handle)
        .expect("L1 audio counters after measurement");
    let pcm_json = measured_pcm_evidence(&allocation.report);
    let stress_outcomes = stress_phase(&app, &engine, target, write_position);
    let after_stress = composition
        .failure_observer
        .audio_counters(endpoint.handle)
        .expect("L1 audio counters after stress pump");

    let non_blocking = nonblocking_json(
        baseline,
        after_measurement,
        after_stress,
        &stress_outcomes,
        &probe_result,
    );
    let evidence = evidence_json(&EvidenceInputs {
        probe,
        runner_env,
        runner_path: &runner_path,
        staged_fixture: &staged_fixture,
        generation,
        write_position,
        write_outcome,
        stats: allocation.stats,
        pcm_json,
        oracle_outcome,
        oracle_call_start,
        oracle_frame_offset,
        non_blocking,
    });
    write_evidence_file(probe.format, &evidence);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-pc-c4-l1`)"]
fn rt_pc_c4_l1_vst3_allocation_free_nonblocking_contract() {
    let (probe, _library) = load_vst3();
    exercise_format(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-pc-c4-l1`)"]
fn rt_pc_c4_l1_clap_allocation_free_nonblocking_contract() {
    let (probe, _library) = load_clap();
    exercise_format(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

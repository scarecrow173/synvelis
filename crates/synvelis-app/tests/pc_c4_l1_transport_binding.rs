//! PC-C4 L1 transport binding acceptance slice (synvelis#101, PLUG-C4-04).
//!
//! Drives the production composition seam with the ruviform#630
//! `test_gain` VST3/CLAP fixtures as typed L1 out-of-process routes and
//! mutates transport through `control_apply_transport` (`SetLoop` /
//! `Seek` / `Play` / `Stop` / `ClearLoop`) while automation and manual
//! fast writes dispatch through the same attached control surface. The
//! scoped oracle is generation consistency of the verified
//! `PluginParameterBinding`: every transport mutation must leave the
//! binding record — plugin identity, persisted instance, capability
//! generation, graph generation, node, and attach-time clock context —
//! unchanged, keep the control surface generation stable, keep the
//! observed transport spans honest about the commanded state, and
//! deliver writes only to the bound target (zero wrong-target
//! observations). `test_gain` ignores plugin-side transport, so this is
//! not a plugin transport-consumption oracle; loop/seek frame math and
//! the automation delivery law belong to the TIM-03 lanes.

mod common;

use std::fs;
use std::path::PathBuf;

use ruviform_audio_plugin_bridge::DispatchStage;
use ruviform_media_core::{
    InBlockTransportSupport, MediaTime, ScheduleBudget, TransportSpan, TransportStatus,
};
use ruviform_plugin_core::{ParamId, ParamWriteMeans};
use ruviform_plugin_host::OutOfProcessSpec;
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::compose_routing_engine_with_out_of_process_and_boundaries;
use synvelis_app::engine::{
    TransportApplicationCommand, TransportApplicationReport, TransportConversionRole,
};
use synvelis_app::{ProductOutOfProcessPlugin, SynvelisApp};
use synvelis_player::{
    BoundaryDeclaration, FastControlOutcome, FastControlWrite, PluginParameterBinding,
    TimingPrecision,
};
use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange, ConflictPolicy,
    ControlOwner, Interpolation, MappingResolution, ParamMapping, ParameterRole, ParameterTargetId,
    PluginRef, ProcessorId, ProjectController, ProjectOp, SemanticNodeRef, TargetCapability,
    ValueKind, port_capability_generation,
};

use common::tim03_l1::*;

const TEMPO_BPM_MILLI: u32 = 125_000;
const LOOP_START_FRAME: i64 = 385;
const LOOP_END_FRAME: i64 = 641;
const SEEK_FRAME: i64 = 513;
const SEEK2_FRAME: i64 = 577;
const AUTOMATION_FRAME: i64 = 545;
const AUTOMATION_VALUE: f64 = 0.375;
const FAST_VALUE: f64 = 0.25;
const AUTOMATION_PLAIN_GAIN: f32 = 0.75;
const FAST_PLAIN_GAIN: f32 = 0.5;

fn beat(num: i64, den: u32) -> BeatPoint {
    BeatPoint::new(num, den).unwrap()
}

fn loop_start_beat() -> BeatPoint {
    beat(1, 60)
}

fn loop_end_beat() -> BeatPoint {
    beat(1, 36)
}

fn seek_beat() -> BeatPoint {
    beat(1, 45)
}

fn seek_inside_loop_beat() -> BeatPoint {
    beat(1, 40)
}

fn automation_beat() -> BeatPoint {
    beat(17, 720)
}

fn boundary_declaration() -> BoundaryDeclaration {
    BoundaryDeclaration {
        precision: TimingPrecision::FrameAccurateEvents,
        in_block: InBlockTransportSupport::Unknown,
        consent: None,
        budget: ScheduleBudget::new(64, 256, 16, 4096),
    }
}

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
                flags_bits: ruviform_plugin_core::ParamFlags::AUTOMATABLE.bits(),
                min_value: 0.0,
                max_value: 2.0,
                default_value: 1.0,
            }),
            base: 1.0,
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
                range: BeatRange::try_new(beat(0, 1), beat(2, 1)).unwrap(),
                interpolation: Interpolation::Linear,
                points: vec![
                    AutomationPoint {
                        pos: beat(0, 1),
                        value: 0.25,
                    },
                    AutomationPoint {
                        pos: automation_beat(),
                        value: AUTOMATION_VALUE,
                    },
                    AutomationPoint {
                        pos: beat(1, 1),
                        value: 0.5,
                    },
                ],
            },
            policy: ConflictPolicy::Replace,
        },
    );
    target
}

fn build_project(
    app: &mut SynvelisApp,
    root: &std::path::Path,
    descriptor: &str,
) -> (ProcessorId, ParameterTargetId) {
    let controller = app.workspace_mut().session_mut().controller_mut();
    apply(
        controller,
        ProjectOp::AddTempoEvent {
            tick: 1,
            bpm_milli: TEMPO_BPM_MILLI,
        },
    );
    let (_, strip, lane) = add_track_strip(controller);
    let processor = insert_gain_processor(controller, strip, descriptor);
    let target = add_gain_target(controller, processor);
    let imported = import_constant_stereo(controller, root);
    let source = imported.commit.source_id;
    add_clip(controller, lane, source, 0, FIRST_CLIP_END, 0);
    (processor, target)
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

fn observed_span(
    engine: &synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
) -> TransportSpan {
    engine
        .with_control_dispatch(|dispatch| dispatch.last_observed_span(processor).copied())
        .flatten()
        .expect("observed transport span")
}

fn bound_record(
    engine: &synvelis_app::SessionRoutingEngine,
    target: ParameterTargetId,
) -> Option<PluginParameterBinding> {
    engine
        .with_control_dispatch(|dispatch| dispatch.binding(target))
        .flatten()
}

fn foreign_observations(
    cycles: &[synvelis_player::DispatchCycle],
    target: ParameterTargetId,
) -> usize {
    cycles
        .iter()
        .flat_map(|cycle| &cycle.observations)
        .filter(|(observed_target, _)| *observed_target != target)
        .count()
}

fn dispatched_positions(
    cycles: &[synvelis_player::DispatchCycle],
    target: ParameterTargetId,
    value: f64,
) -> Vec<i64> {
    cycles
        .iter()
        .flat_map(|cycle| &cycle.observations)
        .filter(|(observed_target, _)| *observed_target == target)
        .filter_map(|(_, observation)| {
            if observation.value.map(ruviform_plugin_core::ParamValue::get) != Some(value) {
                return None;
            }
            match observation.stage {
                DispatchStage::Dispatched { .. } => Some(observation.position.value()),
                _ => None,
            }
        })
        .collect()
}

fn assert_binding_current(
    engine: &synvelis_app::SessionRoutingEngine,
    target: ParameterTargetId,
    expected: &PluginParameterBinding,
    generation: u64,
    context: &str,
) {
    let current = bound_record(engine, target)
        .unwrap_or_else(|| panic!("{context}: verified binding record missing"));
    assert_eq!(
        &current, expected,
        "{context}: PluginParameterBinding record drifted across transport mutation"
    );
    assert_eq!(
        engine.control_generation(),
        Some(generation),
        "{context}: control surface generation drifted"
    );
}

fn apply_transport(
    app: &SynvelisApp,
    engine: &synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
    commands: &[TransportApplicationCommand],
    automation: Option<BeatPoint>,
) -> TransportApplicationReport {
    let project = app.workspace().session().project();
    engine
        .control_apply_transport(project, processor, commands, automation)
        .expect("transport application")
}

/// Stamps the fast write inside the folded position domain the
/// scheduler matches against: while a loop is active, event positions
/// are loop-relative and re-fire once per occurrence, so a position
/// outside `[loop_start, loop_end)` can never be delivered. The write
/// lands a small folded distance ahead of the observed playhead.
fn fast_write_position(engine: &synvelis_app::SessionRoutingEngine, processor: ProcessorId) -> i64 {
    engine
        .with_control_dispatch(|dispatch| {
            dispatch.last_observed_span(processor).map(|span| {
                let ctx = &span.ctx;
                let raw = ctx.position_at_offset(span.frames()).value();
                match ctx.loop_ticks {
                    Some((start, end)) => {
                        let len = end - start;
                        let folded = start + (raw - start).rem_euclid(len);
                        let candidate = folded + 64;
                        if candidate >= end {
                            start + (candidate - end)
                        } else {
                            candidate
                        }
                    }
                    None => raw + 512,
                }
            })
        })
        .flatten()
        .expect("observed transport span for fast-write position")
}

fn fast_write(
    app: &SynvelisApp,
    engine: &synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
    target: ParameterTargetId,
    value: f64,
) -> (FastControlOutcome, i64) {
    let session = app.workspace().session();
    let position = fast_write_position(engine, processor);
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
        .expect("attached production control surface");
    (outcome, position)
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

fn block_matches_gain(left: &[f32], right: &[f32], gain: f32) -> bool {
    left.iter().zip(right).all(|(left, right)| {
        (left - INPUT * gain).abs() <= TOLERANCE && (right + INPUT * gain).abs() <= TOLERANCE
    })
}

fn pcm_gain_blocks(left: &[f32], right: &[f32], gain: f32) -> Vec<usize> {
    left.as_chunks::<BLOCK_FRAMES>()
        .0
        .iter()
        .zip(right.as_chunks::<BLOCK_FRAMES>().0)
        .enumerate()
        .filter_map(|(index, (left, right))| block_matches_gain(left, right, gain).then_some(index))
        .collect()
}

fn span_json(span: &TransportSpan) -> Value {
    json!({
        "start_frame": span.start.frame(),
        "end_frame": span.end.frame(),
        "status": format!("{:?}", span.ctx.status),
        "position_ticks": span.ctx.position_ticks,
        "loop_ticks": span.ctx.loop_ticks,
        "loop_occurrence": span.ctx.occurrence.get(),
        "transport_generation": span.ctx.transport_generation.get(),
        "plan_generation": span.ctx.plan_generation.get(),
    })
}

fn cycles_json(cycles: &[synvelis_player::DispatchCycle], target: ParameterTargetId) -> Value {
    let dispatched = cycles
        .iter()
        .flat_map(|cycle| &cycle.observations)
        .filter(|(observed_target, _)| *observed_target == target)
        .filter_map(|(_, observation)| {
            let value = observation
                .value
                .map(ruviform_plugin_core::ParamValue::get)?;
            let stage = match observation.stage {
                DispatchStage::Dispatched { .. } => "dispatched",
                _ => "other",
            };
            Some(json!({
                "value": value,
                "position_frame": observation.position.value(),
                "stage": stage,
            }))
        })
        .collect::<Vec<_>>();
    json!({
        "cycles": cycles.len(),
        "target_observations": dispatched,
        "foreign_observations": foreign_observations(cycles, target),
    })
}

fn command_json(commands: &[TransportApplicationCommand]) -> Vec<Value> {
    commands
        .iter()
        .map(|command| match *command {
            TransportApplicationCommand::Play => json!({"kind":"Play"}),
            TransportApplicationCommand::Pause => json!({"kind":"Pause"}),
            TransportApplicationCommand::Stop => json!({"kind":"Stop"}),
            TransportApplicationCommand::Seek(beat) => {
                json!({"kind":"Seek","beat":format!("{}/{}", beat.num(), beat.den())})
            }
            TransportApplicationCommand::SetLoop { start, end } => json!({
                "kind":"SetLoop",
                "start":format!("{}/{}", start.num(), start.den()),
                "end":format!("{}/{}", end.num(), end.den()),
            }),
            TransportApplicationCommand::ClearLoop => json!({"kind":"ClearLoop"}),
            _ => json!({"kind":"unknown"}),
        })
        .collect()
}

struct PhaseEvidence {
    name: &'static str,
    commands: Vec<Value>,
    span: Value,
    cycles: Value,
    generation: u64,
}

fn phase_json(
    name: &'static str,
    commands: &[TransportApplicationCommand],
    span: &TransportSpan,
    cycles: &[synvelis_player::DispatchCycle],
    target: ParameterTargetId,
    generation: u64,
) -> PhaseEvidence {
    PhaseEvidence {
        name,
        commands: command_json(commands),
        span: span_json(span),
        cycles: cycles_json(cycles, target),
        generation,
    }
}

/// Mutable per-run state shared by the transport-mutation phases:
/// accumulated PCM, per-phase evidence, observed transport
/// generations, and the running wrong-target count.
struct RunState<'a> {
    app: &'a SynvelisApp,
    engine: &'a synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
    target: ParameterTargetId,
    generation: u64,
    baseline: &'a PluginParameterBinding,
    pcm: synvelis_player::driver::PlayReport,
    phases: Vec<PhaseEvidence>,
    transport_generations: Vec<u64>,
    total_foreign: usize,
}

impl RunState<'_> {
    fn paced(&mut self, blocks: usize) {
        append_play_report(&mut self.pcm, run_paced(self.engine, blocks));
    }

    fn drain(&mut self) -> Vec<synvelis_player::DispatchCycle> {
        let cycles = self.engine.control_drain_observations();
        self.total_foreign += foreign_observations(&cycles, self.target);
        cycles
    }

    fn span(&self) -> TransportSpan {
        observed_span(self.engine, self.processor)
    }

    fn record(
        &mut self,
        name: &'static str,
        commands: &[TransportApplicationCommand],
        span: &TransportSpan,
        cycles: &[synvelis_player::DispatchCycle],
        context: &str,
    ) {
        assert_binding_current(
            self.engine,
            self.target,
            self.baseline,
            self.generation,
            context,
        );
        self.transport_generations
            .push(span.ctx.transport_generation.get());
        self.phases.push(phase_json(
            name,
            commands,
            span,
            cycles,
            self.target,
            self.generation,
        ));
    }
}

/// Phase 1: install loop + seek + play and evaluate one automation
/// instant — the first transport mutation on the live surface.
fn phase_loop_seek_play_automation(state: &mut RunState<'_>) {
    let commands = [
        TransportApplicationCommand::SetLoop {
            start: loop_start_beat(),
            end: loop_end_beat(),
        },
        TransportApplicationCommand::Seek(seek_beat()),
        TransportApplicationCommand::Play,
    ];
    let report = apply_transport(
        state.app,
        state.engine,
        state.processor,
        &commands,
        Some(automation_beat()),
    );
    assert_eq!(
        conversion_frame(&report, TransportConversionRole::LoopStart),
        LOOP_START_FRAME
    );
    assert_eq!(
        conversion_frame(&report, TransportConversionRole::LoopEnd),
        LOOP_END_FRAME
    );
    assert_eq!(
        conversion_frame(&report, TransportConversionRole::Seek),
        SEEK_FRAME
    );
    assert_eq!(
        conversion_frame(&report, TransportConversionRole::Automation),
        AUTOMATION_FRAME
    );
    let automation_tick = report
        .automation
        .as_ref()
        .expect("automation tick evidence");
    assert_eq!(automation_tick.evaluated, 1);
    assert_eq!(automation_tick.events, 1);
    assert_eq!(automation_tick.dispatch_errors, 0);

    state.paced(8);
    let cycles = state.drain();
    let span = state.span();
    assert_eq!(span.ctx.status, TransportStatus::Playing);
    assert_eq!(
        span.ctx.loop_ticks,
        Some((LOOP_START_FRAME, LOOP_END_FRAME))
    );
    assert!(
        (LOOP_START_FRAME..LOOP_END_FRAME).contains(&span.ctx.position_ticks),
        "folded position must stay inside the active loop: {:?}",
        span.ctx
    );
    assert!(
        span.ctx.occurrence.get() >= 1,
        "loop wrap must be observed after seek into the loop: {:?}",
        span.ctx
    );
    let (_call_start, _frame_offset, position) =
        find_dispatched(&cycles, state.target, AUTOMATION_VALUE);
    assert_eq!(position, AUTOMATION_FRAME);
    state.record(
        "loop_seek_play_automation",
        &commands,
        &span,
        &cycles,
        "loop/seek/play",
    );
}

/// Phase 2: manual fast write while the loop keeps folding — the
/// automation+manual composite path across an already-mutated
/// transport.
fn phase_manual_fast_write(state: &mut RunState<'_>) {
    let (outcome, position) = fast_write(
        state.app,
        state.engine,
        state.processor,
        state.target,
        FAST_VALUE,
    );
    assert!(
        matches!(outcome, FastControlOutcome::Delivered),
        "fast write was not delivered on the active generation: {outcome:?}"
    );
    state.paced(12);
    let cycles = state.drain();
    let span = state.span();
    let positions = dispatched_positions(&cycles, state.target, FAST_VALUE);
    assert!(
        positions.contains(&position),
        "fast write not dispatched at stamped position {position}: {positions:?}"
    );
    state.record("manual_fast_write", &[], &span, &cycles, "fast-write");
}

/// Phase 3: stop — position/status mutation must not touch the
/// binding record or the surface generation.
fn phase_stop(state: &mut RunState<'_>) {
    let commands = [TransportApplicationCommand::Stop];
    apply_transport(state.app, state.engine, state.processor, &commands, None);
    state.paced(2);
    let cycles = state.drain();
    let span = state.span();
    assert_eq!(
        span.ctx.status,
        TransportStatus::Stopped,
        "stop command did not reach the observed span: {:?}",
        span.ctx
    );
    state.record("stop", &commands, &span, &cycles, "stop");
}

/// Phase 4: seek to a second in-loop position and resume — the loop
/// range persists across stop/seek.
fn phase_seek_play_inside_loop(state: &mut RunState<'_>) {
    let commands = [
        TransportApplicationCommand::Seek(seek_inside_loop_beat()),
        TransportApplicationCommand::Play,
    ];
    let report = apply_transport(state.app, state.engine, state.processor, &commands, None);
    assert_eq!(
        conversion_frame(&report, TransportConversionRole::Seek),
        SEEK2_FRAME
    );
    state.paced(4);
    let cycles = state.drain();
    let span = state.span();
    assert_eq!(span.ctx.status, TransportStatus::Playing);
    assert_eq!(
        span.ctx.loop_ticks,
        Some((LOOP_START_FRAME, LOOP_END_FRAME)),
        "loop range must persist across stop/seek: {:?}",
        span.ctx
    );
    assert!(
        (LOOP_START_FRAME..LOOP_END_FRAME).contains(&span.ctx.position_ticks),
        "folded position must stay inside the persisted loop: {:?}",
        span.ctx
    );
    state.record(
        "seek_play_inside_loop",
        &commands,
        &span,
        &cycles,
        "seek/play",
    );
}

/// Phase 5: clear the loop — the last transport mutation before the
/// final consistency sweep.
fn phase_clear_loop(state: &mut RunState<'_>) {
    let commands = [TransportApplicationCommand::ClearLoop];
    apply_transport(state.app, state.engine, state.processor, &commands, None);
    state.paced(4);
    let cycles = state.drain();
    let span = state.span();
    assert_eq!(span.ctx.status, TransportStatus::Playing);
    assert_eq!(
        span.ctx.loop_ticks, None,
        "clear loop did not reach the observed span: {:?}",
        span.ctx
    );
    state.record("clear_loop", &commands, &span, &cycles, "clear-loop");
}

struct PhaseOutcome {
    pcm_classes: Vec<Value>,
    unity_gain_blocks: Vec<usize>,
    automation_gain_blocks: Vec<usize>,
    fast_gain_blocks: Vec<usize>,
}

/// Final consistency sweep: the verified binding record is
/// bit-identical to the publish-time record, the surface generation
/// never moved, transport generations never went backwards, no
/// observation ever escaped the bound target, and the PCM oracle shows
/// the baseline → automation → fast-write gain progression in block
/// order with zero normalized-as-plain leakage.
fn finish_phases(state: &RunState<'_>, initial_transport_generation: u64) -> PhaseOutcome {
    let final_binding = bound_record(state.engine, state.target)
        .expect("verified binding record missing after transport mutations");
    assert_eq!(
        final_binding, *state.baseline,
        "PluginParameterBinding record drifted across transport mutations"
    );
    assert_eq!(state.engine.control_generation(), Some(state.generation));
    for pair in state.transport_generations.windows(2) {
        assert!(
            pair[1] >= pair[0],
            "transport generation went backwards: {:?}",
            state.transport_generations
        );
    }
    assert!(
        state
            .transport_generations
            .iter()
            .any(|generation| *generation > initial_transport_generation),
        "transport mutations never advanced the observed transport generation"
    );
    assert_eq!(
        state.total_foreign, 0,
        "wrong-target observations across transport mutations"
    );

    let mut pcm_classes = Vec::new();
    classify_blocks(0, &state.pcm.pcm[0], &state.pcm.pcm[1], &mut pcm_classes);
    let unity_gain_blocks = pcm_gain_blocks(&state.pcm.pcm[0], &state.pcm.pcm[1], 1.0);
    let automation_gain_blocks =
        pcm_gain_blocks(&state.pcm.pcm[0], &state.pcm.pcm[1], AUTOMATION_PLAIN_GAIN);
    let fast_gain_blocks = pcm_gain_blocks(&state.pcm.pcm[0], &state.pcm.pcm[1], FAST_PLAIN_GAIN);
    let normalized_fast_gain_blocks = pcm_gain_blocks(&state.pcm.pcm[0], &state.pcm.pcm[1], 0.25);
    let normalized_automation_gain_blocks =
        pcm_gain_blocks(&state.pcm.pcm[0], &state.pcm.pcm[1], 0.375);
    assert!(
        !unity_gain_blocks.is_empty(),
        "PCM oracle missed baseline-gain (input*1.0) blocks: {pcm_classes:?}"
    );
    assert!(
        !automation_gain_blocks.is_empty(),
        "PCM oracle missed automation-gain blocks: {pcm_classes:?}"
    );
    assert!(
        !fast_gain_blocks.is_empty(),
        "PCM oracle missed fast-write-gain blocks: {pcm_classes:?}"
    );
    assert!(
        normalized_fast_gain_blocks.is_empty(),
        "normalized fast value leaked as a plain 0.25 gain"
    );
    assert!(
        normalized_automation_gain_blocks.is_empty(),
        "normalized automation value leaked as a plain 0.375 gain"
    );
    assert!(
        *unity_gain_blocks.last().unwrap() < *automation_gain_blocks.first().unwrap(),
        "baseline gain=1.0 blocks must all precede automation gain=0.75 blocks: {pcm_classes:?}"
    );
    assert!(
        *automation_gain_blocks.last().unwrap() < *fast_gain_blocks.first().unwrap(),
        "automation gain=0.75 blocks must all precede fast-write gain=0.5 blocks: {pcm_classes:?}"
    );
    PhaseOutcome {
        pcm_classes,
        unity_gain_blocks,
        automation_gain_blocks,
        fast_gain_blocks,
    }
}

struct EvidenceInput<'a> {
    probe: &'a FixtureProbe,
    runner_env: &'a str,
    runner_path: &'a std::path::Path,
    staged_fixture: &'a std::path::Path,
    runner_size: u64,
    runner_sha256: &'a str,
    staged_size: u64,
    staged_sha256: &'a str,
    processor: ProcessorId,
    target: ParameterTargetId,
    baseline: &'a PluginParameterBinding,
    persisted_instance: u64,
    generation: u64,
    state: &'a RunState<'a>,
    outcome: PhaseOutcome,
    initial_transport_generation: u64,
}

/// HEAD commit recorded into the emitted evidence so each lane record
/// is bound to the exact verified tree. Missing git metadata degrades
/// to `null` rather than failing the oracle.
fn git_head() -> Option<String> {
    std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|stdout| stdout.trim().to_owned())
}

fn print_evidence(input: &EvidenceInput<'_>) {
    let state = input.state;
    println!(
        "pc-c4-l1-transport-binding {}",
        json!({
            "schema": "pc-c4-l1-transport-binding/v1",
            "head": git_head(),
            "format": input.probe.format,
            "production_wiring": {
                "seam": "compose_routing_engine_with_out_of_process_and_boundaries",
                "route": "L1 OutOfProcessSpec",
                "activation": "Active",
                "descriptor": input.probe.gain.id,
                "descriptor_count": input.probe.descriptors.len(),
                "generation": input.generation,
            },
            "artifacts": {
                "fixture": {"path": input.probe.path, "size": fs::metadata(&input.probe.path).unwrap().len(), "sha256": input.probe.sha256},
                "staged_fixture": {"path": input.staged_fixture, "size": input.staged_size, "sha256": input.staged_sha256},
                "runner": {"path": input.runner_path, "size": input.runner_size, "sha256": input.runner_sha256, "resolution_env": input.runner_env},
                "ruviform_resolved_revision": ruviform_revision(),
            },
            "binding": {
                "target": format!("{:?}", input.target),
                "processor": format!("{:?}", input.processor),
                "plugin_param": 0,
                "stable_plugin_instance_id": input.baseline.instance_id.get(),
                "persisted_plugin_instance_id": input.persisted_instance,
                "graph_generation": input.baseline.graph_generation,
                "capability_generation": input.baseline.capability_generation,
                "frame_base": "48000/1",
                "record_equal_after_all_transport_mutations": true,
            },
            "phases": state.phases.iter().map(|phase| json!({
                "name": phase.name,
                "commands": phase.commands,
                "span": phase.span,
                "cycles": phase.cycles,
                "binding_record_equal": true,
                "control_generation": phase.generation,
            })).collect::<Vec<_>>(),
            "transport_generations": state.transport_generations,
            "initial_transport_generation": input.initial_transport_generation,
            "wrong_target_observations": state.total_foreign,
            "pcm_oracle": {
                "input": {"left": INPUT, "right": -INPUT},
                "automation_normalized": AUTOMATION_VALUE,
                "automation_plain_gain": AUTOMATION_PLAIN_GAIN,
                "fast_normalized": FAST_VALUE,
                "fast_plain_gain": FAST_PLAIN_GAIN,
                "baseline_gain_blocks": input.outcome.unity_gain_blocks,
                "automation_gain_blocks": input.outcome.automation_gain_blocks,
                "fast_gain_blocks": input.outcome.fast_gain_blocks,
                "normalized_as_plain_gain_0_25_blocks": 0,
                "normalized_as_plain_gain_0_375_blocks": 0,
                "block_classes": input.outcome.pcm_classes,
                "lookahead_blocks": 2,
                "sample_exact_pcm_frame_offset": "not claimed — frame precision evidence is the control ledger and observed spans; PCM evidence is value/law evidence inside L1 latency",
            },
            "not_run": [
                "plugin-side transport consumption (test_gain ignores TransportInfo; TIM-03 instrument lane owns that oracle)",
                "plugin restart/re-attach binding re-mint (upstream detach/reattach contract not exposed on this seam)",
                "GraphPlan swap generation replacement (covered by pc_c4_l1_real_abi_binding generation evidence)",
                "plugin GUI value change (external gate #114)",
                "offline export parity on real ABI (TIM-04 lane)",
                "GUI/Native Dock/EXT-L3, provisioned endpoints, macOS/Linux runtime"
            ],
            "commands": [
                "cargo build --locked -p synvelis-plugin-test-l1-runner",
                "cargo test --locked -p synvelis-app --test pc_c4_l1_transport_binding -- --ignored --test-threads=1 --nocapture"
            ]
        })
    );
}

/// Verifies the publish-time binding pins — persisted instance
/// identity, capability/graph generations, attach-time frame base, and
/// the generation-pinned source-map node — and returns the baseline
/// binding record, the persisted instance id, and the initial observed
/// transport generation for the mutation sweep.
fn verify_baseline_pins(
    app: &SynvelisApp,
    engine: &synvelis_app::SessionRoutingEngine,
    probe: &FixtureProbe,
    processor: ProcessorId,
    target: ParameterTargetId,
    generation: u64,
) -> (PluginParameterBinding, u64, u64) {
    let project = app.workspace().session().project();
    let capability_generation = port_capability_generation(project);
    let authored_plugin = PluginRef {
        descriptor: probe.gain.id.to_owned(),
        version: "0.0.0".into(),
        capability_revision: 0,
    };
    let persisted_instance = project
        .plugin_instances
        .resolve(processor, &authored_plugin)
        .expect("persisted plugin instance identity");
    let baseline = bound_record(engine, target).expect("target must expose a binding");
    assert_eq!(baseline.synvelis_target, target);
    assert_eq!(baseline.plugin, authored_plugin);
    assert_eq!(baseline.instance_id.get(), persisted_instance.get());
    assert_eq!(baseline.plugin_param, ParamId(0));
    assert_eq!(baseline.graph_generation, generation);
    assert_eq!(baseline.capability_generation, capability_generation);
    assert_eq!(baseline.attach_clock_context.frame_base(), frame_base());
    let source_map = engine.source_map().expect("active routing source map");
    let node_resolution = source_map
        .semantic_nodes
        .get(&SemanticNodeRef::Processor(processor))
        .expect("processor source-map entry");
    assert!(
        matches!(node_resolution, MappingResolution::Resolved(node) if *node == baseline.node),
        "binding node does not match the generation-pinned source map entry"
    );
    let initial_transport_generation = observed_span(engine, processor)
        .ctx
        .transport_generation
        .get();
    (
        baseline,
        persisted_instance.get(),
        initial_transport_generation,
    )
}

fn exercise_format(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    assert!(probe.path.is_file());
    let runner = runner_program(runner_env, runner_stem);
    let runner_path = PathBuf::from(&runner);
    let staged_fixture = stage_fixture_sibling(probe, &runner_path);
    let (runner_size, runner_sha256) = file_facts(&runner_path);
    let (staged_size, staged_sha256) = file_facts(&staged_fixture);
    assert_eq!(staged_sha256, probe.sha256);

    let root = scratch(probe.format);
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "pc-c4-l1-transport-binding".to_owned(),
    ));
    let (processor, target) = build_project(&mut app, &root, probe.gain.id);
    let engine = compose_routing_engine_with_out_of_process_and_boundaries(
        &mut app,
        session_config(root.join("media")),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(probe.gain, runner.clone()),
            params: vec![gain_param()],
        }],
        vec![(processor, boundary_declaration())],
    )
    .expect("production L1 route registration");
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "pc-c4-l1-transport-binding".into(),
            },
            revision,
        )
        .unwrap();

    let (generation, activation_report) =
        activate_generation_paced(&engine, "initial generation did not activate");
    assert_eq!(engine.control_generation(), Some(generation));
    assert_eq!(engine.control_frame_base(), Some(frame_base()));
    let surface = engine.control_report().expect("control surface report");
    assert_eq!(surface.bound_targets, 1, "target did not bind on publish");
    assert!(
        surface.unbound.is_empty(),
        "target unexpectedly unbound: {:?}",
        surface.unbound
    );

    let (baseline, persisted_instance, initial_transport_generation) =
        verify_baseline_pins(&app, &engine, probe, processor, target, generation);

    let mut state = RunState {
        app: &app,
        engine: &engine,
        processor,
        target,
        generation,
        baseline: &baseline,
        pcm: activation_report,
        phases: Vec::new(),
        transport_generations: vec![initial_transport_generation],
        total_foreign: 0,
    };
    phase_loop_seek_play_automation(&mut state);
    phase_manual_fast_write(&mut state);
    phase_stop(&mut state);
    phase_seek_play_inside_loop(&mut state);
    phase_clear_loop(&mut state);
    let outcome = finish_phases(&state, initial_transport_generation);

    print_evidence(&EvidenceInput {
        probe,
        runner_env,
        runner_path: &runner_path,
        staged_fixture: &staged_fixture,
        runner_size,
        runner_sha256: &runner_sha256,
        staged_size,
        staged_sha256: &staged_sha256,
        processor,
        target,
        baseline: &baseline,
        persisted_instance,
        generation,
        state: &state,
        outcome,
        initial_transport_generation,
    });
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-pc-c4-l1-transport`)"]
fn pc_c4_l1_vst3_transport_binding() {
    let (probe, _library) = load_vst3();
    exercise_format(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-pc-c4-l1-transport`)"]
fn pc_c4_l1_clap_transport_binding() {
    let (probe, _library) = load_clap();
    exercise_format(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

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

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use ruviform_audio_plugin_bridge::DispatchStage;
use ruviform_media_core::{
    InBlockTransportSupport, MediaTime, ScheduleBudget, TransportSpan, TransportStatus,
};
use ruviform_plugin_core::{ParamEvent, ParamId, ParamValue, ParamWriteMeans, TimedParamEvent};
use ruviform_plugin_host::{EndpointDetachStatus, OutOfProcessSpec};
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::{
    ObservedRoutingComposition, compose_routing_engine_with_out_of_process_and_boundaries,
    compose_routing_engine_with_out_of_process_and_boundaries_observed,
};
use synvelis_app::engine::{
    TransportApplicationCommand, TransportApplicationReport, TransportConversionRole,
};
use synvelis_app::{ProductOutOfProcessPlugin, SynvelisApp};
use synvelis_player::{
    BindingError, BoundaryDeclaration, FastControlOutcome, FastControlWrite,
    PluginParameterBinding, ReportDrainReport, TimingPrecision,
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

fn dispatched_entry_revisions_positions(
    cycles: &[synvelis_player::DispatchCycle],
    target: ParameterTargetId,
    value: f64,
) -> Vec<(u64, i64)> {
    let mut by_revision = std::collections::BTreeMap::new();
    for (observed_target, observation) in cycles.iter().flat_map(|cycle| &cycle.observations) {
        if *observed_target != target {
            continue;
        }
        if observation.value.map(ruviform_plugin_core::ParamValue::get) != Some(value) {
            continue;
        }
        if !matches!(observation.stage, DispatchStage::Dispatched { .. }) {
            continue;
        }
        let position = observation.position.value();
        if let Some(previous) = by_revision.insert(observation.revision, position) {
            assert_eq!(
                previous, position,
                "one ledger revision changed its dispatched position across observation cycles"
            );
        }
    }
    by_revision.into_iter().collect()
}

fn dispatched_entry_positions(
    cycles: &[synvelis_player::DispatchCycle],
    target: ParameterTargetId,
    value: f64,
) -> Vec<i64> {
    dispatched_entry_revisions_positions(cycles, target, value)
        .into_iter()
        .map(|(_, position)| position)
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
                "involuntary runner crash/restart and physical editor operation (production graph-generation detach/reattach is covered by the reconnect-binding cases)",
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

const REBIND_OLD_NORMALIZED: f64 = 0.625;
const REBIND_OLD_PLAIN_GAIN: f32 = 1.25;
const REBIND_NEW_NORMALIZED: f64 = 0.375;
const REBIND_NEW_PLAIN_GAIN: f32 = 0.75;
fn replay_event_stride() -> i64 {
    i64::try_from(BLOCK_FRAMES).unwrap()
}

struct BoundProbe {
    binding: PluginParameterBinding,
    clock_epoch: u64,
    attach_generation: u16,
    attach_sequence: u64,
    detach_token: ruviform_audio_plugin_bridge::EndpointDetachToken,
}

fn capture_bound_probe(
    engine: &synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
    target: ParameterTargetId,
) -> BoundProbe {
    let binding = bound_record(engine, target).expect("verified binding record");
    let clock_epoch = engine
        .with_control_dispatch(|dispatch| dispatch.clock_epoch(processor))
        .flatten()
        .expect("surface clock epoch")
        .get();
    let detach_token = engine
        .control_endpoint_detach_token(processor)
        .expect("L1 endpoint detach token");
    BoundProbe {
        binding,
        clock_epoch,
        attach_generation: detach_token.instance_generation(),
        attach_sequence: detach_token.attach_sequence(),
        detach_token,
    }
}

fn bound_probe_json(probe: &BoundProbe) -> Value {
    json!({
        "instance": probe.binding.instance_id.get(),
        "graph_generation": probe.binding.graph_generation,
        "capability_generation": probe.binding.capability_generation,
        "node": format!("{:?}", probe.binding.node),
        "clock_epoch": probe.clock_epoch,
        "attach_generation": probe.attach_generation,
        "attach_sequence": probe.attach_sequence,
        "param": probe.binding.plugin_param.0,
    })
}

fn rebind_event(position: i64, value: f64) -> TimedParamEvent {
    TimedParamEvent {
        position: MediaTime::new(position, frame_base()),
        event: ParamEvent {
            param_id: ParamId(0),
            value: ParamValue::new(value).unwrap(),
        },
    }
}

fn replay_binding_write(
    engine: &synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
    binding: &PluginParameterBinding,
    event: &TimedParamEvent,
    active_generation: u64,
) -> Result<bool, BindingError> {
    engine
        .with_control_dispatch(|dispatch| {
            dispatch.dispatch_binding_write(processor, binding, event, Some(active_generation))
        })
        .expect("attached production control surface")
        .map(|plan| plan.is_some())
}

fn expect_graph_generation_rejection(
    engine: &synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
    binding: &PluginParameterBinding,
    event: &TimedParamEvent,
    active_generation: u64,
    context: &str,
) -> String {
    let error = replay_binding_write(engine, processor, binding, event, active_generation)
        .expect_err(context);
    assert!(
        matches!(
            &error,
            BindingError::GraphGeneration { expected, actual }
                if *expected == active_generation && *actual == binding.graph_generation
        ),
        "{context}: rejection was not the typed graph-generation mismatch: {error:?}"
    );
    format!("{error:?}")
}

struct ReconnectArtifacts {
    runner: OsString,
    runner_path: PathBuf,
    staged_fixture: PathBuf,
    runner_size: u64,
    runner_sha256: String,
    staged_size: u64,
    staged_sha256: String,
}

fn prepare_reconnect_artifacts(
    probe: &FixtureProbe,
    runner_env: &str,
    runner_stem: &str,
) -> ReconnectArtifacts {
    assert!(probe.path.is_file());
    let runner = runner_program(runner_env, runner_stem);
    let runner_path = PathBuf::from(&runner);
    let staged_fixture = stage_fixture_sibling(probe, &runner_path);
    let (runner_size, runner_sha256) = file_facts(&runner_path);
    let (staged_size, staged_sha256) = file_facts(&staged_fixture);
    assert_eq!(staged_sha256, probe.sha256);
    ReconnectArtifacts {
        runner,
        runner_path,
        staged_fixture,
        runner_size,
        runner_sha256,
        staged_size,
        staged_sha256,
    }
}

struct ReconnectHarness {
    app: SynvelisApp,
    composition: ObservedRoutingComposition,
    processor: ProcessorId,
    target: ParameterTargetId,
    generation_a: u64,
    baseline: PluginParameterBinding,
    persisted_instance: u64,
}

fn connect_reconnect_harness(
    probe: &FixtureProbe,
    artifacts: &ReconnectArtifacts,
    root: &Path,
) -> ReconnectHarness {
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "pc-c4-l1-reconnect-binding".to_owned(),
    ));
    let (processor, target) = build_project(&mut app, root, probe.gain.id);
    let composition = compose_routing_engine_with_out_of_process_and_boundaries_observed(
        &mut app,
        session_config(root.join("media")),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(probe.gain, artifacts.runner.clone()),
            params: vec![gain_param()],
        }],
        vec![(processor, boundary_declaration())],
    )
    .expect("production observed L1 route registration");
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "pc-c4-l1-reconnect-binding".into(),
            },
            revision,
        )
        .unwrap();

    let engine = &composition.engine;
    let (generation_a, _) =
        activate_generation_paced(engine, "initial generation did not activate");
    assert_eq!(engine.control_generation(), Some(generation_a));
    assert_eq!(engine.control_frame_base(), Some(frame_base()));
    let surface = engine.control_report().expect("control surface report");
    assert_eq!(surface.bound_targets, 1, "target did not bind on publish");
    assert!(
        surface.unbound.is_empty(),
        "target unexpectedly unbound: {:?}",
        surface.unbound
    );
    let (baseline, persisted_instance, _) =
        verify_baseline_pins(&app, engine, probe, processor, target, generation_a);
    ReconnectHarness {
        app,
        composition,
        processor,
        target,
        generation_a,
        baseline,
        persisted_instance,
    }
}

struct PreReconnectEvidence {
    write_position: i64,
    ledger_positions: Vec<i64>,
    old_gain_blocks: Vec<usize>,
    probe: BoundProbe,
    detach_pending_status: String,
}

fn exercise_pre_reconnect(harness: &ReconnectHarness) -> PreReconnectEvidence {
    let engine = &harness.composition.engine;
    apply_transport(
        &harness.app,
        engine,
        harness.processor,
        &[TransportApplicationCommand::Play],
        None,
    );
    let _ = engine.control_drain_observations();
    let (pre_outcome, write_position) = fast_write(
        &harness.app,
        engine,
        harness.processor,
        harness.target,
        REBIND_OLD_NORMALIZED,
    );
    assert!(
        matches!(pre_outcome, FastControlOutcome::Delivered),
        "pre-detach production fast write was not delivered: {pre_outcome:?}"
    );
    let pre_pcm = run_paced(engine, 10);
    let pre_cycles = engine.control_drain_observations();
    let ledger_positions =
        dispatched_entry_positions(&pre_cycles, harness.target, REBIND_OLD_NORMALIZED);
    assert_eq!(
        ledger_positions,
        vec![write_position],
        "pre-detach write must reach the control ledger exactly once at its write position"
    );
    let old_gain_blocks = pcm_gain_blocks(&pre_pcm.pcm[0], &pre_pcm.pcm[1], REBIND_OLD_PLAIN_GAIN);
    assert!(
        !old_gain_blocks.is_empty(),
        "pre-detach gain 1.25 oracle did not observe input*gain=0.3125"
    );
    assert_eq!(
        harness.baseline.instance_id.get(),
        harness.persisted_instance
    );
    let probe = capture_bound_probe(engine, harness.processor, harness.target);
    assert_eq!(probe.binding, harness.baseline);
    assert_eq!(probe.binding.graph_generation, harness.generation_a);
    let pending = harness
        .composition
        .failure_observer
        .endpoint_detach_receipt(probe.detach_token);
    assert!(
        matches!(pending.status, EndpointDetachStatus::Unobserved(_)),
        "live endpoint receipt must still be pending before re-attach: {:?}",
        pending.status
    );
    PreReconnectEvidence {
        write_position,
        ledger_positions,
        old_gain_blocks,
        probe,
        detach_pending_status: format!("{:?}", pending.status),
    }
}

fn add_reconnect_clip(app: &mut SynvelisApp) {
    let (lane, source) = {
        let clip = app
            .workspace()
            .session()
            .project()
            .clips
            .values()
            .next()
            .expect("reconnect fixture clip");
        (clip.lane_id, clip.source_id)
    };
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::AddClip {
                lane_id: lane,
                source_id: source,
                placement: media_placement(FIRST_CLIP_END, SOURCE_FRAMES as u64),
                playback: natural_playback(
                    0,
                    i64::try_from(SOURCE_FRAMES as u64 - FIRST_CLIP_END).unwrap(),
                ),
            },
            session.revision(),
        )
        .unwrap();
}

struct GenerationReplacement {
    generation_b: u64,
    after: BoundProbe,
    retired_status: String,
    replacement_status: String,
}

fn replace_generation(
    harness: &mut ReconnectHarness,
    before: &BoundProbe,
) -> GenerationReplacement {
    // A production committed revision rebuilds the routing generation.
    // The rebuild retires the L1 endpoint and connects a fresh endpoint
    // for the same authored processor/plugin pair; this is the honest
    // detach/reconnect seam available on the production composition.
    add_reconnect_clip(&mut harness.app);
    let engine = &harness.composition.engine;
    let (generation_b, _) = activate_generation_paced(engine, "reattach activation");
    assert!(generation_b > harness.generation_a);
    assert_eq!(engine.control_generation(), Some(generation_b));
    assert!(engine.plugin_state_handles(harness.generation_a).is_empty());
    assert_eq!(engine.plugin_state_handles(generation_b).len(), 1);
    let retired = harness
        .composition
        .failure_observer
        .endpoint_detach_receipt(before.detach_token);
    assert!(
        matches!(
            retired.status,
            EndpointDetachStatus::Success | EndpointDetachStatus::Failure(_)
        ),
        "retired endpoint receipt must close as typed success or failure: {:?}",
        retired.status
    );

    let surface = engine.control_report().expect("reattached control report");
    assert_eq!(surface.bound_targets, 1);
    assert!(surface.unbound.is_empty());
    let after = capture_bound_probe(engine, harness.processor, harness.target);
    assert_eq!(after.binding.graph_generation, generation_b);
    assert_ne!(before.binding, after.binding);
    assert_ne!(before.detach_token, after.detach_token);
    assert_ne!(
        before.binding.graph_generation,
        after.binding.graph_generation
    );
    assert_eq!(before.binding.instance_id, after.binding.instance_id);
    assert_eq!(before.binding.plugin_param, after.binding.plugin_param);
    let replacement_receipt = harness
        .composition
        .failure_observer
        .endpoint_detach_receipt(after.detach_token);
    assert!(
        matches!(
            replacement_receipt.status,
            EndpointDetachStatus::Unobserved(_)
        ),
        "replacement endpoint must be the live attach generation: {:?}",
        replacement_receipt.status
    );
    GenerationReplacement {
        generation_b,
        after,
        retired_status: format!("{:?}", retired.status),
        replacement_status: format!("{:?}", replacement_receipt.status),
    }
}

fn expect_forged_rejection(
    engine: &synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
    before: &BoundProbe,
    after: &BoundProbe,
    event: &TimedParamEvent,
    generation: u64,
) -> String {
    let mut forged_before = before.binding.clone();
    forged_before.graph_generation = generation;
    forged_before.capability_generation = after.binding.capability_generation;
    let error = replay_binding_write(engine, processor, &forged_before, event, generation)
        .expect_err("forged-generation pre-detach binding was accepted");
    assert!(
        matches!(error, BindingError::BindingDefunct),
        "forged-generation binding was not rejected as the scope-specific defunct record: {error:?}"
    );
    format!("{error:?}")
}

fn expect_generation_corruption(
    engine: &synvelis_app::SessionRoutingEngine,
    processor: ProcessorId,
    after: &BoundProbe,
    event: &TimedParamEvent,
    generation: u64,
) -> String {
    let mut corrupted_after = after.binding.clone();
    corrupted_after.graph_generation = generation + 1;
    let corruption = replay_binding_write(engine, processor, &corrupted_after, event, generation)
        .expect_err("generation-corrupted binding must fail closed");
    assert!(
        matches!(
            &corruption,
            BindingError::GraphGeneration {
                expected,
                actual
            } if *expected == generation && *actual == generation + 1
        ),
        "generation corruption was not rejected as GraphGeneration: {corruption:?}"
    );
    format!("{corruption:?}")
}

struct ControlledReplayRun {
    new_write_position: i64,
    replay_positions: [i64; 5],
    rejections: Vec<String>,
    pcm: synvelis_player::driver::PlayReport,
    cycles: Vec<synvelis_player::DispatchCycle>,
}

fn run_controlled_replay(
    harness: &ReconnectHarness,
    before: &BoundProbe,
    replacement: &GenerationReplacement,
) -> ControlledReplayRun {
    let engine = &harness.composition.engine;
    apply_transport(
        &harness.app,
        engine,
        harness.processor,
        &[TransportApplicationCommand::Play],
        None,
    );
    let _ = run_paced(engine, 2);
    let _ = engine.control_drain_observations();
    let base_position = fast_write_position(engine, harness.processor);
    let stale_event = rebind_event(base_position, REBIND_OLD_NORMALIZED);
    let duplicate_event = stale_event;
    let forged_event = rebind_event(base_position + replay_event_stride(), REBIND_OLD_NORMALIZED);
    let corrupted_event = rebind_event(
        base_position + 2 * replay_event_stride(),
        REBIND_NEW_NORMALIZED,
    );
    let generation = replacement.generation_b;

    let mut rejections = Vec::new();
    rejections.push(expect_graph_generation_rejection(
        engine,
        harness.processor,
        &before.binding,
        &stale_event,
        generation,
        "stale-generation binding write was accepted",
    ));
    let (new_outcome, new_write_position) = fast_write(
        &harness.app,
        engine,
        harness.processor,
        harness.target,
        REBIND_NEW_NORMALIZED,
    );
    assert!(
        matches!(new_outcome, FastControlOutcome::Delivered),
        "new-generation production fast write was not delivered: {new_outcome:?}"
    );
    rejections.push(expect_graph_generation_rejection(
        engine,
        harness.processor,
        &before.binding,
        &duplicate_event,
        generation,
        "exact duplicate delayed stale-generation write was accepted",
    ));
    rejections.push(expect_forged_rejection(
        engine,
        harness.processor,
        before,
        &replacement.after,
        &forged_event,
        generation,
    ));
    rejections.push(expect_generation_corruption(
        engine,
        harness.processor,
        &replacement.after,
        &corrupted_event,
        generation,
    ));

    ControlledReplayRun {
        new_write_position,
        replay_positions: [
            base_position,
            new_write_position,
            base_position,
            base_position + replay_event_stride(),
            base_position + 2 * replay_event_stride(),
        ],
        rejections,
        pcm: run_paced(engine, 10),
        cycles: engine.control_drain_observations(),
    }
}

struct ReconnectDeliveryEvidence {
    new_write_position: i64,
    replay_positions: [i64; 5],
    rejections: Vec<String>,
    new_entries: Vec<(u64, i64)>,
    new_positions: Vec<i64>,
    stale_entries: Vec<(u64, i64)>,
    stale_positions: Vec<i64>,
    wrong_target_observations: usize,
    new_gain_blocks: Vec<usize>,
    old_gain_blocks: Vec<usize>,
}

fn verify_reconnect_delivery(
    run: ControlledReplayRun,
    target: ParameterTargetId,
) -> ReconnectDeliveryEvidence {
    let new_entries =
        dispatched_entry_revisions_positions(&run.cycles, target, REBIND_NEW_NORMALIZED);
    let stale_entries =
        dispatched_entry_revisions_positions(&run.cycles, target, REBIND_OLD_NORMALIZED);
    let new_positions = new_entries
        .iter()
        .map(|(_, position)| *position)
        .collect::<Vec<_>>();
    let stale_positions = stale_entries
        .iter()
        .map(|(_, position)| *position)
        .collect::<Vec<_>>();
    assert_eq!(
        new_positions,
        vec![run.new_write_position],
        "new-generation write must reach the control ledger exactly once at its write position"
    );
    assert!(
        stale_positions.is_empty(),
        "stale-generation write reached the post-reconnect ledger: {stale_positions:?}"
    );
    let wrong_target_observations = foreign_observations(&run.cycles, target);
    assert_eq!(
        wrong_target_observations, 0,
        "wrong-target observations after reconnect"
    );
    let new_gain_blocks = pcm_gain_blocks(&run.pcm.pcm[0], &run.pcm.pcm[1], REBIND_NEW_PLAIN_GAIN);
    let old_gain_blocks = pcm_gain_blocks(&run.pcm.pcm[0], &run.pcm.pcm[1], REBIND_OLD_PLAIN_GAIN);
    assert!(
        !new_gain_blocks.is_empty(),
        "post-reconnect PCM missed input 0.25 × gain 0.75 = 0.1875"
    );
    assert!(
        old_gain_blocks.is_empty(),
        "stale gain 1.25 reappeared after reconnect as input 0.25 × 1.25 = 0.3125"
    );
    ReconnectDeliveryEvidence {
        new_write_position: run.new_write_position,
        replay_positions: run.replay_positions,
        rejections: run.rejections,
        new_entries,
        new_positions,
        stale_entries,
        stale_positions,
        wrong_target_observations,
        new_gain_blocks,
        old_gain_blocks,
    }
}

struct ReconnectEvidenceInput<'a> {
    probe: &'a FixtureProbe,
    runner_env: &'a str,
    artifacts: &'a ReconnectArtifacts,
    harness: &'a ReconnectHarness,
    pre: &'a PreReconnectEvidence,
    replacement: &'a GenerationReplacement,
    delivery: &'a ReconnectDeliveryEvidence,
}

fn print_reconnect_evidence(input: &ReconnectEvidenceInput<'_>) {
    let probe = input.probe;
    let artifacts = input.artifacts;
    let harness = input.harness;
    let pre = input.pre;
    let replacement = input.replacement;
    let delivery = input.delivery;
    let before = &pre.probe;
    let after = &replacement.after;
    let expected_new_position = delivery.new_write_position;
    let new_accepted = usize::from(delivery.new_positions.contains(&expected_new_position));
    let stale_or_corrupted_accepted = delivery.stale_positions.len()
        + delivery
            .new_positions
            .iter()
            .filter(|position| **position != expected_new_position)
            .count();
    println!(
        "pc-c4-l1-reconnect-binding {}",
        json!({
            "schema": "pc-c4-l1-reconnect-binding/v1",
            "head": git_head(),
            "format": probe.format,
            "production_wiring": {
                "seam": "compose_routing_engine_with_out_of_process_and_boundaries_observed",
                "route": "L1 OutOfProcessSpec",
                "detach_reconnect": "production committed AddClip revision causing routing-generation replacement",
                "descriptor": probe.gain.id,
                "generation_a": harness.generation_a,
                "generation_b": replacement.generation_b,
            },
            "artifacts": {
                "fixture": {"path": probe.path, "size": fs::metadata(&probe.path).unwrap().len(), "sha256": probe.sha256},
                "staged_fixture": {"path": artifacts.staged_fixture, "size": artifacts.staged_size, "sha256": artifacts.staged_sha256},
                "runner": {"path": artifacts.runner_path, "size": artifacts.runner_size, "sha256": artifacts.runner_sha256, "resolution_env": input.runner_env},
                "ruviform_resolved_revision": ruviform_revision(),
            },
            "bound_probe_before": bound_probe_json(before),
            "bound_probe_after": bound_probe_json(after),
            "identity_change": {
                "binding_record_changed": before.binding != after.binding,
                "graph_generation_changed": before.binding.graph_generation != after.binding.graph_generation,
                "attach_generation_changed": before.attach_generation != after.attach_generation,
                "endpoint_token_changed": before.detach_token != after.detach_token,
                "persisted_instance_stable": before.binding.instance_id == after.binding.instance_id
                    && after.binding.instance_id.get() == harness.persisted_instance,
                "detach_pending_status": pre.detach_pending_status,
                "detach_retired_status": replacement.retired_status,
                "replacement_pending_status": replacement.replacement_status,
            },
            "controlled_replay": {
                "scope": "real production-minted binding records replayed through the feature-gated test-only generation-scoped admission seam; the accepted new write uses the production control_fast_control lowering path, and replay ordering is controlled evidence, not a mock host/plugin",
                "token_architecture": "production asynchronous ParamNotice/output Event values carry no PluginParameterBinding token or graph generation; token admission rejection is therefore measured on the binding-write path, while asynchronous notification generation-gating is measured separately",
                "seam_visibility": "synvelis-player/binding-replay-test feature enabled only by synvelis-app dev-dependency test builds",
                "overlap_boundary": "pc_c4_binding's dropped-attachment case remains the same-generation ownership/defunct oracle; this lane measures real-ABI routing graph-generation replacement and does not treat that mock-free unit oracle as async production evidence",
                "order": ["stale A", "new B (production fast write)", "exact duplicate stale A (same token/position)", "forged-generation A", "generation-corrupted B"],
                "positions": delivery.replay_positions,
                "exact_duplicate_shape": {
                    "same_binding_token": true,
                    "same_position": true,
                    "same_value": true,
                    "repeat_observation_dedup_key": "ledger revision only, never position/value; each admitted write dispatch mints a fresh plan and record_plan increments that revision",
                    "separate_duplicate_deliveries_have_distinct_plan_revisions": true,
                },
                "pre_detach_write_position": pre.write_position,
                "stale_or_corrupted_accepted": stale_or_corrupted_accepted,
                "new_accepted": new_accepted,
                "rejections": delivery.rejections,
            },
            "ledger": {
                "pre_detach_old_value_positions": pre.ledger_positions,
                "new_value_dispatched_entries": delivery.new_entries,
                "new_value_dispatched_positions": delivery.new_positions,
                "stale_value_dispatched_entries": delivery.stale_entries,
                "stale_value_dispatched_positions": delivery.stale_positions,
                "wrong_target_observations": delivery.wrong_target_observations,
            },
            "pcm_oracle": {
                "input": {"left": INPUT, "right": -INPUT},
                "pre_reconnect_plain_gain": REBIND_OLD_PLAIN_GAIN,
                "pre_reconnect_expected_sample": INPUT * REBIND_OLD_PLAIN_GAIN,
                "post_reconnect_plain_gain": REBIND_NEW_PLAIN_GAIN,
                "post_reconnect_expected_sample": INPUT * REBIND_NEW_PLAIN_GAIN,
                "pre_reconnect_old_gain_blocks": pre.old_gain_blocks,
                "post_reconnect_new_gain_blocks": delivery.new_gain_blocks,
                "post_reconnect_old_gain_blocks": delivery.old_gain_blocks,
                "lookahead_blocks": 2,
            },
            "not_run": [
                "involuntary runner crash/restart (this lane exercises production graph-generation detach/reconnect, not crash recovery supervision)",
                "host-generated duplicate notification injection through this test_gain binding lane (the separate CLAP test_fault lane measures production async output-report generation gating)",
                "plugin GUI/editor value change (test_gain ships no editor; external gate #114/#176)",
                "production unresolved binding reload (an unresolved only-processor graph fails PluginUnavailable by design, so it is not a successful reconnect oracle)",
                "provisioned endpoints, macOS/Linux runtime, commercial plugins"
            ],
        })
    );
}

fn exercise_reconnect_format(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    let artifacts = prepare_reconnect_artifacts(probe, runner_env, runner_stem);
    let root = scratch(&format!("{}-reconnect", probe.format));
    let mut harness = connect_reconnect_harness(probe, &artifacts, &root);
    let pre = exercise_pre_reconnect(&harness);
    let replacement = replace_generation(&mut harness, &pre.probe);
    let replay = run_controlled_replay(&harness, &pre.probe, &replacement);
    let delivery = verify_reconnect_delivery(replay, harness.target);
    print_reconnect_evidence(&ReconnectEvidenceInput {
        probe,
        runner_env,
        artifacts: &artifacts,
        harness: &harness,
        pre: &pre,
        replacement: &replacement,
        delivery: &delivery,
    });
}

fn add_fault_target(
    controller: &mut ProjectController,
    processor: ProcessorId,
) -> ParameterTargetId {
    let fault = fault_param();
    apply(
        controller,
        ProjectOp::AddParameterTarget {
            name: "fault".into(),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id: fault.id.0,
                flags_bits: fault.flags.bits(),
                min_value: fault.min_value,
                max_value: fault.max_value,
                default_value: fault.default_value,
            }),
            base: 0.0,
        },
    );
    let target = controller
        .live()
        .control
        .targets
        .values()
        .find(|target| target.owner == ControlOwner::Processor(processor))
        .expect("fault processor target")
        .id;
    apply(controller, ProjectOp::AddAutomationLane { target });
    target
}

fn build_fault_project(
    app: &mut SynvelisApp,
    root: &std::path::Path,
    descriptor: &str,
) -> (ProcessorId, ParameterTargetId) {
    let controller = app.workspace_mut().session_mut().controller_mut();
    let (_, strip, lane) = add_track_strip(controller);
    let processor = insert_processor(controller, strip, TEST_FAULT, descriptor);
    let target = add_fault_target(controller, processor);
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

fn drain_report_pass(
    engine: &synvelis_app::SessionRoutingEngine,
    drain: &synvelis_player::PluginReportDrain,
    endpoints: &[synvelis_player::plugin_state::PluginStateEndpoint],
    generation: u64,
    active_generation: Option<u64>,
) -> ReportDrainReport {
    engine
        .with_control_dispatch(|dispatch| {
            drain.drain(dispatch, endpoints, generation, active_generation)
        })
        .expect("attached production control surface")
}

fn activate_generation_cold_l1(engine: &synvelis_app::SessionRoutingEngine, context: &str) -> u64 {
    for _ in 0..80 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let _ = engine
            .run(1, synvelis_player::driver::PumpPolicy::Every(1))
            .unwrap();
        if let Some(receipt) = engine.receipt() {
            return match receipt.state {
                synvelis_project::RoutingActivationState::Active { generation, .. } => generation,
                other => panic!("{context}: {other:?}"),
            };
        }
    }
    panic!("{context}: routing activation receipt was not published within 80 paced blocks");
}

#[expect(clippy::too_many_lines)]
fn exercise_clap_async_output_report_gate(
    probe: &FixtureProbe,
    runner_env: &str,
    runner_stem: &str,
) {
    let artifacts = prepare_reconnect_artifacts(probe, runner_env, runner_stem);
    let root = scratch("clap-reconnect-async-report-gate");
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "pc-c4-l1-clap-async-report-gate".to_owned(),
    ));
    let fault_descriptor = descriptor_named(probe, TEST_FAULT);
    let (processor, target) = build_fault_project(&mut app, &root, fault_descriptor.id);
    let composition = compose_routing_engine_with_out_of_process_and_boundaries_observed(
        &mut app,
        session_config(root.join("media")),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(fault_descriptor, artifacts.runner.clone()),
            params: vec![fault_param()],
        }],
        vec![(processor, boundary_declaration())],
    )
    .expect("production observed CLAP fault route registration");
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "pc-c4-l1-clap-async-report-gate".into(),
            },
            revision,
        )
        .unwrap();
    let engine = &composition.engine;
    let generation_a =
        activate_generation_cold_l1(engine, "async-report initial generation did not activate");
    let endpoints_a = engine.plugin_state_handles(generation_a);
    assert_eq!(endpoints_a.len(), 1);
    assert_eq!(endpoints_a[0].processor, processor);
    apply_transport(
        &app,
        engine,
        processor,
        &[TransportApplicationCommand::Play],
        None,
    );
    let armed_normalized = 6.5 / 9.0;
    let (armed_outcome, armed_position) =
        fast_write(&app, engine, processor, target, armed_normalized);
    assert!(
        matches!(armed_outcome, FastControlOutcome::Delivered),
        "fault-arming production fast write was not delivered: {armed_outcome:?}"
    );
    let armed_pcm = run_paced(engine, 6);
    assert!(armed_pcm.frames >= 6 * BLOCK_FRAMES as u64);
    let stimulus_pass = drain_report_pass(
        engine,
        &composition.report_drain,
        &endpoints_a,
        generation_a,
        Some(generation_a),
    );
    assert!(
        stimulus_pass.events >= 2,
        "armed bad_time fixture did not emit duplicate real ABI output reports before reconnect: {stimulus_pass:?}"
    );
    assert_eq!(stimulus_pass.events, stimulus_pass.param_reports);
    assert!(
        stimulus_pass.reported >= 1,
        "the armed production write was not reported through the production drain: {stimulus_pass:?}"
    );
    let delayed_pcm = run_paced(engine, 6);
    assert!(delayed_pcm.frames >= 6 * BLOCK_FRAMES as u64);

    add_reconnect_clip(&mut app);
    let generation_b =
        activate_generation_cold_l1(engine, "async-report reattach activation did not activate");
    assert!(generation_b > generation_a);
    let endpoints_b = engine.plugin_state_handles(generation_b);
    assert_eq!(endpoints_b.len(), 1);
    assert_eq!(endpoints_b[0].processor, processor);

    let reactivation_pass = drain_report_pass(
        engine,
        &composition.report_drain,
        &endpoints_b,
        generation_b,
        Some(generation_b),
    );
    assert!(reactivation_pass.attached);
    assert!(!reactivation_pass.generation_gated);
    assert!(!reactivation_pass.inactive_gated);
    assert_eq!(reactivation_pass.drained, 1);
    assert_eq!(
        reactivation_pass.events, 0,
        "pre-reconnect output reports survived reactivation into the routing drain: {reactivation_pass:?}"
    );
    assert_eq!(reactivation_pass.param_reports, 0);
    assert_eq!(reactivation_pass.reported, 0);
    assert_eq!(reactivation_pass.no_pending, 0);

    apply_transport(
        &app,
        engine,
        processor,
        &[TransportApplicationCommand::Play],
        None,
    );
    let (rearmed_outcome, rearmed_position) =
        fast_write(&app, engine, processor, target, armed_normalized);
    assert!(
        matches!(rearmed_outcome, FastControlOutcome::Delivered),
        "post-reconnect fault-arming production fast write was not delivered: {rearmed_outcome:?}"
    );
    let post_reconnect_pcm = run_paced(engine, 10);
    assert!(post_reconnect_pcm.frames >= 10 * BLOCK_FRAMES as u64);

    let stale_pass = drain_report_pass(
        engine,
        &composition.report_drain,
        &endpoints_b,
        generation_a,
        Some(generation_b),
    );
    assert!(stale_pass.attached);
    assert_eq!(stale_pass.generation, generation_b);
    assert!(
        stale_pass.generation_gated,
        "stale-generation async drain was not generation-gated: {stale_pass:?}"
    );
    assert!(!stale_pass.inactive_gated);
    assert_eq!(stale_pass.drained, 0);
    assert_eq!(stale_pass.events, 0);
    assert_eq!(stale_pass.param_reports, 0);
    assert_eq!(stale_pass.reported, 0);
    assert_eq!(stale_pass.no_pending, 0);

    let current_pass = drain_report_pass(
        engine,
        &composition.report_drain,
        &endpoints_b,
        generation_b,
        Some(generation_b),
    );
    assert!(current_pass.attached);
    assert!(!current_pass.generation_gated);
    assert!(!current_pass.inactive_gated);
    assert_eq!(current_pass.drained, 1);
    assert!(
        current_pass.events >= 2,
        "post-reconnect bad_time fixture did not emit duplicate real ABI output reports: {current_pass:?}"
    );
    assert_eq!(
        current_pass.events, current_pass.param_reports,
        "bad_time output drain contained non-parameter events: {current_pass:?}"
    );
    assert!(
        current_pass.reported >= 1,
        "post-reconnect production write was not reported after the gated pass: {current_pass:?}"
    );
    assert_eq!(current_pass.unbound_param, 0);
    let mut repeat_event_counts = Vec::new();
    let mut repeat_param_report_counts = Vec::new();
    let mut repeat_pass = drain_report_pass(
        engine,
        &composition.report_drain,
        &endpoints_b,
        generation_b,
        Some(generation_b),
    );
    repeat_event_counts.push(repeat_pass.events);
    repeat_param_report_counts.push(repeat_pass.param_reports);
    for _ in 0..3 {
        if repeat_pass.events == 0 {
            break;
        }
        repeat_pass = drain_report_pass(
            engine,
            &composition.report_drain,
            &endpoints_b,
            generation_b,
            Some(generation_b),
        );
        repeat_event_counts.push(repeat_pass.events);
        repeat_param_report_counts.push(repeat_pass.param_reports);
    }
    assert_eq!(
        repeat_pass.events, 0,
        "post-reconnect report backlog never quiesced: {repeat_event_counts:?}"
    );
    assert_eq!(repeat_pass.param_reports, 0);

    println!(
        "pc-c4-l1-reconnect-async-report-gate {}",
        json!({
            "schema": "pc-c4-l1-reconnect-async-report-gate/v3",
            "head": git_head(),
            "format": probe.format,
            "production_wiring": {
                "seam": "PluginReportDrain::drain into RoutingControlDispatch::drain_output_reports",
                "route": "L1 OutOfProcessSpec test_fault",
                "generation_a": generation_a,
                "generation_b": generation_b,
            },
            "artifacts": {
                "fixture": {"path": probe.path, "size": fs::metadata(&probe.path).unwrap().len(), "sha256": probe.sha256},
                "staged_fixture": {"path": artifacts.staged_fixture, "size": artifacts.staged_size, "sha256": artifacts.staged_sha256},
                "runner": {"path": artifacts.runner_path, "size": artifacts.runner_size, "sha256": artifacts.runner_sha256, "resolution_env": runner_env},
                "ruviform_resolved_revision": ruviform_revision(),
            },
            "architecture_facts": {
                "output_event_carries_binding_token": false,
                "output_event_carries_graph_generation": false,
                "reactivation_pending_report_clear": "the pinned ruviform CLAP host adapter clears pending_reports in prepare_audio; reports emitted before detach therefore never reach the routing drain after reactivation",
                "generation_gate_layer": "RoutingControlDispatch::drain_output_reports rejects the whole drain pass before endpoint drains when the caller presents a stale generation; this is a separate protection layer from the adapter's reactivation clear",
                "measurement_decomposition": [
                    "pre-reconnect fixture emission is measured directly",
                    "reactivation drop before routing is measured directly",
                    "the generation gate contrast is measured with post-reconnect fixture reports because pre-reconnect reports cannot survive reactivation in this architecture",
                ],
            },
            "real_fixture_stimulus": {
                "descriptor": fault_descriptor.id,
                "arming_write_position": armed_position,
                "rearming_write_position": rearmed_position,
                "armed_normalized": armed_normalized,
                "armed_plain_range": "[6.0,7.0)",
                "law": "pinned CLAP test_fault bad_time mode emits one output ParamValue event for parameter id 0, value 0.0, frame offset u32::MAX on every armed process block",
                "processed_blocks_before_stimulus_drain": 6,
                "processed_blocks_left_undrained_before_reconnect": 6,
                "processed_blocks_after_reconnect_before_gate_contrast": 10,
            },
            "pre_reconnect_fixture_emission": {
                "generation": stimulus_pass.generation,
                "generation_gated": stimulus_pass.generation_gated,
                "drained": stimulus_pass.drained,
                "events": stimulus_pass.events,
                "param_reports": stimulus_pass.param_reports,
                "reported": stimulus_pass.reported,
                "no_pending": stimulus_pass.no_pending,
                "unbound_param": stimulus_pass.unbound_param,
                "duplicate_exact_shape": "events >= 2 and events == param_reports; the pinned fixture emits the same param/value/offset bad_time report on every armed process block",
            },
            "reactivation_drop_before_routing": {
                "generation": reactivation_pass.generation,
                "generation_gated": reactivation_pass.generation_gated,
                "inactive_gated": reactivation_pass.inactive_gated,
                "drained": reactivation_pass.drained,
                "events": reactivation_pass.events,
                "param_reports": reactivation_pass.param_reports,
                "reported": reactivation_pass.reported,
                "no_pending": reactivation_pass.no_pending,
                "meaning": "six armed pre-reconnect blocks were intentionally left undrained; none reached the post-reconnect routing drain",
            },
            "generation_gate_contrast": {
                "endpoint_identity": "both passes target the same post-reconnect endpoints_b backlog; only the presented generation credential changes",
                "stale_generation_pass": {
                    "endpoint_set": "endpoints_b",
                    "requested_generation": generation_a,
                    "active_generation_argument": generation_b,
                    "surface_generation": stale_pass.generation,
                    "generation_gated": stale_pass.generation_gated,
                    "inactive_gated": stale_pass.inactive_gated,
                    "drained": stale_pass.drained,
                    "events": stale_pass.events,
                    "param_reports": stale_pass.param_reports,
                    "reported": stale_pass.reported,
                    "no_pending": stale_pass.no_pending,
                },
                "current_generation_pass": {
                    "endpoint_set": "endpoints_b",
                    "requested_generation": generation_b,
                    "active_generation_argument": generation_b,
                    "surface_generation": current_pass.generation,
                    "generation_gated": current_pass.generation_gated,
                    "inactive_gated": current_pass.inactive_gated,
                    "drained": current_pass.drained,
                    "events": current_pass.events,
                    "param_reports": current_pass.param_reports,
                    "reported": current_pass.reported,
                    "no_pending": current_pass.no_pending,
                    "unbound_param": current_pass.unbound_param,
                    "repeat_pass_events": repeat_event_counts,
                    "repeat_pass_param_reports": repeat_param_report_counts,
                },
                "backlog_existence_proof": "the stale-credential pass against endpoints_b consumed zero events while the immediately following current-credential pass against the same endpoints_b consumed fixture reports that had remained queued; repeat drains then emptied the report pipeline",
            },
            "not_run": [
                "VST3 real async output-report stimulus (the pinned VST3 test_fault bad_time mode claims an infinite tail but emits no output ParamValue report)",
                "a pre-reconnect report reaching the post-reconnect generation gate (impossible in the current architecture because reactivation clears the adapter pending report backlog before routing)",
                "plugin GUI/editor notification (external gate #114/#176)",
            ],
        })
    );
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-pc-c4-l1-transport`)"]
fn pc_c4_l1_clap_reconnect_async_output_report_gate() {
    let (probe, _library) = load_clap();
    exercise_clap_async_output_report_gate(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-pc-c4-l1-transport`)"]
fn pc_c4_l1_vst3_reconnect_binding() {
    let (probe, _library) = load_vst3();
    exercise_reconnect_format(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-pc-c4-l1-transport`)"]
fn pc_c4_l1_clap_reconnect_binding() {
    let (probe, _library) = load_clap();
    exercise_reconnect_format(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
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

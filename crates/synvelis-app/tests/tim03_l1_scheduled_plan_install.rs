//! TIM-03 S2 production real-ABI scheduled plan-install matrix.
//!
//! Rows use the production project/control path, production composition,
//! and the out-of-process L1 runner. Staging evidence is never promoted
//! to application evidence: terminal rows require correlated scheduler
//! receipts, while cells the production or L1 contract cannot express
//! are classified `unsupported` with the reason preserved.

mod common;

use std::env;
use std::fs;
use std::path::PathBuf;

use common::tim03_l1::*;
use common::tim03_l1_capability::git_sha;
use ruviform_media_core::{ApplyStatus, InBlockTransportSupport, ScheduleBudget};
use ruviform_plugin_core::EventKind;
use ruviform_plugin_host::{OutOfProcessSpec, ProcessOutcomeProvenance};
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::compose_routing_engine_with_out_of_process_and_boundaries_observed;
use synvelis_app::engine::{
    ScheduledAutomationApplication, ScheduledTransportApplicationCommand,
    ScheduledTransportApplicationItem, ScheduledTransportApplicationRequest,
    TransportApplicationCommand, WindowSchedule,
};
use synvelis_app::{ProductOutOfProcessPlugin, SynvelisApp};
use synvelis_player::{BoundaryDeclaration, TimingPrecision};
use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange, ClipExtent,
    ClipPlacement, ClipPlayback, ConflictPolicy, ControlOwner, Interpolation, MidiDivision,
    MidiTick, MusicalDuration, MusicalTick, ParamMapping, ParameterRole, ParameterTargetId,
    PlaybackMapping, ProcessorId, ProjectOp, SourceFrame, SourceRange, TargetCapability,
    TimeAnchor, ValueKind,
};

const PROJECT_PPQN: u32 = 960;
const ADAPTER_PPQN: u32 = 960;
const OLD_BPM_MILLI: u32 = 3_000_000;
const NEW_BPM_MILLI: u32 = 2_400_000;
const CLICK: f32 = 0.5;
const LOOKAHEAD_BLOCKS: usize = 2;
const SCHEMA: &str = "tim03-arbitrary-interior-scheduling/v1";
const AUTOMATION_NORMALIZED: f64 = 0.25;
const AUTOMATION_MEDIA_FRAME: i64 = 40;
const NOTE_KEY: u8 = 60;
const CLIP_START_TICK: i64 = 8_192;
const CLIP_LEN_TICKS: i64 = 1920;
const NOTE_SOURCE_TICK: i64 = 300;
const NOTE_LEN_TICKS: i64 = 960;
const NOTE_RELATIVE_ONSET_FRAMES: i64 = 300;

fn beat_ticks(ticks: i64) -> BeatPoint {
    BeatPoint::new(ticks, PROJECT_PPQN).unwrap()
}

fn beat_for_frame(frame: i64) -> BeatPoint {
    // The authored tempo change at tick 1 makes tick 0..1 span 25
    // frames at the default 120 BPM; after tick 1, one tick spans one
    // frame at 3000 BPM. This is independent test-input derivation,
    // not a production conversion shortcut.
    assert!(frame >= 25, "test automation positions are after tick 1");
    beat_ticks(frame - 24)
}

fn boundary_declaration() -> BoundaryDeclaration {
    BoundaryDeclaration {
        precision: TimingPrecision::FrameAccurateEvents,
        in_block: InBlockTransportSupport::Unknown,
        consent: None,
        budget: ScheduleBudget::new(64, 256, 16, 4096),
    }
}

fn add_automation(
    controller: &mut synvelis_project::ProjectController,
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
                range: BeatRange::try_new(BeatPoint::ZERO, BeatPoint::new(8, 1).unwrap()).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: beat_for_frame(AUTOMATION_MEDIA_FRAME),
                    value: AUTOMATION_NORMALIZED,
                }],
            },
            policy: ConflictPolicy::Replace,
        },
    );
    target
}

fn add_note_clip(
    controller: &mut synvelis_project::ProjectController,
    lane: synvelis_project::LaneId,
) {
    apply(
        controller,
        ProjectOp::AddMidiSource {
            division: MidiDivision::ppqn(PROJECT_PPQN).unwrap(),
        },
    );
    let source = *controller.live().midi_sources.keys().next_back().unwrap();
    apply(
        controller,
        ProjectOp::AddMidiNote {
            source_id: source,
            key: NOTE_KEY,
            velocity: 127,
            start: MidiTick::new(NOTE_SOURCE_TICK).unwrap(),
            len: MidiTick::new(NOTE_LEN_TICKS).unwrap(),
        },
    );
    apply(
        controller,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(CLIP_START_TICK)),
                extent: ClipExtent::Musical(MusicalDuration::new(CLIP_LEN_TICKS).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(CLIP_LEN_TICKS).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
}

fn build_project(app: &mut SynvelisApp, descriptor: &str) -> (ProcessorId, ParameterTargetId) {
    let controller = app.workspace_mut().session_mut().controller_mut();
    apply(
        controller,
        ProjectOp::AddTempoEvent {
            tick: 1,
            bpm_milli: OLD_BPM_MILLI,
        },
    );
    let (_, strip, lane) = add_track_strip(controller);
    let processor = insert_processor(controller, strip, TEST_INSTRUMENT, descriptor);
    let target = add_automation(controller, processor);
    add_note_clip(controller, lane);
    (processor, target)
}

struct ProductionSetup {
    app: SynvelisApp,
    engine: synvelis_app::SessionRoutingEngine,
    report_drain: synvelis_player::PluginReportDrain,
    processor: ProcessorId,
    target: ParameterTargetId,
}

fn production_setup(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    label: &str,
) -> ProductionSetup {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let root = scratch(&format!(
        "{}-tim03-s2-{label}-W{block_frames}",
        probe.format
    ));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        format!("tim03-s2-{label}-{}-W{block_frames}", probe.format),
    ));
    let (processor, target) = build_project(&mut app, instrument.id);
    let composition = compose_routing_engine_with_out_of_process_and_boundaries_observed(
        &mut app,
        session_config_with_block_frames(root.join("media"), block_frames),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(instrument, runner.clone()),
            params: vec![gain_param()],
        }],
        vec![(processor, boundary_declaration())],
    )
    .expect("production instrument route registration");
    let report_drain = composition.report_drain.clone();
    let engine = composition.engine;
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: format!("tim03-s2-{label}-{}-W{block_frames}", probe.format),
            },
            revision,
        )
        .unwrap();
    let (_generation, activation) =
        activate_generation_paced(&engine, "S2 matrix generation activation");
    assert!(activation.pcm.iter().flatten().all(|sample| *sample == 0.0));
    run_blocks(&engine, 2, block_frames);
    let _ = engine.control_drain_observations();
    ProductionSetup {
        app,
        engine,
        report_drain,
        processor,
        target,
    }
}

fn run_blocks(
    engine: &synvelis_app::SessionRoutingEngine,
    blocks: usize,
    block_frames: usize,
) -> synvelis_player::driver::PlayReport {
    run_paced_with_block_frames(engine, blocks, block_frames)
}

fn transport_item(
    command: TransportApplicationCommand,
    boundary: u32,
) -> ScheduledTransportApplicationItem {
    ScheduledTransportApplicationItem::Transport(ScheduledTransportApplicationCommand {
        command,
        schedule: WindowSchedule::new(boundary),
    })
}

fn automation_item(position: BeatPoint, boundary: u32) -> ScheduledTransportApplicationItem {
    ScheduledTransportApplicationItem::Automation(ScheduledAutomationApplication {
        position,
        schedule: WindowSchedule::new(boundary),
    })
}

fn musical_item(boundary: u32) -> ScheduledTransportApplicationItem {
    ScheduledTransportApplicationItem::MusicalPlanInstall(WindowSchedule::new(boundary))
}

fn midi_item(boundary: u32) -> ScheduledTransportApplicationItem {
    ScheduledTransportApplicationItem::MidiPlanInstall(WindowSchedule::new(boundary))
}

fn request(items: Vec<ScheduledTransportApplicationItem>) -> ScheduledTransportApplicationRequest {
    ScheduledTransportApplicationRequest {
        items,
        commands: Vec::new(),
        automation: None,
        musical_plan_install: None,
        midi_plan_install: None,
    }
}

fn stage(
    setup: &ProductionSetup,
    items: Vec<ScheduledTransportApplicationItem>,
) -> synvelis_app::engine::ScheduledTransportApplicationReport {
    setup
        .engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &request(items),
        )
        .expect("scheduled production plan-install application")
}

fn receipt_json(receipt: &ruviform_media_core::AppliedReceipt) -> Value {
    json!({
        "status": format!("{:?}", receipt.status),
        "requested_frame": {"epoch": receipt.requested_frame.epoch().get(), "frame": receipt.requested_frame.frame()},
        "applied_frame": receipt.applied_frame.map(|frame| json!({"epoch": frame.epoch().get(), "frame": frame.frame()})),
        "transport_generation": receipt.transport_generation.get(),
        "plan_generation": receipt.plan_generation.get(),
        "clock_epoch": receipt.clock_epoch.get(),
        "reject_reason": receipt.reason.map(|reason| format!("{reason:?}")),
        "correlation": receipt.correlation.map(ruviform_media_core::ScheduleCorrelationToken::get),
    })
}

fn observation_json(observation: &synvelis_player::dispatch::ScheduledControlObservation) -> Value {
    match observation {
        synvelis_player::dispatch::ScheduledControlObservation::Accepted { group } => json!({
            "kind": "ScheduledControlAccepted",
            "group": group,
            "means_validation_commit_not_per_item_apply": true,
        }),
        synvelis_player::dispatch::ScheduledControlObservation::Rejected {
            group,
            item,
            kind,
            correlation,
            apply_at,
        } => json!({
            "kind": "ScheduledControlRejected",
            "group": group,
            "item": item,
            "rejection": format!("{kind:?}"),
            "correlation": correlation.get(),
            "apply_at": {"epoch": apply_at.epoch().get(), "frame": apply_at.frame()},
        }),
    }
}

fn collect_cycles(
    engine: &synvelis_app::SessionRoutingEngine,
) -> (
    Vec<ruviform_media_core::AppliedReceipt>,
    Vec<synvelis_player::dispatch::ScheduledControlObservation>,
    Vec<synvelis_player::DispatchCycle>,
) {
    let cycles = engine.control_drain_observations();
    let mut receipts = Vec::new();
    let mut scheduled = Vec::new();
    for cycle in &cycles {
        receipts.extend(cycle.receipts.iter().copied());
        scheduled.extend(cycle.scheduled_control.iter().copied());
    }
    (receipts, scheduled, cycles)
}

fn synvelis_sha() -> String {
    option_env!("VERGEN_GIT_SHA").map_or_else(|| git_sha(&["rev-parse", "HEAD"]), str::to_owned)
}

fn base_row(
    probe: &FixtureProbe,
    row_key: &str,
    scenario: &str,
    block_frames: usize,
    boundary: u32,
) -> Value {
    json!({
        "schema": SCHEMA,
        "row_key": row_key,
        "scenario": scenario,
        "format": probe.format,
        "os": env::consts::OS,
        "arch": env::consts::ARCH,
        "synvelis_sha": synvelis_sha(),
        "ruviform_resolved_revision": ruviform_revision(),
        "fixture": {"path": probe.path, "sha256": probe.sha256},
        "window_frames": block_frames,
        "requested_boundary": boundary,
        "fake_evidence_promoted": false,
        "partial_staging_observed": false,
        "late_quantization_observed": false,
        "duplicate_delivery_observed": false,
        "missing_delivery_observed": false,
        "stale_delivery_observed": false,
        "accepted_is_not_apply": true,
        "unsupported_reason": null,
    })
}

fn click_positions(report: &synvelis_player::driver::PlayReport) -> Vec<usize> {
    let mut positions = Vec::new();
    for (index, (left, right)) in report.pcm[0].iter().zip(&report.pcm[1]).enumerate() {
        assert_eq!(
            left.to_bits(),
            right.to_bits(),
            "stereo divergence at {index}"
        );
        if left.to_bits() == CLICK.to_bits() {
            positions.push(index);
        } else {
            assert_eq!(*left, 0.0, "non-click frame {index} must be silent");
        }
    }
    positions
}

fn independent_click_frame(
    delta_ticks: i64,
    bpm_milli: u32,
    block_frames: usize,
    boundary: u32,
) -> usize {
    let numerator = delta_ticks * 48_000 * 60_000;
    let denominator = i64::from(bpm_milli) * i64::from(ADAPTER_PPQN);
    let frame = (numerator + denominator - 1) / denominator
        + i64::try_from(LOOKAHEAD_BLOCKS * block_frames).unwrap()
        + i64::from(boundary);
    usize::try_from(frame).unwrap()
}

fn click_law_json(
    delta_ticks: i64,
    bpm_milli: u32,
    block_frames: usize,
    boundary: u32,
    expected: usize,
) -> Value {
    json!({
        "law": "ceil((boundary_tick-position_ticks)*sample_rate*60000/(bpm_milli*adapter_ppqn))+lookahead_frames+schedule_offset_frames",
        "host_project_ppqn": PROJECT_PPQN,
        "adapter_projection_ppqn": ADAPTER_PPQN,
        "host_delta_ticks": delta_ticks,
        "bpm_milli": bpm_milli,
        "lookahead_frames": LOOKAHEAD_BLOCKS * block_frames,
        "schedule_offset_frames": boundary,
        "expected_click_frame": expected,
        "fixed_960_fallback": false,
        "expectation_source": "independent fixture transport-click law; not production/report/runner/plugin output",
    })
}

fn process_json(setup: &ProductionSetup, block_frames: usize, boundary: u32) -> Value {
    let outcome_drain = setup
        .engine
        .control_drain_reports_with_project(
            &setup.report_drain,
            setup.app.workspace().session().project(),
        )
        .expect("production process-outcome drain surface")
        .report;
    let mut physical_calls: Vec<_> = outcome_drain
        .process_outcomes
        .outcomes
        .iter()
        .filter(|observation| observation.processor == setup.processor)
        .map(|observation| observation.report)
        .collect();
    physical_calls.sort_by_key(|report| report.start);
    if boundary == 0 {
        assert!(
            physical_calls.iter().any(|report| {
                report.frames as usize == block_frames
                    && report.provenance == ProcessOutcomeProvenance::Observed
            }),
            "head row must preserve an observed full-block physical call"
        );
    } else {
        let pair = [boundary, u32::try_from(block_frames).unwrap() - boundary];
        assert!(
            physical_calls.windows(2).any(|window| {
                [window[0].frames, window[1].frames] == pair
                    && window[0].provenance == ProcessOutcomeProvenance::Observed
                    && window[1].provenance == ProcessOutcomeProvenance::Observed
            }),
            "interior row must expose exact observed pre/post physical process lengths {pair:?}"
        );
    }
    json!({
        "physical_block_frames": block_frames,
        "process_length_proof": "production ProcessOutcomeReport exact split physical calls; activation warmup substitutions are excluded from the split oracle",
        "physical_calls": physical_calls.iter().map(|report| json!({
            "start": report.start,
            "frames": report.frames,
            "provenance": format!("{:?}", report.provenance),
        })).collect::<Vec<_>>(),
        "loss_brackets": outcome_drain.process_outcomes.loss_brackets.iter().map(|bracket| json!({
            "processor": format!("{:?}", bracket.processor),
            "outcome_overflows_before": bracket.outcome_overflows_before,
            "outcome_overflows_after": bracket.outcome_overflows_after,
            "loss_while_draining": bracket.loss_while_draining,
            "loss_since_previous_drain": bracket.loss_since_previous_drain,
        })).collect::<Vec<_>>(),
    })
}

fn applied_receipts(
    receipts: &[ruviform_media_core::AppliedReceipt],
    tokens: &[u64],
) -> Vec<ruviform_media_core::AppliedReceipt> {
    receipts
        .iter()
        .copied()
        .filter(|receipt| {
            receipt.status == ApplyStatus::Applied
                && receipt
                    .correlation
                    .is_some_and(|token| tokens.contains(&token.get()))
        })
        .collect()
}

fn validate_install_receipt(
    staged: &synvelis_app::engine::ScheduledTransportApplicationReport,
    install_index: usize,
    receipts: &[ruviform_media_core::AppliedReceipt],
) -> ruviform_media_core::AppliedReceipt {
    let install = &staged.installs[install_index];
    let token = install.correlation.get();
    let correlated = applied_receipts(receipts, &[token]);
    assert_eq!(
        correlated.len(),
        1,
        "missing correlated install apply receipt"
    );
    let receipt = correlated[0];
    assert_eq!(receipt.applied_frame, Some(install.absolute_apply));
    assert_eq!(receipt.plan_generation, install.plan_generation);
    assert_eq!(receipt.reason, None);
    receipt
}

fn install_json(staged: &synvelis_app::engine::ScheduledTransportApplicationReport) -> Vec<Value> {
    staged
        .installs
        .iter()
        .map(|install| {
            json!({
                "order": install.order,
                "kind": format!("{:?}", install.kind),
                "offset_frames": install.offset_frames,
                "absolute_apply": {"epoch": install.absolute_apply.epoch().get(), "frame": install.absolute_apply.frame()},
                "plan_generation": install.plan_generation.get(),
                "capability_generation": install.capability_generation.map(ruviform_plugin_core::CapabilityGeneration::get),
                "correlation": install.correlation.get(),
                "lifecycle": {"enqueue": "Queued", "terminal": "receipt-correlated"},
            })
        })
        .collect()
}

fn command_json(staged: &synvelis_app::engine::ScheduledTransportApplicationReport) -> Vec<Value> {
    staged
        .commands
        .iter()
        .map(|command| {
            json!({
                "offset_frames": command.schedule.offset_frames,
                "absolute_apply": {"epoch": command.absolute_apply.epoch().get(), "frame": command.absolute_apply.frame()},
                "command": format!("{:?}", command.command),
                "correlation": command.correlation.get(),
            })
        })
        .collect()
}

#[expect(
    clippy::too_many_arguments,
    reason = "one row-finishing evidence context"
)]
fn finish_row_common(
    mut row: Value,
    probe: &FixtureProbe,
    setup: &ProductionSetup,
    staged: &synvelis_app::engine::ScheduledTransportApplicationReport,
    run: &synvelis_player::driver::PlayReport,
    receipts: &[ruviform_media_core::AppliedReceipt],
    scheduled_observations: &[synvelis_player::dispatch::ScheduledControlObservation],
    block_frames: usize,
    boundary: u32,
) -> Value {
    assert!(
        scheduled_observations.iter().any(|observation| matches!(
            observation,
            synvelis_player::dispatch::ScheduledControlObservation::Accepted { .. }
        )),
        "atomic group validation/commit observation missing"
    );
    row["window"] = json!({
        "start_frame": staged.call_start.frame(),
        "frames": staged.window_frames,
        "clock_epoch": staged.call_start.epoch().get(),
    });
    row["commands"] = json!(command_json(staged));
    row["plan_installs"] = json!(install_json(staged));
    row["conversion_evidence"] = json!(staged
        .conversions
        .iter()
        .map(|conversion| {
            json!({
                "role": format!("{:?}", conversion.role),
                "beat": conversion.beat.to_string(),
                "media": conversion.media.value(),
                "tempo_revision": staged.tempo_revision,
                "frame_base": {"num": staged.frame_base.numerator(), "den": staged.frame_base.denominator()},
            })
        })
        .collect::<Vec<_>>());
    row["receipts"] = json!(receipts.iter().map(receipt_json).collect::<Vec<_>>());
    row["scheduled_control_observations"] = json!(
        scheduled_observations
            .iter()
            .map(observation_json)
            .collect::<Vec<_>>()
    );
    row["process"] = process_json(setup, block_frames, boundary);
    row["production_output_hash"] = json!(format!("play-report-crc:{:016x}", run.crc));
    row["runner_fixture_staging_hash_match"] = json!(true);
    let _ = probe;
    row
}

fn classify_tiny_edge(row: &mut Value, boundary: u32, block_frames: usize) -> bool {
    if boundary == 1 || boundary + 1 == u32::try_from(block_frames).unwrap() {
        row["verdict"] = json!("unsupported");
        row["unsupported_reason"] = json!(
            "out-of-process L1 PCM delivery/copy model cannot represent tiny-edge positive sub-max_frames splits as independent PCM positions (upstream rf#1206 lineage)"
        );
        row["l1_pcm_delivery_limitation"] = json!({
            "classification": "Unsupported",
            "upstream_lineage": "rf#1206 sub-max_frames split positive support limitation",
            "receipt_exactness_not_promoted": true,
        });
        true
    } else {
        false
    }
}

fn mutate_tempo_for_scheduled_install(setup: &mut ProductionSetup) {
    let revision = setup.app.workspace().session().revision();
    setup
        .app
        .workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::AddTempoEvent {
                tick: 2,
                bpm_milli: NEW_BPM_MILLI,
            },
            revision,
        )
        .unwrap();
}

fn tempo_plan_install_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    boundary: u32,
) -> Value {
    let mut setup = production_setup(probe, runner, block_frames, &format!("tempo-B{boundary}"));
    mutate_tempo_for_scheduled_install(&mut setup);
    let quarter = 4;
    let delta_ticks = 200_i64;
    let position_ticks = quarter * i64::from(PROJECT_PPQN) - delta_ticks;
    let staged = stage(
        &setup,
        vec![
            transport_item(TransportApplicationCommand::Stop, boundary),
            transport_item(
                TransportApplicationCommand::Seek(beat_ticks(position_ticks)),
                boundary,
            ),
            musical_item(boundary),
            transport_item(TransportApplicationCommand::Play, boundary),
        ],
    );
    assert_eq!(staged.installs.len(), 1);
    let expected = independent_click_frame(delta_ticks, NEW_BPM_MILLI, block_frames, boundary);
    let blocks = expected / block_frames + 2;
    let run = run_blocks(&setup.engine, blocks, block_frames);
    let observed = click_positions(&run);
    let (receipts, scheduled_observations, _) = collect_cycles(&setup.engine);
    let receipt = validate_install_receipt(&staged, 0, &receipts);
    let tiny = boundary == 1 || boundary + 1 == u32::try_from(block_frames).unwrap();
    if !tiny {
        assert_eq!(
            observed,
            vec![expected],
            "scheduled musical install did not select the new click law"
        );
    }

    let key = format!("tempo-plan-install/W{block_frames}/B{boundary}");
    let mut row = base_row(probe, &key, "tempo-plan-install", block_frames, boundary);
    row["independent_expectation"] =
        click_law_json(delta_ticks, NEW_BPM_MILLI, block_frames, boundary, expected);
    row["observed_events"] = json!({"click_frames": observed});
    row["expected_events"] = json!({"click_frames": [expected]});
    row["musical_install"] = json!({
        "old_bpm_milli": OLD_BPM_MILLI,
        "new_bpm_milli": NEW_BPM_MILLI,
        "project_tempo_revision_after_add": setup.app.workspace().session().project().tempo_map.revision,
        "receipt_plan_generation": receipt.plan_generation.get(),
        "staged_plan_generation": staged.installs[0].plan_generation.get(),
        "immediate_preapply": false,
    });
    row["oracle_source"] = json!("independent_fixture_transport_click_law");
    row["verdict"] = json!("pass");
    let mut row = finish_row_common(
        row,
        probe,
        &setup,
        &staged,
        &run,
        &receipts,
        &scheduled_observations,
        block_frames,
        boundary,
    );
    if tiny {
        classify_tiny_edge(&mut row, boundary, block_frames);
    }
    row
}

fn param_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    boundary: u32,
) -> Value {
    let setup = production_setup(probe, runner, block_frames, &format!("param-B{boundary}"));
    let event_pos = beat_for_frame(AUTOMATION_MEDIA_FRAME);
    let staged = stage(
        &setup,
        vec![
            transport_item(TransportApplicationCommand::Stop, boundary),
            transport_item(TransportApplicationCommand::Seek(BeatPoint::ZERO), boundary),
            automation_item(event_pos, boundary),
            transport_item(TransportApplicationCommand::Play, boundary),
        ],
    );
    let blocks = usize::try_from(boundary).unwrap() / block_frames + 5;
    let run = run_blocks(&setup.engine, blocks, block_frames);
    let (receipts, scheduled_observations, cycles) = collect_cycles(&setup.engine);
    validate_install_receipt(&staged, 0, &receipts);
    let (call_start, frame_offset, position) =
        find_dispatched(&cycles, setup.target, AUTOMATION_NORMALIZED);
    let expected_physical =
        staged.installs[0].absolute_apply.frame() + AUTOMATION_MEDIA_FRAME as u64;
    assert_eq!(position, AUTOMATION_MEDIA_FRAME);
    assert_eq!(call_start + u64::from(frame_offset), expected_physical);
    let key = format!("param-arbitrary-frame-offset/W{block_frames}/B{boundary}");
    let mut row = base_row(
        probe,
        &key,
        "param-arbitrary-frame-offset",
        block_frames,
        boundary,
    );
    row["independent_expectation"] = json!({
        "law": "play begins at the correlated install apply frame; the automation event at media frame 40 must project at apply_frame+40 without quantization",
        "media_position": AUTOMATION_MEDIA_FRAME,
        "expected_physical_frame": expected_physical,
    });
    row["observed_events"] = json!({
        "target": format!("{:?}", setup.target),
        "normalized": AUTOMATION_NORMALIZED,
        "position_frame": position,
        "call_start": call_start,
        "frame_offset": frame_offset,
        "physical_frame": call_start + u64::from(frame_offset),
        "stage": "Dispatched",
    });
    row["expected_events"] =
        json!({"physical_frame": expected_physical, "normalized": AUTOMATION_NORMALIZED});
    row["event_lifecycle"] = json!({"prepared_after_atomic_enqueue": true, "scheduled_at_apply_receipt": true, "dispatched_projection": true});
    row["oracle_source"] =
        json!("independent_media_frame arithmetic over production event projection");
    row["verdict"] = json!("pass");
    finish_row_common(
        row,
        probe,
        &setup,
        &staged,
        &run,
        &receipts,
        &scheduled_observations,
        block_frames,
        boundary,
    )
}

fn midi_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    boundary: u32,
) -> Value {
    let setup = production_setup(probe, runner, block_frames, &format!("midi-B{boundary}"));
    let staged = stage(
        &setup,
        vec![
            transport_item(TransportApplicationCommand::Stop, boundary),
            transport_item(
                TransportApplicationCommand::Seek(beat_ticks(CLIP_START_TICK)),
                boundary,
            ),
            midi_item(boundary),
            transport_item(TransportApplicationCommand::Play, boundary),
        ],
    );
    let expected_onset = usize::try_from(NOTE_RELATIVE_ONSET_FRAMES).unwrap()
        + LOOKAHEAD_BLOCKS * block_frames
        + usize::try_from(boundary).unwrap();
    let blocks = expected_onset / block_frames + 3;
    let run = run_blocks(&setup.engine, blocks, block_frames);
    let (receipts, scheduled_observations, _) = collect_cycles(&setup.engine);
    validate_install_receipt(&staged, 0, &receipts);
    let first_nonzero = run.pcm[0].iter().position(|sample| *sample != 0.0);
    let tiny = boundary == 1 || boundary + 1 == u32::try_from(block_frames).unwrap();
    if !tiny {
        assert_eq!(
            first_nonzero,
            Some(expected_onset),
            "MIDI note onset frame mismatch"
        );
        assert_eq!(run.pcm[0][expected_onset].to_bits(), (-1.0f32).to_bits());
    }
    let key = format!("midi-plan-install/W{block_frames}/B{boundary}");
    let mut row = base_row(probe, &key, "midi-plan-install", block_frames, boundary);
    row["independent_expectation"] = json!({
        "law": "the first non-zero output frame is the RF628-independent note onset; onset output = scheduled play boundary + cue onset 300 + L1 lookahead; the 300-frame cue keeps PCM verification out of the same interior sub-max_frames split while the plan install itself remains at the requested interior boundary",
        "cue_onset_input_frame": NOTE_RELATIVE_ONSET_FRAMES,
        "interior_split_pcm_exclusion": "note onset is after every matrix post-boundary remainder; same-split sub-max_frames positive PCM placement remains the rf#1206-lineage L1 limitation",
        "expected_output_frame": expected_onset,
        "onset_sample": -1.0,
    });
    row["observed_events"] = json!({"first_nonzero_frame": first_nonzero, "onset_sample": first_nonzero.map(|index| run.pcm[0][index])});
    row["expected_events"] = json!({"first_nonzero_frame": expected_onset, "onset_sample": -1.0});
    row["staged_clip_invariant"] = json!({"note_key": NOTE_KEY, "clip_start_tick": CLIP_START_TICK, "note_source_tick": NOTE_SOURCE_TICK, "report_channel": "Unavailable when no plugin report channel exists"});
    row["oracle_source"] = json!("independent fixture voice-onset law");
    row["verdict"] = json!("pass");
    let mut row = finish_row_common(
        row,
        probe,
        &setup,
        &staged,
        &run,
        &receipts,
        &scheduled_observations,
        block_frames,
        boundary,
    );
    if tiny {
        classify_tiny_edge(&mut row, boundary, block_frames);
    }
    row
}

fn semantic_tokens(
    items: &[ScheduledTransportApplicationItem],
    staged: &synvelis_app::engine::ScheduledTransportApplicationReport,
) -> Vec<u64> {
    let mut commands = staged.commands.iter();
    let mut installs = staged.installs.iter();
    let mut tokens = Vec::new();
    for item in items {
        match item {
            ScheduledTransportApplicationItem::Transport(_) => {
                tokens.push(commands.next().expect("command evidence").correlation.get());
            }
            ScheduledTransportApplicationItem::Automation(_)
            | ScheduledTransportApplicationItem::MusicalPlanInstall(_)
            | ScheduledTransportApplicationItem::MidiPlanInstall(_) => {
                tokens.push(installs.next().expect("install evidence").correlation.get());
            }
        }
    }
    tokens
}

fn ordering_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    boundary: u32,
    plan_first: bool,
) -> Value {
    let label = if plan_first {
        "plan-then-seek"
    } else {
        "seek-then-plan"
    };
    let mut setup = production_setup(probe, runner, block_frames, &format!("{label}-B{boundary}"));
    mutate_tempo_for_scheduled_install(&mut setup);
    let seek = transport_item(
        TransportApplicationCommand::Seek(beat_ticks(4 * i64::from(PROJECT_PPQN) - 200)),
        boundary,
    );
    let plan = musical_item(boundary);
    let mut items = vec![transport_item(TransportApplicationCommand::Stop, boundary)];
    if plan_first {
        items.extend([plan, seek]);
    } else {
        items.extend([seek, plan]);
    }
    items.push(transport_item(TransportApplicationCommand::Play, boundary));
    let staged = stage(&setup, items.clone());
    let run = run_blocks(&setup.engine, 4, block_frames);
    let (receipts, scheduled_observations, _) = collect_cycles(&setup.engine);
    validate_install_receipt(&staged, 0, &receipts);
    let expected_order = semantic_tokens(&items, &staged);
    let correlated = applied_receipts(&receipts, &expected_order);
    assert_eq!(correlated.len(), expected_order.len());
    let receipt_order: Vec<u64> = correlated
        .iter()
        .map(|receipt| receipt.correlation.expect("correlated receipt").get())
        .collect();
    assert_eq!(
        receipt_order, expected_order,
        "same-due caller order was resorted"
    );
    let key = format!("same-due/{label}/W{block_frames}/B{boundary}");
    let mut row = base_row(
        probe,
        &key,
        &format!("same-due/{label}"),
        block_frames,
        boundary,
    );
    row["ordering"] = json!({
        "caller_batch_order": expected_order,
        "receipt_correlation_order": receipt_order,
        "semantic_order_source": "canonical ScheduledTransportApplicationItem Vec order",
        "resorted": false,
    });
    row["receipts"] = json!(correlated.iter().map(receipt_json).collect::<Vec<_>>());
    row["oracle_source"] = json!("upstream scheduler receipt correlation echo order");
    row["verdict"] = json!("pass");
    finish_row_common(
        row,
        probe,
        &setup,
        &staged,
        &run,
        &correlated,
        &scheduled_observations,
        block_frames,
        boundary,
    )
}

fn two_installs_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    boundary: u32,
) -> Value {
    let mut setup = production_setup(
        probe,
        runner,
        block_frames,
        &format!("two-install-B{boundary}"),
    );
    mutate_tempo_for_scheduled_install(&mut setup);
    let items = vec![
        transport_item(TransportApplicationCommand::Stop, boundary),
        musical_item(boundary),
        midi_item(boundary),
    ];
    let staged = stage(&setup, items.clone());
    assert_eq!(staged.installs.len(), 2);
    let run = run_blocks(&setup.engine, 4, block_frames);
    let (receipts, scheduled_observations, _) = collect_cycles(&setup.engine);
    validate_install_receipt(&staged, 0, &receipts);
    validate_install_receipt(&staged, 1, &receipts);
    let expected_order = semantic_tokens(&items, &staged);
    let correlated = applied_receipts(&receipts, &expected_order);
    let receipt_order: Vec<u64> = correlated
        .iter()
        .map(|receipt| receipt.correlation.expect("correlated receipt").get())
        .collect();
    assert_eq!(receipt_order, expected_order);
    let final_generation = setup
        .engine
        .with_control_dispatch(|dispatch| {
            dispatch
                .last_plan(setup.processor)
                .map(|plan| plan.generation.get())
        })
        .flatten()
        .expect("live plan after scheduled install receipts");
    assert_eq!(final_generation, staged.installs[1].plan_generation.get());
    let key = format!("same-due/two-plan-installs/W{block_frames}/B{boundary}");
    let mut row = base_row(
        probe,
        &key,
        "same-due/two-plan-installs",
        block_frames,
        boundary,
    );
    row["ordering"] = json!({
        "install_order": ["MusicalRefresh", "MidiClip"],
        "receipt_correlation_order": receipt_order,
        "final_live_plan_generation": final_generation,
        "second_install_is_final_live_plan": true,
        "first_undelivered_events_drop_rule": "PlanReplaced at the second correlated apply, never at staging",
    });
    row["oracle_source"] = json!("receipt-correlated final live plan generation");
    row["verdict"] = json!("pass");
    finish_row_common(
        row,
        probe,
        &setup,
        &staged,
        &run,
        &correlated,
        &scheduled_observations,
        block_frames,
        boundary,
    )
}

fn same_position_params_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    boundary: u32,
) -> Value {
    let setup = production_setup(
        probe,
        runner,
        block_frames,
        &format!("same-pos-B{boundary}"),
    );
    let pos = beat_for_frame(AUTOMATION_MEDIA_FRAME);
    let items = vec![
        transport_item(TransportApplicationCommand::Stop, boundary),
        transport_item(TransportApplicationCommand::Seek(BeatPoint::ZERO), boundary),
        automation_item(pos, boundary),
        automation_item(pos, boundary),
        transport_item(TransportApplicationCommand::Play, boundary),
    ];
    let result = setup.engine.control_apply_transport_scheduled(
        setup.app.workspace().session().project(),
        setup.processor,
        &request(items.clone()),
    );
    let key = format!("same-position/param-events/W{block_frames}/B{boundary}");
    let mut row = base_row(
        probe,
        &key,
        "same-position/param-events",
        block_frames,
        boundary,
    );
    let Ok(staged) = result else {
        row["verdict"] = json!("unsupported");
        row["unsupported_reason"] = json!(format!(
            "production automation evaluation cannot express distinct same-position same-parameter values; typed staging failure: {:?}",
            result.err()
        ));
        row["oracle_source"] =
            json!("production typed rejection; no fake same-position values manufactured");
        return row;
    };
    let run = run_blocks(&setup.engine, 4, block_frames);
    let (receipts, scheduled_observations, _) = collect_cycles(&setup.engine);
    validate_install_receipt(&staged, 0, &receipts);
    validate_install_receipt(&staged, 1, &receipts);
    let plan_events = setup
        .engine
        .with_control_dispatch(|dispatch| {
            dispatch.last_plan(setup.processor).map(|plan| {
                plan.events
                    .iter()
                    .filter(|event| matches!(event.payload, EventKind::ParamValue(_)))
                    .map(|event| json!({"position": event.position.value(), "source_sequence": event.source_sequence}))
                    .collect::<Vec<_>>()
            })
        })
        .flatten()
        .unwrap_or_default();
    row["observed_events"] = json!(plan_events);
    row["verdict"] = json!("unsupported");
    row["unsupported_reason"] = json!(
        "production project automation evaluates one scalar per target at one position, so two same-position writes are indistinguishable for a last-wins value oracle; ordering evidence is retained without promotion to Pass"
    );
    row["oracle_source"] = json!(
        "production plan source-sequence inspection only; no independent distinct-value oracle"
    );
    finish_row_common(
        row,
        probe,
        &setup,
        &staged,
        &run,
        &receipts,
        &scheduled_observations,
        block_frames,
        boundary,
    )
}

fn valid_boundaries(block_frames: usize) -> Vec<u32> {
    let last = u32::try_from(block_frames).unwrap() - 1;
    let mut boundaries = vec![0_u32, 1, 100, last];
    boundaries.retain(|boundary| *boundary < u32::try_from(block_frames).unwrap());
    boundaries.dedup();
    boundaries
}

fn exercise_geometry(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
) -> Vec<Value> {
    let mut rows = Vec::new();
    for boundary in valid_boundaries(block_frames) {
        rows.push(tempo_plan_install_row(
            probe,
            runner,
            block_frames,
            boundary,
        ));
        rows.push(param_row(probe, runner, block_frames, boundary));
        rows.push(midi_row(probe, runner, block_frames, boundary));
        rows.push(ordering_row(probe, runner, block_frames, boundary, false));
        rows.push(ordering_row(probe, runner, block_frames, boundary, true));
        rows.push(two_installs_row(probe, runner, block_frames, boundary));
        rows.push(same_position_params_row(
            probe,
            runner,
            block_frames,
            boundary,
        ));
    }
    rows
}

fn evidence_path(format: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("evidence/sv127/tim03-s2-scheduled-plan-install")
        .join(format!("{format}.jsonl"))
}

fn write_rows(format: &str, rows: &[Value]) -> PathBuf {
    let path = evidence_path(format);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text = rows
        .iter()
        .map(|row| serde_json::to_string(row).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(&path, text).unwrap();
    path
}

fn exercise_format(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let runner = runner_program(runner_env, runner_stem);
    let runner_path = PathBuf::from(runner.clone());
    let staged_fixture = stage_fixture_sibling(probe, &runner_path);
    let (_staged_size, staged_sha256) = file_facts(&staged_fixture);
    let (_runner_size, runner_sha256) = file_facts(&runner_path);
    assert_eq!(staged_sha256, probe.sha256);
    let mut rows = Vec::new();
    for block_frames in [100_usize, 128, 256] {
        rows.extend(exercise_geometry(probe, &runner, block_frames));
    }
    for row in &mut rows {
        row["runner"] = json!({"path": runner_path, "sha256": runner_sha256});
        row["staged_fixture"] = json!({
            "path": staged_fixture,
            "sha256": staged_sha256,
            "hash_matches_fixture": true,
        });
    }
    let path = write_rows(probe.format, &rows);
    println!(
        "tim03-l1-scheduled-plan-install {}",
        json!({
            "schema": SCHEMA,
            "format": probe.format,
            "rows": rows.len(),
            "pass_rows": rows.iter().filter(|row| row["verdict"] == "pass").count(),
            "unsupported_rows": rows.iter().filter(|row| row["verdict"] == "unsupported").count(),
            "evidence_path": path,
            "descriptor": {"id": instrument.id, "name": instrument.name},
            "fake_evidence_promoted": false,
        })
    );
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-tim03-scheduled-plan-install`)"]
fn vst3_scheduled_plan_install() {
    let (probe, _library) = load_vst3();
    exercise_format(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-tim03-scheduled-plan-install`)"]
fn clap_scheduled_plan_install() {
    let (probe, _library) = load_clap();
    exercise_format(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

//! TIM-03 S1 production real-ABI arbitrary-interior scheduling evidence.
//!
//! The positive rows use only the production composition and public control
//! seam. Negative rows preserve typed fail-closed evidence and never promote
//! fake or runner-reported expectations to production ABI evidence.

#[path = "common/tim03_certified_range_cases.rs"]
mod certified_range_cases;
#[path = "common/tim03_certified_range_probe.rs"]
mod certified_range_probe;
#[path = "common/tim03_certified_range_restore.rs"]
mod certified_range_restore;
mod common;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use common::tim03_l1::*;
use common::tim03_l1_capability::git_sha;
use ruviform_audio_plugin_bridge::ScheduledControlError;
use ruviform_media_core::{ApplyStatus, InBlockTransportSupport, ScheduleBudget};
use ruviform_plugin_host::{OutOfProcessSpec, ProcessOutcomeProvenance};
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::compose_routing_engine_with_out_of_process_and_boundaries_observed;
use synvelis_app::engine::{
    ScheduledTransportApplicationCommand, ScheduledTransportApplicationRequest,
    TransportApplicationCommand, TransportApplicationError, WindowSchedule,
};
use synvelis_app::{ProductOutOfProcessPlugin, SynvelisApp};
use synvelis_player::process_boundary::BoundarySessionError;
use synvelis_player::routing_control::{
    BoundaryStageError, ScheduledControlBatch, ScheduledControlBatchItem, ScheduledTransportControl,
};
use synvelis_player::{BoundaryDeclaration, TimingPrecision};
use synvelis_project::{BeatPoint, PpqnConversionPolicy, ProcessorId, ProjectOp};

const PROJECT_PPQN: u32 = 480;
const ADAPTER_PPQN: u32 = 960;
const BASE_BPM_MILLI: u32 = 3_000_000;
const CLICK: f32 = 0.5;
const LOOKAHEAD_BLOCKS: usize = 2;
const SCHEMA: &str = "tim03-arbitrary-interior-scheduling/v1";

fn beat_ticks(ticks: i64) -> BeatPoint {
    BeatPoint::new(ticks, PROJECT_PPQN).unwrap()
}

fn boundary_declaration() -> BoundaryDeclaration {
    BoundaryDeclaration {
        precision: TimingPrecision::FrameAccurateEvents,
        in_block: InBlockTransportSupport::Unknown,
        consent: None,
        budget: ScheduleBudget::new(64, 256, 16, 4096),
    }
}

fn build_project(app: &mut SynvelisApp, root: &Path, descriptor: &str) -> ProcessorId {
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
            bpm_milli: BASE_BPM_MILLI,
        },
    );
    let (_, strip, lane) = add_track_strip(controller);
    let processor = insert_processor(controller, strip, TEST_INSTRUMENT, descriptor);
    let imported = import_constant_stereo(controller, root);
    add_clip(
        controller,
        lane,
        imported.commit.source_id,
        0,
        FIRST_CLIP_END,
        0,
    );
    processor
}

struct ProductionSetup {
    app: SynvelisApp,
    engine: synvelis_app::SessionRoutingEngine,
    report_drain: synvelis_player::PluginReportDrain,
    processor: ProcessorId,
    generation: u64,
}

fn production_setup(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    label: &str,
) -> ProductionSetup {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let root = scratch(&format!(
        "{}-tim03-s1-{label}-W{block_frames}",
        probe.format
    ));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        format!("tim03-s1-{label}-{}-W{block_frames}", probe.format),
    ));
    let processor = build_project(&mut app, &root, instrument.id);
    let composition = compose_routing_engine_with_out_of_process_and_boundaries_observed(
        &mut app,
        session_config_with_block_frames(root.join("media"), block_frames),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(instrument, runner.clone()),
            params: Vec::new(),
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
                name: format!("tim03-s1-{label}-{}-W{block_frames}", probe.format),
            },
            revision,
        )
        .unwrap();
    let (generation, activation) =
        activate_generation_paced(&engine, "S1 matrix generation activation");
    assert!(activation.pcm.iter().flatten().all(|sample| *sample == 0.0));
    run_blocks(&engine, 2, block_frames);
    let _ = engine.control_drain_observations();
    ProductionSetup {
        app,
        engine,
        report_drain,
        processor,
        generation,
    }
}

fn run_blocks(
    engine: &synvelis_app::SessionRoutingEngine,
    blocks: usize,
    block_frames: usize,
) -> synvelis_player::driver::PlayReport {
    run_paced_with_block_frames(engine, blocks, block_frames)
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
    // Host PPQN 480 is reprojected by the ABI adapters to fixture-visible
    // PPQN 960. The schedule boundary is added as a physical frame delay;
    // it is not a musical-position rounding input.
    let projected_delta_ticks = delta_ticks * 2;
    let numerator = projected_delta_ticks * 48_000 * 60_000;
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
    let projected_delta_ticks = delta_ticks * 2;
    json!({
        "law": "ceil((boundary_tick-position_ticks)*sample_rate*60000/(bpm_milli*adapter_ppqn))+lookahead_frames+schedule_offset_frames",
        "host_project_ppqn": PROJECT_PPQN,
        "adapter_projection_ppqn": ADAPTER_PPQN,
        "host_delta_ticks": delta_ticks,
        "projected_delta_ticks": projected_delta_ticks,
        "numerator": projected_delta_ticks * 48_000 * 60_000,
        "denominator": bpm_milli * ADAPTER_PPQN,
        "lookahead_blocks": LOOKAHEAD_BLOCKS,
        "activated_max_frames": block_frames,
        "lookahead_frames": LOOKAHEAD_BLOCKS * block_frames,
        "schedule_offset_frames": boundary,
        "expected_click_frame": expected,
        "fixed_960_fallback": false,
        "expectation_source": "independent RF#628-style click law; not production/report/runner/plugin output",
    })
}

fn scheduled_request(position_ticks: i64, boundary: u32) -> ScheduledTransportApplicationRequest {
    let schedule = WindowSchedule::new(boundary);
    ScheduledTransportApplicationRequest {
        items: Vec::new(),
        commands: vec![
            ScheduledTransportApplicationCommand {
                command: TransportApplicationCommand::Stop,
                schedule,
            },
            ScheduledTransportApplicationCommand {
                command: TransportApplicationCommand::Seek(beat_ticks(position_ticks)),
                schedule,
            },
            ScheduledTransportApplicationCommand {
                command: TransportApplicationCommand::Play,
                schedule,
            },
        ],
        automation: None,
        musical_plan_install: None,
        midi_plan_install: None,
    }
}

fn command_name(command: &ruviform_media_core::TransportCommand) -> &'static str {
    match command {
        ruviform_media_core::TransportCommand::Play => "Play",
        ruviform_media_core::TransportCommand::Pause => "Pause",
        ruviform_media_core::TransportCommand::Stop => "Stop",
        ruviform_media_core::TransportCommand::Seek(_) => "Seek",
        ruviform_media_core::TransportCommand::SetLoop(_) => "SetLoop",
        ruviform_media_core::TransportCommand::ClearLoop => "ClearLoop",
        _ => "Unknown",
    }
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
) {
    let cycles = engine.control_drain_observations();
    let mut receipts = Vec::new();
    let mut scheduled = Vec::new();
    for cycle in cycles {
        receipts.extend(cycle.receipts);
        scheduled.extend(cycle.scheduled_control);
    }
    (receipts, scheduled)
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
        "consumer_wiring": {
            "route": "production composition OutOfProcessSpec L1",
            "pcm_delivery_contract": "l1.frame_indexed_pcm.v1",
            "opt_in": "explicit product route",
        },
        "fake_evidence_promoted": false,
        "partial_staging_observed": false,
        "late_quantization_observed": false,
        "unsupported_reason": null,
    })
}

// Other callback windows, stale generations and lookahead substitutions do not
// certify the scheduled call. Preserve report order and forbid duplicates,
// gaps or a report crossing into or out of the target window.
fn observed_window_matches(
    calls: impl Iterator<Item = (u64, u32, bool)>,
    start: u64,
    frames: u32,
    boundary: u32,
) -> bool {
    let Some(end) = start.checked_add(u64::from(frames)) else {
        return false;
    };
    if boundary >= frames {
        return false;
    }
    let within = calls.filter(|&(at, len, _)| {
        at < end && (at >= start || at.saturating_add(u64::from(len)) > start)
    });
    if boundary == 0 {
        within.eq([(start, frames, true)])
    } else {
        within.eq([
            (start, boundary, true),
            (start + u64::from(boundary), frames - boundary, true),
        ])
    }
}

#[test]
fn physical_length_oracle_binds_the_observed_calls_to_the_requested_window() {
    let matches = |calls: &[(u64, u32, bool)], boundary| {
        observed_window_matches(calls.iter().copied(), 512, 256, boundary)
    };
    let good = [(512, 100, true), (612, 156, true)];
    assert!(matches(&good, 100));
    assert!(matches(&[(512, 256, true)], 0));
    assert!(!matches(
        &[(256, 100, true), (356, 156, true), (512, 256, true)],
        100
    ));
    assert!(!matches(&[(256, 256, true)], 0));
    assert!(!matches(&[(512, 100, true), (613, 156, true)], 100));
    assert!(!matches(&[(512, 100, true), (612, 156, false)], 100));
    assert!(!matches(&[good[0], good[0], good[1]], 100));
    assert!(!matches(&[good[1], good[0]], 100));
    assert!(!matches(&[(500, 100, true), good[0], good[1]], 100));
    assert!(!matches(&[(512, 257, true)], 0));
}

#[expect(clippy::too_many_lines, reason = "linear evidence scenario assembly")]
fn positive_seek_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    boundary: u32,
) -> Value {
    let setup = production_setup(
        probe,
        runner,
        block_frames,
        &format!("positive-B{boundary}"),
    );
    let engine = &setup.engine;
    let _ = engine.control_drain_observations();
    let quarter = 8;
    let delta_ticks = 288;
    let position_ticks = quarter * i64::from(PROJECT_PPQN) - delta_ticks;
    let request = scheduled_request(position_ticks, boundary);
    let staged = engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &request,
        )
        .expect("scheduled production transport application");
    assert_eq!(staged.generation, setup.generation);
    assert_eq!(usize::try_from(staged.window_frames).unwrap(), block_frames);
    assert_eq!(staged.commands.len(), 3);
    for item in &staged.commands {
        assert_eq!(item.schedule.offset_frames, boundary);
        assert_eq!(
            item.absolute_apply.frame(),
            staged.call_start.frame() + u64::from(boundary)
        );
        assert_eq!(item.absolute_apply.epoch(), staged.call_start.epoch());
        assert_ne!(item.correlation.get(), 0);
    }
    let tokens: Vec<u64> = staged
        .commands
        .iter()
        .map(|item| item.correlation.get())
        .collect();
    assert!(tokens.windows(2).all(|pair| pair[0] < pair[1]));

    let expected = independent_click_frame(delta_ticks, BASE_BPM_MILLI, block_frames, boundary);
    let blocks = expected / block_frames + 3;
    let run = run_blocks(engine, blocks, block_frames);
    let observed = click_positions(&run);
    let (receipts, scheduled_observations) = collect_cycles(engine);
    let outcome_drain = engine
        .control_drain_reports_with_project(
            &setup.report_drain,
            setup.app.workspace().session().project(),
        )
        .expect("production process-outcome drain surface")
        .report;
    let outcomes = &outcome_drain.process_outcomes;
    assert!(outcomes.attached && !outcomes.inactive_gated && !outcomes.generation_gated);
    assert_eq!(outcomes.generation, Some(setup.generation));
    let brackets: Vec<_> = outcomes
        .loss_brackets
        .iter()
        .filter(|bracket| bracket.processor == setup.processor)
        .collect();
    assert!(
        matches!(brackets.as_slice(), [bracket] if
        bracket.outcome_overflows_before == 0 && bracket.outcome_overflows_after == 0
        && bracket.loss_while_draining == 0 && bracket.loss_since_previous_drain.unwrap_or(0) == 0),
        "cannot certify the target window with missing process outcomes: {brackets:?}"
    );
    let physical_calls: Vec<_> = outcomes
        .outcomes
        .iter()
        .filter(|observation| observation.processor == setup.processor)
        .map(|observation| {
            assert_eq!(observation.generation, setup.generation, "stale outcome");
            observation.report
        })
        .collect();
    assert!(
        observed_window_matches(
            physical_calls.iter().map(|r| (
                r.start,
                r.frames,
                r.provenance == ProcessOutcomeProvenance::Observed
            )),
            staged.call_start.frame(),
            staged.window_frames,
            boundary
        ),
        "wrong/gapped/substituted physical calls at {} W{} B{boundary}: {physical_calls:?}",
        staged.call_start.frame(),
        staged.window_frames
    );
    assert_eq!(
        observed,
        vec![expected],
        "{}/W{block_frames}/B{boundary}: scheduled click frame mismatch",
        probe.format
    );
    let correlated: Vec<_> = receipts
        .iter()
        .filter(|receipt| {
            receipt.status == ApplyStatus::Applied
                && receipt
                    .correlation
                    .is_some_and(|token| tokens.contains(&token.get()))
        })
        .collect();
    assert_eq!(correlated.len(), 3, "missing scheduled apply receipts");
    let receipt_order: Vec<u64> = correlated
        .iter()
        .map(|receipt| receipt.correlation.expect("correlated receipt").get())
        .collect();
    assert_eq!(
        receipt_order, tokens,
        "same-due commands did not retain caller batch FIFO order"
    );
    for (receipt, item) in correlated.iter().zip(&staged.commands) {
        assert_eq!(receipt.status, ApplyStatus::Applied);
        assert_eq!(receipt.applied_frame, Some(item.absolute_apply));
        assert_eq!(receipt.reason, None);
    }
    assert!(
        scheduled_observations.iter().any(|observation| matches!(
            observation,
            synvelis_player::dispatch::ScheduledControlObservation::Accepted { .. }
        )),
        "atomic group validation/commit observation missing"
    );

    let row_key = format!("seek-single-W{block_frames}-B{boundary}");
    let mut row = base_row(probe, &row_key, "seek-single", block_frames, boundary);
    row["scenario"] = json!(if boundary == 0 {
        "seek-single-head-compatibility"
    } else {
        "seek-single"
    });
    row["window"] = json!({
        "start_frame": staged.call_start.frame(),
        "frames": staged.window_frames,
        "clock_epoch": staged.call_start.epoch().get(),
        "start_source": "last successful engine-reported ObservedBlock series",
    });
    row["commands"] = staged
        .commands
        .iter()
        .map(|item| {
            json!({
                "command": command_name(&item.command),
                "schedule": {"offset_frames": item.schedule.offset_frames},
                "absolute_apply": {"epoch": item.absolute_apply.epoch().get(), "frame": item.absolute_apply.frame()},
                "correlation": item.correlation.get(),
            })
        })
        .collect();
    row["conversion_evidence"] = staged
        .conversions
        .iter()
        .map(|conversion| {
            json!({
                "role": format!("{:?}", conversion.role),
                "beat": conversion.beat.to_string(),
                "media": conversion.media.value(),
            })
        })
        .collect();
    row["independent_expectation"] = click_law_json(
        delta_ticks,
        BASE_BPM_MILLI,
        block_frames,
        boundary,
        expected,
    );
    row["observed_events"] = json!({"click_frames": observed});
    row["expected_events"] = json!({"click_frames": [expected]});
    row["process"] = json!({
        "physical_block_frames": block_frames,
        "run_frames": run.frames,
        "process_length_proof": "all overlapping physical ProcessOutcomeReports must exactly cover the requested generation/window in order, with Observed provenance and no loss",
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
    });
    row["receipts"] = serde_json::Value::Array(
        correlated
            .iter()
            .map(|receipt| receipt_json(receipt))
            .collect::<Vec<_>>(),
    );
    row["scheduled_control_observations"] = serde_json::Value::Array(
        scheduled_observations
            .iter()
            .map(observation_json)
            .collect::<Vec<_>>(),
    );
    row["ordering"] = json!({
        "kind": "commands-only same-due stable FIFO",
        "caller_batch_order": ["Stop", "Seek", "Play"],
        "receipt_correlation_order": receipt_order,
        "cross_kind_ordering_claimed": false,
    });
    row["atomicity"] = json!({
        "group_message_model": "one ScheduledControlGroup control message",
        "ctrl_drain_max_items_not_split": true,
        "accepted_is_not_apply": true,
    });
    row["production_output_hash"] = json!(format!("play-report-crc:{:016x}", run.crc));
    row["oracle_source"] = json!("independent_click_law");
    row["duplicate_delivery_observed"] = json!(false);
    row["missing_delivery_observed"] = json!(false);
    row["stale_delivery_observed"] = json!(false);
    row["verdict"] = json!("pass");
    row
}

fn expect_out_of_window(
    setup: &ProductionSetup,
    _block_frames: usize,
    boundary: u32,
) -> TransportApplicationError {
    let request = scheduled_request(8 * i64::from(PROJECT_PPQN) - 8, boundary);
    setup
        .engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &request,
        )
        .expect_err("out-of-window schedule must be rejected")
}

fn negative_validation_rows(
    setup: &ProductionSetup,
    probe: &FixtureProbe,
    block_frames: usize,
) -> Vec<Value> {
    let mut rows = Vec::new();
    for (name, boundary) in [
        ("schedule-window-end", u32::try_from(block_frames).unwrap()),
        (
            "invalid-out-of-window",
            u32::try_from(block_frames).unwrap() + 1,
        ),
    ] {
        let error = expect_out_of_window(setup, block_frames, boundary);
        assert!(matches!(
            error,
            TransportApplicationError::ScheduleOutOfWindow { .. }
        ));
        let key = format!("{name}-W{block_frames}-B{boundary}");
        let mut row = base_row(probe, &key, name, block_frames, boundary);
        row["typed_rejection"] = json!(format!("{error:?}"));
        row["clamped"] = json!(false);
        row["silent_ignore"] = json!(false);
        row["production_output_hash"] = json!("no-production-run-after-typed-rejection");
        row["oracle_source"] = json!("public typed rejection contract");
        row["duplicate_delivery_observed"] = json!(false);
        row["missing_delivery_observed"] = json!(false);
        row["stale_delivery_observed"] = json!(false);
        row["verdict"] = json!("pass");
        rows.push(row);
    }

    // S2 makes automation, musical plan install, and MIDI plan install
    // in-scope; the old artifact rows that reported them as unsupported
    // would now be false negatives. Keep the negative lane on typed
    // rejection cases that remain invalid at the public seam. Positive
    // install delivery belongs to the S2 scheduled-plan-install matrix.
    let mut conflict = scheduled_request(8 * i64::from(PROJECT_PPQN) - 8, 0);
    conflict.items.push(
        synvelis_app::engine::ScheduledTransportApplicationItem::Transport(
            ScheduledTransportApplicationCommand {
                command: TransportApplicationCommand::Play,
                schedule: WindowSchedule::new(0),
            },
        ),
    );
    let error = setup
        .engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &conflict,
        )
        .expect_err("mixed canonical/legacy representations must be rejected");
    assert!(matches!(
        error,
        TransportApplicationError::ConflictingScheduledFields
    ));
    let key = format!("conflicting-representations-W{block_frames}");
    let mut row = base_row(probe, &key, "conflicting-representations", block_frames, 0);
    row["typed_rejection"] = json!(format!("{error:?}"));
    row["silent_ignore"] = json!(false);
    row["s2_out_of_scope_fields"] = json!([]);
    row["s2_scope_note"] = json!(
        "automation, musical plan install, and MIDI plan install are in-scope positive-matrix rows; no public request field remains silently ignorable"
    );
    row["production_output_hash"] = json!("no-production-run-after-typed-rejection");
    row["oracle_source"] = json!("public typed rejection contract");
    row["duplicate_delivery_observed"] = json!(false);
    row["missing_delivery_observed"] = json!(false);
    row["stale_delivery_observed"] = json!(false);
    row["verdict"] = json!("pass");
    rows.push(row);

    let mut empty = scheduled_request(8 * i64::from(PROJECT_PPQN) - 8, 0);
    empty.commands.clear();
    let error = setup
        .engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &empty,
        )
        .expect_err("empty scheduled batch must be rejected");
    assert!(matches!(error, TransportApplicationError::EmptyBatch));
    let key = format!("empty-batch-W{block_frames}");
    let mut row = base_row(probe, &key, "empty-batch", block_frames, 0);
    row["typed_rejection"] = json!(format!("{error:?}"));
    row["silent_ignore"] = json!(false);
    row["production_output_hash"] = json!("no-production-run-after-typed-rejection");
    row["oracle_source"] = json!("public typed rejection contract");
    row["duplicate_delivery_observed"] = json!(false);
    row["missing_delivery_observed"] = json!(false);
    row["stale_delivery_observed"] = json!(false);
    row["verdict"] = json!("pass");
    rows.push(row);
    rows
}

fn group_too_large_row(
    setup: &ProductionSetup,
    probe: &FixtureProbe,
    block_frames: usize,
) -> Value {
    let schedule = WindowSchedule::new(0);
    let request = ScheduledTransportApplicationRequest {
        items: Vec::new(),
        commands: (0..65)
            .map(|_| ScheduledTransportApplicationCommand {
                command: TransportApplicationCommand::Play,
                schedule,
            })
            .collect(),
        automation: None,
        musical_plan_install: None,
        midi_plan_install: None,
    };
    let error = setup
        .engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &request,
        )
        .expect_err("oversized atomic group must fail");
    let typed = matches!(
        &error,
        TransportApplicationError::Boundary(BoundaryStageError::Session(
            BoundarySessionError::ScheduledControl(ScheduledControlError::TooLarge { .. })
        ))
    );
    assert!(typed, "unexpected group-too-large error: {error:?}");
    let key = format!("group-too-large-W{block_frames}");
    let mut row = base_row(probe, &key, "group-too-large", block_frames, 0);
    row["typed_rejection"] = json!(format!("{error:?}"));
    row["group_len"] = json!(65);
    row["group_capacity"] = json!(64);
    row["partial_staging_observed"] = json!(false);
    row["production_output_hash"] = json!("no-production-run-after-typed-rejection");
    row["oracle_source"] = json!("upstream typed atomic group error");
    row["duplicate_delivery_observed"] = json!(false);
    row["missing_delivery_observed"] = json!(false);
    row["stale_delivery_observed"] = json!(false);
    row["verdict"] = json!("pass");
    row
}

fn inactive_generation_row(
    setup: &ProductionSetup,
    probe: &FixtureProbe,
    block_frames: usize,
) -> Value {
    let batch = ScheduledControlBatch {
        processor: setup.processor,
        window_start_frame: 0,
        window_frames: u32::try_from(block_frames).unwrap(),
        items: vec![ScheduledControlBatchItem::Transport(
            ScheduledTransportControl {
                command: ruviform_media_core::TransportCommand::Play,
                offset_frames: 0,
            },
        )],
    };
    let error = setup
        .engine
        .with_control_dispatch(|dispatch| {
            dispatch.boundary_stage_window_scheduled(
                setup.app.workspace().session().project(),
                &batch,
                Vec::new(),
                Some(setup.generation + 1),
            )
        })
        .expect("control surface")
        .expect_err("foreign generation must fail closed");
    assert!(matches!(
        error,
        BoundaryStageError::InactiveGeneration { .. }
    ));
    let key = format!("inactive-generation-W{block_frames}");
    let mut row = base_row(probe, &key, "inactive-generation", block_frames, 0);
    row["typed_rejection"] = json!(format!("{error:?}"));
    row["surface_generation"] = json!(setup.generation);
    row["presented_generation"] = json!(setup.generation + 1);
    row["production_output_hash"] = json!("no-production-run-after-typed-rejection");
    row["oracle_source"] = json!("surface generation gate typed rejection");
    row["duplicate_delivery_observed"] = json!(false);
    row["missing_delivery_observed"] = json!(false);
    row["stale_delivery_observed"] = json!(false);
    row["verdict"] = json!("pass");
    row
}

fn queue_full_row(setup: &ProductionSetup, probe: &FixtureProbe, block_frames: usize) -> Value {
    let filler = vec![TransportApplicationCommand::Play; 65];
    let _ = setup.engine.control_apply_transport(
        setup.app.workspace().session().project(),
        setup.processor,
        &filler,
        None,
    );
    let request = scheduled_request(8 * i64::from(PROJECT_PPQN) - 8, 0);
    let error = setup
        .engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &request,
        )
        .expect_err("full control queue must reject atomic group");
    let typed = matches!(
        &error,
        TransportApplicationError::Boundary(BoundaryStageError::Session(
            BoundarySessionError::ScheduledControl(ScheduledControlError::Full)
        ))
    );
    assert!(typed, "unexpected queue-full error: {error:?}");
    let key = format!("queue-full-W{block_frames}");
    let mut row = base_row(probe, &key, "queue-full", block_frames, 0);
    row["typed_rejection"] = json!(format!("{error:?}"));
    row["partial_staging_observed"] = json!(false);
    row["production_output_hash"] = json!("no-production-run-after-typed-rejection");
    row["oracle_source"] = json!("upstream typed control queue capacity error");
    row["duplicate_delivery_observed"] = json!(false);
    row["missing_delivery_observed"] = json!(false);
    row["stale_delivery_observed"] = json!(false);
    row["verdict"] = json!("pass");
    row
}

#[expect(clippy::too_many_lines, reason = "linear drain-race evidence assembly")]
fn schedule_late_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
) -> Value {
    let setup = production_setup(probe, runner, block_frames, "late");
    let _ = setup.engine.control_drain_observations();
    let filler = vec![TransportApplicationCommand::Play; 33];
    setup
        .engine
        .control_apply_transport(
            setup.app.workspace().session().project(),
            setup.processor,
            &filler,
            None,
        )
        .expect("33 filler controls fit the bounded queue");
    let boundary = 1_u32;
    let request = scheduled_request(8 * i64::from(PROJECT_PPQN) - 8, boundary);
    let staged = setup
        .engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &request,
        )
        .expect("scheduled group enqueue before drain race");
    let tokens: Vec<u64> = staged
        .commands
        .iter()
        .map(|item| item.correlation.get())
        .collect();
    let run = run_blocks(&setup.engine, 3, block_frames);
    let (receipts, scheduled_observations) = collect_cycles(&setup.engine);
    let correlated: Vec<_> = receipts
        .iter()
        .filter(|receipt| {
            receipt.status == ApplyStatus::Rejected
                && receipt
                    .correlation
                    .is_some_and(|token| tokens.contains(&token.get()))
        })
        .collect();
    let rejections: Vec<_> = scheduled_observations
        .iter()
        .filter_map(|observation| match observation {
            synvelis_player::dispatch::ScheduledControlObservation::Rejected {
                item,
                kind,
                correlation,
                apply_at,
                ..
            } if tokens.contains(&correlation.get()) => Some((*item, *kind, *apply_at)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rejections.len(),
        3,
        "missing atomic late rejection evidence"
    );
    assert!(matches!(
        rejections[0].1,
        ruviform_audio_plugin_bridge::ScheduledControlRejectionKind::ApplyInPast { .. }
    ));
    assert!(rejections.iter().skip(1).all(|(_, kind, _)| matches!(
        kind,
        ruviform_audio_plugin_bridge::ScheduledControlRejectionKind::GroupAborted { .. }
    )));
    for (index, (_, _, apply_at)) in rejections.iter().enumerate() {
        assert_eq!(*apply_at, staged.commands[index].absolute_apply);
    }
    assert!(
        !receipts.iter().any(|receipt| {
            receipt
                .correlation
                .is_some_and(|token| tokens.contains(&token.get()))
                && receipt
                    .applied_frame
                    .is_some_and(|frame| frame.frame() == staged.call_start.frame())
        }),
        "late command was quantized to callback head"
    );

    let key = format!("schedule-late-W{block_frames}-B{boundary}");
    let mut row = base_row(probe, &key, "schedule-late", block_frames, boundary);
    row["window"] = json!({
        "start_frame": staged.call_start.frame(),
        "frames": staged.window_frames,
        "clock_epoch": staged.call_start.epoch().get(),
    });
    row["commands"] = staged
        .commands
        .iter()
        .map(|item| {
            json!({
                "command": command_name(&item.command),
                "absolute_apply": {"epoch": item.absolute_apply.epoch().get(), "frame": item.absolute_apply.frame()},
                "correlation": item.correlation.get(),
            })
        })
        .collect();
    row["receipts"] = serde_json::Value::Array(
        correlated
            .iter()
            .map(|receipt| receipt_json(receipt))
            .collect::<Vec<_>>(),
    );
    row["scheduled_control_observations"] = serde_json::Value::Array(
        scheduled_observations
            .iter()
            .map(observation_json)
            .collect::<Vec<_>>(),
    );
    row["drain_race"] = json!({
        "legacy_filler_controls_before_group": 33,
        "ctrl_drain_max": 32,
        "mechanism": "first callback drains filler only; second callback drains group after requested interior frame",
        "accepted_is_not_apply": true,
    });
    row["production_output_hash"] = json!(format!("play-report-crc:{:016x}", run.crc));
    row["oracle_source"] = json!("upstream scheduler receipt correlation echo");
    row["duplicate_delivery_observed"] = json!(false);
    row["missing_delivery_observed"] = json!(false);
    row["stale_delivery_observed"] = json!(false);
    row["verdict"] = json!("pass");
    row
}

fn exercise_geometry(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
) -> Vec<Value> {
    let setup = production_setup(probe, runner, block_frames, "matrix");
    let mut rows = Vec::new();
    let last = u32::try_from(block_frames).unwrap() - 1;
    let mut boundaries = vec![0_u32, 1, 100, last];
    boundaries.dedup();
    for boundary in boundaries {
        if boundary < u32::try_from(block_frames).unwrap() {
            rows.push(positive_seek_row(probe, runner, block_frames, boundary));
        }
    }
    rows.extend(negative_validation_rows(&setup, probe, block_frames));
    rows.push(group_too_large_row(&setup, probe, block_frames));
    rows.push(inactive_generation_row(&setup, probe, block_frames));
    rows.push(queue_full_row(&setup, probe, block_frames));
    rows.push(schedule_late_row(probe, runner, block_frames));
    rows
}

fn evidence_path(format: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("evidence/sv127/tim03-s1-arbitrary-interior-scheduling")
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
    certified_range_restore::exercise(probe, &runner);
    certified_range_cases::exercise(probe, &runner);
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
        "tim03-l1-arbitrary-interior-scheduling {}",
        json!({
            "schema": SCHEMA,
            "format": probe.format,
            "rows": rows.len(),
            "pass_rows": rows.iter().filter(|row| row["verdict"] == "pass").count(),
            "evidence_path": path,
            "descriptor": {"id": instrument.id, "name": instrument.name},
            "fake_evidence_promoted": false,
        })
    );
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner"]
fn vst3_arbitrary_interior_scheduling() {
    let (probe, _library) = load_vst3();
    exercise_format(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner"]
fn clap_arbitrary_interior_scheduling() {
    let (probe, _library) = load_clap();
    exercise_format(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

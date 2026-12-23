//! TIM-03 S3 production real-ABI scheduled negative-matrix evidence.
//!
//! Rows exercise the rejection taxonomy on the production composition and
//! public control seam. Typed fail-closed evidence is preserved; fake or
//! runner-reported expectations are never promoted to production ABI
//! evidence. Rows whose fault cannot be injected through production APIs
//! are recorded as unsupported/notrun with the API-level reason, never as
//! pass.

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
use synvelis_player::dispatch::ScheduledControlObservation;
use synvelis_player::process_boundary::BoundarySessionError;
use synvelis_player::routing_control::{
    BoundaryStageError, ScheduledControlBatch, ScheduledControlBatchItem, ScheduledTransportControl,
};
use synvelis_player::{BoundaryDeclaration, TimingPrecision};
use synvelis_project::{BeatPoint, PpqnConversionPolicy, ProcessorId, ProjectOp};
use synvelis_workspace::EnginePort;

const PROJECT_PPQN: u32 = 480;
const BASE_BPM_MILLI: u32 = 3_000_000;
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
        "{}-tim03-s3-{label}-W{block_frames}",
        probe.format
    ));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        format!("tim03-s3-{label}-{}-W{block_frames}", probe.format),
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
                name: format!("tim03-s3-{label}-{}-W{block_frames}", probe.format),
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
        "fake_evidence_promoted": false,
        "late_quantization_observed": false,
        "unsupported_reason": null,
    })
}

/// Annotates a row with the taxonomy identity fields the evidence schema
/// requires. `linearization_point` names the authoritative owner from the
/// design-doc boundary table; `fault_injection_path` records exactly how
/// the fault was injected through production APIs. Pre-staging rejections
/// never materialize an atomic group, so `atomic_group_identity` and
/// `correlation` stay null — that nullness is itself correct evidence of
/// pre-staging linearization, and the zero-staging measurement proves
/// nothing leaked downstream. `receipt_requested_frames` records the apply
/// frames the batch requested; `receipt_applied_frames` is written by the
/// measurement, never assumed.
fn annotate_row(
    row: &mut Value,
    rejection_kind: &str,
    linearization_point: &str,
    fault_injection_path: &str,
    receipt_requested_frames: Value,
) {
    row["rejection_kind"] = json!(rejection_kind);
    row["linearization_point"] = json!(linearization_point);
    row["fault_injection_path"] = json!(fault_injection_path);
    row["atomic_group_identity"] = json!(null);
    row["correlation"] = json!(null);
    row["receipt_requested_frames"] = receipt_requested_frames;
}

/// Post-rejection measurement oracle. The caller injects the rejected batch
/// first; this helper discards any pre-injection baseline (rejected staging
/// produces no control-plane artifacts before the run), then executes real
/// production blocks and counts every artifact the rejected batch could
/// have produced. Non-vacuity comes from observed physical process calls
/// proving the production engine really processed audio while nothing was
/// delivered from the rejected batch.
fn measure_zero_staging(
    project: &synvelis_project::Project,
    engine: &synvelis_app::SessionRoutingEngine,
    report_drain: &synvelis_player::PluginReportDrain,
    processor: ProcessorId,
    block_frames: usize,
) -> Value {
    let _ = engine.control_drain_observations();
    // Clear any pre-injection physical outcomes (warmup, activation) so
    // the post-run count covers only the measurement series itself.
    let _ = engine.control_drain_reports_with_project(report_drain, project);
    let run = run_blocks(engine, 3, block_frames);
    let (receipts, scheduled) = collect_cycles(engine);
    let outcome_drain = engine
        .control_drain_reports_with_project(report_drain, project)
        .expect("production process-outcome drain surface")
        .report;
    let observed_physical_calls = outcome_drain
        .process_outcomes
        .outcomes
        .iter()
        .filter(|observation| {
            observation.processor == processor
                && observation.report.provenance == ProcessOutcomeProvenance::Observed
        })
        .count();
    assert!(
        observed_physical_calls > 0,
        "measurement is vacuous: no observed production process calls"
    );
    let install_records = engine
        .control_scheduled_install_records(processor)
        .unwrap_or_default();
    let accepted_groups = scheduled
        .iter()
        .filter(|observation| matches!(observation, ScheduledControlObservation::Accepted { .. }))
        .count();
    let rejected_groups = scheduled
        .iter()
        .filter(|observation| matches!(observation, ScheduledControlObservation::Rejected { .. }))
        .count();
    let correlated_receipts = receipts
        .iter()
        .filter(|receipt| receipt.correlation.is_some())
        .count();
    let applied_receipts = receipts
        .iter()
        .filter(|receipt| receipt.status == ApplyStatus::Applied)
        .count();
    let correlated: Vec<_> = receipts
        .iter()
        .filter(|receipt| receipt.correlation.is_some())
        .collect();
    let correlated_applied_frames: Vec<u64> = correlated
        .iter()
        .filter(|receipt| receipt.status == ApplyStatus::Applied)
        .filter_map(|receipt| {
            receipt
                .applied_frame
                .map(ruviform_media_core::EngineFrame::frame)
        })
        .collect();
    // Delivery flags are computed over the measured correlated receipt
    // stream — the stream itself is asserted empty by the caller for
    // pre-staging rejections, so the derived `false` is a consequence
    // of measured emptiness, never an assumption. `duplicate` flags a
    // correlation token echoed by more than one receipt; `missing`
    // flags an accepted correlated group item without any receipt echo;
    // `stale` flags a correlated receipt carrying no applied frame at
    // all (an applied echo without its frame cannot be attributed to
    // the correct window and is stale evidence by construction).
    let mut seen_tokens = std::collections::HashSet::new();
    let duplicate_delivery = correlated.iter().any(|receipt| {
        !seen_tokens.insert(
            receipt
                .correlation
                .map(ruviform_media_core::ScheduleCorrelationToken::get),
        )
    });
    let accepted_correlated = scheduled
        .iter()
        .filter(|observation| matches!(observation, ScheduledControlObservation::Accepted { .. }))
        .count();
    let missing_delivery = accepted_correlated > correlated.len();
    let stale_delivery = correlated
        .iter()
        .any(|receipt| receipt.status == ApplyStatus::Applied && receipt.applied_frame.is_none());
    json!({
        "observed_physical_calls": observed_physical_calls,
        "accepted_group_count": accepted_groups,
        "rejected_group_count": rejected_groups,
        "receipts_total": receipts.len(),
        "applied_receipt_count": applied_receipts,
        "correlated_receipt_count": correlated_receipts,
        "correlated_applied_frames": correlated_applied_frames,
        "duplicate_delivery_observed": duplicate_delivery,
        "missing_delivery_observed": missing_delivery,
        "stale_delivery_observed": stale_delivery,
        "partial_application_count": accepted_groups + correlated_receipts,
        "delivery_count": correlated_receipts,
        "install_record_count": install_records.len(),
        "install_rows_present": !install_records.is_empty(),
        "production_output_crc": format!("{:016x}", run.crc),
    })
}

/// Verifies the measured zero-staging invariants for a pre-staging or
/// atomic rejection and merges the measurement into `row`. Any violation
/// is a product defect and fails the test rather than laundering the
/// verdict. `legacy_filler_receipts` is the number of receipts expected
/// from deliberately staged filler controls (queue-full row only); those
/// are uncorrelated legacy applies, never partial application of the
/// rejected group. `true` requires at least one filler receipt as
/// non-vacuity proof; `false` requires zero receipts.
fn measured_rejection(row: &mut Value, measurement: &Value, legacy_filler_receipts: bool) {
    let accepted = measurement["accepted_group_count"].as_u64().unwrap();
    let correlated = measurement["correlated_receipt_count"].as_u64().unwrap();
    let delivery = measurement["delivery_count"].as_u64().unwrap();
    assert_eq!(accepted, 0, "rejected batch must have zero accepted groups");
    assert_eq!(
        correlated, 0,
        "rejected batch must have zero correlated receipts"
    );
    assert_eq!(delivery, 0, "rejected batch must have zero deliveries");
    let receipts_total = measurement["receipts_total"].as_u64().unwrap();
    if legacy_filler_receipts {
        assert!(
            receipts_total > 0,
            "legacy filler receipts must prove the occupied queue drained"
        );
    } else {
        assert_eq!(
            receipts_total, 0,
            "no receipts may appear without any staged content"
        );
    }
    row["measurement"] = measurement.clone();
    row["partial_application_count"] = measurement["partial_application_count"].clone();
    row["delivery_count"] = measurement["delivery_count"].clone();
    row["production_output_hash"] = json!(format!(
        "play-report-crc:{}",
        measurement["production_output_crc"].as_str().unwrap()
    ));
    row["receipt_applied_frames"] = measurement["correlated_applied_frames"].clone();
    assert_eq!(
        measurement["install_record_count"].as_u64().unwrap(),
        0,
        "rejected batch must leave zero install ledger records"
    );
    row["partial_staging_observed"] = json!(accepted > 0);
    row["duplicate_delivery_observed"] = measurement["duplicate_delivery_observed"].clone();
    row["missing_delivery_observed"] = measurement["missing_delivery_observed"].clone();
    row["stale_delivery_observed"] = measurement["stale_delivery_observed"].clone();
    assert_eq!(
        row["duplicate_delivery_observed"],
        json!(false),
        "no duplicate delivery may be measured for a rejected batch"
    );
    assert_eq!(
        row["missing_delivery_observed"],
        json!(false),
        "no missing delivery may be measured for a rejected batch"
    );
    assert_eq!(
        row["stale_delivery_observed"],
        json!(false),
        "no stale delivery may be measured for a rejected batch"
    );
    row["oracle_source"] = json!(
        "production run drain: scheduled control observations + correlated receipts + install ledger + observed physical process calls"
    );
    row["verdict"] = json!("pass");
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
        annotate_row(
            &mut row,
            "ScheduleOutOfWindow",
            "app seam / control surface half-open window gate",
            "public seam control_apply_transport_scheduled with apply boundary outside the half-open scheduling window",
            json!({"boundary": boundary, "window_frames": block_frames}),
        );
        let measurement = measure_zero_staging(
            setup.app.workspace().session().project(),
            &setup.engine,
            &setup.report_drain,
            setup.processor,
            block_frames,
        );
        measured_rejection(&mut row, &measurement, false);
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
    annotate_row(
        &mut row,
        "ConflictingScheduledFields",
        "app seam batch validation",
        "public seam batch mixing canonical scheduled items with a legacy representation item",
        json!({"boundary": 0, "window_frames": block_frames}),
    );
    let measurement = measure_zero_staging(
        setup.app.workspace().session().project(),
        &setup.engine,
        &setup.report_drain,
        setup.processor,
        block_frames,
    );
    measured_rejection(&mut row, &measurement, false);
    rows.push(row);

    rows.push(empty_batch_row(setup, probe, block_frames));
    rows
}

fn empty_batch_row(setup: &ProductionSetup, probe: &FixtureProbe, block_frames: usize) -> Value {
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
    annotate_row(
        &mut row,
        "EmptyBatch",
        "app seam batch validation",
        "public seam scheduled batch with zero commands",
        json!([]),
    );
    let measurement = measure_zero_staging(
        setup.app.workspace().session().project(),
        &setup.engine,
        &setup.report_drain,
        setup.processor,
        block_frames,
    );
    measured_rejection(&mut row, &measurement, false);
    row
}

fn unactivated_setup(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    label: &str,
) -> (
    SynvelisApp,
    synvelis_app::SessionRoutingEngine,
    synvelis_player::PluginReportDrain,
    ProcessorId,
) {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let root = scratch(&format!(
        "{}-tim03-s3-{label}-W{block_frames}",
        probe.format
    ));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        format!("tim03-s3-{label}-{}-W{block_frames}", probe.format),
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
    (app, composition.engine, report_drain, processor)
}

/// Taxonomy identity for one matrix row; see [`annotate_row`].
struct RowMeta {
    rejection_kind: &'static str,
    linearization_point: &'static str,
    fault_injection_path: &'static str,
    receipt_requested_frames: Value,
}

fn rejection_row(
    probe: &FixtureProbe,
    block_frames: usize,
    name: &str,
    error: &TransportApplicationError,
    measurement: &Value,
    meta: RowMeta,
) -> Value {
    let key = format!("{name}-W{block_frames}");
    let mut row = base_row(probe, &key, name, block_frames, 0);
    row["typed_rejection"] = json!(format!("{error:?}"));
    row["silent_ignore"] = json!(false);
    annotate_row(
        &mut row,
        meta.rejection_kind,
        meta.linearization_point,
        meta.fault_injection_path,
        meta.receipt_requested_frames,
    );
    measured_rejection(&mut row, measurement, false);
    row
}

#[derive(Clone, Copy)]
struct StaticRowSpec<'a> {
    name: &'a str,
    rejection: &'a str,
    verdict: &'a str,
    reason: &'a str,
    attempted_entry: &'a str,
    remaining_risk: &'a str,
}

fn static_row(probe: &FixtureProbe, block_frames: usize, spec: StaticRowSpec<'_>) -> Value {
    let key = format!("{}-W{block_frames}", spec.name);
    let mut row = base_row(probe, &key, spec.name, block_frames, 0);
    row["rejection"] = json!(spec.rejection);
    row["rejection_kind"] = json!(spec.rejection);
    row["verdict"] = json!(spec.verdict);
    row["unsupported_reason"] = json!(spec.reason);
    row["attempted_entry"] = json!(spec.attempted_entry);
    row["remaining_risk"] = json!(spec.remaining_risk);
    row["linearization_point"] = json!(null);
    row["fault_injection_path"] = json!(null);
    row["atomic_group_identity"] = json!(null);
    row["correlation"] = json!(null);
    row["receipt_requested_frames"] = json!(null);
    row["receipt_applied_frames"] = json!(null);
    row["oracle_source"] = json!("none: row not executed");
    row["production_output_hash"] = json!("not-run");
    row["partial_application_count"] = json!(null);
    row["delivery_count"] = json!(null);
    row["partial_staging_observed"] = json!(null);
    row["duplicate_delivery_observed"] = json!(null);
    row["missing_delivery_observed"] = json!(null);
    row["stale_delivery_observed"] = json!(null);
    row["flags_note"] = json!(
        "delivery flags are null because the row was not executed; they are not measurements"
    );
    row
}

fn pre_surface_rows(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
) -> Vec<Value> {
    let mut rows = Vec::new();
    // NoControlSurface: production composition before the first publish has
    // no attached control surface.
    let (mut app, engine, report_drain, processor) =
        unactivated_setup(probe, runner, block_frames, "nosurface");
    let request = scheduled_request(8 * i64::from(PROJECT_PPQN) - 8, 0);
    let error = engine
        .control_apply_transport_scheduled(app.workspace().session().project(), processor, &request)
        .expect_err("pre-publish composition must have no control surface");
    assert!(
        matches!(error, TransportApplicationError::NoControlSurface),
        "unexpected pre-surface error: {error:?}"
    );
    // The rejected call predates publish; activate and run the production
    // engine now so the measurement covers real processing. Anything the
    // rejected call had staged would surface here.
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: format!("tim03-s3-nosurface-measurement-{}", probe.format),
            },
            revision,
        )
        .unwrap();
    let _ = activate_generation_paced(&engine, "no-control-surface measurement activation");
    let measurement = measure_zero_staging(
        app.workspace().session().project(),
        &engine,
        &report_drain,
        processor,
        block_frames,
    );
    rows.push(rejection_row(
        probe,
        block_frames,
        "no-control-surface",
        &error,
        &measurement,
        RowMeta {
            rejection_kind: "NoControlSurface",
            linearization_point: "app seam surface lookup",
            fault_injection_path: "production composition called before the first project publish; no control surface exists",
            receipt_requested_frames: json!({"boundary": 0, "window_frames": block_frames}),
        },
    ));

    // NoObservedWindow: publish attaches the surface, but no successfully
    // processed block has established the observed window series yet.
    let (app, mut engine, report_drain, processor) =
        unactivated_setup(probe, runner, block_frames, "nowindow");
    {
        let revision = app.workspace().session().revision();
        engine.on_project_revision(app.workspace().session().project(), revision);
    }
    let error = engine
        .control_apply_transport_scheduled(app.workspace().session().project(), processor, &request)
        .expect_err("publish without run must have no observed window");
    assert!(
        matches!(error, TransportApplicationError::NoObservedWindow),
        "unexpected pre-window error: {error:?}"
    );
    run_blocks(&engine, 2, block_frames);
    let measurement = measure_zero_staging(
        app.workspace().session().project(),
        &engine,
        &report_drain,
        processor,
        block_frames,
    );
    rows.push(rejection_row(
        probe,
        block_frames,
        "no-observed-window",
        &error,
        &measurement,
        RowMeta {
            rejection_kind: "NoObservedWindow",
            linearization_point: "app seam ObservedBlock series lookup",
            fault_injection_path: "project published without any processed production block; no observed window series exists",
            receipt_requested_frames: json!({"boundary": 0, "window_frames": block_frames}),
        },
    ));
    rows
}

fn conversion_rejection_rows(
    setup: &ProductionSetup,
    probe: &FixtureProbe,
    block_frames: usize,
) -> Vec<Value> {
    let mut rows = Vec::new();

    // PositionUnrepresentable: a beat position far outside the frame base's
    // representable media range must reject without rounding/quantization.
    let huge = BeatPoint::new(i64::MAX / 2 + 100_000, PROJECT_PPQN).unwrap();
    let mut request = scheduled_request(0, 0);
    request.commands.clear();
    request.commands.push(ScheduledTransportApplicationCommand {
        command: TransportApplicationCommand::Seek(huge),
        schedule: WindowSchedule::new(0),
    });
    let error = setup
        .engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &request,
        )
        .expect_err("unrepresentable beat position must be rejected");
    assert!(
        matches!(
            error,
            TransportApplicationError::PositionUnrepresentable { .. }
        ),
        "unexpected unrepresentable-position error: {error:?}"
    );
    let measurement = measure_zero_staging(
        setup.app.workspace().session().project(),
        &setup.engine,
        &setup.report_drain,
        setup.processor,
        block_frames,
    );
    let mut row = rejection_row(
        probe,
        block_frames,
        "position-unrepresentable",
        &error,
        &measurement,
        RowMeta {
            rejection_kind: "PositionUnrepresentable",
            linearization_point: "beat to media frame conversion",
            fault_injection_path: "public seam seek request at a beat position whose media-frame conversion is not representable",
            receipt_requested_frames: json!({"seek_tick": "unrepresentable-large-beat"}),
        },
    );
    row["rounding_or_quantization_observed"] = json!(false);
    rows.push(row);

    // InvalidLoopRange: converted loop end <= loop start fails closed.
    let mut request = scheduled_request(0, 0);
    request.commands.clear();
    request.commands.push(ScheduledTransportApplicationCommand {
        command: TransportApplicationCommand::SetLoop {
            start: beat_ticks(960),
            end: beat_ticks(480),
        },
        schedule: WindowSchedule::new(0),
    });
    let error = setup
        .engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &request,
        )
        .expect_err("inverted loop range must be rejected");
    assert!(
        matches!(error, TransportApplicationError::InvalidLoopRange { .. }),
        "unexpected invalid-loop error: {error:?}"
    );
    let measurement = measure_zero_staging(
        setup.app.workspace().session().project(),
        &setup.engine,
        &setup.report_drain,
        setup.processor,
        block_frames,
    );
    rows.push(rejection_row(
        probe,
        block_frames,
        "invalid-loop-range",
        &error,
        &measurement,
        RowMeta {
            rejection_kind: "InvalidLoopRange",
            linearization_point: "post-conversion loop validation",
            fault_injection_path: "public seam loop request whose end converts to a frame at or before its start",
            receipt_requested_frames: json!({"loop": "end-before-start"}),
        },
    ));
    rows
}

fn unsupported_static_rows(probe: &FixtureProbe, block_frames: usize) -> Vec<Value> {
    vec![
        static_row(
            probe,
            block_frames,
            StaticRowSpec {
                name: "no-frame-base",
                rejection: "NoFrameBase",
                verdict: "unsupported",
                reason: "public production API has no path to an attached control surface without a verified frame base: surface attach requires a plugin-backed processor, which always supplies the verified frame base",
                attempted_entry: "public entry examined: compose_routing_engine_with_out_of_process_and_boundaries_observed with and without plugin-backed processors, and every project mutation available on the workspace session controller. Surface attach only materializes for a plugin-backed processor, which always carries the verified frame base; no public operation detaches the frame base while preserving the surface",
                remaining_risk: "residual risk: an internal engine state contradiction (surface attached, frame base missing) is not exercisable from production APIs; if a future public operation allows detaching the frame base, this row must be promoted to a runtime negative row",
            },
        ),
        static_row(
            probe,
            block_frames,
            StaticRowSpec {
                name: "tempo-map-compile",
                rejection: "TempoMapCompile",
                verdict: "unsupported",
                reason: "project controller preserves tempo-map invariants through every public mutation and the deserialize boundary validates them; no public path composes a non-compiling tempo map",
                attempted_entry: "public entry examined: workspace session controller mutations (SetProjectPpqn with invalid ppqn, AddTempoEvent with malformed values, remove/replace tempo events) and snapshot deserialize boundary. Every mutation path validates the tempo-map invariant before commit and the deserialize boundary re-validates it, so no non-compiling tempo map can be composed",
                remaining_risk: "residual risk: a hand-crafted corrupt snapshot bypassing the deserialize validation is not a production API path; if snapshot validation weakens, this row must be re-evaluated as injectable",
            },
        ),
        static_row(
            probe,
            block_frames,
            StaticRowSpec {
                name: "schedule-window-unavailable",
                rejection: "ScheduleWindowUnavailable",
                verdict: "unsupported",
                reason: "the seam derives the next head with checked_add over the engine-reported observed window; reaching u64 overflow or a diverged restart-aware mirror is not injectable through production APIs in this harness",
                attempted_entry: "public entry examined: driving the engine through paced production runs to push the observed window close to u64 overflow, and restart-aware mirror divergence through project re-publish. The frame scale makes overflow unreachable in test time and the mirror re-syncs on every publish, so neither state is reachable",
                remaining_risk: "residual risk: extremely long-running sessions near u64 frame overflow are unverified; the checked_add fail-closed path is upstream-covered but not production-harness-covered",
            },
        ),
        static_row(
            probe,
            block_frames,
            StaticRowSpec {
                name: "capability-stale",
                rejection: "CapabilityStale",
                verdict: "unsupported",
                reason: "stamped parameter capability invalidation requires plugin-side parameter capability mutation plus host sync; the production L1 harness exposes no such control entry point",
                attempted_entry: "public entry examined: the L1 runner process control channel and the production composition plugin registration for a parameter capability mutation entry point. The test_instrument/test_gain fixtures expose no runtime capability mutation API and the host sync path has no public trigger, so no injection entry exists",
                remaining_risk: "residual risk: stamped capability invalidation during live processing is entirely unverified at production level; a plugin that genuinely mutates capabilities would exercise untested host paths",
            },
        ),
        static_row(
            probe,
            block_frames,
            StaticRowSpec {
                name: "unsupported-exact-transport",
                rejection: "UnsupportedExactTransport",
                verdict: "unsupported",
                reason: "the exact-incapable condition is plugin-capability dependent and both L1 fixtures support exact transport; the production composition harness has no registration path for an exact-incapable fixture",
                attempted_entry: "public entry examined: fixture capability descriptors of test_instrument and test_gain, and the production composition plugin registration path. Both fixtures declare exact in-block transport support and the composition has no registration path for an exact-incapable fixture, so the precondition cannot be composed",
                remaining_risk: "residual risk: real-world exact-incapable plugins (common in musical instruments) exercise the degraded policy path, which remains production-unverified until an exact-incapable test fixture exists",
            },
        ),
    ]
}

fn notrun_static_rows(probe: &FixtureProbe, block_frames: usize) -> Vec<Value> {
    vec![
        static_row(
            probe,
            block_frames,
            StaticRowSpec {
                name: "boundary-refusal",
                rejection: "BoundaryRefusal",
                verdict: "notrun",
                reason: "injection path designed (illegal-partition oracle input through the production boundary declaration) but not implemented in this slice; no pass claimed",
                attempted_entry: "none: row not executed in this slice. Designed injection path (not attempted at runtime): a boundary declaration whose legal partition cannot satisfy the ProcessBoundarySession oracle, staged through the production composition boundary list",
                remaining_risk: "this W100 geometry has no matching case here; the separate certified-range W256/B100 and B128 production tests are not evidence for this W100 row",
            },
        ),
        static_row(
            probe,
            block_frames,
            StaticRowSpec {
                name: "binding-rejected",
                rejection: "BindingRejected",
                verdict: "notrun",
                reason: "public automation schedules address product-enumerated, bound targets; no independently addressed unbound-target row is expressible through this request",
                attempted_entry: "no direct target selector: the native no-binding experiment rejects as Dispatch(Empty), not Binding(TargetNotBound)",
                remaining_risk: "no typed Binding rejection for an otherwise active, verified target has been measured by this row",
            },
        ),
        static_row(
            probe,
            block_frames,
            StaticRowSpec {
                name: "deferral-exceeded",
                rejection: "DeferralExceeded",
                verdict: "notrun",
                reason: "injection path designed (deferral budget without a legal boundary) but not implemented in this slice; no pass claimed",
                attempted_entry: "none: row not executed in this slice. Designed injection path (not attempted at runtime): a boundary declaration with a deferral budget inside which no legal boundary exists for the requested schedule",
                remaining_risk: "the separate certified-range W256 27/28 budget tests cover that geometry only; they are not a W100 measurement",
            },
        ),
        static_row(
            probe,
            block_frames,
            StaticRowSpec {
                name: "correlation-expired",
                rejection: "CorrelationExpired",
                verdict: "notrun",
                reason: "the public ledger retains only the most recent 64 admitted records; omission alone does not identify an individual token as expired",
                attempted_entry: "the live rollback pair proves rejected preparation preserves old records, and successful enqueue can legitimately age history; neither exposes a per-token expiry verdict",
                remaining_risk: "an evicted token cannot be classified as Expired, Applied, or Rejected from absence; explicit per-token diagnostic evidence would be needed",
            },
        ),
    ]
}

fn injection_limited_rows(probe: &FixtureProbe, block_frames: usize) -> Vec<Value> {
    let mut rows = unsupported_static_rows(probe, block_frames);
    rows.extend(notrun_static_rows(probe, block_frames));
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
    row["oracle_source_detail"] = json!("upstream typed atomic group error");
    annotate_row(
        &mut row,
        "ScheduledControlError::TooLarge",
        "upstream atomic group validation (bounded whole prevalidation)",
        "65-item atomic scheduled group against the pinned upstream capacity of 64",
        json!({"group_len": 65}),
    );
    let measurement = measure_zero_staging(
        setup.app.workspace().session().project(),
        &setup.engine,
        &setup.report_drain,
        setup.processor,
        block_frames,
    );
    measured_rejection(&mut row, &measurement, false);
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
    row["oracle_source_detail"] = json!("surface generation gate typed rejection");
    annotate_row(
        &mut row,
        "InactiveGeneration",
        "control surface generation gate",
        "direct production surface batch presenting generation+1 against the RT-observed active generation",
        json!([]),
    );
    let measurement = measure_zero_staging(
        setup.app.workspace().session().project(),
        &setup.engine,
        &setup.report_drain,
        setup.processor,
        block_frames,
    );
    measured_rejection(&mut row, &measurement, false);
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
    row["oracle_source_detail"] = json!("upstream typed control queue capacity error");
    annotate_row(
        &mut row,
        "ScheduledControlError::Full",
        "upstream atomic enqueue (bounded control queue)",
        "65 legacy filler controls occupy the bounded queue of capacity 64 before the atomic group enqueue",
        json!({"boundary": 0, "window_frames": block_frames}),
    );
    // The 65 legacy filler controls occupy the bounded queue and apply
    // during the measurement run; their uncorrelated receipts are the
    // non-vacuity proof that the queue really was full. The rejected
    // atomic group contributes zero correlated artifacts.
    let measurement = measure_zero_staging(
        setup.app.workspace().session().project(),
        &setup.engine,
        &setup.report_drain,
        setup.processor,
        block_frames,
    );
    measured_rejection(&mut row, &measurement, true);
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
    // Clear pre-injection physical outcomes (production_setup warmup and
    // activation) so the post-run observed-call count covers only the
    // measurement series itself, same standard as measure_zero_staging.
    let _ = setup.engine.control_drain_reports_with_project(
        &setup.report_drain,
        setup.app.workspace().session().project(),
    );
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
    let correlated_applied = receipts
        .iter()
        .filter(|receipt| {
            receipt.status == ApplyStatus::Applied
                && receipt
                    .correlation
                    .is_some_and(|token| tokens.contains(&token.get()))
        })
        .count();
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
    // Non-vacuity: pinned upstream carries group drain rejections through
    // ScheduledControlRejected observations; the AppliedReceipt channel is
    // empty for them by upstream contract. Assert the observation channel
    // is non-empty explicitly and record the receipt-channel result
    // honestly rather than treating an empty filter as evidence.
    assert!(
        !rejections.is_empty(),
        "rejection evidence filter must be non-empty"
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
    // Non-vacuity and ledger oracle, same standard as measure_zero_staging:
    // real observed physical process calls in the measurement series prove
    // the production engine processed audio, and the install ledger is read
    // rather than assumed empty.
    let outcome_drain = setup
        .engine
        .control_drain_reports_with_project(
            &setup.report_drain,
            setup.app.workspace().session().project(),
        )
        .expect("production process-outcome drain surface")
        .report;
    let observed_physical_calls = outcome_drain
        .process_outcomes
        .outcomes
        .iter()
        .filter(|observation| {
            observation.processor == setup.processor
                && observation.report.provenance == ProcessOutcomeProvenance::Observed
        })
        .count();
    assert!(
        observed_physical_calls > 0,
        "schedule-late measurement is vacuous: no observed production process calls"
    );
    let install_records = setup
        .engine
        .control_scheduled_install_records(setup.processor)
        .unwrap_or_default();
    assert!(
        install_records.is_empty(),
        "rejected transport batch must leave zero install ledger records"
    );
    row["measurement"] = json!({
        "observed_physical_calls": observed_physical_calls,
        "install_record_count": install_records.len(),
        "install_rows_present": !install_records.is_empty(),
        "rejection_observation_count": rejections.len(),
        "correlated_applied_count": correlated_applied,
    });
    row["production_output_hash"] = json!(format!("play-report-crc:{:016x}", run.crc));
    row["oracle_source"] = json!("upstream ScheduledControlRejected observation correlation echo");
    row["receipt_channel"] = json!({
        "correlated_receipt_count": correlated.len(),
        "note": "pinned upstream emits atomic group drain rejections as ScheduledControlRejected observations, not AppliedReceipts; the empty receipt channel is the upstream contract, not missing evidence",
    });
    row["typed_rejection"] = json!(
        "ScheduledControlRejectionKind::ApplyInPast + GroupAborted x2 (atomic group drain rejection)"
    );
    row["rejection_kind"] = json!("ApplyInPast");
    row["linearization_point"] = json!("upstream drain validation (ApplyInPast)");
    row["fault_injection_path"] = json!(
        "drain race: 33 legacy filler controls occupy the first callback drain (CTRL_DRAIN_MAX=32); the atomic group drains in a later callback after its requested interior frame"
    );
    row["atomic_group_identity"] = json!(tokens);
    row["correlation"] = json!(tokens);
    row["receipt_requested_frames"] = json!(
        staged
            .commands
            .iter()
            .map(|item| item.absolute_apply.frame())
            .collect::<Vec<_>>()
    );
    // Delivery evidence fields are computed over the measured correlated
    // receipt stream, never assigned. Upstream emits atomic group drain
    // rejections through the ScheduledControlRejected observation channel,
    // so the receipt stream is empty for this row by upstream contract —
    // the derived empty/false values are consequences of that measured
    // stream, matching the measure_zero_staging derivation standard.
    let token_receipts: Vec<_> = receipts
        .iter()
        .filter(|receipt| {
            receipt
                .correlation
                .is_some_and(|token| tokens.contains(&token.get()))
        })
        .collect();
    let correlated_applied_frames: Vec<u64> = token_receipts
        .iter()
        .filter(|receipt| receipt.status == ApplyStatus::Applied)
        .filter_map(|receipt| {
            receipt
                .applied_frame
                .map(ruviform_media_core::EngineFrame::frame)
        })
        .collect();
    let mut seen_tokens = std::collections::HashSet::new();
    let duplicate_delivery = token_receipts.iter().any(|receipt| {
        !seen_tokens.insert(
            receipt
                .correlation
                .map(ruviform_media_core::ScheduleCorrelationToken::get),
        )
    });
    let accepted_correlated = scheduled_observations
        .iter()
        .filter(|observation| {
            matches!(
                observation,
                synvelis_player::dispatch::ScheduledControlObservation::Accepted { .. }
            )
        })
        .count();
    let missing_delivery = accepted_correlated > token_receipts.len();
    let stale_delivery = token_receipts
        .iter()
        .any(|receipt| receipt.status == ApplyStatus::Applied && receipt.applied_frame.is_none());
    row["receipt_applied_frames"] = json!(correlated_applied_frames);
    row["partial_application_count"] = json!(correlated_applied);
    row["delivery_count"] = json!(correlated_applied);
    row["partial_staging_observed"] = json!(correlated_applied > 0);
    row["silent_ignore"] = json!(false);
    assert_eq!(
        correlated_applied, 0,
        "rejected late group must have zero applied deliveries"
    );
    row["duplicate_delivery_observed"] = json!(duplicate_delivery);
    row["missing_delivery_observed"] = json!(missing_delivery);
    row["stale_delivery_observed"] = json!(stale_delivery);
    assert!(
        !duplicate_delivery && !missing_delivery && !stale_delivery,
        "rejected late group must have no duplicate/missing/stale delivery"
    );
    row["verdict"] = json!("pass");
    row
}

// A failed request cannot evict a previous, still queued request from the
// public correlation ledger. The failing group has exactly 64 legal slots:
// 63 well-formed installs followed by automation on an unbound instrument.
fn assert_rejected_preparation_preserves_queued(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
) {
    use synvelis_app::engine::{ScheduledAutomationApplication, ScheduledTransportApplicationItem};
    use synvelis_player::dispatch::{DispatchError, PlanInstallLifecycle};

    let setup = production_setup(probe, runner, block_frames, "bounded-rollback");
    let project = setup.app.workspace().session().project();
    let install =
        |offset| ScheduledTransportApplicationItem::MusicalPlanInstall(WindowSchedule::new(offset));
    let request = |items| ScheduledTransportApplicationRequest {
        items,
        ..Default::default()
    };
    let records = || {
        setup
            .engine
            .control_scheduled_install_records(setup.processor)
            .unwrap()
    };
    let earlier = setup
        .engine
        .control_apply_transport_scheduled(
            project,
            setup.processor,
            &request(vec![install(0), install(50)]),
        )
        .expect("initial two installs");
    let before = records();
    assert_eq!(before.len(), 2);
    for (row, staged) in before.iter().zip(&earlier.installs) {
        assert_eq!(row.lifecycle, PlanInstallLifecycle::Queued);
        assert_eq!(row.correlation, staged.correlation);
        assert_eq!(row.plan_generation, staged.plan_generation);
    }
    let mut items: Vec<_> = (0..63).map(|_| install(0)).collect();
    items.push(ScheduledTransportApplicationItem::Automation(
        ScheduledAutomationApplication {
            position: beat_ticks(0),
            schedule: WindowSchedule::new(0),
        },
    ));
    let error = setup
        .engine
        .control_apply_transport_scheduled(project, setup.processor, &request(items))
        .expect_err("no parameter bindings on the test instrument");
    assert!(matches!(
        error,
        TransportApplicationError::Boundary(BoundaryStageError::Dispatch(DispatchError::Empty))
    ));
    let after = records();
    assert_eq!(
        after, before,
        "a refused batch evicted earlier queued install evidence"
    );

    let _ = run_blocks(&setup.engine, 3, block_frames);
    let (receipts, groups) = collect_cycles(&setup.engine);
    assert!(matches!(
        groups.as_slice(),
        [ScheduledControlObservation::Accepted { .. }]
    ));
    let final_rows = records();
    assert_eq!(final_rows.len(), 2);
    let applied: Vec<_> = receipts
        .iter()
        .filter(|r| r.correlation.is_some() && r.status == ApplyStatus::Applied)
        .collect();
    assert_eq!(applied.len(), 2);
    for ((staged, observed), row) in earlier.installs.iter().zip(applied).zip(final_rows) {
        assert_eq!(observed.correlation, Some(staged.correlation));
        assert_eq!(observed.applied_frame, Some(staged.absolute_apply));
        assert_eq!(observed.reason, None);
        assert_eq!(row.correlation, staged.correlation);
        assert_eq!(row.lifecycle, PlanInstallLifecycle::Applied);
        assert_eq!(row.applied_frame, observed.applied_frame);
    }
    // Successful admission legitimately advances the bounded history. The
    // rejected preparation above must not have consumed this capacity.
    let admitted = setup
        .engine
        .control_apply_transport_scheduled(
            project,
            setup.processor,
            &request((0..63).map(|_| install(0)).collect()),
        )
        .expect("63 fresh musical plan installs fit one atomic group");
    let bounded = records();
    assert_eq!(admitted.installs.len(), 63);
    assert_eq!(bounded.len(), 64);
    assert_eq!(bounded[0].correlation, earlier.installs[1].correlation);
    assert_eq!(bounded[0].lifecycle, PlanInstallLifecycle::Applied);
    for (row, staged) in bounded[1..].iter().zip(&admitted.installs) {
        assert_eq!(row.correlation, staged.correlation);
        assert_eq!(row.lifecycle, PlanInstallLifecycle::Queued);
    }
    println!(
        "SV127_INSTALL_ROLLBACK format={} queued=2 rejected_batch=64 preserved=2 applied=2",
        probe.format
    );
}

fn identify_vault_rejections(
    groups: &[ScheduledControlObservation],
) -> (u64, usize, &[ScheduledControlObservation]) {
    use ruviform_audio_plugin_bridge::ScheduledControlRejectionKind;
    let (first, rejects) = groups.split_first().expect("non-vacuous node observation");
    let ScheduledControlObservation::Accepted {
        group: earlier_group,
    } = first
    else {
        panic!("first group was not admitted by the node: {first:?}")
    };
    assert_eq!(rejects.len(), 64);
    let rejected_group = match &rejects[0] {
        ScheduledControlObservation::Rejected { group, .. } => *group,
        ScheduledControlObservation::Accepted { group } => {
            panic!("unexpected accepted group {group}")
        }
    };
    assert_ne!(rejected_group, *earlier_group);
    let roots: Vec<_> = rejects
        .iter()
        .enumerate()
        .filter_map(|(index, observation)| {
            matches!(
                observation,
                ScheduledControlObservation::Rejected {
                    kind: ScheduledControlRejectionKind::VaultExceeded,
                    ..
                }
            )
            .then_some(index)
        })
        .collect();
    assert_eq!(
        roots.len(),
        1,
        "expected a single typed vault rejection: {rejects:?}"
    );
    let failed = roots[0];
    (rejected_group, failed, rejects)
}

fn assert_vault_items(
    (rejected_group, failed, rejects): (u64, usize, &[ScheduledControlObservation]),
    installs: &[synvelis_player::routing_control::ScheduledPlanInstallEvidence],
    records: &[synvelis_player::dispatch::PlanInstallRecord],
    receipts: &[ruviform_media_core::AppliedReceipt],
) {
    use ruviform_audio_plugin_bridge::ScheduledControlRejectionKind;
    use synvelis_player::dispatch::PlanInstallLifecycle;
    assert_eq!(records.len(), 64);
    for (i, ((observation, install), record)) in
        rejects.iter().zip(installs).zip(records).enumerate()
    {
        let ScheduledControlObservation::Rejected {
            group,
            item,
            kind,
            correlation,
            apply_at,
        } = observation
        else {
            panic!("unexpected accepted item {i}")
        };
        let expected = if i == failed {
            ScheduledControlRejectionKind::VaultExceeded
        } else {
            ScheduledControlRejectionKind::GroupAborted {
                failed_item: failed,
            }
        };
        assert_eq!(
            (*group, *item, *kind, *correlation, *apply_at),
            (
                rejected_group,
                i,
                expected,
                install.correlation,
                install.absolute_apply
            )
        );
        assert_eq!(record.correlation, install.correlation);
        assert_eq!(record.lifecycle, PlanInstallLifecycle::Rejected);
        assert!(record.applied_frame.is_none());
        assert!(
            !receipts
                .iter()
                .any(|r| r.correlation == Some(install.correlation)),
            "rejected group reached the scheduler"
        );
    }
}

/// Occupy the bounded RT plan vault with two separately tokened plans, then
/// send one 64-plan group before rendering. Both groups fit the control queue,
/// so `VaultExceeded` must come from the node, not an enqueue or ledger error.
fn vault_exceeded_row(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
) -> Value {
    use synvelis_app::engine::ScheduledTransportApplicationItem;

    let setup = production_setup(probe, runner, block_frames, "vault");
    let project = setup.app.workspace().session().project();
    let install_request = |offsets: &[u32]| ScheduledTransportApplicationRequest {
        items: offsets
            .iter()
            .map(|&offset| {
                ScheduledTransportApplicationItem::MusicalPlanInstall(WindowSchedule::new(offset))
            })
            .collect(),
        ..Default::default()
    };
    let earlier = setup
        .engine
        .control_apply_transport_scheduled(project, setup.processor, &install_request(&[0, 50]))
        .expect("admit two distinct installs to the control queue");
    let pressured = setup
        .engine
        .control_apply_transport_scheduled(project, setup.processor, &install_request(&[50; 64]))
        .expect("bounded control queue must admit the separate 64-item group");
    assert_eq!(earlier.installs.len(), 2);
    assert_eq!(pressured.installs.len(), 64);
    let rendered = run_blocks(&setup.engine, 3, block_frames);
    let (receipts, groups) = collect_cycles(&setup.engine);
    let (rejected_group, failed, rejects) = identify_vault_rejections(&groups);
    let records = setup
        .engine
        .control_scheduled_install_records(setup.processor)
        .unwrap();
    assert_vault_items(
        (rejected_group, failed, rejects),
        &pressured.installs,
        &records,
        &receipts,
    );
    let applied: Vec<_> = receipts
        .iter()
        .filter(|r| r.status == ApplyStatus::Applied && r.correlation.is_some())
        .collect();
    assert_eq!(applied.len(), 2);
    for (receipt, install) in applied.iter().zip(&earlier.installs) {
        assert_eq!(
            (receipt.correlation, receipt.applied_frame),
            (Some(install.correlation), Some(install.absolute_apply))
        );
    }
    let mut row = base_row(
        probe,
        &format!("vault-exceeded-W{block_frames}"),
        "vault-exceeded",
        block_frames,
        50,
    );
    annotate_row(
        &mut row,
        "VaultExceeded",
        "native plugin node drain, before atomic group commit",
        "two independent installs followed by a separate group of 64 new plans before the same callback; observe both groups and every token",
        json!(
            pressured
                .installs
                .iter()
                .map(|i| i.absolute_apply.frame())
                .collect::<Vec<_>>()
        ),
    );
    row["verdict"] = json!("pass");
    row["atomic_group_identity"] = json!(rejected_group);
    row["scheduled_control_observations"] =
        json!(groups.iter().map(observation_json).collect::<Vec<_>>());
    row["earlier_receipts"] = json!(applied.iter().map(|r| receipt_json(r)).collect::<Vec<_>>());
    row["failed_item"] = json!(failed);
    row["correlation"] = json!(
        pressured
            .installs
            .iter()
            .map(|install| install.correlation.get())
            .collect::<Vec<_>>()
    );
    row["receipt_applied_frames"] = json!([]);
    row["oracle_source"] = json!(
        "64 node reports matched against independent control results; two prior scheduler receipts checked separately"
    );
    row["partial_application_count"] = json!(0);
    row["production_output_hash"] = json!(format!("play-report-crc:{:016x}", rendered.crc));
    println!(
        "SV127_VAULT format={} W={block_frames} root={failed} aborted=63 earlier_applied=2 rejected_applied=0",
        probe.format
    );
    row
}

fn exercise_geometry(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
) -> Vec<Value> {
    assert_rejected_preparation_preserves_queued(probe, runner, block_frames);
    let setup = production_setup(probe, runner, block_frames, "matrix");
    let mut rows = Vec::new();
    rows.extend(conversion_rejection_rows(&setup, probe, block_frames));
    rows.extend(negative_validation_rows(&setup, probe, block_frames));
    rows.push(group_too_large_row(&setup, probe, block_frames));
    rows.push(inactive_generation_row(&setup, probe, block_frames));
    rows.push(queue_full_row(&setup, probe, block_frames));
    rows.push(schedule_late_row(probe, runner, block_frames));
    rows.push(vault_exceeded_row(probe, runner, block_frames));
    rows.extend(pre_surface_rows(probe, runner, block_frames));
    rows.extend(injection_limited_rows(probe, block_frames));
    rows
}

fn evidence_path(format: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("evidence/sv127/tim03-s3-scheduled-negative")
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
    rows.extend(exercise_geometry(probe, &runner, 100));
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
        "tim03-l1-scheduled-negative {}",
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
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-tim03-scheduled-negative`)"]
fn vst3_scheduled_negative() {
    let (probe, _library) = load_vst3();
    exercise_format(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner (run `mise run test-tim03-scheduled-negative`)"]
fn clap_scheduled_negative() {
    let (probe, _library) = load_clap();
    exercise_format(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

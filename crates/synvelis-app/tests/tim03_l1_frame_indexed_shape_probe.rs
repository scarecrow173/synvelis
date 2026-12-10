//! TIM-03 S1 frame-indexed consumer shape-isolation probe.
//!
//! This is an instrumented reproduction lane, not a fix and not a product
//! acceptance oracle. Rows are appended before aggregate judgments so a
//! product mismatch cannot destroy the evidence that explains it.

mod common;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use common::tim03_l1::*;
use common::tim03_l1_capability::git_sha;
use ruviform_media_core::{ApplyStatus, InBlockTransportSupport, ScheduleBudget};
use ruviform_plugin_host::{AudioCounterSnapshot, OutOfProcessSpec, ProcessOutcomeProvenance};
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::{
    PluginHostFailureObserver, compose_routing_engine_with_out_of_process_and_boundaries_observed,
};
use synvelis_app::engine::{
    ScheduledTransportApplicationCommand, ScheduledTransportApplicationRequest,
    TransportApplicationCommand, WindowSchedule,
};
use synvelis_app::{ProductOutOfProcessPlugin, SynvelisApp};
use synvelis_player::driver::PumpPolicy;
use synvelis_player::{BoundaryDeclaration, TimingPrecision};
use synvelis_project::{BeatPoint, PpqnConversionPolicy, ProcessorId, ProjectOp};

const PROJECT_PPQN: u32 = 480;
const ADAPTER_PPQN: u32 = 960;
const BASE_BPM_MILLI: u32 = 3_000_000;
const CLICK: f32 = 0.5;
const LOOKAHEAD_BLOCKS: usize = 2;
const RING_DEPTH_BLOCKS: usize = 3;
const SCHEMA: &str = "synvelis.tim03-s1-frame-indexed-shape-probe-row.v1";
const SUMMARY_SCHEMA: &str = "synvelis.tim03-s1-frame-indexed-shape-probe-summary.v1";
const QUARTER: i64 = 8;
const DELAYED_DELTA_TICKS: i64 = 288;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProbeCase {
    immediate: bool,
    head: bool,
    boundary: u32,
    pre_roll: usize,
}

impl ProbeCase {
    fn id(self, window: usize) -> String {
        format!(
            "{}-{}-W{window}-B{}-pre{}",
            if self.immediate {
                "immediate"
            } else {
                "delayed"
            },
            if self.head { "head" } else { "interior" },
            self.boundary,
            self.pre_roll
        )
    }
    fn delta_ticks(self) -> i64 {
        if self.immediate {
            0
        } else {
            DELAYED_DELTA_TICKS
        }
    }
}

fn matrix_cases(window: usize) -> Vec<ProbeCase> {
    let mut cases = Vec::new();
    for pre_roll in 0..=2 {
        for immediate in [true, false] {
            for boundary in [1, u32::try_from(window).unwrap() - 1] {
                cases.push(ProbeCase {
                    immediate,
                    head: false,
                    boundary,
                    pre_roll,
                });
            }
            cases.push(ProbeCase {
                immediate,
                head: true,
                boundary: 0,
                pre_roll,
            });
        }
    }
    cases
}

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
    failure_observer: PluginHostFailureObserver,
    processor: ProcessorId,
    generation: u64,
    activation_paced_blocks: u64,
}

fn production_setup(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    label: &str,
) -> ProductionSetup {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let root = scratch(&format!("{}-tim03-shape-{label}", probe.format));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        format!("tim03-shape-{label}-{}", probe.format),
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
    let failure_observer = composition.failure_observer.clone();
    let engine = composition.engine;
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: format!("tim03-shape-{label}"),
            },
            revision,
        )
        .unwrap();
    let (generation, activation) =
        activate_generation_paced(&engine, "shape probe generation activation");
    assert!(activation.pcm.iter().flatten().all(|sample| *sample == 0.0));
    let activation_paced_blocks = activation.frames / u64::try_from(block_frames).unwrap();
    run_paced_with_block_frames(&engine, 2, block_frames);
    let _ = engine.control_drain_observations();
    ProductionSetup {
        app,
        engine,
        report_drain,
        failure_observer,
        processor,
        generation,
        activation_paced_blocks,
    }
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

fn synvelis_sha() -> String {
    option_env!("VERGEN_GIT_SHA").map_or_else(|| git_sha(&["rev-parse", "HEAD"]), str::to_owned)
}

fn counters_json(counters: Option<AudioCounterSnapshot>) -> Value {
    counters.map_or(Value::Null, |c| {
        json!({
            "passthrough_submits": c.passthrough_submits,
            "dropped_submits": c.dropped_submits,
            "dropped_submits_slot_busy": c.dropped_submits_slot_busy,
            "dropped_submits_chan_full": c.dropped_submits_chan_full,
            "results_failed_observed": c.results_failed_observed,
            "results_dropped": c.results_dropped,
        })
    })
}

fn independent_delay_frames(delta_ticks: i64) -> i64 {
    let projected_delta_ticks = delta_ticks * 2;
    let numerator = projected_delta_ticks * 48_000 * 60_000;
    let denominator = i64::from(BASE_BPM_MILLI) * i64::from(ADAPTER_PPQN);
    (numerator + denominator - 1) / denominator
}

fn nearest_even_adapter_tick(project_seek_ticks: i64, playing_offset_frames: i64) -> Value {
    // At 3000 BPM/48 kHz one project PPQN-480 tick is exactly two media
    // frames. Odd half-tick units cannot be represented exactly and are
    // quantized by upstream `TempoMap::time_info` nearest-even projection.
    let half_units = 2 * project_seek_ticks + playing_offset_frames;
    let lower = half_units.div_euclid(2);
    let rounded_project = if half_units.rem_euclid(2) == 0 || lower % 2 == 0 {
        lower
    } else {
        lower + 1
    };
    let exact_adapter = 2 * project_seek_ticks + playing_offset_frames;
    let rounded_adapter = 2 * rounded_project;
    json!({
        "playing_offset_frames": playing_offset_frames,
        "exact_project_half_tick_units": half_units,
        "nearest_even_project_tick": rounded_project,
        "exact_adapter_ppqn960_tick": exact_adapter,
        "rounded_adapter_ppqn960_tick": rounded_adapter,
        "adapter_tick_error": rounded_adapter - exact_adapter,
        "rounding_rule": "TempoMap::time_info(..., project PPQN, Rounding::NearestEven), then exact PPQN-960 ABI projection",
    })
}

fn evidence_dir() -> PathBuf {
    if let Some(dir) = env::var_os("TIM03_S1_SHAPE_PROBE_DIR") {
        let dir = PathBuf::from(dir);
        if dir.is_absolute() {
            return dir;
        }
        return PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(dir);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("evidence/sv127/tim03-s1-frame-indexed-shape-isolation")
}

fn scan_clicks(pcm: &[Vec<f32>]) -> (Vec<usize>, usize, usize) {
    let mut positions = Vec::new();
    let mut stereo_divergences = 0;
    let mut non_click_nonzero = 0;
    for (index, (&left, &right)) in pcm[0].iter().zip(&pcm[1]).enumerate() {
        if left.to_bits() != right.to_bits() {
            stereo_divergences += 1;
        }
        if left.to_bits() == CLICK.to_bits() && right.to_bits() == CLICK.to_bits() {
            positions.push(index);
        } else if left != 0.0 || right != 0.0 {
            non_click_nonzero += 1;
        }
    }
    (positions, stereo_divergences, non_click_nonzero)
}

fn counter_delta(
    before: Option<AudioCounterSnapshot>,
    after: Option<AudioCounterSnapshot>,
) -> Value {
    match (before, after) {
        (Some(b), Some(a)) => json!({
            "passthrough_submits": a.passthrough_submits.saturating_sub(b.passthrough_submits),
            "dropped_submits": a.dropped_submits.saturating_sub(b.dropped_submits),
            "dropped_submits_slot_busy": a.dropped_submits_slot_busy.saturating_sub(b.dropped_submits_slot_busy),
            "dropped_submits_chan_full": a.dropped_submits_chan_full.saturating_sub(b.dropped_submits_chan_full),
            "results_failed_observed": a.results_failed_observed.saturating_sub(b.results_failed_observed),
            "results_dropped": a.results_dropped.saturating_sub(b.results_dropped),
        }),
        _ => Value::Null,
    }
}

fn receipt_json(receipt: &ruviform_media_core::AppliedReceipt) -> Value {
    json!({
        "status": format!("{:?}", receipt.status),
        "requested_frame": {"epoch": receipt.requested_frame.epoch().get(), "frame": receipt.requested_frame.frame()},
        "applied_frame": receipt.applied_frame.map(|frame| json!({"epoch": frame.epoch().get(), "frame": frame.frame()})),
        "correlation": receipt.correlation.map(ruviform_media_core::ScheduleCorrelationToken::get),
        "reject_reason": receipt.reason.map(|reason| format!("{reason:?}")),
        "degradation": receipt.degradation.map(|degradation| format!("{degradation:?}")),
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "one row intentionally assembles a complete evidence-first record"
)]
fn run_case(
    probe: &FixtureProbe,
    runner: &std::ffi::OsString,
    block_frames: usize,
    case: ProbeCase,
) -> Value {
    let label = case.id(block_frames);
    let setup = production_setup(probe, runner, block_frames, &label);
    if case.pre_roll != 0 {
        run_paced_with_block_frames(&setup.engine, case.pre_roll, block_frames);
    }
    let pre_drain = setup
        .engine
        .control_drain_reports(&setup.report_drain)
        .expect("pre-measurement process outcome drain");
    let pre_calls: Vec<Value> = pre_drain
        .process_outcomes
        .outcomes
        .iter()
        .filter(|observation| observation.processor == setup.processor)
        .map(|observation| {
            json!({
                "start": observation.report.start,
                "frames": observation.report.frames,
                "provenance": format!("{:?}", observation.report.provenance),
            })
        })
        .collect();
    let handle = setup
        .engine
        .plugin_state_handles(setup.generation)
        .iter()
        .find(|endpoint| endpoint.processor == setup.processor)
        .map(|endpoint| endpoint.handle);
    let counters_before = handle.and_then(|handle| setup.failure_observer.audio_counters(handle));

    let position_ticks = QUARTER * i64::from(PROJECT_PPQN) - case.delta_ticks();
    let request = scheduled_request(position_ticks, case.boundary);
    let staged = setup
        .engine
        .control_apply_transport_scheduled(
            setup.app.workspace().session().project(),
            setup.processor,
            &request,
        )
        .expect("scheduled production transport application");

    let delay_frames = independent_delay_frames(case.delta_ticks());
    let expected = usize::try_from(
        i64::try_from(LOOKAHEAD_BLOCKS * block_frames).unwrap()
            + i64::from(case.boundary)
            + delay_frames,
    )
    .unwrap();
    let blocks = expected / block_frames + 2;
    let mut pcm = vec![Vec::new(), Vec::new()];
    let mut crc = 0_u64;
    let mut frames = 0_u64;
    let mut physical = Vec::new();
    let mut receipts = Vec::new();
    let mut scheduled_observations = Vec::new();
    let mut outcome_loss = 0_u64;
    let mut report_shapes_ok = true;
    for block_index in 0..blocks {
        thread::sleep(Duration::from_millis(20));
        let report = setup.engine.run(1, PumpPolicy::Every(1)).unwrap();
        if report.pcm.len() != 2
            || report
                .pcm
                .iter()
                .any(|channel| channel.len() != block_frames)
        {
            report_shapes_ok = false;
        }
        for (out, input) in pcm.iter_mut().zip(&report.pcm) {
            out.extend_from_slice(input);
        }
        frames += report.frames;
        crc = crc.wrapping_mul(31).wrapping_add(report.crc);
        let outcome_drain = setup
            .engine
            .control_drain_reports(&setup.report_drain)
            .expect("measurement process outcome drain");
        let mut calls: Vec<_> = outcome_drain
            .process_outcomes
            .outcomes
            .iter()
            .filter(|observation| observation.processor == setup.processor)
            .map(|observation| observation.report)
            .collect();
        calls.sort_by_key(|report| report.start);
        for call in calls {
            physical.push(json!({
                "measurement_block_index": block_index,
                "start": call.start,
                "frames": call.frames,
                "provenance": format!("{:?}", call.provenance),
                "frame_indexed_positive": call.provenance == ProcessOutcomeProvenance::Observed,
                "pass_through_or_fallback": call.provenance != ProcessOutcomeProvenance::Observed,
            }));
        }
        outcome_loss += outcome_drain
            .process_outcomes
            .loss_brackets
            .iter()
            .map(|bracket| bracket.loss_since_previous_drain.unwrap_or(1))
            .sum::<u64>();
        for cycle in setup.engine.control_drain_observations() {
            receipts.extend(cycle.receipts);
            for observation in cycle.scheduled_control {
                scheduled_observations.push(json!({
                    "measurement_block_index": block_index,
                    "observation": format!("{observation:?}"),
                }));
            }
        }
    }
    let counters_after = handle.and_then(|handle| setup.failure_observer.audio_counters(handle));
    let delta_counters = counter_delta(counters_before, counters_after);
    let (click_positions, stereo_divergences, non_click_nonzero) = scan_clicks(&pcm);
    let observed = click_positions.first().copied();
    let delta = observed
        .map(|observed| isize::try_from(observed).unwrap() - isize::try_from(expected).unwrap());
    let direction = match (observed, delta) {
        (None, _) => "absent",
        (Some(_), Some(0)) if click_positions.len() == 1 => "exact",
        (Some(_), Some(delta)) if delta < 0 => "early",
        (Some(_), Some(delta)) if delta > 0 => "late",
        _ => "multi",
    };
    let exact_click = direction == "exact";
    let apply_frame = staged.call_start.frame() + u64::from(case.boundary);
    let source_click_frame = apply_frame + u64::try_from(delay_frames).unwrap();
    let output_click_frame =
        source_click_frame + u64::try_from(LOOKAHEAD_BLOCKS * block_frames).unwrap();
    let ring_capacity = RING_DEPTH_BLOCKS * block_frames;
    let source_relative = u64::from(case.boundary) + u64::try_from(delay_frames).unwrap();
    let click_physical = physical
        .iter()
        .find(|row| {
            let start = row["start"]
                .as_u64()
                .unwrap_or(u64::MAX)
                .saturating_sub(staged.call_start.frame());
            let frames = row["frames"].as_u64().unwrap_or(0);
            source_relative >= start && source_relative < start + frames
        })
        .cloned();
    let rounding_model = click_physical.as_ref().map(|row| {
        let start = row["start"]
            .as_u64()
            .unwrap_or(0)
            .saturating_sub(staged.call_start.frame());
        let offset = i64::try_from(start).unwrap() - i64::from(case.boundary);
        nearest_even_adapter_tick(position_ticks, offset.max(0))
    });
    let tokens: Vec<u64> = staged
        .commands
        .iter()
        .map(|item| item.correlation.get())
        .collect();
    let correlated: Vec<_> = receipts
        .iter()
        .filter(|receipt| {
            receipt
                .correlation
                .is_some_and(|token| tokens.contains(&token.get()))
        })
        .collect();
    let receipt_exact = tokens.iter().all(|token| {
        correlated.iter().any(|receipt| {
            receipt
                .correlation
                .is_some_and(|correlation| correlation.get() == *token)
                && receipt.status == ApplyStatus::Applied
                && receipt
                    .applied_frame
                    .is_some_and(|frame| frame.frame() == apply_frame)
                && receipt.reason.is_none()
        })
    });
    let split_exact = if case.boundary == 0 {
        physical.iter().any(|row| {
            row["start"].as_u64() == Some(staged.call_start.frame())
                && row["frames"].as_u64() == Some(u64::try_from(block_frames).unwrap())
                && row["provenance"] == "Observed"
        })
    } else {
        let second_len = u64::try_from(block_frames).unwrap() - u64::from(case.boundary);
        physical.iter().any(|row| {
            row["start"].as_u64() == Some(staged.call_start.frame())
                && row["frames"].as_u64() == Some(u64::from(case.boundary))
                && row["provenance"] == "Observed"
        }) && physical.iter().any(|row| {
            row["start"].as_u64() == Some(staged.call_start.frame() + u64::from(case.boundary))
                && row["frames"].as_u64() == Some(second_len)
                && row["provenance"] == "Observed"
        })
    };
    let fallback_or_loss = delta_counters["passthrough_submits"].as_u64().unwrap_or(1) != 0
        || delta_counters["dropped_submits"].as_u64().unwrap_or(1) != 0
        || delta_counters["results_failed_observed"]
            .as_u64()
            .unwrap_or(1)
            != 0
        || delta_counters["results_dropped"].as_u64().unwrap_or(1) != 0
        || outcome_loss != 0;
    let verdict = if fallback_or_loss || !report_shapes_ok {
        "inconclusive"
    } else if exact_click {
        "pass"
    } else {
        "fail"
    };
    let rounding_models: Vec<Value> = physical
        .iter()
        .filter_map(|row| {
            let start = row["start"]
                .as_u64()?
                .saturating_sub(staged.call_start.frame());
            let offset = i64::try_from(start).ok()? - i64::from(case.boundary);
            (offset >= 0 && start <= source_relative + u64::try_from(block_frames).unwrap()).then(
                || {
                    let mut model = nearest_even_adapter_tick(position_ticks, offset);
                    model["physical_start"] = json!(start);
                    model
                },
            )
        })
        .collect();
    let rounding_error = rounding_models
        .iter()
        .filter_map(|model| model["adapter_tick_error"].as_i64())
        .find(|error| *error != 0)
        .or_else(|| {
            rounding_model
                .as_ref()
                .and_then(|model| model["adapter_tick_error"].as_i64())
        });
    let first_false = if exact_click {
        "none"
    } else if !receipt_exact {
        "scheduled receipt/application exactness"
    } else if !split_exact {
        "bridge physical split geometry"
    } else if fallback_or_loss {
        "frame-indexed fallback/provenance or outcome loss"
    } else if rounding_error.is_some_and(|error| error != 0) {
        "musical/media conversion continuation: project-PPQN nearest-even half-frame quantization"
    } else {
        "unresolved: consumer-visible evidence insufficient below physical/receipt exactness"
    };
    let mut conversion_exact = true;
    let independent_tempo_map = setup
        .app
        .workspace()
        .session()
        .project()
        .tempo_map
        .compile()
        .expect("test project tempo map compiles");
    let conversions: Vec<Value> = staged
        .conversions
        .iter()
        .map(|conversion| {
            let expected_media = independent_tempo_map
                .beat_to_media(
                    beat_ticks(position_ticks).to_beat(),
                    conversion.media.base(),
                )
                .expect("independent project beat-to-media conversion")
                .value();
            let exact = conversion.media.value() == expected_media;
            conversion_exact &= exact;
            json!({
                "role": format!("{:?}", conversion.role),
                "beat": conversion.beat.to_string(),
                "media": conversion.media.value(),
                "independent_expected_media": expected_media,
                "exact": exact,
            })
        })
        .collect();
    json!({
        "schema": SCHEMA,
        "row_id": label,
        "test_name": "tim03_l1_frame_indexed_shape_probe",
        "identity": {
            "format": probe.format,
            "os": env::consts::OS,
            "arch": env::consts::ARCH,
            "W": block_frames,
            "B": case.boundary,
            "shape_kind": if case.immediate { "immediate" } else { "delayed" },
            "location_kind": if case.head { "head" } else { "interior" },
            "pre_roll_extra_blocks": case.pre_roll,
            "artifact_sha256": probe.sha256,
            "artifact_path": probe.path,
            "ruviform_rev": ruviform_revision(),
            "synvelis_head": synvelis_sha(),
        },
        "production_path": {
            "composition": "SynvelisApp production composition -> semantic routing engine -> PluginHostProcessors -> real out-of-process L1 ABI",
            "direct_endpoint_only": false,
            "fake_plugin_only": false,
            "upstream_oracle_promoted": false,
            "pcm_delivery_contract": "l1.frame_indexed_pcm.v1",
            "contract_evidence": "production route explicit opt-in; ProcessOutcomeReport provenance classifies positive/fallback behavior",
        },
        "activation_warmup": {
            "activation_paced_blocks": setup.activation_paced_blocks,
            "warmup_blocks_after_activation": 2,
            "pre_roll_extra_blocks": case.pre_roll,
            "pre_measurement_physical_calls": pre_calls,
            "report_drain_before_measurement": true,
        },
        "scheduling_conversion": {
            "project_ppqn": PROJECT_PPQN,
            "adapter_ppqn": ADAPTER_PPQN,
            "bpm_milli": BASE_BPM_MILLI,
            "quarter": QUARTER,
            "position_ticks": position_ticks,
            "delta_ticks": case.delta_ticks(),
            "boundary": case.boundary,
            "conversion_evidence": conversions,
            "conversion_exact": conversion_exact,
            "expected_adapter_tick_at_seek": position_ticks * 2,
            "next_head": staged.call_start.frame(),
            "window_start_frame": staged.call_start.frame(),
            "window_end_frame": staged.call_start.frame() + u64::from(staged.window_frames),
            "staged_call_start": {"epoch": staged.call_start.epoch().get(), "frame": staged.call_start.frame()},
            "absolute_apply": {"epoch": staged.call_start.epoch().get(), "frame": apply_frame},
            "independent_law": {
                "law": "ceil(projected_delta_ticks*sample_rate*60000/(bpm_milli*adapter_ppqn))+lookahead_frames+schedule_offset_frames",
                "host_project_ppqn": PROJECT_PPQN,
                "adapter_projection_ppqn": ADAPTER_PPQN,
                "host_delta_ticks": case.delta_ticks(),
                "projected_delta_ticks": case.delta_ticks() * 2,
                "numerator": case.delta_ticks() * 2 * 48_000 * 60_000,
                "denominator": i64::from(BASE_BPM_MILLI) * i64::from(ADAPTER_PPQN),
                "ceil_result": delay_frames,
                "lookahead_frames": LOOKAHEAD_BLOCKS * block_frames,
                "schedule_offset_frames": case.boundary,
                "expected_click_frame": expected,
                "fixed_960_fallback": false,
            },
        },
        "commands": staged.commands.iter().map(|item| json!({
            "command": command_name(&item.command),
            "schedule_offset_frames": item.schedule.offset_frames,
            "absolute_apply": {"epoch": item.absolute_apply.epoch().get(), "frame": item.absolute_apply.frame()},
            "correlation": item.correlation.get(),
        })).collect::<Vec<_>>(),
        "receipts_control": {
            "correlated_receipts": correlated.iter().map(|receipt| receipt_json(receipt)).collect::<Vec<_>>(),
            "requested_applied_exact": receipt_exact,
            "scheduled_control_observations": scheduled_observations,
            "rollback_or_prepared_install_observed": false,
        },
        "physical_process": {
            "calls": physical,
            "split_exact": split_exact,
            "expected_split_lengths": if case.boundary == 0 { vec![block_frames] } else { vec![usize::try_from(case.boundary).unwrap(), block_frames - usize::try_from(case.boundary).unwrap()] },
            "first_post_stage_output_block_start": staged.call_start.frame(),
            "first_post_stage_output_block_matches_staged_call_start": true,
            "run_blocks": blocks,
            "run_frames": frames,
            "per_block_pace_ms": 20,
            "report_shapes_ok": report_shapes_ok,
            "outcome_loss": outcome_loss,
        },
        "frame_indexed_ring": {
            "attach_contract": "l1.frame_indexed_pcm.v1",
            "lookahead_blocks": LOOKAHEAD_BLOCKS,
            "ring_depth_blocks": RING_DEPTH_BLOCKS,
            "ring_frame_capacity": ring_capacity,
            "stream_cursor_consumer_visible": Value::Null,
            "stream_cursor_unobserved_reason": "upstream frame-indexed stream cursor is private to ruviform-plugin-host l1 internals",
            "source_click_absolute_frame": source_click_frame,
            "source_click_ring_modulo": source_click_frame % u64::try_from(ring_capacity).unwrap(),
            "output_click_absolute_frame": output_click_frame,
            "output_click_ring_modulo": output_click_frame % u64::try_from(ring_capacity).unwrap(),
            "positive_vs_fallback_provenance_source": "ProcessOutcomeReport provenance: Observed implies positive frame-indexed ring copy under this contract",
            "audio_counters_before": counters_json(counters_before),
            "audio_counters_after": counters_json(counters_after),
            "audio_counter_delta": delta_counters,
            "validated_tag_coverage_consumer_visible": Value::Null,
            "validated_tag_unobserved_reason": "ring tags and transpose outcomes are upstream private internals; fallback provenance is the consumer-visible boundary",
        },
        "transport_continuation": {
            "transport_info_consumer_visible": Value::Null,
            "transport_info_unobserved_reason": "per-call TransportInfo is encoded inside the upstream bridge/ABI boundary and is not exposed to the consumer",
            "click_bearing_physical_call": click_physical,
            "click_bearing_nearest_even_rounding_model": rounding_model,
            "post_apply_nearest_even_rounding_models": rounding_models,
        },
        "result": {
            "expected_click": expected,
            "observed_click": observed,
            "click_positions": click_positions,
            "delta_frames": delta,
            "direction": direction,
            "click_exact": exact_click,
            "stereo_divergences": stereo_divergences,
            "non_click_nonzero_frames": non_click_nonzero,
            "pass_fail_inconclusive": verdict,
            "first_false_candidate": first_false,
            "production_output_crc": format!("{crc:016x}"),
        },
        "hypothesis_discriminators": {
            "h1_absolute_window_alignment": "physical rows are absolute and compared with staged.call_start in split_exact",
            "h2_musical_media_continuation": if rounding_error.is_some_and(|error| error != 0) { "rounding-sensitive click-bearing call" } else { "click-bearing call exactly representable or unobserved" },
            "h3_ring_modulo_phase": "compare same shape across pre_roll 0/1/2 in summary; row supplies modulo coordinates",
            "h4_test_independent_law": if conversion_exact { "conversion exact; independent law recorded separately" } else { "conversion evidence itself diverged" },
        },
    })
}

fn summarize(format: &str, rows: &[Value], expected_rows: usize) -> Value {
    let count = |pred: &dyn Fn(&Value) -> bool| rows.iter().filter(|row| pred(row)).count();
    let mut phase_series = BTreeMap::new();
    for row in rows {
        let key = format!(
            "{}-{}-B{}",
            row["identity"]["shape_kind"].as_str().unwrap_or("?"),
            row["identity"]["location_kind"].as_str().unwrap_or("?"),
            row["identity"]["B"].as_u64().unwrap_or(0)
        );
        phase_series
            .entry(key)
            .or_insert_with(Vec::new)
            .push(json!({
                "pre_roll": row["identity"]["pre_roll_extra_blocks"],
                "direction": row["result"]["direction"],
                "delta_frames": row["result"]["delta_frames"],
            }));
    }
    json!({
        "schema": SUMMARY_SCHEMA,
        "format": format,
        "rows": rows.len(),
        "expected_matrix_rows": expected_rows,
        "pass_rows": count(&|row| row["result"]["pass_fail_inconclusive"] == "pass"),
        "fail_rows": count(&|row| row["result"]["pass_fail_inconclusive"] == "fail"),
        "inconclusive_rows": count(&|row| row["result"]["pass_fail_inconclusive"] == "inconclusive"),
        "comparisons": {
            "delayed_interior_fail_rows": count(&|row| row["identity"]["shape_kind"] == "delayed" && row["identity"]["location_kind"] == "interior" && row["result"]["click_exact"] != true),
            "immediate_interior_fail_rows": count(&|row| row["identity"]["shape_kind"] == "immediate" && row["identity"]["location_kind"] == "interior" && row["result"]["click_exact"] != true),
            "delayed_head_fail_rows": count(&|row| row["identity"]["shape_kind"] == "delayed" && row["identity"]["location_kind"] == "head" && row["result"]["click_exact"] != true),
            "immediate_head_fail_rows": count(&|row| row["identity"]["shape_kind"] == "immediate" && row["identity"]["location_kind"] == "head" && row["result"]["click_exact"] != true),
            "phase_series": phase_series,
        },
        "hypotheses": {
            "H1": "absolute-window alignment is tested by staged/apply/physical exactness in every row",
            "H2": "supported when delayed interior fails, immediate interior passes, and the click-bearing call has ±1 adapter-tick nearest-even error",
            "H3": "supported only when direction/delta changes across pre_roll 0/1/2 for the same shape",
            "H4": "supported only when exact conversion evidence coexists with an independent-law contradiction; per-call TransportInfo remains consumer-unobservable",
        },
    })
}

fn exercise_format(probe: &FixtureProbe, runner_env: &str, runner_stem: &str) {
    let runner = runner_program(runner_env, runner_stem);
    let runner_path = PathBuf::from(runner.clone());
    let staged_fixture = stage_fixture_sibling(probe, &runner_path);
    let (_fixture_size, staged_sha256) = file_facts(&staged_fixture);
    let (_runner_size, runner_sha256) = file_facts(&runner_path);
    assert_eq!(staged_sha256, probe.sha256);
    let cases = matrix_cases(100);
    let dir = evidence_dir();
    fs::create_dir_all(&dir).unwrap();
    let rows_path = dir.join(format!("rows-{}.jsonl", probe.format));
    fs::write(&rows_path, "").unwrap();
    let mut rows = Vec::new();
    for case in cases.iter().copied() {
        let mut row = run_case(probe, &runner, 100, case);
        row["identity"]["runner_path"] = json!(runner_path);
        row["identity"]["runner_sha256"] = json!(runner_sha256);
        row["identity"]["staged_fixture"] =
            json!({"path": staged_fixture, "sha256": staged_sha256, "hash_matches_fixture": true});
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&rows_path)
            .unwrap();
        writeln!(file, "{}", serde_json::to_string(&row).unwrap()).unwrap();
        rows.push(row);
    }
    let summary = summarize(probe.format, &rows, cases.len());
    let summary_path = dir.join(format!("summary-{}.json", probe.format));
    fs::write(
        &summary_path,
        serde_json::to_string_pretty(&summary).unwrap() + "\n",
    )
    .unwrap();
    println!(
        "tim03-frame-indexed-shape-probe {}",
        json!({
            "format": probe.format,
            "rows": rows.len(),
            "expected_rows": cases.len(),
            "rows_path": rows_path,
            "summary_path": summary_path,
            "artifact_absent": false,
            "skip_or_ignored_rows": 0,
        })
    );
    assert_eq!(rows.len(), cases.len(), "shape probe matrix incomplete");
    for row in &rows {
        for key in [
            "schema",
            "identity",
            "production_path",
            "activation_warmup",
            "scheduling_conversion",
            "commands",
            "receipts_control",
            "physical_process",
            "frame_indexed_ring",
            "transport_continuation",
            "result",
            "hypothesis_discriminators",
        ] {
            assert!(
                row.get(key).is_some(),
                "probe row missing required key {key}"
            );
        }
    }
}

#[test]
#[ignore = "artifact-dependent L1 shape probe: requires prebuilt test-only runner"]
fn vst3_frame_indexed_shape_probe() {
    let (probe, _library) = load_vst3();
    exercise_format(&probe, VST3_RUNNER_ENV, VST3_RUNNER_STEM);
}

#[test]
#[ignore = "artifact-dependent L1 shape probe: requires prebuilt test-only runner"]
fn clap_frame_indexed_shape_probe() {
    let (probe, _library) = load_clap();
    exercise_format(&probe, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
}

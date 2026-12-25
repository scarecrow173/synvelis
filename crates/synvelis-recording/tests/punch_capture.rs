//! Actual same-clock input Device callbacks, `StreamWriter`, durable raw
//! journal replay and explicit handle authorization. No Project placement.

#[allow(dead_code)]
mod common;

use std::{fs, sync::Arc};

use ruviform_media_core::ClockDomainId;
use sha2::{Digest as _, Sha256};
use synvelis_project::{
    CaptureStreamId, CounterIdGenerator, MusicalTick, Project, ProjectController,
    RecordingSessionId,
};
use synvelis_recording::{
    ArmState, BufferBudget, ChannelMap, GateSpec, InputBinding, InputStreamSpec, InputTapSpec,
    MockPcm, MonitorState, PreparedRecordingPlan, StagingArea, StagingSessionConfig,
    StagingStreamConfig, build_payload, prepare_manifest,
    punch_capture::{
        HandleCaptureStatus, HandleInput, HandleStreamReceipt, PunchCaptureSession,
        inspect_punch_capture,
    },
    punch_handles::{CaptureRole, HandleRequest, HandleRetention},
};

fn setup() -> (
    Project,
    PreparedRecordingPlan,
    StagingSessionConfig,
    [InputStreamSpec; 2],
) {
    let (project, lanes, epoch) = common::project_with_lanes(2);
    let channels = [2, 1];
    let plan = common::plan_at(
        &project,
        &lanes,
        &channels,
        epoch,
        GateSpec::Punch {
            punch_in: MusicalTick::new(12),
            punch_out: MusicalTick::new(28),
        },
        40,
        48_000,
        BufferBudget {
            chunks: 4,
            chunk_frames: 384,
            spans_per_chunk: 8,
            filled_capacity: 4,
            lookahead_spans: 8,
        },
        384,
    );
    let specs = std::array::from_fn(|i| InputStreamSpec {
        config: common::input_config(channels[i]),
        clock_epoch: epoch,
        max_block_frames: 384,
        callback_queue: 4,
        taps: vec![InputTapSpec {
            binding: InputBinding {
                channel_map: ChannelMap::identity(channels[i]),
                arm: ArmState::On,
                monitor: MonitorState::Auto,
            },
            stream_index: u16::try_from(i).unwrap(),
            session_end: plan.session_end,
            budget: plan.budget,
        }],
    });
    let cfg = StagingSessionConfig {
        session_id: RecordingSessionId::new(200),
        sample_rate: 48_000,
        streams: lanes
            .iter()
            .enumerate()
            .map(|(i, lane)| StagingStreamConfig {
                stream_index: u16::try_from(i).unwrap(),
                capture_stream_id: CaptureStreamId::new(210 + u128::try_from(i).unwrap())
                    .to_tagged(),
                lane_id: lane.to_tagged(),
                channels: channels[i],
            })
            .collect(),
    };
    (project, plan, cfg, specs)
}
fn request() -> HandleRequest {
    HandleRequest {
        pre_frames: 100,
        post_frames: 200,
        max_pcm_bytes: 8400,
        retention: Some(HandleRetention::KeepForReview),
    }
}
fn expected(seed: u32, first: u64, frames: u32, channels: u32) -> Vec<u8> {
    MockPcm { seed }
        .block_pcm(first, frames, channels)
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect()
}
fn assert_receipt(
    area: &StagingArea,
    index: usize,
    receipt: &HandleStreamReceipt,
    frames: u32,
    role_counts: [u64; 3],
    status: HandleCaptureStatus,
) {
    let stream = u16::try_from(index).unwrap();
    let channel = [2, 1][index];
    let bytes = expected([71, 72][index], 280, frames, channel);
    assert_eq!(fs::read(area.media_path(stream)).unwrap(), bytes);
    assert_eq!(receipt.status, status);
    assert_eq!(
        receipt.finalized.verified_sha256,
        Some(format!("sha256:{:x}", Sha256::digest(&bytes)))
    );
    assert_eq!(receipt.finalized.source_frames, u64::from(frames));
    let mut totals = [0; 3];
    let mut cursor = 0;
    for span in &receipt.spans {
        let n = match span.role {
            CaptureRole::Pre => 0,
            CaptureRole::Body => 1,
            CaptureRole::Post => 2,
        };
        assert_eq!(span.source.start, cursor);
        cursor = span.source.end;
        totals[n] += span.source.end - span.source.start;
        assert_eq!(span.body_ticks.is_some(), n == 1);
    }
    assert_eq!(totals, role_counts);
}

fn assert_ordinary_commit_refusal(
    project: &Project,
    area: &StagingArea,
    session: RecordingSessionId,
) {
    let mut controller =
        ProjectController::new((*project).clone(), Box::new(CounterIdGenerator::new(300)));
    assert!(
        build_payload(project, area, session, &mut || 0)
            .unwrap_err()
            .to_string()
            .contains("punch handles")
    );
    assert!(
        prepare_manifest(&mut controller, area)
            .unwrap_err()
            .to_string()
            .contains("punch handles")
    );
    assert_eq!(controller.live(), project);
    assert!(!synvelis_recording::commit_manifest_path(area).exists());
}

#[test]
fn actual_handle_device_writer_durable_roles_and_legacy_commit_refusal() {
    let root = common::tmp_dir("explicit-handle-device");
    let (project, plan, cfg, specs) = setup();
    let a = common::FakeInputDevice::new(2, ClockDomainId::SAMPLE_CLOCK).with_seed(71);
    let b = common::FakeInputDevice::new(1, ClockDomainId::SAMPLE_CLOCK).with_seed(72);
    let inputs = [
        HandleInput {
            device: &a,
            spec: &specs[0],
        },
        HandleInput {
            device: &b,
            spec: &specs[1],
        },
    ];
    assert!(
        PunchCaptureSession::open(
            project.project_id,
            &root,
            &plan,
            HandleRequest {
                max_pcm_bytes: 8399,
                ..request()
            },
            &cfg,
            &inputs
        )
        .is_err()
    );
    assert!(
        PunchCaptureSession::open(
            project.project_id,
            &root,
            &plan,
            HandleRequest {
                retention: None,
                ..request()
            },
            &cfg,
            &inputs
        )
        .is_err()
    );
    let mut worker =
        PunchCaptureSession::open(project.project_id, &root, &plan, request(), &cfg, &inputs)
            .unwrap();
    let area = worker.area().clone();
    for device in [&a, &b] {
        device.stream(0).lock().unwrap().deliver(80);
    }
    worker.checkpoint().unwrap_err();
    assert_eq!(fs::metadata(area.media_path(0)).unwrap().len(), 0);
    assert_eq!(fs::metadata(area.media_path(1)).unwrap().len(), 0);
    worker.start().unwrap();
    for _ in 0..3 {
        a.stream(0).lock().unwrap().deliver(384);
        b.stream(0).lock().unwrap().deliver(384);
        worker.pump();
    }
    worker.checkpoint().unwrap();
    let receipts = worker.finish().unwrap();
    assert_eq!(receipts.len(), 2);
    for (index, receipt) in receipts.iter().enumerate() {
        assert_receipt(
            &area,
            index,
            receipt,
            700,
            [100, 400, 200],
            HandleCaptureStatus::BodyComplete,
        );
        let body = receipt
            .spans
            .iter()
            .filter_map(|span| span.body_ticks)
            .collect::<Vec<_>>();
        assert_eq!(body.first().unwrap().0, MusicalTick::new(12));
        assert_eq!(body.last().unwrap().1, MusicalTick::new(28));
    }
    let reopened = StagingArea::open(&root, cfg.session_id).unwrap();
    assert_eq!(inspect_punch_capture(&reopened).unwrap(), receipts);
    assert_ordinary_commit_refusal(&project, &area, cfg.session_id);
    for device in [&a, &b] {
        device.stream(0).lock().unwrap().deliver(100);
    }
    assert_eq!(inspect_punch_capture(&reopened).unwrap(), receipts);
    // Genuine old stage identity is not inferred from raw data if the
    // explicit authorization metadata is missing or changed.
    let path = area.session_dir.join("manifest.json");
    let original = fs::read(&path).unwrap();
    let mut changed = area.manifest.clone();
    changed
        .punch_handles
        .as_mut()
        .unwrap()
        .request
        .max_pcm_bytes += 4;
    fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(inspect_punch_capture(&area).is_err());
    fs::write(&path, original).unwrap();
    assert_eq!(inspect_punch_capture(&reopened).unwrap(), receipts);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn actual_handle_early_stop_closes_every_callback_and_cancel_retains_only_prefix() {
    for cancelled in [false, true] {
        let root = common::tmp_dir(if cancelled {
            "explicit-handle-cancel"
        } else {
            "explicit-handle-early-stop"
        });
        let (project, plan, cfg, specs) = setup();
        let a = common::FakeInputDevice::new(2, ClockDomainId::SAMPLE_CLOCK).with_seed(71);
        let b = common::FakeInputDevice::new(1, ClockDomainId::SAMPLE_CLOCK).with_seed(72);
        let late = b.clone();
        a.on_stop(Arc::new(move || {
            let stream = late.stream(0);
            let mut stream = stream.lock().unwrap();
            assert!(stream.is_started());
            // There are still authorized session frames in the frozen
            // window. This late callback must nevertheless be excluded.
            stream.deliver(100);
        }));
        let inputs = [
            HandleInput {
                device: &a,
                spec: &specs[0],
            },
            HandleInput {
                device: &b,
                spec: &specs[1],
            },
        ];
        let mut worker =
            PunchCaptureSession::open(project.project_id, &root, &plan, request(), &cfg, &inputs)
                .unwrap();
        let area = worker.area().clone();
        for device in [&a, &b] {
            device.stream(0).lock().unwrap().deliver(80);
        }
        worker.start().unwrap();
        for size in [250, 250] {
            for device in [&a, &b] {
                device.stream(0).lock().unwrap().deliver(size);
            }
            worker.pump();
        }
        let receipts = if cancelled {
            worker.cancel().unwrap()
        } else {
            worker.finish().unwrap()
        };
        for (index, receipt) in receipts.iter().enumerate() {
            assert_receipt(
                &area,
                index,
                receipt,
                300,
                [100, 200, 0],
                HandleCaptureStatus::RecoverablePrefix,
            );
        }
        assert_eq!(inspect_punch_capture(&area).unwrap(), receipts);
        fs::remove_dir_all(root).unwrap();
    }
}

//! Actual `NativeOnly` capture worker through the RF #628 deterministic backend.
//! No hardware, OS endpoint, or clock alignment claim.

#[allow(dead_code)]
mod common;

use ruviform_audio_core::{
    AudioFormat, SampleFormat, SampleRate,
    device::{DeviceError, SupportedBufferSize, SupportedInputFormat},
};
use ruviform_audio_test::{
    backend::{
        DeviceSpec, InputSpec, ScriptedBackend, ScriptedDeviceHandle, StreamFault, StreamScript,
    },
    clock::{JitterSpec, VirtualClock, VirtualClockConfig, VirtualClockDriver},
    oracle::pcm_reference_block,
    pcm::{PcmFixture, PcmPattern, PcmScenario, PcmSegment},
};
use ruviform_media_core::ClockDomainId;
use sha2::{Digest as _, Sha256};
use std::{fs, sync::Arc};
use synvelis_project::{CaptureStreamId, ClockEpochId, LaneId, ProjectId, RecordingSessionId};
use synvelis_recording::{
    ChannelMap, FAULT_EPOCH_DISCONTINUITY, FAULT_INPUT_DISCONTINUITY, FAULT_QUEUE_FULL,
    StagingArea, build_payload,
    native::{
        NativeCapture, NativeCaptureError, NativeCaptureReceipt, NativeCaptureSpec,
        NativeCaptureStatus, inspect_native, recover_native,
    },
};

fn spec(index: u16, rate: u32, channels: u32, max_frames: u64) -> NativeCaptureSpec {
    let mut config = common::input_config(channels);
    config.format.sample_rate = SampleRate::new(rate).expect("native rate");
    NativeCaptureSpec {
        project_id: ProjectId::new(100),
        session_id: RecordingSessionId::new(101),
        stream_id: CaptureStreamId::new(102 + u128::from(index)),
        lane_id: LaneId::new(110 + u128::from(index)),
        clock_epoch: ClockEpochId::new(120 + u128::from(index)),
        stream_index: index,
        config,
        channel_map: ChannelMap::identity(channels),
        max_frames,
        budget: common::budget(),
        max_block_frames: 1024,
        callback_queue: 4,
    }
}

fn clock(rate: u32, epoch: u64, offset_ticks: i64, drift_ppm: i32) -> Arc<VirtualClock> {
    Arc::new(
        VirtualClock::new(VirtualClockConfig {
            sample_rate: rate,
            epoch,
            offset_ticks,
            drift_ppm,
            jitter: JitterSpec::DISABLED,
        })
        .expect("clock"),
    )
}

fn input(
    backend: &mut ScriptedBackend,
    clock: Arc<VirtualClock>,
    request: &NativeCaptureSpec,
    seed: u64,
    frames: u32,
    faults: Vec<StreamFault>,
) -> (ScriptedDeviceHandle, PcmFixture) {
    let format: AudioFormat = request.config.format;
    let channels = format.layout.channels();
    let fixture = PcmFixture::new(
        format.sample_rate,
        u16::try_from(channels).unwrap(),
        PcmPattern::Noise {
            seed,
            amplitude: 0.5,
        },
    )
    .unwrap();
    let mut stream = StreamScript::new(frames);
    stream.faults = faults;
    let handle = backend
        .add_device(DeviceSpec {
            name: format!("native-{}", request.stream_index),
            id: Some(format!("native-{}", request.stream_index)),
            clock: Some(clock),
            output: None,
            input: Some(InputSpec {
                default_format: format,
                supported_formats: vec![SupportedInputFormat {
                    channels,
                    min_sample_rate: format.sample_rate.get(),
                    max_sample_rate: format.sample_rate.get(),
                    buffer_size: SupportedBufferSize::Unknown,
                    sample_format: SampleFormat::F32,
                }],
                pcm: PcmScenario::new(vec![PcmSegment {
                    frame_start: 0,
                    frame_len: 16_384,
                    fixture: fixture.clone(),
                }])
                .unwrap(),
                stream,
                capture_reporting: true,
            }),
        })
        .unwrap();
    (handle, fixture)
}

fn check_pcm(
    area: &StagingArea,
    receipt: &NativeCaptureReceipt,
    fixture: &PcmFixture,
    first: u64,
    count: u32,
    channels: u16,
) {
    let original = fs::read(area.media_path(receipt.finalized.stream_index)).unwrap();
    let expected: Vec<Vec<f32>> = (0..channels)
        .map(|ch| pcm_reference_block(fixture, first, count, ch))
        .collect();
    let mut bytes = vec![];
    for frame in 0..usize::try_from(count).unwrap() {
        for channel in &expected {
            bytes.extend_from_slice(&channel[frame].to_le_bytes());
        }
    }
    assert_eq!(original, bytes);
    assert_eq!(receipt.first_input_frame, Some(first));
    assert_eq!(receipt.end_input_frame, Some(first + u64::from(count)));
    assert_eq!(receipt.finalized.source_frames, u64::from(count));
    assert_eq!(
        receipt.finalized.verified_sha256,
        Some(format!("sha256:{:x}", Sha256::digest(&bytes)))
    );
    assert!(
        receipt
            .finalized
            .spans
            .iter()
            .all(|s| s.project_in == 0 && s.project_out == 0)
    );
    assert_eq!(inspect_native(area).unwrap(), *receipt);
}

#[test]
fn native_clocks_keep_exact_independent_pcm_and_bounds() {
    let a = spec(0, 44_100, 1, 901);
    let b = spec(1, 48_000, 2, 1_000);
    let ca = clock(44_100, 7, 10_000, 120);
    let cb = clock(48_000, 8, 70_000, -120);
    let mut backend = ScriptedBackend::new(Arc::clone(&ca));
    let (da, fa) = input(
        &mut backend,
        Arc::clone(&ca),
        &a,
        11,
        400,
        vec![StreamFault::FramePosition {
            at_callback: 0,
            position: 101,
        }],
    );
    let (db, fb) = input(
        &mut backend,
        Arc::clone(&cb),
        &b,
        22,
        250,
        vec![StreamFault::FramePosition {
            at_callback: 0,
            position: 207,
        }],
    );
    let root = common::tmp_dir("native-independent");
    let mut sa = NativeCapture::open(&root.join("a"), &da, &a).unwrap();
    let mut sb = NativeCapture::open(&root.join("b"), &db, &b).unwrap();
    let aa = sa.area().clone();
    let ab = sb.area().clone();
    let mut ta = VirtualClockDriver::new(ca);
    let mut tb = VirtualClockDriver::new(cb);
    sa.start().unwrap();
    for _ in 0..2 {
        let r = da.pump_input_next().unwrap();
        ta.advance_frames(u64::from(r.frames));
        sa.pump();
    }
    sb.start().unwrap();
    for _ in 0..4 {
        let r = da.pump_input_next().unwrap();
        ta.advance_frames(u64::from(r.frames));
        sa.pump();
        let r = db.pump_input_next().unwrap();
        tb.advance_frames(u64::from(r.frames));
        sb.pump();
    }
    let ra = sa.stop().unwrap();
    let rb = sb.stop().unwrap();
    assert_eq!(ra.status, NativeCaptureStatus::Complete);
    assert_eq!(rb.status, NativeCaptureStatus::Complete);
    assert_ne!(ra.clock.domain, rb.clock.domain);
    assert_ne!(ra.clock.epoch, rb.clock.epoch);
    assert_eq!(ra.finalized.sample_rate, 44_100);
    assert_eq!(rb.finalized.sample_rate, 48_000);
    check_pcm(&aa, &ra, &fa, 101, 901, 1);
    check_pcm(&ab, &rb, &fb, 207, 1_000, 2);
    assert_ne!(ra.finalized.verified_sha256, rb.finalized.verified_sha256);
    let (p, _, _) = common::project_with_lanes(1);
    assert!(build_payload(&p, &aa, a.session_id, &mut || 0).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_fault_and_recovery_preserve_prefix_without_relabeling() {
    let a = spec(0, 44_100, 1, 2_000);
    let b = spec(1, 48_000, 1, 2_000);
    let ca = clock(44_100, 9, 10_000, 120);
    let cb = clock(48_000, 10, 70_000, -120);
    let mut backend = ScriptedBackend::new(Arc::clone(&ca));
    let (da, fa) = input(
        &mut backend,
        Arc::clone(&ca),
        &a,
        33,
        200,
        vec![
            StreamFault::FramePosition {
                at_callback: 2,
                position: 900,
            },
            StreamFault::Error {
                at_callback: 2,
                error: DeviceError::ClockDiscontinuity,
            },
        ],
    );
    let (db, fb) = input(&mut backend, Arc::clone(&cb), &b, 44, 250, vec![]);
    let root = common::tmp_dir("native-fault");
    let mut sa = NativeCapture::open(&root.join("a"), &da, &a).unwrap();
    let mut sb = NativeCapture::open(&root.join("b"), &db, &b).unwrap();
    let aa = sa.area().clone();
    let ab = sb.area().clone();
    sa.start().unwrap();
    sb.start().unwrap();
    let (mut ta, mut tb) = (VirtualClockDriver::new(ca), VirtualClockDriver::new(cb));
    for _ in 0..4 {
        let r = da.pump_input_next().unwrap();
        ta.advance_frames(u64::from(r.frames));
        sa.pump();
        let r = db.pump_input_next().unwrap();
        tb.advance_frames(u64::from(r.frames));
        sb.pump();
    }
    assert_ne!(sa.fault_bits() & FAULT_EPOCH_DISCONTINUITY, 0);
    assert_eq!(sb.fault_bits(), 0);
    let ra = sa.stop().unwrap();
    assert_eq!(ra.status, NativeCaptureStatus::RecoverablePrefix);
    check_pcm(&aa, &ra, &fa, 0, 400, 1);
    sb.checkpoint().unwrap();
    drop(sb); // no explicit stop receipt; recover the durable prefix
    let ab = StagingArea::open(&ab.root, b.session_id).unwrap();
    let rb = recover_native(&ab).unwrap();
    assert_eq!(rb.status, NativeCaptureStatus::RecoverablePrefix);
    assert_eq!(rb.fault_bits, None);
    check_pcm(&ab, &rb, &fb, 0, 1_000, 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_missing_position_queue_full_and_unknown_fail_closed() {
    let req = spec(0, 48_000, 1, 1_000);
    let root = common::tmp_dir("native-rejection");
    let unknown = common::FakeInputDevice::new(1, ClockDomainId::UNKNOWN);
    assert!(matches!(
        NativeCapture::open(&root.join("unknown"), &unknown, &req),
        Err(NativeCaptureError::Input(_))
    ));
    for (name, position_missing) in [("position", true), ("queue", false)] {
        let dev = common::FakeInputDevice::new(1, ClockDomainId::new(30));
        let mut r = req.clone();
        r.callback_queue = 1;
        let mut stage = NativeCapture::open(&root.join(name), &dev, &r).unwrap();
        let area = stage.area().clone();
        stage.start().unwrap();
        let shared = dev.stream(0);
        shared.lock().unwrap().deliver(100);
        stage.checkpoint().unwrap();
        {
            let mut s = shared.lock().unwrap();
            if position_missing {
                s.set_report_position(false);
                s.set_report_capture(true);
            }
            s.deliver(100);
            s.deliver(100);
        }
        let expected = if position_missing {
            FAULT_INPUT_DISCONTINUITY
        } else {
            FAULT_QUEUE_FULL
        };
        assert_ne!(stage.fault_bits() & expected, 0);
        let receipt = stage.stop().unwrap();
        assert_eq!(receipt.status, NativeCaptureStatus::RecoverablePrefix);
        assert_eq!(receipt.finalized.source_frames, 100);
        assert_eq!(receipt.first_input_frame, Some(0));
        assert_eq!(receipt.end_input_frame, Some(100));
        assert_eq!(fs::metadata(area.media_path(0)).unwrap().len(), 400);
    }
    fs::remove_dir_all(root).unwrap();
}

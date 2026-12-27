//! Native multi-device lifecycle using the real RF scripted backend. A batch
//! selection, worker faults, raw journal and stage identity are all separate
//! from any Project placement or physical-device acceptance.

#[allow(dead_code)]
mod common;

use ruviform_audio_core::{
    AudioFormat, ChannelLayout, SampleFormat, SampleRate,
    device::{
        BufferSize, Device, DeviceError, InputStreamConfig, SupportedBufferSize,
        SupportedInputFormat,
    },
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
use std::{fs, path::PathBuf, sync::Arc};
use synvelis_project::{CounterIdGenerator, LaneId, ProjectController};
use synvelis_recording::{
    BufferBudget, ChannelMap, FAULT_EPOCH_DISCONTINUITY, InputBindError, StagingArea,
    native::{NativeCaptureError, NativeCaptureReceipt, NativeCaptureStatus, inspect_native},
    native_batch::{NativeBatchManifest, NativeCaptureBatch, NativeInputSelection},
};

fn batch_root(name: &str) -> PathBuf {
    let root = common::tmp_dir(name);
    fs::create_dir(&root).unwrap();
    // On Windows the staged manifest's temporary name can exceed MAX_PATH.
    // Canonicalization gives the fixture a verbatim path for atomic publication.
    fs::canonicalize(root).unwrap()
}

fn format(rate: u32, channels: u32) -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(rate).unwrap(),
        layout: if channels == 1 {
            ChannelLayout::Mono
        } else {
            ChannelLayout::Stereo
        },
        sample_format: SampleFormat::F32,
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
        .unwrap(),
    )
}
fn device(
    backend: &mut ScriptedBackend,
    clock: Arc<VirtualClock>,
    format: AudioFormat,
    seed: u64,
    faults: Vec<StreamFault>,
) -> (ScriptedDeviceHandle, PcmFixture) {
    let channels = format.layout.channels();
    let rate = format.sample_rate.get();
    let fixture = PcmFixture::new(
        format.sample_rate,
        u16::try_from(channels).unwrap(),
        PcmPattern::Noise {
            seed,
            amplitude: 0.5,
        },
    )
    .unwrap();
    let mut stream = StreamScript::new(200);
    stream.faults = faults;
    let handle = backend
        .add_device(DeviceSpec {
            name: format!("native {seed}"),
            id: Some(format!("native-{seed}")),
            clock: Some(clock),
            output: None,
            input: Some(InputSpec {
                default_format: format,
                supported_formats: vec![SupportedInputFormat {
                    channels,
                    min_sample_rate: rate,
                    max_sample_rate: rate,
                    buffer_size: SupportedBufferSize::Unknown,
                    sample_format: SampleFormat::F32,
                }],
                pcm: PcmScenario::new(vec![PcmSegment {
                    frame_start: 0,
                    frame_len: 16_384,
                    fixture,
                }])
                .unwrap(),
                stream,
                capture_reporting: true,
            }),
        })
        .unwrap();
    (handle, fixture)
}
fn selection(
    device: &dyn Device,
    lane_id: LaneId,
    format: AudioFormat,
    max_frames: u64,
) -> NativeInputSelection<'_> {
    NativeInputSelection {
        device,
        lane_id,
        config: InputStreamConfig {
            format,
            buffer_size: BufferSize::Default,
        },
        channel_map: ChannelMap::identity(format.layout.channels()),
        max_frames,
        budget: BufferBudget {
            chunks: 8,
            chunk_frames: 256,
            spans_per_chunk: 1,
            filled_capacity: 8,
            lookahead_spans: 1,
        },
        max_block_frames: 256,
        callback_queue: 4,
    }
}
fn expected_pcm(fixture: &PcmFixture, first: u64, frames: u32, channels: u16) -> Vec<u8> {
    let planar = (0..channels)
        .map(|ch| pcm_reference_block(fixture, first, frames, ch))
        .collect::<Vec<_>>();
    let mut result = vec![];
    for i in 0..usize::try_from(frames).unwrap() {
        for ch in &planar {
            result.extend_from_slice(&ch[i].to_le_bytes());
        }
    }
    result
}

fn controller() -> (ProjectController, Vec<LaneId>) {
    let (project, lanes, _) = common::project_with_lanes(2);
    (
        ProjectController::new(project, Box::new(CounterIdGenerator::new(100))),
        lanes,
    )
}

fn check_complete_capture(
    receipts: &[NativeCaptureReceipt],
    areas: &[StagingArea],
    expected: [Vec<u8>; 2],
) {
    assert_eq!(receipts.len(), 2);
    for (index, (receipt, bytes)) in receipts.iter().zip(expected).enumerate() {
        let area = &areas[index];
        assert_eq!(receipt.status, NativeCaptureStatus::Complete);
        assert_eq!(*receipt, inspect_native(area).unwrap());
        assert_eq!(
            receipt.finalized.verified_sha256,
            Some(format!("sha256:{:x}", Sha256::digest(&bytes)))
        );
        assert_eq!(
            fs::read(area.media_path(u16::try_from(index).unwrap())).unwrap(),
            bytes
        );
    }
}

#[test]
fn native_batch_real_selected_streams_reopen_with_independent_native_pcm() {
    let root = batch_root("native-batch-worker");
    let (mut c, lanes) = controller();
    let before = c.live().clone();
    let a = format(44_100, 1);
    let b = format(48_000, 2);
    let ca = clock(44_100, 10, 10_000, 120);
    let cb = clock(48_000, 11, 70_000, -120);
    let mut backend = ScriptedBackend::new(Arc::clone(&ca));
    let (da, fa) = device(
        &mut backend,
        Arc::clone(&ca),
        a,
        41,
        vec![StreamFault::FramePosition {
            at_callback: 0,
            position: 17,
        }],
    );
    let (db, fb) = device(
        &mut backend,
        Arc::clone(&cb),
        b,
        42,
        vec![StreamFault::FramePosition {
            at_callback: 0,
            position: 31,
        }],
    );
    let mut batch = NativeCaptureBatch::open(
        &mut c,
        &root,
        &[
            selection(&da, lanes[0], a, 501),
            selection(&db, lanes[1], b, 701),
        ],
    )
    .unwrap();
    let selected = batch.manifest().clone();
    assert_eq!(
        selected,
        NativeBatchManifest::load(&root, selected.session_id).unwrap()
    );
    assert_ne!(
        selected.streams[0].clock.domain,
        selected.streams[1].clock.domain
    );
    assert_ne!(
        selected.streams[0].clock.epoch,
        selected.streams[1].clock.epoch
    );
    assert_eq!(*c.live(), before);
    let areas = selected.areas(&root).unwrap();
    assert_eq!(fs::metadata(areas[0].media_path(0)).unwrap().len(), 0);
    assert_eq!(fs::metadata(areas[1].media_path(1)).unwrap().len(), 0);
    assert!(batch.start().unwrap().iter().all(Result::is_ok));
    assert!(batch.start().is_err());
    let (mut ta, mut tb) = (VirtualClockDriver::new(ca), VirtualClockDriver::new(cb));
    // Explicit batch start need not mean simultaneous first device frames.
    // A has two delivered callbacks before B produces its first one.
    for _ in 0..2 {
        let ra = da.pump_input_next().unwrap();
        ta.advance_frames(u64::from(ra.frames));
        batch.pump();
    }
    for _ in 0..4 {
        let rb = db.pump_input_next().unwrap();
        tb.advance_frames(u64::from(rb.frames));
        batch.pump();
        let ra = da.pump_input_next().unwrap();
        ta.advance_frames(u64::from(ra.frames));
        batch.pump();
    }
    assert!(batch.checkpoint().iter().all(Result::is_ok));
    let receipts = batch
        .stop()
        .unwrap()
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let expected = [expected_pcm(&fa, 17, 501, 1), expected_pcm(&fb, 31, 701, 2)];
    check_complete_capture(&receipts, &areas, expected);
    assert_eq!(receipts[0].first_input_frame, Some(17));
    assert_eq!(receipts[0].end_input_frame, Some(518));
    assert_eq!(receipts[1].first_input_frame, Some(31));
    assert_eq!(receipts[1].end_input_frame, Some(732));
    assert_eq!(*c.live(), before);
    assert!(da.pump_input_next().is_err());
    assert!(db.pump_input_next().is_err());
    // A stale batch selection cannot be substituted for the immutable set.
    let mut stale = selected;
    stale.streams[1].sample_rate = 44_100;
    assert!(stale.areas(&root).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_batch_stream_fault_does_not_poison_the_other_device() {
    let root = batch_root("native-batch-worker-partial");
    let (mut c, lanes) = controller();
    let a = format(44_100, 1);
    let b = format(48_000, 1);
    let ca = clock(44_100, 12, 10_000, 120);
    let cb = clock(48_000, 13, 20_000, -120);
    let mut backend = ScriptedBackend::new(Arc::clone(&ca));
    let (da, fa) = device(
        &mut backend,
        Arc::clone(&ca),
        a,
        55,
        vec![
            StreamFault::FramePosition {
                at_callback: 2,
                position: 1_000,
            },
            StreamFault::Error {
                at_callback: 2,
                error: DeviceError::ClockDiscontinuity,
            },
        ],
    );
    let (db, fb) = device(&mut backend, Arc::clone(&cb), b, 56, vec![]);
    let mut batch = NativeCaptureBatch::open(
        &mut c,
        &root,
        &[
            selection(&da, lanes[0], a, 2_000),
            selection(&db, lanes[1], b, 600),
        ],
    )
    .unwrap();
    let selected = batch.manifest().clone();
    assert!(batch.start().unwrap().iter().all(Result::is_ok));
    let (mut ta, mut tb) = (VirtualClockDriver::new(ca), VirtualClockDriver::new(cb));
    for _ in 0..4 {
        let ra = da.pump_input_next().unwrap();
        ta.advance_frames(u64::from(ra.frames));
        batch.pump();
        let rb = db.pump_input_next().unwrap();
        tb.advance_frames(u64::from(rb.frames));
        batch.pump();
    }
    let fault_bits = batch.fault_bits().collect::<Vec<_>>();
    assert_eq!(fault_bits.len(), 2);
    assert_ne!(fault_bits[0] & FAULT_EPOCH_DISCONTINUITY, 0);
    assert_eq!(fault_bits[1], 0);
    let receipts = batch
        .stop()
        .unwrap()
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(receipts[0].status, NativeCaptureStatus::RecoverablePrefix);
    assert_ne!(
        receipts[0].fault_bits.unwrap() & FAULT_EPOCH_DISCONTINUITY,
        0
    );
    assert_eq!(receipts[0].finalized.source_frames, 400);
    assert_eq!(receipts[1].status, NativeCaptureStatus::Complete);
    assert_eq!(receipts[1].finalized.source_frames, 600);
    let areas = selected.areas(&root).unwrap();
    assert_eq!(
        fs::read(areas[0].media_path(0)).unwrap(),
        expected_pcm(&fa, 0, 400, 1)
    );
    assert_eq!(
        fs::read(areas[1].media_path(1)).unwrap(),
        expected_pcm(&fb, 0, 600, 1)
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_batch_failed_second_open_never_authorizes_first_input() {
    let root = batch_root("native-batch-worker-failed-open");
    let (mut c, lanes) = controller();
    let before = c.live().clone();
    let first = common::FakeInputDevice::new(1, ClockDomainId::SAMPLE_CLOCK);
    let second = common::FakeInputDevice::new(1, ClockDomainId::MONOTONIC);
    second.fail_open(DeviceError::Unsupported);
    let f = format(48_000, 1);
    let batch_id = synvelis_project::RecordingSessionId::new(c.peek_raw_id());
    let Err(error) = NativeCaptureBatch::open(
        &mut c,
        &root,
        &[
            selection(&first, lanes[0], f, 200),
            selection(&second, lanes[1], f, 200),
        ],
    ) else {
        panic!("the second device must reject open");
    };
    assert!(
        matches!(
            error,
            NativeCaptureError::Input(InputBindError::Device(DeviceError::Unsupported))
        ),
        "expected the second device's open error, got {error:?}"
    );
    // The fake port can deliver an already queued callback after close.
    // Its first worker never had explicit Record authorization.
    first.stream(0).lock().unwrap().deliver(100);
    let stream_root = root
        .join("native-recordings")
        .join(batch_id.to_tagged())
        .join("stream-0000");
    let area = synvelis_recording::StagingArea::open(&stream_root, batch_id).unwrap();
    assert_eq!(fs::metadata(area.media_path(0)).unwrap().len(), 0);
    assert!(matches!(
        NativeBatchManifest::load(&root, batch_id),
        Err(NativeCaptureError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound
    ));
    assert_eq!(*c.live(), before);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_batch_disables_every_input_before_first_stream_stops() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let root = batch_root("native-batch-stop-order");
    let (mut c, lanes) = controller();
    let first = common::FakeInputDevice::new(1, ClockDomainId::SAMPLE_CLOCK);
    let second = common::FakeInputDevice::new(1, ClockDomainId::MONOTONIC).with_seed(92);
    let other = second.clone();
    let hook_count = Arc::new(AtomicU32::new(0));
    let hook_count_cb = Arc::clone(&hook_count);
    first.on_stop(Arc::new(move || {
        let stream = other.stream(0);
        let mut active = stream.lock().unwrap();
        assert!(active.is_started(), "B is not yet physically stopped");
        active.deliver(100);
        hook_count_cb.fetch_add(1, Ordering::AcqRel);
    }));
    let f = format(48_000, 1);
    let mut batch = NativeCaptureBatch::open(
        &mut c,
        &root,
        &[
            selection(&first, lanes[0], f, 2_000),
            selection(&second, lanes[1], f, 2_000),
        ],
    )
    .unwrap();
    let selected = batch.manifest().clone();
    assert!(batch.start().unwrap().iter().all(Result::is_ok));
    first.stream(0).lock().unwrap().deliver(100);
    second.stream(0).lock().unwrap().deliver(100);
    batch.pump();
    let receipts = batch
        .stop()
        .unwrap()
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(hook_count.load(Ordering::Acquire), 1);
    assert_eq!(receipts[0].finalized.source_frames, 100);
    assert_eq!(
        receipts[1].finalized.source_frames, 100,
        "B callback during A.stop was unauthorized"
    );
    assert_eq!(receipts[1].status, NativeCaptureStatus::Complete);
    let areas = selected.areas(&root).unwrap();
    let expected = synvelis_recording::MockPcm { seed: 92 }
        .block_pcm(0, 100, 1)
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect::<Vec<_>>();
    assert_eq!(fs::read(areas[1].media_path(1)).unwrap(), expected);
    fs::remove_dir_all(root).unwrap();
}

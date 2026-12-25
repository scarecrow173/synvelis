//! Deterministic RF capture + finite offline measured-clock fixture. The
//! virtual clock epochs and pair relation are supplied by the test oracle,
//! not inferred from physical device timings or project-assigned epochs.

use ruviform_audio_core::{
    AudioFormat, ChannelLayout, SampleFormat, SampleRate, SpeakerMask,
    device::{BufferSize, InputStreamConfig, SupportedBufferSize, SupportedInputFormat},
};
use ruviform_audio_test::{
    backend::{
        DeviceSpec, InputSpec, ScriptedBackend, ScriptedDeviceHandle, StreamFault, StreamScript,
    },
    clock::{JitterSpec, VirtualClock, VirtualClockConfig, VirtualClockDriver},
    oracle::pcm_reference_block,
    pcm::{PcmFixture, PcmPattern, PcmScenario, PcmSegment},
};
use ruviform_media_core::{
    ClockDomainId, ClockEpochId as BackendEpoch, ClockGap, ClockGapKind, ClockSyncRequest,
    DegradationConsent, DegradationKind, RelationFloor, SyncDegradationPolicy, SyncResourceBudget,
};
use sha2::{Digest as _, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use synvelis_player::native_clock_sync::{
    MeasuredClockPair, NativeClockSource, OfflineClockDerived, OfflineClockError,
    OfflineClockRequest, StreamDirection, StreamRef, derive_native_stages, derive_offline_clock,
};
use synvelis_project::{CaptureStreamId, ClockEpochId, LaneId, ProjectId, RecordingSessionId};
use synvelis_recording::{
    BufferBudget, ChannelMap, StagingArea,
    native::{NativeCapture, NativeCaptureSpec, NativeCaptureStatus, inspect_native},
};

const FRAMES: u32 = 60_001;
struct Captured {
    source: NativeClockSource,
    pcm: Vec<Vec<f32>>,
    raw_sha: String,
    path: PathBuf,
    original: Vec<u8>,
    area: StagingArea,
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
fn scripted_device(
    backend: &mut ScriptedBackend,
    index: u16,
    format: AudioFormat,
    first: u64,
    fixture: PcmFixture,
) -> ScriptedDeviceHandle {
    let rate = format.sample_rate.get();
    let channels = format.layout.channels();
    let mut stream = StreamScript::new(1024);
    stream.faults = vec![StreamFault::FramePosition {
        at_callback: 0,
        position: first,
    }];
    backend
        .add_device(DeviceSpec {
            name: format!("clock fixture {index}"),
            id: Some(format!("fixture-{index}")),
            clock: None,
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
                    frame_len: 200_000,
                    fixture,
                }])
                .unwrap(),
                stream,
                capture_reporting: true,
            }),
        })
        .unwrap()
}
fn capture(
    root: &Path,
    index: u16,
    format: AudioFormat,
    first: u64,
    frames: u32,
    pattern: PcmPattern,
    fixture_drift: i32,
) -> Captured {
    let rate = format.sample_rate.get();
    let channels = format.layout.channels();
    let clock = Arc::new(
        VirtualClock::new(VirtualClockConfig {
            sample_rate: rate,
            epoch: 20 + u64::from(index),
            offset_ticks: 1000 + 100 * i64::from(index),
            drift_ppm: fixture_drift,
            jitter: JitterSpec::DISABLED,
        })
        .unwrap(),
    );
    let fixture = PcmFixture::new(
        format.sample_rate,
        u16::try_from(channels).unwrap(),
        pattern,
    )
    .unwrap();
    let mut backend = ScriptedBackend::new(Arc::clone(&clock));
    let device = scripted_device(&mut backend, index, format, first, fixture);
    let request = NativeCaptureSpec {
        project_id: ProjectId::new(1),
        session_id: RecordingSessionId::new(2),
        stream_id: CaptureStreamId::new(3 + u128::from(index)),
        lane_id: LaneId::new(5 + u128::from(index)),
        clock_epoch: ClockEpochId::new(7 + u128::from(index)),
        stream_index: index,
        config: InputStreamConfig {
            format,
            buffer_size: BufferSize::Default,
        },
        channel_map: ChannelMap::identity(channels),
        max_frames: u64::from(frames),
        budget: BufferBudget {
            chunks: 4,
            chunk_frames: 1024,
            spans_per_chunk: 1,
            filled_capacity: 4,
            lookahead_spans: 1,
        },
        max_block_frames: 1024,
        callback_queue: 2,
    };
    let mut worker = NativeCapture::open(root, &device, &request).unwrap();
    let area = worker.area().clone();
    let media = area.media_path(index);
    worker.start().unwrap();
    let mut driver = VirtualClockDriver::new(Arc::clone(&clock));
    for _ in 0..frames.div_ceil(1024) {
        let block = device.pump_input_next().unwrap();
        driver.advance_frames(u64::from(block.frames));
        worker.pump();
    }
    let receipt = worker.stop().unwrap();
    assert_eq!(receipt.status, NativeCaptureStatus::Complete);
    assert_eq!(receipt.first_input_frame, Some(first));
    assert_eq!(receipt.end_input_frame, Some(first + u64::from(frames)));
    let pcm = (0..u16::try_from(channels).unwrap())
        .map(|ch| pcm_reference_block(&fixture, first, frames, ch))
        .collect::<Vec<_>>();
    let original = fs::read(&media).unwrap();
    let mut expected = Vec::new();
    for n in 0..usize::try_from(frames).unwrap() {
        for ch in &pcm {
            expected.extend_from_slice(&ch[n].to_le_bytes());
        }
    }
    assert_eq!(original, expected);
    let digest = format!("sha256:{:x}", Sha256::digest(&original));
    assert_eq!(
        receipt.finalized.verified_sha256.as_deref(),
        Some(digest.as_str())
    );
    // The virtual clock fixture exposes its actual epoch directly. The
    // production Device input callback does not expose that field.
    let source = NativeClockSource {
        stream_id: request.stream_id,
        capture_epoch: request.clock_epoch,
        reported: StreamRef {
            device: None,
            direction: StreamDirection::Input,
            format,
            domain: ClockDomainId::new(receipt.clock.domain),
            epoch: Some(BackendEpoch::new(clock.epoch())),
        },
        frames: first..first + u64::from(frames),
    };
    Captured {
        source,
        pcm,
        raw_sha: digest,
        path: media,
        original,
        area,
    }
}

// Independent exact-rational mapping oracle: not RF calibration or gate code.
fn true_ratio(source: &NativeClockSource, target: &NativeClockSource, ppm: i32) -> (u128, u128) {
    (
        u128::from(target.reported.format.sample_rate.get())
            * u128::try_from(1_000_000 + ppm).unwrap(),
        u128::from(source.reported.format.sample_rate.get()) * 1_000_000,
    )
}
fn true_target(source_frame: u64, (num, den): (u128, u128), offset: u64) -> u64 {
    let scaled = u128::from(source_frame) * num;
    let q = scaled / den;
    let r = scaled % den;
    offset + u64::try_from(q + u128::from(r > den - r || (r == den - r && q % 2 == 1))).unwrap()
}
fn measured_pairs(
    source: &NativeClockSource,
    target: &NativeClockSource,
    ppm: i32,
    offset: u64,
) -> Vec<MeasuredClockPair> {
    let ratio = true_ratio(source, target, ppm);
    (0..=6)
        .map(|index| {
            let source_frame = source.frames.start + 10_000 * index;
            MeasuredClockPair {
                source_epoch: source.capture_epoch,
                target_epoch: target.capture_epoch,
                source_backend_epoch: source.reported.epoch.unwrap(),
                target_backend_epoch: target.reported.epoch.unwrap(),
                source_frame,
                target_frame: true_target(source_frame, ratio, offset),
            }
        })
        .collect()
}
fn request<'a>(
    source: &'a Captured,
    target: &'a Captured,
    pairs: &'a [MeasuredClockPair],
) -> OfflineClockRequest<'a> {
    OfflineClockRequest {
        source: &source.source,
        target: &target.source,
        interval: source.source.frames.clone(),
        pairs,
        measurement_epoch: source.source.reported.epoch.unwrap(),
        gap: None,
        latency_frames: Some(7),
        consent: true,
        sync: ClockSyncRequest {
            required_relation: RelationFloor::EstimatedWithin {
                max_error_frames: 3,
            },
            budget: SyncResourceBudget {
                max_error_frames: 3,
                max_latency_frames: 128,
                max_buffer_frames: 160_000,
                max_drift_ppm: 200,
            },
            on_degrade: SyncDegradationPolicy::FailStop,
        },
        fit_error_frames: 3,
        max_placement_error_frames: 3,
        max_source_frames: 160_000,
        max_output_frames: 160_000,
        chunk_frames: 211,
        expected_raw_sha256: &source.raw_sha,
    }
}
fn verify_derived(
    result: &OfflineClockDerived,
    source: &Captured,
    target: &Captured,
    ppm: i32,
    offset: u64,
) {
    let ratio = true_ratio(&source.source, &target.source, ppm);
    let expected_frames = u64::try_from((u128::from(FRAMES) * ratio.0).div_ceil(ratio.1)).unwrap();
    assert!(
        result.target_interval.start.abs_diff(true_target(
            source.source.frames.start,
            ratio,
            offset
        )) <= 3
    );
    assert!(
        (result.target_interval.end - result.target_interval.start).abs_diff(expected_frames) <= 3
    );
    assert!(result.placement_error_frames <= 3);
    assert_eq!(result.degradations.len(), 0);
    assert_eq!(result.raw_sha256, source.raw_sha);
    assert_eq!(result.source_interval, source.source.frames);
    assert_eq!(result.pcm.len(), source.pcm.len());
    assert!(result.pcm.iter().all(|ch| u64::try_from(ch.len()).unwrap()
        == result.target_interval.end - result.target_interval.start));
    assert!(result.pcm.iter().flatten().all(|sample| sample.is_finite()));
    assert_eq!(result.rf_provenance.sources[0], source.source.reported);
    assert_eq!(fs::read(&source.path).unwrap(), source.original);
    assert_eq!(fs::read(&target.path).unwrap(), target.original);
}

#[test]
fn measured_bidirectional_native_pcm_conversion_and_partition_identity() {
    let root = synvelis_test_support::test_tmp_dir().join("offline-native-clock");
    fs::create_dir_all(&root).unwrap();
    for (case, source_rate, target_rate, ppm, channels, pattern) in [
        (
            0,
            44_100,
            48_000,
            120,
            2,
            PcmPattern::Noise {
                seed: 17,
                amplitude: 0.25,
            },
        ),
        (
            1,
            48_000,
            44_100,
            -120,
            1,
            PcmPattern::Constant { value: 0.25 },
        ),
    ] {
        let source = capture(
            &root.join(format!("s{case}")),
            0,
            format(source_rate, channels),
            100,
            FRAMES,
            pattern,
            0,
        );
        let target = capture(
            &root.join(format!("t{case}")),
            1,
            format(target_rate, 1),
            0,
            90_000,
            PcmPattern::Constant { value: 0.0 },
            ppm,
        );
        let pairs = measured_pairs(&source.source, &target.source, ppm, 257);
        let mut request = request(&source, &target, &pairs);
        let derived = derive_native_stages(&source.area, &target.area, &request).unwrap();
        assert_eq!(
            derived.target_raw_sha256.as_deref(),
            Some(target.raw_sha.as_str())
        );
        verify_derived(&derived, &source, &target, ppm, 257);
        request.chunk_frames = 509;
        let other = derive_native_stages(&source.area, &target.area, &request).unwrap();
        assert_eq!(derived.target_interval, other.target_interval);
        assert_eq!(derived.input_step, other.input_step);
        for (a, b) in derived.pcm.iter().zip(&other.pcm) {
            assert_eq!(a.len(), b.len());
            assert!(a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits()));
        }
        if channels == 1 {
            assert!(
                derived.pcm[0][64..derived.pcm[0].len() - 64]
                    .iter()
                    .all(|&value| (value - 0.25).abs() < 2e-6)
            );
        } else {
            assert!(
                derived.pcm[0]
                    .iter()
                    .zip(&derived.pcm[1])
                    .any(|(a, b)| a.to_bits() != b.to_bits())
            );
        }
    }
    fs::remove_dir_all(root).unwrap();
}

fn refuse(request: &OfflineClockRequest<'_>, pcm: &[Vec<f32>]) -> OfflineClockError {
    match derive_offline_clock(request, pcm) {
        Ok(_) => panic!("unexpected derived media"),
        Err(error) => error,
    }
}

#[test]
fn consent_identity_gap_coverage_latency_and_budget_fail_closed() {
    let root = synvelis_test_support::test_tmp_dir().join("offline-native-refusal");
    fs::create_dir_all(&root).unwrap();
    let source = capture(
        &root.join("s"),
        0,
        format(44_100, 1),
        100,
        FRAMES,
        PcmPattern::Constant { value: 0.25 },
        0,
    );
    let target = capture(
        &root.join("t"),
        1,
        format(48_000, 1),
        0,
        90_000,
        PcmPattern::Constant { value: 0.0 },
        120,
    );
    let pairs = measured_pairs(&source.source, &target.source, 120, 257);
    let mut req = request(&source, &target, &pairs);
    req.consent = false;
    assert_eq!(refuse(&req, &source.pcm), OfflineClockError::NoConsent);
    req.consent = true;
    req.gap = Some(ClockGap {
        at_source_ticks: 4_000,
        ticks: 1,
        kind: ClockGapKind::EpochReset,
    });
    assert_eq!(refuse(&req, &source.pcm), OfflineClockError::Gap);
    req.gap = None;
    let mut bad = source.source.clone();
    bad.reported.epoch = None;
    req.source = &bad;
    assert_eq!(refuse(&req, &source.pcm), OfflineClockError::Identity);
    req.source = &source.source;
    let mut mismatched = pairs.clone();
    mismatched[3].target_backend_epoch = BackendEpoch::new(999);
    req.pairs = &mismatched;
    assert_eq!(refuse(&req, &source.pcm), OfflineClockError::Identity);
    req.pairs = &pairs[..pairs.len() - 1];
    assert_eq!(refuse(&req, &source.pcm), OfflineClockError::Coverage);
    req.pairs = &pairs;
    req.latency_frames = None;
    assert!(matches!(
        refuse(&req, &source.pcm),
        OfflineClockError::Gate(_)
    ));
    req.latency_frames = Some(900);
    assert!(matches!(
        refuse(&req, &source.pcm),
        OfflineClockError::Gate(_)
    ));
    req.latency_frames = Some(7);
    req.sync.budget.max_buffer_frames = 4;
    assert!(matches!(
        refuse(&req, &source.pcm),
        OfflineClockError::Gate(_)
    ));
    req.sync.budget.max_buffer_frames = 160_000;
    req.max_output_frames = 2;
    assert_eq!(refuse(&req, &source.pcm), OfflineClockError::Budget);
    req.max_output_frames = 160_000;
    req.max_source_frames = 2;
    assert_eq!(refuse(&req, &source.pcm), OfflineClockError::Budget);
    req.max_source_frames = 160_000;
    req.expected_raw_sha256 = "foreign";
    assert_eq!(refuse(&req, &source.pcm), OfflineClockError::RawDigest);
    check_clock_grid_ratio_and_degradation(&source, &target, &pairs);
    assert_eq!(fs::read(&source.path).unwrap(), source.original);
    assert_eq!(fs::read(&target.path).unwrap(), target.original);
    fs::remove_dir_all(root).unwrap();
}

fn check_clock_grid_ratio_and_degradation(
    source: &Captured,
    target: &Captured,
    pairs: &[MeasuredClockPair],
) {
    let mut req = request(source, target, pairs);
    // Distinct synthetic measurement evidence with residuals that cannot all
    // lie on one linear output grid; zero placement budget must refuse.
    let mut noisy = pairs.to_vec();
    noisy[4].target_frame += 2;
    noisy[5].target_frame -= 2;
    req.pairs = &noisy;
    req.max_placement_error_frames = 0;
    assert_eq!(refuse(&req, &source.pcm), OfflineClockError::PlacementError);
    req.pairs = pairs;
    req.max_placement_error_frames = 3;
    // A synthetic 3:1 descriptor is intentionally outside RF's admitted
    // step range. The stage reader would reject its format mismatch first.
    let mut outside_source = source.source.clone();
    outside_source.reported.format.sample_rate = SampleRate::new(16_000).unwrap();
    let mut outside_target = target.source.clone();
    outside_target.frames.end = 300_000;
    let outside_pairs = measured_pairs(&outside_source, &outside_target, 0, 257);
    req.source = &outside_source;
    req.target = &outside_target;
    req.pairs = &outside_pairs;
    req.sync.budget.max_buffer_frames = 300_000;
    req.max_output_frames = 300_000;
    assert_eq!(refuse(&req, &source.pcm), OfflineClockError::Ratio);
    req.source = &source.source;
    req.target = &target.source;
    req.pairs = pairs;
    req.sync.budget.max_buffer_frames = 160_000;
    req.max_output_frames = 160_000;
    req.sync.budget.max_drift_ppm = 1;
    assert!(matches!(
        refuse(&req, &source.pcm),
        OfflineClockError::Gate(_)
    ));
    req.sync.on_degrade = SyncDegradationPolicy::DegradeWithExplicitConsent(
        DegradationConsent::new(vec![DegradationKind::RelationDowngrade], 3),
    );
    let degraded = derive_offline_clock(&req, &source.pcm).unwrap();
    assert!(
        degraded
            .degradations
            .contains(&DegradationKind::RelationDowngrade)
    );
}

#[test]
fn native_stage_requires_actual_layout_mask_and_keeps_legacy_unknown_raw() {
    let root = synvelis_test_support::test_tmp_dir().join("native-layout-evidence");
    fs::create_dir_all(&root).unwrap();
    let source = capture(
        &root.join("s"),
        0,
        format(44_100, 2),
        100,
        FRAMES,
        PcmPattern::Noise {
            seed: 7,
            amplitude: 0.5,
        },
        0,
    );
    let target = capture(
        &root.join("t"),
        1,
        format(48_000, 1),
        0,
        90_000,
        PcmPattern::Constant { value: 0.0 },
        120,
    );
    let receipt = inspect_native(&source.area).unwrap();
    assert_eq!(
        receipt.clock.input_speaker_mask,
        Some(ChannelLayout::Stereo.speaker_mask().bits())
    );
    let pairs = measured_pairs(&source.source, &target.source, 120, 257);
    let mut req = request(&source, &target, &pairs);
    assert!(derive_native_stages(&source.area, &target.area, &req).is_ok());
    let mut different = source.source.clone();
    different.reported.format.layout =
        ChannelLayout::custom(SpeakerMask::FRONT_CENTER.union(SpeakerMask::LOW_FREQUENCY)).unwrap();
    assert_eq!(
        different.reported.format.layout.channels(),
        source.source.reported.format.layout.channels()
    );
    req.source = &different;
    assert!(matches!(
        derive_native_stages(&source.area, &target.area, &req),
        Err(OfflineClockError::Identity)
    ));
    req.source = &source.source;
    let mut different_target = target.source.clone();
    different_target.reported.format.layout =
        ChannelLayout::custom(SpeakerMask::FRONT_LEFT).unwrap();
    req.target = &different_target;
    assert!(matches!(
        derive_native_stages(&source.area, &target.area, &req),
        Err(OfflineClockError::Identity)
    ));
    req.target = &target.source;
    // An actual older stage used the same manifest fields, apart from the
    // absent mask. Do not reinterpret its preserved raw bytes as a known
    // layout just because it has two channels.
    let mut old = source.area.manifest.clone();
    old.native_clock.as_mut().unwrap().input_speaker_mask = None;
    let json = serde_json::to_vec(&old).unwrap();
    assert!(!String::from_utf8_lossy(&json).contains("input_speaker_mask"));
    fs::write(source.area.session_dir.join("manifest.json"), json).unwrap();
    let old_area = StagingArea::open(&source.area.root, RecordingSessionId::new(2)).unwrap();
    let old_receipt = inspect_native(&old_area).unwrap();
    assert_eq!(old_receipt.clock.input_speaker_mask, None);
    assert_eq!(old_receipt.finalized, receipt.finalized);
    assert_eq!(old_receipt.status, NativeCaptureStatus::Complete);
    assert!(matches!(
        derive_native_stages(&old_area, &target.area, &req),
        Err(OfflineClockError::Identity)
    ));
    assert_eq!(fs::read(&source.path).unwrap(), source.original);
    assert_eq!(fs::read(&target.path).unwrap(), target.original);
    fs::remove_dir_all(root).unwrap();
}

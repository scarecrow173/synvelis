//! Real, fixed-activation L1 range qualification for #127. Direct endpoint
//! evidence is distinct from the product composition that consumes the certificate.

use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::common::tim03_l1::{
    FixtureProbe, SAMPLE_RATE, TEST_INSTRUMENT, descriptor_named, file_facts, ruviform_revision,
    stage_fixture_sibling,
};
use ruviform_audio_core::{PlanarBufferView, PlanarBufferViewMut, SampleRate};
use ruviform_media_core::{BeatPosition, MediaTime, MusicalTimeInfo, TimeBase, TransportStatus};
use ruviform_plugin_core::{
    EventList, FrameRingCallObservation, FrameRingCompletionObservation,
    FrameRingOutputObservation, HostInput, HostOutput, PluginArtifactIdentity, PluginDescriptor,
    PluginHostMode, PluginProvenance, ProcessConfig, ProcessResult, TransportInfo,
};
use ruviform_plugin_host::{
    PluginEndpoint, PluginHandle, PluginHost, ProcessOutcomeProvenance, ProcessOutcomeSubstitution,
};
use serde_json::json;
use synvelis_player::host::{CertifiedProcessRange, ProcessRangeObservation};

const LOOKAHEAD: u32 = 2;
const REVISION: u64 = 0;
const CLICK: f32 = 0.5;

#[derive(Clone, Copy)]
enum Signal {
    // Closed-form click on the last frame of each measured call.
    Instrument,
    // Exact dyadic and signed, unique in this sweep (125248 frames).
    // Swapping stereo, dropping a frame or replaying an adjacent frame fails.
    StereoIdentity,
}

fn stereo_marker(frame: u64) -> f32 {
    f32::from_bits(0x3e80_0000 + u32::try_from(frame).unwrap())
}

/// At 48 kHz and 2812.5 BPM one beat is exactly 1024 samples. A
/// position of (1024 - n + 1)/1024 beat therefore makes the ONLY click
/// land at n - 1. Both binary ABI beat grids represent this exactly.
fn end_marker(frames: u32) -> TransportInfo {
    let ticks = i64::from(1025 - frames);
    TransportInfo::new(
        TransportStatus::Playing,
        MediaTime::new(ticks, TimeBase::sample_rate(SAMPLE_RATE).unwrap()),
    )
    .with_musical(MusicalTimeInfo {
        position_ticks: ticks,
        bar_start_tick: 0,
        bpm_milli: 2_812_500,
        ppqn: 1024,
        sig_num: 4,
        sig_den: 4,
    })
    .with_exact_musical_position(BeatPosition::new(ticks, 1024).unwrap())
}

// Complete one submit before driving the next. This is a non-RT
// qualification, not a throughput benchmark. No rejected row is retried.
fn wait_for_child(host: &PluginHost, handle: PluginHandle, calls: u64) {
    let limit = Instant::now() + Duration::from_secs(5);
    loop {
        let c = host.audio_counters(handle).unwrap();
        assert_eq!(c.submitted_blocks, calls);
        assert_eq!(
            (
                c.dropped_submits,
                c.results_failed_observed,
                c.results_dropped
            ),
            (0, 0, 0)
        );
        if c.completed_blocks == calls {
            return;
        }
        assert!(
            c.completed_blocks < calls && Instant::now() < limit,
            "missing completion for physical call {calls}: {c:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn drive<const MAX: u32>(
    endpoint: &mut PluginEndpoint,
    frames: u32,
    transport: Option<TransportInfo>,
    cursor: u64,
    oracle: &[f32],
    signal: Signal,
) -> (FrameRingCallObservation, u64) {
    let latency = u64::from(LOOKAHEAD * MAX);
    let n = usize::try_from(frames).unwrap();
    let mut left_in = vec![0.0; n];
    let mut right_in = vec![0.0; n];
    if matches!(signal, Signal::StereoIdentity) {
        for (i, (l, r)) in left_in.iter_mut().zip(&mut right_in).enumerate() {
            *l = stereo_marker(cursor + i as u64);
            *r = -*l;
        }
    }
    let channels: [&[f32]; 2] = [&left_in, &right_in];
    let input = PlanarBufferView::new(&channels).unwrap();
    let (mut left, mut right) = (vec![f32::NAN; n], vec![f32::NAN; n]);
    let mut outputs: [&mut [f32]; 2] = [&mut left, &mut right];
    let mut output = PlanarBufferViewMut::new(&mut outputs).unwrap();
    let outcome = endpoint
        .process_with_provenance(
            &[HostInput(&input)],
            &mut [HostOutput(&mut output)],
            EventList::empty(frames),
            transport,
        )
        .unwrap();
    assert_eq!(outcome.result, ProcessResult::CONTINUE);
    let ring = endpoint
        .frame_ring_observation()
        .expect("missing ring observation");
    assert_eq!(
        (ring.production_input_start, ring.production_input_frames),
        (cursor, frames)
    );
    assert_eq!(ring.stream_cursor_after, cursor + u64::from(frames));
    assert_eq!(ring.fixed_latency_frames, latency);
    assert_eq!((ring.submit_drops_total, ring.invalidations_total), (0, 0));
    if cursor < latency {
        assert_eq!(
            outcome.provenance,
            ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup)
        );
        assert_eq!(ring.coverage.warmup_frames, frames);
        assert!(left.iter().chain(&right).all(|s| s.to_bits() == 0));
        return (ring, 0);
    }
    let start = cursor - latency;
    assert_eq!(
        outcome.provenance,
        ProcessOutcomeProvenance::Observed,
        "at frame {cursor}: {ring:?}"
    );
    assert_eq!(ring.output, FrameRingOutputObservation::Validated);
    assert_eq!(ring.completion, FrameRingCompletionObservation::Completed);
    assert_eq!(ring.coverage.validated_frames, frames);
    assert_eq!(
        (ring.output_source_start, ring.output_source_frames),
        (start, frames)
    );
    let first = usize::try_from(start).unwrap();
    let mut clicks = 0;
    for (i, (l, r)) in left.iter().zip(&right).enumerate() {
        let (want_l, want_r) = match signal {
            Signal::Instrument => (oracle[first + i], oracle[first + i]),
            Signal::StereoIdentity => (
                stereo_marker(start + i as u64),
                -stereo_marker(start + i as u64),
            ),
        };
        assert_eq!(
            (l.to_bits(), r.to_bits()),
            (want_l.to_bits(), want_r.to_bits()),
            "stereo PCM mismatch in source [{first}, {})",
            first + n
        );
        clicks += u64::from(matches!(signal, Signal::Instrument) && want_l != 0.0);
    }
    (ring, clicks)
}

/// Accepts only lengths observed on this exact instance, at this rate,
/// artifact and host placement. Never qualifies by declared max alone.
pub fn qualify(probe: &FixtureProbe, runner: &OsStr) -> CertifiedProcessRange {
    qualify_fixture::<128, 512, 256>(probe, runner, TEST_INSTRUMENT, Signal::Instrument)
}

/// All 51 physical lengths on the W100 processor, independently of the W256 certificate.
pub(super) fn qualify_w100(probe: &FixtureProbe, runner: &OsStr) -> CertifiedProcessRange {
    qualify_fixture::<50, 100, 100>(probe, runner, TEST_INSTRUMENT, Signal::Instrument)
}

pub(super) fn qualify_stateful(probe: &FixtureProbe, runner: &OsStr) -> CertifiedProcessRange {
    qualify_fixture::<128, 512, 256>(probe, runner, "test_stateful", Signal::StereoIdentity)
}

fn qualify_fixture<const MIN: u32, const MAX: u32, const CALLBACK: u32>(
    probe: &FixtureProbe,
    runner: &OsStr,
    fixture: &str,
    signal: Signal,
) -> CertifiedProcessRange {
    let runner = Path::new(runner);
    let config = ProcessConfig::new(SampleRate::new(SAMPLE_RATE).unwrap(), MIN, MAX).unwrap();
    stage_fixture_sibling(probe, runner);
    let descriptor = descriptor_named(probe, fixture);
    let trial = Trial {
        probe,
        runner,
        descriptor,
        signal,
    };
    CertifiedProcessRange::qualify(
        runner,
        descriptor,
        config,
        CALLBACK,
        REVISION,
        |ep, host, handle, identity| {
            Ok(measure::<MIN, MAX, CALLBACK>(
                &trial, ep, host, handle, identity,
            ))
        },
    )
    .expect("the real processor must qualify on the entire measured range")
}

struct Trial<'a> {
    probe: &'a FixtureProbe,
    runner: &'a Path,
    descriptor: PluginDescriptor,
    signal: Signal,
}

fn measure<const MIN: u32, const MAX: u32, const CALLBACK: u32>(
    fixture: &Trial<'_>,
    endpoint: &mut PluginEndpoint,
    host: &PluginHost,
    handle: PluginHandle,
    provenance: &PluginProvenance,
) -> Vec<ProcessRangeObservation> {
    assert_eq!(
        provenance.abi.value().map(String::as_str),
        Some(fixture.probe.format)
    );
    assert_eq!(
        provenance.host_mode.value(),
        Some(&PluginHostMode::OutOfProcess)
    );
    assert_eq!(
        provenance.artifact.value(),
        Some(&PluginArtifactIdentity::BinarySha256(
            fixture.probe.sha256.clone()
        ))
    );
    assert!(
        provenance
            .descriptor
            .value()
            .unwrap()
            .matches(&fixture.descriptor)
    );
    let latency = u64::from(LOOKAHEAD * MAX);
    assert_eq!(u64::from(endpoint.latency_frames()), latency);
    let schedule = [None, None]
        .into_iter()
        .chain((MIN..=MAX).map(Some))
        .chain([None, None]);
    let mut cursor = 0_u64;
    let mut next_output = 0_u64;
    let mut clicks = 0_u64;
    let mut generation = None;
    let mut observations = Vec::new();
    let mut lengths = Vec::new();
    let mut oracle = Vec::new();
    for (call, measured) in schedule.enumerate() {
        let frames = measured.unwrap_or(MAX);
        let end = cursor + u64::from(frames);
        if matches!(fixture.signal, Signal::Instrument) {
            oracle.resize(usize::try_from(end).unwrap(), 0.0);
            if measured.is_some() {
                *oracle.last_mut().unwrap() = CLICK;
            }
        }
        let (ring, seen) = drive::<MAX>(
            endpoint,
            frames,
            measured
                .filter(|_| matches!(fixture.signal, Signal::Instrument))
                .map(end_marker),
            cursor,
            &oracle,
            fixture.signal,
        );
        observations.push(ProcessRangeObservation::capture(endpoint).unwrap());
        let call = u64::try_from(call).unwrap();
        assert_eq!(ring.physical_block_index, call);
        assert_eq!(
            *generation.get_or_insert(ring.activation_generation),
            ring.activation_generation
        );
        wait_for_child(host, handle, call + 1);
        if measured.is_some() {
            lengths.push(ring.production_input_frames);
        }
        if cursor >= latency {
            assert_eq!(ring.output_source_start, next_output);
            next_output += u64::from(ring.output_source_frames);
            clicks += seen;
        }
        cursor = end;
    }
    assert_eq!(
        next_output,
        latency + (MIN..=MAX).map(u64::from).sum::<u64>()
    );
    if matches!(fixture.signal, Signal::Instrument) {
        assert_eq!(clicks, u64::from(MAX - MIN + 1));
    }
    println!(
        "tim03-certified-range {}",
        json!({
            "abi": fixture.probe.format, "fixture_sha256": fixture.probe.sha256, "runner_sha256": file_facts(fixture.runner).1,
            "descriptor": provenance.descriptor.value().unwrap().id, "adapter": provenance.adapter_revision.value(),
            "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "sdk": ruviform_revision(),
            "rate": SAMPLE_RATE, "callback": CALLBACK, "config": [MIN,MAX], "capability_revision": REVISION,
            "endpoint": "L1/bundled/frame-indexed-pcm-v1", "latency_frames": latency,
            "generation": generation, "physical_lengths_observed": lengths,
            "matched_stereo_last_sample_markers": matches!(fixture.signal,Signal::Instrument).then_some(clicks),
            "matched_stereo_identity_frames": matches!(fixture.signal,Signal::StereoIdentity).then_some(next_output), "verified_source_frames_including_warmup": next_output,
        })
    );
    observations
}

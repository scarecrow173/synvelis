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
    FrameRingOutputObservation, HostInput, HostOutput, PluginArtifactIdentity, PluginHostMode,
    PluginProvenance, ProcessConfig, ProcessResult, TransportInfo,
};
use ruviform_plugin_host::{
    EndpointAttachOptions, EndpointBounds, HostCommand, HostReply, OutOfProcessIsolation,
    OutOfProcessSpec, PluginEndpoint, PluginHandle, PluginHost, ProcessOutcomeProvenance,
    ProcessOutcomeSubstitution,
};
use serde_json::json;
use synvelis_player::host::{CertifiedProcessRange, ProcessRangeObservation};

const MIN: u32 = 128;
const MAX: u32 = 512;
const CALLBACK: u32 = 256;
const LOOKAHEAD: u32 = 2;
const LATENCY: u64 = (LOOKAHEAD * MAX) as u64;
const REVISION: u64 = 0;
const CLICK: f32 = 0.5;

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

fn run_command(host: &mut PluginHost, command: HostCommand) {
    let result = host.execute(command).unwrap();
    assert!(matches!(result, HostReply::Ok), "{result:?}");
}

fn start(
    probe: &FixtureProbe,
    runner: &Path,
    config: ProcessConfig,
) -> (PluginHost, PluginHandle, PluginProvenance, PluginEndpoint) {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    stage_fixture_sibling(probe, runner);
    let spec = OutOfProcessSpec::new(instrument, runner.as_os_str().to_owned());
    assert_eq!(spec.lookahead_blocks, LOOKAHEAD);
    assert!(spec.args.is_empty());
    assert_eq!(spec.isolation, OutOfProcessIsolation::Bundled);
    let mut host = PluginHost::new();
    host.register_out_of_process(spec).unwrap();
    let HostReply::Scanned(scanned) = host.execute(HostCommand::Scan).unwrap() else {
        panic!("scan missing");
    };
    assert!(
        scanned
            .iter()
            .any(|descriptor| descriptor.id == instrument.id)
    );
    let HostReply::Instantiated { handle } = host
        .execute(HostCommand::Instantiate {
            plugin_id: instrument.id.to_owned(),
        })
        .unwrap()
    else {
        panic!("instance missing");
    };
    run_command(&mut host, HostCommand::Initialize { handle });
    run_command(&mut host, HostCommand::Activate { handle, config });
    let HostReply::Provenance { provenance } = host
        .execute(HostCommand::QueryProvenance { handle })
        .unwrap()
    else {
        panic!("instance provenance missing");
    };
    assert_eq!(
        provenance.abi.value().map(String::as_str),
        Some(probe.format)
    );
    assert_eq!(
        provenance.host_mode.value(),
        Some(&PluginHostMode::OutOfProcess)
    );
    assert_eq!(
        provenance.artifact.value(),
        Some(&PluginArtifactIdentity::BinarySha256(probe.sha256.clone()))
    );
    assert!(provenance.descriptor.value().unwrap().matches(&instrument));
    assert!(!provenance.adapter_revision.value().unwrap().is_empty());
    run_command(&mut host, HostCommand::StartProcessing { handle });
    let endpoint = host
        .prepare_endpoint_with_options(
            handle,
            EndpointBounds {
                max_frames: MAX,
                channels: 2,
            },
            EndpointAttachOptions::frame_indexed_pcm_v1(),
        )
        .unwrap();
    assert_eq!(u64::from(endpoint.latency_frames()), LATENCY);
    endpoint
        .frame_ring_diagnostics_control()
        .unwrap()
        .set_enabled(true);
    (host, handle, *provenance, endpoint)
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

fn drive(
    endpoint: &mut PluginEndpoint,
    frames: u32,
    transport: Option<TransportInfo>,
    cursor: u64,
    oracle: &[f32],
) -> (FrameRingCallObservation, u64) {
    let n = usize::try_from(frames).unwrap();
    let silent = vec![0.0; n];
    let channels: [&[f32]; 2] = [&silent, &silent];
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
    assert_eq!(ring.fixed_latency_frames, LATENCY);
    assert_eq!((ring.submit_drops_total, ring.invalidations_total), (0, 0));
    if cursor < LATENCY {
        assert_eq!(
            outcome.provenance,
            ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup)
        );
        assert_eq!(ring.coverage.warmup_frames, frames);
        assert!(left.iter().chain(&right).all(|s| s.to_bits() == 0));
        return (ring, 0);
    }
    let start = cursor - LATENCY;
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
    for ((l, r), want) in left.iter().zip(&right).zip(&oracle[first..first + n]) {
        assert_eq!(
            (l.to_bits(), r.to_bits()),
            (want.to_bits(), want.to_bits()),
            "stereo PCM mismatch in source [{first}, {})",
            first + n
        );
        clicks += u64::from(*want != 0.0);
    }
    (ring, clicks)
}

/// Accepts only lengths observed on this exact instance, at this rate,
/// artifact and host placement. Never qualifies by declared max alone.
pub fn qualify(probe: &FixtureProbe, runner: &OsStr) -> CertifiedProcessRange {
    let runner = Path::new(runner);
    let config = ProcessConfig::new(SampleRate::new(SAMPLE_RATE).unwrap(), MIN, MAX).unwrap();
    let (mut host, handle, provenance, mut endpoint) = start(probe, runner, config);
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
        oracle.resize(usize::try_from(end).unwrap(), 0.0);
        if measured.is_some() {
            *oracle.last_mut().unwrap() = CLICK;
        }
        let (ring, seen) = drive(
            &mut endpoint,
            frames,
            measured.map(end_marker),
            cursor,
            &oracle,
        );
        observations.push(ProcessRangeObservation::capture(&endpoint).unwrap());
        let call = u64::try_from(call).unwrap();
        assert_eq!(ring.physical_block_index, call);
        assert_eq!(
            *generation.get_or_insert(ring.activation_generation),
            ring.activation_generation
        );
        wait_for_child(&host, handle, call + 1);
        if measured.is_some() {
            lengths.push(ring.production_input_frames);
        }
        if cursor >= LATENCY {
            assert_eq!(ring.output_source_start, next_output);
            next_output += u64::from(ring.output_source_frames);
            clicks += seen;
        }
        cursor = end;
    }
    assert_eq!(
        next_output,
        LATENCY + (MIN..=MAX).map(u64::from).sum::<u64>()
    );
    assert_eq!(clicks, u64::from(MAX - MIN + 1));
    let certificate = CertifiedProcessRange::from_observations(
        (&mut host, handle),
        runner,
        config,
        CALLBACK,
        REVISION,
        observations,
    )
    .expect("all physical lengths must be independently qualified");
    drop(endpoint);
    run_command(&mut host, HostCommand::StopProcessing { handle });
    run_command(&mut host, HostCommand::Deactivate { handle });
    run_command(&mut host, HostCommand::Destroy { handle });
    println!(
        "tim03-certified-range {}",
        json!({
            "abi": probe.format, "fixture_sha256": probe.sha256, "runner_sha256": file_facts(runner).1,
            "descriptor": provenance.descriptor.value().unwrap().id, "adapter": provenance.adapter_revision.value(),
            "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "sdk": ruviform_revision(),
            "rate": SAMPLE_RATE, "callback": CALLBACK, "config": [MIN,MAX], "capability_revision": REVISION,
            "endpoint": "L1/bundled/frame-indexed-pcm-v1", "latency_frames": LATENCY,
            "generation": generation, "physical_lengths_observed": lengths,
            "matched_stereo_last_sample_markers": clicks, "verified_source_frames_including_warmup": next_output,
        })
    );
    certificate
}

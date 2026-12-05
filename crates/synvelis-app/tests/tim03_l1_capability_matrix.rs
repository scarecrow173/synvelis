//! Real-ABI TIM-03 certification through production composition.

mod common;

use std::{env, fs};

use common::tim03_l1::*;
use common::tim03_l1_capability::{
    Artifacts, BACKEND, COMMAND, SEAM, digest, dispatched_parameters, emit, git_sha,
};
use ruviform_audio_core::SampleRate;
use ruviform_audio_test::clock::{JitterSpec, VirtualClockConfig};
use ruviform_audio_test::metadata::{
    CaseRequirement, CaseResult, EnvironmentKind, RunMetadata, RunParameters, VerificationLevel,
};
use ruviform_audio_test::midi::{MidiCue, MidiScenario};
use ruviform_audio_test::oracle::{
    PcmCompare, midi_expected_playthrough, pcm_assert_eq, pcm_reference_block,
};
use ruviform_audio_test::pcm::{PcmFixture, PcmPattern};
use ruviform_media_core::{
    DeliveryPolicy, InBlockTransportSupport, MediaTime, MidiChannel, MidiEvent, MidiGroup,
    MidiKind, NoteKey, ScheduleBudget,
};
use ruviform_plugin_core::{EventKind, ParamFlags, PluginDescriptor};
use ruviform_plugin_host::OutOfProcessSpec;
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use synvelis_app::composition::compose_routing_engine_with_out_of_process_and_boundaries;
use synvelis_app::engine::{
    MidiClipDelivery, TransportApplicationCommand, TransportApplicationReport,
};
use synvelis_app::{ProductOutOfProcessPlugin, SessionRoutingEngine, SynvelisApp};
use synvelis_player::{
    BoundaryDeclaration, CapabilityAbi, CapabilityCell, CapabilityCoverage, CapabilityMatrix,
    CapabilityMeasurement, CapabilityScope, MeasurementProvenance, TimingPrecision,
    UnsupportedBoundary,
};
use synvelis_project::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange, ClipExtent,
    ClipPlacement, ClipPlayback, ConflictPolicy, ControlOwner, Interpolation, MidiDivision,
    MidiTick, MusicalDuration, MusicalTick, ParamMapping, ParameterRole, ParameterTargetId,
    PlaybackMapping, ProcessorId, ProjectController, ProjectOp, SourceFrame, SourceRange,
    TargetCapability, TimeAnchor, ValueKind,
};

const OFFSET: u32 = 100;
const WINDOW: u32 = 256;
const NORMALIZED: f64 = 0.25;
const LOOKAHEAD_BLOCKS: usize = 2;
const ORACLE: &str = "synvelis.rf630.gain-step/v1";
const LAW: &str = "stereo signed PCM at unity before the event; multiply by 2*n from the event frame inclusive; compare the entire 256-frame window after two L1 lookahead blocks";

fn event_beat() -> BeatPoint {
    // 120 BPM at 48 kHz gives 24,000 frames per beat.
    BeatPoint::new(i64::from(OFFSET), 24_000).unwrap()
}

fn add_automation(controller: &mut ProjectController, processor: ProcessorId) -> ParameterTargetId {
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
                flags_bits: ParamFlags::AUTOMATABLE.bits(),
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
    let lane = controller
        .live()
        .control
        .lanes
        .values()
        .find(|lane| lane.target == target)
        .unwrap()
        .id;
    apply(
        controller,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: BeatRange::try_new(BeatPoint::ZERO, BeatPoint::new(2, 1).unwrap()).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: event_beat(),
                    value: NORMALIZED,
                }],
            },
            policy: ConflictPolicy::Replace,
        },
    );
    target
}

// ---------- RF#628 fixed-oracle integration ----------
//
// RF#628 (`ruviform-audio-test`) supplies the deterministic input
// provenance (`PcmFixture`/`PcmScenario` spec data), the independent
// reference PCM generator (`pcm_reference_block`), the comparison
// primitives (`pcm_assert_eq`/`PcmCompare`), the fixed MIDI input
// representation (`MidiScenario`/`MidiCue`) with its independent
// playthrough oracle, and the Case Schema v1 `RunMetadata` record.
// It does **not** define the RF#630 gain-step law or the production
// note-on onset law — those remain Synvelis-owned oracles built on
// top of the RF#628 primitives, and the rows say so explicitly.

/// RF#628 constant-input fixture specs matching the imported stereo
/// media: left `+INPUT`, right `-INPUT` after 16-bit normalization.
/// `PcmPattern::Constant` is channel-identical, so each channel gets
/// its own mono fixture spec; the pair is the input provenance.
fn rf628_input_fixtures() -> (PcmFixture, PcmFixture) {
    let rate = SampleRate::new(SAMPLE_RATE).unwrap();
    let fixture = |value| {
        PcmFixture::new(rate, 1, PcmPattern::Constant { value }).expect("valid constant fixture")
    };
    (fixture(INPUT), fixture(-INPUT))
}

fn pcm_fixture_json(fixture: &PcmFixture, channel: &str) -> Value {
    json!({
        "channel": channel,
        "spec": "ruviform_audio_test::pcm::PcmFixture",
        "pattern": format!("{:?}", fixture.pattern),
        "channels": fixture.channels,
        "sample_rate": fixture.sample_rate.get(),
    })
}

/// Converts one deterministic RF#628 fixture sample to the signed PCM16
/// media input. The harness fixtures are constants strictly inside the
/// PCM16 range after scaling, so the conversion is exact for them.
#[expect(
    clippy::cast_possible_truncation,
    reason = "range is validated immediately before the narrowing conversion"
)]
fn rf628_pcm16_sample(sample: f32) -> i16 {
    assert!(
        sample.is_finite() && (-1.0..1.0).contains(&sample),
        "RF628 constant input must fit signed PCM16: {sample}"
    );
    (sample * 32_768.0).round() as i16
}

/// Signed PCM16 stereo input materialized from the two RF#628 fixture
/// specs. This is the byte input imported into the production media path.
fn rf628_input_s16() -> [i16; 2] {
    let (left_fixture, right_fixture) = rf628_input_fixtures();
    [
        rf628_pcm16_sample(left_fixture.sample_at(0, 0)),
        rf628_pcm16_sample(right_fixture.sample_at(0, 0)),
    ]
}

/// Case Schema v1 run metadata for one measured row. The virtual
/// clock config is the zero-drift/zero-jitter deterministic identity
/// at the harness sample rate: these lanes do not drive a virtual
/// clock, so the reproducibility key is the fixed input itself.
fn rf628_run_metadata(case_id: &str, oracle: &str) -> RunMetadata {
    RunMetadata::for_environment(
        case_id,
        CaseRequirement::Required,
        VerificationLevel::OsL1,
        EnvironmentKind::RealAbiTestPlugin,
        oracle,
        RunParameters {
            seed: 0,
            fixture_version: 1,
            clock_config: VirtualClockConfig {
                sample_rate: SAMPLE_RATE,
                epoch: 0,
                offset_ticks: 0,
                drift_ppm: 0,
                jitter: JitterSpec::DISABLED,
            },
        },
        "scarecrow173/synvelis",
        git_sha(&["rev-parse", "HEAD"]),
    )
    .with_platform(env::consts::OS, env::consts::ARCH)
}

fn run_metadata_json(metadata: &RunMetadata) -> Value {
    serde_json::to_value(metadata).expect("RunMetadata serializes to JSON")
}

/// The RF#630 gain-step expectation for one channel: the RF#628
/// independent reference of the constant input, multiplied by the
/// Synvelis-owned step law (unity before the event frame, `2*n` from
/// the event frame inclusive). RF#628 generates the reference samples;
/// it does not know the gain-step law.
fn rf630_expected_channel(fixture: &PcmFixture) -> Vec<f32> {
    let reference = pcm_reference_block(fixture, 0, u32::try_from(BLOCK_FRAMES).unwrap(), 0);
    reference
        .iter()
        .enumerate()
        .map(|(frame, &sample)| {
            let gain = if frame < OFFSET as usize { 1.0 } else { 0.5 };
            sample * gain
        })
        .collect()
}

fn pcm_oracle(pcm: &[[f32; BLOCK_FRAMES]; 2]) -> Value {
    let (left_fixture, right_fixture) = rf628_input_fixtures();
    let expected = [
        rf630_expected_channel(&left_fixture),
        rf630_expected_channel(&right_fixture),
    ];
    for channel in pcm {
        assert!(
            channel.iter().all(|sample| sample.is_finite()),
            "non-finite output sample"
        );
    }
    let mut max_abs_diff = 0.0_f32;
    for (channel, (got, want)) in pcm.iter().zip(&expected).enumerate() {
        match pcm_assert_eq(got, want, PcmCompare::AbsEpsilon(TOLERANCE)) {
            Ok(diff) => max_abs_diff = max_abs_diff.max(diff),
            Err(reason) => panic!("channel {channel} failed RF628 pcm comparison: {reason}"),
        }
    }
    json!({
        "compared_frames_per_channel": BLOCK_FRAMES,
        "observed_stereo_transition": [pcm[0][OFFSET as usize - 1], pcm[0][OFFSET as usize],
                                       pcm[1][OFFSET as usize - 1], pcm[1][OFFSET as usize]],
        "pcm_sha256": digest(&json!(pcm.iter().map(|c| c.iter().map(|s| s.to_bits()).collect::<Vec<_>>()).collect::<Vec<_>>())),
        "expected_sha256": digest(&json!(expected.iter().map(|c| c.iter().map(|s| s.to_bits()).collect::<Vec<_>>()).collect::<Vec<_>>())),
        "max_abs_diff": max_abs_diff,
        "tolerance": TOLERANCE,
        "rf628_comparison": "ruviform_audio_test::oracle::pcm_assert_eq(PcmCompare::AbsEpsilon)",
        "rf628_reference": "ruviform_audio_test::oracle::pcm_reference_block",
    })
}

fn observe(probe: &FixtureProbe, artifacts: &Artifacts, declaration: BoundaryDeclaration) -> Value {
    let expected_claim = declaration.precision;
    let root = scratch(&format!("{}-capability-matrix", probe.format));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "tim03-l1-capability-matrix".into(),
    ));
    let controller = app.workspace_mut().session_mut().controller_mut();
    let (_, strip, lane) = add_track_strip(controller);
    let processor = insert_gain_processor(controller, strip, probe.gain.id);
    let target = add_automation(controller, processor);
    let imported = import_stereo_frames(controller, &root, SOURCE_FRAMES, rf628_input_s16());
    add_clip(
        controller,
        lane,
        imported.commit.source_id,
        0,
        FIRST_CLIP_END,
        0,
    );
    let engine = compose_routing_engine_with_out_of_process_and_boundaries(
        &mut app,
        session_config(root.join("media")),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(probe.gain, artifacts.runner.clone()),
            params: vec![gain_param()],
        }],
        vec![(processor, declaration)],
    )
    .expect("register production L1 gain route");
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName {
                name: "tim03-l1-capability-matrix".into(),
            },
            session.revision(),
        )
        .unwrap();
    let (generation, activation) = activate_generation_paced(&engine, "capability activation");
    let surface = engine.control_report().expect("attached control report");
    assert_eq!(surface.generation, generation);
    assert_eq!(surface.controlled_processors, [processor]);
    assert_eq!(surface.bound_targets, 1);

    let report = engine
        .control_apply_transport(
            app.workspace().session().project(),
            processor,
            &[
                TransportApplicationCommand::Seek(BeatPoint::ZERO),
                TransportApplicationCommand::Play,
            ],
            Some(event_beat()),
        )
        .expect("stage production transport and gain automation");
    let tick = report.automation.as_ref().expect("automation tick");
    assert_eq!(
        (tick.evaluated, tick.events, tick.dispatch_errors),
        (1, 1, 0)
    );
    assert!(!tick.gated && !tick.stale);
    assert_eq!(report.window_frames, WINDOW);
    assert_eq!(report.generation, generation);
    assert_eq!(report.plan.policy, DeliveryPolicy::Exact);
    assert_eq!(report.plan.degradations, []);
    assert_eq!(report.call_start.frame(), activation.frames);
    assert_eq!(report.frame_base, frame_base());

    let wiring = observed_wiring(&engine, &report, expected_claim);
    let (pcm, dispatch) = observed_output(&engine, &report, target);
    json!({"wiring": wiring, "pcm": pcm, "dispatch": dispatch})
}

fn observed_output(
    engine: &SessionRoutingEngine,
    report: &TransportApplicationReport,
    target: ParameterTargetId,
) -> (Value, Value) {
    let played = run_paced(engine, 1 + LOOKAHEAD_BLOCKS);
    let cycles = engine.control_drain_observations();
    let snapshots = dispatched_parameters(&cycles);
    let event = snapshots.first().expect("one dispatched parameter");
    // The control ledger re-publishes the same revision in later snapshots.
    assert!(
        snapshots.iter().all(|snapshot| snapshot == event),
        "{snapshots:?}"
    );
    assert_eq!(
        (
            event.target,
            event.call_start,
            event.frame_offset,
            event.project_frame,
            event.value
        ),
        (
            target,
            report.call_start.frame(),
            OFFSET,
            i64::from(OFFSET),
            Some(NORMALIZED)
        )
    );
    let start = LOOKAHEAD_BLOCKS * BLOCK_FRAMES;
    let pcm = std::array::from_fn(|channel| played.pcm[channel][start..].try_into().unwrap());
    let dispatch = json!({
        "call_start": event.call_start, "frame_offset": event.frame_offset,
        "project_frame": event.project_frame, "normalized_value": event.value,
        "ledger_revision": event.ledger_revision, "snapshots": snapshots.len(),
        "stage": "Dispatched", "unexpected": 0,
    });
    (pcm_oracle(&pcm), dispatch)
}

fn observed_wiring(
    engine: &SessionRoutingEngine,
    report: &TransportApplicationReport,
    expected_claim: TimingPrecision,
) -> Value {
    engine
        .with_control_dispatch(|dispatch| {
            let session = dispatch
                .boundary_session(report.processor)
                .expect("connected boundary session");
            let capability = session.capability();
            let contract = capability.contract();
            let pin = session.provenance();
            assert_eq!(capability.precision(), expected_claim);
            assert_eq!(contract.in_block, InBlockTransportSupport::Unknown);
            assert_eq!(contract.max_frames, WINDOW);
            assert_eq!(pin.graph_generation(), report.generation);
            let plan = dispatch
                .last_plan(report.processor)
                .expect("published parameter plan");
            let [event] = &plan.events[..] else {
                panic!("expected one planned parameter event")
            };
            let EventKind::ParamValue(param) = event.payload else {
                panic!("expected parameter event")
            };
            assert_eq!(param.param_id.0, 0);
            assert_eq!(param.value.get().to_bits(), NORMALIZED.to_bits());
            assert_eq!(event.position.value(), i64::from(OFFSET));
            json!({
                "attached_claim": format!("{:?}", capability.precision()),
                "connect_generation": report.generation,
                "contract": {"min_frames": contract.min_frames, "max_frames": contract.max_frames},
                "runtime_pin": format!("{pin:?}"),
                "boundary_policy": format!("{:?}", report.plan.policy),
                "delivery_shape_not_certification": format!("{:?}", report.plan.precision),
                "parameter_plan_generation": plan.generation.get(),
                "parameter_plan_event_count": plan.events.len(),
                "parameter_id": param.param_id.0,
                "dispatch_errors": report.automation.as_ref().unwrap().dispatch_errors,
            })
        })
        .expect("active dispatch surface")
}

fn descriptor_json(descriptor: PluginDescriptor) -> Value {
    json!({"id": descriptor.id, "name": descriptor.name, "version": descriptor.version,
           "vendor": descriptor.vendor})
}

// ---------- instrument-timing: production MIDI clip note lifecycle ----------
//
// One fixed note-on/note-off pair derived from an RF#628
// `MidiScenario`/`MidiCue` travels the production clip pipeline
// (`plan_midi_clips` → `compile_midi_comp` → `compile_midi_events` →
// `stage_midi_delivery`) into the real L1 `test_instrument` through
// `compose_routing_engine_with_out_of_process_and_boundaries`. The test
// never injects into the endpoint and never supplies a caller-built
// `TransportInfo`; the only musical input is the project-owned tempo
// map and the staged clip events. The measured oracle is the
// deterministic fixture voice law anchored at RF#628-independent
// delivery frames. The 960-tick note length is unchanged; the measured
// window extends beyond the note-off and the fixed release tail.

/// RF#628 cue frame — the fixed note-on position relative to the
/// play-from anchor, in frame-base ticks (one tick = one 48 kHz frame).
const CUE_FRAME: i64 = 100;
/// Note-on key (middle C).
const NOTE_KEY: u8 = 60;
/// Project default PPQN and MIDI source division — identical so the
/// comp mapping is the exact 1:1 natural mapping the compiler requires.
const NOTE_PPQN: u32 = 960;
/// Musical tick the clip starts at (and the transport seeks to).
/// Large enough that activation-time playback can never reach the
/// note even if transport is already playing: paced activation runs
/// at most 16 blocks (~4096 frames) while the note sounds at frame
/// 9700.
const CLIP_START_TICK: i64 = 384;
/// Clip length in project/source ticks (division == PPQN → 1:1).
const CLIP_LEN_TICKS: i64 = 1920;
/// Note length in source-native ticks. The note length stays 24,000
/// frames; release coverage comes from extending the measured window,
/// never from shortening the note.
const NOTE_LEN_TICKS: i64 = 960;
/// Fixture release length in output frames (50 ms at 48 kHz).
const RELEASE_FRAMES: usize = 2_400;
/// Post-command blocks captured for the note lifecycle measurement.
/// 106 blocks are 27,136 output frames. After the two-block lookahead
/// they cover 26,624 input frames, through input frame 26,623; the
/// note-off lands at input frame 24,100 and the release completes at
/// input frame 26,500, leaving 124 input frames of exact silence in
/// the measured window.
const INSTRUMENT_RUN_BLOCKS: usize = 106;
/// Oracle id for the note-on onset law — a Synvelis-owned integration
/// oracle over RF#628 fixed inputs, not an upstream RF#628 law.
const NOTE_ON_ORACLE: &str = "synvelis.tim03.note-on-onset/v1";
/// Oracle id for the release law — same rank as the onset law and
/// owned by Synvelis; rf#1127 supplies the upstream output-loss
/// contract context, not this production-pipeline expectation.
const NOTE_OFF_RELEASE_ORACLE: &str = "synvelis.tim03.note-off-release/v1";

/// 120 BPM at 48 kHz: one quarter is 24,000 frames, so one tick of a
/// 960-division source spans exactly 25 frames.
fn frames_per_tick() -> i64 {
    24_000 / i64::from(NOTE_PPQN)
}

fn note_off_cue_frame() -> i64 {
    CUE_FRAME + NOTE_LEN_TICKS * frames_per_tick()
}

fn lookahead_frames() -> usize {
    LOOKAHEAD_BLOCKS * BLOCK_FRAMES
}

fn instrument_run_frames() -> usize {
    INSTRUMENT_RUN_BLOCKS * BLOCK_FRAMES
}

fn instrument_input_frames() -> usize {
    instrument_run_frames() - lookahead_frames()
}

fn release_complete_cue_frame() -> i64 {
    note_off_cue_frame() + i64::try_from(RELEASE_FRAMES).unwrap()
}

/// The RF#628 fixed note lifecycle scenario: one full-velocity
/// note-on cue and its matching note-off cue in the frame base,
/// compiled and cross-checked through the RF#628-independent
/// playthrough oracle.
fn rf628_note_lifecycle_scenario() -> (MidiScenario, MidiCue, MidiCue, i64, i64) {
    let base = frame_base();
    let key = NoteKey::new(NOTE_KEY).unwrap();
    let on_cue = MidiCue {
        position: MediaTime::new(CUE_FRAME, base),
        source_sequence: 0,
        event: MidiEvent {
            group: MidiGroup::ZERO,
            channel: MidiChannel::new(0).unwrap(),
            kind: MidiKind::NoteOn {
                key,
                velocity: u32::MAX,
            },
        },
    };
    let off_cue = MidiCue {
        position: MediaTime::new(note_off_cue_frame(), base),
        source_sequence: 1,
        event: MidiEvent {
            group: MidiGroup::ZERO,
            channel: MidiChannel::new(0).unwrap(),
            kind: MidiKind::NoteOff { key, velocity: 0 },
        },
    };
    let scenario = MidiScenario::new(base, vec![on_cue, off_cue]);
    scenario
        .compile()
        .expect("RF628 cue positions must compile in the frame base");
    let expected = midi_expected_playthrough(
        base,
        &[on_cue, off_cue],
        u64::try_from(instrument_input_frames()).unwrap(),
    );
    assert_eq!(
        expected.len(),
        2,
        "RF628 oracle must expect exactly the note-on and note-off cues"
    );
    assert_eq!(expected[0].frame.frame(), u64::try_from(CUE_FRAME).unwrap());
    assert_eq!(
        expected[1].frame.frame(),
        u64::try_from(note_off_cue_frame()).unwrap()
    );
    (scenario, on_cue, off_cue, CUE_FRAME, note_off_cue_frame())
}

/// Adds the MIDI source/note/clip derived from the RF#628 cues and
/// returns the compiled note-on/note-off engine frames for evidence
/// cross-checks.
fn add_rf628_note_clip(
    controller: &mut ProjectController,
    lane: synvelis_project::LaneId,
    cue_onset_frame: i64,
    cue_note_off_frame: i64,
) -> (i64, i64, Value) {
    let frames_per_tick = frames_per_tick();
    assert_eq!(
        cue_onset_frame % frames_per_tick,
        0,
        "note-on cue frame must map exactly onto source ticks"
    );
    assert_eq!(
        cue_note_off_frame % frames_per_tick,
        0,
        "note-off cue frame must map exactly onto source ticks"
    );
    assert_eq!(
        cue_note_off_frame - cue_onset_frame,
        NOTE_LEN_TICKS * frames_per_tick,
        "the RF628 cue pair must span exactly the fixed note length"
    );
    let source_tick = cue_onset_frame / frames_per_tick;
    apply(
        controller,
        ProjectOp::AddMidiSource {
            division: MidiDivision::ppqn(NOTE_PPQN).unwrap(),
        },
    );
    let source = *controller.live().midi_sources.keys().next_back().unwrap();
    apply(
        controller,
        ProjectOp::AddMidiNote {
            source_id: source,
            key: NOTE_KEY,
            velocity: 127,
            start: MidiTick::new(source_tick).unwrap(),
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
    let note_project_tick = CLIP_START_TICK + source_tick;
    let note_media_frame = note_project_tick * frames_per_tick;
    let note_off_project_tick = note_project_tick + NOTE_LEN_TICKS;
    let note_off_media_frame = note_off_project_tick * frames_per_tick;
    let derivation = json!({
        "cue_frame": cue_onset_frame,
        "note_off_cue_frame": cue_note_off_frame,
        "release_complete_cue_frame": release_complete_cue_frame(),
        "tempo_bpm": 120,
        "project_ppqn": NOTE_PPQN,
        "source_division": NOTE_PPQN,
        "frames_per_tick": frames_per_tick,
        "source_tick": source_tick,
        "clip_start_project_tick": CLIP_START_TICK,
        "note_project_tick": note_project_tick,
        "note_media_frame": note_media_frame,
        "note_off_project_tick": note_off_project_tick,
        "note_off_media_frame": note_off_media_frame,
        "seek_project_tick": CLIP_START_TICK,
        "seek_media_frame": CLIP_START_TICK * frames_per_tick,
        "note_len_ticks": NOTE_LEN_TICKS,
        "note_len_frames": NOTE_LEN_TICKS * frames_per_tick,
        "release_frames": RELEASE_FRAMES,
        "measured_input_frames": instrument_input_frames(),
        "note_off_release": {
            "verdict": "Measured",
            "typed_boundary": "production-midi-clip-pipeline",
            "rf1127_in_pinned_revision": true,
            "reason": "the 960-tick note is unchanged and the measured window is extended past note-off plus the fixed 2400-frame release tail",
        },
    });
    (note_media_frame, note_off_media_frame, derivation)
}

struct InstrumentRun {
    provenance: MeasurementProvenance,
    oracle: Value,
    wiring: Value,
}

struct InstrumentFixture {
    app: SynvelisApp,
    engine: SessionRoutingEngine,
    processor: ProcessorId,
    note_media_frame: i64,
    note_off_media_frame: i64,
    derivation: Value,
}

/// Builds the instrument project (track/strip/lane, chain-head real
/// L1 `test_instrument`, the RF#628-derived MIDI source/note/clip) and
/// composes the production routing engine for it.
fn instrument_fixture(
    probe: &FixtureProbe,
    artifacts: &Artifacts,
    cue_onset_frame: i64,
    cue_note_off_frame: i64,
) -> InstrumentFixture {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let root = scratch(&format!("{}-capability-matrix-instrument", probe.format));
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "tim03-l1-capability-matrix-instrument".into(),
    ));
    let (processor, note_media_frame, note_off_media_frame, derivation) = {
        let controller = app.workspace_mut().session_mut().controller_mut();
        let (_, strip, lane) = add_track_strip(controller);
        let processor = insert_processor(controller, strip, TEST_INSTRUMENT, instrument.id);
        let (note_media_frame, note_off_media_frame, derivation) =
            add_rf628_note_clip(controller, lane, cue_onset_frame, cue_note_off_frame);
        (
            processor,
            note_media_frame,
            note_off_media_frame,
            derivation,
        )
    };
    let engine = compose_routing_engine_with_out_of_process_and_boundaries(
        &mut app,
        session_config(root.join("media")),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(instrument, artifacts.runner.clone()),
            params: Vec::new(),
        }],
        vec![(processor, instrument_boundary_declaration())],
    )
    .expect("production instrument route registration");
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName {
                name: "tim03-l1-capability-matrix-instrument".into(),
            },
            session.revision(),
        )
        .unwrap();
    InstrumentFixture {
        app,
        engine,
        processor,
        note_media_frame,
        note_off_media_frame,
        derivation,
    }
}

/// MIDI clip compile/staging evidence: the production pipeline must
/// accept the clip and stage its events onto the chain-head
/// instrument node before any transport runs. Returns the wiring
/// evidence JSON for the row.
fn staged_clip_wiring(
    engine: &SessionRoutingEngine,
    processor: ProcessorId,
    note_media_frame: i64,
    note_off_media_frame: i64,
    generation: u64,
) -> Value {
    let clip_evidence = engine.midi_clip_evidence();
    assert_eq!(clip_evidence.len(), 1, "exactly one MIDI clip is planned");
    let clip = &clip_evidence[0];
    assert_eq!(clip.error, None, "clip compile must succeed");
    assert!(
        matches!(clip.delivery, MidiClipDelivery::Staged(id) if id == processor),
        "clip must stage on the instrument node: {:?}",
        clip.delivery
    );
    let note_on_frame = clip
        .events
        .iter()
        .filter(|(_, event)| matches!(event.kind, MidiKind::NoteOn { .. }))
        .map(|(frame, _)| *frame)
        .collect::<Vec<_>>();
    let note_off_frame = clip
        .events
        .iter()
        .filter(|(_, event)| matches!(event.kind, MidiKind::NoteOff { .. }))
        .map(|(frame, _)| *frame)
        .collect::<Vec<_>>();
    assert_eq!(
        note_on_frame,
        vec![note_media_frame],
        "compiled note-on frame differs from the independent derivation"
    );
    assert_eq!(
        note_off_frame,
        vec![note_off_media_frame],
        "compiled note-off frame differs from the independent derivation"
    );
    json!({
        "seam": SEAM,
        "pipeline": "plan_midi_clips -> compile_midi_comp -> compile_midi_events -> stage_midi_delivery",
        "generation": generation,
        "direct_endpoint_injection": false,
        "caller_supplied_transport_info": false,
        "clip_delivery": format!("{:?}", clip.delivery),
        "compiled_event_frames": clip.events.iter().map(|(frame, _)| *frame).collect::<Vec<_>>(),
        "compiled_event_kinds": clip.events.iter().map(|(_, event)| format!("{:?}", event.kind)).collect::<Vec<_>>(),
        "compiled_note_on_frame": note_on_frame,
        "compiled_note_off_frame": note_off_frame,
        "staged_note_event_count": note_on_frame.len() + note_off_frame.len(),
    })
}

/// `2^(n/12)` for `n = 0..=11` — the deterministic fixture frequency
/// coefficient table. The production compile is not involved in this
/// oracle; the law is the published deterministic `test_instrument`
/// voice contract at the pinned ruviform revision.
const SEMITONE: [f64; 12] = [
    1.0,
    1.059_463_094_359_295_3,
    1.122_462_048_309_373,
    1.189_207_115_002_721,
    1.259_921_049_894_873_2,
    1.334_839_854_170_034_4,
    std::f64::consts::SQRT_2,
    1.498_307_076_876_792,
    1.587_401_051_015_199_7,
    1.681_792_830_507_429,
    1.781_797_436_280_678_5,
    1.887_748_625_363_387,
];

fn instrument_frequency_hz(key: u8) -> f64 {
    let offset = i32::from(key) - 69;
    let semitone = SEMITONE[offset.rem_euclid(12) as usize];
    440.0 * semitone * 2f64.powi(offset.div_euclid(12))
}

fn instrument_phase_increment(freq_hz: f64, sample_rate: u32) -> u64 {
    let rate = f64::from(sample_rate);
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let inc = (freq_hz * 4_294_967_296.0 / rate) as u64;
    inc
}

fn release_envelope(release_frame: usize) -> f32 {
    assert!(release_frame < RELEASE_FRAMES);
    #[expect(clippy::cast_precision_loss)]
    let (left, total) = (
        (RELEASE_FRAMES - release_frame) as f32,
        RELEASE_FRAMES as f32,
    );
    (left / total).clamp(0.0, 1.0)
}

fn div_round_nearest_even(numerator: i128, denominator: i128) -> i128 {
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    let twice = remainder * 2;
    if twice > denominator || (twice == denominator && quotient % 2 != 0) {
        quotient + 1
    } else {
        quotient
    }
}

/// Independently derives the fixture transport-click positions for the
/// fixed seek/tempo geometry. Production supplies block-start musical
/// snapshots by converting the exact media position to project ticks
/// with nearest-even rounding. The upstream fixture then emits `0.5 *
/// volume` once at every 960-tick quarter boundary representable inside
/// that block. The fixed window contains exactly one click: input frame
/// 14,411, output frame 14,923.
fn production_transport_clicks() -> Vec<(usize, usize, i64, i64, u32)> {
    let mut clicks = Vec::new();
    let ppqn = i128::from(NOTE_PPQN);
    let tempo_numerator = i128::from(SAMPLE_RATE) * 60_000;
    let tempo_denominator = 120_000 * ppqn;
    for block_start in (0..instrument_input_frames()).step_by(BLOCK_FRAMES) {
        let exact_tick_numerator =
            i128::from(CLIP_START_TICK) * 24_000 + i128::try_from(block_start).unwrap() * ppqn;
        let position_ticks = div_round_nearest_even(exact_tick_numerator, 24_000);
        let mut boundary = position_ticks.div_euclid(ppqn) * ppqn;
        if position_ticks.rem_euclid(ppqn) != 0 {
            boundary += ppqn;
        }
        let delta = boundary - position_ticks;
        let offset = (delta * tempo_numerator + tempo_denominator - 1) / tempo_denominator;
        if (0..i128::try_from(BLOCK_FRAMES).unwrap()).contains(&offset) {
            let offset = u32::try_from(offset).unwrap();
            let input_frame = block_start + usize::try_from(offset).unwrap();
            let output_frame = input_frame + lookahead_frames();
            clicks.push((
                input_frame,
                output_frame,
                i64::try_from(position_ticks).unwrap(),
                i64::try_from(boundary).unwrap(),
                offset,
            ));
        }
    }
    clicks
}

/// Generates the independent expected voice PCM for the fixed input.
/// Frame 0 of the voice is the note-on output frame; phase advances
/// once per rendered frame; the release envelope at note-off + k is
/// `(2400 - k) / 2400`; note-off + 2400 is inactive exact silence.
/// Velocity, CC7 volume, gain and tremolo depth are their deterministic
/// fixture defaults for this input, so their factors are exactly one.
/// The additive project-owned transport click is included through the
/// upstream fixture click law; no caller-built `TransportInfo` is used.
fn expected_instrument_pcm(frames: usize, onset: usize, note_off: usize) -> Vec<f32> {
    let mut expected = vec![0.0_f32; frames];
    let mut phase = 0_u64;
    let phase_inc = instrument_phase_increment(instrument_frequency_hz(NOTE_KEY), SAMPLE_RATE);
    let release_complete = note_off + RELEASE_FRAMES;
    let voice_end = release_complete.min(frames);
    for (frame, sample) in expected.iter_mut().enumerate().take(voice_end).skip(onset) {
        let envelope = if frame < note_off {
            1.0
        } else {
            release_envelope(frame - note_off)
        };
        #[expect(clippy::cast_precision_loss)]
        let x = (((phase >> 8) & 0xFF_FFFF) as f32) * (1.0 / 16_777_216.0);
        let tri = if x < 0.5 {
            4.0 * x - 1.0
        } else {
            3.0 - 4.0 * x
        };
        *sample = tri * envelope;
        phase = phase.wrapping_add(phase_inc);
    }
    for (_, output_frame, _, _, _) in production_transport_clicks() {
        if output_frame < frames {
            expected[output_frame] += 0.5;
        }
    }
    expected
}

struct LifecycleCheck {
    measured_onset: usize,
    sustained: usize,
    max_abs_diff: f32,
}

/// Compares the complete measured stereo window against independently
/// generated PCM. Every assertion is part of the oracle — a mismatch
/// panics, it never records a Pass.
fn compare_lifecycle_pcm(
    left: &[f32],
    right: &[f32],
    expected: &[f32],
    onset: usize,
    release_complete: usize,
) -> LifecycleCheck {
    for (index, (l, r)) in left.iter().zip(right).enumerate() {
        assert_eq!(
            l.to_bits(),
            r.to_bits(),
            "stereo output diverged at frame {index}"
        );
    }
    if let Some((index, (got, want))) = left
        .iter()
        .zip(expected)
        .enumerate()
        .find(|(_, (got, want))| got.to_bits() != want.to_bits())
    {
        panic!(
            "independent note lifecycle PCM mismatch at output frame {index}: got {got} (bits {:08x}), want {want} (bits {:08x})",
            got.to_bits(),
            want.to_bits()
        );
    }
    let max_abs_diff = match pcm_assert_eq(left, expected, PcmCompare::AbsEpsilon(TOLERANCE)) {
        Ok(diff) => diff,
        Err(reason) => panic!("note lifecycle failed RF628 pcm comparison: {reason}"),
    };
    let measured_onset = left
        .iter()
        .position(|sample| *sample != 0.0)
        .unwrap_or_else(|| panic!("no note-on onset sounded in the measured window"));
    assert_eq!(
        measured_onset, onset,
        "first non-zero output frame must be the independent expected onset"
    );
    assert_eq!(
        left[onset].to_bits(),
        (-1.0f32).to_bits(),
        "first voice sample at onset frame {onset} must be exactly -1.0, got {}",
        left[onset]
    );
    let sustained = left[onset..onset + 32]
        .iter()
        .filter(|sample| **sample != 0.0)
        .count();
    assert!(
        sustained >= 24,
        "voice must sustain after the onset (not a click): {sustained}/32 nonzero"
    );
    assert!(
        left[..onset]
            .iter()
            .all(|sample| sample.to_bits() == 0.0f32.to_bits()),
        "all frames before the onset must be exact silence"
    );
    assert!(
        left[release_complete..]
            .iter()
            .all(|sample| sample.to_bits() == 0.0f32.to_bits()),
        "all frames after release completion must be exact silence"
    );
    LifecycleCheck {
        measured_onset,
        sustained,
        max_abs_diff,
    }
}

fn lifecycle_summaries(
    left: &[f32],
    onset: usize,
    note_off: usize,
    release_complete: usize,
    check: &LifecycleCheck,
    expected_pcm_sha256: &str,
    observed_pcm_sha256: &str,
) -> (Value, Value) {
    let frames = left.len();
    let expected = json!({
        "first_nonzero_frame": onset,
        "onset_sample_bits": (-1.0f32).to_bits(),
        "stereo_identical": true,
        "sustained_at_least_24_of_next_32": true,
        "sustain_frames_exactly_compared": note_off - onset,
        "release_frames_exactly_compared": RELEASE_FRAMES,
        "post_release_exact_silence_frames": frames - release_complete,
        "pcm_sha256": expected_pcm_sha256,
    });
    let observed = json!({
        "first_nonzero_frame": check.measured_onset,
        "onset_sample_bits": left[check.measured_onset].to_bits(),
        "stereo_identical": true,
        "sustained_at_least_24_of_next_32": check.sustained >= 24,
        "sustain_frames_exactly_compared": note_off - onset,
        "release_frames_exactly_compared": RELEASE_FRAMES,
        "post_release_exact_silence_frames": frames - release_complete,
        "pcm_sha256": observed_pcm_sha256,
    });
    (expected, observed)
}

fn transport_click_json(note_off: usize) -> Vec<Value> {
    let clicks = production_transport_clicks();
    assert_eq!(
        clicks.len(),
        1,
        "fixed geometry must contain exactly one transport click"
    );
    assert_eq!(
        clicks[0].1, 14_923,
        "independently derived transport-click output frame"
    );
    assert!(
        clicks[0].1 < note_off,
        "the transport click must stay outside the release tail"
    );
    clicks
        .iter()
        .map(
            |(input_frame, output_frame, position_ticks, boundary_tick, offset)| {
                json!({
                    "input_frame": input_frame,
                    "output_frame": output_frame,
                    "block_start_position_ticks": position_ticks,
                    "boundary_tick": boundary_tick,
                    "offset_in_block": offset,
                    "amplitude": 0.5,
                })
            },
        )
        .collect()
}

/// The lifecycle oracle over one post-command run: output frame =
/// RF628-independent cue frame + the two-block L1 lookahead. The whole
/// measured window is bit-compared against independently generated
/// fixture-law PCM.
fn verify_note_lifecycle_pcm(
    played: &synvelis_player::driver::PlayReport,
    cue_onset_frame: i64,
    cue_note_off_frame: i64,
    call_start: u64,
    generation: u64,
) -> Value {
    let onset = usize::try_from(cue_onset_frame).unwrap() + lookahead_frames();
    let note_off = usize::try_from(cue_note_off_frame).unwrap() + lookahead_frames();
    let release_complete = note_off + RELEASE_FRAMES;
    let frames = instrument_run_frames();
    assert!(
        release_complete < frames,
        "measurement window must extend beyond release completion"
    );
    let left = &played.pcm[0];
    let right = &played.pcm[1];
    assert_eq!(left.len(), frames);
    assert_eq!(right.len(), frames);
    let expected = expected_instrument_pcm(frames, onset, note_off);
    let check = compare_lifecycle_pcm(left, right, &expected, onset, release_complete);
    let release_probe_frames = [0_usize, 1, 1_200, 2_399];
    let release_samples = release_probe_frames
        .iter()
        .map(|release_frame| {
            let output_frame = note_off + release_frame;
            json!({
                "release_frame": release_frame,
                "output_frame": output_frame,
                "expected_envelope": release_envelope(*release_frame),
                "expected_sample": expected[output_frame],
                "observed_sample": left[output_frame],
                "observed_sample_bits": left[output_frame].to_bits(),
                "expected_sample_bits": expected[output_frame].to_bits(),
            })
        })
        .collect::<Vec<_>>();
    let observed_channel_bits: Vec<Vec<u32>> = played
        .pcm
        .iter()
        .map(|channel| channel.iter().map(|s| s.to_bits()).collect())
        .collect();
    let expected_left_bits: Vec<u32> = expected.iter().map(|s| s.to_bits()).collect();
    let expected_bits = vec![expected_left_bits.clone(), expected_left_bits];
    let expected_pcm_sha256 = digest(&json!(expected_bits));
    let observed_pcm_sha256 = digest(&json!(observed_channel_bits));
    let (expected_summary, observed_summary) = lifecycle_summaries(
        left,
        onset,
        note_off,
        release_complete,
        &check,
        &expected_pcm_sha256,
        &observed_pcm_sha256,
    );
    assert_eq!(
        observed_summary, expected_summary,
        "observed lifecycle summary must match the independent oracle summary"
    );
    json!({
        "onset_output_frame": onset,
        "measured_first_nonzero_frame": check.measured_onset,
        "onset_sample": left[onset],
        "pre_onset_silent_frames": onset,
        "sustained_nonzero_in_next_32": check.sustained,
        "note_off_output_frame": note_off,
        "release_complete_output_frame": release_complete,
        "post_release_exact_silence_frames": frames - release_complete,
        "release_samples": release_samples,
        "stereo_identical": true,
        "pcm_sha256": observed_pcm_sha256,
        "expected_pcm_sha256": expected_pcm_sha256,
        "observed_pcm_sha256": observed_pcm_sha256,
        "expected_summary": expected_summary.clone(),
        "observed_summary": observed_summary.clone(),
        "expected_summary_sha256": digest(&expected_summary),
        "observed_summary_sha256": digest(&observed_summary),
        "max_abs_diff": check.max_abs_diff,
        "tolerance": TOLERANCE,
        "rf628_comparison": "ruviform_audio_test::oracle::pcm_assert_eq(PcmCompare::AbsEpsilon)",
        "transport_clicks": transport_click_json(note_off),
        "transport_click_model": "production project-owned musical transport: exact media position -> nearest-even project tick snapshot per physical call -> upstream fixture click at 960-tick boundaries; no caller-built TransportInfo",
        "block_boundary": {
            "block_frames": BLOCK_FRAMES,
            "lookahead_blocks": LOOKAHEAD_BLOCKS,
            "note_off_input_frame": cue_note_off_frame,
            "note_off_output_frame": note_off,
            "note_off_offset_in_block": note_off % BLOCK_FRAMES,
            "release_complete_output_frame": release_complete,
            "release_complete_offset_in_block": release_complete % BLOCK_FRAMES,
            "release_crosses_block_boundary": (note_off / BLOCK_FRAMES) != (release_complete / BLOCK_FRAMES),
            "measured_blocks": INSTRUMENT_RUN_BLOCKS,
        },
        "output_loss_boundary": {
            "l1_loss_counters_exposed_to_production_test": false,
            "oracle_policy": "strict full-window bit comparison; a dropped or substituted block before release completion cannot match the independently generated nonzero or decaying waveform, while exact silence after completion is indistinguishable from stale silent output and is not evidence of fresh block delivery",
            "fresh_tail_delivery_claimed": false,
            "note_off_resend_used": false,
            "note_on_retrigger_used": false,
        },
        "transport_call_start": call_start,
        "generation": generation,
    })
}

fn note_lifecycle_inputs(on_cue: &MidiCue, off_cue: &MidiCue, derivation: &Value) -> Value {
    json!({
        "rf628_scenario": {
            "spec": "ruviform_audio_test::midi::MidiScenario",
            "frame_base_sample_rate": SAMPLE_RATE,
            "cues": [
                {
                    "position_frame": CUE_FRAME,
                    "source_sequence": on_cue.source_sequence,
                    "kind": "NoteOn",
                    "key": NOTE_KEY,
                    "velocity_canonical": u32::MAX,
                    "project_velocity_u7": 127,
                },
                {
                    "position_frame": note_off_cue_frame(),
                    "source_sequence": off_cue.source_sequence,
                    "kind": "NoteOff",
                    "key": NOTE_KEY,
                    "velocity_canonical": 0,
                },
            ],
        },
        "derivation": derivation,
        "commands": ["Seek(tick 384 ppqn 960)", "Play"],
        "lookahead_blocks": LOOKAHEAD_BLOCKS,
        "run_blocks": INSTRUMENT_RUN_BLOCKS,
        "measured_input_frames": instrument_input_frames(),
        "sample_rate": SAMPLE_RATE,
    })
}

/// Measures the production-composition note lifecycle for the real L1
/// `test_instrument` and returns the provenance plus oracle/wiring
/// evidence for the matrix row. Every assertion inside is part of the
/// oracle: a failing measurement panics, it never records a Pass.
fn measure_note_lifecycle(probe: &FixtureProbe, artifacts: &Artifacts) -> InstrumentRun {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let (_scenario, on_cue, off_cue, cue_onset_frame, cue_note_off_frame) =
        rf628_note_lifecycle_scenario();
    let fixture = instrument_fixture(probe, artifacts, cue_onset_frame, cue_note_off_frame);
    let (generation, activation) =
        activate_generation_paced(&fixture.engine, "instrument matrix activation");
    assert!(
        activation.pcm.iter().flatten().all(|sample| *sample == 0.0),
        "activation output must be silent: the note sits beyond any activation-time position"
    );
    let wiring = staged_clip_wiring(
        &fixture.engine,
        fixture.processor,
        fixture.note_media_frame,
        fixture.note_off_media_frame,
        generation,
    );
    let report = fixture
        .engine
        .control_apply_transport(
            fixture.app.workspace().session().project(),
            fixture.processor,
            &[
                TransportApplicationCommand::Seek(
                    BeatPoint::new(CLIP_START_TICK, NOTE_PPQN).unwrap(),
                ),
                TransportApplicationCommand::Play,
            ],
            None,
        )
        .expect("instrument note lifecycle transport application");
    assert_eq!(report.generation, generation);
    assert_eq!(report.window_frames, WINDOW);
    assert_eq!(report.frame_base, frame_base());
    assert_eq!(report.plan.policy, DeliveryPolicy::Exact);
    assert_eq!(report.plan.degradations, []);
    let played = run_paced(&fixture.engine, INSTRUMENT_RUN_BLOCKS);
    assert_eq!(
        played.frames,
        u64::try_from(instrument_run_frames()).unwrap(),
        "aggregate report frame count must cover the release-completed window"
    );
    let observation = verify_note_lifecycle_pcm(
        &played,
        cue_onset_frame,
        cue_note_off_frame,
        report.call_start.frame(),
        generation,
    );
    let inputs = note_lifecycle_inputs(&on_cue, &off_cue, &fixture.derivation);
    let provenance = MeasurementProvenance {
        fixture_id: format!("rf630.{}.{}", probe.format, instrument.name),
        fixture_path: artifacts_path(&probe.path),
        staged_fixture_path: artifacts_path(&artifacts.staged),
        staged_fixture_sha256: artifacts.staged_sha256.clone(),
        runner_path: artifacts_path(&artifacts.runner_path),
        oracle_id: NOTE_OFF_RELEASE_ORACLE.into(),
        oracle_input_sha256: digest(&inputs),
        observation_sha256: digest(&observation),
        ruviform_revision: ruviform_revision(),
        base_revision: git_sha(&["merge-base", "HEAD", "origin/main"]),
        head_revision: git_sha(&["rev-parse", "HEAD"]),
        production_seam: SEAM.into(),
        command: COMMAND.into(),
    };
    let oracle = json!({
        "id": NOTE_OFF_RELEASE_ORACLE,
        "law": "exact silence before the RF628-independent onset frame; the first voice sample at onset is exactly -1.0; the deterministic triangle voice plus the independently derived additive project-owned transport click sustains until the RF628-independent note-off frame; from note-off + k the sample is the same voice phase scaled by (2400 - k) / 2400 for k in 0..2400; note-off + 2400 and later frames in the measured window are exact silence",
        "peer_laws": {
            "note_on_onset": NOTE_ON_ORACLE,
            "note_off_release": NOTE_OFF_RELEASE_ORACLE,
        },
        "independence": "both expected delivery frames come from ruviform_audio_test::oracle::midi_expected_playthrough over the fixed MidiScenario, never from the production compile; the production compile is only cross-checked against the derivation; expected PCM is generated from the deterministic fixture voice law and fixed input, not copied from production output",
        "rf1127_contract_context": "the pinned upstream revision includes rf#1127 note-off oracle corrections for direct attach output-loss handling; this production measurement uses one staged note-off without resend or retrigger and records the output-loss boundary explicitly",
        "input": inputs,
        "observation": observation,
    });
    InstrumentRun {
        provenance,
        oracle,
        wiring,
    }
}

fn instrument_boundary_declaration() -> BoundaryDeclaration {
    BoundaryDeclaration {
        precision: TimingPrecision::FrameAccurateEvents,
        in_block: InBlockTransportSupport::Unknown,
        consent: None,
        budget: ScheduleBudget::new(64, 256, 16, 4096),
    }
}

/// The measured `instrument-timing` row: the production MIDI clip
/// pipeline plus the real L1 `test_instrument`, measured against the
/// RF#628-derived fixed note-on/note-off pair.
fn instrument_timing_row(
    probe: &FixtureProbe,
    artifacts: &Artifacts,
) -> (Value, CapabilityMeasurement) {
    let instrument = descriptor_named(probe, TEST_INSTRUMENT);
    let run = measure_note_lifecycle(probe, artifacts);
    let provenance = run.provenance;
    let measurement = CapabilityMeasurement::Pass(Box::new(provenance.clone()));
    let run_metadata = rf628_run_metadata(
        &format!("rf628.{}.instrument-note-off-release", probe.format),
        NOTE_OFF_RELEASE_ORACLE,
    )
    .with_expected(
        run.oracle["observation"]["expected_pcm_sha256"]
            .as_str()
            .expect("expected lifecycle PCM digest"),
    )
    .with_result(
        CaseResult::Pass,
        run.oracle["observation"]["observed_pcm_sha256"]
            .as_str()
            .expect("observed lifecycle PCM digest"),
    )
    .with_evidence("evidence/sv127/tim03-capability-matrix/matrix.jsonl")
    .with_evidence(COMMAND);

    let mut row = row_template("instrument-timing", probe.format, "MusicalTransport");
    row["plugin"] = json!(instrument.name);
    row["descriptor"] = descriptor_json(instrument);
    row["block_geometry"] = json!({
        "block_frames": BLOCK_FRAMES,
        "lookahead_blocks": LOOKAHEAD_BLOCKS,
        "run_blocks": INSTRUMENT_RUN_BLOCKS,
        "measured_input_frames": instrument_input_frames(),
        "cue_frame": CUE_FRAME,
        "note_off_cue_frame": note_off_cue_frame(),
        "release_complete_cue_frame": release_complete_cue_frame(),
        "release_frames": RELEASE_FRAMES,
        "expected_onset_output_frame": usize::try_from(CUE_FRAME).unwrap() + lookahead_frames(),
        "expected_note_off_output_frame": usize::try_from(note_off_cue_frame()).unwrap() + lookahead_frames(),
        "expected_release_complete_output_frame": usize::try_from(note_off_cue_frame()).unwrap() + lookahead_frames() + RELEASE_FRAMES,
    });
    row["measurement_provenance"] = json!({
        "fixture_id": provenance.fixture_id,
        "oracle_input_sha256": provenance.oracle_input_sha256,
        "observation_sha256": provenance.observation_sha256,
        "oracle_id": provenance.oracle_id,
        "ruviform_revision": provenance.ruviform_revision,
        "base_sha": provenance.base_revision,
        "head_sha": provenance.head_revision,
        "command": COMMAND,
        "canonical_exit_code": null,
        "rf628": {
            "verdict": "Integrated",
            "input": "ruviform_audio_test::midi::MidiScenario/MidiCue fixed note-on/note-off pair",
            "independent_oracle": "ruviform_audio_test::oracle::midi_expected_playthrough",
            "run_metadata": run_metadata_json(&run_metadata),
            "scope_note": "RF628 supplies the fixed note-on/note-off input representation and the independent delivery-frame oracle; the production-pipeline onset and release PCM laws are the Synvelis-owned oracles synvelis.tim03.note-on-onset/v1 and synvelis.tim03.note-off-release/v1, not upstream RF628 laws. The 960-tick note remains unchanged and the measured window now extends beyond note-off plus the fixed 2400-frame release tail; exact silence after release completion is not evidence of fresh L1 block delivery because silent substituted output is indistinguishable there",
        },
    });
    row["oracle"] = run.oracle;
    row["artifacts"] = artifacts.json(probe);
    row["production_wiring"] = run.wiring;
    (row, measurement)
}

/// Emits the measured instrument-timing cell: a fixed RF#628
/// note-on/note-off pair through the production MIDI clip pipeline and
/// the real L1 `test_instrument`. A failing measurement panics inside
/// `measure_note_lifecycle`; reaching `emit` means it passed.
fn emit_instrument_row(probe: &FixtureProbe, artifacts: &Artifacts) {
    let (row, measurement) = instrument_timing_row(probe, artifacts);
    artifacts.assert_unchanged(probe);
    emit(row, &measurement, TimingPrecision::FrameAccurateEvents);
}

fn row_template(case: &str, format: &str, family: &str) -> Value {
    json!({
        "schema": "synvelis.tim03.capability-matrix/v1",
        "case_id": format!("{format}.{case}"),
        "plugin": null, "descriptor": null, "format": format,
        "os": env::consts::OS, "arch": env::consts::ARCH, "backend": BACKEND,
        "sample_rate": SAMPLE_RATE, "window_frames": WINDOW, "block_geometry": null,
        "transport_event_family": family, "capability_cell": case,
        "measurement_provenance": null, "oracle": null, "artifacts": null,
        "production_wiring": null, "not_run": null, "unsupported": null,
        "non_claims": ["same-window multi-event", "same-plugin simultaneous ordering",
                       "arbitrary interior transport commands", "offline export", "GUI-L2/EXT-L3"],
    })
}

fn fault_inputs() -> Value {
    json!({
        "oracle": "synvelis.tim03.fault-arming/v1",
        "automation_media_frame": 640,
        "expected_physical_frame": 1152,
        "call_start": 1024,
        "frame_offset": 128,
        "l1_lookahead_frames": 512,
        "mode_effect_block": 1536,
        "measurable_modes": ["error", "rt_alloc", "bad_time", "invalid", "permission_denied"],
    })
}

fn fault_provenance(
    probe: &FixtureProbe,
    artifacts: &Artifacts,
    fault_inputs: &Value,
) -> MeasurementProvenance {
    MeasurementProvenance {
        fixture_id: format!("rf630.{}.test_fault", probe.format),
        fixture_path: artifacts_path(&probe.path),
        staged_fixture_path: artifacts_path(&artifacts.staged),
        staged_fixture_sha256: artifacts.staged_sha256.clone(),
        runner_path: artifacts_path(&artifacts.runner_path),
        oracle_id: "synvelis.tim03.fault-arming/v1".into(),
        oracle_input_sha256: digest(fault_inputs),
        observation_sha256: digest(&json!({
            "lane": "mise run test-tim03-fault-isolation",
            "error_status": "ProcessStatus::Error with Observed provenance",
            "vst3_bad_time_tail": "ProcessResult::TAIL_INFINITE with Observed provenance",
            "rt_alloc_marker": 200.0,
            "invalid_output": "NaN",
            "mode_effect_block": 1536,
        })),
        ruviform_revision: ruviform_revision(),
        base_revision: git_sha(&["merge-base", "HEAD", "origin/main"]),
        head_revision: git_sha(&["rev-parse", "HEAD"]),
        production_seam: "compose_routing_engine_with_state_capture".into(),
        command: "mise run test-tim03-fault-isolation".into(),
    }
}

fn detach_provenance(probe: &FixtureProbe, artifacts: &Artifacts) -> MeasurementProvenance {
    MeasurementProvenance {
        fixture_id: format!("rf630.{}.test_stateful", probe.format),
        fixture_path: artifacts_path(&probe.path),
        staged_fixture_path: artifacts_path(&artifacts.staged),
        staged_fixture_sha256: artifacts.staged_sha256.clone(),
        runner_path: artifacts_path(&artifacts.runner_path),
        oracle_id: "synvelis.tim03.detach-receipt/v1".into(),
        oracle_input_sha256: digest(&json!({
            "lane": "mise run test-tim03-stateful-boundary",
            "lifecycle": ["attach", "RemoveProcessor", "generation retire", "receipt query/finalize", "reattach"],
        })),
        observation_sha256: digest(&json!({
            "lane": "mise run test-tim03-stateful-boundary",
            "receipt_statuses": ["Unobserved(ReturnPending)", "Unknown(ForeignToken)", "Success|Failure(_)", "distinct replacement token"],
        })),
        ruviform_revision: ruviform_revision(),
        base_revision: git_sha(&["merge-base", "HEAD", "origin/main"]),
        head_revision: git_sha(&["rev-parse", "HEAD"]),
        production_seam: "compose_routing_engine_with_state_capture".into(),
        command: "mise run test-tim03-stateful-boundary".into(),
    }
}

type UncoveredRowSpec = (
    &'static str,
    &'static str,
    Option<&'static str>,
    CapabilityMeasurement,
);

fn uncovered_measurements(
    fault_provenance: &MeasurementProvenance,
    detach_provenance: &MeasurementProvenance,
) -> Vec<UncoveredRowSpec> {
    use CapabilityMeasurement::{NotRun, Unknown, Unsupported};
    use UnsupportedBoundary::{Fixture, Product};

    let unsupported = |boundary, reason: &str| Unsupported {
        boundary,
        reason: reason.into(),
    };
    vec![
        (
            "arbitrary-interior-command",
            "Transport",
            None,
            unsupported(
                Product,
                "production transport command batch has due frame 0",
            ),
        ),
        (
            "same-window-multi-event",
            "Automation",
            Some(TEST_GAIN),
            unsupported(
                Product,
                "one automation tick evaluates one scalar per target and replaces the live plan",
            ),
        ),
        (
            "same-instant-duplicate",
            "Automation",
            Some(TEST_GAIN),
            unsupported(
                Product,
                "the automation model does not represent duplicate same-target values at one instant",
            ),
        ),
        (
            "same-plugin-simultaneous-ordering",
            "TransportAndAutomation",
            Some(TEST_GAIN),
            unsupported(
                Fixture,
                "test_gain does not consume transport context; no ordering oracle for both inputs",
            ),
        ),
        (
            "object-detach-receipt",
            "Lifecycle",
            Some("test_stateful"),
            CapabilityMeasurement::Pass(Box::new(detach_provenance.clone())),
        ),
        (
            "production-scan-registry",
            "Discovery",
            None,
            unsupported(
                Product,
                "explicit product registration is not production scan/registry",
            ),
        ),
        ("stateful-timing", "State", Some("test_stateful"), Unknown),
        (
            "fault-timing",
            "Fault",
            Some(TEST_FAULT),
            CapabilityMeasurement::Pass(Box::new(fault_provenance.clone())),
        ),
        (
            "full-fault-matrix",
            "Fault",
            Some(TEST_FAULT),
            CapabilityMeasurement::Pass(Box::new(fault_provenance.clone())),
        ),
        (
            "external-gates",
            "GUI/EXT-L3/3OS/AudioLens",
            None,
            NotRun("separate OS, GUI, ABI and consumer gates".into()),
        ),
    ]
}

fn decorate_uncovered_row(
    row: &mut Value,
    case: &str,
    artifacts: &Artifacts,
    probe: &FixtureProbe,
    fault_inputs: &Value,
    fault_provenance: &MeasurementProvenance,
) {
    if case == "fault-timing" {
        row["oracle"] = json!({
            "id": "synvelis.tim03.fault-arming/v1",
            "input": fault_inputs,
            "resolution": "automation delivery is frame-exact in the ledger; nonfatal mode effects are block-granular after the two-block L1 lookahead",
        });
        row["artifacts"] = artifacts.json(probe);
        row["measurement_provenance"] = json!({
            "fixture_id": fault_provenance.fixture_id,
            "oracle_input_sha256": fault_provenance.oracle_input_sha256,
            "observation_sha256": fault_provenance.observation_sha256,
            "oracle_id": fault_provenance.oracle_id,
            "ruviform_revision": fault_provenance.ruviform_revision,
            "base_sha": fault_provenance.base_revision,
            "head_sha": fault_provenance.head_revision,
            "command": fault_provenance.command,
        });
    }
    if case == "object-detach-receipt" {
        row["oracle"] = json!({
            "id": "synvelis.tim03.detach-receipt/v1",
            "lane": "mise run test-tim03-stateful-boundary",
            "contract": "rf#1131/#1138 EndpointDetachToken/receipt status is queried through production composition lifecycle evidence without Synvelis vocabulary remapping",
            "observed_statuses": ["Unobserved(ReturnPending)", "Unknown(ForeignToken)", "typed Success or Failure after retire", "distinct reattach token"],
            "expired_status": "upstream bounded-retention variant preserved; not exercised by the single-attach production lifecycle case",
        });
        row["artifacts"] = artifacts.json(probe);
        row["measurement_provenance"] = json!({
            "fixture_id": format!("rf630.{}.test_stateful", probe.format),
            "oracle_input_sha256": digest(&json!({
                "lane": "mise run test-tim03-stateful-boundary",
                "lifecycle": ["attach", "RemoveProcessor", "generation retire", "receipt query/finalize", "reattach"],
            })),
            "observation_sha256": digest(&json!({
                "lane": "mise run test-tim03-stateful-boundary",
                "receipt_statuses": ["Unobserved(ReturnPending)", "Unknown(ForeignToken)", "typed Success or Failure after retire", "distinct replacement token"],
            })),
            "oracle_id": "synvelis.tim03.detach-receipt/v1",
            "ruviform_revision": fault_provenance.ruviform_revision,
            "base_sha": fault_provenance.base_revision,
            "head_sha": fault_provenance.head_revision,
            "command": "mise run test-tim03-stateful-boundary",
        });
    }
    if case == "full-fault-matrix" {
        row["artifacts"] = artifacts.json(probe);
        row["measurement_provenance"] = json!({
            "fixture_id": fault_provenance.fixture_id,
            "oracle_input_sha256": fault_provenance.oracle_input_sha256,
            "observation_sha256": fault_provenance.observation_sha256,
            "oracle_id": "synvelis.tim03.fault-matrix/v1",
            "ruviform_revision": fault_provenance.ruviform_revision,
            "base_sha": fault_provenance.base_revision,
            "head_sha": fault_provenance.head_revision,
            "command": fault_provenance.command,
        });
        row["oracle"] = json!({
            "measured_modes": ["none", "abort", "exit", "hang", "error", "rt_alloc", "bad_time", "invalid", "permission_denied"],
            "process_outcome_contract": "rf#1129/#1133 typed outcome provenance drained through the production control surface; fallback Continue is not treated as plugin success",
            "abi_specific": {"clap_bad_time": "Pass(output event)", "vst3_bad_time": "Pass(Observed TAIL_INFINITE process outcome)"},
            "lane": "mise run test-tim03-fault-isolation",
        });
    }
}

fn uncovered_rows(probe: &FixtureProbe, artifacts: &Artifacts) {
    let fault_inputs = fault_inputs();
    let fault_provenance = fault_provenance(probe, artifacts, &fault_inputs);

    let detach_provenance = detach_provenance(probe, artifacts);
    for (case, family, plugin, measurement) in
        uncovered_measurements(&fault_provenance, &detach_provenance)
    {
        let mut row = row_template(case, probe.format, family);
        if let Some(name) = plugin {
            row["plugin"] = json!(name);
            row["descriptor"] = descriptor_json(descriptor_named(probe, name));
        }
        if matches!(&measurement, CapabilityMeasurement::Unknown) {
            row["coverage_reason"] =
                json!("state/fault lifecycle is not a direct exact timing measurement");
        }
        let precision = if matches!(&measurement, CapabilityMeasurement::Unsupported { .. }) {
            TimingPrecision::Unsupported
        } else if matches!(&measurement, CapabilityMeasurement::Pass(_)) {
            TimingPrecision::FrameAccurateEvents
        } else {
            TimingPrecision::Unknown
        };
        decorate_uncovered_row(
            &mut row,
            case,
            artifacts,
            probe,
            &fault_inputs,
            &fault_provenance,
        );
        emit(row, &measurement, precision);
    }
}

/// RF#628 measurement-provenance decoration for the positive gain
/// row: deterministic input provenance as `PcmFixture` spec data, the
/// comparison/reference primitives actually used, and the Case Schema
/// v1 `RunMetadata` record with evidence digests.
fn decorate_gain_row_provenance(
    row: &mut Value,
    probe: &FixtureProbe,
    repeated: &Value,
    provenance: &MeasurementProvenance,
) {
    let (left_fixture, right_fixture) = rf628_input_fixtures();
    let run_metadata = rf628_run_metadata(
        &format!("rf630.{}.gain-single-offset-100", probe.format),
        ORACLE,
    )
    .with_expected(repeated["pcm"]["expected_sha256"].as_str().unwrap())
    .with_result(
        CaseResult::Pass,
        repeated["pcm"]["pcm_sha256"].as_str().unwrap(),
    )
    .with_evidence("evidence/sv127/tim03-capability-matrix/matrix.jsonl")
    .with_evidence(COMMAND);
    row["measurement_provenance"] = json!({
        "fixture_id": provenance.fixture_id, "oracle_input_sha256": provenance.oracle_input_sha256,
        "observation_sha256": provenance.observation_sha256, "oracle_id": ORACLE,
        "ruviform_revision": provenance.ruviform_revision, "base_sha": provenance.base_revision,
        "head_sha": provenance.head_revision, "command": COMMAND,
        "canonical_exit_code": null,
        "rf628": {
            "verdict": "Integrated",
            "input_provenance": [
                pcm_fixture_json(&left_fixture, "left"),
                pcm_fixture_json(&right_fixture, "right"),
            ],
            "input_materialization": "PcmFixture::sample_at(0, 0) per channel -> exact signed PCM16 -> imported WAV -> production media path",
            "comparison_primitive": "ruviform_audio_test::oracle::pcm_assert_eq(PcmCompare::AbsEpsilon)",
            "reference_primitive": "ruviform_audio_test::oracle::pcm_reference_block",
            "run_metadata": run_metadata_json(&run_metadata),
            "scope_note": "RF628 supplies the deterministic input provenance, the independent constant-input reference samples and the PCM comparison primitive; the gain-step multiplication law itself is the Synvelis-owned oracle synvelis.rf630.gain-step/v1, not an upstream RF628 oracle",
        },
    });
}

fn certify(probe: &FixtureProbe, abi: CapabilityAbi, runner_env: &str, runner_stem: &str) {
    let artifacts = Artifacts::resolve(probe, runner_env, runner_stem);
    let scope = CapabilityScope {
        plugin_id: probe.gain.id.into(),
        plugin_name: probe.gain.name.into(),
        plugin_version: probe.gain.version.into(),
        abi,
        os: env::consts::OS.into(),
        arch: env::consts::ARCH.into(),
        backend: BACKEND.into(),
        sample_rate: SAMPLE_RATE,
        window_frames: WINDOW,
        block_frames: WINDOW,
        coverage: CapabilityCoverage::SingleAutomationOffset(OFFSET),
        fixture_sha256: probe.sha256.clone(),
        runner_sha256: artifacts.runner_sha256.clone(),
    };
    let declaration = |matrix: &CapabilityMatrix| {
        BoundaryDeclaration::from_matrix(
            matrix,
            &scope,
            InBlockTransportSupport::Unknown,
            ScheduleBudget::new(64, 256, 16, 4096),
        )
    };
    let mut matrix = CapabilityMatrix::default();
    let baseline = observe(probe, &artifacts, declaration(&matrix));
    artifacts.assert_unchanged(probe);
    let inputs = json!({
        "sample_rate": SAMPLE_RATE, "window": WINDOW, "offset": OFFSET,
        "input_s16_stereo": rf628_input_s16(), "source_frames": SOURCE_FRAMES,
        "gain_normalized": NORMALIZED, "tempo_bpm": 120, "lookahead_blocks": LOOKAHEAD_BLOCKS,
        "commands": ["Seek(0)", "Play"],
    });
    let provenance = MeasurementProvenance {
        fixture_id: format!("rf630.{}.{}", probe.format, probe.gain.name),
        fixture_path: artifacts_path(&probe.path),
        staged_fixture_path: artifacts_path(&artifacts.staged),
        staged_fixture_sha256: artifacts.staged_sha256.clone(),
        runner_path: artifacts_path(&artifacts.runner_path),
        oracle_id: ORACLE.into(),
        oracle_input_sha256: digest(&inputs),
        observation_sha256: digest(&json!([baseline["pcm"], baseline["dispatch"]])),
        ruviform_revision: ruviform_revision(),
        base_revision: git_sha(&["merge-base", "HEAD", "origin/main"]),
        head_revision: git_sha(&["rev-parse", "HEAD"]),
        production_seam: SEAM.into(),
        command: COMMAND.into(),
    };
    let measurement = CapabilityMeasurement::Pass(Box::new(provenance.clone()));
    matrix.record(CapabilityCell {
        scope: scope.clone(),
        measurement: measurement.clone(),
    });
    let certified = declaration(&matrix);
    assert_eq!(certified.precision, TimingPrecision::FrameAccurateEvents);
    let repeated = observe(probe, &artifacts, certified);
    artifacts.assert_unchanged(probe);
    assert_eq!(baseline["pcm"]["pcm_sha256"], repeated["pcm"]["pcm_sha256"]);

    let mut row = row_template("gain-single-offset-100", probe.format, "Automation");
    row["plugin"] = json!(probe.gain.name);
    row["descriptor"] = descriptor_json(probe.gain);
    row["block_geometry"] = json!({"window_frames": WINDOW, "block_frames": WINDOW,
                                  "event_offset": OFFSET, "lookahead_blocks": LOOKAHEAD_BLOCKS});
    decorate_gain_row_provenance(&mut row, probe, &repeated, &provenance);
    row["oracle"] = json!({"id": ORACLE, "law": LAW, "input": inputs,
                          "baseline": baseline["pcm"], "certified": repeated["pcm"]});
    row["artifacts"] = artifacts.json(probe);
    row["production_wiring"] = json!({
        "seam": SEAM, "uncertified_baseline": baseline["wiring"], "certified": repeated["wiring"],
        "baseline_dispatch": baseline["dispatch"], "dispatch": repeated["dispatch"],
        "misdelivery": "one target and one plan event; stale-generation and cross-target faults not exercised",
    });
    emit(row, &measurement, TimingPrecision::FrameAccurateEvents);
    emit_instrument_row(probe, &artifacts);
    uncovered_rows(probe, &artifacts);
}

fn artifacts_path(path: &std::path::Path) -> String {
    path.to_str()
        .expect("artifact path must support UTF-8 provenance")
        .into()
}

#[test]
#[ignore = "artifact-dependent real ABI; run mise run test-tim03-capability-matrix"]
fn clap_certification() {
    let (probe, _library) = load_clap();
    certify(
        &probe,
        CapabilityAbi::Clap,
        CLAP_RUNNER_ENV,
        CLAP_RUNNER_STEM,
    );
}

#[test]
#[ignore = "artifact-dependent real ABI; run mise run test-tim03-capability-matrix"]
fn vst3_certification() {
    let (probe, _library) = load_vst3();
    certify(
        &probe,
        CapabilityAbi::Vst3,
        VST3_RUNNER_ENV,
        VST3_RUNNER_STEM,
    );
}

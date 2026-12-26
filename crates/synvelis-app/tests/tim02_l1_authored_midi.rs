//! Real authored SMF MIDI 1.0 -> production clip staging -> CLAP L1.
//! The locked stock note-dialect fixture returns one report only after
//! observing the exact input ABI kind/address/offset. The product's drain
//! counts non-parameter reports; it does not expose their MIDI bytes.
//! PCM is a separate oracle over the instrument's ordinary voice DSP.

mod common;

use ruviform_media_core::{InBlockTransportSupport, MidiKind, MidiValue, ScheduleBudget};
use ruviform_plugin_host::OutOfProcessSpec;
use ruviform_ui::BackendReport;
use std::path::Path;
use synvelis_app::SynvelisApp;
use synvelis_app::composition::{
    ObservedRoutingComposition, ProductOutOfProcessPlugin,
    compose_routing_engine_with_out_of_process_and_boundaries_observed,
};
use synvelis_app::engine::{MidiClipDelivery, TransportApplicationCommand};
use synvelis_player::{BoundaryDeclaration, TimingPrecision};
use synvelis_project::{
    BeatPoint, ClipExtent, ClipPlacement, ClipPlayback, MusicalDuration, MusicalTick,
    PlaybackMapping, PpqnConversionPolicy, ProcessorId, Project, ProjectOp, SmfExportOptions,
    SmfFormat, SourceFrame, SourceId, SourceRange, TimeAnchor, export_smf, parse_smf,
};

use common::tim03_l1::{self, BLOCK_FRAMES, CLAP_RUNNER_ENV, CLAP_RUNNER_STEM, TEST_INSTRUMENT};

const PPQN: u32 = 24_000;
const LOOKAHEAD: usize = 2 * BLOCK_FRAMES;
const ATTACK: usize = 2 * BLOCK_FRAMES + 7;
const RELEASE: usize = 8 * BLOCK_FRAMES + 7;
const RELEASE_FRAMES: usize = 2_400;
const EXTENT: i64 = 8_192;

// At default 120 BPM, 24,000 PPQN and 48 kHz, one native tick = one
// engine frame. This explicit independent byte fixture selects two
// disjoint marker windows, away from chase and terminal events.
fn smf(key: u8, release_status: u8) -> Vec<u8> {
    let track = [
        0,
        0xff,
        0x51,
        3,
        0x07,
        0xa1,
        0x20, // tempo 500,000 us/q
        0x84,
        0x02,
        0xb0,
        7,
        50, // tick 514: exact attack probe marker
        5,
        0x90,
        key,
        127, // tick 519: full NoteOn
        0x8b,
        0x7b,
        0xb0,
        7,
        51, // tick 2050: exact release probe marker
        5,
        release_status,
        key,
        0, // tick 2055: MIDI1 NoteOn(0) or NoteOff
        0xaf,
        0x79,
        0xff,
        0x2f,
        0, // tick 8192: end of track
    ];
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01\x5d\xc0MTrk".to_vec();
    bytes.extend_from_slice(&u32::try_from(track.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(&track);
    bytes
}

fn raw_identity(project: &Project, source: SourceId, original: &[u8]) {
    let output = export_smf(
        project,
        &source,
        &SmfExportOptions {
            format: SmfFormat::Format0,
            division: PPQN,
        },
    )
    .unwrap();
    assert_eq!(output.bytes, original);
    assert_eq!(project.tempo_map.ppqn, PPQN);
}

fn build_project(app: &mut SynvelisApp, descriptor: &str, bytes: &[u8]) -> (ProcessorId, SourceId) {
    let controller = app.workspace_mut().session_mut().controller_mut();
    tim03_l1::apply(
        controller,
        ProjectOp::SetProjectPpqn {
            old_ppqn: 960,
            new_ppqn: PPQN,
            policy: PpqnConversionPolicy::Exact,
        },
    );
    let (_, strip, lane) = tim03_l1::add_track_strip(controller);
    let processor = tim03_l1::insert_processor(controller, strip, TEST_INSTRUMENT, descriptor);
    let document = parse_smf(bytes).unwrap();
    assert_eq!(document.division, PPQN);
    tim03_l1::apply(controller, ProjectOp::ImportMidiSmf { document });
    let source = *controller.live().midi_sources.keys().next_back().unwrap();
    tim03_l1::apply(
        controller,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::ZERO),
                extent: ClipExtent::Musical(MusicalDuration::new(EXTENT).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(EXTENT).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    raw_identity(controller.live(), source, bytes);
    (processor, source)
}

fn assert_marked_stage(composition: &ObservedRoutingComposition, processor: ProcessorId, key: u8) {
    let evidence = composition.engine.midi_clip_evidence();
    assert_eq!(evidence.len(), 1);
    let entry = &evidence[0];
    assert_eq!(entry.error, None);
    assert_eq!(entry.delivery, MidiClipDelivery::Staged(processor));
    let marked = entry
        .events
        .iter()
        .filter(|(frame, _)| (512..768).contains(frame) || (2048..2304).contains(frame))
        .map(|(frame, event)| {
            assert_eq!(event.channel.get(), 0);
            assert_eq!(event.group.get(), 0);
            let bytes = match event.kind {
                MidiKind::ControlChange { controller, value } => {
                    [0xb0, controller.get(), MidiValue::as_u7(value)]
                }
                MidiKind::NoteOn { key, velocity } => [0x90, key.get(), MidiValue::as_u7(velocity)],
                MidiKind::NoteOff { key, velocity } => {
                    [0x80, key.get(), MidiValue::as_u7(velocity)]
                }
                ref other => panic!("unexpected marked-block event {other:?}"),
            };
            (*frame, bytes)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        marked,
        [
            (514, [0xb0, 7, 50]),
            (519, [0x90, key, 127]),
            (2050, [0xb0, 7, 51]),
            (2055, [0x80, key, 0]),
        ]
    );
}

fn checked_drain(
    composition: &ObservedRoutingComposition,
    processor: ProcessorId,
    generation: u64,
    expected: usize,
) {
    let report = composition
        .engine
        .control_drain_reports(&composition.report_drain)
        .unwrap();
    assert!(
        report.attached && !report.generation_gated && !report.inactive_gated,
        "{report:?}"
    );
    assert_eq!(report.generation, generation);
    assert_eq!(report.drained, 1);
    assert_eq!(
        report.unavailable + report.failed + report.unrouted,
        0,
        "{report:?}"
    );
    assert!(report.errors.is_empty(), "{report:?}");
    assert_eq!(report.param_reports, 0);
    assert_eq!(
        report.events, expected,
        "actual stock probe receipt count; not raw report contents"
    );
    let outcomes = &report.process_outcomes;
    assert!(outcomes.attached && !outcomes.generation_gated && !outcomes.inactive_gated);
    assert_eq!(outcomes.nodes_drained, 1);
    assert!(!outcomes.outcomes.is_empty());
    assert!(
        outcomes
            .outcomes
            .iter()
            .all(|row| row.processor == processor
                && row.generation == generation
                && row.report.call_frames == 256),
        "{outcomes:?}"
    );
    assert_eq!(outcomes.loss_brackets.len(), 1);
    let bracket = outcomes.loss_brackets[0];
    assert_eq!(bracket.outcome_overflows_before, 0);
    assert_eq!(bracket.outcome_overflows_after, 0);
}

fn assert_pcm(report: &[Vec<f32>]) {
    assert_eq!(report.len(), 2);
    assert_eq!(report[0].len(), report[1].len());
    let left = &report[0];
    assert!(
        left.iter()
            .zip(&report[1])
            .all(|(l, r)| l.to_bits() == r.to_bits())
    );
    assert!(left.iter().all(|s| s.is_finite()));
    let onset = ATTACK + LOOKAHEAD;
    let release = RELEASE + LOOKAHEAD;
    let tail = release + RELEASE_FRAMES;
    assert!(left.len() > tail + BLOCK_FRAMES);
    // The unrelated initial transport impulse, if present, is at
    // LOOKAHEAD, not at an authored note. Exclude only that sample.
    assert!(left[LOOKAHEAD + 1..onset].iter().all(|&s| s == 0.0));
    // Triangle phase 0 = -1; native full velocity and CC7=50/127.
    assert!(
        (left[onset] + 50.0 / 127.0).abs() < 1e-6,
        "actual first attack sample: {}",
        left[onset]
    );
    assert!(left[release - 8..release].iter().any(|s| s.abs() > 1e-3));
    assert!(
        left[tail - 8..tail].iter().any(|s| s.abs() > 1e-8),
        "release ended too soon"
    );
    assert!(
        left[tail..].iter().all(|&s| s == 0.0),
        "voice remains after fixed release"
    );
}

fn append(pcm: &mut [Vec<f32>], run: synvelis_player::driver::PlayReport) {
    assert_eq!(run.pcm.len(), 2);
    for (out, channel) in pcm.iter_mut().zip(run.pcm) {
        assert_eq!(u64::try_from(channel.len()).unwrap(), run.frames);
        out.extend(channel);
    }
}

fn drive(
    composition: &ObservedRoutingComposition,
    app: &SynvelisApp,
    processor: ProcessorId,
    expected: usize,
) -> Vec<Vec<f32>> {
    let engine = &composition.engine;
    let (generation, _) = tim03_l1::activate_generation_paced(engine, "MIDI1 CLAP activation");
    tim03_l1::run_paced(engine, 4);
    let endpoints = engine.plugin_state_handles(generation);
    assert_eq!(endpoints.len(), 1);
    let endpoint = endpoints[0];
    assert_eq!(endpoint.processor, processor);
    checked_drain(composition, processor, generation, 0);
    let before = composition
        .failure_observer
        .audio_counters(endpoint.handle)
        .expect("actual L1 counters");
    engine
        .control_apply_transport(
            app.workspace().session().project(),
            processor,
            &[
                TransportApplicationCommand::Seek(BeatPoint::new(0, PPQN).unwrap()),
                TransportApplicationCommand::Play,
            ],
            None,
        )
        .unwrap();

    let mut pcm = vec![Vec::new(), Vec::new()];
    // Stop the first observation window before the release can be
    // submitted, then inspect release separately; never infer one
    // receipt from a combined aggregate or replay one report twice.
    append(&mut pcm, tim03_l1::run_paced(engine, 6));
    checked_drain(composition, processor, generation, expected);
    append(&mut pcm, tim03_l1::run_paced(engine, 18));
    checked_drain(composition, processor, generation, expected);
    append(&mut pcm, tim03_l1::run_paced(engine, 2));
    checked_drain(composition, processor, generation, 0);

    assert_eq!(engine.control_generation(), Some(generation));
    let current = engine.plugin_state_handles(generation);
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].processor, endpoint.processor);
    assert_eq!(current[0].handle, endpoint.handle);
    let after = composition
        .failure_observer
        .audio_counters(endpoint.handle)
        .unwrap();
    assert!(after.completed_blocks >= before.completed_blocks + 24);
    assert_eq!(after.dropped_submits, before.dropped_submits);
    assert_eq!(after.passthrough_submits, before.passthrough_submits);
    assert!(
        composition
            .failure_observer
            .failure_cause(endpoint.handle)
            .is_none()
    );
    assert_pcm(&pcm);
    println!(
        "actual CLAP PCM attack={} release={} tail={} reports per marked window={expected}, completed blocks delta={}",
        ATTACK + LOOKAHEAD,
        RELEASE + LOOKAHEAD,
        RELEASE + LOOKAHEAD + RELEASE_FRAMES,
        after.completed_blocks - before.completed_blocks
    );
    pcm
}

fn actual_case(key: u8, release_status: u8, expected: usize) -> Vec<Vec<f32>> {
    assert!(
        std::env::var_os("RUVIFORM_RF2052_NOTE_DIALECT").is_some(),
        "dedicated stock fixture probe lane required"
    );
    for foreign in [
        "RUVIFORM_RF1332_PROBE",
        "RUVIFORM_RF1986_REPORT_ORDER",
        "RUVIFORM_L1_REAL_PLUGIN_DIR",
    ] {
        assert!(
            std::env::var_os(foreign).is_none(),
            "unexpected fixture override {foreign}"
        );
    }
    let (probe, _library) = tim03_l1::load_clap();
    let runner = tim03_l1::runner_program(CLAP_RUNNER_ENV, CLAP_RUNNER_STEM);
    let staged = tim03_l1::stage_fixture_sibling(&probe, Path::new(&runner));
    assert_eq!(tim03_l1::file_facts(&staged).1, probe.sha256);
    let instrument = tim03_l1::descriptor_named(&probe, TEST_INSTRUMENT);
    let root = tim03_l1::scratch("authored-midi1-clap");
    std::fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available(
        "gpui",
        "tim02-l1-authored-midi".into(),
    ));
    let bytes = smf(key, release_status);
    let (processor, source) = build_project(&mut app, instrument.id, &bytes);
    let composition = compose_routing_engine_with_out_of_process_and_boundaries_observed(
        &mut app,
        tim03_l1::session_config(root.join("media")),
        Vec::new(),
        vec![ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(instrument, runner),
            params: Vec::new(),
        }],
        vec![(
            processor,
            BoundaryDeclaration {
                precision: TimingPrecision::FrameAccurateEvents,
                in_block: InBlockTransportSupport::Unknown,
                consent: None,
                budget: ScheduleBudget::new(64, 256, 16, 4096),
            },
        )],
    )
    .unwrap();
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "authored-midi1-clap".into(),
            },
            revision,
        )
        .unwrap();
    let project = app.workspace().session().project().clone();
    let revision = app.workspace().session().revision();
    assert_marked_stage(&composition, processor, key);
    let pcm = drive(&composition, &app, processor, expected);
    assert_eq!(app.workspace().session().project(), &project);
    assert_eq!(app.workspace().session().revision(), revision);
    raw_identity(app.workspace().session().project(), source, &bytes);
    pcm
}

#[test]
#[ignore = "requires the exact stock CLAP fixture, L1 runner and note dialect probe flag"]
fn real_authored_clap_midi1_zero_release_matches_explicit_off() {
    let zero = actual_case(60, 0x90, 1);
    let off = actual_case(60, 0x80, 1);
    for (a, b) in zero.iter().zip(&off) {
        assert_eq!(a.len(), b.len());
        assert!(
            a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits()),
            "raw zero vs explicit release actual PCM differs"
        );
    }
}

#[test]
#[ignore = "requires the exact stock CLAP fixture, L1 runner and note dialect probe flag"]
fn real_authored_clap_midi1_wrong_key_has_no_probe_receipt() {
    // A legal played key other than the fixture probe's key60 must
    // still make PCM and release normally, but never acknowledge.
    actual_case(61, 0x90, 0);
}

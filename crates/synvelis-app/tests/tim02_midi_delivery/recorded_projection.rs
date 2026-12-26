//! Actual native-MIDI1 staged mock input → sealed Take → explicit exact
//! metrical interpretation → real player receiving instrument PCM.
//! The receiving test plugin is not an OS device or native third-party ABI.

use super::*;
use ruviform_audio_core::midi_input::{
    MidiInputInfo, MidiInputPort, MidiPortCapabilities, MidiPortOrigin, TimedMidiInput,
    mock::{MockBackend, MockPort},
};
use ruviform_audio_plugin_bridge::InputConfig;
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, InputStamp, MidiChannel, MidiController,
    MidiGroup, MidiValue, NoteKey, TimeBase, TimestampProvenance,
};
use synvelis_app::midi_input::{
    LiveMidiInput, MidiPunch, RecordedMidiMetricalError, RecordedMidiMetricalReceipt,
};
use synvelis_app::{ProductPlugin, compose_routing_engine_with_live_inputs};
use synvelis_project::{
    TakeId,
    recorded_midi::{MidiCaptureMessage, RecordedMidiTake},
    smf::SmfEventKind,
};

#[path = "recorded_projection/new_grid.rs"]
mod new_grid;

const DOMAIN: ClockDomainId = ClockDomainId::new(42);
const ORIGIN: u64 = 256;
const ANCHOR: MusicalTick = MusicalTick::new(20);

struct Captured {
    bundle: PathBuf,
    processor: ProcessorId,
    capture_lane: LaneId,
    target_lane: LaneId,
    take: RecordedMidiTake,
}

fn note(velocity: u32) -> MidiKind {
    MidiKind::NoteOn {
        key: NoteKey::new(61).unwrap(),
        velocity,
    }
}

fn input(frame: u64, kind: MidiKind) -> TimedMidiInput {
    TimedMidiInput {
        event: MidiEvent {
            group: MidiGroup::ZERO,
            channel: MidiChannel::new(2).unwrap(),
            kind,
        },
        stamp: InputStamp {
            ticks: ORIGIN + frame,
            base: TimeBase::sample_rate(48_000).unwrap(),
            domain: DOMAIN,
            provenance: TimestampProvenance::Carried,
        },
    }
}

fn pair(start: u64, end: u64) -> Vec<TimedMidiInput> {
    vec![
        input(start, note(MidiValue::from_u7(100))),
        input(end, note(0)),
    ]
}

fn mock_source() -> (MockPort, LiveMidiInput) {
    let mut backend = MockBackend::new();
    let port = backend.add_port(MidiInputInfo::new(
        "metrical-capture".into(),
        "Controlled source".into(),
        MidiPortOrigin::Virtual,
        MidiPortCapabilities::stamped(false, DOMAIN),
    ));
    let base = TimeBase::sample_rate(48_000).unwrap();
    let anchor = ClockAnchor {
        domain: DOMAIN,
        stamp_ticks: 0,
        stamp_base: base,
        frame: EngineFrame::new(ClockEpochId::new(0), 0),
        calibration: TimestampProvenance::Carried,
    };
    let live = LiveMidiInput::new(port.open().unwrap(), InputConfig::new(16), anchor);
    (port, live)
}

fn capture(name: &str, events: &[TimedMidiInput]) -> Captured {
    let mut f = fixture(name);
    let bundle = scratch(name).join("bundle");
    f.app
        .project_new(bundle.to_str().unwrap(), Some(name))
        .unwrap();
    let (track, strip, capture_lane) = add_track_strip(&mut f);
    let target_lane = add_lane(&mut f, track);
    let processor = insert_instrument(&mut f, strip);
    let (port, live) = mock_source();
    let instances = Arc::new(Mutex::new(Vec::new()));
    f.engine = compose_routing_engine_with_live_inputs(
        &mut f.app,
        session_config(bundle.join("media")),
        vec![ProductPlugin {
            factory: Box::new(InstrumentFactory { instances }),
            params: INSTRUMENT_PARAMS.to_vec(),
        }],
        std::collections::BTreeMap::from([(processor, live)]),
    );
    let revision = f.app.workspace().session().revision();
    f.app
        .workspace_mut()
        .session_mut()
        .apply(ProjectOp::SetProjectName { name: name.into() }, revision)
        .unwrap();
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    let punch = MidiPunch {
        lane: capture_lane,
        transport_start: MusicalTick::new(-1),
        punch_in: MusicalTick::new(0),
        punch_out: MusicalTick::new(3),
        engine_origin: EngineFrame::new(ClockEpochId::new(0), ORIGIN),
        capacity: 16,
    };
    f.app.start_live_midi_stage(processor, punch).unwrap();
    port.push_batch(events.iter().copied());
    f.app.ui_pump();
    let sealed = f.app.prepare_live_midi_take().unwrap().unwrap();
    let receipt = f.app.commit_live_midi_take(&sealed).unwrap();
    let take = f.app.workspace().session().project().recording.midi_takes[&receipt.take_id].clone();
    assert_eq!(take.capture_v1.gate.start().value(), 25);
    assert_eq!(take.capture_v1.gate.end().value(), 100);
    assert_eq!(take.receipt.lane_id, capture_lane);
    assert!(
        f.app
            .workspace()
            .session()
            .project()
            .midi_sources
            .is_empty()
    );
    assert!(f.app.workspace().session().project().clips.is_empty());
    f.app.project_save().unwrap();
    Captured {
        bundle,
        processor,
        capture_lane,
        target_lane,
        take,
    }
}

fn open_capture(c: &Captured, name: &str) -> Fixture {
    let mut f = fixture(name);
    f.app.project_open(c.bundle.to_str().unwrap()).unwrap();
    assert_eq!(
        f.app.workspace().session().project().recording.midi_takes[&c.take.receipt.take_id],
        c.take
    );
    f
}

fn take_id(c: &Captured) -> TakeId {
    c.take.receipt.take_id
}

fn prepare_playback(f: &mut Fixture, processor: ProcessorId) {
    bind_instrument_host(f, processor);
    attach_and_rebuild(f);
}

fn preview_apply(f: &mut Fixture, c: &Captured) -> RecordedMidiMetricalReceipt {
    let before = f.app.workspace().session().project().clone();
    let revision = f.app.workspace().session().revision();
    let generation = f.engine.control_generation();
    let preview = f
        .app
        .preview_recorded_midi_metrical(take_id(c), c.target_lane, ANCHOR)
        .unwrap();
    let stale = f
        .app
        .preview_recorded_midi_metrical(take_id(c), c.target_lane, ANCHOR)
        .unwrap();
    let summary = preview.summary();
    assert_eq!(summary.take_id, take_id(c));
    assert_ne!(summary.lane_id, c.capture_lane);
    assert_eq!(summary.lane_id, c.target_lane);
    assert_eq!(summary.anchor, ANCHOR);
    assert_eq!(summary.ppqn, 960);
    assert_eq!(summary.bpm_milli, 120_000);
    assert_eq!(summary.frame_rate, 48_000);
    assert_eq!(summary.length.value(), 3);
    assert_eq!(summary.note_count, 1);
    let document = preview.document().clone();
    assert!(document.provenance.is_none());
    assert_eq!(document.division, 960);
    let [on, off, end] = document.tracks[0].events.as_slice() else {
        panic!("exact synthesized captured note")
    };
    assert_eq!(on.tick.value(), 0);
    assert_eq!(
        on.kind,
        SmfEventKind::NoteOn {
            channel: 2,
            key: 61,
            velocity: 100
        }
    );
    assert_eq!(off.tick.value(), 2);
    assert_eq!(
        off.kind,
        SmfEventKind::NoteOff {
            channel: 2,
            key: 61,
            velocity: 0
        }
    );
    assert_eq!(end.tick.value(), 3);
    assert_eq!(end.kind, SmfEventKind::EndOfTrack);
    assert_eq!(f.app.workspace().session().project(), &before);
    assert_eq!(f.app.workspace().session().revision(), revision);
    assert_eq!(f.engine.control_generation(), generation);

    let receipt = f.app.apply_recorded_midi_metrical(preview).unwrap();
    assert_eq!(receipt.take_id, take_id(c));
    assert_eq!(receipt.revision.0, revision.0 + 1);
    let project = f.app.workspace().session().project();
    assert_eq!(project.recording, before.recording);
    assert_eq!(project.tempo_map, before.tempo_map);
    assert_eq!(project.assets, before.assets);
    assert_eq!(project.sources, before.sources);
    assert_eq!(project.midi_sources.len(), 1);
    assert_eq!(project.clips.len(), 1);
    assert_eq!(project.smf_documents[&receipt.source_id], document);
    let note = project.midi_sources[&receipt.source_id]
        .notes
        .values()
        .next()
        .unwrap();
    assert_eq!(
        (
            note.key,
            note.velocity,
            note.start.value(),
            note.len.value()
        ),
        (61, 100, 0, 2)
    );
    let clip = &project.clips[&receipt.clip_id];
    assert_eq!(clip.lane_id, c.target_lane);
    assert_eq!(clip.source_id, receipt.source_id);
    assert_eq!(clip.placement.anchor, TimeAnchor::Musical(ANCHOR));
    assert_eq!(clip.placement.extent, ClipExtent::Musical(summary.length));
    assert_eq!(clip.playback.source_region.start(), SourceFrame::ZERO);
    assert_eq!(clip.playback.source_region.end().value(), 3);
    assert!(matches!(
        f.app.apply_recorded_midi_metrical(stale),
        Err(RecordedMidiMetricalError::Stale)
    ));
    assert_eq!(f.app.workspace().session().revision(), receipt.revision);
    receipt
}

fn assert_pcm(f: &Fixture, processor: ProcessorId, clip: ClipId) {
    let evidence = evidence(f);
    let entry = evidence.iter().find(|entry| entry.clip_id == clip).unwrap();
    assert_eq!(entry.delivery, MidiClipDelivery::Staged(processor));
    // The actual player receives new notes at the explicitly chosen beat;
    // the independent fixture oracle never reads the plan for expectations.
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(f, processor);
    let report = f.engine.run(3, PumpPolicy::Every(1)).unwrap();
    assert_eq!(report.pcm.len(), 2);
    for (channel, samples) in report.pcm.iter().enumerate() {
        assert_eq!(samples.len(), 768);
        for (frame, actual) in samples.iter().enumerate() {
            let expected: f32 = if (500..550).contains(&frame) {
                if channel == 0 { 0.25 } else { 0.125 }
            } else {
                0.0
            };
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "frame {frame} channel {channel}"
            );
        }
    }
    let logs = f.instances.as_ref().unwrap().lock().unwrap();
    let notes = logs
        .iter()
        .flat_map(|instance| instance.lock().unwrap().clone())
        .filter_map(|r| match r.event.kind {
            MidiKind::NoteOn { key, velocity } => Some((
                r.abs_frame,
                r.event.channel.get(),
                key.get(),
                velocity,
                true,
            )),
            MidiKind::NoteOff { key, velocity } => Some((
                r.abs_frame,
                r.event.channel.get(),
                key.get(),
                velocity,
                false,
            )),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        notes,
        [
            (500, 2, 61, MidiValue::from_u7(100), true),
            (550, 2, 61, 0, false)
        ]
    );
}

#[test]
fn recorded_midi_take_exact_projection_creates_one_playable_clip_and_reopens_without_original_beat_claim()
 {
    let raw = pair(25, 75);
    let c = capture("take-metrical-exact", &raw);
    assert_eq!(c.take.capture_v1.events.len(), 2);
    for (event, expected) in c.take.capture_v1.events.iter().zip(&raw) {
        assert_eq!(event.original().unwrap(), (expected.stamp, expected.event));
    }
    assert_eq!(
        c.take.capture_v1.events[1].message,
        MidiCaptureMessage::NoteOn {
            key: 61,
            velocity: 0
        }
    );

    // Reopen the sealed actual capture with a new receiving host and no
    // live input subscription: monitor notes cannot contaminate the PCM.
    let mut f = open_capture(&c, "take-metrical-playback");
    prepare_playback(&mut f, c.processor);
    let before = f.app.workspace().session().project().clone();
    let receipt = preview_apply(&mut f, &c);
    let after = f.app.workspace().session().project().clone();
    assert_pcm(&f, c.processor, receipt.clip_id);

    f.engine
        .control_apply_transport(
            f.app.workspace().session().project(),
            c.processor,
            &[TransportApplicationCommand::Stop],
            None,
        )
        .unwrap();
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert!(f.app.workspace_mut().session_mut().undo().unwrap());
    assert_eq!(f.app.workspace().session().project(), &before);
    assert!(f.app.workspace_mut().session_mut().redo().unwrap());
    assert_eq!(f.app.workspace().session().project(), &after);
    f.app.project_save().unwrap();

    let mut reopened = open_capture(&c, "take-metrical-after-save");
    assert_eq!(reopened.app.workspace().session().project(), &after);
    // Both original native Take and generated document persisted, but
    // no new persistent link/provenance identifying recording beat.
    assert!(
        reopened.app.workspace().session().project().smf_documents[&receipt.source_id]
            .provenance
            .is_none()
    );
    prepare_playback(&mut reopened, c.processor);
    assert_pcm(&reopened, c.processor, receipt.clip_id);
}

fn refusal_case(
    name: &str,
    events: &[TimedMidiInput],
    check: impl FnOnce(RecordedMidiMetricalError) -> bool,
) {
    let c = capture(name, events);
    let f = open_capture(&c, name);
    let session = f.app.workspace().session();
    let original = session.project().clone();
    let revision = session.revision();
    let next = session.controller().peek_raw_id();
    let refused = f
        .app
        .preview_recorded_midi_metrical(take_id(&c), c.target_lane, ANCHOR);
    let Err(error) = refused else {
        panic!("unqualified native capture {name} accepted")
    };
    assert!(check(error), "wrong typed refusal {name}");
    assert_eq!(f.app.workspace().session().project(), &original);
    assert_eq!(f.app.workspace().session().revision(), revision);
    assert_eq!(f.app.workspace().session().controller().peek_raw_id(), next);
}

#[test]
fn recorded_midi_metrical_projection_refuses_inexact_time_unbalanced_overlap_and_non_note_events() {
    use RecordedMidiMetricalError as R;
    refusal_case("inexact-frame", &pair(26, 75), |e| {
        matches!(e, R::InexactTime)
    });
    refusal_case(
        "unmatched-attack",
        &[input(25, note(MidiValue::from_u7(100)))],
        |e| matches!(e, R::InvalidPairing),
    );
    refusal_case("unmatched-release", &[input(25, note(0))], |e| {
        matches!(e, R::InvalidPairing)
    });
    refusal_case("zero-duration", &pair(25, 25), |e| {
        matches!(e, R::InvalidPairing)
    });
    refusal_case(
        "same-key-overlap",
        &[
            input(25, note(MidiValue::from_u7(100))),
            input(50, note(MidiValue::from_u7(80))),
            input(75, note(0)),
        ],
        |e| matches!(e, R::InvalidPairing),
    );
    let mut sustain = pair(25, 75);
    sustain.insert(
        1,
        input(
            50,
            MidiKind::ControlChange {
                controller: MidiController::new(64).unwrap(),
                value: MidiValue::from_u7(127),
            },
        ),
    );
    refusal_case("sustain", &sustain, |e| matches!(e, R::UnsupportedMessage));
    let mut bend = pair(25, 75);
    bend.insert(1, input(50, MidiKind::PitchBend { value: 0 }));
    refusal_case("bend", &bend, |e| matches!(e, R::UnsupportedMessage));
    let mut release_velocity = pair(25, 75);
    release_velocity[1].event.kind = MidiKind::NoteOff {
        key: NoteKey::new(61).unwrap(),
        velocity: MidiValue::from_u7(1),
    };
    refusal_case("nonzero-release", &release_velocity, |e| {
        matches!(e, R::UnsupportedMessage)
    });
    let mut nonexact = pair(25, 75);
    nonexact[0].event.kind = note(MidiValue::from_u7(100) + 1);
    refusal_case("non-exact-velocity", &nonexact, |e| {
        matches!(e, R::UnsupportedMessage)
    });
}

#[test]
fn recorded_midi_metrical_projection_refuses_estimated_clock_and_dropped_gate_context() {
    use RecordedMidiMetricalError as R;
    let mut estimated = pair(25, 75);
    estimated[0].stamp.provenance = TimestampProvenance::Estimated;
    refusal_case("estimated-take", &estimated, |e| {
        matches!(e, R::UnsupportedClock)
    });
    let mut outside = pair(25, 75);
    outside.push(input(100, note(0)));
    refusal_case("outside-punch", &outside, |e| matches!(e, R::OutsideGate));
}

#[test]
fn recorded_midi_metrical_projection_refuses_foreign_owner_missing_lane_and_stale_tempo() {
    use RecordedMidiMetricalError as R;
    let c = capture("recorded-stale-conversion", &pair(25, 75));
    let mut a = open_capture(&c, "owner-a");
    let mut b = open_capture(&c, "owner-b");
    let original = b.app.workspace().session().project().clone();
    let revision = b.app.workspace().session().revision();
    let foreign = a
        .app
        .preview_recorded_midi_metrical(take_id(&c), c.target_lane, ANCHOR)
        .unwrap();
    assert!(matches!(
        b.app.apply_recorded_midi_metrical(foreign),
        Err(R::Stale)
    ));
    assert_eq!(b.app.workspace().session().project(), &original);
    assert_eq!(b.app.workspace().session().revision(), revision);
    assert!(matches!(
        a.app
            .preview_recorded_midi_metrical(take_id(&c), LaneId::new(999_999), ANCHOR),
        Err(R::MissingLane)
    ));
    let stale = a
        .app
        .preview_recorded_midi_metrical(take_id(&c), c.target_lane, ANCHOR)
        .unwrap();
    let before_tempo = a.app.workspace().session().revision();
    let session = a.app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::AddTempoEvent {
                tick: 21,
                bpm_milli: 100_000,
            },
            before_tempo,
        )
        .unwrap();
    let changed = session.project().clone();
    let changed_rev = session.revision();
    assert!(matches!(
        a.app.apply_recorded_midi_metrical(stale),
        Err(R::Stale)
    ));
    assert!(matches!(
        a.app
            .preview_recorded_midi_metrical(take_id(&c), c.target_lane, ANCHOR),
        Err(R::UnsupportedTempo)
    ));
    assert_eq!(a.app.workspace().session().project(), &changed);
    assert_eq!(a.app.workspace().session().revision(), changed_rev);
}

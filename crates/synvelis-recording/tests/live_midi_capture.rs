//! Non-RT staging only. The App suite separately drives the actual subscription.
use ruviform_audio_core::midi_input::{MidiReadStats, TimedMidiInput};
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, InputStamp, MidiChannel, MidiController,
    MidiEvent, MidiGroup, MidiKind, NoteKey, TimeBase, TimestampProvenance,
};
use synvelis_project::{
    Command, CounterIdGenerator, MusicalTick, Project, ProjectController, ProjectId, ProjectOp,
    ProjectPpqn,
};
use synvelis_recording::midi_stage::{MidiInputStage, MidiPunch};

#[test]
fn live_midi_capture_preserves_native_stamp_gate_and_order() {
    let mut project = Project::new(ProjectId::new(0), "punch");
    // At 120 BPM / 24,000 PPQN, one musical tick is exactly one 48 kHz frame.
    project.ppqn = ProjectPpqn(24_000);
    project.tempo_map.ppqn = 24_000;
    let mut c = ProjectController::new(project, Box::new(CounterIdGenerator::new(1)));
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddTrack {
            name: "midi".into(),
        },
    })
    .unwrap();
    let track = *c.live().tracks.keys().next().unwrap();
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::AddLane { track_id: track },
    })
    .unwrap();
    let lane = *c.live().lanes.keys().next().unwrap();
    let frame_base = TimeBase::sample_rate(48_000).unwrap();
    let anchor = ClockAnchor {
        domain: ClockDomainId::MONOTONIC,
        stamp_ticks: 0,
        stamp_base: TimeBase::sample_rate(192_000).unwrap(),
        frame: EngineFrame::new(ClockEpochId::new(7), 0),
        calibration: TimestampProvenance::Carried,
    };
    let punch = MidiPunch {
        lane,
        transport_start: MusicalTick::new(0),
        punch_in: MusicalTick::new(127),
        punch_out: MusicalTick::new(256),
        engine_origin: anchor.frame,
        capacity: 3,
    };
    let key = NoteKey::new(61).unwrap();
    let on = MidiKind::NoteOn { key, velocity: 0 };
    let cc = MidiKind::ControlChange {
        controller: MidiController::new(64).unwrap(),
        value: u32::MAX,
    };
    let off = MidiKind::NoteOff { key, velocity: 0 };
    let bend = MidiKind::PitchBend { value: -300 };
    for kinds in [
        [on, cc, off],
        [cc, off, bend],
        [off, bend, on],
        [bend, on, cc],
    ] {
        // The two frame-127 values include an unquantized quarter-frame stamp.
        let seq = [
            (504, on),
            (508, kinds[0]),
            (509, kinds[1]),
            (1020, kinds[2]),
            (1024, off),
        ]
        .map(|(ticks, kind)| TimedMidiInput {
            stamp: InputStamp {
                ticks,
                base: anchor.stamp_base,
                domain: anchor.domain,
                provenance: TimestampProvenance::Carried,
            },
            event: MidiEvent {
                group: MidiGroup::ZERO,
                channel: MidiChannel::new(2).unwrap(),
                kind,
            },
        });
        for block in [31u64, 128, 256] {
            let mut stage = MidiInputStage::start(c.live(), punch, anchor, frame_base).unwrap();
            let mut remaining = seq.as_slice();
            let mut end = block;
            while !remaining.is_empty() {
                let n = remaining.partition_point(|e| e.stamp.ticks < 4 * end);
                stage.observe(&remaining[..n], MidiReadStats::default());
                remaining = &remaining[n..];
                end += block;
            }
            let result = stage.stop().unwrap();
            assert_eq!(result.outside_gate, 2);
            assert_eq!(
                result
                    .events
                    .iter()
                    .map(|e| (e.ordinal, e.session.value(), e.original))
                    .collect::<Vec<_>>(),
                vec![(1, 127, seq[1]), (2, 127, seq[2]), (3, 255, seq[3])]
            );
        }
    }
}

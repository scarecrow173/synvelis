//! Originating SMF bytes → saved bundle → product route → independent instrument state.
use super::*;
use ruviform_media_core::MidiValue;

#[path = "voice_state_pcm.rs"]
mod pcm;
#[path = "voice_pressure_budget.rs"]
mod pressure_budget;

fn opened(name: &str, bytes: &[u8]) -> (Fixture, ProcessorId) {
    let (mut f, root) = bundle_fixture(name);
    let (source, original) = register(&mut f, &root, bytes);
    let (track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    let clip = place(&mut f, track, lane, source, bytes, 120);
    f.app.project_save().unwrap();
    f.app.project_reload().unwrap();
    assert_eq!(fs::read(original).unwrap(), bytes);
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    expect(&f, clip, SmpteClipDelivery::Staged(processor));
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    (f, processor)
}

fn tape(f: &Fixture) -> Vec<Rec> {
    delivered(f.instances.as_ref().unwrap(), 0)
}

fn play_to(f: &Fixture, proc: ProcessorId, blocks: usize) {
    apply_play(f, proc);
    f.engine.run(blocks, PumpPolicy::Every(1)).unwrap();
}

fn seek_frame(f: &Fixture, proc: ProcessorId, frame: u32) {
    control(
        f,
        proc,
        TransportApplicationCommand::Seek(BeatPoint::new(i64::from(frame), 24_000).unwrap()),
    );
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
}

fn is_on(r: &Rec, key: u8) -> bool {
    matches!(r.event.kind, MidiKind::NoteOn {key: k, velocity} if k.get() == key && velocity != 0)
}

fn two_tracks(a: &[Vec<u8>], b: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = b"MThd\0\0\0\x06\0\x01\0\x02\xe7\x28".to_vec();
    bytes.extend(mtrk(a));
    bytes.extend(mtrk(b));
    bytes
}

fn attack(rows: &[Rec], at: i64, ch: u8, key: u8) -> Vec<(Option<u8>, Option<u8>)> {
    rows.iter()
        .filter(|r| r.abs_frame == at && r.event.channel.get() == ch && is_on(r, key))
        .map(|r| (r.receiver.program, r.receiver.channel_pressure))
        .collect::<Vec<_>>()
}

fn assert_pressure_program_loops(f: &Fixture, proc: ProcessorId, prior: usize) {
    control(
        f,
        proc,
        TransportApplicationCommand::SetLoop {
            start: BeatPoint::new(37, 1000).unwrap(),
            end: BeatPoint::new(2, 25).unwrap(),
        },
    );
    f.engine.run(15, PumpPolicy::Every(1)).unwrap();
    let loops = tape(f);
    let mut wraps = 0;
    for group in loops[prior..]
        .chunk_by(|a, b| a.abs_frame == b.abs_frame)
        .filter(|group| group[0].abs_frame == 888)
    {
        assert_eq!(attack(group, 888, 2, 72), [(Some(55), Some(127))]);
        assert_eq!(attack(group, 888, 2, 71), [(Some(56), Some(127))]);
        for (ch, pressure) in [(2, 32), (3, 64)] {
            assert!(group.iter().any(|r| r.event.channel.get() == ch
                && r.receiver.key_pressure == Some(pressure)
                && matches!(r.event.kind,MidiKind::PolyPressure{key,..} if key.get()==71)));
        }
        wraps += 1;
    }
    assert!(wraps >= 2);
    control(f, proc, TransportApplicationCommand::ClearLoop);
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
}

fn pressure_program_file() -> Vec<u8> {
    two_tracks(
        &[
            ev(0, &[0xc2, 0]),
            ev(0, &[0xd2, 0]),
            ev(10, &note_on(2, 71, 90)),
            ev(2, &[0xa2, 71, 32]),
            ev(4, &[0xc2, 55]),
            ev(0, &[0xd2, 127]),
            ev(0, &note_on(2, 72, 90)),
            ev(0, &[0xc2, 56]),
            ev(2, &note_off(2, 72, 0)),
            ev(8, &[0xa2, 71, 60]),
            ev(4, &note_off(2, 71, 0)),
            ev(1, &note_on(2, 71, 90)),
            ev(3, &[0xc2, 4]),
            ev(0, &[0xd2, 2]),
            ev(11, &note_off(2, 71, 0)),
            ev(0, &eot()),
        ],
        &[
            ev(0, &[0xc3, 127]),
            ev(0, &[0xd3, 99]),
            ev(10, &note_on(3, 71, 80)),
            ev(2, &[0xa3, 71, 64]),
            ev(22, &[0xc3, 7]),
            ev(0, &[0xd3, 4]),
            ev(5, &note_off(3, 71, 0)),
            ev(0, &eot()),
        ],
    )
}

#[test]
fn standalone_program_and_pressure_are_restored_on_the_right_channel_and_key() {
    let (f, proc) = opened("absolute-program-pressure", &pressure_program_file());
    play_to(&f, proc, 10);
    let normal = tape(&f);
    assert_eq!(attack(&normal, 600, 2, 71), [(Some(0), Some(0))]);
    assert_eq!(attack(&normal, 600, 3, 71), [(Some(127), Some(99))]);
    assert_eq!(attack(&normal, 888, 2, 72), [(Some(55), Some(127))]);

    // Between source ticks: the new attacks need independently recovered
    // program and channel pressure; per-key pressure is meaningful *after*
    // the receiving instrument has created its exact key.
    seek_frame(&f, proc, 1080);
    let mid = tape(&f);
    let mid = &mid[normal.len()..];
    assert_eq!(attack(mid, 1080, 2, 71), [(Some(56), Some(127))]);
    assert_eq!(attack(mid, 1080, 3, 71), [(Some(127), Some(99))]);
    for (ch, expected) in [(2, 32), (3, 64)] {
        let values: Vec<_> = mid
            .iter()
            .filter(|r| {
                r.abs_frame == 1080
                    && r.event.channel.get() == ch
                    && matches!(r.event.kind,MidiKind::PolyPressure{key,..} if key.get()==71)
            })
            .map(|r| (r.receiver.sounding, r.receiver.key_pressure))
            .collect();
        assert_eq!(values, [(1_u128 << 71, Some(expected))]);
    }

    // Authored PCs on the boundary keep order and are not chased twice.
    let prior = tape(&f).len();
    seek_frame(&f, proc, 888);
    let exact = tape(&f);
    let exact = &exact[prior..];
    let patches: Vec<_> = exact
        .iter()
        .filter(|r| r.abs_frame == 888 && r.event.channel.get() == 2)
        .filter_map(|r| {
            if let MidiKind::ProgramChange { program } = r.event.kind {
                Some(program.get())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(patches, [55, 56]);
    assert_eq!(attack(exact, 888, 2, 72), [(Some(55), Some(127))]);
    assert_eq!(attack(exact, 888, 2, 71), [(Some(56), Some(127))]);

    assert_pressure_program_loops(&f, proc, prior + exact.len());

    // The same key was released at tick 30, attacked anew at 31; its old
    // poly pressure must not cross that voice lifetime.
    let prior = tape(&f).len();
    seek_frame(&f, proc, 1656);
    let later = tape(&f);
    assert_eq!(
        attack(&later[prior..], 1656, 2, 71),
        [(Some(56), Some(127))]
    );
    assert!(!later[prior..].iter().any(|r| r.abs_frame == 1656
        && r.event.channel.get() == 2
        && matches!(r.event.kind,MidiKind::PolyPressure{key,..} if key.get()==71)));
}

#[test]
fn missing_history_never_installs_program_or_pressure_zero() {
    let bytes = format_zero(&[
        ev(5, &note_on(2, 60, 80)),
        ev(15, &[0xc2, 99]),
        ev(0, &[0xd2, 88]),
        ev(20, &note_off(2, 60, 0)),
        ev(0, &eot()),
    ]);
    let (f, proc) = opened("absolute-authority-not-default", &bytes);
    play_to(&f, proc, 8);
    let prior = tape(&f).len();
    seek_frame(&f, proc, 600);
    let out = tape(&f);
    let boundary: Vec<_> = out[prior..].iter().filter(|r| r.abs_frame == 600).collect();
    assert!(boundary.iter().all(|r| !matches!(
        r.event.kind,
        MidiKind::ProgramChange { .. }
            | MidiKind::ChannelPressure { .. }
            | MidiKind::PolyPressure { .. }
    )));
    let note = boundary.iter().find(|r| is_on(r, 60)).unwrap();
    assert_eq!(
        (note.receiver.program, note.receiver.channel_pressure),
        (Some(99), Some(88))
    );
}

#[test]
fn released_key_returns_as_pedal_only_voice_at_seek_and_each_loop_then_stop_is_silent() {
    let bytes = format_zero(&[
        ev(0, &[0xb2, 64, 63]),
        ev(6, &note_on(2, 61, 90)),
        ev(2, &[0xb2, 64, 64]),
        ev(2, &note_off(2, 61, 0)),
        ev(25, &[0xb2, 64, 63]),
        ev(5, &eot()),
    ]);
    let (f, proc) = opened("absolute-pedal-only", &bytes);
    play_to(&f, proc, 8);
    let normal = tape(&f);
    let at = |rows: &[Rec], frame| {
        let last = rows
            .iter()
            .rev()
            .find(|r| r.abs_frame == frame && r.event.channel.get() == 2)
            .unwrap();
        (last.receiver.keys, last.receiver.sounding)
    };
    assert_eq!(at(&normal, 600), (0, 1_u128 << 61));
    assert_eq!(at(&normal, 1800), (0, 0));
    seek_frame(&f, proc, 960);
    let sought = tape(&f);
    assert_eq!(at(&sought[normal.len()..], 960), (0, 1_u128 << 61));
    control(
        &f,
        proc,
        TransportApplicationCommand::SetLoop {
            start: BeatPoint::new(1, 25).unwrap(),
            end: BeatPoint::new(2, 25).unwrap(),
        },
    );
    f.engine.run(12, PumpPolicy::Every(1)).unwrap();
    let looped = tape(&f);
    let groups = looped[sought.len()..].chunk_by(|a, b| a.abs_frame == b.abs_frame);
    let mut wraps = 0;
    for group in groups {
        match group[0].abs_frame {
            960 => {
                assert_eq!(at(group, 960), (0, 1_u128 << 61));
                assert_eq!(group.iter().filter(|r| is_on(r, 61)).count(), 1);
                wraps += 1;
            }
            1800 => assert_eq!(at(group, 1800), (0, 0)),
            _ => {}
        }
    }
    assert!(wraps >= 2);
    control(&f, proc, TransportApplicationCommand::ClearLoop);
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    seek_frame(&f, proc, 960);
    let prior = tape(&f).len();
    control(&f, proc, TransportApplicationCommand::Stop);
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    let stopped = tape(&f);
    let released = &stopped[prior..];
    assert!(released.iter().all(|r| r.event.channel.get() == 2));
    assert_eq!(at(released, 0), (0, 0));
    assert!(released.iter().any(|r|matches!(r.event.kind,MidiKind::ControlChange{controller,value} if controller.get()==64 && MidiValue::as_u7(value)<64)));
}

#[test]
fn pedal_ambiguity_and_unclosed_release_reject_the_entire_clip_with_its_native_position() {
    use synvelis_player::midi::smpte::{
        NoteRefusal, SmptePlaybackError, compile_smpte_transport_clip,
    };
    for (name, retry, expected, ordinal) in [
        ("retrigger", true, NoteRefusal::OverlappingOn, 3),
        ("unclosed", false, NoteRefusal::Unreleased, 0),
    ] {
        let mut events = vec![
            ev(0, &[0xb2, 64, 127]),
            ev(1, &note_on(2, 60, 90)),
            ev(1, &note_off(2, 60, 0)),
        ];
        if retry {
            events.extend([
                ev(1, &note_on(2, 60, 80)),
                ev(1, &note_off(2, 60, 0)),
                ev(1, &[0xb2, 64, 0]),
            ]);
        }
        events.push(ev(1, &eot()));
        let bytes = format_zero(&events);
        let (mut f, root) = bundle_fixture(name);
        let (source, _) = register(&mut f, &root, &bytes);
        let (track, strip, lane) = add_track_strip(&mut f);
        let processor = insert_instrument(&mut f, strip);
        let clip = place(&mut f, track, lane, source, &bytes, 120);
        assert!(
            matches!(compile_smpte_transport_clip(f.app.workspace().session().project(),clip,&bytes,NonZeroU32::new(48_000).unwrap()),Err(SmptePlaybackError::Record{track:0,ordinal:i,reason}) if i==ordinal&&reason==expected)
        );
        bind_instrument_host(&mut f, processor);
        attach_and_rebuild(&mut f);
        assert!(matches!(
            &f.engine.smpte_clip_evidence()[0].delivery,
            SmpteClipDelivery::Invalid(_)
        ));
        f.engine.run(2, PumpPolicy::Every(1)).unwrap();
        play_to(&f, processor, 3);
        assert_eq!(tape(&f), Vec::<Rec>::new());
    }
}

#[test]
fn caught_pedal_voices_count_toward_the_same_instrument_capacity() {
    let mut events = vec![ev(0, &[0xb2, 64, 127])];
    for key in 0..=127 {
        events.extend([ev(1, &note_on(2, key, 80)), ev(1, &note_off(2, key, 0))]);
    }
    events.extend([
        ev(1, &note_on(3, 60, 80)),
        ev(1, &note_off(3, 60, 0)),
        ev(1, &[0xb2, 64, 0]),
        ev(0, &eot()),
    ]);
    let bytes = format_zero(&events);
    let (mut f, root) = bundle_fixture("absolute-pedal-ledger-budget");
    let (source, _) = register(&mut f, &root, &bytes);
    let (track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    let clip = place(&mut f, track, lane, source, &bytes, 120);
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    expect(
        &f,
        clip,
        SmpteClipDelivery::Unsupported(SmpteUnsupported::NoteLedgerCapacity {
            frame: 12_456,
            limit: 128,
        }),
    );
}

fn held_chord(keys: u8) -> Vec<u8> {
    held_chord_with_state(keys, &[])
}

fn held_chord_with_state(keys: u8, after_chord: &[Vec<u8>]) -> Vec<u8> {
    let mut events = vec![ev(0, &[0xb2, 64, 127])];
    for key in 0..keys {
        events.extend([ev(1, &note_on(2, key, 80)), ev(1, &note_off(2, key, 0))]);
    }
    events.extend_from_slice(after_chord);
    events.extend([ev(20, &[0xb2, 64, 0]), ev(0, &eot())]);
    format_zero(&events)
}

#[test]
fn seek_reconstructs_all_127_pedal_only_voices_without_dropping_a_pair() {
    let (f, proc) = opened("pedal-chase-255-events", &held_chord(127));
    play_to(&f, proc, 1);
    let prior = tape(&f).len();
    let seek = 120 + 2 * 127 * 48 + 8;
    seek_frame(&f, proc, seek);
    let rows = tape(&f);
    let at: Vec<_> = rows[prior..]
        .iter()
        .filter(|r| r.abs_frame == i64::from(seek))
        .collect();
    let restored = at
        .iter()
        .filter(|r| matches!(r.event.kind, MidiKind::NoteOn { velocity, .. } if velocity != 0))
        .count();
    assert_eq!(restored, 127);
    let state = &at.last().unwrap().receiver;
    assert_eq!(state.keys, 0);
    assert_eq!(state.sounding, u128::MAX >> 1);
}

#[test]
fn rejects_128_pedal_only_voices_before_publishing_a_truncated_chase() {
    let bytes = held_chord(128);
    let (mut f, root) = bundle_fixture("pedal-chase-257-events");
    let (source, _) = register(&mut f, &root, &bytes);
    let (track, strip, lane) = add_track_strip(&mut f);
    let proc = insert_instrument(&mut f, strip);
    let clip = place(&mut f, track, lane, source, &bytes, 120);
    bind_instrument_host(&mut f, proc);
    attach_and_rebuild(&mut f);
    expect(
        &f,
        clip,
        SmpteClipDelivery::Invalid(
            "pedal chase after frame 12408 needs at least 257 events; SDK capacity is 256"
                .to_owned(),
        ),
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    play_to(&f, proc, 2);
    assert_eq!(tape(&f), Vec::<Rec>::new());
}

#[test]
fn chase_budget_counts_distinct_channel_state_not_repeated_values() {
    // 127 held keys need 254 messages; damper + latest program fill the
    // other two slots. Changing the same patch twice doesn't consume three.
    let programs = [ev(1, &[0xc2, 7]), ev(0, &[0xc2, 9])];
    let bytes = held_chord_with_state(127, &programs);
    let (f, proc) = opened("pedal-plus-program-at-256", &bytes);
    play_to(&f, proc, 1);
    let prior = tape(&f).len();
    let seek = 120 + 255 * 48 + 8;
    seek_frame(&f, proc, seek);
    let log = tape(&f);
    let at: Vec<_> = log[prior..]
        .iter()
        .filter(|r| r.abs_frame == i64::from(seek))
        .collect();
    let state = &at.last().unwrap().receiver;
    assert_eq!(state.sounding, u128::MAX >> 1);
    assert_eq!(state.keys, 0);
    assert_eq!(state.program, Some(9));
    assert_eq!(
        at.iter()
            .filter(|r| matches!(r.event.kind, MidiKind::ProgramChange { .. }))
            .count(),
        1
    );

    for (name, one_more) in [
        ("channel-pressure", [0xd2, 81]),
        ("other-channel-program", [0xc3, 9]),
    ] {
        let mut extended = programs.to_vec();
        extended.push(ev(0, &one_more));
        let bytes = held_chord_with_state(127, &extended);
        let (mut f, root) = bundle_fixture(name);
        let (source, _) = register(&mut f, &root, &bytes);
        let (track, strip, lane) = add_track_strip(&mut f);
        let proc = insert_instrument(&mut f, strip);
        let clip = place(&mut f, track, lane, source, &bytes, 120);
        bind_instrument_host(&mut f, proc);
        attach_and_rebuild(&mut f);
        expect(
            &f,
            clip,
            SmpteClipDelivery::Invalid(
                "pedal chase after frame 12360 needs at least 257 events; SDK capacity is 256"
                    .to_owned(),
            ),
        );
        f.engine.run(2, PumpPolicy::Every(1)).unwrap();
        play_to(&f, proc, 2);
        assert_eq!(tape(&f), Vec::<Rec>::new());
    }
}

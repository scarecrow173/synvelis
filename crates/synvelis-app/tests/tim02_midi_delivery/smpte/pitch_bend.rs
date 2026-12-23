use super::*;
use ObservedMidi::{Bend, Off, On};

const INITIAL: i32 = -262_144; // 7f 3f is one 14-bit step below centre.
const ABOVE: i32 = 262_176; // 01 40 is one step above, not the centre.
const EXACT: i64 = 1_320;

fn fixture_with_bends(name: &str, initial: bool) -> (Fixture, ProcessorId) {
    let (mut f, root) = bundle_fixture(name);
    let mut events = Vec::new();
    if initial {
        events.push(ev(0, &[0xe2, 0x7f, 0x3f]));
    }
    events.extend([
        ev(10, &note_on(2, 71, 90)), // frame 600
        ev(15, &[0xe2, 1, 0x40]),    // 1320
        ev(0, &note_on(2, 72, 90)),
        ev(0, &[0xe2, 0, 0]),
        ev(5, &note_off(2, 72, 0)), // 1560
        ev(5, &[0xe2, 0x7f, 0x7f]), // 1800: leaves stale maximum on the instrument
        ev(65, &note_off(2, 71, 0)),
        ev(0, &eot()),
    ]);
    let bytes = format_zero(&events);
    let (source, _) = register(&mut f, &root, &bytes);
    let (track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    let clip = place(&mut f, track, lane, source, &bytes, 120);
    f.app.project_save().unwrap();
    f.app.project_reload().unwrap();
    if initial {
        // The separate note-only staging API must still refuse pitch bend.
        super::controllers::assert_note_only_playback_unchanged(&f, clip, &bytes);
    }
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    expect(&f, clip, SmpteClipDelivery::Staged(processor));
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    (f, processor)
}

fn attacks_at(log: &[Rec], frame: i64) -> Vec<(u8, Option<i32>)> {
    log.iter()
        .filter(|r| r.abs_frame == frame)
        .filter_map(|r| {
            if let MidiKind::NoteOn { key, .. } = r.event.kind {
                Some((key.get(), r.bend_at_attack))
            } else {
                None
            }
        })
        .collect()
}

fn exact_reentry() -> [ObservedMidi; 5] {
    [
        Off(2, 71),
        Bend(2, ABOVE),
        On(2, 72),
        Bend(2, i32::MIN),
        On(2, 71),
    ]
}

#[test]
fn exact_seek_and_loop_sample_the_bend_on_the_instrument_at_each_attack() {
    let (f, processor) = fixture_with_bends("smpte-bend-exact", true);
    let instances = f.instances.as_ref().unwrap();
    apply_play(&f, processor);
    f.engine.run(8, PumpPolicy::Every(1)).unwrap();
    let straight = delivered(instances, 0);
    assert_eq!(attacks_at(&straight, 600), [(71, Some(INITIAL))]);
    assert_eq!(
        at(&straight, EXACT),
        [Bend(2, ABOVE), On(2, 72), Bend(2, i32::MIN)]
    );
    assert_eq!(attacks_at(&straight, EXACT), [(72, Some(ABOVE))]);
    assert_eq!(at(&straight, 1800), [Bend(2, i32::MAX)]);

    let start = BeatPoint::new(11, 200).unwrap(); // 1320 (at 24,000 frames/beat)
    control(&f, processor, TransportApplicationCommand::Seek(start));
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    let sought = delivered(instances, 0);
    assert_eq!(at(&sought[straight.len()..], EXACT), exact_reentry());
    assert_eq!(
        attacks_at(&sought[straight.len()..], EXACT),
        [(72, Some(ABOVE)), (71, Some(i32::MIN))]
    );

    control(
        &f,
        processor,
        TransportApplicationCommand::SetLoop {
            start,
            end: BeatPoint::new(19, 200).unwrap(), // 2280
        },
    );
    f.engine.run(12, PumpPolicy::Every(1)).unwrap();
    let looped = delivered(instances, 0);
    let after = &looped[sought.len()..];
    let wraps = at(after, EXACT);
    let reentry = exact_reentry();
    let mut chunks = wraps.chunks_exact(reentry.len());
    assert!(
        chunks.len() >= 2,
        "expected multiple complete loops: {wraps:?}"
    );
    for chunk in &mut chunks {
        assert_eq!(chunk, reentry);
    }
    assert_eq!(chunks.remainder(), [] as [ObservedMidi; 0]);
    let expected_attacks = [(72, Some(ABOVE)), (71, Some(i32::MIN))];
    assert_eq!(
        attacks_at(after, EXACT),
        expected_attacks.repeat(wraps.len() / reentry.len())
    );
}

#[test]
fn rewind_restores_only_an_authored_initial_bend_and_stop_only_releases_the_note() {
    for initial in [true, false] {
        let (f, processor) = fixture_with_bends("smpte-bend-initial", initial);
        let instances = f.instances.as_ref().unwrap();
        apply_play(&f, processor);
        f.engine.run(8, PumpPolicy::Every(1)).unwrap();
        let played = delivered(instances, 0);
        assert_eq!(at(&played, 1800), [Bend(2, i32::MAX)]);
        control(
            &f,
            processor,
            TransportApplicationCommand::Seek(BeatPoint::new(1, 25).unwrap()),
        );
        f.engine.run(1, PumpPolicy::Every(1)).unwrap();
        let rewind = delivered(instances, 0);
        let past = &rewind[played.len()..];
        let mut expected = vec![Off(2, 71)];
        if initial {
            expected.push(Bend(2, INITIAL));
        }
        expected.push(On(2, 71));
        assert_eq!(at(past, 960), expected);
        // Without an authored baseline, the endpoint retains its own value.
        // This is not a restoration claim and the host must not centre it.
        assert_eq!(
            attacks_at(past, 960),
            [(71, Some(if initial { INITIAL } else { i32::MAX }))]
        );

        control(&f, processor, TransportApplicationCommand::Stop);
        f.engine.run(2, PumpPolicy::Every(1)).unwrap();
        let stopped = delivered(instances, 0);
        let tail = &stopped[rewind.len()..];
        assert_eq!(at(tail, 0), [Off(2, 71)]);
        assert_eq!(tail.len(), 1);
    }
}

//! Product seek capacity with live versus stale per-key pressure.
use super::*;

fn expressed_held_chord(extra_key: bool) -> Vec<u8> {
    let mut events = vec![
        ev(0, &note_on(2, 61, 80)),
        ev(1, &[0xa2, 61, 99]),
        ev(1, &note_off(2, 61, 0)),
        ev(0, &[0xb2, 64, 127]),
    ];
    for key in 0..127 {
        events.extend([ev(1, &note_on(2, key, 80)), ev(1, &note_off(2, key, 0))]);
    }
    events.extend([
        ev(1, &[0xa2, 60, 71]),
        ev(0, &[0xa2, 60, 91]),
        ev(0, &[0xa2, 127, 81]), // never sounded
    ]);
    if extra_key {
        events.push(ev(0, &[0xa2, 61, 37]));
    }
    events.extend([ev(20, &[0xb2, 64, 0]), ev(0, &eot())]);
    format_zero(&events)
}

#[test]
fn pedal_chase_counts_pressure_only_on_the_current_sounding_voice() {
    // 254 generated notes + pedal + key 60's latest pressure = 256.
    // The previous attack's pressure on 61, and pressure on never-used
    // key 127, must neither use budget nor reach the instrument.
    let (f, proc) = opened(
        "pedal-current-key-pressure-at-256",
        &expressed_held_chord(false),
    );
    play_to(&f, proc, 1);
    let prior = tape(&f).len();
    let seek = 120 + 257 * 48 + 8;
    seek_frame(&f, proc, seek);
    let log = tape(&f);
    let at: Vec<_> = log[prior..]
        .iter()
        .filter(|r| r.abs_frame == i64::from(seek))
        .collect();
    let expressed: Vec<_> = at
        .iter()
        .filter_map(|r| match r.event.kind {
            MidiKind::PolyPressure { key, .. } => Some((key.get(), r.receiver.key_pressure)),
            _ => None,
        })
        .collect();
    assert_eq!(expressed, [(60, Some(91))]);
    assert_eq!(
        (
            at.last().unwrap().receiver.keys,
            at.last().unwrap().receiver.sounding
        ),
        (0, u128::MAX >> 1)
    );

    // A real second pressure on the current held voice now requires 257.
    let bytes = expressed_held_chord(true);
    let (mut f, root) = bundle_fixture("pedal-current-key-pressure-257");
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
            "pedal chase after frame 12456 needs at least 257 events; SDK capacity is 256"
                .to_owned(),
        ),
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    play_to(&f, proc, 2);
    assert_eq!(tape(&f), Vec::<Rec>::new());
}

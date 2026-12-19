use super::*;
use ObservedMidi::{Cc, Off, On};
use ruviform_media_core::MidiValue;
use synvelis_player::midi::smpte::{NoteRefusal, SmptePlaybackError, compile_smpte_note_clip};

fn format_zero(events: &[Vec<u8>]) -> Vec<u8> {
    // 25 fps x 40 ticks/frame = 1 ms/tick; the App runs at 48 kHz.
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01\xe7\x28".to_vec();
    bytes.extend(mtrk(events));
    bytes
}

fn cc(channel: u8, number: u8, value: u8) -> ObservedMidi {
    Cc(channel, number, MidiValue::from_u7(value))
}

fn assert_note_only_playback_unchanged(f: &Fixture, clip: ClipId, bytes: &[u8]) {
    assert!(matches!(
        compile_smpte_note_clip(
            f.app.workspace().session().project(),
            clip,
            bytes,
            NonZeroU32::new(48_000).unwrap(),
        ),
        Err(SmptePlaybackError::Record {
            track: 0,
            ordinal: 0,
            reason: NoteRefusal::UnsupportedMessage,
        })
    ));
}

#[test]
fn authored_volume_and_pan_keep_native_order_and_chase_existing_node_state() {
    let (mut f, root) = bundle_fixture("smpte-absolute-controllers");
    let bytes = format_zero(&[
        ev(10, &[0xb2, 7, 20]),
        ev(0, &note_on(2, 71, 90)),
        ev(0, &[0xb2, 10, 46]),
        ev(10, &[0xb2, 10, 96]),
        ev(5, &[0xb2, 7, 115]),
        ev(0, &[0xb2, 7, 111]),
        ev(75, &note_off(2, 71, 0)),
        ev(0, &eot()),
    ]);
    let (source, _) = register(&mut f, &root, &bytes);
    let (track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    let clip = place(&mut f, track, lane, source, &bytes, 120);
    f.app.project_save().unwrap();
    f.app.project_reload().unwrap();
    assert_note_only_playback_unchanged(&f, clip, &bytes);
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    expect(&f, clip, SmpteClipDelivery::Staged(processor));
    assert_eq!(
        f.app.capabilities()["midi"]["smpte_lane_clip"]["supported_control_changes"],
        serde_json::json!([7, 10])
    );
    let instances = f.instances.as_ref().unwrap();
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    f.engine
        .control_apply_transport(
            f.app.workspace().session().project(),
            processor,
            &[
                TransportApplicationCommand::SetLoop {
                    start: BeatPoint::new(1, 25).unwrap(), // 960
                    end: BeatPoint::new(2, 25).unwrap(),   // 1920
                },
                TransportApplicationCommand::Play,
            ],
            None,
        )
        .unwrap();
    f.engine.run(8, PumpPolicy::Every(1)).unwrap();
    let looped = delivered(instances, 0);
    // 120 + 10*48 = 600. Equal-frame events remain in original wire order.
    assert_eq!(at(&looped, 600), [cc(2, 7, 20), On(2, 71), cc(2, 10, 46)]);
    assert_eq!(at(&looped, 1_320), [cc(2, 7, 115), cc(2, 7, 111)]);
    // Loop rewinds behind both edits: no future values and no retained note.
    assert_eq!(
        at(&looped, 960),
        [Off(2, 71), cc(2, 10, 46), cc(2, 7, 20), On(2, 71)]
    );

    control(&f, processor, TransportApplicationCommand::ClearLoop);
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    let before = delivered(instances, 0).len();
    control(
        &f,
        processor,
        TransportApplicationCommand::Seek(BeatPoint::new(11, 200).unwrap()),
    );
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    let exact = delivered(instances, 0);
    // At 1320, the two authored volume messages own CC7: no stale chased
    // CC7=20 and no duplicate of either exact-frame message. CC10 is chased.
    assert_eq!(
        at(&exact[before..], 1_320),
        [
            Off(2, 71),
            cc(2, 10, 96),
            On(2, 71),
            cc(2, 7, 115),
            cc(2, 7, 111)
        ]
    );

    control(
        &f,
        processor,
        TransportApplicationCommand::Seek(BeatPoint::new(1, 16).unwrap()),
    );
    f.engine.run(1, PumpPolicy::Every(1)).unwrap();
    let sought = delivered(instances, 0);
    assert_eq!(
        at(&sought[exact.len()..], 1_500),
        [Off(2, 71), cc(2, 7, 111), cc(2, 10, 96), On(2, 71)]
    );
    control(&f, processor, TransportApplicationCommand::Stop);
    f.engine.run(3, PumpPolicy::Every(1)).unwrap();
    let stopped = delivered(instances, 0);
    let tail = &stopped[sought.len()..];
    assert_eq!(at(tail, 0), [Off(2, 71)]);
    assert_eq!(
        tail.len(),
        1,
        "Stop releases notes, not fabricated CC resets"
    );
}

#[test]
fn absolute_controller_only_channel_cannot_override_metrical_owned_channel() {
    let (mut f, root) = bundle_fixture("smpte-absolute-controller-overlap");
    let bytes = format_zero(&[
        ev(10, &[0xb0, 10, 45]),
        ev(0, &note_on(2, 71, 90)),
        ev(10, &note_off(2, 71, 0)),
        ev(0, &eot()),
    ]);
    let (source, _) = register(&mut f, &root, &bytes);
    let metrical = import_midi(&mut f, &metrical_with_chase(0));
    let (track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    let clip = place(&mut f, track, lane, source, &bytes, 120);
    let metrical_clip = add_midi_clip(&mut f, lane, metrical, 24, 96);
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    expect(
        &f,
        clip,
        SmpteClipDelivery::Unsupported(SmpteUnsupported::MixedMetricalAndAbsolute),
    );
    assert_eq!(evidence(&f)[0].clip_id, metrical_clip);
    assert_eq!(
        evidence(&f)[0].delivery,
        MidiClipDelivery::Staged(processor)
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(13, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);
    assert_eq!(at(&log, 600), [cc(0, 7, 20), On(0, 60), On(0, 64)]);
    assert_eq!(at(&log, 3_000), [cc(0, 123, 0)]);
    assert!(log.iter().all(|rec| rec.event.channel.get() == 0));
}

#[test]
fn unsupported_messages_reject_the_whole_clip_not_just_the_record() {
    for (name, record) in [
        ("sustain", &[0xb2, 64, 127][..]),
        ("channel-mode", &[0xb2, 123, 0][..]),
        ("program", &[0xc2, 1][..]),
        ("sysex", &[0xf0, 2, 0x43, 0xf7][..]),
        ("midi-port", &[0xff, 0x21, 1, 1][..]),
    ] {
        let (mut f, root) = bundle_fixture(&format!("smpte-no-{name}"));
        let bytes = format_zero(&[
            ev(10, &[0xb2, 7, 20]),
            ev(0, &note_on(2, 71, 90)),
            ev(0, record),
            ev(10, &note_off(2, 71, 0)),
            ev(0, &eot()),
        ]);
        let (source, _) = register(&mut f, &root, &bytes);
        let (track, strip, lane) = add_track_strip(&mut f);
        let processor = insert_instrument(&mut f, strip);
        let clip = place(&mut f, track, lane, source, &bytes, 120);
        bind_instrument_host(&mut f, processor);
        attach_and_rebuild(&mut f);
        expect(
            &f,
            clip,
            SmpteClipDelivery::Unsupported(SmpteUnsupported::NonNoteRecord {
                track: 0,
                ordinal: 2,
            }),
        );
        f.engine.run(2, PumpPolicy::Every(1)).unwrap();
        apply_play(&f, processor);
        f.engine.run(6, PumpPolicy::Every(1)).unwrap();
        assert_eq!(delivered(f.instances.as_ref().unwrap(), 0), [] as [Rec; 0]);
    }
}

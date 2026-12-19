use super::*;
use ObservedMidi::{Off, On};

fn polyphonic_smf(channel: u8, notes: u8, onset: u64) -> Vec<u8> {
    // 25 fps × 40 ticks/frame. Each wire key starts at 'onset' and
    // remains active for exactly 100 native ticks.
    let mut body = Vec::new();
    for key in 0..notes {
        body.push(ev(
            if key == 0 { onset } else { 0 },
            &note_on(channel, key, 90),
        ));
    }
    for key in 0..notes {
        body.push(ev(
            if key == 0 { 100 } else { 0 },
            &note_off(channel, key, 0),
        ));
    }
    body.push(ev(0, &eot()));
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01\xe7\x28".to_vec();
    bytes.extend(mtrk(&body));
    bytes
}

struct LedgerFixture {
    f: Fixture,
    lane: LaneId,
    processor: ProcessorId,
    clips: [ClipId; 2],
}

fn cohort(name: &str, second_notes: u8, second_onset: u64) -> LedgerFixture {
    let (mut f, root) = bundle_fixture(name);
    let first = polyphonic_smf(4, 64, 10);
    let second = polyphonic_smf(2, second_notes, second_onset);
    let (source_a, _) = register(&mut f, &root, &first);
    let (source_b, _) = register(&mut f, &root, &second);
    let (track, strip, lane) = add_track_strip(&mut f);
    let second_lane = add_lane(&mut f, track);
    let processor = insert_instrument(&mut f, strip);
    let clips = [
        place(&mut f, track, lane, source_a, &first, 120),
        place(&mut f, track, second_lane, source_b, &second, 120),
    ];
    bind_instrument_host(&mut f, processor);
    attach_and_rebuild(&mut f);
    LedgerFixture {
        f,
        lane,
        processor,
        clips,
    }
}

fn overflow() -> SmpteClipDelivery {
    // Independently pinned threshold for this RF node and independently
    // projected event frame 120 + 10*48; no production constant used.
    SmpteClipDelivery::Unsupported(SmpteUnsupported::NoteLedgerCapacity {
        frame: 600,
        limit: 128,
    })
}

#[test]
fn voiced_boundary_passes_then_mixed_129th_refuses_absolute_cohort_without_dropping_ppqn() {
    let LedgerFixture {
        mut f,
        processor,
        clips,
        lane,
    } = cohort("smpte-budget-with-ppqn", 64, 10);
    assert_eq!(
        f.engine.smpte_clip_evidence(),
        clips.map(|clip| evidence_for(clip, SmpteClipDelivery::Staged(processor)))
    );
    let instances = Arc::clone(f.instances.as_ref().unwrap());
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(4, PumpPolicy::Every(1)).unwrap();
    let expected: Vec<_> = [4, 2]
        .into_iter()
        .flat_map(|ch| (0..64).map(move |k| On(ch, k)))
        .collect();
    let before_stop = delivered(&instances, 0);
    assert_eq!(at(&before_stop, 600), expected);
    assert_eq!(before_stop.len(), 128, "no note was evicted at capacity");
    control(&f, processor, TransportApplicationCommand::Stop);
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    let stopped = delivered(&instances, 0);
    let mut released = at(&stopped[before_stop.len()..], 0);
    let mut expected: Vec<_> = [2, 4]
        .into_iter()
        .flat_map(|ch| (0..64).map(move |k| Off(ch, k)))
        .collect();
    let channel_key = |note: &ObservedMidi| match note {
        Off(ch, key) => (*ch, *key),
        _ => panic!("not a stop release: {note:?}"),
    };
    released.sort_unstable_by_key(channel_key);
    expected.sort_unstable_by_key(channel_key);
    assert_eq!(released, expected, "Stop releases every sounding key");

    // This separate PPQN lane source has a single channel-0 onset at
    // frame 600. In isolation it fits, but the ordered mixed plan earns
    // a true 129th simultaneous note and cannot publish either SMPTE clip.
    let source = import_midi(&mut f, &note_smf(99, 50));
    let metrical = add_midi_clip(&mut f, lane, source, 24, 96);
    f.app
        .workspace_mut()
        .session_mut()
        .notify_committed_change();
    assert_eq!(
        f.engine.smpte_clip_evidence(),
        clips.map(|clip| evidence_for(clip, overflow()))
    );
    assert_eq!(evidence(&f)[0].clip_id, metrical);
    assert_eq!(
        evidence(&f)[0].delivery,
        MidiClipDelivery::Staged(processor)
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(14, PumpPolicy::Every(1)).unwrap();
    // A committed revision can vend a fresh plugin instance. Observe all
    // post-edit callbacks, including any stale absolute notes on the old
    // instance; do not mistake the old instance's empty tail for no PPQN.
    let tail: Vec<_> = instances
        .lock()
        .unwrap()
        .iter()
        .enumerate()
        .flat_map(|(index, tape)| {
            let tape = tape.lock().unwrap();
            let consumed = if index == 0 { stopped.len() } else { 0 };
            tape[consumed..].to_vec()
        })
        .collect();
    assert_eq!(at(&tail, 600), [On(0, 99)], "{tail:?}");
    assert_eq!(at(&tail, 1_850), [Off(0, 99)], "{tail:?}");
    assert!(
        tail.iter().all(|rec| rec.event.channel.get() == 0),
        "{tail:?}"
    );
}

#[test]
fn overlapping_absolute_cohort_is_not_partially_published_at_129_notes() {
    let LedgerFixture {
        f,
        processor,
        clips,
        ..
    } = cohort("smpte-budget-overlap", 65, 10);
    assert_eq!(
        f.engine.smpte_clip_evidence(),
        clips.map(|clip| evidence_for(clip, overflow()))
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(6, PumpPolicy::Every(1)).unwrap();
    assert_eq!(delivered(f.instances.as_ref().unwrap(), 0), [] as [Rec; 0]);
}

#[test]
fn non_overlapping_129_note_sequence_is_admitted() {
    let LedgerFixture {
        f,
        processor,
        clips,
        ..
    } = cohort("smpte-budget-non-overlap", 65, 111);
    assert_eq!(
        f.engine.smpte_clip_evidence(),
        clips.map(|clip| evidence_for(clip, SmpteClipDelivery::Staged(processor)))
    );
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(44, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);
    for (frame, channel, count, on) in [
        (600, 4, 64, true),
        (5_400, 4, 64, false),
        (5_448, 2, 65, true),
        (10_248, 2, 65, false),
    ] {
        let expected: Vec<_> = (0..count)
            .map(|key| {
                if on {
                    On(channel, key)
                } else {
                    Off(channel, key)
                }
            })
            .collect();
        assert_eq!(at(&log, frame), expected);
    }
    assert_eq!(log.len(), 258, "no synthetic early releases");
}

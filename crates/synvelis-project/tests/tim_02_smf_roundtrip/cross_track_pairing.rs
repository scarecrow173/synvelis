use super::*;

fn overlapping_tracks(second_channel: u8, first_end: u64, second_end: u64) -> Vec<u8> {
    smf_file(
        1,
        480,
        &[
            mtrk(&[
                ev(0, &note_on(0, 60, 40)),
                ev(first_end, &note_off(0, 60, 55)),
                ev(0, &eot()),
            ]),
            mtrk(&[
                ev(10, &note_on(second_channel, 60, 90)),
                ev(second_end - 10, &note_off(second_channel, 60, 65)),
                ev(0, &eot()),
            ]),
        ],
    )
}

// Actual Format 1 import, identity export and Format 0 merge.
fn flatten(bytes: &[u8], division: u32) -> (Vec<SmfNoteSpec>, Vec<SmfNoteSpec>) {
    let mut controller = controller();
    let (original, source) = import_doc(&mut controller, bytes);
    assert_eq!(
        export(controller.live(), &source, SmfFormat::Format1, 480).bytes,
        bytes
    );
    assert!(matches!(division, 480 | 240));
    let divisor = i64::from(480 / division);
    let mut expected = original.paired_notes().unwrap();
    for note in &mut expected {
        // All fixture endpoints are even: this is an independent exact
        // division oracle, not the exporter rescale implementation.
        note.start = MidiTick::new(note.start.value() / divisor).unwrap();
        note.len = MidiTick::new(note.len.value() / divisor).unwrap();
    }
    let file = export(controller.live(), &source, SmfFormat::Format0, division);
    assert_eq!(file.report.exact_count, file.report.event_count);
    assert_eq!(file.report.rounded_count, 0);
    let (merged, reparsed, source) = reimport(&file.bytes);
    assert_eq!(reparsed.format, SmfFormat::Format0);
    assert_eq!(reparsed.tracks.len(), 1);
    let expected_events = event_multiset(&original)
        .into_iter()
        .map(|(tick, event)| (tick / divisor, event))
        .collect::<Vec<_>>();
    assert_eq!(event_multiset(&reparsed), expected_events);
    let actual = reparsed.paired_notes().unwrap();
    let mut projected = actual
        .iter()
        .map(|note| {
            (
                note.key,
                note.velocity,
                note.start.value(),
                note.len.value(),
            )
        })
        .collect::<Vec<_>>();
    projected.sort_unstable();
    assert_eq!(note_tuples(&merged.live().midi_sources[&source]), projected);
    (expected, actual)
}

fn require_unrepresentable(bytes: &[u8], expected: &[(u8, u8, i64, i64)]) {
    let mut controller = controller();
    let (document, source) = import_doc(&mut controller, bytes);
    assert_eq!(
        note_tuples(&controller.live().midi_sources[&source]),
        expected
    );
    let before = controller.live().clone();
    let revision = controller.live_revision();
    for division in [480, 240] {
        let result = export_smf(
            controller.live(),
            &source,
            &SmfExportOptions {
                format: SmfFormat::Format0,
                division,
            },
        );
        let Err(SmfError::Unsupported { detail }) = result else {
            panic!("unrepresentable Format 0 note pairing must be rejected: {result:?}");
        };
        assert!(detail.contains("export Format 1 instead"));
        assert_eq!(controller.live(), &before);
        assert_eq!(controller.live_revision(), revision);
    }
    let original = export(controller.live(), &source, SmfFormat::Format1, 480);
    assert_eq!(original.bytes, bytes);
    assert_eq!(parse_smf(&original.bytes).unwrap(), document);
}

#[test]
fn nested_same_channel_keys_refuse_unrepresentable_format0_merge() {
    require_unrepresentable(
        &overlapping_tracks(0, 100, 20),
        &[(60, 40, 0, 100), (60, 90, 10, 10)],
    );
}

#[test]
fn unrelated_unmatched_note_off_cannot_steal_another_tracks_note_on() {
    let bytes = smf_file(
        1,
        480,
        &[
            mtrk(&[
                ev(0, &note_on(0, 60, 40)),
                ev(100, &note_off(0, 60, 55)),
                ev(0, &eot()),
            ]),
            mtrk(&[ev(20, &note_off(0, 60, 65)), ev(0, &eot())]),
        ],
    );
    require_unrepresentable(&bytes, &[(60, 40, 0, 100)]);
}

#[test]
fn fifo_compatible_overlap_and_independent_channels_keep_projection() {
    for (channel, first_end, second_end) in [(0, 20, 30), (1, 100, 20)] {
        for division in [480, 240] {
            let (expected, actual) = flatten(
                &overlapping_tracks(channel, first_end, second_end),
                division,
            );
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn rounding_can_make_nested_source_track_pairing_representable() {
    // The releases occur at different native ticks, but coincide on
    // the lower output grid. Compare projection at the requested
    // resolution, not an overly conservative source-overlap rule.
    let bytes = smf_file(
        1,
        480,
        &[
            mtrk(&[
                ev(0, &note_on(0, 60, 40)),
                ev(6, &note_off(0, 60, 55)),
                ev(0, &eot()),
            ]),
            mtrk(&[
                ev(1, &note_on(0, 60, 90)),
                ev(4, &note_off(0, 60, 65)),
                ev(0, &eot()),
            ]),
        ],
    );
    let mut controller = controller();
    let (_, source) = import_doc(&mut controller, &bytes);
    assert_eq!(
        note_tuples(&controller.live().midi_sources[&source]),
        [(60, 40, 0, 6), (60, 90, 1, 4)]
    );
    let before = controller.live().clone();
    let revision = controller.live_revision();
    let full = export_smf(
        controller.live(),
        &source,
        &SmfExportOptions {
            format: SmfFormat::Format0,
            division: 480,
        },
    );
    assert!(matches!(full, Err(SmfError::Unsupported { .. })));

    let rounded = export(controller.live(), &source, SmfFormat::Format0, 240);
    assert_eq!(rounded.report.event_count, 6);
    assert_eq!(rounded.report.exact_count, 3);
    assert_eq!(rounded.report.rounded_count, 3);
    assert_eq!(rounded.report.max_error, SmfRational::new(1, 2));
    let (reloaded, reparsed, source2) = reimport(&rounded.bytes);
    assert_eq!(
        note_tuples(&reloaded.live().midi_sources[&source2]),
        [(60, 40, 0, 3), (60, 90, 1, 2)]
    );
    let rows = reparsed.tracks[0]
        .events
        .iter()
        .filter_map(|event| match event.kind {
            SmfEventKind::NoteOn {
                channel,
                key,
                velocity,
            } => Some((event.tick.value(), 0x90, channel, key, velocity)),
            SmfEventKind::NoteOff {
                channel,
                key,
                velocity,
            } => Some((event.tick.value(), 0x80, channel, key, velocity)),
            _ => None,
        })
        .collect::<Vec<_>>();
    // Same output tick 3: preserve the original release chronology,
    // rather than swapping raw off velocities to manufacture pairing.
    assert_eq!(
        rows,
        [
            (0, 0x90, 0, 60, 40),
            (1, 0x90, 0, 60, 90),
            (3, 0x80, 0, 60, 65),
            (3, 0x80, 0, 60, 55)
        ]
    );
    assert_eq!(controller.live(), &before);
    assert_eq!(controller.live_revision(), revision);
    assert_eq!(
        export(controller.live(), &source, SmfFormat::Format1, 480).bytes,
        bytes
    );
}

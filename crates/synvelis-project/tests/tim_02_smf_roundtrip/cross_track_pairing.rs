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
fn flatten(bytes: &[u8]) -> (Vec<SmfNoteSpec>, Vec<SmfNoteSpec>) {
    let mut controller = controller();
    let (original, source) = import_doc(&mut controller, bytes);
    assert_eq!(
        export(controller.live(), &source, SmfFormat::Format1, 480).bytes,
        bytes
    );
    let expected = original.paired_notes().unwrap();
    let file = export(controller.live(), &source, SmfFormat::Format0, 480);
    assert_eq!(file.report.exact_count, file.report.event_count);
    assert_eq!(file.report.rounded_count, 0);
    let (merged, reparsed, source) = reimport(&file.bytes);
    assert_eq!(reparsed.format, SmfFormat::Format0);
    assert_eq!(reparsed.tracks.len(), 1);
    assert_eq!(event_multiset(&reparsed), event_multiset(&original));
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

#[test]
fn nested_same_channel_keys_have_cross_track_pairing_fidelity() {
    let (expected, actual) = flatten(&overlapping_tracks(0, 100, 20));
    let shape = |notes: &[SmfNoteSpec]| {
        notes
            .iter()
            .map(|note| {
                (
                    note.channel,
                    note.velocity,
                    note.start.value(),
                    note.len.value(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(shape(&expected), [(0, 40, 0, 100), (0, 90, 10, 10)]);
    // If this assertion fails, all wire chronology above remained exact
    // but the positive note projection changed after actual file reimport.
    assert_eq!(
        shape(&actual),
        shape(&expected),
        "Format 0 raw merge cannot preserve nested same-channel/key source-track pairing"
    );
}

#[test]
fn fifo_compatible_overlap_and_independent_channels_keep_projection() {
    for (channel, first_end, second_end) in [(0, 20, 30), (1, 100, 20)] {
        let (expected, actual) = flatten(&overlapping_tracks(channel, first_end, second_end));
        assert_eq!(actual, expected);
    }
}

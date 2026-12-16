//! Source-native SMF provenance and absolute placement (#129), not playback.

use ruviform_io_smf::{ErrorKind, EventKind, Limit, SmfLimits};
use synvelis_project::{
    ClipExtent, Command, CounterIdGenerator, MediaDuration, MediaTimeValue, Project,
    ProjectController, ProjectId, ProjectOp, SmfError, SmfExportOptions, SmfFormat, TimeAnchor,
    export_smf, parse_smf,
    smf::native_preview::{NativeSmfError, NativeSmfPreview, NativeSmfSelection},
};

const LIMITS: SmfLimits = SmfLimits {
    input_bytes: 1024,
    chunks: 8,
    tracks: 4,
    events: 32,
    payload_bytes: 32,
    output_bytes: 1024,
};

const FIRST: &[u8] = &[
    0, 0xff, 0x51, 3, 0x0f, 0x42, 0x40, // Tempo 60 BPM, ignored for SMPTE.
    0, 0xff, 0x54, 5, 0x01, 0, 0, 0, 0, // Original SMPTE Offset, not an anchor.
    0, 0x90, 60, 80, // Note on.
    0x92, 0x60, 0x80, 60, 0, // Note off at native tick 2400.
    0, 0xff, 0x2f, 0, // End at native tick 2400.
];
const SECOND: &[u8] = &[
    0, 0xff, 0x51, 3, 0x07, 0xa1, 0x20, // Different tempo: 120 BPM.
    0, 0x90, 64, 80, 0x83, 0x60, 0x80, 64, 0, // Note off at native tick 480.
    0, 0xff, 0x2f, 0,
];

fn chunk(out: &mut Vec<u8>, tag: [u8; 4], payload: &[u8]) {
    out.extend(tag);
    out.extend(u32::try_from(payload.len()).unwrap().to_be_bytes());
    out.extend(payload);
}

fn smf(format: u16, division: u16, tracks: &[&[u8]]) -> Vec<u8> {
    let mut header = Vec::new();
    header.extend(format.to_be_bytes());
    header.extend(u16::try_from(tracks.len()).unwrap().to_be_bytes());
    header.extend(division.to_be_bytes());
    header.extend(b"sv"); // Nonstandard MThd extension, retained raw.
    let mut bytes = Vec::new();
    chunk(&mut bytes, *b"MThd", &header);
    for track in tracks {
        chunk(&mut bytes, *b"note", b"opaque");
        chunk(&mut bytes, *b"MTrk", track);
    }
    bytes
}

fn anchor() -> MediaTimeValue {
    MediaTimeValue::new(-137, 1, 1000).unwrap()
}

#[test]
fn smf_native_format2_selects_independent_tracks_and_keeps_original_whole() {
    let bytes = smf(2, 0xe350, &[FIRST, SECOND]);
    let source = NativeSmfPreview::parse(&bytes, LIMITS).unwrap();
    assert_eq!(source.format(), 2);
    assert_eq!(source.division().to_raw(), 0xe350);
    assert_eq!(source.track_count(), 2);
    assert_eq!(
        source.absolute_placement(NativeSmfSelection::Synchronous, anchor()),
        Err(NativeSmfError::IndependentSelectionRequired),
    );
    // Format 2 track 1 isn't the file-order chunk at index 1 (opaque chunks).
    for (track, end, frames) in [(0, 2400, 48_048), (1, 480, 9_609)] {
        let selection = NativeSmfSelection::Independent(track);
        let preview = source.absolute_placement(selection, anchor()).unwrap();
        let exact = MediaDuration::new(end, 1001, 2_400_000).unwrap();
        assert_eq!(preview.selection, selection);
        assert_eq!(preview.native_end.value(), end);
        assert_eq!(preview.placement.anchor, TimeAnchor::Absolute(anchor()));
        assert_eq!(preview.placement.extent, ClipExtent::Absolute(exact));
        // Floor is the existing explicit duration-to-engine projection,
        // not a hidden rounding inside the placement preview.
        assert_eq!(exact.frames_at(48_000), frames);
    }
    assert_eq!(
        source.absolute_placement(NativeSmfSelection::Independent(2), anchor()),
        Err(NativeSmfError::TrackNotFound(2)),
    );
    let original = source.export_original(LIMITS).unwrap();
    assert_eq!(original, bytes);
    let reimported = NativeSmfPreview::parse(&original, LIMITS).unwrap();
    assert_eq!(reimported.division(), source.division());
    assert_eq!(reimported.track_count(), source.track_count());
    assert_eq!(
        reimported.absolute_placement(NativeSmfSelection::Independent(1), anchor()),
        source.absolute_placement(NativeSmfSelection::Independent(1), anchor()),
    );
}

#[test]
fn smf_native_synchronous_placement_is_tempo_independent_at_all_four_rates() {
    for (division, num, den, frames) in [
        (0xe850, 1, 1920, 60_000),
        (0xe750, 1, 2000, 57_600),
        (0xe350, 1001, 2_400_000, 48_048),
        (0xe250, 1, 2400, 48_000),
    ] {
        // Track 1 is longest, proving synchronous span isn't just track 0.
        let bytes = smf(1, division, &[SECOND, FIRST]);
        let source = NativeSmfPreview::parse(&bytes, LIMITS).unwrap();
        assert_eq!(source.division().to_raw(), division);
        let preview = source
            .absolute_placement(NativeSmfSelection::Synchronous, anchor())
            .unwrap();
        assert_eq!(preview.placement.anchor, TimeAnchor::Absolute(anchor()));
        assert_eq!(preview.native_end.value(), 2400);
        let duration = MediaDuration::new(2400, num, den).unwrap();
        assert_eq!(preview.placement.extent, ClipExtent::Absolute(duration));
        assert_eq!(duration.frames_at(48_000), frames);
        assert_eq!(
            source.absolute_placement(NativeSmfSelection::Independent(0), anchor()),
            Err(NativeSmfError::SynchronousSelectionRequired),
        );
        // Legacy project path must keep refusing implicit PPQN conversion.
        assert!(matches!(
            parse_smf(&bytes),
            Err(SmfError::Unsupported { .. })
        ));
    }
}

#[test]
fn smf_native_metrical_format2_is_preserved_but_not_assigned_an_absolute_clock() {
    let bytes = smf(2, 480, &[FIRST, SECOND]);
    let source = NativeSmfPreview::parse(&bytes, LIMITS).unwrap();
    assert_eq!(source.format(), 2);
    assert_eq!(source.division().to_raw(), 480);
    assert_eq!(
        source.absolute_placement(NativeSmfSelection::Independent(0), anchor()),
        Err(NativeSmfError::MetricalPlacementUnsupported),
    );
    assert_eq!(source.export_original(LIMITS).unwrap(), bytes);
    assert!(matches!(
        parse_smf(&bytes),
        Err(SmfError::Unsupported { .. })
    ));
}

#[test]
fn smf_native_keeps_zero_length_but_refuses_empty_placement_and_bad_limits() {
    let bytes = smf(0, 0xe350, &[&[0, 0xff, 0x2f, 0]]);
    let source = NativeSmfPreview::parse(&bytes, LIMITS).unwrap();
    assert_eq!(
        source.absolute_placement(NativeSmfSelection::Synchronous, anchor()),
        Err(NativeSmfError::EmptyPlacement),
    );
    assert_eq!(source.export_original(LIMITS).unwrap(), bytes);
    let output_budget = SmfLimits {
        output_bytes: bytes.len() - 1,
        ..LIMITS
    };
    let NativeSmfError::Codec(error) = source.export_original(output_budget).unwrap_err() else {
        panic!("upstream limit must be preserved");
    };
    assert_eq!(error.kind, ErrorKind::Limit(Limit::Output));
    let invalid = smf(0, 0xe300, &[FIRST]); // zero ticks/frame
    let NativeSmfError::Codec(error) = NativeSmfPreview::parse(&invalid, LIMITS).unwrap_err()
    else {
        panic!("invalid SMPTE division is a strict codec failure");
    };
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(error.offset, 12);
}

#[test]
fn smf_native_does_not_route_legacy_running_status_through_strict_parser() {
    let bytes = smf(
        0,
        480,
        &[&[
            0, 0x90, 60, 80, // establishes running 0x90
            0, 0xff, 3, 1, b'x', 1, 60, 0, // running NoteOn with velocity zero after meta
            0, 0xff, 0x2f, 0,
        ]],
    );
    let document = parse_smf(&bytes).unwrap();
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(1), "legacy after FF"),
        Box::new(CounterIdGenerator::new(1)),
    );
    c.apply(Command {
        expected_revision: c.live_revision(),
        op: ProjectOp::ImportMidiSmf { document },
    })
    .unwrap();
    let source = c.live().midi_sources.keys().next().unwrap();
    let options = SmfExportOptions {
        format: SmfFormat::Format0,
        division: 480,
    };
    assert_eq!(export_smf(c.live(), source, &options).unwrap().bytes, bytes);
    let NativeSmfError::Codec(error) = NativeSmfPreview::parse(&bytes, LIMITS).unwrap_err() else {
        panic!("this legacy file must not silently pass through strict RF decoding");
    };
    assert_eq!(error.kind, ErrorKind::Malformed);
}

#[test]
fn smf_native_timing_plan_keeps_drop_frame_elapsed_preroll_and_delayed_eot_exact() {
    const LONG: &[u8] = &[
        0, 0xff, 0x51, 3, 0x0f, 0x42, 0x40, // Tempo ignores this clock.
        0, 0xff, 0x54, 5, 0x41, 0, 0, 0, 0, // -29 SMPTE label, not Project origin.
        0, 0x90, 60, 80, // native zero
        0xff, 0xff, 0xff, 0x7f, 0x80, 60, 0, // max SMF delta: 2^28 - 1
        0, 0xf0, 2, 0x7d, 0xf7, // retained SysEx, not dispatched
        1, 0xff, 0x2f, 0, // end is later than the final MIDI payload
    ];
    let bytes = smf(2, 0xe350, &[SECOND, LONG]); // 80 ticks/frame at 30000/1001
    let source = NativeSmfPreview::parse(&bytes, LIMITS).unwrap();
    let preroll = MediaTimeValue::new(-1, 1, 44_100).unwrap();
    let selection = NativeSmfSelection::Independent(1);
    let plan = source.absolute_event_plan(selection, preroll, 6).unwrap();
    assert_eq!(plan.placement().selection, selection);
    assert_eq!(
        plan.placement().placement.anchor,
        TimeAnchor::Absolute(preroll)
    );
    assert_eq!(plan.placement().native_end.value(), 268_435_456);
    assert_eq!(
        plan.placement().placement.extent,
        ClipExtent::Absolute(MediaDuration::new(268_435_456, 1001, 2_400_000).unwrap()),
    );
    assert_eq!(
        plan.events()
            .iter()
            .map(|e| (e.track, e.ordinal, e.native_tick.value()))
            .collect::<Vec<_>>(),
        [
            (1, 0, 0),
            (1, 1, 0),
            (1, 2, 0),
            (1, 3, 268_435_455),
            (1, 4, 268_435_455),
            (1, 5, 268_435_456)
        ],
    );
    assert_eq!(
        plan.events()[3].elapsed,
        MediaDuration::new(268_435_455, 1001, 2_400_000).unwrap(),
    );
    assert_eq!(
        plan.events()[5].elapsed,
        MediaDuration::new(268_435_456, 1001, 2_400_000).unwrap(),
    );
    assert_eq!(
        plan.events()[0].kind,
        EventKind::Meta {
            tag: 0x51,
            payload: &[0x0f, 0x42, 0x40]
        }
    );
    assert_eq!(
        plan.events()[1].kind,
        EventKind::Meta {
            tag: 0x54,
            payload: &[0x41, 0, 0, 0, 0]
        }
    );
    assert_eq!(
        plan.events()[4].kind,
        EventKind::SysEx {
            status: 0xf0,
            payload: &[0x7d, 0xf7]
        }
    );
    assert_eq!(
        plan.events()[5].kind,
        EventKind::Meta {
            tag: 0x2f,
            payload: &[]
        }
    );
    assert_eq!(
        source.absolute_event_plan(selection, preroll, 5),
        Err(NativeSmfError::EventBudget {
            limit: 5,
            required: 6
        }),
    );
    // Original export still retains the unselected independent track.
    let original = source.export_original(LIMITS).unwrap();
    assert_eq!(original, bytes);
    let reimport = NativeSmfPreview::parse(&original, LIMITS).unwrap();
    assert_eq!(
        reimport.absolute_event_plan(selection, preroll, 6).unwrap(),
        plan
    );
    let other = reimport
        .absolute_event_plan(NativeSmfSelection::Independent(0), preroll, 4)
        .unwrap();
    assert_eq!(other.placement().native_end.value(), 480);
    assert!(other.events().iter().all(|e| e.track == 0));
}

#[test]
fn smf_native_timing_plan_stably_orders_synchronous_tracks_with_same_tick_ties() {
    const TRACK0: &[u8] = &[
        0, 0x90, 60, 80, 1, 0x80, 60, 0, 0, 0x90, 60, 80, 2, 0xff, 0x2f, 0,
    ];
    const TRACK1: &[u8] = &[0, 0x90, 64, 80, 1, 0x80, 64, 0, 0, 0xff, 0x2f, 0];
    let bytes = smf(1, 0xe250, &[TRACK0, TRACK1]);
    let source = NativeSmfPreview::parse(&bytes, LIMITS).unwrap();
    let plan = source
        .absolute_event_plan(NativeSmfSelection::Synchronous, anchor(), 7)
        .unwrap();
    assert_eq!(
        plan.events()
            .iter()
            .map(|e| (e.native_tick.value(), e.track, e.ordinal))
            .collect::<Vec<_>>(),
        [
            (0, 0, 0),
            (0, 1, 0),
            (1, 0, 1),
            (1, 0, 2),
            (1, 1, 1),
            (1, 1, 2),
            (3, 0, 3)
        ],
    );
    assert_eq!(
        plan.events().iter().map(|e| e.elapsed).collect::<Vec<_>>(),
        [0, 0, 1, 1, 1, 1, 3].map(|t| MediaDuration::new(t, 1, 2400).unwrap()),
    );
    assert_eq!(
        plan.events()[2].kind,
        EventKind::Channel {
            status: 0x80,
            data: &[60, 0]
        }
    );
    assert_eq!(
        plan.events()[3].kind,
        EventKind::Channel {
            status: 0x90,
            data: &[60, 80]
        }
    );
    assert_eq!(plan.placement().native_end.value(), 3);
    assert_eq!(
        source.absolute_event_plan(NativeSmfSelection::Independent(0), anchor(), 7),
        Err(NativeSmfError::SynchronousSelectionRequired),
    );
}

#[test]
fn smf_native_timing_plan_does_not_guess_selection_or_assign_ppqn_an_absolute_clock() {
    let ppqn = smf(2, 480, &[FIRST, SECOND]);
    let source = NativeSmfPreview::parse(&ppqn, LIMITS).unwrap();
    assert_eq!(
        source.absolute_event_plan(NativeSmfSelection::Independent(0), anchor(), 32),
        Err(NativeSmfError::MetricalPlacementUnsupported),
    );
    assert_eq!(source.export_original(LIMITS).unwrap(), ppqn);
    let smpte = smf(2, 0xe750, &[FIRST, SECOND]);
    let source = NativeSmfPreview::parse(&smpte, LIMITS).unwrap();
    assert_eq!(
        source.absolute_event_plan(NativeSmfSelection::Synchronous, anchor(), 0),
        Err(NativeSmfError::IndependentSelectionRequired),
    );
    assert_eq!(
        source.absolute_event_plan(NativeSmfSelection::Independent(2), anchor(), 0),
        Err(NativeSmfError::TrackNotFound(2)),
    );
    let zero = smf(0, 0xe750, &[&[0, 0xff, 0x2f, 0]]);
    let source = NativeSmfPreview::parse(&zero, LIMITS).unwrap();
    assert_eq!(
        source.absolute_event_plan(NativeSmfSelection::Synchronous, anchor(), 32),
        Err(NativeSmfError::EmptyPlacement),
    );
    assert_eq!(source.export_original(LIMITS).unwrap(), zero);
}

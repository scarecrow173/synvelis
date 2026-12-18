//! Source-native SMF provenance and absolute placement (#129), not playback.

use std::num::NonZeroU32;

use ruviform_io_smf::{ErrorKind, EventKind, Limit, SmfLimits};
use synvelis_project::{
    ClipExtent, Command, ContentDigest, CounterIdGenerator, MediaDuration, MediaTimeValue,
    MidiTick, MusicalTick, PpqnConversionPolicy, Project, ProjectController, ProjectId, ProjectOp,
    ProjectPpqn, ProjectRevision, SmfError, SmfExportOptions, SmfFormat, SnapshotCancel,
    SnapshotError, SnapshotLimits, SnapshotResolver, TimeAnchor, export_smf, parse_smf,
    smf::native_import::{
        MAX_NATIVE_SMF_IMPORT_BYTES, NativeSmfImportOrigin, NativeSmfPrepareError,
        NativeSmfPreparedPlacement, NativeSmfProjectIntent, NativeSmfProjectOrigin,
        NativeSmfProjectPlan, NativeSmfProjectPlanError, PreparedNativeSmfImport,
    },
    smf::native_preview::{
        NativeSmfError, NativeSmfFramePosition, NativeSmfPreview, NativeSmfSelection,
    },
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

#[test]
fn prepare_native_smf_smpte_keeps_raw_extent_and_preroll_separate() {
    let bytes = smf(2, 0xe350, &[SECOND, FIRST]);
    let origin = MediaTimeValue::new(-1, 1, 44_100).unwrap();
    let selection = NativeSmfSelection::Independent(1);
    let prepared = PreparedNativeSmfImport::prepare(
        bytes.clone(),
        selection,
        NativeSmfImportOrigin::Absolute(origin),
    )
    .unwrap();
    assert_eq!(prepared.format(), 2);
    assert_eq!(prepared.division().to_raw(), 0xe350);
    assert_eq!(prepared.selection(), selection);
    assert_eq!(prepared.original_bytes(), bytes);
    assert_eq!(prepared.original_digest(), ContentDigest::sha256(&bytes));
    let NativeSmfPreparedPlacement::Absolute(placement) = prepared.placement() else {
        panic!("SMPTE prep must keep absolute placement");
    };
    assert_eq!(placement.native_end.value(), 2400);
    assert_eq!(placement.placement.anchor, TimeAnchor::Absolute(origin));
    assert_eq!(
        placement.placement.extent,
        ClipExtent::Absolute(MediaDuration::new(2400, 1001, 2_400_000).unwrap())
    );
}

#[test]
fn prepare_native_smf_metrical_format2_never_rescales_native_ticks() {
    let mut selected = SECOND.to_vec();
    let eot_delta = selected.len() - 4;
    selected[eot_delta] = 1; // EOT 481, not the last voice event at 480.
    let bytes = smf(2, 480, &[FIRST, &selected]);
    let origin = MusicalTick::new(-11);
    let selection = NativeSmfSelection::Independent(1);
    let prepared = PreparedNativeSmfImport::prepare(
        bytes.clone(),
        selection,
        NativeSmfImportOrigin::Musical {
            anchor: origin,
            project_ppqn: ProjectPpqn(441),
        },
    )
    .unwrap();
    let NativeSmfPreparedPlacement::Musical {
        anchor,
        project_ppqn,
        source_ppqn,
        native_end,
    } = prepared.placement()
    else {
        panic!("metrical Format 2 keeps both tick contexts");
    };
    assert_eq!(anchor, origin);
    assert_eq!(project_ppqn, ProjectPpqn(441));
    assert_eq!(source_ppqn, 480);
    assert_eq!(native_end.value(), 481);
    assert_ne!(
        (native_end.value() * i64::from(project_ppqn.0)) % i64::from(source_ppqn),
        0
    );
    assert_eq!(prepared.selection(), selection);
    assert_eq!(prepared.original_bytes(), bytes);
    assert_eq!(prepared.original_digest(), ContentDigest::sha256(&bytes));
}

#[test]
fn prepare_native_smf_refuses_wrong_origin_legacy_selection_and_oversized_input() {
    let selection = NativeSmfSelection::Independent(0);
    let musical = NativeSmfImportOrigin::Musical {
        anchor: MusicalTick::new(0),
        project_ppqn: ProjectPpqn(960),
    };
    let absolute = NativeSmfImportOrigin::Absolute(anchor());
    assert_eq!(
        PreparedNativeSmfImport::prepare(smf(2, 480, &[SECOND]), selection, absolute).unwrap_err(),
        NativeSmfPrepareError::MusicalOriginRequired,
    );
    assert_eq!(
        PreparedNativeSmfImport::prepare(smf(2, 0xe250, &[SECOND]), selection, musical)
            .unwrap_err(),
        NativeSmfPrepareError::AbsoluteOriginRequired,
    );
    assert_eq!(
        PreparedNativeSmfImport::prepare(
            smf(0, 480, &[SECOND]),
            NativeSmfSelection::Synchronous,
            musical
        )
        .unwrap_err(),
        NativeSmfPrepareError::Preview(NativeSmfError::LegacyMetrical),
    );
    assert_eq!(
        PreparedNativeSmfImport::prepare(
            smf(2, 480, &[SECOND]),
            selection,
            NativeSmfImportOrigin::Musical {
                anchor: MusicalTick::new(0),
                project_ppqn: ProjectPpqn(0),
            },
        )
        .unwrap_err(),
        NativeSmfPrepareError::InvalidProjectPpqn(0),
    );
    assert_eq!(
        PreparedNativeSmfImport::prepare(
            smf(2, 480, &[SECOND]),
            NativeSmfSelection::Synchronous,
            musical,
        )
        .unwrap_err(),
        NativeSmfPrepareError::Preview(NativeSmfError::IndependentSelectionRequired),
    );
    assert_eq!(
        PreparedNativeSmfImport::prepare(
            smf(2, 480, &[SECOND]),
            NativeSmfSelection::Independent(1),
            musical,
        )
        .unwrap_err(),
        NativeSmfPrepareError::Preview(NativeSmfError::TrackNotFound(1)),
    );
    assert_eq!(
        PreparedNativeSmfImport::prepare(smf(2, 480, &[&[0, 0xff, 0x2f, 0]]), selection, musical,)
            .unwrap_err(),
        NativeSmfPrepareError::Preview(NativeSmfError::EmptyPlacement),
    );
    let err = PreparedNativeSmfImport::prepare(
        vec![0u8; MAX_NATIVE_SMF_IMPORT_BYTES + 1],
        selection,
        absolute,
    )
    .unwrap_err();
    let NativeSmfPrepareError::Preview(NativeSmfError::Codec(err)) = err else {
        panic!("size bound must fail before parsing an invalid header");
    };
    assert_eq!(err.kind, ErrorKind::Limit(Limit::Input));
}

// ---------- Read-only live Project basis, no writer/engine/IO ----------

#[test]
fn native_smf_project_plan_uses_live_ppqn_and_retains_full_original() {
    let mut controller = ProjectController::new(
        Project::new(ProjectId::new(42), "native-smf-plan"),
        Box::new(CounterIdGenerator::new(1)),
    );
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op: ProjectOp::SetProjectPpqn {
                old_ppqn: controller.live().ppqn.0,
                new_ppqn: 441,
                policy: PpqnConversionPolicy::Exact,
            },
        })
        .unwrap();
    let mut selected = SECOND.to_vec();
    let end = selected.len() - 4;
    selected[end] = 1;
    let bytes = smf(2, 480, &[FIRST, &selected]);
    let intent = NativeSmfProjectIntent {
        project_id: controller.live().project_id,
        expected_revision: controller.live_revision(),
        selection: NativeSmfSelection::Independent(1),
        origin: NativeSmfProjectOrigin::Musical(MusicalTick::new(-11)),
    };
    let before = controller.live().clone();
    let before_saved = controller.saved().cloned();
    let before_ids = controller.peek_raw_id();
    let before_history = controller.history_states().count();
    let resolver = SnapshotResolver::new();
    let cancel = SnapshotCancel::new();
    let result =
        NativeSmfProjectPlan::prepare(&controller, &resolver, intent, bytes.clone(), &cancel)
            .unwrap();
    assert_eq!(result.intent(), intent);
    assert_eq!(result.prepared().original_bytes(), bytes);
    assert_eq!(
        result.prepared().original_digest(),
        ContentDigest::sha256(&bytes)
    );
    assert_eq!(
        result.prepared().placement(),
        NativeSmfPreparedPlacement::Musical {
            anchor: MusicalTick::new(-11),
            project_ppqn: ProjectPpqn(441),
            source_ppqn: 480,
            native_end: MidiTick::new(481).unwrap(),
        }
    );
    result
        .check_current(&controller, &resolver, &cancel)
        .unwrap();
    // No false change due to a different resolver-local capture generation.
    result
        .check_current(&controller, &SnapshotResolver::new(), &cancel)
        .unwrap();
    assert_eq!(controller.live(), &before);
    assert_eq!(controller.live_revision(), intent.expected_revision);
    assert_eq!(controller.peek_raw_id(), before_ids);
    assert_eq!(controller.history_states().count(), before_history);
    assert_eq!(controller.saved(), before_saved.as_ref());
}

#[test]
fn native_smf_project_plan_rejects_same_revision_different_envelope_and_foreign_project() {
    let controller = |id, name| {
        ProjectController::new(
            Project::new(ProjectId::new(id), name),
            Box::new(CounterIdGenerator::new(1)),
        )
    };
    let live = controller(42, "basis-a");
    let changed = controller(42, "basis-b");
    let foreign = controller(43, "basis-a");
    assert_eq!(live.live_revision(), changed.live_revision());
    assert_eq!(live.live().project_id, changed.live().project_id);
    assert_eq!(live.live().ppqn, changed.live().ppqn);

    let bytes = smf(2, 0xe350, &[SECOND, FIRST]);
    let entered = MediaTimeValue::new(-1, 1, 44_100).unwrap();
    let intent = NativeSmfProjectIntent {
        project_id: live.live().project_id,
        expected_revision: live.live_revision(),
        selection: NativeSmfSelection::Independent(1),
        origin: NativeSmfProjectOrigin::Absolute(entered),
    };
    let resolver = SnapshotResolver::new();
    let cancel = SnapshotCancel::new();
    let plan =
        NativeSmfProjectPlan::prepare(&live, &resolver, intent, bytes.clone(), &cancel).unwrap();
    let NativeSmfPreparedPlacement::Absolute(placement) = plan.prepared().placement() else {
        panic!("SMPTE plan requires absolute placement");
    };
    assert_eq!(placement.placement.anchor, TimeAnchor::Absolute(entered));
    assert_eq!(placement.native_end.value(), 2400);
    assert_eq!(
        placement.placement.extent,
        ClipExtent::Absolute(MediaDuration::new(2400, 1001, 2_400_000).unwrap())
    );
    assert!(matches!(
        plan.check_current(&changed, &resolver, &cancel),
        Err(NativeSmfProjectPlanError::BasisChanged { expected, actual }) if expected != actual
    ));
    assert!(matches!(
        plan.check_current(&foreign, &resolver, &cancel),
        Err(NativeSmfProjectPlanError::WrongProject { .. })
    ));
    assert!(matches!(
        NativeSmfProjectPlan::prepare(&foreign, &resolver, intent, bytes, &cancel),
        Err(NativeSmfProjectPlanError::WrongProject { .. })
    ));
}

#[test]
fn native_smf_project_plan_rejects_stale_revision_cancel_and_full_envelope_budget() {
    let live = ProjectController::new(
        Project::new(ProjectId::new(42), "budget"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let bytes = smf(2, 480, &[FIRST, SECOND]);
    let intent = NativeSmfProjectIntent {
        project_id: live.live().project_id,
        expected_revision: live.live_revision(),
        selection: NativeSmfSelection::Independent(0),
        origin: NativeSmfProjectOrigin::Musical(MusicalTick::new(0)),
    };
    let cancel = SnapshotCancel::new();
    let resolver = SnapshotResolver::new();
    let one_byte = SnapshotResolver::with_limits(SnapshotLimits {
        max_snapshot_bytes: 1,
    });
    assert!(matches!(
        NativeSmfProjectPlan::prepare(&live, &one_byte, intent, bytes.clone(), &cancel),
        Err(NativeSmfProjectPlanError::Snapshot(
            SnapshotError::BudgetExceeded { limit: 1, actual }
        )) if actual > 1
    ));
    let stale = NativeSmfProjectIntent {
        expected_revision: ProjectRevision(intent.expected_revision.0 + 1),
        ..intent
    };
    assert!(matches!(
        NativeSmfProjectPlan::prepare(&live, &resolver, stale, bytes.clone(), &cancel),
        Err(NativeSmfProjectPlanError::Snapshot(
            SnapshotError::StaleLiveRevision { .. }
        ))
    ));
    cancel.cancel();
    assert_eq!(
        NativeSmfProjectPlan::prepare(&live, &resolver, intent, bytes, &cancel).unwrap_err(),
        NativeSmfProjectPlanError::Snapshot(SnapshotError::Cancelled)
    );
    assert_eq!(live.live_revision(), intent.expected_revision);
    assert_eq!(live.history_states().count(), 0);
    assert!(live.saved().is_none());
}

fn reader_fixture() -> (ProjectController, NativeSmfProjectIntent) {
    let live = ProjectController::new(
        Project::new(ProjectId::new(42), "native SMF reader"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let intent = NativeSmfProjectIntent {
        project_id: live.live().project_id,
        expected_revision: live.live_revision(),
        selection: NativeSmfSelection::Independent(1),
        origin: NativeSmfProjectOrigin::Musical(MusicalTick::new(-11)),
    };
    (live, intent)
}

#[test]
fn native_smf_reader_accepts_exact_size_file_but_consumes_only_one_excess_byte() {
    use std::io::{Cursor, Seek as _, Write as _};

    let (live, intent) = reader_fixture();
    let resolver = SnapshotResolver::new();
    let cancel = SnapshotCancel::new();
    let mut bytes = smf(2, 480, &[FIRST, SECOND]);
    let pad = MAX_NATIVE_SMF_IMPORT_BYTES - bytes.len() - 8;
    chunk(&mut bytes, *b"pad!", &vec![0x5a; pad]);
    assert_eq!(bytes.len(), MAX_NATIVE_SMF_IMPORT_BYTES);

    let path = std::env::temp_dir().join(format!(
        "sv129-native-reader-{}-{}.mid",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut file = std::fs::File::options()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    file.write_all(&bytes).unwrap();
    file.rewind().unwrap();
    let plan = NativeSmfProjectPlan::prepare_from_reader(&live, &resolver, intent, file, &cancel);
    std::fs::remove_file(path).unwrap();
    let plan = plan.unwrap();
    let vec_plan =
        NativeSmfProjectPlan::prepare(&live, &resolver, intent, bytes.clone(), &cancel).unwrap();
    assert_eq!(plan.prepared().original_bytes(), bytes);
    assert_eq!(
        plan.prepared().original_digest(),
        ContentDigest::sha256(&bytes)
    );
    assert_eq!(plan.prepared().placement(), vec_plan.prepared().placement());
    assert_eq!(plan.intent(), vec_plan.intent());
    plan.check_current(&live, &resolver, &cancel).unwrap();

    bytes.extend_from_slice(b"unread tail");
    let mut source = Cursor::new(bytes);
    let failure =
        NativeSmfProjectPlan::prepare_from_reader(&live, &resolver, intent, &mut source, &cancel)
            .unwrap_err();
    assert!(matches!(failure, NativeSmfProjectPlanError::Prepare(
        NativeSmfPrepareError::Preview(NativeSmfError::Codec(e))
    ) if e.kind == ErrorKind::Limit(Limit::Input)));
    assert_eq!(
        source.position(),
        u64::try_from(MAX_NATIVE_SMF_IMPORT_BYTES + 1).unwrap()
    );
}

#[test]
fn native_smf_reader_retries_interruption_and_refuses_a_valid_prefix_with_late_io_error() {
    use std::io::{self, Read};

    struct InterruptOnce<R>(Option<io::ErrorKind>, R);
    impl<R: Read> Read for InterruptOnce<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.0.take() {
                Some(kind) => Err(kind.into()),
                None => self.1.read(buf),
            }
        }
    }
    let (live, intent) = reader_fixture();
    let resolver = SnapshotResolver::new();
    let cancel = SnapshotCancel::new();
    let bytes = smf(2, 480, &[FIRST, SECOND]);
    let plan = NativeSmfProjectPlan::prepare_from_reader(
        &live,
        &resolver,
        intent,
        InterruptOnce(Some(io::ErrorKind::Interrupted), bytes.as_slice()),
        &cancel,
    )
    .unwrap();
    assert_eq!(plan.prepared().original_bytes(), bytes);
    let late = bytes
        .as_slice()
        .chain(InterruptOnce(Some(io::ErrorKind::BrokenPipe), io::empty()));
    assert_eq!(
        NativeSmfProjectPlan::prepare_from_reader(&live, &resolver, intent, late, &cancel)
            .unwrap_err(),
        NativeSmfProjectPlanError::Read(io::ErrorKind::BrokenPipe)
    );
    assert_eq!(live.live_revision(), intent.expected_revision);
    assert_eq!(live.history_states().count(), 0);
    assert!(live.saved().is_none());
}

#[test]
fn native_smf_reader_rejects_stale_before_io_and_can_cancel_between_retries() {
    use std::io::{self, Cursor, Read};

    struct CancelOnRead<'a>(&'a SnapshotCancel, usize);
    impl Read for CancelOnRead<'_> {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            self.1 += 1;
            assert_eq!(self.1, 1, "no further reads after cancellation");
            self.0.cancel();
            Err(io::ErrorKind::Interrupted.into())
        }
    }
    let (live, intent) = reader_fixture();
    let resolver = SnapshotResolver::new();
    let cancel = SnapshotCancel::new();
    let stale = NativeSmfProjectIntent {
        expected_revision: ProjectRevision(intent.expected_revision.0 + 1),
        ..intent
    };
    let mut source = Cursor::new([0; 16]);
    assert!(matches!(
        NativeSmfProjectPlan::prepare_from_reader(&live, &resolver, stale, &mut source, &cancel),
        Err(NativeSmfProjectPlanError::Snapshot(
            SnapshotError::StaleLiveRevision { .. }
        ))
    ));
    assert_eq!(source.position(), 0);
    let mut reader = CancelOnRead(&cancel, 0);
    assert_eq!(
        NativeSmfProjectPlan::prepare_from_reader(&live, &resolver, intent, &mut reader, &cancel)
            .unwrap_err(),
        NativeSmfProjectPlanError::Snapshot(SnapshotError::Cancelled)
    );
    assert_eq!(reader.1, 1);
    assert_eq!(
        NativeSmfProjectPlan::prepare_from_reader(&live, &resolver, intent, &mut source, &cancel)
            .unwrap_err(),
        NativeSmfProjectPlanError::Snapshot(SnapshotError::Cancelled)
    );
    assert_eq!(source.position(), 0);
}

fn assert_projection(actual: NativeSmfFramePosition, frame: i64, numerator: u64, denominator: u64) {
    assert_eq!(actual.frame, frame);
    assert!(actual.fraction_numerator < actual.fraction_denominator);
    assert_eq!(
        u128::from(actual.fraction_numerator) * u128::from(denominator),
        u128::from(numerator) * u128::from(actual.fraction_denominator)
    );
}

#[test]
fn absolute_frame_projection_keeps_the_selected_records_and_same_frame_native_order() {
    let bytes = smf(1, 0xe350, &[FIRST, SECOND]);
    let src = NativeSmfPreview::parse(&bytes, LIMITS).unwrap();
    let plan = src
        .absolute_event_plan(
            NativeSmfSelection::Synchronous,
            MediaTimeValue::new(-1, 1, 100).unwrap(),
            LIMITS.events,
        )
        .unwrap();
    let rate = NonZeroU32::new(1).unwrap();
    let span = plan.placement().frame_span(rate).unwrap();
    assert_projection(span.start, -1, 99, 100);
    // At 1 Hz EOT is 1.001 - 0.01 seconds, hence floor = 0, fraction = 0.991.
    assert_projection(span.end, 0, 991, 1000);
    let synchronous = plan.frame_events(rate).unwrap();
    let lineup: Vec<_> = synchronous
        .iter()
        .map(|e| {
            (
                e.native.native_tick.value(),
                e.native.track,
                e.native.ordinal,
                e.position.frame,
            )
        })
        .collect();
    assert_eq!(
        lineup,
        [
            (0, 0, 0, -1),
            (0, 0, 1, -1),
            (0, 0, 2, -1),
            (0, 1, 0, -1),
            (0, 1, 1, -1),
            (480, 1, 2, 0),
            (480, 1, 3, 0),
            (2400, 0, 3, 0),
            (2400, 0, 4, 0),
        ]
    );
    assert_projection(synchronous[5].position, 0, 951, 5000);
    assert_eq!(synchronous.last().unwrap().position, span.end);
    for (original, projected) in plan.events().iter().zip(&synchronous) {
        assert_eq!(*original, projected.native);
    }
    assert_eq!(src.export_original(LIMITS).unwrap(), bytes);

    let independent = smf(2, 0xe350, &[FIRST, SECOND]);
    let src = NativeSmfPreview::parse(&independent, LIMITS).unwrap();
    let chosen = src
        .absolute_event_plan(
            NativeSmfSelection::Independent(1),
            MediaTimeValue::new(99, 1, 4_800_000).unwrap(),
            LIMITS.events,
        )
        .unwrap();
    let chosen_events = chosen
        .frame_events(NonZeroU32::new(48_000).unwrap())
        .unwrap();
    assert!(chosen_events.iter().all(|record| record.native.track == 1));
    // 480 ticks at 20.02 frames per tick + 0.99 frame = 9610.59.
    assert_projection(chosen_events.last().unwrap().position, 9_610, 59, 100);
    assert_eq!(src.export_original(LIMITS).unwrap(), independent);
}

#[test]
fn absolute_frame_projection_rejects_both_overflow_directions_without_partial_events() {
    let bytes = smf(2, 0xe350, &[FIRST]);
    let src = NativeSmfPreview::parse(&bytes, LIMITS).unwrap();
    let rate = NonZeroU32::new(48_000).unwrap();
    let plan = |value, den| {
        src.absolute_event_plan(
            NativeSmfSelection::Independent(0),
            MediaTimeValue::new(value, 1, den).unwrap(),
            LIMITS.events,
        )
        .unwrap()
    };
    let min = plan(i64::MIN, 48_000);
    let span = min.placement().frame_span(rate).unwrap();
    assert_projection(span.start, i64::MIN, 0, 1);
    assert_projection(span.end, i64::MIN + 48_048, 0, 1);
    for impossible in [plan(i64::MIN, 1), plan(i64::MAX, 48_000)] {
        assert_eq!(
            impossible.placement().frame_span(rate),
            Err(NativeSmfError::FrameOutOfRange)
        );
        assert_eq!(
            impossible.frame_events(rate),
            Err(NativeSmfError::FrameOutOfRange)
        );
    }
    assert_eq!(src.export_original(LIMITS).unwrap(), bytes);
}

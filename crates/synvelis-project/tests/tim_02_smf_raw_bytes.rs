//! Issue #1007 — SMF raw source bytes / opaque chunk fidelity.
//!
//! `parse_smf` captures the complete source bytes plus an ordered
//! top-level chunk inventory as `SmfDocument::provenance`. An
//! unedited document exported at its own format/division re-emits
//! those bytes verbatim — byte-exact identity proven by direct byte
//! comparison — while the canonical serializer still places unknown
//! non-`MTrk` chunks (`SmfChunk::Opaque`) at their recorded positions
//! whenever the document is edited or re-shaped. Opaque chunks are
//! byte provenance only: never interpreted as MIDI event data.
//!
//! Headless contract fixtures only: no real device/plugin/OS/GUI/RT
//! behavior is exercised (those stay `NotRun`).

use std::collections::BTreeMap;

use synvelis_project::*;

// ---------- SMF byte builders ----------

fn vlq(mut v: u64) -> Vec<u8> {
    let mut buf = [0u8; 8];
    let mut n = 0;
    loop {
        buf[n] = (v & 0x7F) as u8;
        v >>= 7;
        n += 1;
        if v == 0 {
            break;
        }
    }
    let mut out = Vec::with_capacity(n);
    for i in (0..n).rev() {
        let mut b = buf[i];
        if i != 0 {
            b |= 0x80;
        }
        out.push(b);
    }
    out
}

/// One track event: delta varlen + event bytes.
fn ev(delta: u64, body: &[u8]) -> Vec<u8> {
    let mut v = vlq(delta);
    v.extend_from_slice(body);
    v
}

fn meta(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![0xFF, kind];
    v.extend(vlq(payload.len() as u64));
    v.extend_from_slice(payload);
    v
}

fn tempo(us: u32) -> Vec<u8> {
    meta(0x51, &us.to_be_bytes()[1..])
}

fn timesig(numerator: u8, denominator_log2: u8, clocks: u8, thirtyseconds: u8) -> Vec<u8> {
    meta(0x58, &[numerator, denominator_log2, clocks, thirtyseconds])
}

fn trackname(name: &str) -> Vec<u8> {
    meta(0x03, name.as_bytes())
}

fn eot() -> Vec<u8> {
    vec![0xFF, 0x2F, 0x00]
}

fn note_on(channel: u8, key: u8, velocity: u8) -> Vec<u8> {
    vec![0x90 | channel, key, velocity]
}

fn note_off(channel: u8, key: u8, velocity: u8) -> Vec<u8> {
    vec![0x80 | channel, key, velocity]
}

fn cc(channel: u8, controller: u8, value: u8) -> Vec<u8> {
    vec![0xB0 | channel, controller, value]
}

fn sysex(prefix: u8, data: &[u8]) -> Vec<u8> {
    let mut v = vec![prefix];
    v.extend(vlq(data.len() as u64));
    v.extend_from_slice(data);
    v
}

/// Wraps track events into a complete `MTrk` chunk.
fn mtrk(events: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::new();
    for e in events {
        body.extend_from_slice(e);
    }
    let mut v = b"MTrk".to_vec();
    v.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    v.extend_from_slice(&body);
    v
}

/// Wraps an arbitrary payload into a complete non-`MTrk` chunk with
/// the given 4-byte ID — the "unknown chunk" the parser must keep
/// opaque.
fn chunk(id: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = id.to_vec();
    v.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
    v.extend_from_slice(data);
    v
}

/// Assembles a file from `MThd` plus already-encoded top-level
/// chunks in the given order — interleaving `mtrk(...)` and
/// `chunk(...)` parts is the point of the fixture.
fn smf_file(format: u16, division: u16, ntracks: u16, chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut v = b"MThd".to_vec();
    v.extend_from_slice(&6u32.to_be_bytes());
    v.extend_from_slice(&format.to_be_bytes());
    v.extend_from_slice(&ntracks.to_be_bytes());
    v.extend_from_slice(&division.to_be_bytes());
    for c in chunks {
        v.extend_from_slice(c);
    }
    v
}

/// Walks the top-level chunk stream after `MThd` and returns each
/// chunk's 4-byte ID in file order — the byte-level oracle for
/// "unknown chunks are re-emitted at their recorded positions".
fn chunk_ids(bytes: &[u8]) -> Vec<[u8; 4]> {
    assert_eq!(&bytes[0..4], b"MThd", "not an SMF file");
    let header_len = usize::try_from(u32::from_be_bytes(bytes[4..8].try_into().unwrap())).unwrap();
    let mut pos = 8 + header_len;
    let mut ids = Vec::new();
    while pos < bytes.len() {
        ids.push(bytes[pos..pos + 4].try_into().unwrap());
        let len = usize::try_from(u32::from_be_bytes(
            bytes[pos + 4..pos + 8].try_into().unwrap(),
        ))
        .unwrap();
        pos += 8 + len;
    }
    ids
}

// ---------- fixtures ----------

/// Format 1, division 480, three tracks with unknown non-`MTrk`
/// chunks interleaved through the chunk stream — before the first
/// track, twice between track 0 and 1, once between 1 and 2, and
/// once after the last track. Track data additionally carries
/// unknown Meta (`0x01`, `0x7F`) and both sysex prefixes so the
/// byte-identity claim covers arbitrary Meta/SysEx too.
fn format1_interleaved() -> Vec<u8> {
    smf_file(
        1,
        480,
        3,
        &[
            chunk(*b"ABCD", &[0x01, 0x02, 0x03]),
            mtrk(&[
                ev(0, &tempo(500_000)),
                ev(0, &timesig(4, 2, 24, 8)),
                ev(0, &trackname("Conductor")),
                ev(0, &meta(0x01, b"seq-text")),
                ev(0, &meta(0x7F, &[0xAA, 0xBB])),
                ev(0, &eot()),
            ]),
            chunk(*b"WXYZ", b"between-track-0-1"),
            chunk(*b"JUNK", &[0xDE, 0xAD, 0xBE, 0xEF]),
            mtrk(&[
                ev(0, &cc(0, 64, 127)),
                ev(120, &note_on(0, 60, 100)),
                ev(240, &note_off(0, 60, 64)),
                ev(0, &sysex(0xF0, &[0x7E, 0x00, 0x09])),
                ev(0, &sysex(0xF7, &[0x01, 0x02])),
                ev(0, &eot()),
            ]),
            chunk(*b"TEST", b"between-track-1-2"),
            mtrk(&[
                ev(0, &note_on(1, 64, 90)),
                ev(360, &note_off(1, 64, 40)),
                ev(0, &eot()),
            ]),
            chunk(*b"TAIL", &[0x00]),
        ],
    )
}

/// Format 0, division 480, single track bracketed by unknown chunks
/// on both sides.
fn format0_bracketed() -> Vec<u8> {
    smf_file(
        0,
        480,
        1,
        &[
            chunk(*b"PRE!", b"before"),
            mtrk(&[
                ev(0, &note_on(0, 60, 100)),
                ev(240, &note_off(0, 60, 64)),
                ev(0, &eot()),
            ]),
            chunk(*b"POST", &[0xFF, 0x00, 0x7F]),
        ],
    )
}

// ---------- project helpers ----------

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0), "tim-02-smf-raw-bytes"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn cmd(c: &ProjectController, op: ProjectOp) -> Command<ProjectOp> {
    Command {
        expected_revision: c.live_revision(),
        op,
    }
}

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(cmd(c, op)).unwrap();
}

/// Imports `bytes` and returns the stored document plus its source.
fn import(c: &mut ProjectController, bytes: &[u8]) -> (SmfDocument, SourceId) {
    let doc = parse_smf(bytes).unwrap();
    apply(
        c,
        ProjectOp::ImportMidiSmf {
            document: doc.clone(),
        },
    );
    let source = *c.live().smf_documents.keys().next().unwrap();
    (doc, source)
}

fn options(format: SmfFormat, division: u32) -> SmfExportOptions {
    SmfExportOptions { format, division }
}

// ===========================================================================
// Provenance capture
// ===========================================================================

#[test]
fn smf_parse_captures_source_bytes_and_chunk_inventory() {
    let bytes = format1_interleaved();
    let doc = parse_smf(&bytes).unwrap();

    let provenance = doc
        .provenance
        .as_ref()
        .expect("parsed doc carries provenance");
    assert_eq!(provenance.bytes, bytes, "source bytes kept verbatim");

    // The inventory runs in file order: every non-MTrk chunk is an
    // Opaque entry carrying its exact ID and payload, and each MTrk
    // records which parsed track it became.
    let expected: Vec<SmfChunk> = vec![
        SmfChunk::Opaque {
            id: *b"ABCD",
            data: vec![0x01, 0x02, 0x03],
        },
        SmfChunk::MTrk { track: 0 },
        SmfChunk::Opaque {
            id: *b"WXYZ",
            data: b"between-track-0-1".to_vec(),
        },
        SmfChunk::Opaque {
            id: *b"JUNK",
            data: vec![0xDE, 0xAD, 0xBE, 0xEF],
        },
        SmfChunk::MTrk { track: 1 },
        SmfChunk::Opaque {
            id: *b"TEST",
            data: b"between-track-1-2".to_vec(),
        },
        SmfChunk::MTrk { track: 2 },
        SmfChunk::Opaque {
            id: *b"TAIL",
            data: vec![0x00],
        },
    ];
    assert_eq!(provenance.chunks, expected);

    // Unknown chunks are byte provenance only — nothing about them
    // leaks into the semantic event stream. The only MetaOther
    // events are the two unknown meta kinds planted inside MTrk
    // data (0x01 text, 0x7F sequencer-specific).
    let event_count: usize = doc.tracks.iter().map(|t| t.events.len()).sum();
    assert_eq!(event_count, 6 + 6 + 3);
    let meta_other: Vec<u8> = doc
        .tracks
        .iter()
        .flat_map(|t| t.events.iter())
        .filter_map(|e| match e.kind {
            SmfEventKind::MetaOther { meta_kind, .. } => Some(meta_kind),
            _ => None,
        })
        .collect();
    assert_eq!(meta_other, vec![0x01, 0x7F]);
}

// ===========================================================================
// Byte-exact identity (the byte-comparison oracle)
// ===========================================================================

#[test]
fn smf_unedited_import_export_roundtrip_is_byte_exact() {
    let bytes = format1_interleaved();
    let mut c = controller();
    let (doc, source) = import(&mut c, &bytes);

    // Unedited document at its own format/division: the export must
    // be the captured source bytes — compared byte for byte.
    let file = export_smf(c.live(), &source, &options(SmfFormat::Format1, 480)).unwrap();
    assert_eq!(file.bytes, bytes, "unedited export must be byte-identical");
    assert_eq!(file.report.exact_count, file.report.event_count);
    assert_eq!(file.report.rounded_count, 0);
    assert_eq!(file.report.max_error, SmfRational::ZERO);
    assert_eq!(file.report.unsupported_events, []);

    // The reparsed document is the same document — provenance
    // included — so a second unedited export is byte-exact again.
    let reparsed = parse_smf(&file.bytes).unwrap();
    assert_eq!(reparsed, doc);
    let file2 = export_smf(c.live(), &source, &options(SmfFormat::Format1, 480)).unwrap();
    assert_eq!(file2.bytes, bytes, "export must be deterministic");
}

#[test]
fn smf_format0_unedited_roundtrip_is_byte_exact() {
    let bytes = format0_bracketed();
    let mut c = controller();
    let (_doc, source) = import(&mut c, &bytes);

    let file = export_smf(c.live(), &source, &options(SmfFormat::Format0, 480)).unwrap();
    assert_eq!(file.bytes, bytes);
}

#[test]
fn smf_byte_identity_survives_project_save_load() {
    let bytes = format1_interleaved();
    let mut c = controller();
    let (doc, source) = import(&mut c, &bytes);

    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();
    let mut c2 = controller();
    c2.load(&store).unwrap();

    // Provenance round-trips through the snapshot serde gate.
    assert_eq!(c2.live().smf_documents[&source], doc);

    let file = export_smf(c2.live(), &source, &options(SmfFormat::Format1, 480)).unwrap();
    assert_eq!(file.bytes, bytes, "post-load export stays byte-exact");
}

// ===========================================================================
// The typed raw-identity contract
// ===========================================================================

#[test]
fn smf_identity_bytes_contract() {
    let bytes = format1_interleaved();
    let doc = parse_smf(&bytes).unwrap();

    // Some only when options match the document's own format/division
    // and the semantic fingerprint is untouched.
    assert_eq!(
        doc.identity_bytes(&options(SmfFormat::Format1, 480)),
        Some(bytes.as_slice())
    );
    assert_eq!(doc.identity_bytes(&options(SmfFormat::Format1, 960)), None);
    assert_eq!(doc.identity_bytes(&options(SmfFormat::Format0, 480)), None);

    // A serde round-trip keeps the contract intact.
    let json = serde_json::to_string(&doc).unwrap();
    let reparsed: SmfDocument = serde_json::from_str(&json).unwrap();
    assert_eq!(
        reparsed.identity_bytes(&options(SmfFormat::Format1, 480)),
        Some(bytes.as_slice())
    );

    // Any semantic mutation invalidates the fingerprint — the typed
    // signal that raw identity is lost even though the document
    // still exports through the canonical path.
    let mut edited = doc.clone();
    if let SmfEventKind::NoteOn { velocity, .. } = &mut edited.tracks[1].events[1].kind {
        *velocity = 99;
    } else {
        panic!("fixture track 1 event 1 must be a NoteOn");
    }
    edited.validate().unwrap();
    assert_eq!(
        edited.identity_bytes(&options(SmfFormat::Format1, 480)),
        None
    );

    // Documents without provenance (synthesized or hand-built) never
    // claim byte identity.
    let mut no_provenance = doc.clone();
    no_provenance.provenance = None;
    assert_eq!(
        no_provenance.identity_bytes(&options(SmfFormat::Format1, 480)),
        None
    );
}

#[test]
fn smf_edited_document_loses_raw_identity_but_keeps_opaque_chunks() {
    let bytes = format1_interleaved();
    let mut doc = parse_smf(&bytes).unwrap();
    // Mutate one event: the semantic fingerprint no longer matches,
    // so the byte-identity path must not fire — while the opaque
    // chunk inventory still drives canonical re-emission.
    if let SmfEventKind::NoteOn { velocity, .. } = &mut doc.tracks[1].events[1].kind {
        *velocity = 99;
    } else {
        panic!("fixture track 1 event 1 must be a NoteOn");
    }
    doc.validate().unwrap();
    assert_eq!(doc.identity_bytes(&options(SmfFormat::Format1, 480)), None);

    // Hand-build the project around the edited document (SMF-backed
    // sources reject note ops, so the doc is mutated at rest here —
    // the same shape `smf_export_overflow_is_typed` uses).
    let mut project = Project::new(ProjectId::new(0), "edited");
    let sid = SourceId::new(3);
    project.midi_sources.insert(
        sid,
        MidiSource {
            id: sid,
            division: MidiDivision::ppqn(480).unwrap(),
            notes: BTreeMap::new(),
        },
    );
    project.smf_documents.insert(sid, doc);

    let file = export_smf(&project, &sid, &options(SmfFormat::Format1, 480)).unwrap();
    assert_ne!(
        file.bytes, bytes,
        "edited document must not emit the stale source bytes"
    );
    // Canonical re-serialization at the same track count reproduces
    // the recorded chunk layout exactly: opaque chunks sit at their
    // original positions between the three MTrk chunks.
    assert_eq!(
        chunk_ids(&file.bytes),
        [
            *b"ABCD", *b"MTrk", *b"WXYZ", *b"JUNK", *b"MTrk", *b"TEST", *b"MTrk", *b"TAIL",
        ]
    );
    // The mutated velocity is what actually changed on the wire.
    let reparsed = parse_smf(&file.bytes).unwrap();
    assert!(matches!(
        reparsed.tracks[1].events[1].kind,
        SmfEventKind::NoteOn { velocity: 99, .. }
    ));
}

// ===========================================================================
// Canonical path: opaque chunk placement under re-shaping
// ===========================================================================

#[test]
fn smf_redivided_export_preserves_opaque_chunk_positions() {
    let bytes = format1_interleaved();
    let mut c = controller();
    let (_doc, source) = import(&mut c, &bytes);

    // Same format and track count, different division → canonical
    // serializer with tick conversion; anchors still line up, so the
    // chunk stream is identical in shape to the source.
    let file = export_smf(c.live(), &source, &options(SmfFormat::Format1, 960)).unwrap();
    assert_eq!(file.report.rounded_count, 0, "480→960 is an exact ×2");
    assert_eq!(
        chunk_ids(&file.bytes),
        chunk_ids(&bytes),
        "opaque chunks keep their recorded positions"
    );
    // Every opaque payload is re-emitted verbatim.
    for (id, data) in [
        (*b"ABCD", &[0x01, 0x02, 0x03][..]),
        (*b"WXYZ", b"between-track-0-1".as_slice()),
        (*b"JUNK", &[0xDE, 0xAD, 0xBE, 0xEF][..]),
        (*b"TEST", b"between-track-1-2".as_slice()),
        (*b"TAIL", &[0x00][..]),
    ] {
        let mut needle = id.to_vec();
        needle.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
        needle.extend_from_slice(data);
        assert!(
            file.bytes.windows(needle.len()).any(|w| w == needle),
            "opaque chunk {id:?} payload missing from export"
        );
    }
}

#[test]
fn smf_format0_merge_keeps_opaque_chunks_in_order() {
    let bytes = format1_interleaved();
    let mut c = controller();
    let (_doc, source) = import(&mut c, &bytes);

    // Format 1 → Format 0 collapses three tracks into one. Chunks
    // anchored before the first MTrk stay in front; every later
    // anchor collapses to the tail in inventory order — reordered
    // relative to tracks but never dropped.
    let file = export_smf(c.live(), &source, &options(SmfFormat::Format0, 480)).unwrap();
    assert_eq!(
        chunk_ids(&file.bytes),
        [*b"ABCD", *b"MTrk", *b"WXYZ", *b"JUNK", *b"TEST", *b"TAIL",]
    );
    // And the merged file still parses cleanly.
    let reparsed = parse_smf(&file.bytes).unwrap();
    assert_eq!(reparsed.format, SmfFormat::Format0);
    assert_eq!(reparsed.tracks.len(), 1);
}

#[test]
fn smf_format0_redivision_keeps_delayed_eot_and_original_identity() {
    let bytes = smf_file(
        0,
        480,
        1,
        &[
            chunk(*b"JUNK", b"opaque"),
            mtrk(&[
                ev(0, &note_on(0, 60, 80)),
                ev(1, &cc(0, 64, 127)),
                ev(1, &note_off(0, 60, 0)),
                ev(3, &eot()), // Note Off at 2; authored track ends at 5.
            ]),
        ],
    );
    let mut c = controller();
    let (original, source) = import(&mut c, &bytes);
    assert_eq!(
        export_smf(c.live(), &source, &options(SmfFormat::Format0, 480))
            .unwrap()
            .bytes,
        bytes,
        "original byte-identity path",
    );

    let file = export_smf(c.live(), &source, &options(SmfFormat::Format0, 960)).unwrap();
    let golden = smf_file(
        0,
        960,
        1,
        &[
            chunk(*b"JUNK", b"opaque"),
            mtrk(&[
                ev(0, &note_on(0, 60, 80)),
                ev(2, &cc(0, 64, 127)),
                ev(2, &note_off(0, 60, 0)),
                ev(6, &eot()), // Same exact native duration: 10 output ticks.
            ]),
        ],
    );
    assert_eq!(file.bytes, golden);
    assert_eq!(file.report.event_count, 4);
    assert_eq!(file.report.exact_count, 4);
    assert_eq!(file.report.rounded_count, 0);
    let reparsed = parse_smf(&file.bytes).unwrap();
    assert_eq!(reparsed.division, 960);
    let terminal = reparsed.tracks[0].events.last().unwrap();
    assert_eq!(terminal.kind, SmfEventKind::EndOfTrack);
    assert_eq!(terminal.tick.value(), 10);
    assert_eq!(c.live().smf_documents[&source], original);
}

#[test]
fn smf_format0_merge_keeps_longest_source_end_even_on_eot_only_track() {
    let bytes = smf_file(
        1,
        960,
        2,
        &[
            mtrk(&[
                ev(0, &note_on(0, 60, 80)),
                ev(2, &note_off(0, 60, 0)),
                ev(0, &note_on(0, 60, 70)),
                ev(2, &note_off(0, 60, 0)),
                ev(2, &eot()), // First track ends at native tick 6.
            ]),
            chunk(*b"JUNK", b"between"),
            mtrk(&[ev(9, &eot())]), // Latest end belongs to the silent track.
        ],
    );
    let mut c = controller();
    let (original, source) = import(&mut c, &bytes);
    assert_eq!(
        export_smf(c.live(), &source, &options(SmfFormat::Format1, 960))
            .unwrap()
            .bytes,
        bytes,
    );
    let file = export_smf(c.live(), &source, &options(SmfFormat::Format0, 480)).unwrap();
    let golden = smf_file(
        0,
        480,
        1,
        &[
            mtrk(&[
                ev(0, &note_on(0, 60, 80)),
                ev(1, &note_off(0, 60, 0)),
                ev(0, &note_on(0, 60, 70)), // Keep same-tick Off before On.
                ev(1, &note_off(0, 60, 0)),
                ev(3, &eot()), // One terminal tick 5; round-half-up(9 * 480/960).
            ]),
            chunk(*b"JUNK", b"between"),
        ],
    );
    assert_eq!(file.bytes, golden);
    assert_eq!(file.report.event_count, 6);
    assert_eq!(file.report.exact_count, 5);
    assert_eq!(file.report.rounded_count, 1);
    assert_eq!(file.report.max_error, SmfRational::new(1, 2));
    let reparsed = parse_smf(&file.bytes).unwrap();
    assert_eq!(reparsed.tracks.len(), 1);
    let ends = reparsed.tracks[0]
        .events
        .iter()
        .filter(|event| event.kind == SmfEventKind::EndOfTrack)
        .map(|event| event.tick.value())
        .collect::<Vec<_>>();
    assert_eq!(ends, [5]);
    assert_eq!(c.live().smf_documents[&source], original);
}

#[test]
fn format0_merge_preserves_pedal_order_when_distinct_native_ticks_round_together() {
    // Lower track index carries the later pedal-up. Both native ticks
    // 1 and 2 map to output tick 1; track order alone leaves the pedal down.
    let bytes = smf_file(
        1,
        960,
        2,
        &[
            mtrk(&[ev(2, &cc(0, 64, 0)), ev(0, &cc(0, 1, 11)), ev(2, &eot())]),
            mtrk(&[ev(1, &cc(0, 64, 127)), ev(1, &cc(0, 1, 22)), ev(2, &eot())]),
        ],
    );
    let mut c = controller();
    let (original, source) = import(&mut c, &bytes);
    let file = export_smf(c.live(), &source, &options(SmfFormat::Format0, 480)).unwrap();
    let expected = smf_file(
        0,
        480,
        1,
        &[mtrk(&[
            ev(1, &cc(0, 64, 127)),
            ev(0, &cc(0, 64, 0)),
            ev(0, &cc(0, 1, 11)),
            ev(0, &cc(0, 1, 22)),
            ev(1, &eot()),
        ])],
    );
    assert_eq!(file.bytes, expected);
    assert_eq!(file.report.exact_count, 5);
    assert_eq!(file.report.rounded_count, 1);
    let reparsed = parse_smf(&file.bytes).unwrap();
    let pedal: Vec<_> = reparsed.tracks[0]
        .events
        .iter()
        .filter_map(|e| match &e.kind {
            SmfEventKind::Cc {
                controller: 64,
                value,
                ..
            } => Some((e.tick.value(), *value)),
            _ => None,
        })
        .collect();
    assert_eq!(pedal, [(1, 127), (1, 0)]);
    assert_eq!(c.live().smf_documents[&source], original);
    assert_eq!(
        export_smf(c.live(), &source, &options(SmfFormat::Format1, 960))
            .unwrap()
            .bytes,
        bytes,
    );
}

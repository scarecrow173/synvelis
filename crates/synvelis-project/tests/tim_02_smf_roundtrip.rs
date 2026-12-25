//! TIM-02 SMF core roundtrip chains (issue #126) — the
//! Import → Project → Save → Export → re-Import contract for both
//! SMF formats, plus cross-format export→reimport and the lossy
//! PPQN-conversion reimport leg.
//!
//! Headless contract fixtures only: no real device/plugin/OS/GUI/RT
//! behavior is exercised (those stay `NotRun` — see the test-spec).

use synvelis_project::*;

// ---------- SMF byte builders (same wire vocabulary as tim_02_smf) ----------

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

fn pitch_bend(channel: u8, value: u16) -> Vec<u8> {
    vec![
        0xE0 | channel,
        u8::try_from(value & 0x7F).unwrap(),
        u8::try_from(value >> 7).unwrap(),
    ]
}

fn sysex_f0(data: &[u8]) -> Vec<u8> {
    let mut v = vec![0xF0];
    v.extend(vlq(data.len() as u64));
    v.extend_from_slice(data);
    v
}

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

fn smf_file(format: u16, division: u16, tracks: &[Vec<u8>]) -> Vec<u8> {
    let mut v = b"MThd".to_vec();
    v.extend_from_slice(&6u32.to_be_bytes());
    v.extend_from_slice(&format.to_be_bytes());
    v.extend_from_slice(&u16::try_from(tracks.len()).unwrap().to_be_bytes());
    v.extend_from_slice(&division.to_be_bytes());
    for t in tracks {
        v.extend_from_slice(t);
    }
    v
}

// ---------- fixtures ----------

/// Format 0, division 480 — deliberately *not* the default project
/// PPQN (960). Single track carrying two tempo changes, time
/// signature, track name, unknown meta, sysex, channel-aware CC64
/// sustain and pitch bend, a same-tick `NoteOff`→`NoteOn` retrigger, an
/// unmatched `NoteOff`, and a wire velocity-0 Note On. Event order is
/// already canonical (meta < sysex < note-off < controller <
/// note-on < eot at equal ticks) so `parse → export → parse` is a
/// `PartialEq` golden.
fn format0_rich_division480() -> Vec<u8> {
    smf_file(
        0,
        480,
        &[mtrk(&[
            ev(0, &tempo(500_000)),
            ev(0, &timesig(4, 2, 24, 8)),
            ev(0, &trackname("Lead")),
            ev(0, &meta(0x01, b"sq")),
            ev(0, &cc(0, 64, 127)),
            ev(0, &cc(1, 64, 64)),
            ev(120, &note_on(0, 60, 100)),           // @120
            ev(120, &cc(0, 64, 64)),                 // @240
            ev(0, &pitch_bend(0, 9_000)),            // @240
            ev(0, &note_on(1, 64, 90)),              // @240
            ev(120, &note_off(0, 60, 64)),           // @360
            ev(0, &note_on(0, 62, 100)),             // @360
            ev(120, &sysex_f0(&[0x7E, 0x00, 0x09])), // @480
            ev(0, &note_off(0, 62, 64)),             // @480 retrigger off
            ev(0, &note_on(0, 62, 90)),              // @480 retrigger on
            ev(120, &note_off(1, 64, 40)),           // @600
            ev(100, &note_off(2, 67, 64)),           // @700 unmatched off
            ev(0, &note_on(0, 60, 0)),               // @700 vel-0 → NoteOff
            ev(260, &tempo(400_000)),                // @960
            ev(0, &note_off(0, 62, 64)),             // @960
            ev(0, &eot()),                           // @960
        ])],
    )
}

/// Format 1, division 480: conductor track (two tempos, time sig,
/// name) plus two event tracks on channels 0 and 1 with CC64 sustain
/// state and closed notes.
fn format1_division480() -> Vec<u8> {
    smf_file(
        1,
        480,
        &[
            mtrk(&[
                ev(0, &tempo(500_000)),
                ev(0, &timesig(4, 2, 24, 8)),
                ev(0, &trackname("Conductor")),
                ev(960, &tempo(400_000)),
                ev(0, &eot()),
            ]),
            mtrk(&[
                ev(0, &cc(0, 64, 127)),
                ev(240, &note_on(0, 60, 100)),
                ev(240, &cc(0, 64, 64)),
                ev(240, &note_off(0, 60, 64)),
                ev(0, &eot()),
            ]),
            mtrk(&[
                ev(0, &cc(1, 64, 64)),
                ev(120, &note_on(1, 64, 90)),
                ev(360, &note_off(1, 64, 40)),
                ev(0, &eot()),
            ]),
        ],
    )
}

/// Format 0, division 960 with odd ticks — the down-conversion leg
/// exercises `round_half_up` and the reimport must land on the
/// reported rounded ticks, never the source-native ones.
fn format0_odd_ticks_division960() -> Vec<u8> {
    smf_file(
        0,
        960,
        &[mtrk(&[
            ev(0, &note_on(0, 60, 100)), // @0
            ev(3, &note_off(0, 60, 64)), // @3 → 1.5 → 2 @480
            ev(2, &note_on(0, 62, 90)),  // @5 → 2.5 → 3 @480
            ev(4, &note_off(0, 62, 64)), // @9 → 4.5 → 5 @480
            ev(1, &eot()),               // @10 → 5 @480
        ])],
    )
}

// ---------- project helpers ----------

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0), "tim-02-smf-roundtrip"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn import_doc(c: &mut ProjectController, bytes: &[u8]) -> (SmfDocument, SourceId) {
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

/// Note-projection content as `(key, velocity, start, len)` tuples —
/// `NoteId`s are controller-drawn and not part of the contract.
fn note_tuples(source: &MidiSource) -> Vec<(u8, u8, i64, i64)> {
    let mut notes: Vec<_> = source
        .notes
        .values()
        .map(|n| (n.key, n.velocity, n.start.value(), n.len.value()))
        .collect();
    notes.sort_unstable();
    notes
}

/// Non-EOT events across all tracks as `(tick, kind)` pairs, sorted —
/// the format-independent event multiset a cross-format export must
/// preserve.
fn event_multiset(doc: &SmfDocument) -> Vec<(i64, SmfEventKind)> {
    let mut events: Vec<_> = doc
        .tracks
        .iter()
        .flat_map(|t| t.events.iter())
        .filter(|e| !matches!(e.kind, SmfEventKind::EndOfTrack))
        .map(|e| (e.tick.value(), e.kind.clone()))
        .collect();
    events.sort_by(|a, b| (a.0, format!("{:?}", a.1)).cmp(&(b.0, format!("{:?}", b.1))));
    events
}

fn export(project: &Project, source: &SourceId, format: SmfFormat, division: u32) -> SmfFile {
    export_smf(project, source, &SmfExportOptions { format, division }).unwrap()
}

/// Re-imports `file.bytes` into a fresh project and returns the new
/// `(document, source)` pair plus the stored document.
fn reimport(bytes: &[u8]) -> (ProjectController, SmfDocument, SourceId) {
    let doc = parse_smf(bytes).unwrap();
    let mut c = controller();
    apply(
        &mut c,
        ProjectOp::ImportMidiSmf {
            document: doc.clone(),
        },
    );
    let source = *c.live().smf_documents.keys().next().unwrap();
    (c, doc, source)
}

// ===========================================================================
// Format 0: the full Import → Project → Save → Export → re-Import chain
// ===========================================================================

/// TIM-02 acceptance line for Format 0: import a division-480 file
/// into the default PPQN-960 project, persist through save/load,
/// export at the source division (all-exact), reparse to the
/// identical document, and re-import into a fresh project with an
/// identical note projection — tempo/CC64/note-order provenance
/// intact at every step.
#[test]
fn smf_format0_import_save_export_reimport_chain() {
    let mut c = controller();
    assert_eq!(c.live().ppqn, ProjectPpqn(960), "default project PPQN");

    // --- Import @480 (source-native division ≠ project PPQN) ---
    let (doc, source) = import_doc(&mut c, &format0_rich_division480());
    assert_eq!(
        c.live().midi_sources[&source].division.ticks_per_quarter(),
        480
    );
    // 4 paired notes: k60 [120,360), k64 ch1 [240,600),
    // k62 [360,480) + retrigger [480,960). Unmatched off and the
    // vel-0 NoteOff stay in the document only.
    assert_eq!(c.live().midi_sources[&source].notes.len(), 4);
    assert_eq!(
        note_tuples(&c.live().midi_sources[&source]),
        vec![
            (60, 100, 120, 240),
            (62, 90, 480, 480),
            (62, 100, 360, 120),
            (64, 90, 240, 360),
        ]
    );
    // NoteIds were drawn in the deterministic projection order.
    let ids: Vec<NoteId> = c.live().midi_sources[&source]
        .notes
        .keys()
        .copied()
        .collect();
    assert!(ids.windows(2).all(|w| w[0] <= w[1]));

    // --- Save / Load ---
    let mut store = InMemoryStore::new();
    c.save(&mut store).unwrap();
    let mut c2 = controller();
    c2.load(&store).unwrap();
    assert_eq!(c2.live().smf_documents[&source], doc);
    assert_eq!(
        c2.live().midi_sources[&source],
        c.live().midi_sources[&source]
    );

    // --- Export @480: all-exact, deterministic bytes ---
    let project = c2.live().clone();
    let file = export(&project, &source, SmfFormat::Format0, 480);
    let file2 = export(&project, &source, SmfFormat::Format0, 480);
    assert_eq!(file.bytes, file2.bytes, "export must be deterministic");
    assert_eq!(file.report.exact_count, file.report.event_count);
    assert_eq!(file.report.rounded_count, 0);
    assert_eq!(file.report.max_error, SmfRational::ZERO);
    assert_eq!(file.report.unsupported_events, []);

    // --- Reparse == original document; re-import == same content ---
    let reparsed = parse_smf(&file.bytes).unwrap();
    assert_eq!(reparsed, doc, "export→parse must reproduce the document");
    let (c3, doc3, source3) = reimport(&file.bytes);
    assert_eq!(doc3, doc);
    assert_eq!(
        c3.live().smf_documents[&source3],
        doc,
        "re-imported project stores the identical document"
    );
    assert_eq!(
        note_tuples(&c3.live().midi_sources[&source3]),
        note_tuples(&c.live().midi_sources[&source]),
        "re-imported note projection must match"
    );
    // Tempo (×2) and CC64 (×3) provenance survived the whole chain.
    let tempo_count = doc3
        .tracks
        .iter()
        .flat_map(|t| t.events.iter())
        .filter(|e| matches!(e.kind, SmfEventKind::Tempo { .. }))
        .count();
    assert_eq!(tempo_count, 2);
    let cc64_count = doc3
        .tracks
        .iter()
        .flat_map(|t| t.events.iter())
        .filter(|e| matches!(e.kind, SmfEventKind::Cc { controller: 64, .. }))
        .count();
    assert_eq!(cc64_count, 3);
}

/// 480 → 960 is an exact ×2 up-conversion: every event tick doubles,
/// the report is all-exact, and the re-imported document carries the
/// doubled native ticks with an equally doubled note projection.
#[test]
fn smf_format0_export_upconversion_reimports_exact() {
    let mut c = controller();
    let (doc, source) = import_doc(&mut c, &format0_rich_division480());
    let project = c.live().clone();

    let file = export(&project, &source, SmfFormat::Format0, 960);
    assert_eq!(file.report.exact_count, file.report.event_count);
    assert_eq!(file.report.rounded_count, 0);
    assert_eq!(file.report.max_error, SmfRational::ZERO);

    let reparsed = parse_smf(&file.bytes).unwrap();
    assert_eq!(reparsed.format, SmfFormat::Format0);
    assert_eq!(reparsed.division, 960);
    assert_eq!(reparsed.tracks.len(), 1);
    // Every source event tick doubled exactly (EOT lands on the
    // same doubled last tick).
    assert_eq!(reparsed.tracks[0].events.len(), doc.tracks[0].events.len());
    for (src, out) in doc.tracks[0]
        .events
        .iter()
        .zip(reparsed.tracks[0].events.iter())
    {
        assert_eq!(out.tick.value(), src.tick.value() * 2, "{src:?}");
        assert_eq!(out.kind, src.kind);
    }

    // Re-import: note projection ticks doubled, doc division 960.
    let (c3, doc3, source3) = reimport(&file.bytes);
    assert_eq!(doc3.division, 960);
    assert_eq!(
        note_tuples(&c3.live().midi_sources[&source3]),
        vec![
            (60, 100, 240, 480),
            (62, 90, 960, 960),
            (62, 100, 720, 240),
            (64, 90, 480, 720),
        ]
    );
}

/// The lossy leg: 960 → 480 rounds odd ticks half-up. The report
/// accounts for every conversion, and the re-imported document
/// lands on exactly the reported rounded ticks — never silently on
/// the source-native ones.
#[test]
fn smf_format0_export_downconversion_reimport_matches_report() {
    let mut c = controller();
    let (doc, source) = import_doc(&mut c, &format0_odd_ticks_division960());
    assert_eq!(doc.paired_notes().unwrap().len(), 2);
    let project = c.live().clone();

    let file = export(&project, &source, SmfFormat::Format0, 480);
    let r = &file.report;
    // 5 source events: on@0, off@3, on@5, off@9, eot@10.
    // → @480: 0, 2 (1.5→2), 3 (2.5→3), 5 (4.5→5), 5 — exact: 0 and 10.
    assert_eq!(r.event_count, 5);
    assert_eq!(r.exact_count, 2);
    assert_eq!(r.rounded_count, 3);
    assert_eq!(r.max_error, SmfRational::new(1, 2));
    assert_eq!(r.unsupported_events, []);

    // Reparse: converted ticks are the rounded values, in canonical
    // order (note-off before note-on is moot here — no tick ties
    // between on/off pairs after rounding).
    let reparsed = parse_smf(&file.bytes).unwrap();
    assert_eq!(reparsed.division, 480);
    let ticks: Vec<i64> = reparsed.tracks[0]
        .events
        .iter()
        .map(|e| e.tick.value())
        .collect();
    assert_eq!(ticks, vec![0, 2, 3, 5, 5]);

    // Re-import lands on the reported ticks: k60 [0,2), k62 [3,5).
    let (c3, doc3, source3) = reimport(&file.bytes);
    assert_eq!(doc3.division, 480);
    assert_eq!(
        note_tuples(&c3.live().midi_sources[&source3]),
        vec![(60, 100, 0, 2), (62, 90, 3, 2)]
    );
}

/// Both endpoints of a valid one-tick note land on output tick 1
/// under 960 → 480 half-up. Output cannot preserve that duration.
#[test]
fn smf_format0_downconversion_rejects_collapsed_positive_duration() {
    let input = smf_file(
        0,
        960,
        &[mtrk(&[
            ev(1, &note_on(0, 60, 100)),
            ev(1, &note_off(0, 60, 64)),
            ev(1, &eot()),
        ])],
    );
    let mut c = controller();
    let (_, source) = import_doc(&mut c, &input);
    assert_eq!(
        note_tuples(&c.live().midi_sources[&source]),
        [(60, 100, 1, 1)],
    );
    assert_collapsed_note_is_rejected(c.live(), source);

    // Same-format/division export remains the exact native bytes.
    let identity = export(c.live(), &source, SmfFormat::Format0, 960);
    assert_eq!(identity.bytes, input);
    assert_eq!(identity.report.rounded_count, 0);
    let (reloaded, _, source) = reimport(&identity.bytes);
    assert_eq!(
        note_tuples(&reloaded.live().midi_sources[&source]),
        [(60, 100, 1, 1)],
    );
}

fn assert_collapsed_note_is_rejected(project: &Project, source: SourceId) {
    let result = export_smf(
        project,
        &source,
        &SmfExportOptions {
            format: SmfFormat::Format0,
            division: 480,
        },
    );
    if let Ok(file) = &result {
        let paired = parse_smf(&file.bytes).unwrap().paired_notes();
        panic!("writer accepted a collapsed positive note; reimport projection: {paired:?}");
    }
    assert_eq!(
        result.unwrap_err(),
        SmfError::Unsupported {
            detail: "positive SMF note [1, 2) at division 960 collapses to tick 1 at division 480"
                .into(),
        },
    );
}

/// Authorable sources do not carry an SMF document; their canonical
/// synthesized note path must obey the same positive-range requirement.
#[test]
fn smf_authored_downconversion_rejects_collapsed_positive_duration() {
    let mut c = controller();
    apply(
        &mut c,
        ProjectOp::AddMidiSource {
            division: MidiDivision::ppqn(960).unwrap(),
        },
    );
    let source = *c.live().midi_sources.keys().next().unwrap();
    apply(
        &mut c,
        ProjectOp::AddMidiNote {
            source_id: source,
            key: 60,
            velocity: 100,
            start: MidiTick::new(1).unwrap(),
            len: MidiTick::new(1).unwrap(),
        },
    );
    assert!(!c.live().smf_documents.contains_key(&source));
    assert_collapsed_note_is_rejected(c.live(), source);
}

/// Observe one key at the receiving end, independently of the export ordering.
fn sounding_end(track: &SmfTrack) -> Option<i64> {
    let (mut key_down, mut damper, mut sounding) = (false, false, false);
    for event in &track.events {
        match event.kind {
            SmfEventKind::NoteOn { key: 60, .. } => {
                key_down = true;
                sounding = true;
            }
            SmfEventKind::NoteOff { key: 60, .. } => key_down = false,
            SmfEventKind::Cc {
                controller: 64,
                value,
                ..
            } => damper = value >= 64,
            _ => continue,
        }
        if sounding && !key_down && !damper {
            return Some(event.tick.value());
        }
    }
    None
}

#[test]
fn rounded_smf_respects_damper_before_later_release_but_not_true_ties() {
    // The two native ticks 1 and 2 round to the same tick at 480 PPQN.
    for (down_tick, expected_end) in [(1, 2), (2, 1)] {
        let original = smf_file(
            1,
            960,
            &[mtrk(&[
                ev(0, &note_on(0, 60, 90)),
                ev(down_tick, &cc(0, 64, 127)),
                ev(2 - down_tick, &note_off(0, 60, 0)),
                ev(2, &cc(0, 64, 0)),
                ev(0, &eot()),
            ])],
        );
        let mut c = controller();
        let (_, source) = import_doc(&mut c, &original);
        for format in [SmfFormat::Format0, SmfFormat::Format1] {
            let file = export(c.live(), &source, format, 480);
            let (_, doc, _) = reimport(&file.bytes);
            assert_eq!(sounding_end(&doc.tracks[0]), Some(expected_end));
            let [first, second] = if down_tick == 1 {
                [ev(1, &cc(0, 64, 127)), ev(0, &note_off(0, 60, 0))]
            } else {
                // Genuinely simultaneous events retain the existing release-first rule.
                [ev(1, &note_off(0, 60, 0)), ev(0, &cc(0, 64, 127))]
            };
            let track = mtrk(&[
                ev(0, &note_on(0, 60, 90)),
                first,
                second,
                ev(1, &cc(0, 64, 0)),
                ev(0, &eot()),
            ]);
            let format_id = u16::from(format == SmfFormat::Format1);
            assert_eq!(file.bytes, smf_file(format_id, 480, &[track]));
        }
        assert_eq!(
            export(c.live(), &source, SmfFormat::Format1, 960).bytes,
            original
        );
    }
}

#[test]
fn authored_smf_preserves_overlapping_keys_when_boundaries_round_together() {
    let mut c = controller();
    apply(
        &mut c,
        ProjectOp::AddMidiSource {
            division: MidiDivision::ppqn(960).unwrap(),
        },
    );
    let source = *c.live().midi_sources.keys().next().unwrap();
    // Key 62 starts at native tick 1, before key 60 releases at tick 2.
    for (key, start, len) in [(60, 0, 2), (62, 1, 3)] {
        apply(
            &mut c,
            ProjectOp::AddMidiNote {
                source_id: source,
                key,
                velocity: 90,
                start: MidiTick::new(start).unwrap(),
                len: MidiTick::new(len).unwrap(),
            },
        );
    }
    for format in [SmfFormat::Format0, SmfFormat::Format1] {
        let file = export(c.live(), &source, format, 480);
        let (_, doc, _) = reimport(&file.bytes);
        let boundary: Vec<_> = doc
            .tracks
            .last()
            .unwrap()
            .events
            .iter()
            .filter(|event| event.tick.value() == 1)
            .map(|event| &event.kind)
            .collect();
        assert!(matches!(
            boundary.as_slice(),
            [
                SmfEventKind::NoteOn { key: 62, .. },
                SmfEventKind::NoteOff { key: 60, .. }
            ]
        ));
    }
}

/// Two one-tick notes that survive the same conversion may touch on
/// the output grid: keep the existing Off-before-On ordering.
#[test]
fn smf_downconversion_preserves_representable_touching_retrigger() {
    let mut c = controller();
    let (_, source) = import_doc(
        &mut c,
        &smf_file(
            0,
            960,
            &[mtrk(&[
                ev(0, &note_on(0, 60, 90)),
                ev(1, &note_off(0, 60, 64)),
                ev(1, &note_on(0, 60, 105)),
                ev(1, &note_off(0, 60, 64)),
                ev(1, &eot()),
            ])],
        ),
    );
    let file = export(c.live(), &source, SmfFormat::Format0, 480);
    assert_eq!(file.report.exact_count, 3);
    assert_eq!(file.report.rounded_count, 2);
    assert_eq!(file.report.max_error, SmfRational::new(1, 2));
    let (reloaded, doc, src) = reimport(&file.bytes);
    let boundary: Vec<_> = doc.tracks[0]
        .events
        .iter()
        .filter(|event| event.tick.value() == 1)
        .map(|event| &event.kind)
        .collect();
    assert!(matches!(
        boundary.as_slice(),
        [
            SmfEventKind::NoteOff { key: 60, .. },
            SmfEventKind::NoteOn { key: 60, .. },
        ],
    ));
    assert_eq!(
        note_tuples(&reloaded.live().midi_sources[&src]),
        [(60, 90, 0, 1), (60, 105, 1, 1)],
    );
}

// ===========================================================================
// Cross-format export → re-import
// ===========================================================================

/// Format 1 → Format 0 export merges the conductor + event tracks
/// into one interleaved track. The non-EOT event multiset is
/// preserved exactly, the channel-aware controller projection is
/// order-identical, and re-importing the merged file yields the same
/// note projection.
#[test]
fn smf_format1_export_format0_merge_reimport() {
    let mut c = controller();
    let (doc, source) = import_doc(&mut c, &format1_division480());
    assert_eq!(doc.tracks.len(), 3);
    let project = c.live().clone();
    let notes_before = note_tuples(&project.midi_sources[&source]);
    let controllers_before = doc.controller_events();

    let file = export(&project, &source, SmfFormat::Format0, 480);
    assert_eq!(file.report.exact_count, file.report.event_count);
    let reparsed = parse_smf(&file.bytes).unwrap();
    assert_eq!(reparsed.format, SmfFormat::Format0);
    assert_eq!(reparsed.tracks.len(), 1);
    assert_eq!(event_multiset(&reparsed), event_multiset(&doc));
    assert_eq!(reparsed.controller_events(), controllers_before);

    // Re-import the merged file: same notes, same controller order.
    let (c3, doc3, source3) = reimport(&file.bytes);
    assert_eq!(doc3.format, SmfFormat::Format0);
    assert_eq!(note_tuples(&c3.live().midi_sources[&source3]), notes_before);
    assert_eq!(doc3.controller_events(), controllers_before);
}

/// Format 0 → Format 1 export keeps the single event track (the
/// design-accepted single-track Format 1 shape — no invented
/// conductor content). The event multiset and both projections
/// survive re-import.
#[test]
fn smf_format0_export_format1_reimport() {
    let mut c = controller();
    let (doc, source) = import_doc(&mut c, &format0_rich_division480());
    let project = c.live().clone();
    let notes_before = note_tuples(&project.midi_sources[&source]);
    let controllers_before = doc.controller_events();

    let file = export(&project, &source, SmfFormat::Format1, 480);
    assert_eq!(file.report.exact_count, file.report.event_count);
    let reparsed = parse_smf(&file.bytes).unwrap();
    assert_eq!(reparsed.format, SmfFormat::Format1);
    assert_eq!(reparsed.tracks.len(), 1);
    assert_eq!(event_multiset(&reparsed), event_multiset(&doc));
    assert_eq!(reparsed.controller_events(), controllers_before);

    let (c3, doc3, source3) = reimport(&file.bytes);
    assert_eq!(doc3.format, SmfFormat::Format1);
    assert_eq!(note_tuples(&c3.live().midi_sources[&source3]), notes_before);
    assert_eq!(doc3.controller_events(), controllers_before);
}

#[path = "tim_02_smf_roundtrip/cross_track_pairing.rs"]
mod cross_track_pairing;

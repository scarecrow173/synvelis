//! #1444: standard FF58 field semantics and legacy serialization identity.
//! The fixtures contain metadata only, with no executable MIDI note events.

use synvelis_project::diff::{ObjectKind, SemanticObjectRef};
use synvelis_project::render_input::canonical_entity_digest;
use synvelis_project::snapshot::{
    BlobRead, ContentDigest, IndexGeneration, SnapshotCancel, SnapshotLocator, SnapshotResolver,
    VcsBytesPort, VcsFileRead, VcsLocator, VcsPortError,
};
use synvelis_project::*;

// These independent literals model the pre-fix serializer's wire shape.
// The old fingerprint is the big-endian first 8 bytes of SHA-256 over
// ["format0",480,tracks] with the legacy names *and declaration order*.
const LEGACY_FINGERPRINT: u64 = 7_815_805_232_770_883_014;
const LEGACY_DOCUMENT: &str = concat!(
    r#"{"format":"format0","division":480,"tracks":[{"events":[{"tick":0,"kind":{"kind":"time_signature","numerator":6,"denominator":3,"thirtyseconds":36,"clocks":8}},{"tick":0,"kind":{"kind":"end_of_track"}}]}],"#,
    r#""provenance":{"bytes":[77,84,104,100,0,0,0,6,0,0,0,1,1,224,77,84,114,107,0,0,0,12,0,255,88,4,6,3,36,8,0,255,47,0],"chunks":[{"kind":"m_trk","track":0}],"fingerprint":7815805232770883014}}"#,
);
const LEGACY_RENDER_DIGEST: &str =
    "sha256:a5032c5dbbb11414188fee395592dd15a5b8c23b7f1e755793284f8ee10fc1cf";

// MThd, format 0, one track, 480 PPQN; 6/8, 36 clocks/click, 8
// notated 32nd notes/quarter. EOT at frame zero.
const FORMAT0: &[u8] = b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x01\xe0MTrk\x00\x00\x00\x0c\x00\xff\x58\x04\x06\x03\x24\x08\x00\xff\x2f\x00";
// Format 1 includes conventional 4/4 (24/8) and an intentionally
// non-default, asymmetric 5/8 (18/7); no interpretation or rewriting.
const FORMAT1: &[u8] = b"MThd\x00\x00\x00\x06\x00\x01\x00\x02\x01\xe0MTrk\x00\x00\x00\x0c\x00\xff\x58\x04\x04\x02\x18\x08\x00\xff\x2f\x00MTrk\x00\x00\x00\x0c\x00\xff\x58\x04\x05\x03\x12\x07\x00\xff\x2f\x00";

fn options(format: SmfFormat, division: u32) -> SmfExportOptions {
    SmfExportOptions { format, division }
}

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0), "ff58-legacy"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn import_document(document: SmfDocument) -> (ProjectController, SourceId) {
    let mut controller = controller();
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op: ProjectOp::ImportMidiSmf { document },
        })
        .unwrap();
    let source = *controller.live().smf_documents.keys().next().unwrap();
    (controller, source)
}

fn signature(numerator: u8, denominator: u8, clocks: u8, thirtyseconds: u8) -> SmfEventKind {
    SmfEventKind::TimeSignature {
        numerator,
        denominator,
        clocks,
        thirtyseconds,
    }
}

fn assert_payload(bytes: &[u8], expected: [u8; 7]) {
    assert_eq!(
        bytes
            .windows(7)
            .filter(|window| *window == expected.as_slice())
            .count(),
        1,
        "canonical FF58 payload was absent or duplicated"
    );
}

#[test]
fn standard_ff58_decode_and_nonidentity_encode_have_independent_oracles() {
    // Correctness of the public fields is distinct from wire roundtrip.
    let doc0 = parse_smf(FORMAT0).unwrap();
    assert_eq!(doc0.tracks[0].events[0].kind, signature(6, 3, 36, 8));
    let doc1 = parse_smf(FORMAT1).unwrap();
    assert_eq!(doc1.tracks[0].events[0].kind, signature(4, 2, 24, 8));
    assert_eq!(doc1.tracks[1].events[0].kind, signature(5, 3, 18, 7));

    // A different division forces actual encode, not raw-byte replay.
    let (c0, s0) = import_document(doc0);
    let file0 = export_smf(c0.live(), &s0, &options(SmfFormat::Format0, 960)).unwrap();
    assert_payload(&file0.bytes, [0xff, 0x58, 4, 6, 3, 36, 8]);
    assert!(
        !file0
            .bytes
            .windows(7)
            .any(|w| w == [0xff, 0x58, 4, 6, 3, 8, 36])
    );
    let (c1, s1) = import_document(doc1);
    let file1 = export_smf(c1.live(), &s1, &options(SmfFormat::Format1, 960)).unwrap();
    assert_payload(&file1.bytes, [0xff, 0x58, 4, 4, 2, 24, 8]);
    assert_payload(&file1.bytes, [0xff, 0x58, 4, 5, 3, 18, 7]);

    // A freshly authored document without provenance exercises the
    // writer independently of any parser or legacy swaps.
    let mut authored = parse_smf(FORMAT0).unwrap();
    authored.provenance = None;
    authored.tracks[0].events[0].kind = signature(6, 3, 42, 5);
    let (c, source) = import_document(authored);
    let file = export_smf(c.live(), &source, &options(SmfFormat::Format0, 480)).unwrap();
    assert_payload(&file.bytes, [0xff, 0x58, 4, 6, 3, 42, 5]);
}

#[test]
fn legacy_document_bytes_fingerprint_and_edited_original_eligibility_survive() {
    let parsed = parse_smf(FORMAT0).unwrap();
    assert_eq!(parsed.tracks[0].events[0].kind, signature(6, 3, 36, 8));
    assert_eq!(
        parsed.provenance.as_ref().unwrap().fingerprint,
        LEGACY_FINGERPRINT
    );
    assert_eq!(serde_json::to_string(&parsed).unwrap(), LEGACY_DOCUMENT);
    let mut old: SmfDocument = serde_json::from_str(LEGACY_DOCUMENT).unwrap();
    assert_eq!(old, parsed);
    assert_eq!(old.tracks[0].events[0].kind, signature(6, 3, 36, 8));
    assert_eq!(
        old.identity_bytes(&options(SmfFormat::Format0, 480)),
        Some(FORMAT0)
    );

    // The unversioned pre-v17 document (no raw provenance) is also
    // correctly decoded. It must not gain an original identity.
    let without_provenance = LEGACY_DOCUMENT.split_once(r#","provenance":"#).unwrap();
    let old_no_raw: SmfDocument =
        serde_json::from_str(&format!("{}}}", without_provenance.0)).unwrap();
    assert_eq!(old_no_raw.tracks[0].events[0].kind, signature(6, 3, 36, 8));
    assert_eq!(
        old_no_raw.identity_bytes(&options(SmfFormat::Format0, 480)),
        None
    );

    old.tracks[0].events[0].kind = signature(6, 3, 42, 5);
    let edited: SmfDocument = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
    assert_eq!(
        edited.provenance.as_ref().unwrap().fingerprint,
        LEGACY_FINGERPRINT
    );
    assert_eq!(
        edited.identity_bytes(&options(SmfFormat::Format0, 480)),
        None
    );
    let (c, source) = import_document(edited);
    let file = export_smf(c.live(), &source, &options(SmfFormat::Format0, 480)).unwrap();
    assert_payload(&file.bytes, [0xff, 0x58, 4, 6, 3, 42, 5]);
}

struct LegacyVcs(Vec<u8>);
impl VcsBytesPort for LegacyVcs {
    fn index_generation(&self, _: &str) -> Result<IndexGeneration, VcsPortError> {
        Err(VcsPortError::Unavailable {
            detail: "committed read only".into(),
        })
    }

    fn read_file(&self, locator: &VcsLocator, path: &str) -> Result<VcsFileRead, VcsPortError> {
        assert_eq!(
            locator,
            &VcsLocator::Committed {
                repository_id: "legacy".into(),
                fixed_revision: "old-cas".into(),
                project_path: "p.json".into(),
            }
        );
        assert_eq!(path, "p.json");
        Ok(VcsFileRead::Present(self.0.clone()))
    }

    fn read_blob(&self, _: &VcsLocator, _: &str) -> Result<BlobRead, VcsPortError> {
        Ok(BlobRead::Absent)
    }
}

#[test]
fn legacy_schema25_snapshot_cas_and_render_input_digest_are_unchanged() {
    let old: SmfDocument = serde_json::from_str(LEGACY_DOCUMENT).unwrap();
    // The public operation applies a legacy-decoded document; ProjectOp
    // itself is intentionally not Serde. Save supplies the production
    // snapshot envelope (including the allocated SourceId/watermark).
    let (mut c, source) = import_document(old);
    let mut generated = InMemoryStore::new();
    let state = c.save(&mut generated).unwrap();
    let new_bytes = generated.read_snapshot(&state.head).unwrap();
    let mut envelope: SnapshotEnvelope = serde_json::from_slice(&new_bytes).unwrap();
    assert_eq!(envelope.schema_version, 27);
    let current_document = serde_json::to_string(&envelope.project.smf_documents[&source]).unwrap();
    assert_eq!(current_document, LEGACY_DOCUMENT);
    // Construct the legacy schema25 envelope independently.
    envelope.schema_version = 25;
    envelope.project.smf_documents.clear();
    let envelope_without_smf = serde_json::to_string(&envelope).unwrap();
    let raw_old = envelope_without_smf.replacen(
        r#""smf_documents":{}"#,
        &format!(
            r#""smf_documents":{{"{}":{LEGACY_DOCUMENT}}}"#,
            source.to_tagged()
        ),
        1,
    );
    // The affected part is the independent, literal old JSON, rather
    // than serializing the new Rust value to define its own oracle.
    let generated_with_legacy_version = std::str::from_utf8(&new_bytes).unwrap().replacen(
        r#""schema_version":27"#,
        r#""schema_version":25"#,
        1,
    );
    assert_eq!(generated_with_legacy_version, raw_old);
    let legacy_digest = ContentDigest::sha256(raw_old.as_bytes());

    let mut store = InMemoryStore::new();
    let head = store
        .save_cas(
            &envelope.project_id.to_tagged(),
            None,
            envelope.revision,
            raw_old.as_bytes(),
        )
        .unwrap();
    let mut restored = controller();
    restored.load(&store).unwrap();
    assert_eq!(
        restored.live().smf_documents[&source].tracks[0].events[0].kind,
        signature(6, 3, 36, 8)
    );
    let migrated = restored.save(&mut store).unwrap();
    assert_ne!(migrated.head, head);
    assert_eq!(store.read_snapshot(&head).unwrap(), raw_old.as_bytes());
    let migrated_bytes = store.read_snapshot(&migrated.head).unwrap();
    let migrated_envelope: SnapshotEnvelope = serde_json::from_slice(&migrated_bytes).unwrap();
    assert_eq!(migrated_envelope.schema_version, 27);
    assert_eq!(
        serde_json::to_string(&migrated_envelope.project.smf_documents[&source]).unwrap(),
        LEGACY_DOCUMENT
    );

    let object = SemanticObjectRef {
        project_id: envelope.project_id,
        kind: ObjectKind::SmfDocument,
        stable_id: source.to_tagged(),
        lineage: None,
    };
    assert_eq!(
        canonical_entity_digest(restored.live(), &object)
            .unwrap()
            .to_string(),
        LEGACY_RENDER_DIGEST
    );

    // Resolve the same old bytes through the production immutable VCS
    // snapshot reader. The fake provides only a pinned, read-only blob;
    // this test does not claim an OS Git transport/remote verification.
    let resolver = SnapshotResolver::new();
    let cancel = SnapshotCancel::default();
    let vcs = LegacyVcs(raw_old.into_bytes());
    let snapshot = resolver
        .resolve_vcs(
            &vcs,
            &SnapshotLocator::VcsCommitted {
                repository_id: "legacy".into(),
                fixed_revision: "old-cas".into(),
                project_path: "p.json".into(),
            },
            &cancel,
        )
        .unwrap();
    assert_eq!(snapshot.identity.schema_version, 25);
    assert_eq!(
        snapshot.projection.projection_version(),
        synvelis_project::store::SCHEMA_VERSION
    );
    assert_eq!(snapshot.identity.digest, legacy_digest);
    let project = snapshot.projection.project();
    assert_eq!(
        project.smf_documents[&source].tracks[0].events[0].kind,
        signature(6, 3, 36, 8)
    );
    assert_eq!(
        canonical_entity_digest(project, &object)
            .unwrap()
            .to_string(),
        LEGACY_RENDER_DIGEST
    );
    assert_eq!(
        export_smf(project, &source, &options(SmfFormat::Format0, 480))
            .unwrap()
            .bytes,
        FORMAT0
    );
}

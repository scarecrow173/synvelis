//! Migration and immutable-project invariants for authored SMF clip velocity.
use serde_json::Value;
use synvelis_project::{
    ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command, ContentDigest, CounterIdGenerator,
    Error, InMemoryStore, MusicalDuration, MusicalTick, PlaybackMapping, Project,
    ProjectController, ProjectId, ProjectOp, ProjectRevision, ProjectStore, SCHEMA_VERSION,
    SourceFrame, SourceRange, TimeAnchor, parse_smf,
    smf::{SmfClipNoteVelocityTarget, SmfNoteOccurrence},
};

// PPQN 960, track 0 ordinal 0 starts a single note on channel 3.
const RAW: &[u8] =
    b"MThd\0\0\0\x06\0\0\0\x01\x03\xc0MTrk\0\0\0\x0c\0\x93\x3c\x64\x30\x83\x3c\0\0\xff\x2f\0";

fn controller() -> ProjectController {
    // The v23 and v24 fixtures below must not contain the v25 solo policy.
    let mut legacy = Project::new(ProjectId::new(9), "authored-smf-velocity");
    legacy.routing.solo_policy = synvelis_project::routing::SoloRoutingPolicy::LegacyStripSet;
    ProjectController::new(legacy, Box::new(CounterIdGenerator::new(1)))
}

fn apply(c: &mut ProjectController, op: ProjectOp) -> Result<ProjectRevision, Error> {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
}

fn fixture() -> (ProjectController, ClipId, SmfClipNoteVelocityTarget) {
    let mut c = controller();
    apply(
        &mut c,
        ProjectOp::ImportMidiSmf {
            document: parse_smf(RAW).unwrap(),
        },
    )
    .unwrap();
    let source_id = *c.live().midi_sources.keys().next().unwrap();
    apply(
        &mut c,
        ProjectOp::AddTrack {
            name: "MIDI".into(),
        },
    )
    .unwrap();
    let track_id = *c.live().tracks.keys().next().unwrap();
    apply(&mut c, ProjectOp::AddLane { track_id }).unwrap();
    let lane_id = *c.live().lanes.keys().next().unwrap();
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(0)),
                extent: ClipExtent::Musical(MusicalDuration::new(960).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(960).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    )
    .unwrap();
    let clip = *c.live().clips.keys().next().unwrap();
    let binding = c
        .live()
        .preview_smf_note_binding(
            source_id,
            SmfNoteOccurrence {
                track: 0,
                ordinal: 0,
            },
        )
        .unwrap();
    (c, clip, SmfClipNoteVelocityTarget::from(&binding))
}

fn save(c: &mut ProjectController, store: &mut InMemoryStore) -> Value {
    let saved = c.save(store).unwrap();
    serde_json::from_slice(&store.read_snapshot(&saved.head).unwrap()).unwrap()
}

fn simulated_version(mut value: Value, revision: ProjectRevision, version: u32) -> InMemoryStore {
    value["schema_version"] = version.into();
    let mut store = InMemoryStore::new();
    store
        .save(
            "synthetic-older-snapshot",
            revision,
            &serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
    store
}

#[test]
fn authored_smf_velocity_is_v24_only_and_ordinary_v23_remains_readable() {
    let (mut c, clip_id, target) = fixture();
    let mut current = InMemoryStore::new();
    let plain = save(&mut c, &mut current);
    assert_eq!(SCHEMA_VERSION, 32);
    assert!(plain["project"].get("smf_clip_note_velocities").is_none());
    let mut migrated = controller();
    migrated
        .load(&simulated_version(plain, c.live_revision(), 23))
        .unwrap();
    assert_eq!(migrated.live(), c.live());

    apply(
        &mut c,
        ProjectOp::SetSmfClipNoteVelocity {
            clip_id,
            target,
            velocity: 121,
        },
    )
    .unwrap();
    let authored = save(&mut c, &mut current);
    assert_eq!(authored["schema_version"], SCHEMA_VERSION);
    assert_eq!(
        authored["project"]["smf_clip_note_velocities"][clip_id.to_tagged()]
            [target.note.to_tagged()]["velocity"],
        121
    );
    let old_data = migrated.live().clone();
    let old_revision = migrated.live_revision();
    let old_owner = migrated.baseline_identity();
    let forged = simulated_version(authored.clone(), c.live_revision(), 23);
    assert!(matches!(
        migrated.load(&forged), Err(Error::Validation(reason))
        if reason.contains("SMF clip note velocity edits require schema v24")
    ));
    assert_eq!(migrated.live(), &old_data);
    assert_eq!(migrated.live_revision(), old_revision);
    assert!(old_owner.matches(&migrated));

    migrated
        .load(&simulated_version(authored, c.live_revision(), 24))
        .unwrap();
    assert_eq!(migrated.live(), c.live());
    let overlay = migrated
        .live()
        .prepare_smf_clip_velocities(clip_id)
        .unwrap();
    assert_eq!(
        (
            overlay[&target.note].channel,
            overlay[&target.note].velocity
        ),
        (3, 121)
    );
    assert_eq!(
        migrated.live().midi_sources[&target.source].notes[&target.note].velocity,
        100
    );
    assert_eq!(
        ContentDigest::sha256(
            &migrated.live().smf_documents[&target.source]
                .provenance
                .as_ref()
                .unwrap()
                .bytes
        ),
        target.original_digest,
    );
}

#[test]
fn authored_smf_velocity_can_clear_or_remove_clip_without_orphaning_edit_state() {
    let (mut c, clip_id, target) = fixture();
    let set = |velocity| ProjectOp::SetSmfClipNoteVelocity {
        clip_id,
        target,
        velocity,
    };
    assert!(apply(&mut c, set(0)).is_err());
    apply(&mut c, set(121)).unwrap();
    let edited = c.live().clone();
    assert!(apply(&mut c, set(121)).is_err());
    assert!(apply(&mut c, ProjectOp::DetachClipSource { clip_id }).is_err());
    assert!(matches!(
        apply(&mut c, ProjectOp::SplitClip {
            clip_id,
            at: MusicalTick::new(120),
            clip_b_source_offset: SourceFrame::new(120).unwrap(),
        }),
        Err(Error::Validation(s)) if s.contains("velocity edits before splitting")
    ));
    assert_eq!(c.live(), &edited);

    apply(&mut c, set(100)).unwrap();
    assert!(
        c.live()
            .prepare_smf_clip_velocities(clip_id)
            .unwrap()
            .is_empty()
    );
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &edited);

    apply(&mut c, ProjectOp::RemoveClip { clip_id }).unwrap();
    assert!(c.live().smf_clip_note_velocities.is_empty());
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &edited);
}

#[test]
fn forged_v24_velocity_edits_never_replace_a_live_project() {
    let (mut c, clip_id, target) = fixture();
    apply(
        &mut c,
        ProjectOp::SetSmfClipNoteVelocity {
            clip_id,
            target,
            velocity: 121,
        },
    )
    .unwrap();
    let authored = save(&mut c, &mut InMemoryStore::new());
    let owner = c.baseline_identity();
    let revision = c.live_revision();
    let before = c.live().clone();
    let key = clip_id.to_tagged();
    let note = target.note.to_tagged();
    let state = |mut data: Value, case| {
        let notes = &mut data["project"]["smf_clip_note_velocities"][&key];
        match case {
            "zero" => notes[&note]["velocity"] = 0.into(),
            "non-midi" => notes[&note]["velocity"] = 128.into(),
            "redundant" => notes[&note]["velocity"] = 100.into(),
            "wrong-original" => {
                notes[&note]["target"]["original_digest"] =
                    serde_json::to_value(ContentDigest::sha256(b"other")).unwrap();
            }
            "not-an-onset" => notes[&note]["target"]["onset"]["ordinal"] = 1.into(),
            "empty-set" => *notes = serde_json::json!({}),
            _ => unreachable!(),
        }
        data
    };
    for case in [
        "zero",
        "non-midi",
        "redundant",
        "wrong-original",
        "not-an-onset",
        "empty-set",
    ] {
        let invalid = simulated_version(state(authored.clone(), case), revision, 24);
        assert!(c.load(&invalid).is_err(), "accepted forged edit {case}");
        assert_eq!(c.live(), &before, "partial load on {case}");
        assert_eq!(c.live_revision(), revision);
        assert!(owner.matches(&c));
    }
}

#[test]
fn v23_candidate_reopens_without_rewriting_bytes_and_refuses_v24_payload_disguised_as_v23() {
    use synvelis_project::variant::{
        BranchContentRef, BranchContentStore, BranchRevision, DirectoryBranchContentStore,
        VariantError, VariantScope, decode_candidate, scope_digest,
    };

    let (mut c, clip_id, note) = fixture();
    let scope = VariantScope::MidiClip { clip: clip_id };
    let initial = c.live().clone();
    let raw = serde_json::to_vec(&initial).unwrap();
    // v23 candidates used the same JSON, with no serialized empty overlay.
    assert!(
        serde_json::from_slice::<Value>(&raw)
            .unwrap()
            .get("smf_clip_note_velocities")
            .is_none()
    );
    let hash = ContentDigest::sha256(&raw);
    let scope_at_fork = scope_digest(&initial, &scope).unwrap();
    let folder = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-v23-candidate-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ));
    let capture = |payload_digest, schema_version| BranchContentRef::Captured {
        revision: BranchRevision::new(7),
        payload_digest,
        scope_digest: scope_at_fork,
        schema_version,
    };
    DirectoryBranchContentStore::new(&folder)
        .put(&hash, &raw)
        .unwrap();

    let mut reopened = DirectoryBranchContentStore::new(folder);
    let original_path = std::fs::read_dir(reopened.root())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let candidate = decode_candidate(&reopened, &capture(hash, 23)).unwrap();
    assert_eq!(candidate, initial);
    assert_eq!(
        decode_candidate(&reopened, &capture(hash, 24)).unwrap(),
        initial
    );
    assert_eq!(
        decode_candidate(&reopened, &capture(hash, 25)).unwrap(),
        initial
    );
    assert_eq!(scope_digest(&candidate, &scope).unwrap(), scope_at_fork);
    assert_eq!(reopened.get(&hash).unwrap(), Some(raw.clone()));

    for version in [22, SCHEMA_VERSION + 1] {
        assert!(matches!(
            decode_candidate(&reopened, &capture(hash, version)),
            Err(VariantError::CandidateUnavailable { .. })
        ));
    }
    let missing = ContentDigest::sha256(b"missing");
    assert!(matches!(
        decode_candidate(&reopened, &capture(missing, 23)),
        Err(VariantError::CandidateUnavailable { .. })
    ));
    apply(
        &mut c,
        ProjectOp::SetSmfClipNoteVelocity {
            clip_id,
            target: note,
            velocity: 121,
        },
    )
    .unwrap();
    let authored = serde_json::to_vec(c.live()).unwrap();
    let authored_hash = ContentDigest::sha256(&authored);
    reopened.put(&authored_hash, &authored).unwrap();
    assert!(matches!(
        decode_candidate(&reopened, &capture(authored_hash, 23)),
        Err(VariantError::CandidateUnavailable { detail })
            if detail.contains("SMF clip note velocity edits require schema v24")
    ));
    let current = decode_candidate(&reopened, &capture(authored_hash, 24)).unwrap();
    assert_eq!(current, *c.live());
    assert_eq!(reopened.get(&hash).unwrap(), Some(raw));

    // Corrupt only this scratch fixture after proving ordinary reads did
    // not rewrite it. Reject even if the filename is the original digest.
    std::fs::write(original_path, b"corrupted bytes").unwrap();
    assert!(matches!(
        decode_candidate(&reopened, &capture(hash, 23)),
        Err(VariantError::CandidateUnavailable { detail }) if detail.contains("payload digest mismatch")
    ));
}

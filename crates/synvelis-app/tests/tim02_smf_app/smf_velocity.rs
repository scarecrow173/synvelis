use ruviform_media_core::{
    MidiChannel, MidiController, MidiEvent, MidiGroup, MidiKind, MidiValue, NoteKey,
};
use synvelis_project::{
    ClipId, ContentDigest, Project, SourceId,
    diff::{ObjectKind, SemanticObjectRef},
    render_input::canonical_entity_digest,
    smf::{SmfClipNoteVelocityTarget, SmfNoteOccurrence},
};

use super::{
    Fixture, add_midi_clip, cc, eot, ev, fixture, import, json, live_project, mtrk, note_off,
    note_on, ok, smf_file, write_smf,
};

fn source_fixture(f: &mut Fixture, duplicate: bool) -> (SourceId, Vec<u8>) {
    let (other_velocity, other_release) = if duplicate { (100, 0) } else { (90, 480) };
    let original = smf_file(
        0,
        960,
        &[mtrk(&[
            ev(0, &cc(3, 64, 127)),
            ev(0, &note_on(3, 60, 100)),
            ev(0, &note_on(7, 60, other_velocity)),
            ev(480, &note_off(3, 60, 0)),
            ev(0, &cc(3, 64, 0)),
            ev(other_release, &note_off(7, 60, 0)),
            ev(0, &eot()),
        ])],
    );
    let path = write_smf(&f.root, "velocity-original.mid", &original);
    let tagged = import(f, &path);
    add_midi_clip(f, &tagged);
    (SourceId::from_tagged(&tagged).unwrap(), original)
}

fn wire(channel: u8, kind: MidiKind) -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(channel).unwrap(),
        kind,
    }
}

fn on(channel: u8, velocity: u8) -> MidiEvent {
    wire(
        channel,
        MidiKind::NoteOn {
            key: NoteKey::new(60).unwrap(),
            velocity: MidiValue::from_u7(velocity),
        },
    )
}

fn off(channel: u8) -> MidiEvent {
    wire(
        channel,
        MidiKind::NoteOff {
            key: NoteKey::new(60).unwrap(),
            velocity: MidiValue::from_u7(0),
        },
    )
}

fn control(channel: u8, controller: u8, value: u8) -> MidiEvent {
    wire(
        channel,
        MidiKind::ControlChange {
            controller: MidiController::new(controller).unwrap(),
            value: MidiValue::from_u7(value),
        },
    )
}

fn independent_wire_oracle(velocity: u8) -> Vec<(i64, MidiEvent)> {
    vec![
        (0, control(3, 64, 127)),
        (0, on(3, velocity)),
        (0, on(7, 90)),
        (12_000, off(3)),
        (12_000, control(3, 64, 0)),
        (24_000, off(7)),
        (48_000, control(3, 123, 0)),
        (48_000, control(7, 123, 0)),
    ]
}

fn attach_loaded_project(f: &mut Fixture, bundle: &str) {
    // New/Open intentionally detach an old engine. This headless fixture
    // has no product composer, so attach its matching control adapter.
    let config = super::session_config(std::path::Path::new(bundle).join("media"));
    f.engine = synvelis_app::SessionRoutingEngine::new(config);
    let mut service = f.svc.borrow_mut();
    let app = service.app_mut();
    app.attach_routing_engine(f.engine.clone());
    app.workspace_mut().session_mut().notify_committed_change();
}

#[track_caller]
fn events(f: &Fixture, clip: ClipId) -> Vec<(i64, MidiEvent)> {
    let witness = f
        .engine
        .midi_clip_evidence()
        .into_iter()
        .find(|evidence| evidence.clip_id == clip)
        .expect("production clip evidence");
    assert_eq!(witness.error, None);
    witness.events
}

fn render_clip_fingerprint(project: &Project, clip: ClipId) -> ContentDigest {
    canonical_entity_digest(
        project,
        &SemanticObjectRef {
            project_id: project.project_id,
            stable_id: clip.to_tagged(),
            kind: ObjectKind::Clip,
            lineage: None,
        },
    )
    .unwrap()
}

#[test]
fn authored_smf_velocity_plays_only_one_clip_and_reopens_after_single_undo() {
    let mut f = fixture("smf-velocity-authored");
    let bundle = f.root.join("project").to_string_lossy().into_owned();
    ok(
        &mut f.rt,
        "syn.project.new",
        json!({ "path": bundle, "name": "velocity" }),
    );
    attach_loaded_project(&mut f, &bundle);
    let (source, original_file) = source_fixture(&mut f, false);
    add_midi_clip(&f, &source.to_tagged());
    let before = live_project(&f);
    let clip = *before.clips.keys().next().unwrap();
    let sibling = *before.clips.keys().last().unwrap();
    assert_ne!(clip, sibling);
    assert_eq!(events(&f, clip), independent_wire_oracle(100));
    let occurrence = SmfNoteOccurrence {
        track: 0,
        ordinal: 1,
    };
    let target = SmfClipNoteVelocityTarget::from(
        &before.preview_smf_note_binding(source, occurrence).unwrap(),
    );
    {
        let mut svc = f.svc.borrow_mut();
        let session = svc.app().workspace().session();
        let revision = session.revision();
        let owner = session.controller().baseline_identity();
        let receipt = svc
            .app_mut()
            .set_smf_clip_note_velocity(&owner, revision, clip, target, 113)
            .unwrap();
        assert_eq!(receipt.0, revision.0 + 1);
        assert!(
            svc.app_mut()
                .set_smf_clip_note_velocity(&owner, revision, clip, target, 114)
                .is_err()
        );
    }
    let edited = live_project(&f);
    assert_eq!(edited.midi_sources, before.midi_sources);
    assert_eq!(edited.smf_documents, before.smf_documents);
    assert_eq!(
        edited.smf_documents[&source]
            .provenance
            .as_ref()
            .unwrap()
            .bytes,
        original_file
    );
    assert_ne!(
        render_clip_fingerprint(&edited, clip),
        render_clip_fingerprint(&before, clip)
    );
    assert_eq!(
        render_clip_fingerprint(&edited, sibling),
        render_clip_fingerprint(&before, sibling)
    );
    assert_eq!(events(&f, clip), independent_wire_oracle(113));
    assert_eq!(events(&f, sibling), independent_wire_oracle(100));

    ok(&mut f.rt, "syn.project.undo", json!({}));
    assert_eq!(events(&f, clip), independent_wire_oracle(100));
    assert!(live_project(&f).smf_clip_note_velocities.is_empty());
    ok(&mut f.rt, "syn.project.redo", json!({}));
    assert_eq!(events(&f, clip), independent_wire_oracle(113));

    ok(&mut f.rt, "syn.project.save", json!({}));
    let mut reopened = fixture("smf-velocity-saved");
    ok(
        &mut reopened.rt,
        "syn.project.open",
        json!({ "path": bundle }),
    );
    attach_loaded_project(&mut reopened, &bundle);
    assert_eq!(events(&reopened, clip), independent_wire_oracle(113));
    assert_eq!(events(&reopened, sibling), independent_wire_oracle(100));
    assert_eq!(
        live_project(&reopened).smf_clip_note_velocities,
        edited.smf_clip_note_velocities
    );
}

#[test]
fn authored_smf_velocity_refuses_ambiguous_original_and_preserves_session_state() {
    let mut f = fixture("smf-velocity-ambiguous-authored");
    let (source, original) = source_fixture(&mut f, true);
    let before = live_project(&f);
    let clip = *before.clips.keys().next().unwrap();
    let target = SmfClipNoteVelocityTarget {
        source,
        original_digest: ContentDigest::sha256(&original),
        onset: SmfNoteOccurrence {
            track: 0,
            ordinal: 1,
        },
        note: *before.midi_sources[&source].notes.keys().next().unwrap(),
    };
    let mut svc = f.svc.borrow_mut();
    let session = svc.app().workspace().session();
    let revision = session.revision();
    let owner = session.controller().baseline_identity();
    assert!(
        svc.app_mut()
            .set_smf_clip_note_velocity(&owner, revision, clip, target, 113)
            .is_err()
    );
    assert_eq!(svc.app().workspace().session().revision(), revision);
    assert_eq!(svc.app().workspace().session().project(), &before);
}

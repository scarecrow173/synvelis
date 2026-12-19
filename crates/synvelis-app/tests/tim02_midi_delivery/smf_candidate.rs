use ruviform_media_core::MidiValue;
use serde_json::json;
use synvelis_project::smf::{SmfClipNoteVelocityTarget, SmfNoteOccurrence};
use synvelis_project::variant::{DirectoryBranchContentStore, decode_candidate};
use synvelis_project::{BranchId, ClipId, VariantSetId};
use synvelis_workspace::variant_diff::{
    BranchPin, NativeSmfCandidateCommand as Action, NativeSmfCandidateReceipt as Receipt,
};

use super::{
    Fixture, MidiKind, PumpPolicy, add_midi_clip, add_track_strip, apply_play, attach_and_rebuild,
    bind_instrument_host, delivered, eot, ev, fixture, import_midi, insert_instrument, mtrk,
    note_off, note_on, scratch,
};

fn native_candidate(h: &mut Fixture, action: &Action) -> Receipt {
    let session = h.app.workspace().session();
    let owner = session.controller().baseline_identity();
    h.app
        .native_smf_candidate(&owner, session.revision(), action)
        .unwrap()
}

fn pin(h: &Fixture, set: VariantSetId, branch: BranchId) -> BranchPin {
    BranchPin {
        branch,
        revision: h.app.workspace().session().project().variant_sets[&set].branches[&branch]
            .content
            .revision(),
    }
}

fn add_from(h: &mut Fixture, set: VariantSetId, clip: ClipId, parent: BranchId) -> BranchId {
    let parent = pin(h, set, parent);
    let Receipt::Added(branch) = native_candidate(h, &Action::Add { set, clip, parent }) else {
        panic!("no new candidate branch");
    };
    branch.branch
}

fn note_on_velocities(h: &Fixture) -> Vec<(i64, u8, u8)> {
    delivered(h.instances.as_ref().unwrap(), 0)
        .into_iter()
        .filter_map(|r| {
            let MidiKind::NoteOn { velocity, .. } = r.event.kind else {
                return None;
            };
            Some((
                r.abs_frame,
                r.event.channel.get(),
                MidiValue::as_u7(velocity),
            ))
        })
        .collect()
}

#[test]
#[allow(clippy::too_many_lines)] // Linear real-store/compare/adopt/transport scenario.
fn local_smf_b_candidate_adopts_through_existing_workspace_and_reaches_instrument() {
    let mut fixture = fixture("candidate-velocity-adopt");
    let bundle = scratch("candidate-velocity-bundle").join("project");
    let path = bundle.to_str().unwrap();
    fixture
        .app
        .project_new(path, Some("three candidates"))
        .unwrap();

    let mut raw = b"MThd\0\0\0\x06\0\0\0\x01\x03\xc0".to_vec();
    raw.extend(mtrk(&[
        ev(0, &[0xb3, 64, 127]),
        ev(0, &note_on(3, 60, 100)),
        ev(48, &note_off(3, 60, 0)),
        ev(0, &[0xb3, 64, 0]),
        ev(48, &eot()),
    ]));
    let source = import_midi(&mut fixture, &raw);
    let (_, strip, lane) = add_track_strip(&mut fixture);
    let node = insert_instrument(&mut fixture, strip);
    bind_instrument_host(&mut fixture, node);
    let clip = add_midi_clip(&mut fixture, lane, source, 0, 96);
    let linked = add_midi_clip(&mut fixture, lane, source, 120, 96);
    attach_and_rebuild(&mut fixture);
    let target = SmfClipNoteVelocityTarget::from(
        &fixture
            .app
            .workspace()
            .session()
            .project()
            .preview_smf_note_binding(
                source,
                SmfNoteOccurrence {
                    track: 0,
                    ordinal: 1,
                },
            )
            .unwrap(),
    );
    let Receipt::Forked(fork) = native_candidate(&mut fixture, &Action::Fork { clip }) else {
        panic!("no initial variant set");
    };
    let set = fork.variant_set;
    let a = fork.candidate;
    let b = add_from(&mut fixture, set, clip, a);
    let c = add_from(&mut fixture, set, clip, a);
    let old_b = pin(&fixture, set, b);
    let edit = Action::EditVelocity {
        set,
        clip,
        candidate: old_b.clone(),
        target,
        velocity: 113,
    };
    assert!(matches!(
        native_candidate(&mut fixture, &edit),
        Receipt::Edited(_)
    ));
    let current_b = pin(&fixture, set, b);
    assert_ne!(old_b, current_b);
    let session = fixture.app.workspace().session();
    let owner = session.controller().baseline_identity();
    let revision = session.revision();
    assert!(
        fixture
            .app
            .native_smf_candidate(&owner, revision, &edit)
            .is_err()
    );
    assert_eq!(fixture.app.workspace().session().revision(), revision);
    let before = fixture.app.workspace().session().project().clone();
    assert!(before.smf_clip_note_velocities.is_empty());
    let store = DirectoryBranchContentStore::for_bundle(&bundle);
    for branch in [a, b, c] {
        let proj =
            decode_candidate(&store, &before.variant_sets[&set].branches[&branch].content).unwrap();
        assert_eq!(
            proj.smf_clip_note_velocities.contains_key(&clip),
            branch == b
        );
        assert!(!proj.smf_clip_note_velocities.contains_key(&linked));
        assert_eq!(proj.midi_sources, before.midi_sources);
        assert_eq!(proj.smf_documents, before.smf_documents);
    }

    let view = fixture
        .app
        .op_variant_diff_visual(&json!({"action":"open"}))
        .unwrap();
    let view_id = view["view_id"].as_str().unwrap();
    let left = pin(&fixture, set, a);
    assert!(
        fixture
            .app
            .op_variant_diff_action(&json!({
                "view_id":view_id,"action":"compare","left":left,"right":current_b
            }))
            .is_ok()
    );
    let mut adopt = json!({
        "view_id":view_id,"action":"adopt","branch":current_b.branch,"revision":current_b.revision.0
    });
    assert!(fixture.app.op_variant_diff_action(&adopt).is_err());
    assert_eq!(fixture.app.workspace().session().revision(), revision);
    adopt["approval"] = json!("test-host-confirmed");
    let committed = fixture.app.op_variant_diff_action(&adopt).unwrap();
    assert_eq!(committed["receipt"]["project"]["undo_steps"], 1);
    assert_eq!(
        fixture.app.workspace().session().revision().0,
        revision.0 + 1
    );

    fixture.app.op_project_undo().unwrap();
    assert!(
        fixture
            .app
            .workspace()
            .session()
            .project()
            .smf_clip_note_velocities
            .is_empty()
    );
    fixture.app.op_project_redo().unwrap();
    let project = fixture.app.workspace().session().project().clone();
    assert_eq!(project.variant_sets[&set].adopted, b);
    assert_eq!(
        project.smf_documents[&source]
            .provenance
            .as_ref()
            .unwrap()
            .bytes,
        raw
    );
    assert_eq!(project.midi_sources, before.midi_sources);

    fixture.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&fixture, node);
    fixture.engine.run(22, PumpPolicy::Every(1)).unwrap();
    assert_eq!(note_on_velocities(&fixture), [(0, 3, 113), (3_000, 3, 100)]);
    let released = delivered(fixture.instances.as_ref().unwrap(), 0)
        .into_iter()
        .filter_map(|r| match r.event.kind {
            MidiKind::NoteOff { .. } => Some((r.abs_frame, None)),
            MidiKind::ControlChange { controller, value } if controller.get() == 64 => {
                Some((r.abs_frame, Some(MidiValue::as_u7(value))))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        released,
        [
            (0, Some(127)),
            (1200, None),
            (1200, Some(0)),
            (3000, Some(127)),
            (4200, None),
            (4200, Some(0))
        ]
    );
    // The fully adopted project reopens from the real bundle. This is
    // persistence evidence distinct from the headless instrument run.
    fixture.app.project_save().unwrap();
    fixture.app.project_open(path).unwrap();
    assert_eq!(fixture.app.workspace().session().project(), &project);
}

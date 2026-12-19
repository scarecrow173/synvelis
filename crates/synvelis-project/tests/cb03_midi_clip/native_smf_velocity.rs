use super::{
    BranchId, ClipExtent, ClipId, ClipPlacement, ClipPlayback, Fx, MusicalDuration, MusicalTick,
    ObjectKind, PlaybackMapping, Project, ProjectOp, SnapshotCancel, SourceFrame, SourceRange,
    TimeAnchor, VariantError, apply_op, cc, controller, eot, ev, midi_scope, mtrk, note_off,
    note_on, parse_smf, scope_digest, smf_file,
};
use synvelis_project::smf::{SmfClipNoteVelocityTarget, SmfNoteOccurrence};
use synvelis_project::variant::{add_branch, scope_objects};

fn linked_original() -> (Fx, ClipId, ClipId, SmfClipNoteVelocityTarget, Vec<u8>) {
    let original = smf_file(
        0,
        960,
        &[mtrk(&[
            ev(0, &cc(3, 64, 127)),
            ev(0, &note_on(3, 60, 100)),
            ev(0, &note_on(7, 60, 90)),
            ev(48, &note_off(3, 60, 0)),
            ev(0, &cc(3, 64, 0)),
            ev(48, &note_off(7, 60, 0)),
            ev(0, &eot()),
        ])],
    );
    let mut doc = controller();
    apply_op(
        &mut doc,
        ProjectOp::ImportMidiSmf {
            document: parse_smf(&original).unwrap(),
        },
    );
    let source_id = *doc.live().midi_sources.keys().next().unwrap();
    apply_op(&mut doc, ProjectOp::AddTrack { name: "T".into() });
    let track_id = *doc.live().tracks.keys().next().unwrap();
    apply_op(&mut doc, ProjectOp::AddLane { track_id });
    let lane_id = *doc.live().lanes.keys().next().unwrap();
    for start in [0, 960] {
        apply_op(
            &mut doc,
            ProjectOp::AddClip {
                lane_id,
                source_id,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Musical(MusicalTick::new(start)),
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
        );
    }
    let clip = *doc.live().clips.keys().next().unwrap();
    let other = *doc.live().clips.keys().next_back().unwrap();
    let binding = doc
        .live()
        .preview_smf_note_binding(
            source_id,
            SmfNoteOccurrence {
                track: 0,
                ordinal: 1,
            },
        )
        .unwrap();
    (Fx::new(doc), clip, other, (&binding).into(), original)
}

fn override_velocity(
    project: &Project,
    clip: ClipId,
    target: SmfClipNoteVelocityTarget,
) -> Option<u8> {
    project
        .prepare_smf_clip_velocities(clip)
        .unwrap()
        .get(&target.note)
        .map(|edit| {
            assert_eq!(edit.channel, 3);
            edit.velocity
        })
}

#[test]
#[allow(clippy::too_many_lines)] // one sequential candidate isolation/adopt scenario
fn native_velocity_only_changes_b_and_can_adopt_or_clear_in_one_cas() {
    let (mut h, clip, other, target, original) = linked_original();
    let scope = midi_scope(clip);
    let owned = scope_objects(h.controller.live(), &scope).unwrap();
    assert!(owned.iter().any(|o| o.kind == ObjectKind::SmfClipVelocity));
    assert!(owned.iter().all(|o| {
        o.stable_id != other.to_tagged()
            && !matches!(o.kind, ObjectKind::MidiSource | ObjectKind::MidiNote)
    }));
    let fork = h.fork(scope.clone());
    let add = |h: &mut Fx, parent: BranchId| {
        add_branch(
            &mut h.controller,
            &h.adapter,
            &mut h.store,
            &h.resolver,
            fork.variant_set,
            parent,
            &SnapshotCancel::new(),
        )
        .unwrap()
        .branch
    };
    let a = fork.candidate;
    let b = add(&mut h, a);
    let c = add(&mut h, a);
    let set = fork.variant_set;
    let original_scope = scope_digest(h.controller.live(), &scope).unwrap();
    let original_context = h.render_pin(set, a).shared_context_digest;
    h.edit(
        set,
        b,
        ProjectOp::SetSmfClipNoteVelocity {
            clip_id: clip,
            target,
            velocity: 113,
        },
    );
    assert_eq!(
        scope_digest(h.controller.live(), &scope).unwrap(),
        original_scope
    );
    assert_ne!(h.render_pin(set, b).scope_digest, original_scope);
    assert_eq!(h.render_pin(set, b).shared_context_digest, original_context);
    for branch in [a, b, c] {
        let candidate = h.candidate(set, branch);
        assert_eq!(
            override_velocity(&candidate, clip, target),
            (branch == b).then_some(113)
        );
        assert_eq!(override_velocity(&candidate, other, target), None);
        assert_eq!(candidate.midi_sources, h.controller.live().midi_sources);
        assert_eq!(
            candidate.smf_documents[&target.source]
                .provenance
                .as_ref()
                .unwrap()
                .bytes,
            original
        );
    }

    let changes = super::compare(&h.candidate(set, a), &h.candidate(set, b)).changes;
    let [change] = changes.as_slice() else {
        panic!("exactly one scoped velocity change: {changes:?}");
    };
    assert_eq!(change.object.kind, ObjectKind::SmfClipVelocity);
    assert_eq!(change.object.stable_id, clip.to_tagged());
    assert_eq!(change.kind, super::ChangeKind::Modified);
    let [field] = change.evidence.fields.as_slice() else {
        panic!("exactly one velocity field");
    };
    assert_eq!(field.field, format!("{}.velocity", target.note.to_tagged()));
    assert_eq!(field.before, serde_json::json!(100));
    assert_eq!(field.after, serde_json::json!(113));

    let before = h.controller.live().clone();
    let receipt = h.adopt(set, b, &scope);
    assert_eq!(receipt.project.undo_steps, 1);
    assert_eq!(receipt.after_revision.0, receipt.before_revision.0 + 1);
    let edited = h.controller.live().clone();
    assert_eq!(override_velocity(&edited, clip, target), Some(113));
    assert_eq!(override_velocity(&edited, other, target), None);
    assert_eq!(edited.midi_sources, before.midi_sources);
    assert_eq!(edited.smf_documents, before.smf_documents);
    assert!(h.controller.undo().unwrap());
    assert_eq!(h.controller.live(), &before);
    assert!(h.controller.redo().unwrap());
    assert_eq!(h.controller.live(), &edited);

    // Adopting an unchanged branch removes only the scoped override;
    // the source remains the same immutable original.
    let receipt = h.adopt(set, c, &scope);
    assert_eq!(receipt.project.undo_steps, 1);
    assert_eq!(override_velocity(h.controller.live(), clip, target), None);
    assert_eq!(h.controller.live().smf_documents, before.smf_documents);
}

#[test]
fn candidate_velocity_rejects_wrong_clip_wrong_source_and_adopted_edit() {
    let (mut h, clip, other, target, _) = linked_original();
    let fork = h.fork(midi_scope(clip));
    let before = h.controller.live().clone();
    let revision = h.controller.live_revision();
    let op = |clip_id, target| ProjectOp::SetSmfClipNoteVelocity {
        clip_id,
        target,
        velocity: 113,
    };
    assert!(matches!(
        h.try_edit(fork.variant_set, fork.candidate, op(other, target)),
        Err(VariantError::Unsupported { .. })
    ));
    assert!(matches!(
        h.try_edit(fork.variant_set, fork.adopted, op(clip, target)),
        Err(VariantError::Unsupported { .. })
    ));
    let mut foreign = target;
    foreign.original_digest = super::ContentDigest::sha256(b"another original");
    assert!(matches!(
        h.try_edit(fork.variant_set, fork.candidate, op(clip, foreign)),
        Err(VariantError::Project(_))
    ));
    assert_eq!(h.controller.live_revision(), revision);
    assert_eq!(h.controller.live(), &before);
    assert_eq!(
        override_velocity(&h.candidate(fork.variant_set, fork.candidate), clip, target),
        None
    );
}

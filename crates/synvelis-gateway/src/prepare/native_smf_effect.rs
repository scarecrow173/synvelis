use super::{
    DataAccessClass, EffectKind, ResourceRef, derive_effects, emitted_classes, resource_map,
};
use std::collections::BTreeSet;
use synvelis_project::smf::{SmfClipNoteVelocityTarget, SmfNoteOccurrence};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MusicalDuration,
    MusicalTick, PlaybackMapping, Project, ProjectController, ProjectId, ProjectOp, SourceFrame,
    SourceRange, TimeAnchor, parse_smf,
};

fn apply(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .unwrap();
}

#[test]
fn one_smf_velocity_sidecar_is_only_a_selected_clip_write_and_structured_content() {
    let mut controller = ProjectController::new(
        Project::new(ProjectId::new(17), "fixture"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let bytes =
        b"MThd\0\0\0\x06\0\0\0\x01\x03\xc0MTrk\0\0\0\x0c\0\x93\x3c\x64\x30\x83\x3c\0\0\xff\x2f\0";
    apply(
        &mut controller,
        ProjectOp::ImportMidiSmf {
            document: parse_smf(bytes).unwrap(),
        },
    );
    let source_id = *controller.live().midi_sources.keys().next().unwrap();
    apply(&mut controller, ProjectOp::AddTrack { name: "T".into() });
    let track_id = *controller.live().tracks.keys().next().unwrap();
    apply(&mut controller, ProjectOp::AddLane { track_id });
    let lane_id = *controller.live().lanes.keys().next().unwrap();
    for tick in [0, 960] {
        apply(
            &mut controller,
            ProjectOp::AddClip {
                lane_id,
                source_id,
                placement: ClipPlacement {
                    anchor: TimeAnchor::Musical(MusicalTick::new(tick)),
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
    let clip_id = *controller.live().clips.keys().next().unwrap();
    let binding = controller
        .live()
        .preview_smf_note_binding(
            source_id,
            SmfNoteOccurrence {
                track: 0,
                ordinal: 0,
            },
        )
        .unwrap();
    let before = resource_map(controller.live());
    apply(
        &mut controller,
        ProjectOp::SetSmfClipNoteVelocity {
            clip_id,
            target: SmfClipNoteVelocityTarget::from(&binding),
            velocity: 113,
        },
    );
    let after = resource_map(controller.live());
    let changes = derive_effects(&before, &after, &BTreeSet::new());
    let [edit] = changes.as_slice() else {
        panic!("not exactly one effect");
    };
    assert_eq!(edit.resource, ResourceRef::Clip(clip_id));
    assert_eq!(edit.kind, EffectKind::Write);
    assert!(emitted_classes(&changes).contains(&DataAccessClass::StructuredContentRead));
    assert_eq!(
        edit.after_detail.as_ref().unwrap()["smf_note_velocities"][binding.note.to_tagged()]["velocity"],
        113
    );
}

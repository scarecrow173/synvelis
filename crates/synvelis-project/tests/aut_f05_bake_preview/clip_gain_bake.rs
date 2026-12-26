//! Placement-local capture owns `ClipId` instead of shared audio identity.
use ruviform_media_core::{MediaTime, TimeBase};
use synvelis_project::{
    ControlGraph, ControlPosition, ReferenceSource,
    control::{
        bake::{BakeApplyError, prepare_bake},
        clip_gain,
    },
    evaluate_control_at,
};

use super::*;

fn add_gain(c: &mut ProjectController, clip: ClipId) -> ParameterTargetId {
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: "placement gain".into(),
            owner: ControlOwner::Clip(clip),
            role: ParameterRole::ClipGain,
            time_scope: AutomationTimeScope::ClipLocal,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    clip_gain::target_of(c.live(), clip).unwrap()
}

fn position(frame: i64) -> ControlPosition {
    ControlPosition::at(
        bp(frame, 24_000),
        MediaTime::new(frame, TimeBase::new(1, 48_000).unwrap()),
    )
}

fn assert_gain(
    c: &ProjectController,
    target: ParameterTargetId,
    frame: i64,
    expected: f64,
    baked: bool,
) {
    let p = c.live();
    let plan = ControlGraph::compile(p).unwrap();
    let bound = plan.bind_clip_gain(p, target).unwrap();
    let at = position(frame);
    let got = evaluate_control_at(p, target, at, None).unwrap();
    assert_eq!(
        got.host_normalized.to_bits(),
        expected.to_bits(),
        "frame {frame}"
    );
    assert_eq!(got.reference_source == ReferenceSource::Baked, baked);
    assert_eq!(
        plan.eval_rt_at(p, target, at, None, &mut plan.scratch())
            .unwrap()
            .to_bits(),
        expected.to_bits()
    );
    assert_eq!(
        plan.eval_bound_clip_gain_rt_at(bound, at, &mut plan.scratch())
            .unwrap()
            .to_bits(),
        expected.to_bits()
    );
}

fn intent(
    c: &ProjectController,
    target: ParameterTargetId,
    assignment: ModulationAssignmentId,
    start: i64,
) -> BakePreviewIntent {
    BakePreviewIntent {
        project: c.live().project_id,
        revision: c.live_revision(),
        target,
        assignment,
        frames: span(start + 2_998, start + 3_002),
        sample_rate: 48_000,
        max_points: 4,
    }
}

fn refused_edit(c: &mut ProjectController, op: ProjectOp) {
    let live = c.live().clone();
    let rev = c.live_revision();
    let graph = c.history_states().cloned().collect::<Vec<_>>();
    assert!(
        c.apply(Command {
            expected_revision: rev,
            op
        })
        .is_err()
    );
    assert_eq!(c.live(), &live);
    assert_eq!(c.live_revision(), rev);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), graph);
}

fn linked_fixture() -> (
    ProjectController,
    ClipId,
    ClipId,
    ParameterTargetId,
    ParameterTargetId,
    ModulationAssignmentId,
    i64,
) {
    let (mut c, clip, generic) = local_fixture(false, SourceKind::Macro { value: 0.25 });
    // An unrelated generic local parameter is still preview-only.
    assert!(matches!(
        prepare_bake(generic, &c, || false),
        Err(BakeApplyError::UnsupportedScope)
    ));
    let ppqn = i64::from(c.live().ppqn.0);
    let original = c.live().clips[&clip].clone();
    apply(
        &mut c,
        ProjectOp::AddClip {
            lane_id: original.lane_id,
            source_id: original.source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(ppqn)),
                extent: original.placement.extent,
            },
            playback: original.playback,
        },
    );
    let sibling = *c.live().clips.keys().next_back().unwrap();
    assert_ne!(clip, sibling);
    let target = add_gain(&mut c, clip);
    let other = add_gain(&mut c, sibling);
    let source = install_source(
        &mut c,
        SourceKind::StepSeq {
            values: vec![0.0, 1.0],
            step: bp(1, 8),
        },
    );
    let assignment = assign(&mut c, target, source, 0.5, true);
    assign(&mut c, other, source, 0.5, true);
    (c, clip, sibling, target, other, assignment, ppqn)
}

fn assert_retime_refused(
    c: &mut ProjectController,
    clip: ClipId,
    target: ParameterTargetId,
    ppqn: i64,
) {
    refused_edit(
        c,
        ProjectOp::SetClipExtent {
            clip_id: clip,
            extent: ClipExtent::Musical(MusicalDuration::new(ppqn).unwrap()),
        },
    );
    refused_edit(
        c,
        ProjectOp::SetClipPlayback {
            clip_id: clip,
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(1).unwrap(),
                    SourceFrame::new(1_000_000).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    refused_edit(
        c,
        ProjectOp::AddTempoEvent {
            tick: ppqn * 2,
            bpm_milli: 90_000,
        },
    );
    assert_gain(c, target, 75_002, 0.75, false);
}

#[test]
fn linked_clip_gain_local_bake_follows_clip_and_refuses_stale_or_retimed_capture() {
    let (mut c, clip, sibling, target, other, assignment, ppqn) = linked_fixture();
    let stale = prepare_bake(intent(&c, target, assignment, 6_000), &c, || false).unwrap();
    apply(
        &mut c,
        ProjectOp::MoveClip {
            clip_id: clip,
            anchor: TimeAnchor::Musical(MusicalTick::new(ppqn * 2)),
        },
    );
    let before = c.live().clone();
    let revision = c.live_revision();
    let history = c.history_states().cloned().collect::<Vec<_>>();
    assert_eq!(
        stale.into_command(&c).unwrap_err(),
        BakeApplyError::RetiredApproval
    );
    assert_eq!(c.live(), &before);
    assert_eq!(c.live_revision(), revision);
    assert_eq!(c.history_states().cloned().collect::<Vec<_>>(), history);

    let current = intent(&c, target, assignment, 48_000);
    let ticket = prepare_bake(current, &c, || false).unwrap();
    assert_eq!(ticket.baked().clip_owner(), Some(clip));
    assert_eq!(
        ticket.baked().region().range,
        Range::try_new(bp(2_998, 24_000), bp(3_002, 24_000)).unwrap()
    );
    assert_eq!(
        ticket
            .baked()
            .region()
            .points
            .iter()
            .map(|p| p.value.to_bits())
            .collect::<Vec<_>>(),
        [0.25_f64, 0.25, 0.75, 0.75].map(f64::to_bits)
    );
    let command = ticket.into_command(&c).unwrap();
    assert_eq!(c.apply(command).unwrap().0, revision.0 + 1);
    let baked = c.live().clone();
    assert_eq!(baked.control, before.control);
    assert_eq!(baked.clips, before.clips);
    assert_eq!(baked.sources, before.sources);
    for local in 2_997..3_004 {
        let value = if local < 3_000 { 0.25 } else { 0.75 };
        assert_gain(
            &c,
            target,
            48_000 + local,
            value,
            (2_998..3_002).contains(&local),
        );
        assert_gain(&c, other, 24_000 + local, value, false);
    }
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
    assert!(c.redo().unwrap());
    assert_eq!(c.live(), &baked);

    // Moving the unchanged natural musical placement follows ClipId.
    apply(
        &mut c,
        ProjectOp::MoveClip {
            clip_id: clip,
            anchor: TimeAnchor::Musical(MusicalTick::new(ppqn * 3)),
        },
    );
    assert_eq!(c.live().baked_automation, baked.baked_automation);
    assert_eq!(c.live().clips[&sibling], before.clips[&sibling]);
    assert!(evaluate_control_at(c.live(), target, position(51_000), None).is_err());
    assert_gain(&c, target, 75_000, 0.75, true);
    assert_gain(&c, other, 27_000, 0.75, false);

    assert_retime_refused(&mut c, clip, target, ppqn);
    // An explicit source depth edit does not erase the stored result.
    apply(
        &mut c,
        ProjectOp::SetModulationAssignment {
            id: assignment,
            depth: Some(0.25),
            enabled: None,
        },
    );
    assert_gain(&c, target, 75_000, 0.75, true);
    assert_gain(&c, target, 75_002, 0.5, false);
    assert_gain(&c, other, 27_000, 0.75, false);
}

#[test]
fn linked_clip_gain_schema_and_scope_are_explicit_only() {
    use synvelis_project::{InMemoryStore, ProjectStore, SCHEMA_VERSION, SnapshotEnvelope};
    let (mut c, clip, _) = local_fixture(false, SourceKind::Macro { value: 0.25 });
    let legacy = c.live().clone();
    let target = add_gain(&mut c, clip);
    let source = install_source(&mut c, SourceKind::Macro { value: 0.5 });
    let assignment = assign(&mut c, target, source, 0.5, true);
    let live_raw = c.live().clone();
    let current = intent(&c, target, assignment, 6_000);
    let ticket = prepare_bake(current, &c, || false).unwrap();
    let mut wire = serde_json::to_value(ticket.baked()).unwrap();
    assert!(wire.get("clip_scope").is_some());
    wire["region"]["points"][0]["value"] = serde_json::json!(0.625);
    let wrong = serde_json::from_value(wire).unwrap();
    refused_edit(
        &mut c,
        ProjectOp::InstallBakedAutomation {
            target,
            region: wrong,
        },
    );
    let command = ticket.into_command(&c).unwrap();
    c.apply(command).unwrap();
    let baked = c.live().clone();

    let stored = |project: Project, version| {
        let mut store = InMemoryStore::new();
        let envelope = SnapshotEnvelope {
            schema_version: version,
            project_id: project.project_id,
            revision: c.live_revision(),
            project,
        };
        store
            .save(
                "clip-gain-v34",
                c.live_revision(),
                &serde_json::to_vec(&envelope).unwrap(),
            )
            .unwrap();
        store
    };
    assert_eq!(SCHEMA_VERSION, 34);
    let mut fresh = controller(project());
    fresh.load(&stored(legacy.clone(), 33)).unwrap();
    assert_eq!(fresh.live(), &legacy);
    let revision = fresh.live_revision();
    for incompatible in [live_raw, baked.clone()] {
        assert!(fresh.load(&stored(incompatible, 33)).is_err());
        assert_eq!(fresh.live(), &legacy);
        assert_eq!(fresh.live_revision(), revision);
    }
    fresh.load(&stored(baked.clone(), 34)).unwrap();
    assert_eq!(fresh.live(), &baked);
}

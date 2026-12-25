//! Controller ownership uses the existing domain writer and undo path.

use ruviform_media_core::{MediaTime, TimeBase};
use synvelis_project::{
    AutomationLaneId, AutomationTimeScope, BeatPoint, ControlOwner, CounterIdGenerator,
    ParamMapping, ParameterRole, ParameterTargetId, Project, ProjectController, ProjectId,
    ProjectOp, ValueKind,
};
use synvelis_workspace::{
    AutomationMode, GestureEnd, ProjectSession, WriteArm, WriterState,
    control::{ControllerGestureError, ControllerGestureLease},
};

fn session() -> ProjectSession {
    ProjectSession::new(ProjectController::new(
        Project::new(ProjectId::new(1498), "controller lease"),
        Box::new(CounterIdGenerator::new(1)),
    ))
}

fn apply(s: &mut ProjectSession, op: ProjectOp) {
    s.apply(op, s.revision()).unwrap();
}

fn target(s: &mut ProjectSession, name: &str) -> ParameterTargetId {
    apply(
        s,
        ProjectOp::AddParameterTarget {
            name: name.into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    s.project()
        .control
        .targets
        .values()
        .find(|t| t.name == name)
        .unwrap()
        .id
}

fn lane(s: &mut ProjectSession, target: ParameterTargetId) -> AutomationLaneId {
    apply(s, ProjectOp::AddAutomationLane { target });
    *s.project().control.lanes.keys().next_back().unwrap()
}

fn begin(
    s: &mut ProjectSession,
    target: ParameterTargetId,
) -> Result<ControllerGestureLease, ControllerGestureError> {
    let revision = s.revision();
    s.control_with(|c, p| c.controller_gesture_begin(p, target, BeatPoint::ZERO, revision))
}

fn ui_begin(s: &mut ProjectSession, target: ParameterTargetId) {
    let revision = s.revision();
    s.control_with(|c, p| c.gesture_begin(p, target, BeatPoint::ZERO, revision))
        .unwrap();
}

fn reference(s: &ProjectSession, target: ParameterTargetId) -> f64 {
    s.control()
        .evaluate(s.project(), target, BeatPoint::ZERO)
        .unwrap()
        .reference
}

#[test]
fn controller_lease_is_exclusive_focus_independent_and_commits_off_once() {
    let mut s = session();
    let a = target(&mut s, "a");
    let b = target(&mut s, "b");
    s.control_with(|c, p| c.set_mode(p, a, AutomationMode::Off))
        .unwrap();
    let baseline = s.project().clone();
    let revision = s.revision();
    let history = s.controller().history_states().count();

    ui_begin(&mut s, a);
    assert!(matches!(
        begin(&mut s, a),
        Err(ControllerGestureError::Busy)
    ));
    s.control_mut().gesture_cancel(a).unwrap();

    let owned = begin(&mut s, a).unwrap();
    assert!(matches!(
        begin(&mut s, a),
        Err(ControllerGestureError::Busy)
    ));
    assert!(
        s.control_mut()
            .gesture_update(a, BeatPoint::ZERO, 0.5)
            .is_err()
    );
    assert!(s.control_gesture_end(a).is_err());
    assert!(s.control_mut().gesture_cancel(a).is_err());

    s.control_mut()
        .controller_gesture_update(&owned, BeatPoint::ZERO, 0.75)
        .unwrap();
    ui_begin(&mut s, b);
    s.control_mut()
        .gesture_update(b, BeatPoint::ZERO, 0.5)
        .unwrap();
    s.control_mut().note_focus_lost();
    assert!(s.control().owns_controller_gesture(&owned));
    assert_eq!(reference(&s, a).to_bits(), 0.75_f64.to_bits());
    assert_eq!(s.control().writer_state(b), WriterState::Idle);
    assert_eq!(reference(&s, b).to_bits(), 0.25_f64.to_bits());
    assert_eq!(s.revision(), revision);
    assert_eq!(s.project(), &baseline);
    assert_eq!(
        s.control_controller_gesture_end(&owned).unwrap(),
        GestureEnd::BaseEdit { value: 0.75 }
    );
    assert_eq!(s.controller().history_states().count(), history + 1);
    assert_eq!(
        s.project().control.targets[&a].base.to_bits(),
        0.75_f64.to_bits()
    );

    assert!(s.undo().unwrap());
    assert_eq!(s.project(), &baseline);
    ui_begin(&mut s, a);
    s.control_mut()
        .gesture_update(a, BeatPoint::ZERO, 0.5)
        .unwrap();
    assert!(!s.control_mut().retire_controller_gesture(&owned));
    assert_eq!(reference(&s, a).to_bits(), 0.5_f64.to_bits());
}

#[test]
fn controller_lease_never_matches_foreign_session_or_recycled_ui_owner() {
    let mut s = session();
    let a = target(&mut s, "a");
    let owned = begin(&mut s, a).unwrap();
    let mut foreign = ProjectSession::new(ProjectController::new(
        s.project().clone(),
        Box::new(CounterIdGenerator::new(100)),
    ));
    ui_begin(&mut foreign, a);
    assert!(!foreign.control().owns_controller_gesture(&owned));
    assert!(!foreign.control_mut().retire_controller_gesture(&owned));
    assert_eq!(foreign.control().writer_state(a), WriterState::Gesture);
    assert!(s.control().owns_controller_gesture(&owned));

    let mut s2 = session();
    let a2 = target(&mut s2, "a");
    assert_eq!(a, a2);
    let next = begin(&mut s2, a2).unwrap();
    assert!(!s2.control_mut().retire_controller_gesture(&owned));
    assert!(s2.control().owns_controller_gesture(&next));
    assert!(s.control_mut().retire_controller_gesture(&owned));
    assert!(!s.control().owns_controller_gesture(&owned));
}

#[test]
fn revoke_after_latch_or_write_release_preserves_recorded_points_and_other_ui_writer() {
    for mode in [AutomationMode::Latch, AutomationMode::Write] {
        let mut s = session();
        let a = target(&mut s, "a");
        let b = target(&mut s, "b");
        let lane = lane(&mut s, a);
        s.control_with(|c, p| c.set_mode(p, a, mode)).unwrap();
        s.control_with(|c, p| c.set_arm(p, a, WriteArm::Armed))
            .unwrap();
        s.control_with(|c, p| c.bind_write_lane(p, a, lane))
            .unwrap();
        s.control_mut().set_record_enabled(true);
        s.control_with(synvelis_workspace::ControlSession::transport_play);
        let revision = s.revision();
        s.control_with(|c, p| c.record_start(p, revision)).unwrap();
        let owned = begin(&mut s, a).unwrap();
        let at = BeatPoint::new(1, 4).unwrap();
        s.control_mut()
            .controller_gesture_update(&owned, at, 0.75)
            .unwrap();
        let end = s.control_controller_gesture_end(&owned).unwrap();
        assert!(matches!(
            end,
            GestureEnd::Latched { .. } | GestureEnd::Written { .. }
        ));
        assert!(s.control().owns_controller_gesture(&owned));
        assert!(matches!(
            begin(&mut s, a),
            Err(ControllerGestureError::Busy)
        ));
        let p1 = BeatPoint::new(1, 1).unwrap();
        s.control_with(|c, p| c.transport_advance(p, p1)).unwrap();
        let recorded = s.control().recording().unwrap().segments[&lane].clone();
        assert_eq!(recorded.len(), 2);

        ui_begin(&mut s, b);
        s.control_mut().gesture_update(b, p1, 0.5).unwrap();
        assert!(s.control_mut().retire_controller_gesture(&owned));
        assert_eq!(s.control().writer_state(a), WriterState::Idle);
        assert_eq!(s.control().writer_state(b), WriterState::Gesture);
        assert_eq!(s.revision(), revision);
        s.control_with(|c, p| c.transport_advance(p, BeatPoint::new(2, 1).unwrap()))
            .unwrap();
        assert_eq!(s.control().recording().unwrap().segments[&lane], recorded);
        assert!(!s.control_mut().retire_controller_gesture(&owned));

        // UI retouch legitimately supersedes this new held controller
        // owner. Cancelling the replacement cannot expose its old latch.
        let held = begin(&mut s, a).unwrap();
        let at = BeatPoint::new(2, 1).unwrap();
        s.control_mut()
            .controller_gesture_update(&held, at, 0.75)
            .unwrap();
        s.control_controller_gesture_end(&held).unwrap();
        assert!(s.control().owns_controller_gesture(&held));
        ui_begin(&mut s, a);
        assert!(!s.control_mut().retire_controller_gesture(&held));
        s.control_mut().gesture_cancel(a).unwrap();
        assert_eq!(s.control().writer_state(a), WriterState::Idle);
        assert!(!s.control().owns_controller_gesture(&held));
    }
}

#[test]
fn owned_touch_return_expires_and_new_project_or_mode_retires_only_controller() {
    let mut s = session();
    let a = target(&mut s, "a");
    let b = target(&mut s, "b");
    s.control_with(|c, p| c.set_mode(p, a, AutomationMode::Touch))
        .unwrap();
    let owned = begin(&mut s, a).unwrap();
    s.control_mut()
        .controller_gesture_update(&owned, BeatPoint::ZERO, 0.75)
        .unwrap();
    assert_eq!(
        s.control_controller_gesture_end(&owned).unwrap(),
        GestureEnd::Returned
    );
    assert!(s.control().owns_controller_gesture(&owned));
    s.control_mut()
        .clock_advance(MediaTime::new(151 * 90, TimeBase::COMMON_90K))
        .unwrap();
    assert!(!s.control().owns_controller_gesture(&owned));
    assert_eq!(s.control().writer_state(a), WriterState::Idle);

    let next = begin(&mut s, a).unwrap();
    ui_begin(&mut s, b);
    s.control_with(|c, p| c.set_mode(p, a, AutomationMode::Read))
        .unwrap();
    assert!(!s.control().owns_controller_gesture(&next));
    assert_eq!(s.control().writer_state(b), WriterState::Gesture);
    let latest = begin(&mut s, a).unwrap();
    apply(
        &mut s,
        ProjectOp::SetProjectName {
            name: "new revision".into(),
        },
    );
    assert!(!s.control().owns_controller_gesture(&latest));
    assert_eq!(s.control().writer_state(b), WriterState::Gesture);
}

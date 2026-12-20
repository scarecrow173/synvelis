//! A normal bundle save is not a project replacement. Retained automation is
//! session-local; only explicitly merged points belong to the saved project.

use ruviform_ui::BackendReport;
use synvelis_app::SynvelisApp;
use synvelis_project::{
    AutomationLaneId, AutomationPoint, AutomationTimeScope, BeatPoint, ControlOwner, ParamMapping,
    ParameterRole, ProjectOp, ValueKind, is_issuable_raw,
};
use synvelis_workspace::control::takes::{
    AutomationTakeLimits, merge::AutomationMergeError as Refusal,
};
use synvelis_workspace::{AutomationMode, ControlSession, ProjectSession, WriteArm};

fn app() -> SynvelisApp {
    SynvelisApp::new(BackendReport::available("test", "headless".into()))
}

fn beat(n: i64) -> BeatPoint {
    BeatPoint::new(n, 1).unwrap()
}

fn apply(s: &mut ProjectSession, op: ProjectOp) {
    s.apply(op, s.revision()).unwrap();
}

fn selected(s: &mut ProjectSession) -> AutomationLaneId {
    apply(
        s,
        ProjectOp::AddTrack {
            name: "test".into(),
        },
    );
    let track = *s.project().tracks.keys().next_back().unwrap();
    apply(
        s,
        ProjectOp::AddParameterTarget {
            name: "take target".into(),
            owner: ControlOwner::Track(track),
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.25,
        },
    );
    let target = *s
        .project()
        .control
        .targets
        .keys()
        .rfind(|id| is_issuable_raw(id.raw()))
        .unwrap();
    apply(s, ProjectOp::AddAutomationLane { target });
    let lane = *s.project().control.lanes.keys().next_back().unwrap();
    s.control_with(|c, p| c.set_loop(p, Some((beat(0), beat(4)))))
        .unwrap();
    s.control_with(ControlSession::transport_play);
    s.control_begin_automation_takes(AutomationTakeLimits::new(2, 128).unwrap())
        .unwrap();
    s.control_with(|c, p| c.bind_write_lane(p, target, lane))
        .unwrap();
    s.control_with(|c, p| c.set_mode(p, target, AutomationMode::Touch))
        .unwrap();
    s.control_with(|c, p| c.set_arm(p, target, WriteArm::Armed))
        .unwrap();
    s.control_mut().set_record_enabled(true);
    let rev = s.revision();
    let id = s.control_with(|c, p| c.record_start(p, rev)).unwrap();
    s.control_with(|c, p| c.record_write(p, target, beat(1), 0.75))
        .unwrap();
    assert!(
        s.control_with(|c, p| c.transport_advance(p, beat(4)))
            .unwrap()
            .wrapped
    );
    s.control_retain_automation_take(id).unwrap();
    s.control_mut().select_automation_take(id).unwrap();
    s.control_with(ControlSession::transport_stop);
    lane
}

#[test]
fn fresh_preview_after_save_accepts_only_explicit_merge_and_round_trips_active_points() {
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-aut-f01-save-{}", std::process::id()));
    let path = dir.to_str().unwrap();
    let mut a = app();
    a.project_new(path, Some("Take save")).unwrap();
    let s = a.workspace_mut().session_mut();
    let lane = selected(s);
    let original = s
        .control()
        .retained_automation_takes()
        .unwrap()
        .passes()
        .clone();
    let before = s.project().clone();
    let revision = s.revision();
    let builds = s.engine().graph_builds();
    let old = s.control_prepare_selected_automation_merge().unwrap();

    a.project_save().unwrap();
    let mut from_disk = app();
    from_disk.project_open(path).unwrap();
    assert_eq!(from_disk.workspace().session().project(), &before);
    assert!(
        from_disk
            .workspace()
            .session()
            .control()
            .retained_automation_takes()
            .is_none()
    );
    let s = a.workspace_mut().session_mut();
    assert_eq!(s.revision(), revision);
    assert_eq!(s.project(), &before);
    assert_eq!(s.engine().graph_builds(), builds);
    assert_eq!(
        s.control_confirm_selected_automation_merge(&old),
        Err(Refusal::RetiredApproval)
    );
    let fresh = s
        .control_prepare_selected_automation_merge()
        .expect("fresh preview after save");
    assert_eq!(fresh.preview().revision, revision);
    let receipt = s.control_confirm_selected_automation_merge(&fresh).unwrap();
    assert_eq!(receipt.revision.0, revision.0 + 1);
    let after = s.project().clone();
    assert_eq!(
        after.control.lanes[&lane].regions[0].points,
        [AutomationPoint {
            pos: beat(1),
            value: 0.75
        }]
    );
    assert!(s.undo().unwrap());
    assert_eq!(s.project(), &before);
    assert!(s.redo().unwrap());
    assert_eq!(s.project(), &after);
    assert_eq!(
        s.control().retained_automation_takes().unwrap().passes(),
        &original
    );

    a.project_save().unwrap();
    a.project_reload().unwrap();
    let s = a.workspace_mut().session_mut();
    assert_eq!(s.project(), &after);
    assert!(s.control().retained_automation_takes().is_none());
    assert_eq!(
        s.control_confirm_selected_automation_merge(&fresh),
        Err(Refusal::RetiredApproval)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_save_with_foreign_head_cannot_reauthorize_a_take() {
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-aut-f01-conflict-{}", std::process::id()));
    let path = dir.to_str().unwrap();
    let mut a = app();
    a.project_new(path, Some("Local")).unwrap();
    let mut other = app();
    other.project_open(path).unwrap();
    apply(
        other.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "Other".into(),
        },
    );
    other.project_save().unwrap();
    let s = a.workspace_mut().session_mut();
    let _lane = selected(s);
    let revision = s.revision();
    let before = s.project().clone();
    let ticket = s.control_prepare_selected_automation_merge().unwrap();
    let err = a.project_save().unwrap_err();
    assert!(
        matches!(err, synvelis_app::AppError::Store(ref detail) if detail.contains("head CAS conflict")),
        "{err}"
    );
    let s = a.workspace_mut().session_mut();
    assert_eq!(
        s.control_confirm_selected_automation_merge(&ticket),
        Err(Refusal::RetiredApproval)
    );
    assert_eq!(
        s.control_prepare_selected_automation_merge().unwrap_err(),
        Refusal::ContextChanged
    );
    assert_eq!(s.revision(), revision);
    assert_eq!(s.project(), &before);
    assert!(
        s.control()
            .retained_automation_takes()
            .unwrap()
            .selected()
            .is_some()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

//! A normal bundle save is not a project replacement. Retained automation is
//! session-local; only explicitly merged points belong to the saved project.

use ruviform_ui::BackendReport;
use synvelis_app::SynvelisApp;
use synvelis_project::{
    AutomationLaneId, AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange,
    ConflictPolicy, ControlOwner, Interpolation, ParamMapping, ParameterRole, ParameterTargetId,
    Project, ProjectOp, ValueKind, evaluate_control, is_issuable_raw,
};
use synvelis_workspace::control::takes::{
    AutomationTakeLimits, merge::AutomationMergeError as Refusal,
};
use synvelis_workspace::{
    AutomationMode, ControlSession, LoopPassId, ProjectSession, RecordingTransactionId, WriteArm,
};

fn app() -> SynvelisApp {
    SynvelisApp::new(BackendReport::available("test", "headless".into()))
}

fn beat(n: i64) -> BeatPoint {
    BeatPoint::new(n, 1).unwrap()
}

fn apply(s: &mut ProjectSession, op: ProjectOp) {
    s.apply(op, s.revision()).unwrap();
}

fn create_target(s: &mut ProjectSession) -> (AutomationLaneId, ParameterTargetId) {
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
    (lane, target)
}

fn begin_takes(s: &mut ProjectSession, limits: AutomationTakeLimits) {
    s.control_with(|c, p| c.set_loop(p, Some((beat(0), beat(4)))))
        .unwrap();
    s.control_with(ControlSession::transport_play);
    s.control_begin_automation_takes(limits).unwrap();
}

fn open_take(
    s: &mut ProjectSession,
    lane: AutomationLaneId,
    target: ParameterTargetId,
) -> RecordingTransactionId {
    s.control_with(|c, p| c.bind_write_lane(p, target, lane))
        .unwrap();
    s.control_with(|c, p| c.set_mode(p, target, AutomationMode::Touch))
        .unwrap();
    s.control_with(|c, p| c.set_arm(p, target, WriteArm::Armed))
        .unwrap();
    s.control_mut().set_record_enabled(true);
    s.control_with(ControlSession::transport_play);
    let rev = s.revision();
    s.control_with(|c, p| c.record_start(p, rev)).unwrap()
}

fn retain_wrapped_take(s: &mut ProjectSession, id: RecordingTransactionId) {
    assert!(
        s.control_with(|c, p| c.transport_advance(p, beat(4)))
            .unwrap()
            .wrapped
    );
    s.control_retain_automation_take(id).unwrap();
}

fn selected(s: &mut ProjectSession) -> AutomationLaneId {
    let (lane, target) = create_target(s);
    begin_takes(s, AutomationTakeLimits::new(2, 128).unwrap());
    let id = open_take(s, lane, target);
    s.control_with(|c, p| c.record_write(p, target, beat(1), 0.75))
        .unwrap();
    retain_wrapped_take(s, id);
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

fn capture_touch(
    s: &mut ProjectSession,
    lane: AutomationLaneId,
    target: ParameterTargetId,
    [(first, x), (last, y)]: [(BeatPoint, f64); 2],
) -> RecordingTransactionId {
    capture_touch_in_loop(s, lane, target, [(first, x), (last, y)], beat(4))
}

fn capture_touch_in_loop(
    s: &mut ProjectSession,
    lane: AutomationLaneId,
    target: ParameterTargetId,
    [(first, x), (last, y)]: [(BeatPoint, f64); 2],
    loop_end: BeatPoint,
) -> RecordingTransactionId {
    let id = open_take(s, lane, target);
    let rev = s.revision();
    s.control_with(|c, p| c.gesture_begin(p, target, first, rev))
        .unwrap();
    s.control_mut().gesture_update(target, first, x).unwrap();
    s.control_mut().gesture_update(target, last, y).unwrap();
    s.control_gesture_end(target).unwrap();
    assert!(
        s.control_with(|c, p| c.transport_advance(p, loop_end))
            .unwrap()
            .wrapped
    );
    s.control_retain_automation_take(id).unwrap();
    id
}

fn comp_fixture(s: &mut ProjectSession) -> (ParameterTargetId, [RecordingTransactionId; 3]) {
    let (lane, target) = create_target(s);
    apply(
        s,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: BeatRange::try_new(beat(0), beat(4)).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![
                    AutomationPoint {
                        pos: beat(0),
                        value: 0.5,
                    },
                    AutomationPoint {
                        pos: beat(2),
                        value: 0.375,
                    },
                ],
            },
            policy: ConflictPolicy::Reject,
        },
    );
    begin_takes(s, AutomationTakeLimits::new(3, 1024).unwrap());
    let ids = [
        capture_touch(s, lane, target, [(beat(0), 0.125), (beat(1), 0.25)]),
        capture_touch(s, lane, target, [(beat(2), 0.625), (beat(3), 0.875)]),
        // The unchosen third pass overlaps both and contributes nothing.
        capture_touch(s, lane, target, [(beat(1), 0.6), (beat(2), 0.7)]),
    ];
    s.control_with(ControlSession::transport_stop);
    s.control_mut().select_automation_take(ids[1]).unwrap();
    (target, ids)
}

fn assert_comp_values(project: &Project, target: ParameterTargetId) {
    let lane = project
        .control
        .lanes
        .values()
        .find(|lane| lane.target == target)
        .unwrap();
    for (first, last, x, y) in [(0, 1, 0.125, 0.25), (2, 3, 0.625, 0.875)] {
        let region = lane
            .regions
            .iter()
            .find(|r| r.range.start() == beat(first))
            .unwrap();
        let end = beat(last)
            .checked_add(BeatPoint::new(1, u32::MAX).unwrap())
            .unwrap();
        assert_eq!(region.range.end(), end);
        assert_eq!(region.interpolation, Interpolation::Linear);
        assert_eq!(
            region.points,
            [
                AutomationPoint {
                    pos: beat(first),
                    value: x
                },
                AutomationPoint {
                    pos: beat(last),
                    value: y
                },
            ]
        );
    }
    for (position, expected) in [
        (beat(0), 0.125_f64),
        (beat(1), 0.25_f64),
        (BeatPoint::new(3, 2).unwrap(), 0.5_f64),
        (beat(2), 0.625_f64),
        (beat(3), 0.875_f64),
        (BeatPoint::new(7, 2).unwrap(), 0.375_f64),
    ] {
        let got = evaluate_control(project, target, position, None)
            .unwrap()
            .reference;
        assert_eq!(got.to_bits(), expected.to_bits(), "at {position}");
    }
}

#[test]
fn explicit_pair_comp_round_trips_only_merged_points_through_real_bundle() {
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-aut-f01-comp-save-{}", std::process::id()));
    let path = dir.to_str().unwrap();
    let mut a = app();
    a.project_new(path, Some("Two-take comp save")).unwrap();
    let s = a.workspace_mut().session_mut();
    let (target, ids) = comp_fixture(s);
    let original = s
        .control()
        .retained_automation_takes()
        .unwrap()
        .passes()
        .clone();
    let before = s.project().clone();
    let revision = s.revision();
    let builds = s.engine().graph_builds();
    let obsolete = s.control_prepare_disjoint_automation_comp(ids[0]).unwrap();
    assert_eq!((s.project(), s.revision()), (&before, revision));

    a.project_save().unwrap();
    let mut from_disk = app();
    from_disk.project_open(path).unwrap();
    let disk = from_disk.workspace().session();
    assert_eq!(disk.project(), &before);
    assert!(disk.control().retained_automation_takes().is_none());

    let s = a.workspace_mut().session_mut();
    assert_eq!(s.revision(), revision);
    assert_eq!(s.engine().graph_builds(), builds);
    assert_eq!(s.project(), &before);
    assert_eq!(
        s.control_confirm_selected_automation_merge(&obsolete),
        Err(Refusal::RetiredApproval)
    );
    let fresh = s.control_prepare_disjoint_automation_comp(ids[0]).unwrap();
    let preview = fresh.preview();
    assert_eq!(
        (preview.take, preview.pass, preview.companion),
        (ids[1], LoopPassId(2), Some((ids[0], LoopPassId(1))))
    );
    assert_eq!(
        preview
            .writes
            .iter()
            .map(|write| (write.take, write.range.start(), write.point_count))
            .collect::<Vec<_>>(),
        [(ids[0], beat(0), 2), (ids[1], beat(2), 2)]
    );
    assert_eq!(s.project(), &before);
    let receipt = s.control_confirm_selected_automation_merge(&fresh).unwrap();
    assert_eq!(
        (receipt.take, receipt.pass, receipt.companion),
        (ids[1], LoopPassId(2), Some((ids[0], LoopPassId(1))))
    );
    assert_eq!(receipt.revision.0, revision.0 + 1);
    assert_eq!(s.engine().graph_builds(), builds + 1);
    let after = s.project().clone();
    assert_comp_values(&after, target);
    assert_eq!(after.sources, before.sources);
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
    assert_comp_values(s.project(), target);
    assert!(s.control().retained_automation_takes().is_none());
    assert_eq!(
        s.control_confirm_selected_automation_merge(&fresh),
        Err(Refusal::RetiredApproval)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn many_fixture(
    s: &mut ProjectSession,
) -> (
    AutomationLaneId,
    ParameterTargetId,
    [RecordingTransactionId; 5],
) {
    let (lane, target) = create_target(s);
    apply(
        s,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: BeatRange::try_new(beat(0), beat(12)).unwrap(),
                interpolation: Interpolation::Step,
                points: vec![AutomationPoint {
                    pos: beat(0),
                    value: 0.5,
                }],
            },
            policy: ConflictPolicy::Reject,
        },
    );
    let loop_end = beat(12);
    s.control_with(|c, p| c.set_loop(p, Some((beat(0), loop_end))))
        .unwrap();
    s.control_with(ControlSession::transport_play);
    s.control_begin_automation_takes(AutomationTakeLimits::new(5, 4096).unwrap())
        .unwrap();
    let ids = [
        capture_touch_in_loop(
            s,
            lane,
            target,
            [(beat(0), 0.125), (beat(1), 0.25)],
            loop_end,
        ),
        capture_touch_in_loop(s, lane, target, [(beat(1), 0.9), (beat(2), 0.95)], loop_end),
        capture_touch_in_loop(
            s,
            lane,
            target,
            [(beat(2), 0.375), (beat(3), 0.625)],
            loop_end,
        ),
        capture_touch_in_loop(s, lane, target, [(beat(3), 0.9), (beat(4), 0.95)], loop_end),
        capture_touch_in_loop(
            s,
            lane,
            target,
            [(beat(6), 0.75), (beat(7), 0.875)],
            loop_end,
        ),
    ];
    s.control_with(ControlSession::transport_stop);
    s.control_mut().select_automation_take(ids[2]).unwrap();
    (lane, target, ids)
}

fn assert_many_values(project: &Project, lane: AutomationLaneId, target: ParameterTargetId) {
    let epsilon = BeatPoint::new(1, u32::MAX).unwrap();
    for (first, x, y) in [
        (0, 0.125_f64, 0.25_f64),
        (2, 0.375, 0.625),
        (6, 0.75, 0.875),
    ] {
        let written = project.control.lanes[&lane]
            .regions
            .iter()
            .find(|r| r.range.start() == beat(first))
            .unwrap();
        assert_eq!(
            written.range.end(),
            beat(first + 1).checked_add(epsilon).unwrap()
        );
        assert_eq!(
            written.points,
            [
                AutomationPoint {
                    pos: beat(first),
                    value: x
                },
                AutomationPoint {
                    pos: beat(first + 1),
                    value: y
                },
            ]
        );
        assert_eq!(written.interpolation, Interpolation::Linear);
        for (at, value) in [
            (beat(first), x),
            (beat(first + 1), y),
            (BeatPoint::new(2 * first + 3, 2).unwrap(), 0.5),
        ] {
            assert_eq!(
                evaluate_control(project, target, at, None)
                    .unwrap()
                    .reference
                    .to_bits(),
                value.to_bits()
            );
        }
    }
}

#[test]
fn explicit_many_comp_round_trips_only_merged_points_through_real_bundle() {
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-aut-f01-many-save-{}", std::process::id()));
    let path = dir.to_str().unwrap();
    let mut a = app();
    a.project_new(path, Some("Many-take comp save")).unwrap();
    let s = a.workspace_mut().session_mut();
    let (lane, target, ids) = many_fixture(s);
    let before = s.project().clone();
    let revision = s.revision();
    let builds = s.engine().graph_builds();
    let originals = s
        .control()
        .retained_automation_takes()
        .unwrap()
        .passes()
        .clone();
    let selected = [ids[4], ids[2], ids[0]];
    let obsolete = s
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();

    a.project_save().unwrap();
    let mut from_disk = app();
    from_disk.project_open(path).unwrap();
    let disk = from_disk.workspace().session();
    assert_eq!(disk.project(), &before);
    assert!(disk.control().retained_automation_takes().is_none());

    let s = a.workspace_mut().session_mut();
    assert_eq!(s.revision(), revision);
    assert_eq!(s.engine().graph_builds(), builds);
    assert_eq!(s.project(), &before);
    assert_eq!(
        s.control_confirm_disjoint_automation_comp_many(&obsolete),
        Err(Refusal::RetiredApproval)
    );
    let fresh = s
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();
    let expected_takes = [
        (ids[0], LoopPassId(1)),
        (ids[2], LoopPassId(3)),
        (ids[4], LoopPassId(5)),
    ];
    assert_eq!(fresh.preview().takes, expected_takes);
    let receipt = s
        .control_confirm_disjoint_automation_comp_many(&fresh)
        .unwrap();
    assert_eq!(receipt.takes, expected_takes);
    assert_eq!(receipt.revision.0, revision.0 + 1);
    assert_eq!(s.engine().graph_builds(), builds + 1);
    let after = s.project().clone();
    assert_many_values(&after, lane, target);
    assert_eq!(after.sources, before.sources);
    assert_eq!(after.assets, before.assets);
    assert_eq!(
        s.control().retained_automation_takes().unwrap().passes(),
        &originals
    );
    assert!(s.undo().unwrap());
    assert_eq!(s.project(), &before);
    assert!(s.redo().unwrap());
    assert_eq!(s.project(), &after);
    assert_eq!(
        s.control().retained_automation_takes().unwrap().passes(),
        &originals
    );

    a.project_save().unwrap();
    a.project_reload().unwrap();
    let s = a.workspace_mut().session_mut();
    assert_eq!(s.project(), &after);
    assert_many_values(s.project(), lane, target);
    assert!(s.control().retained_automation_takes().is_none());
    assert_eq!(
        s.control_confirm_disjoint_automation_comp_many(&fresh),
        Err(Refusal::RetiredApproval)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_save_with_foreign_head_retires_the_entire_many_comp() {
    let dir = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-aut-f01-many-conflict-{}", std::process::id()));
    let path = dir.to_str().unwrap();
    let mut a = app();
    a.project_new(path, Some("Local many")).unwrap();
    let mut other = app();
    other.project_open(path).unwrap();
    apply(
        other.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "Other many".into(),
        },
    );
    other.project_save().unwrap();
    let s = a.workspace_mut().session_mut();
    let (_, _, ids) = many_fixture(s);
    let selected = [ids[4], ids[2], ids[0]];
    let revision = s.revision();
    let before = s.project().clone();
    let builds = s.engine().graph_builds();
    let originals = s
        .control()
        .retained_automation_takes()
        .unwrap()
        .passes()
        .clone();
    let ticket = s
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();
    let error = a.project_save().unwrap_err();
    assert!(
        matches!(error, synvelis_app::AppError::Store(ref detail) if detail.contains("head CAS conflict")),
        "{error}"
    );
    let s = a.workspace_mut().session_mut();
    assert_eq!(
        s.control_confirm_disjoint_automation_comp_many(&ticket),
        Err(Refusal::RetiredApproval)
    );
    assert_eq!(
        s.control_prepare_disjoint_automation_comp_many(&selected)
            .unwrap_err(),
        Refusal::ContextChanged
    );
    assert_eq!(s.revision(), revision);
    assert_eq!(s.project(), &before);
    assert_eq!(s.engine().graph_builds(), builds);
    assert_eq!(
        s.control().retained_automation_takes().unwrap().passes(),
        &originals
    );
    std::fs::remove_dir_all(dir).unwrap();
}

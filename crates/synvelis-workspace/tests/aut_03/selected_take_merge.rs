//! V2 finite selected-take merge through the real project session.

use synvelis_project::{Error, evaluate_control};
use synvelis_workspace::ControlSession;
use synvelis_workspace::control::takes::{
    AutomationTakeLimits,
    merge::{AutomationMergeError as Refusal, PreparedAutomationMerge},
};

use super::{
    AutomationLaneId, AutomationMode, AutomationRegion, BeatPoint, BeatRange, ClockAnchor,
    ClockDomainId, ClockEpochId, ConflictPolicy, CounterIdGenerator, EngineFrame, Interpolation,
    LoopPassId, ParameterTargetId, Project, ProjectController, ProjectOp, RecordingTransactionId,
    TimeBase, TimestampProvenance, WriteArm, Ws, add_automation_lane, add_track_target, advance,
    apply, bp, fresh_ws, open_recording, pt, write,
};

fn region(
    ws: &mut Ws,
    lane: AutomationLaneId,
    (first, last): (i64, i64),
    interpolation: Interpolation,
    points: &[(i64, f64)],
) {
    apply(
        ws,
        ProjectOp::WriteAutomationRegion {
            lane,
            region: AutomationRegion {
                range: BeatRange::try_new(bp(first), bp(last)).unwrap(),
                interpolation,
                points: points
                    .iter()
                    .map(|&(pos, value)| pt(bp(pos), value))
                    .collect(),
            },
            policy: ConflictPolicy::Reject,
        },
    );
}

fn begin(ws: &mut Ws) {
    ws.session_mut()
        .control_with(|c, p| c.set_loop(p, Some((bp(0), bp(4)))))
        .unwrap();
    ws.session_mut()
        .control_with(ControlSession::transport_play);
    ws.session_mut()
        .control_begin_automation_takes(AutomationTakeLimits::new(4, 1024).unwrap())
        .unwrap();
}

fn gesture(ws: &mut Ws, target: ParameterTargetId, first: f64, last: (BeatPoint, f64)) {
    let rev = ws.session().revision();
    ws.session_mut()
        .control_with(|c, p| c.gesture_begin(p, target, bp(1), rev))
        .unwrap();
    let session = ws.session_mut();
    session
        .control_mut()
        .gesture_update(target, bp(1), first)
        .unwrap();
    session
        .control_mut()
        .gesture_update(target, last.0, last.1)
        .unwrap();
    session.control_gesture_end(target).unwrap();
}

fn retain(ws: &mut Ws, id: RecordingTransactionId) {
    assert!(advance(ws, 4).wrapped);
    ws.session_mut().control_retain_automation_take(id).unwrap();
}

fn select(ws: &mut Ws, id: RecordingTransactionId) {
    ws.session_mut()
        .control_mut()
        .select_automation_take(id)
        .unwrap();
}

fn stop(ws: &mut Ws) {
    ws.session_mut()
        .control_with(ControlSession::transport_stop);
}

fn preview(ws: &mut Ws) -> PreparedAutomationMerge {
    ws.session_mut()
        .control_prepare_selected_automation_merge()
        .unwrap()
}

fn ready() -> (
    Ws,
    ParameterTargetId,
    AutomationLaneId,
    [RecordingTransactionId; 2],
) {
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "recorded", 0.4);
    let lane = add_automation_lane(&mut ws, target);
    begin(&mut ws);
    let mut ids = [RecordingTransactionId(0); 2];
    for (id, values) in ids.iter_mut().zip([[0.2, 0.3], [0.7, 0.9]]) {
        *id = open_recording(&mut ws, target, lane, AutomationMode::Touch);
        gesture(&mut ws, target, values[0], (bp(2), values[1]));
        retain(&mut ws, *id);
    }
    select(&mut ws, ids[0]);
    stop(&mut ws);
    (ws, target, lane, ids)
}

struct ThreePasses {
    ws: Ws,
    target: ParameterTargetId,
    destination: AutomationLaneId,
    sibling: AutomationLaneId,
    unrelated: AutomationLaneId,
    middle: RecordingTransactionId,
}

fn take_fixture() -> ThreePasses {
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "recorded", 0.4);
    let destination = add_automation_lane(&mut ws, target);
    let sibling = add_automation_lane(&mut ws, target);
    region(
        &mut ws,
        sibling,
        (0, 5),
        Interpolation::Step,
        &[(0, 0.125), (1, 0.25), (3, 0.375)],
    );
    region(
        &mut ws,
        sibling,
        (5, 10),
        Interpolation::Linear,
        &[(5, 0.5), (8, 0.875)],
    );
    let (_, untouched) = add_track_target(&mut ws, "unrelated", 0.6);
    let unrelated = add_automation_lane(&mut ws, untouched);
    region(
        &mut ws,
        unrelated,
        (0, 5),
        Interpolation::Step,
        &[(0, 0.25)],
    );
    apply(
        &mut ws,
        ProjectOp::RegisterAsset {
            digest: "automation-fixture-audio".into(),
        },
    );
    let asset_id = *ws.session().project().assets.keys().next().unwrap();
    apply(
        &mut ws,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: "automation-fixture-audio".into(),
        },
    );
    begin(&mut ws);
    let mut ids = Vec::new();
    for [first, last] in [[0.1, 0.15], [0.7, 0.9], [0.3, 0.35]] {
        let id = open_recording(&mut ws, target, destination, AutomationMode::Touch);
        gesture(&mut ws, target, first, (bp(2), last));
        retain(&mut ws, id);
        ids.push(id);
    }
    ThreePasses {
        ws,
        target,
        destination,
        sibling,
        unrelated,
        middle: ids[1],
    }
}

#[test]
fn aut_f01_selected_middle_take_writes_exact_rows_and_one_undo() {
    let ThreePasses {
        mut ws,
        target,
        destination,
        sibling,
        unrelated,
        middle,
    } = take_fixture();

    assert_eq!(
        ws.session_mut()
            .control_prepare_selected_automation_merge()
            .unwrap_err(),
        Refusal::NoSelection
    );
    select(&mut ws, middle);
    assert_eq!(
        ws.session_mut()
            .control_prepare_selected_automation_merge()
            .unwrap_err(),
        Refusal::Busy
    );
    stop(&mut ws);
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let originals = ws
        .session()
        .control()
        .retained_automation_takes()
        .unwrap()
        .passes()
        .clone();
    let declined = preview(&mut ws);
    assert!(
        ws.session_mut()
            .control_cancel_selected_automation_merge(&declined)
    );
    let candidate = preview(&mut ws);
    let plan = candidate.preview();
    let exact_end = bp(2)
        .checked_add(BeatPoint::new(1, u32::MAX).unwrap())
        .unwrap();
    let range = BeatRange::try_new(bp(1), exact_end).unwrap();
    assert_eq!(
        (plan.take, plan.pass, plan.revision),
        (middle, LoopPassId(2), revision)
    );
    assert_preview_writes(plan, target, destination, sibling, range);
    assert_unchanged(&ws, &before, revision, builds);

    let receipt = ws
        .session_mut()
        .control_confirm_selected_automation_merge(&candidate)
        .unwrap();
    assert_eq!(
        (receipt.take, receipt.pass, receipt.revision.0),
        (middle, LoopPassId(2), revision.0 + 1)
    );
    let after = ws.session().project().clone();
    assert_eq!(ws.session().engine().graph_builds(), builds + 1);
    assert_eq!(
        ws.session().engine().last_built_revision(),
        receipt.revision
    );
    assert_project_effect(&before, &after, destination, unrelated, target, range);
    assert_eq!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes(),
        &originals
    );
    assert_retired(&mut ws, &candidate);
    assert!(ws.session_mut().undo().unwrap());
    assert_eq!(ws.session().project(), &before);
    assert_eq!(ws.session().engine().graph_builds(), builds + 2);
    assert_retired(&mut ws, &candidate);
    assert!(ws.session_mut().redo().unwrap());
    assert_eq!(ws.session().project(), &after);
    assert_eq!(ws.session().engine().graph_builds(), builds + 3);
    assert_eq!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes(),
        &originals
    );
}

fn assert_preview_writes(
    plan: &synvelis_workspace::control::takes::merge::AutomationMergePreview,
    target: ParameterTargetId,
    destination: AutomationLaneId,
    sibling: AutomationLaneId,
    range: BeatRange,
) {
    let [planned] = &plan.writes[..] else {
        panic!("one lane")
    };
    let [impact] = &planned.impacts[..] else {
        panic!("one overlapping sibling region")
    };
    assert_eq!(
        (
            planned.target,
            planned.lane,
            planned.range,
            planned.point_count
        ),
        (target, destination, range, 2)
    );
    assert_eq!(
        (impact.lane, impact.overlap, impact.replaced_points),
        (sibling, range, 1)
    );
}

fn assert_project_effect(
    before: &Project,
    after: &Project,
    destination: AutomationLaneId,
    unrelated: AutomationLaneId,
    target: ParameterTargetId,
    range: BeatRange,
) {
    let written = after.control.lanes[&destination]
        .regions
        .iter()
        .find(|r| r.range == range)
        .unwrap();
    assert_eq!(written.points, vec![pt(bp(1), 0.7), pt(bp(2), 0.9)]);
    assert_eq!(written.interpolation, Interpolation::Linear);
    assert_eq!(
        after.control.lanes[&unrelated],
        before.control.lanes[&unrelated]
    );
    assert_eq!(after.sources, before.sources);
    assert_eq!(after.assets, before.assets);
    assert_eq!(after.recording, before.recording);
    assert_eq!(synvelis_project::control::detect_conflicts(after), []);
    for at in [bp(0), range.end(), bp(3), bp(6), bp(8)] {
        assert_eq!(
            evaluate_control(after, target, at, None)
                .unwrap()
                .reference
                .to_bits(),
            evaluate_control(before, target, at, None)
                .unwrap()
                .reference
                .to_bits(),
            "outside candidate at {at}",
        );
    }
}

fn assert_unchanged(
    ws: &Ws,
    project: &Project,
    revision: synvelis_project::ProjectRevision,
    builds: u64,
) {
    assert_eq!(ws.session().project(), project);
    assert_eq!(ws.session().revision(), revision);
    assert_eq!(ws.session().engine().graph_builds(), builds);
}

fn assert_retired(ws: &mut Ws, candidate: &PreparedAutomationMerge) {
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    assert_eq!(
        ws.session_mut()
            .control_confirm_selected_automation_merge(candidate),
        Err(Refusal::RetiredApproval)
    );
    assert_unchanged(ws, &before, revision, builds);
}

#[test]
fn aut_f01_foreign_superseded_and_finished_tickets_never_write() {
    let (mut a, _, _, ids) = ready();
    let (mut b, _, _, _) = ready();
    let a_ticket = preview(&mut a);
    let b_ticket = preview(&mut b);
    assert_eq!(
        (
            a_ticket.preview().project,
            a_ticket.preview().take,
            a_ticket.preview().revision
        ),
        (
            b_ticket.preview().project,
            b_ticket.preview().take,
            b_ticket.preview().revision
        )
    );
    assert_retired(&mut b, &a_ticket);
    assert!(
        !b.session_mut()
            .control_cancel_selected_automation_merge(&a_ticket)
    );
    b.session_mut()
        .control_confirm_selected_automation_merge(&b_ticket)
        .unwrap();

    select(&mut a, ids[1]);
    select(&mut a, ids[0]);
    assert_retired(&mut a, &a_ticket);
    let candidate = preview(&mut a);
    let next = preview(&mut a);
    assert_retired(&mut a, &candidate);
    assert!(
        a.session_mut()
            .control_mut()
            .finish_automation_take_collection()
            .is_some()
    );
    assert_retired(&mut a, &next);
}

#[test]
fn aut_f01_latest_revision_is_not_an_implicit_rebase() {
    let (mut ws, _, _, _) = ready();
    let take = preview(&mut ws);
    let captured = ws.session().revision();
    let before = ws.session().project().clone();
    let current = apply(
        &mut ws,
        ProjectOp::SetProjectName {
            name: "foreign change".into(),
        },
    );
    assert_retired(&mut ws, &take);
    assert_eq!(
        ws.session_mut()
            .control_prepare_selected_automation_merge()
            .unwrap_err(),
        Refusal::RevisionConflict { captured, current }
    );
    assert!(ws.session_mut().undo().unwrap());
    assert_eq!(ws.session().project(), &before);
    assert!(ws.session().revision() > captured);
    assert_retired(&mut ws, &take);
}

#[test]
fn aut_f01_same_revision_controller_replacement_retires_candidate() {
    let (mut ws, _, _, _) = ready();
    let candidate = preview(&mut ws);
    let mut replacement = ws.session().project().clone();
    replacement.name = "controller replacement".into();
    let revision = ws.session().revision();
    let generator = Box::new(CounterIdGenerator::new(replacement.id_watermark));
    *ws.session_mut().controller_mut() =
        ProjectController::new_at_revision(replacement, revision, generator);
    assert_retired(&mut ws, &candidate);
    assert_eq!(
        ws.session_mut()
            .control_prepare_selected_automation_merge()
            .unwrap_err(),
        Refusal::ContextChanged
    );
}

#[test]
fn aut_f01_clock_or_loop_changes_reject_old_approval() {
    let (mut ws, _, _, _) = ready();
    let initial = preview(&mut ws);
    ws.session_mut()
        .control_with(|c, p| c.set_loop(p, Some((bp(0), bp(5)))))
        .unwrap();
    assert_retired(&mut ws, &initial);
    assert_eq!(
        ws.session_mut()
            .control_prepare_selected_automation_merge()
            .unwrap_err(),
        Refusal::ContextChanged
    );
    ws.session_mut()
        .control_with(|c, p| c.set_loop(p, Some((bp(0), bp(4)))))
        .unwrap();
    let prepare_again = preview(&mut ws);
    let epoch = ClockEpochId::new(81);
    let time_base = TimeBase::COMMON_90K;
    let anchor = ClockAnchor {
        domain: ClockDomainId::MONOTONIC,
        stamp_ticks: 0,
        stamp_base: time_base,
        frame: EngineFrame::new(epoch, 0),
        calibration: TimestampProvenance::Carried,
    };
    ws.session_mut()
        .control_with(|c, p| c.install_clock_anchor(p, anchor));
    assert_retired(&mut ws, &prepare_again);
    assert_eq!(
        ws.session_mut()
            .control_prepare_selected_automation_merge()
            .unwrap_err(),
        Refusal::ContextChanged
    );
}

#[test]
fn aut_f01_one_ambiguous_lane_refuses_the_entire_selected_take() {
    let mut ws = fresh_ws();
    let (_, a) = add_track_target(&mut ws, "one batch", 0.4);
    let a_lane = add_automation_lane(&mut ws, a);
    let (_, b) = add_track_target(&mut ws, "two deliveries", 0.4);
    let b_lane = add_automation_lane(&mut ws, b);
    begin(&mut ws);
    ws.session_mut()
        .control_with(|c, p| c.bind_write_lane(p, b, b_lane))
        .unwrap();
    ws.session_mut()
        .control_with(|c, p| c.set_mode(p, b, AutomationMode::Touch))
        .unwrap();
    ws.session_mut()
        .control_with(|c, p| c.set_arm(p, b, WriteArm::Armed))
        .unwrap();
    let id = open_recording(&mut ws, a, a_lane, AutomationMode::Touch);
    gesture(&mut ws, a, 0.6, (bp(2), 0.8));
    write(&mut ws, b, 0, 0.2);
    write(&mut ws, b, 3, 0.5);
    retain(&mut ws, id);
    select(&mut ws, id);
    stop(&mut ws);
    let before = ws.session().project().clone();
    let rev = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let tx = ws
        .session()
        .control()
        .retained_automation_takes()
        .unwrap()
        .selected()
        .unwrap()
        .clone();
    assert_eq!(
        (tx.deliveries[&a_lane].len(), tx.deliveries[&b_lane].len()),
        (1, 2)
    );
    assert_eq!(
        ws.session_mut()
            .control_prepare_selected_automation_merge()
            .unwrap_err(),
        Refusal::UnsupportedCoverage
    );
    assert_unchanged(&ws, &before, rev, builds);
    assert_eq!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .selected(),
        Some(&tx)
    );
}

#[test]
fn aut_f01_held_tail_still_fails_closed() {
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "recorded", 0.4);
    let lane = add_automation_lane(&mut ws, target);
    begin(&mut ws);
    let id = open_recording(&mut ws, target, lane, AutomationMode::Write);
    write(&mut ws, target, 1, 0.75);
    retain(&mut ws, id);
    select(&mut ws, id);
    stop(&mut ws);
    let tx = ws
        .session()
        .control()
        .retained_automation_takes()
        .unwrap()
        .selected()
        .unwrap();
    assert_eq!(tx.deliveries[&lane].len(), 1);
    assert!(tx.coverage_end.contains_key(&lane));
    let before = ws.session().project().clone();
    let rev = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    assert_eq!(
        ws.session_mut()
            .control_prepare_selected_automation_merge()
            .unwrap_err(),
        Refusal::UnsupportedCoverage
    );
    assert_unchanged(&ws, &before, rev, builds);
}

#[test]
fn aut_f01_fractional_single_delivery_and_adjacent_comp_keep_exact_extent() {
    for point_only in [false, true] {
        let mut ws = fresh_ws();
        let (_, target) = add_track_target(&mut ws, "fractional", 0.4);
        let lane = add_automation_lane(&mut ws, target);
        region(&mut ws, lane, (0, 4), Interpolation::Step, &[(0, 0.5)]);
        let last = BeatPoint::new(5, 4).unwrap();
        let end = BeatPoint::new(5_368_709_116, 4_294_967_292).unwrap();
        assert_eq!(
            last.checked_add(BeatPoint::new(1, u32::MAX).unwrap()),
            Err(Error::Overflow)
        );
        begin(&mut ws);
        let a = open_recording(&mut ws, target, lane, AutomationMode::Touch);
        let start = if point_only { last } else { bp(1) };
        if point_only {
            ws.session_mut()
                .control_with(|c, p| c.record_write(p, target, last, 0.75))
                .unwrap();
        } else {
            gesture(&mut ws, target, 0.25, (last, 0.75));
        }
        retain(&mut ws, a);
        let b = open_recording(&mut ws, target, lane, AutomationMode::Touch);
        touch_beats(&mut ws, target, end, bp(2), 0.625, 0.875);
        retain(&mut ws, b);
        select(&mut ws, b);
        stop(&mut ws);
        let before = ws.session().project().clone();
        let rev = ws.session().revision();
        let builds = ws.session().engine().graph_builds();
        let originals = ws
            .session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes()
            .clone();
        let candidate = ws
            .session_mut()
            .control_prepare_disjoint_automation_comp(a)
            .unwrap();
        let [first, second] = &candidate.preview().writes[..] else {
            panic!("two selected finite writes")
        };
        assert_eq!(
            (first.take, first.range.start(), first.range.end()),
            (a, start, end)
        );
        assert_eq!(first.point_count, if point_only { 1 } else { 2 });
        assert_eq!((second.take, second.range.start()), (b, end));
        assert_unchanged(&ws, &before, rev, builds);
        let receipt = ws
            .session_mut()
            .control_confirm_selected_automation_merge(&candidate)
            .unwrap();
        assert_eq!(receipt.revision.0, rev.0 + 1);
        let after = ws.session().project().clone();
        for (at, expected) in [(last, 0.75_f64), (end, 0.625), (bp(2), 0.875), (bp(3), 0.5)] {
            assert_eq!(
                evaluate_control(&after, target, at, None)
                    .unwrap()
                    .reference
                    .to_bits(),
                expected.to_bits()
            );
        }
        assert_eq!(
            ws.session()
                .control()
                .retained_automation_takes()
                .unwrap()
                .passes(),
            &originals
        );
        assert_retired(&mut ws, &candidate);
        assert!(ws.session_mut().undo().unwrap());
        assert_eq!(ws.session().project(), &before);
        assert!(ws.session_mut().redo().unwrap());
        assert_eq!(ws.session().project(), &after);
    }
}

fn touch_span(ws: &mut Ws, target: ParameterTargetId, first: i64, last: i64, x: f64, y: f64) {
    touch_beats(ws, target, bp(first), bp(last), x, y);
}

fn touch_beats(
    ws: &mut Ws,
    target: ParameterTargetId,
    first: BeatPoint,
    last: BeatPoint,
    x: f64,
    y: f64,
) {
    let rev = ws.session().revision();
    ws.session_mut()
        .control_with(|c, p| c.gesture_begin(p, target, first, rev))
        .unwrap();
    ws.session_mut()
        .control_mut()
        .gesture_update(target, first, x)
        .unwrap();
    ws.session_mut()
        .control_mut()
        .gesture_update(target, last, y)
        .unwrap();
    ws.session_mut().control_gesture_end(target).unwrap();
}

fn disjoint_comp_fixture() -> (Ws, ParameterTargetId, Vec<RecordingTransactionId>) {
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "comp", 0.4);
    let lane = add_automation_lane(&mut ws, target);
    region(
        &mut ws,
        lane,
        (0, 4),
        Interpolation::Step,
        &[(0, 0.5), (2, 0.375)],
    );
    begin(&mut ws);
    let mut ids = vec![];
    for (first, last, x, y) in [(0, 1, 0.125, 0.25), (2, 3, 0.625, 0.875), (1, 2, 0.6, 0.7)] {
        let id = open_recording(&mut ws, target, lane, AutomationMode::Touch);
        touch_span(&mut ws, target, first, last, x, y);
        retain(&mut ws, id);
        ids.push(id);
    }
    stop(&mut ws);
    (ws, target, ids)
}

#[test]
fn aut_f01_disjoint_comp_preserves_gap_and_originals_as_one_edit() {
    let (mut ws, target, ids) = disjoint_comp_fixture();
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let originals = ws
        .session()
        .control()
        .retained_automation_takes()
        .unwrap()
        .passes()
        .clone();
    // Select the later interval first. Its precedence over the other pass
    // must not affect time ordering or silently select the third pass.
    select(&mut ws, ids[1]);
    for bad in [ids[1], ids[2], RecordingTransactionId(999)] {
        assert_eq!(
            ws.session_mut()
                .control_prepare_disjoint_automation_comp(bad)
                .unwrap_err(),
            Refusal::InvalidComp
        );
    }
    let obsolete = ws
        .session_mut()
        .control_prepare_disjoint_automation_comp(ids[0])
        .unwrap();
    select(&mut ws, ids[2]);
    assert_retired(&mut ws, &obsolete);
    select(&mut ws, ids[1]);
    let ticket = ws
        .session_mut()
        .control_prepare_disjoint_automation_comp(ids[0])
        .unwrap();
    let plan = ticket.preview();
    assert_eq!(plan.companion, Some((ids[0], LoopPassId(1))));
    assert_eq!(
        plan.writes
            .iter()
            .map(|w| (w.take, w.range.start(), w.point_count))
            .collect::<Vec<_>>(),
        [(ids[0], bp(0), 2), (ids[1], bp(2), 2)]
    );
    assert_unchanged(&ws, &before, revision, builds);
    let receipt = ws
        .session_mut()
        .control_confirm_selected_automation_merge(&ticket)
        .unwrap();
    assert_eq!(receipt.revision.0, revision.0 + 1);
    assert_eq!(
        (receipt.take, receipt.companion),
        (ids[1], Some((ids[0], LoopPassId(1))))
    );
    let after = ws.session().project().clone();
    for (at, expected) in [
        (bp(0), 0.125_f64),
        (bp(1), 0.25_f64),
        (BeatPoint::new(3, 2).unwrap(), 0.5_f64),
        (bp(2), 0.625_f64),
        (bp(3), 0.875_f64),
        (BeatPoint::new(7, 2).unwrap(), 0.375_f64),
    ] {
        assert_eq!(
            evaluate_control(&after, target, at, None)
                .unwrap()
                .reference
                .to_bits(),
            expected.to_bits(),
            "at {at}"
        );
    }
    assert_eq!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes(),
        &originals
    );
    assert_retired(&mut ws, &ticket);
    assert!(ws.session_mut().undo().unwrap());
    assert_eq!(ws.session().project(), &before);
    assert!(ws.session_mut().redo().unwrap());
    assert_eq!(ws.session().project(), &after);
}

fn multi_span_comp_fixture() -> (
    Ws,
    ParameterTargetId,
    AutomationLaneId,
    [RecordingTransactionId; 5],
) {
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "comp", 0.4);
    let lane = add_automation_lane(&mut ws, target);
    region(&mut ws, lane, (0, 8), Interpolation::Step, &[(0, 0.5)]);
    let (_, other) = add_track_target(&mut ws, "other", 0.3);
    let other_lane = add_automation_lane(&mut ws, other);
    apply(
        &mut ws,
        ProjectOp::RegisterAsset {
            digest: "unrelated-original".into(),
        },
    );
    let asset_id = *ws.session().project().assets.keys().next().unwrap();
    apply(
        &mut ws,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: "unrelated-original".into(),
        },
    );
    ws.session_mut()
        .control_with(|c, p| c.set_loop(p, Some((bp(0), bp(8)))))
        .unwrap();
    ws.session_mut()
        .control_with(ControlSession::transport_play);
    ws.session_mut()
        .control_begin_automation_takes(AutomationTakeLimits::new(6, 4096).unwrap())
        .unwrap();
    // Every pass captures the same fixed lanes, even if it only writes one.
    ws.session_mut()
        .control_with(|c, p| c.bind_write_lane(p, other, other_lane))
        .unwrap();
    ws.session_mut()
        .control_with(|c, p| c.set_mode(p, other, AutomationMode::Touch))
        .unwrap();
    ws.session_mut()
        .control_with(|c, p| c.set_arm(p, other, WriteArm::Armed))
        .unwrap();

    let mut ids = [RecordingTransactionId(0); 5];
    for (id, (written, spans)) in ids[..4].iter_mut().zip([
        (target, [(0, 1, 0.0, 0.125), (4, 5, 0.625, 0.75)]),
        (target, [(2, 3, 0.25, 0.375), (6, 7, 0.875, 1.0)]),
        // Valid first span, but the second shares a recorded endpoint with pass 1.
        (target, [(2, 3, 0.2, 0.3), (5, 6, 0.4, 0.6)]),
        (other, [(2, 3, 0.2, 0.3), (6, 7, 0.4, 0.6)]),
    ]) {
        *id = open_recording(&mut ws, target, lane, AutomationMode::Touch);
        for (first, last, x, y) in spans {
            touch_span(&mut ws, written, first, last, x, y);
        }
        assert!(advance(&mut ws, 8).wrapped);
        ws.session_mut()
            .control_retain_automation_take(*id)
            .unwrap();
    }
    // Two point-only deliveries cannot establish complete gesture intervals.
    ids[4] = open_recording(&mut ws, target, lane, AutomationMode::Touch);
    write(&mut ws, target, 2, 0.2);
    write(&mut ws, target, 3, 0.4);
    assert!(advance(&mut ws, 8).wrapped);
    ws.session_mut()
        .control_retain_automation_take(ids[4])
        .unwrap();
    stop(&mut ws);
    (ws, target, lane, ids)
}

fn assert_rejected_multi_span_candidates(ws: &mut Ws, ids: [RecordingTransactionId; 5]) {
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let originals = ws
        .session()
        .control()
        .retained_automation_takes()
        .unwrap()
        .passes()
        .clone();

    select(ws, ids[0]);
    for (bad, expected) in [
        (ids[0], Refusal::InvalidComp),
        (ids[2], Refusal::InvalidComp),
        (ids[3], Refusal::InvalidComp),
        (ids[4], Refusal::UnsupportedCoverage),
        (RecordingTransactionId(999), Refusal::InvalidComp),
    ] {
        assert_eq!(
            ws.session_mut()
                .control_prepare_disjoint_automation_comp(bad)
                .unwrap_err(),
            expected
        );
        assert_unchanged(ws, &before, revision, builds);
        assert_eq!(
            ws.session()
                .control()
                .retained_automation_takes()
                .unwrap()
                .passes(),
            &originals
        );
    }
}

#[test]
fn aut_f01_disjoint_comp_interleaves_all_certified_spans_without_touching_gaps() {
    let (mut ws, target, lane, ids) = multi_span_comp_fixture();
    assert_rejected_multi_span_candidates(&mut ws, ids);
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let originals = ws
        .session()
        .control()
        .retained_automation_takes()
        .unwrap()
        .passes()
        .clone();

    // Begin with the later pass; the actual operation must alternate both
    // pass IDs in temporal order instead of concatenating each pass's writes.
    select(&mut ws, ids[1]);
    let ticket = ws
        .session_mut()
        .control_prepare_disjoint_automation_comp(ids[0])
        .unwrap();
    let plan = ticket.preview();
    assert_eq!(plan.companion, Some((ids[0], LoopPassId(1))));
    let spans = [(ids[0], 0), (ids[1], 2), (ids[0], 4), (ids[1], 6)];
    assert_eq!(
        plan.writes
            .iter()
            .map(|w| (
                w.take,
                w.target,
                w.lane,
                w.range.start(),
                w.range.end(),
                w.point_count
            ))
            .collect::<Vec<_>>(),
        spans.map(|(id, start)| (
            id,
            target,
            lane,
            bp(start),
            bp(start + 1)
                .checked_add(BeatPoint::new(1, u32::MAX).unwrap())
                .unwrap(),
            2
        ))
    );
    assert_unchanged(&ws, &before, revision, builds);
    let receipt = ws
        .session_mut()
        .control_confirm_selected_automation_merge(&ticket)
        .unwrap();
    assert_eq!(receipt.revision.0, revision.0 + 1);
    assert_eq!(
        (receipt.take, receipt.companion),
        (ids[1], Some((ids[0], LoopPassId(1))))
    );
    assert_eq!(ws.session().engine().graph_builds(), builds + 1);
    let after = ws.session().project().clone();
    for (start, x, y) in [
        (0, 0.0_f64, 0.125),
        (2, 0.25, 0.375),
        (4, 0.625, 0.75),
        (6, 0.875, 1.0),
    ] {
        for (at, expected) in [
            (bp(start), x),
            (bp(start + 1), y),
            (BeatPoint::new(2 * start + 3, 2).unwrap(), 0.5),
        ] {
            assert_eq!(
                evaluate_control(&after, target, at, None)
                    .unwrap()
                    .reference
                    .to_bits(),
                expected.to_bits(),
                "at {at}"
            );
        }
    }
    assert_eq!(after.assets, before.assets);
    assert_eq!(after.sources, before.sources);
    assert_eq!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes(),
        &originals
    );
    assert_retired(&mut ws, &ticket);
    assert!(ws.session_mut().undo().unwrap());
    assert_eq!(ws.session().project(), &before);
    assert!(ws.session_mut().redo().unwrap());
    assert_eq!(ws.session().project(), &after);
}

#[test]
fn aut_f01_disjoint_comp_accepts_adjacent_half_open_ranges_but_not_shared_points() {
    for share in [false, true] {
        let mut ws = fresh_ws();
        let (_, target) = add_track_target(&mut ws, "adjacent", 0.4);
        let lane = add_automation_lane(&mut ws, target);
        region(&mut ws, lane, (0, 4), Interpolation::Step, &[(0, 0.5)]);
        begin(&mut ws);
        let a = open_recording(&mut ws, target, lane, AutomationMode::Touch);
        touch_span(&mut ws, target, 0, 1, 0.125, 0.25);
        retain(&mut ws, a);
        let b = open_recording(&mut ws, target, lane, AutomationMode::Touch);
        let end = bp(1)
            .checked_add(BeatPoint::new(1, u32::MAX).unwrap())
            .unwrap();
        let start = if share { bp(1) } else { end };
        touch_beats(&mut ws, target, start, bp(2), 0.625, 0.875);
        retain(&mut ws, b);
        stop(&mut ws);
        select(&mut ws, b);
        let before = ws.session().project().clone();
        let revision = ws.session().revision();
        let builds = ws.session().engine().graph_builds();
        let result = ws.session_mut().control_prepare_disjoint_automation_comp(a);
        assert_unchanged(&ws, &before, revision, builds);
        if share {
            assert_eq!(result.unwrap_err(), Refusal::InvalidComp);
            continue;
        }
        let ticket = result.unwrap();
        assert_eq!(ticket.preview().writes[0].range.end(), start);
        assert_eq!(ticket.preview().writes[1].range.start(), start);
        ws.session_mut()
            .control_confirm_selected_automation_merge(&ticket)
            .unwrap();
        for (at, expected) in [
            (bp(1), 0.25_f64),
            (start, 0.625),
            (bp(2), 0.875),
            (bp(3), 0.5),
        ] {
            assert_eq!(
                evaluate_control(ws.session().project(), target, at, None)
                    .unwrap()
                    .reference
                    .to_bits(),
                expected.to_bits(),
                "at {at}"
            );
        }
        assert_eq!(ws.session().revision().0, revision.0 + 1);
        assert_eq!(ws.session().engine().graph_builds(), builds + 1);
        assert!(ws.session_mut().undo().unwrap());
        assert_eq!(ws.session().project(), &before);
    }
}

#[test]
fn aut_f01_incomplete_comp_pass_cannot_be_retained_or_previewed() {
    use synvelis_workspace::control::takes::AutomationTakeError;
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "dropped", 0.4);
    let lane = add_automation_lane(&mut ws, target);
    begin(&mut ws);
    let a = open_recording(&mut ws, target, lane, AutomationMode::Touch);
    touch_span(&mut ws, target, 0, 1, 0.125, 0.25);
    retain(&mut ws, a);
    let b = open_recording(&mut ws, target, lane, AutomationMode::Touch);
    touch_span(&mut ws, target, 2, 3, 0.625, 0.875);
    // A real queued event is not drained before loop wrap. It must not
    // be silently treated as a complete retained candidate.
    ws.session_mut()
        .control_mut()
        .record_event_rt(target, bp(3), 0.7)
        .unwrap();
    assert!(advance(&mut ws, 4).wrapped);
    assert_eq!(
        ws.session_mut().control_retain_automation_take(b),
        Err(AutomationTakeError::PendingDelivery)
    );
    let report = ws
        .session_mut()
        .control_with(ControlSession::drain_record_events);
    assert_eq!((report.popped, report.accepted), (1, 0));
    assert!(ws.session().control().recording().unwrap().record_dropped > 0);
    assert_eq!(
        ws.session_mut().control_retain_automation_take(b),
        Err(AutomationTakeError::Incomplete)
    );
    stop(&mut ws);
    select(&mut ws, a);
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    assert_eq!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes()
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [a]
    );
    assert_eq!(
        ws.session_mut()
            .control_prepare_disjoint_automation_comp(b)
            .unwrap_err(),
        Refusal::Busy
    );
    assert_unchanged(&ws, &before, revision, builds);
}

#[test]
fn aut_f01_one_pass_two_touch_gestures_leave_the_release_interval_unchanged() {
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "touch", 0.4);
    let lane = add_automation_lane(&mut ws, target);
    region(
        &mut ws,
        lane,
        (0, 4),
        Interpolation::Step,
        &[(0, 0.5), (2, 0.375)],
    );
    begin(&mut ws);
    let id = open_recording(&mut ws, target, lane, AutomationMode::Touch);
    touch_span(&mut ws, target, 0, 1, 0.125, 0.25);
    touch_span(&mut ws, target, 2, 3, 0.625, 0.875);
    retain(&mut ws, id);
    stop(&mut ws);
    select(&mut ws, id);
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let ticket = preview(&mut ws);
    let plan = ticket.preview();
    assert!(plan.companion.is_none());
    assert_eq!(
        plan.writes
            .iter()
            .map(|w| (w.take, w.range.start(), w.point_count))
            .collect::<Vec<_>>(),
        [(id, bp(0), 2), (id, bp(2), 2)]
    );
    assert_unchanged(&ws, &before, revision, builds);
    let receipt = ws
        .session_mut()
        .control_confirm_selected_automation_merge(&ticket)
        .unwrap();
    assert_eq!(receipt.revision.0, revision.0 + 1);
    let after = ws.session().project().clone();
    for (at, expected) in [
        (bp(0), 0.125_f64),
        (bp(1), 0.25),
        (BeatPoint::new(3, 2).unwrap(), 0.5),
        (bp(2), 0.625),
        (bp(3), 0.875),
        (BeatPoint::new(7, 2).unwrap(), 0.375),
    ] {
        assert_eq!(
            evaluate_control(&after, target, at, None)
                .unwrap()
                .reference
                .to_bits(),
            expected.to_bits(),
            "at {at}"
        );
    }
    assert_eq!(ws.session().engine().graph_builds(), builds + 1);
    assert!(ws.session_mut().undo().unwrap());
    assert_eq!(ws.session().project(), &before);
    assert!(ws.session_mut().redo().unwrap());
    assert_eq!(ws.session().project(), &after);
}

#[test]
fn aut_f01_shared_or_overlapping_touch_deliveries_are_not_guessed() {
    for second_start in [1, 2] {
        let mut ws = fresh_ws();
        let (_, target) = add_track_target(&mut ws, "ambiguous", 0.4);
        let lane = add_automation_lane(&mut ws, target);
        begin(&mut ws);
        let id = open_recording(&mut ws, target, lane, AutomationMode::Touch);
        touch_span(&mut ws, target, 0, 2, 0.125, 0.25);
        touch_span(&mut ws, target, second_start, 3, 0.625, 0.875);
        retain(&mut ws, id);
        stop(&mut ws);
        select(&mut ws, id);
        let before = ws.session().project().clone();
        let revision = ws.session().revision();
        let builds = ws.session().engine().graph_builds();
        assert_eq!(
            ws.session_mut()
                .control_prepare_selected_automation_merge()
                .unwrap_err(),
            Refusal::UnsupportedCoverage
        );
        assert_unchanged(&ws, &before, revision, builds);
    }
}

#[test]
fn aut_f01_repeated_touch_applies_only_certified_intervals_as_one_edit() {
    // Both runs share the first three complete gestures. A final gesture
    // sharing an endpoint must invalidate the entire preview, not just itself.
    for final_start in [5, 6] {
        let mut ws = fresh_ws();
        let (_, target) = add_track_target(&mut ws, "touch", 0.4);
        let lane = add_automation_lane(&mut ws, target);
        region(&mut ws, lane, (0, 8), Interpolation::Step, &[(0, 0.5)]);
        ws.session_mut()
            .control_with(|c, p| c.set_loop(p, Some((bp(0), bp(8)))))
            .unwrap();
        ws.session_mut()
            .control_with(ControlSession::transport_play);
        ws.session_mut()
            .control_begin_automation_takes(AutomationTakeLimits::new(4, 1024).unwrap())
            .unwrap();
        let id = open_recording(&mut ws, target, lane, AutomationMode::Touch);
        let touches = [
            (0, 1, 0.0, 0.125),
            (2, 3, 0.25, 0.375),
            (4, 5, 0.625, 0.75),
            (final_start, 7, 0.875, 1.0),
        ];
        for (start, end, x, y) in touches {
            touch_span(&mut ws, target, start, end, x, y);
        }
        assert!(advance(&mut ws, 8).wrapped);
        ws.session_mut().control_retain_automation_take(id).unwrap();
        stop(&mut ws);
        select(&mut ws, id);
        let before = ws.session().project().clone();
        let revision = ws.session().revision();
        let builds = ws.session().engine().graph_builds();

        let result = ws.session_mut().control_prepare_selected_automation_merge();
        assert_unchanged(&ws, &before, revision, builds);
        if final_start == 5 {
            assert_eq!(result.unwrap_err(), Refusal::UnsupportedCoverage);
            continue;
        }
        let ticket = result.unwrap();
        assert_eq!(
            ticket
                .preview()
                .writes
                .iter()
                .map(|w| (w.take, w.range.start(), w.point_count))
                .collect::<Vec<_>>(),
            [0, 2, 4, 6].map(|start| (id, bp(start), 2))
        );
        let receipt = ws
            .session_mut()
            .control_confirm_selected_automation_merge(&ticket)
            .unwrap();
        assert_eq!(receipt.revision.0, revision.0 + 1);
        let after = ws.session().project().clone();
        for (start, end, x, y) in touches {
            for (at, expected) in [
                (bp(start), x),
                (bp(end), y),
                (BeatPoint::new(2 * end + 1, 2).unwrap(), 0.5),
            ] {
                assert_eq!(
                    evaluate_control(&after, target, at, None)
                        .unwrap()
                        .reference
                        .to_bits(),
                    expected.to_bits(),
                    "at {at}"
                );
            }
        }
        assert_eq!(ws.session().engine().graph_builds(), builds + 1);
        assert!(ws.session_mut().undo().unwrap());
        assert_eq!(ws.session().project(), &before);
        assert!(ws.session_mut().redo().unwrap());
        assert_eq!(ws.session().project(), &after);
    }
}

fn begin_many(ws: &mut Ws, count: usize, loop_end: i64) {
    ws.session_mut()
        .control_with(|c, p| c.set_loop(p, Some((bp(0), bp(loop_end)))))
        .unwrap();
    ws.session_mut()
        .control_with(ControlSession::transport_play);
    ws.session_mut()
        .control_begin_automation_takes(AutomationTakeLimits::new(count, 262_144).unwrap())
        .unwrap();
}

fn record_spans(
    ws: &mut Ws,
    target: ParameterTargetId,
    lane: AutomationLaneId,
    loop_end: i64,
    spans: &[(i64, i64, f64, f64)],
) -> RecordingTransactionId {
    let id = open_recording(ws, target, lane, AutomationMode::Touch);
    for &(first, last, x, y) in spans {
        touch_span(ws, target, first, last, x, y);
    }
    assert!(advance(ws, loop_end).wrapped);
    ws.session_mut().control_retain_automation_take(id).unwrap();
    id
}

fn five_take_fixture() -> (
    Ws,
    ParameterTargetId,
    AutomationLaneId,
    [RecordingTransactionId; 5],
) {
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "many comp", 0.4);
    let lane = add_automation_lane(&mut ws, target);
    region(&mut ws, lane, (0, 12), Interpolation::Step, &[(0, 0.5)]);
    apply(
        &mut ws,
        ProjectOp::RegisterAsset {
            digest: "many-comp-source".into(),
        },
    );
    let asset_id = *ws.session().project().assets.keys().next().unwrap();
    apply(
        &mut ws,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: "many-comp-source".into(),
        },
    );
    begin_many(&mut ws, 5, 12);
    let ids = [
        record_spans(
            &mut ws,
            target,
            lane,
            12,
            &[(0, 1, 0.0, 0.125), (8, 9, 0.75, 0.875)],
        ),
        record_spans(&mut ws, target, lane, 12, &[(3, 4, 0.9, 0.95)]),
        record_spans(
            &mut ws,
            target,
            lane,
            12,
            &[(2, 3, 0.25, 0.375), (6, 7, 0.625, 0.75)],
        ),
        record_spans(&mut ws, target, lane, 12, &[(5, 6, 0.9, 0.95)]),
        record_spans(&mut ws, target, lane, 12, &[(4, 5, 0.375, 0.625)]),
    ];
    select(&mut ws, ids[2]);
    stop(&mut ws);
    (ws, target, lane, ids)
}

fn assert_many_comp_preview(
    plan: &synvelis_workspace::control::takes::merge::AutomationCompPreview,
    target: ParameterTargetId,
    lane: AutomationLaneId,
    spans: [(RecordingTransactionId, i64, f64, f64); 5],
) {
    let epsilon = BeatPoint::new(1, u32::MAX).unwrap();
    assert_eq!(
        plan.writes
            .iter()
            .map(|w| (
                w.take,
                w.target,
                w.lane,
                w.range.start(),
                w.range.end(),
                w.point_count
            ))
            .collect::<Vec<_>>(),
        spans.map(|(id, first, _, _)| (
            id,
            target,
            lane,
            bp(first),
            bp(first + 1).checked_add(epsilon).unwrap(),
            2
        ))
    );
}

fn assert_many_comp_written(
    before: &Project,
    after: &Project,
    target: ParameterTargetId,
    lane: AutomationLaneId,
    spans: [(RecordingTransactionId, i64, f64, f64); 5],
) {
    let epsilon = BeatPoint::new(1, u32::MAX).unwrap();
    assert_eq!(after.sources, before.sources);
    assert_eq!(after.assets, before.assets);
    assert_eq!(after.recording, before.recording);
    assert_eq!(synvelis_project::control::detect_conflicts(after), []);
    for (_, first, x, y) in spans {
        let written = after.control.lanes[&lane]
            .regions
            .iter()
            .find(|r| r.range.start() == bp(first))
            .unwrap();
        assert_eq!(
            written.range.end(),
            bp(first + 1).checked_add(epsilon).unwrap()
        );
        assert_eq!(written.interpolation, Interpolation::Linear);
        assert_eq!(written.points, [pt(bp(first), x), pt(bp(first + 1), y)]);
        for (at, expected) in [(bp(first), x), (bp(first + 1), y)] {
            assert_eq!(
                evaluate_control(after, target, at, None)
                    .unwrap()
                    .reference
                    .to_bits(),
                expected.to_bits()
            );
        }
        let gap = BeatPoint::new(first * 2 + 3, 2).unwrap();
        assert_eq!(
            evaluate_control(after, target, gap, None)
                .unwrap()
                .reference
                .to_bits(),
            evaluate_control(before, target, gap, None)
                .unwrap()
                .reference
                .to_bits()
        );
    }
}

#[test]
fn aut_f01_many_comp_explicit_three_of_five_interleaves_all_spans_as_one_edit() {
    let (mut ws, target, lane, ids) = five_take_fixture();
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let originals = ws
        .session()
        .control()
        .retained_automation_takes()
        .unwrap()
        .passes()
        .clone();
    let selected = [ids[4], ids[0], ids[2]];
    let expected_takes = [
        (ids[0], LoopPassId(1)),
        (ids[2], LoopPassId(3)),
        (ids[4], LoopPassId(5)),
    ];
    let spans = [
        (ids[0], 0, 0.0, 0.125),
        (ids[2], 2, 0.25, 0.375),
        (ids[4], 4, 0.375, 0.625),
        (ids[2], 6, 0.625, 0.75),
        (ids[0], 8, 0.75, 0.875),
    ];
    let old = ws
        .session_mut()
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();
    assert!(
        ws.session_mut()
            .control_cancel_disjoint_automation_comp_many(&old)
    );
    assert_eq!(
        ws.session_mut()
            .control_confirm_disjoint_automation_comp_many(&old),
        Err(Refusal::RetiredApproval)
    );
    let ticket = ws
        .session_mut()
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();
    let plan = ticket.preview();
    assert_eq!(plan.project, before.project_id);
    assert_eq!(plan.revision, revision);
    assert_eq!(plan.selected, ids[2]);
    assert_eq!(plan.takes, expected_takes);
    assert_eq!(plan.loop_range, BeatRange::try_new(bp(0), bp(12)).unwrap());
    assert_many_comp_preview(plan, target, lane, spans);
    assert_unchanged(&ws, &before, revision, builds);
    let receipt = ws
        .session_mut()
        .control_confirm_disjoint_automation_comp_many(&ticket)
        .unwrap();
    assert_eq!(receipt.takes, expected_takes);
    assert_eq!(receipt.revision.0, revision.0 + 1);
    assert_eq!(ws.session().engine().graph_builds(), builds + 1);
    let after = ws.session().project().clone();
    assert_many_comp_written(&before, &after, target, lane, spans);
    assert_eq!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes(),
        &originals
    );
    assert_eq!(
        ws.session_mut()
            .control_confirm_disjoint_automation_comp_many(&ticket),
        Err(Refusal::RetiredApproval)
    );
    assert!(ws.session_mut().undo().unwrap());
    assert_eq!(ws.session().project(), &before);
    assert!(ws.session_mut().redo().unwrap());
    assert_eq!(ws.session().project(), &after);
    assert_eq!(ws.session().engine().graph_builds(), builds + 3);
    assert_eq!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes(),
        &originals
    );
}

#[test]
fn aut_f01_many_comp_invalid_late_pass_rejects_every_write_and_legacy_ticket() {
    let (mut ws, _, _, ids) = multi_span_comp_fixture();
    select(&mut ws, ids[0]);
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let originals = ws
        .session()
        .control()
        .retained_automation_takes()
        .unwrap()
        .passes()
        .clone();
    let legacy = ws
        .session_mut()
        .control_prepare_disjoint_automation_comp(ids[1])
        .unwrap();
    for (bad, expected) in [
        (ids[2], Refusal::InvalidComp), // overlap/shared recorded endpoint in late pass
        (ids[3], Refusal::InvalidComp), // another target/lane
        (ids[4], Refusal::UnsupportedCoverage), // ambiguous point-only deliveries
        (ids[1], Refusal::InvalidComp), // duplicated earlier ID
        (RecordingTransactionId(999), Refusal::InvalidComp),
    ] {
        assert_eq!(
            ws.session_mut()
                .control_prepare_disjoint_automation_comp_many(&[ids[0], ids[1], bad])
                .unwrap_err(),
            expected
        );
        assert_unchanged(&ws, &before, revision, builds);
        assert_eq!(
            ws.session()
                .control()
                .retained_automation_takes()
                .unwrap()
                .passes(),
            &originals
        );
    }
    assert_retired(&mut ws, &legacy);
    assert_eq!(
        ws.session_mut()
            .control_prepare_disjoint_automation_comp_many(&ids[1..4])
            .unwrap_err(),
        Refusal::InvalidComp
    );
    assert_eq!(
        ws.session_mut()
            .control_prepare_disjoint_automation_comp_many(&ids[..2])
            .unwrap_err(),
        Refusal::InvalidComp
    );
    assert_unchanged(&ws, &before, revision, builds);
}

#[test]
fn aut_f01_many_comp_foreign_and_legacy_authorities_are_mutually_exclusive() {
    let (mut a, _, _, ids) = five_take_fixture();
    let (mut b, _, _, _) = five_take_fixture();
    let selected = [ids[0], ids[2], ids[4]];
    let before = b.session().project().clone();
    let revision = b.session().revision();
    let builds = b.session().engine().graph_builds();
    let a_ticket = a
        .session_mut()
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();
    let b_ticket = b
        .session_mut()
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();
    // Same value-identities but not the same approval.
    assert_eq!(a_ticket.preview().takes, b_ticket.preview().takes);
    assert_eq!(
        b.session_mut()
            .control_confirm_disjoint_automation_comp_many(&a_ticket),
        Err(Refusal::RetiredApproval)
    );
    assert!(
        !b.session_mut()
            .control_cancel_disjoint_automation_comp_many(&a_ticket)
    );
    let legacy = b
        .session_mut()
        .control_prepare_disjoint_automation_comp(ids[0])
        .unwrap();
    assert_eq!(
        b.session_mut()
            .control_confirm_disjoint_automation_comp_many(&b_ticket),
        Err(Refusal::RetiredApproval)
    );
    let again = b
        .session_mut()
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();
    assert_retired(&mut b, &legacy);
    assert!(
        !b.session_mut()
            .control_cancel_selected_automation_merge(&legacy)
    );
    select(&mut b, ids[4]);
    select(&mut b, ids[2]);
    assert_eq!(
        b.session_mut()
            .control_confirm_disjoint_automation_comp_many(&again),
        Err(Refusal::RetiredApproval)
    );
    assert_unchanged(&b, &before, revision, builds);
}

#[test]
fn aut_f01_many_comp_revision_loop_epoch_drift_retires_authorization() {
    let (mut a, _, _, ids) = five_take_fixture();
    let (mut b, _, _, _) = five_take_fixture();
    let selected = [ids[0], ids[2], ids[4]];
    let before = b.session().project().clone();
    let revision = b.session().revision();
    let builds = b.session().engine().graph_builds();
    let a_ticket = a
        .session_mut()
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();
    let stale = b
        .session_mut()
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();
    assert_unchanged(&b, &before, revision, builds);
    let current = apply(
        &mut b,
        ProjectOp::SetProjectName {
            name: "changed revision".into(),
        },
    );
    assert_eq!(
        b.session_mut()
            .control_confirm_disjoint_automation_comp_many(&stale),
        Err(Refusal::RetiredApproval)
    );
    assert_eq!(
        b.session_mut()
            .control_prepare_disjoint_automation_comp_many(&selected)
            .unwrap_err(),
        Refusal::RevisionConflict {
            captured: revision,
            current
        }
    );
    assert!(b.session_mut().undo().unwrap());
    assert_eq!(b.session().project(), &before);
    // Rejects foreign epoch/loop even when logical project identity is unchanged.
    a.session_mut()
        .control_with(|c, p| c.set_loop(p, Some((bp(0), bp(13)))))
        .unwrap();
    assert_eq!(
        a.session_mut()
            .control_confirm_disjoint_automation_comp_many(&a_ticket),
        Err(Refusal::RetiredApproval)
    );
    assert_eq!(
        a.session_mut()
            .control_prepare_disjoint_automation_comp_many(&selected)
            .unwrap_err(),
        Refusal::ContextChanged
    );
    a.session_mut()
        .control_with(|c, p| c.set_loop(p, Some((bp(0), bp(12)))))
        .unwrap();
    let epoch_ticket = a
        .session_mut()
        .control_prepare_disjoint_automation_comp_many(&selected)
        .unwrap();
    let anchor = ClockAnchor {
        domain: ClockDomainId::MONOTONIC,
        stamp_ticks: 0,
        stamp_base: TimeBase::COMMON_90K,
        frame: EngineFrame::new(ClockEpochId::new(81), 0),
        calibration: TimestampProvenance::Carried,
    };
    a.session_mut()
        .control_with(|c, p| c.install_clock_anchor(p, anchor));
    assert_eq!(
        a.session_mut()
            .control_confirm_disjoint_automation_comp_many(&epoch_ticket),
        Err(Refusal::RetiredApproval)
    );
    assert_eq!(
        a.session_mut()
            .control_prepare_disjoint_automation_comp_many(&selected)
            .unwrap_err(),
        Refusal::ContextChanged
    );
    assert_unchanged(&a, &before, revision, builds);
}

#[test]
fn aut_f01_many_comp_64_explicit_passes_accepted_65_rejected() {
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "64 take comp", 0.4);
    let lane = add_automation_lane(&mut ws, target);
    begin_many(&mut ws, 64, 128);
    let ids = (0..64)
        .map(|i| {
            record_spans(
                &mut ws,
                target,
                lane,
                128,
                &[(i * 2, i * 2 + 1, 0.25, 0.75)],
            )
        })
        .collect::<Vec<_>>();
    stop(&mut ws);
    select(&mut ws, ids[32]);
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let mut reverse = ids.clone();
    reverse.reverse();
    reverse.push(ids[0]);
    assert_eq!(
        ws.session_mut()
            .control_prepare_disjoint_automation_comp_many(&reverse)
            .unwrap_err(),
        Refusal::InvalidComp
    );
    assert_unchanged(&ws, &before, revision, builds);
    assert_eq!(reverse.pop(), Some(ids[0]));
    let ticket = ws
        .session_mut()
        .control_prepare_disjoint_automation_comp_many(&reverse)
        .unwrap();
    assert_eq!(
        ticket
            .preview()
            .takes
            .iter()
            .map(|entry| entry.0)
            .collect::<Vec<_>>(),
        ids
    );
    assert_eq!(
        ticket
            .preview()
            .writes
            .iter()
            .map(|w| w.take)
            .collect::<Vec<_>>(),
        ids
    );
    let receipt = ws
        .session_mut()
        .control_confirm_disjoint_automation_comp_many(&ticket)
        .unwrap();
    assert_eq!(receipt.takes.len(), 64);
    assert_eq!(receipt.revision.0, revision.0 + 1);
    // Every later replacement preserves the preceding chase source by
    // the AUT-02 right-resume anchor. Check 64 recorded regions AND all
    // 63 explicit boundary sentinels, rather than counting records only.
    let regions = &ws.session().project().control.lanes[&lane].regions;
    assert_eq!(regions.len(), 127);
    let epsilon = BeatPoint::new(1, u32::MAX).unwrap();
    for i in 0..64 {
        let first = bp(i * 2);
        let last = bp(i * 2 + 1);
        let end = last.checked_add(epsilon).unwrap();
        let recorded = regions.iter().find(|r| r.range.start() == first).unwrap();
        assert_eq!(recorded.range.end(), end);
        assert_eq!(recorded.interpolation, Interpolation::Linear);
        assert_eq!(recorded.points, [pt(first, 0.25), pt(last, 0.75)]);
        if i != 0 {
            let anchor = regions.iter().find(|r| r.range.start() == end).unwrap();
            assert_eq!(anchor.range.end(), end.checked_add(epsilon).unwrap());
            assert_eq!(anchor.interpolation, Interpolation::Linear);
            assert_eq!(anchor.points, [pt(end, 0.75)]);
        }
    }
    assert!(ws.session_mut().undo().unwrap());
    assert_eq!(ws.session().project(), &before);
}

#[test]
fn aut_f01_many_comp_aggregate_impact_limit_is_not_reset_per_pass() {
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "impact cap", 0.4);
    let lane = add_automation_lane(&mut ws, target);
    // A dense but valid pre-existing lane. Construct its immutable fixture
    // before recording rather than run 4097 unrelated edits in this test.
    let mut project = ws.session().project().clone();
    project.control.lanes.get_mut(&lane).unwrap().regions = (0..4097)
        .map(|i| AutomationRegion {
            range: BeatRange::try_new(bp(i), bp(i + 1)).unwrap(),
            interpolation: Interpolation::Step,
            points: vec![pt(bp(i), 0.5)],
        })
        .collect();
    let generator = Box::new(CounterIdGenerator::new(project.id_watermark));
    let revision = ws.session().revision();
    *ws.session_mut().controller_mut() =
        ProjectController::new_at_revision(project, revision, generator);
    begin_many(&mut ws, 4, 4100);
    let ids = [
        record_spans(&mut ws, target, lane, 4100, &[(0, 1365, 0.125, 0.25)]),
        record_spans(&mut ws, target, lane, 4100, &[(1366, 2731, 0.25, 0.375)]),
        record_spans(&mut ws, target, lane, 4100, &[(2732, 4095, 0.375, 0.625)]),
        record_spans(&mut ws, target, lane, 4100, &[(2732, 4096, 0.375, 0.625)]),
    ];
    stop(&mut ws);
    select(&mut ws, ids[0]);
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    let builds = ws.session().engine().graph_builds();
    let exact = ws
        .session_mut()
        .control_prepare_disjoint_automation_comp_many(&ids[..3])
        .unwrap();
    assert_eq!(
        exact
            .preview()
            .writes
            .iter()
            .map(|w| w.impacts.len())
            .sum::<usize>(),
        4096
    );
    assert_eq!(
        ws.session_mut()
            .control_prepare_disjoint_automation_comp_many(&[ids[0], ids[1], ids[3]])
            .unwrap_err(),
        Refusal::PreviewLimit
    );
    assert_eq!(
        ws.session_mut()
            .control_confirm_disjoint_automation_comp_many(&exact),
        Err(Refusal::RetiredApproval)
    );
    assert_unchanged(&ws, &before, revision, builds);
}

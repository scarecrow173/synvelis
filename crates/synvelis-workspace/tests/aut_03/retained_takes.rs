//! AUT-F01 V1: explicit non-RT retention; no merge, schema or auto-writers.

use synvelis_workspace::control::takes::{AutomationTakeError as Refusal, AutomationTakeLimits};

use super::{
    AutomationLaneId, AutomationMode, LoopPassId, ParameterTargetId, PlaybackStatus, ProjectOp,
    RecordCommitError, RecordingTransactionId, SealReason, Ws, add_automation_lane,
    add_track_target, advance, apply, bp, fresh_ws, open_recording, pt, sealed, write,
};

fn setup() -> (Ws, ParameterTargetId, AutomationLaneId) {
    let mut ws = fresh_ws();
    let (_, target) = add_track_target(&mut ws, "retained", 0.4);
    let lane = add_automation_lane(&mut ws, target);
    ws.session_mut()
        .control_with(|c, p| c.set_loop(p, Some((bp(0), bp(4)))))
        .unwrap();
    ws.session_mut()
        .control_with(synvelis_workspace::ControlSession::transport_play);
    (ws, target, lane)
}

fn begin(ws: &mut Ws, takes: usize, entries: usize) {
    ws.session_mut()
        .control_begin_automation_takes(AutomationTakeLimits::new(takes, entries).unwrap())
        .unwrap();
}

fn capture(
    ws: &mut Ws,
    target: ParameterTargetId,
    lane: AutomationLaneId,
    value: f64,
) -> RecordingTransactionId {
    let id = open_recording(ws, target, lane, AutomationMode::Touch);
    write(ws, target, 0, value);
    write(ws, target, 3, 1. - value);
    assert!(advance(ws, 4).wrapped);
    assert_eq!(sealed(ws), Some(SealReason::LoopWrap));
    id
}

#[test]
fn aut_f01_three_wraps_retain_and_select_without_project_changes() {
    let (mut ws, target, lane) = setup();
    let before = ws.session().project().clone();
    let revision = ws.session().revision();
    begin(&mut ws, 4, 256);
    let mut ids = Vec::new();
    for (pass, value) in [(1, 0.2), (2, 0.3), (3, 0.6)] {
        let id = capture(&mut ws, target, lane, value);
        let pending = ws.session().control().recording().unwrap().clone();
        assert_eq!(pending.pass, LoopPassId(pass));
        assert_eq!(
            pending.segments[&lane],
            vec![pt(bp(0), value), pt(bp(3), 1. - value)]
        );
        let prepared_before_retain = ws
            .session_mut()
            .control_with(|c, p| c.prepare_record_commit(p, revision))
            .unwrap();
        assert!(prepared_before_retain.op.is_some());
        ws.session_mut().control_retain_automation_take(id).unwrap();
        assert!(matches!(
            ws.session_mut().control_record_finish(&prepared_before_retain),
            Err(RecordCommitError::UnknownTransaction { id: stale }) if stale == id
        ));
        let c = ws.session().control();
        let takes = c.retained_automation_takes().unwrap();
        assert_eq!(takes.passes()[&id], pending);
        assert_eq!(takes.loop_range(), (bp(0), bp(4)));
        assert!(takes.selected().is_none());
        assert!(c.recording().is_none(), "retention never re-arms");
        assert_eq!(c.playback().status, PlaybackStatus::Playing);
        ids.push(id);
    }
    assert_eq!(ws.session().control().playback().pass, LoopPassId(4));
    ws.session_mut()
        .control_mut()
        .select_automation_take(ids[1])
        .unwrap();
    assert_eq!(
        ws.session_mut()
            .control_mut()
            .select_automation_take(RecordingTransactionId(0)),
        Err(Refusal::UnknownTake)
    );
    let finished = ws
        .session_mut()
        .control_mut()
        .finish_automation_take_collection()
        .unwrap();
    assert!(!finished.capture_open());
    assert_eq!(finished.selected().unwrap().id, ids[1]);
    assert_eq!(finished.passes().keys().copied().collect::<Vec<_>>(), ids);
    assert!(ws.session().control().retained_automation_takes().is_none());
    assert_eq!(ws.session().project(), &before);
    assert_eq!(ws.session().revision(), revision);
}

#[test]
fn aut_f01_default_capacity_and_transaction_mismatch_never_consume() {
    let (mut ws, target, lane) = setup();
    let id = capture(&mut ws, target, lane, 0.2);
    let pending = ws.session().control().recording().unwrap().clone();
    assert_eq!(
        ws.session_mut().control_retain_automation_take(id),
        Err(Refusal::Disabled)
    );
    assert_eq!(ws.session().control().recording(), Some(&pending));
    ws.session_mut().control_record_abort();
    assert_eq!(
        AutomationTakeLimits::new(0, 16),
        Err(Refusal::InvalidLimits)
    );
    assert_eq!(
        AutomationTakeLimits::new(65, 16),
        Err(Refusal::InvalidLimits)
    );
    begin(&mut ws, 1, 256);
    let first = capture(&mut ws, target, lane, 0.3);
    assert_eq!(
        ws.session_mut().control_retain_automation_take(id),
        Err(Refusal::WrongTransaction)
    );
    ws.session_mut()
        .control_retain_automation_take(first)
        .unwrap();
    let second = capture(&mut ws, target, lane, 0.5);
    let pending = ws.session().control().recording().unwrap().clone();
    assert_eq!(
        ws.session_mut().control_retain_automation_take(second),
        Err(Refusal::Capacity)
    );
    assert_eq!(ws.session().control().recording(), Some(&pending));
    assert_eq!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes()
            .len(),
        1
    );
}

#[test]
fn aut_f01_undrained_queue_and_recorded_gap_never_certify_a_take() {
    let (mut ws, target, lane) = setup();
    begin(&mut ws, 3, 256);
    let id = open_recording(&mut ws, target, lane, AutomationMode::Touch);
    write(&mut ws, target, 0, 0.3);
    assert_eq!(
        ws.session_mut().control_retain_automation_take(id),
        Err(Refusal::NotSealed)
    );
    ws.session_mut()
        .control_mut()
        .record_event_rt(target, bp(2), 0.7)
        .unwrap();
    assert!(advance(&mut ws, 4).wrapped);
    assert_eq!(
        ws.session_mut().control_retain_automation_take(id),
        Err(Refusal::PendingDelivery)
    );
    let report = ws
        .session_mut()
        .control_with(synvelis_workspace::ControlSession::drain_record_events);
    assert_eq!(report.popped, 1);
    assert_eq!(report.accepted, 0);
    let pending = ws.session().control().recording().unwrap().clone();
    assert!(pending.record_dropped > 0);
    assert_eq!(
        ws.session_mut().control_retain_automation_take(id),
        Err(Refusal::Incomplete)
    );
    assert_eq!(ws.session().control().recording(), Some(&pending));
}

#[test]
fn aut_f01_new_run_cannot_reuse_loop_ordinal_and_project_edits_close_capture() {
    let (mut ws, target, lane) = setup();
    begin(&mut ws, 3, 256);
    let first = capture(&mut ws, target, lane, 0.2);
    ws.session_mut()
        .control_retain_automation_take(first)
        .unwrap();
    let next = capture(&mut ws, target, lane, 0.5);
    let epoch = ws.session().control().playback().epoch;
    ws.session_mut()
        .control_with(synvelis_workspace::ControlSession::transport_stop);
    ws.session_mut()
        .control_with(synvelis_workspace::ControlSession::transport_play);
    assert_eq!(ws.session().control().playback().epoch, epoch);
    assert_eq!(ws.session().control().playback().pass, LoopPassId(1));
    assert_eq!(
        ws.session_mut().control_retain_automation_take(next),
        Err(Refusal::CaptureClosed)
    );
    assert!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes()
            .contains_key(&first)
    );

    let (mut ws, target, lane) = setup();
    begin(&mut ws, 3, 256);
    let pending = capture(&mut ws, target, lane, 0.2);
    apply(
        &mut ws,
        ProjectOp::SetProjectName {
            name: "new revision".into(),
        },
    );
    assert_eq!(
        ws.session_mut().control_retain_automation_take(pending),
        Err(Refusal::CaptureClosed)
    );
    assert_eq!(ws.session().control().recording().unwrap().id, pending);
}

#[test]
fn aut_f01_entry_budget_refuses_without_discarding_a_sealed_pass() {
    let (mut ws, target, lane) = setup();
    begin(&mut ws, 3, 1);
    let id = capture(&mut ws, target, lane, 0.4);
    let before = ws.session().control().recording().unwrap().clone();
    assert_eq!(
        ws.session_mut().control_retain_automation_take(id),
        Err(Refusal::Capacity)
    );
    assert_eq!(ws.session().control().recording(), Some(&before));
    assert!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes()
            .is_empty()
    );
}

#[test]
fn aut_f01_epoch_change_ends_capture_even_if_pending_reason_stays_wrap() {
    use super::{
        ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, TimeBase, TimestampProvenance,
    };

    let (mut ws, target, lane) = setup();
    begin(&mut ws, 3, 256);
    let first = capture(&mut ws, target, lane, 0.2);
    ws.session_mut()
        .control_retain_automation_take(first)
        .unwrap();
    let second = capture(&mut ws, target, lane, 0.4);
    let pending = ws.session().control().recording().unwrap().clone();
    ws.session_mut().control_with(|c, p| {
        c.install_clock_anchor(
            p,
            ClockAnchor {
                domain: ClockDomainId::MONOTONIC,
                stamp_ticks: 0,
                stamp_base: TimeBase::new(1, 1_000_000_000).unwrap(),
                frame: EngineFrame::new(ClockEpochId::new(0xE0), 0),
                calibration: TimestampProvenance::Carried,
            },
        );
    });
    assert_ne!(ws.session().control().playback().epoch, pending.epoch);
    assert_eq!(sealed(&ws), Some(SealReason::LoopWrap));
    assert_eq!(
        ws.session_mut().control_retain_automation_take(second),
        Err(Refusal::CaptureClosed)
    );
    assert_eq!(ws.session().control().recording(), Some(&pending));
    assert!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes()
            .contains_key(&first)
    );
}

#[test]
fn aut_f01_failed_inflight_wrap_flush_does_not_retain_partial_pass() {
    let (mut ws, target, lane) = setup();
    begin(&mut ws, 3, 256);
    ws.session_mut()
        .control_mut()
        .set_record_budgets(synvelis_workspace::RecordBudgets {
            max_points: 1,
            ..synvelis_workspace::RecordBudgets::default()
        });
    let id = open_recording(&mut ws, target, lane, AutomationMode::Touch);
    write(&mut ws, target, 0, 0.3);
    let rev = ws.session().revision();
    ws.session_mut()
        .control_with(|c, p| c.gesture_begin(p, target, bp(0), rev))
        .unwrap();
    ws.session_mut()
        .control_mut()
        .gesture_update(target, bp(1), 0.4)
        .unwrap();
    assert!(advance(&mut ws, 4).wrapped);

    let pending = ws.session().control().recording().unwrap().clone();
    assert_eq!(pending.segments[&lane], vec![pt(bp(0), 0.3)]);
    assert_eq!(pending.sealed, Some(SealReason::LoopWrap));
    assert_eq!(
        ws.session_mut().control_retain_automation_take(id),
        Err(Refusal::Incomplete)
    );
    assert_eq!(ws.session().control().recording(), Some(&pending));
    assert!(
        ws.session()
            .control()
            .retained_automation_takes()
            .unwrap()
            .passes()
            .is_empty()
    );
}

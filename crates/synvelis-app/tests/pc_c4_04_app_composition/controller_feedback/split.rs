//! Actual split callback/control half integration, not a synthesized
//! physical node-call window or a real-device/GUI receipt.
use super::*;
use serde_json::json;
use synvelis_app::{SessionRoutingCallback, SessionRoutingControl, compose_split_routing_engine};

fn advance(control: &SessionRoutingControl, callback: &mut SessionRoutingCallback, blocks: usize) {
    for _ in 0..blocks {
        let _ = control.pump_prefetch();
        callback.process(256).unwrap();
    }
}

fn publish_project(app: &mut SynvelisApp) {
    let rev = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "split-control".into(),
            },
            rev,
        )
        .unwrap();
}

fn attach_output(app: &mut SynvelisApp, slot: ControllerSourceId) -> OutputPort {
    let mut backend = OutputBackend::new();
    let port = backend.add_port(MidiOutputInfo::new(
        "split-plugin-feedback".into(),
        "split feedback".into(),
        OutputOrigin::Virtual,
        OutputCapabilities::midi1_unstamped(),
    ));
    let choices = app
        .enumerate_controller_outputs("split-plugin-feedback", &backend)
        .unwrap();
    app.attach_controller_output(slot, &choices[0]).unwrap();
    assert!(port.is_open());
    app.set_ui_now(1);
    app.ui_pump();
    app.set_ui_now(2);
    app.ui_pump();
    assert_eq!(port.sent_count(), 0);
    port
}

fn activate_with_queued_control(
    app: &mut SynvelisApp,
    control: &SessionRoutingControl,
    callback: &mut SessionRoutingCallback,
    target: ParameterTargetId,
    project_rev: ProjectRevision,
) -> u64 {
    let pre = app.op_control_status();
    assert_eq!(pre["engine"], json!(true));
    assert!(pre["active_generation"].is_null());
    assert_eq!(
        pre["generation"],
        json!(control.control_generation().unwrap())
    );
    // The same existing fast-control wire path must queue rather than
    // infer activation from the published control handle.
    let queued = app
        .op_control_fast_control(&json!({
            "target":target.to_tagged(),
            "value":0.2,"means":"timed_event",
            "position_frames":100,"project_revision":project_rev.0,
        }))
        .unwrap();
    assert_eq!(queued["outcome"], json!("queued"));
    assert!(app.last_control_tick().unwrap().gated);

    advance(control, callback, 2);
    let active = control.rt_status().active_generation;
    assert_ne!(active, 0);
    app.ui_pump();
    let tick = app.last_control_tick().unwrap();
    assert!(tick.attached && !tick.gated && !tick.stale);
    assert_eq!(tick.generation, active);
    assert_eq!(tick.queue_delivered, 1);
    let status = app.op_control_status();
    assert_eq!(status["active_generation"], json!(active));
    assert_eq!(status["generation"], json!(active));
    // No fabricated physical window for the actual split callback.
    // The existing external observe operation is unavailable without
    // the separate node-call provenance integration.
    let refusal = app.op_control_observe(&json!({})).unwrap_err();
    assert_eq!(refusal.code, ruviform_ui::ipc::codes::UNAVAILABLE);
    active
}

#[test]
fn actual_split_control_cadence_queues_before_activation_then_delivers_report_and_feedback() {
    let FeedbackProject {
        root,
        mut app,
        processor,
        target,
        slot,
        mapping,
        ..
    } = feedback_project("split-feedback");
    let split = compose_split_routing_engine(
        &mut app,
        session_config(root.join("media")),
        vec![ProductPlugin {
            factory: Box::new(SelectiveFactory),
            params: REC_PARAMS.to_vec(),
        }],
    )
    .unwrap();
    let control = split.control;
    let mut callback = split.callback;
    publish_project(&mut app);
    let project_rev = app.workspace().session().revision();
    let before = app.workspace().session().project().clone();
    let history = app
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();
    let active =
        activate_with_queued_control(&mut app, &control, &mut callback, target, project_rev);

    let port = attach_output(&mut app, slot);
    let frame = i64::try_from(app.controller_observed_clock().unwrap().0.frame()).unwrap() + 256;
    assert_eq!(
        app.control_fast_control(fast_write(target, frame, 0.8, project_rev)),
        Some(FastControlOutcome::Delivered)
    );
    advance(&control, &mut callback, 4);
    app.drain_control_reports();
    let reports = app.last_control_drain();
    assert!(reports.attached && !reports.generation_gated && !reports.inactive_gated);
    assert_eq!(reports.generation, active);
    assert_eq!((reports.param_reports, reports.reported), (1, 1));
    assert_eq!(reports.no_pending, 0);
    app.drain_control_param_notices();
    app.set_ui_now(20);
    app.ui_pump();
    assert_eq!(port.sent_events(), [cc(OUTPUT_CC, 51)]);
    assert_eq!(
        app.controller_last_feedback(mapping),
        Some(Ok(ControllerFeedbackOutcome::Sent(51)))
    );

    assert_eq!(app.workspace().session().project(), &before);
    assert_eq!(app.workspace().session().revision(), project_rev);
    assert_eq!(
        app.workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history
    );
    let project = app.workspace().session().project();
    let _ = control
        .with_control_dispatch(|dispatch| dispatch.reenumerate_parameters(project, processor))
        .unwrap();
    app.set_ui_now(30);
    app.ui_pump();
    assert_eq!(port.sent_events(), [cc(OUTPUT_CC, 51)]);
    assert_eq!(
        app.controller_last_feedback(mapping),
        Some(Err(ControllerOutputFault::UnprovenReference))
    );

    // Replacing the actual route is not an implicit output reattach.
    let _replacement = compose_routing_engine(
        &mut app,
        session_config(root.join("media")),
        vec![ProductPlugin {
            factory: Box::new(SelectiveFactory),
            params: REC_PARAMS.to_vec(),
        }],
    );
    assert!(port.is_closed());
    assert!(app.last_control_tick().is_none());
    assert!(app.op_control_status()["active_generation"].is_null());
    app.set_ui_now(40);
    app.ui_pump();
    assert_eq!(port.sent_events(), [cc(OUTPUT_CC, 51)]);
}

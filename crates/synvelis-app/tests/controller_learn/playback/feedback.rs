//! Actual App non-RT feedback through real RF `MockOutput` and existing
//! real callback/`MockInput` owners; no physical hardware or GUI claim.
use super::*;
use ruviform_audio_core::{
    device::DeviceError,
    midi_output::{
        MidiOutputInfo, MidiPortCapabilities, MidiPortOrigin,
        mock::{MockBackend as OutputBackend, MockPort as OutputPort},
    },
};
use synvelis_app::controller_input::{ControllerFeedbackOutcome, ControllerOutputFault};

fn edit_mapping(
    f: &mut DomainFixture,
    mapping: ControllerMappingId,
    edit: impl FnOnce(&mut ControllerMappingSpec),
) {
    let session = f.app.workspace_mut().session_mut();
    let expected = session.project().control.controller_mappings[&mapping].clone();
    let mut spec = expected.spec();
    edit(&mut spec);
    let rev = session.revision();
    session
        .apply(
            ProjectOp::ReplaceControllerMapping {
                mapping_id: mapping,
                expected,
                spec,
            },
            rev,
        )
        .unwrap();
}

fn feedback_address(f: &mut DomainFixture, mapping: ControllerMappingId, number: u8) {
    edit_mapping(f, mapping, |spec| {
        spec.feedback_address = Some(ControllerCcAddress::absolute7(2, number).unwrap());
    });
}

fn output(backend: &mut OutputBackend, id: &str) -> OutputPort {
    backend.add_port(MidiOutputInfo::new(
        id.into(),
        "controller feedback".into(),
        MidiPortOrigin::Virtual,
        MidiPortCapabilities::midi1_unstamped(),
    ))
}

fn event(number: u8, value: u8) -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(2).unwrap(),
        kind: MidiKind::ControlChange {
            controller: MidiController::new(number).unwrap(),
            value: MidiValue::from_u7(value),
        },
    }
}

fn loopback(f: &DomainFixture, a: Option<MidiEvent>, b: Option<MidiEvent>) {
    let stamp = f.app.controller_observed_clock().unwrap().0.frame() + 1;
    if let Some(event) = a {
        let mut observed = cc(&f.app, DOMAIN, stamp, 0);
        observed.event = event;
        f.pa.push(observed);
    }
    if let Some(event) = b {
        let mut observed = cc(&f.app, OTHER, stamp, 0);
        observed.event = event;
        f.pb.push(observed);
    }
}

fn begin_ui_gesture(f: &mut DomainFixture, target: ParameterTargetId, value: f64) {
    let rev = revision(&f.app);
    let at = synvelis_project::BeatPoint::ZERO;
    let session = f.app.workspace_mut().session_mut();
    session
        .control_with(|c, p| c.gesture_begin(p, target, at, rev))
        .unwrap();
    session
        .control_mut()
        .gesture_update(target, at, value)
        .unwrap();
}

#[test]
fn actual_feedback_requires_separate_explicit_output_and_pulls_current_stopped_reference() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    let mut backend = OutputBackend::new();
    let port = output(&mut backend, "feedback-a");
    let choices = f
        .app
        .enumerate_controller_outputs("mock-out", &backend)
        .unwrap();
    assert_eq!(choices[0].info().id, "feedback-a");
    assert!(!port.is_open());
    f.tick(0, None, None);
    assert_eq!(port.sent_count(), 0);
    assert_eq!(f.app.controller_last_feedback(f.ma), None);
    f.app.attach_controller_output(f.a, &choices[0]).unwrap();
    assert!(port.is_open());
    assert!(f.app.controller_output_info(f.a).is_some());
    f.tick(1, None, None);
    assert_eq!(port.sent_count(), 0);
    assert_eq!(
        f.app.controller_last_feedback(f.ma),
        Some(Err(ControllerOutputFault::NoFeedbackAddress))
    );

    let ma = f.ma;
    feedback_address(&mut f, ma, 75);
    f.tick(2, None, None);
    assert_eq!(port.sent_events(), vec![event(75, 64)]);
    let rev = revision(&f.app);
    let before = f.app.workspace().session().project().clone();
    let target = f.ta;
    begin_ui_gesture(&mut f, target, 0.25);
    f.tick(11, None, None); // 9ms since real send
    assert_eq!(port.sent_count(), 1);
    assert_eq!(
        f.app.controller_last_feedback(ma),
        Some(Ok(ControllerFeedbackOutcome::Throttled))
    );
    f.tick(12, None, None); // exact 10ms
    assert_eq!(port.sent_events(), vec![event(75, 64), event(75, 32)]);
    f.tick(13, None, None);
    assert_eq!(port.sent_count(), 2);
    assert_eq!(
        f.app.controller_last_feedback(ma),
        Some(Ok(ControllerFeedbackOutcome::Unchanged))
    );

    // Output permission does not require keeping either input open.
    assert!(f.app.revoke_controller_input(f.a));
    assert!(f.app.revoke_controller_input(f.b));
    assert!(f.pa.is_closed() && f.pb.is_closed() && port.is_open());
    f.app
        .workspace_mut()
        .session_mut()
        .control_mut()
        .gesture_cancel(target)
        .unwrap();
    f.tick(22, None, None);
    assert_eq!(
        port.sent_events(),
        vec![event(75, 64), event(75, 32), event(75, 64)]
    );
    assert_eq!(f.app.workspace().session().project(), &before);
    assert_eq!(revision(&f.app), rev);
    assert!(f.app.revoke_controller_output(f.a));
    assert!(port.is_closed());
}

#[test]
fn actual_feedback_loopback_never_learns_or_writes_and_old_address_retires_with_input_grants() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    let ma = f.ma;
    feedback_address(&mut f, ma, 75);
    f.tick(0, None, None);
    let mut backend = OutputBackend::new();
    let port = output(&mut backend, "feedback-a");
    let choices = f
        .app
        .enumerate_controller_outputs("mock-out", &backend)
        .unwrap();
    f.app.attach_controller_output(f.a, &choices[0]).unwrap();
    f.tick(1, None, None);
    let sent = port.sent_events();
    let [echo] = sent.as_slice() else {
        panic!("one accepted output expected");
    };
    let echo = *echo;
    assert_eq!(echo, event(75, 64));
    let start = f.app.workspace().session().project().clone();
    let rev = revision(&f.app);
    let history = f
        .app
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();

    f.app.set_ui_now(2);
    let learn = f.app.begin_controller_learn(f.b, f.tb).unwrap();
    loopback(&f, Some(echo), Some(echo));
    f.tick(3, None, None);
    assert_eq!(
        f.app.controller_learn_progress(),
        ControllerLearnProgress::Armed(learn)
    );
    for source in [f.a, f.b] {
        let read = f.app.controller_last_read(source).unwrap();
        assert_eq!(
            (read.drained, read.feedback_suppressed, read.not_routed),
            (1, 1, 0)
        );
    }
    f.app.cancel_controller_learn(learn).unwrap();
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.app.workspace().session().project(), &start);
    assert_eq!(
        f.app
            .workspace()
            .session()
            .controller()
            .history_states()
            .count(),
        history
    );

    // Genuine input at the other CC still enters the normal domain
    // path; its own accepted preview remains suppressed at later cadence
    // and after its exact Off base commit, not just during a time window.
    f.tick(4, Some(0), None);
    f.tick(5, Some(127), None);
    assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
    assert_eq!(
        f.app.controller_last_feedback(ma),
        Some(Ok(ControllerFeedbackOutcome::InputEchoSuppressed))
    );
    f.tick(15, None, None);
    assert_eq!(port.sent_count(), 1);
    f.tick(255, None, None);
    assert_eq!(f.base_value(f.ta), 1.0_f64.to_bits());
    assert_eq!(revision(&f.app).0, rev.0 + 1);
    f.tick(256, None, None);
    assert_eq!(port.sent_count(), 1);

    check_retired_output_address(&mut f, &port, echo);
}

fn check_retired_output_address(f: &mut DomainFixture, port: &OutputPort, echo: MidiEvent) {
    let ma = f.ma;
    let mb = f.mb;
    // A new authored collision does not forget the already accepted
    // address. Current output refuses, and the old actual input grant
    // cannot write B's newly authored row from delayed feedback.
    edit_mapping(f, mb, |spec| {
        spec.cc = ControllerCcAddress::absolute7(2, 75).unwrap();
    });
    f.tick(257, None, None);
    assert_eq!(
        f.app.controller_last_feedback(ma),
        Some(Err(ControllerOutputFault::FeedbackCollision))
    );
    assert!(f.app.revoke_controller_output(f.a));
    assert!(port.is_closed() && f.pa.is_open() && f.pb.is_open());
    let before = f.app.workspace().session().project().clone();
    let rev = revision(&f.app);
    loopback(f, Some(echo), Some(echo));
    f.tick(258, None, None);
    assert_eq!(
        f.app.controller_last_read(f.a).unwrap().feedback_suppressed,
        1
    );
    assert_eq!(
        f.app.controller_last_read(f.b).unwrap().feedback_suppressed,
        1
    );
    assert_eq!(f.app.workspace().session().project(), &before);
    assert_eq!(revision(&f.app), rev);
    assert!(f.app.revoke_controller_input(f.a));
    loopback(f, None, Some(echo));
    f.tick(259, None, None);
    assert_eq!(
        f.app.controller_last_read(f.b).unwrap().feedback_suppressed,
        1
    );
    assert_eq!(f.reference(f.tb), 0.5_f64.to_bits());

    // Only once the last old input grant retires may a fresh actual
    // subscription legitimately operate that formerly reserved CC.
    assert!(f.app.revoke_controller_input(f.b));
    let mut renewed = MockBackend::new();
    let old = f.pb.clone();
    f.pb = renewed.add_port(info("b", OTHER));
    let choices = f
        .app
        .enumerate_controller_inputs("mock-reselected", &renewed)
        .unwrap();
    f.app
        .attach_controller_input(f.b, &choices[0], anchor(&f.app, OTHER))
        .unwrap();
    assert!(old.is_closed() && f.pb.is_open());
    loopback(f, None, Some(event(75, 0)));
    f.tick(260, None, None);
    assert_eq!(
        f.app.controller_last_read(f.b).unwrap().feedback_suppressed,
        0
    );
    assert_eq!(f.status(f.b), Some(ControllerDomainStatus::PickupWaiting));
    loopback(f, None, Some(event(75, 127)));
    f.tick(261, None, None);
    assert_eq!(f.reference(f.tb), 1.0_f64.to_bits());
    assert_eq!(
        f.app.controller_last_read(f.b).unwrap().feedback_suppressed,
        0
    );
    assert_eq!(revision(&f.app), rev); // preview only
    f.tick(511, None, None);
    assert_eq!(f.base_value(f.tb), 1.0_f64.to_bits());
    assert_eq!(revision(&f.app).0, rev.0 + 1);
}

#[test]
fn actual_feedback_failure_is_output_only_and_engine_replacement_revokes_remaining_output() {
    let mut f = DomainFixture::new(AutomationMode::Read);
    let ma = f.ma;
    let mb = f.mb;
    feedback_address(&mut f, ma, 75);
    feedback_address(&mut f, mb, 77);
    f.tick(0, None, None);
    let mut backend = OutputBackend::new();
    let a = output(&mut backend, "out-a");
    let b = output(&mut backend, "out-b");
    let choices = f
        .app
        .enumerate_controller_outputs("mock-out", &backend)
        .unwrap();
    f.app.attach_controller_output(f.a, &choices[0]).unwrap();
    f.app.attach_controller_output(f.b, &choices[1]).unwrap();
    f.tick(1, None, None);
    assert_eq!(a.sent_events(), vec![event(75, 64)]);
    assert_eq!(b.sent_events(), vec![event(77, 64)]);
    a.fail_next_send(DeviceError::StreamInvalidated);
    let ta = f.ta;
    begin_ui_gesture(&mut f, ta, 0.25);
    f.tick(11, None, None);
    assert_eq!(
        f.app.controller_last_feedback(ma),
        Some(Err(ControllerOutputFault::Backend(
            DeviceError::StreamInvalidated
        )))
    );
    assert!(a.is_closed() && b.is_open() && f.pa.is_open() && f.pb.is_open());
    assert_eq!(a.sent_count(), 1);
    assert_eq!(b.sent_count(), 1);
    let tb = f.tb;
    begin_ui_gesture(&mut f, tb, 0.75);
    f.tick(21, None, None);
    assert_eq!(b.sent_events(), vec![event(77, 64), event(77, 95)]);
    assert_eq!(a.sent_count(), 1);
    drop(f.callback);
    let split = compose_split_routing_engine(&mut f.app, config(&f.root.0, 5), Vec::new()).unwrap();
    publish_current(&f.app, split.control.clone());
    let mut callback = split.callback;
    let _ = split.control.pump_prefetch();
    callback.process(BLOCK).unwrap();
    assert!(b.is_closed() && f.pa.is_closed() && f.pb.is_closed());
    assert_eq!(f.app.controller_output_info(f.b), None);
    assert!(f.app.attach_controller_output(f.b, &choices[1]).is_err());
    f.app.set_ui_now(31);
    f.app.ui_pump();
    assert_eq!(b.sent_count(), 2);
}

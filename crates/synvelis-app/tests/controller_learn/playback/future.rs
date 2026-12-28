//! Real split callback reservation and future controller candidate tests.
//! No assertion of a rolling transport or RT parameter delivery.

use super::*;

fn callback_at(f: &mut DomainFixture, ms: u64, frames: usize) {
    let before = f.app.controller_observed_clock().unwrap().0;
    let _ = f.control.pump_prefetch();
    f.callback.process(frames).unwrap();
    let after = f.app.controller_observed_clock().unwrap().0;
    assert!(before.same_epoch(after));
    assert_eq!(after.frame() - before.frame(), frames as u64);
    f.app.set_ui_now(ms);
    f.app.ui_pump();
}

/// Stamp after the head of the upcoming full callback. The following
/// actual callback, not a virtual UI tick, may cover the sample.
fn beyond_next(f: &DomainFixture, tail: u64, raw: u8) {
    let head = f.app.controller_observed_clock().unwrap().0.frame();
    let stamp = head + BLOCK as u64 + tail;
    f.pa.push(cc(&f.app, DOMAIN, stamp, raw));
}

#[test]
fn actual_future_cc_waits_for_next_device_reservation_without_early_or_duplicate_writer() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    f.tick(1, Some(0), None);
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    let rev = revision(&f.app);
    let base = f.reference(f.ta);
    beyond_next(&f, 64, 127);
    callback_at(&mut f, 2, BLOCK);
    let held = f.app.controller_last_read(f.a).unwrap();
    assert_eq!(held.drained, 1);
    assert_eq!(held.future_held, 1);
    assert_eq!(held.not_routed, 0);
    assert_eq!(f.reference(f.ta), base);
    assert_eq!(revision(&f.app), rev);
    assert!(matches!(
        f.app.controller_slot_status(f.a),
        ControllerSlotStatus::Connected { .. }
    ));

    // Same witness UI pump cannot invent a new reservation or a new
    // raw read; the last actual writer remains untouched.
    f.app.set_ui_now(3);
    f.app.ui_pump();
    let still = f.app.controller_last_read(f.a).unwrap();
    assert!(!still.read_performed);
    assert_eq!(still.future_held, 1);
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    assert_eq!(f.reference(f.ta), base);

    callback_at(&mut f, 4, BLOCK);
    let ready = f.app.controller_last_read(f.a).unwrap();
    assert_eq!(ready.drained, 0); // actual raw sample was consumed once
    assert_eq!(ready.future_held, 0);
    assert_eq!(ready.not_routed, 1); // domain preview, NOT engine delivery
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Previewed {
            mapping: f.ma,
            value: 1.0,
        })
    );
    assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
    assert_eq!(revision(&f.app), rev);

    callback_at(&mut f, 253, BLOCK); // 249 ms after accepted preview
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().not_routed, 0);
    callback_at(&mut f, 254, BLOCK); // one ordinary Off commit
    assert_eq!(revision(&f.app).0, rev.0 + 1);
    assert_eq!(f.base_value(f.ta), 1.0_f64.to_bits());
    assert!(f.app.workspace_mut().session_mut().undo().unwrap());
    assert_eq!(f.base_value(f.ta), base);
}

#[test]
fn actual_too_far_and_unreached_next_callback_retire_exact_grant_only() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    f.tick(1, Some(0), None);
    let rev = revision(&f.app);
    let base = f.reference(f.ta);
    // Finite bound is the configured max callback, not a guessed
    // transport time. One frame beyond that bound is not retained.
    beyond_next(&f, BLOCK as u64 + 1, 127);
    callback_at(&mut f, 2, BLOCK);
    assert_eq!(
        f.app.controller_slot_status(f.a),
        ControllerSlotStatus::Blocked(ControllerInputFault::FutureStamp)
    );
    assert!(f.pa.is_closed());
    assert!(f.pb.is_open() && !f.pb.is_closed());
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.reference(f.ta), base);

    let mut f = DomainFixture::new(AutomationMode::Off);
    f.tick(1, Some(0), None);
    let rev = revision(&f.app);
    let base = f.reference(f.ta);
    beyond_next(&f, 200, 127);
    callback_at(&mut f, 2, BLOCK);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().future_held, 1);
    // The next actual reservation is a real shorter callback. It has
    // not reached the retained frame, despite the original bound.
    callback_at(&mut f, 3, BLOCK / 2);
    assert_eq!(
        f.app.controller_slot_status(f.a),
        ControllerSlotStatus::Blocked(ControllerInputFault::FutureReservationMissed {
            pending: 1,
            read: 0
        })
    );
    assert!(f.pa.is_closed());
    assert!(f.pb.is_open() && !f.pb.is_closed());
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.reference(f.ta), base);
}

#[test]
fn actual_future_normal_sample_cannot_enter_new_learn_ownership() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    f.tick(1, Some(0), None);
    let rev = revision(&f.app);
    let base = f.reference(f.ta);
    beyond_next(&f, 64, 127);
    callback_at(&mut f, 2, BLOCK);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().future_held, 1);
    let learn = f.app.begin_controller_learn(f.a, f.ta).unwrap();
    callback_at(&mut f, 3, BLOCK);
    assert_eq!(
        f.app.controller_learn_progress(),
        ControllerLearnProgress::Armed(learn)
    );
    assert_eq!(f.app.controller_last_read(f.a).unwrap().future_held, 0);
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.reference(f.ta), base);
}

#[test]
fn a_seek_to_the_same_beat_or_stop_cannot_reassign_a_retained_cc_to_a_new_run() {
    for rolling in [false, true] {
        let mut f = DomainFixture::new(AutomationMode::Off);
        let before = f.app.workspace().session().project().clone();
        let rev = revision(&f.app);
        if rolling {
            f.app
                .workspace_mut()
                .session_mut()
                .control_with(ControlSession::transport_play);
        }
        beyond_next(&f, 64, 0);
        callback_at(&mut f, 1, BLOCK);
        assert_eq!(f.app.controller_last_read(f.a).unwrap().future_held, 1);
        f.app
            .workspace_mut()
            .session_mut()
            .control_with(|control, project| {
                if rolling {
                    control.transport_stop(project);
                } else {
                    control.transport_seek(project, synvelis_project::BeatPoint::ZERO);
                }
            });
        // The fresh event shares the retained event's device stamp. Only the
        // fresh event belongs to this transport run.
        let stamp = f.app.controller_observed_clock().unwrap().0.frame() + 64;
        f.pa.push(cc(&f.app, DOMAIN, stamp, 127));
        callback_at(&mut f, 2, BLOCK);
        let read = f.app.controller_last_read(f.a).unwrap();
        assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
        assert_eq!(read.future_retired, 1);
        assert_eq!(read.not_routed, 1);
        assert_eq!(read.future_held, 0);
        f.tick(253, None, None);
        assert_eq!(revision(&f.app), rev);
        assert_eq!(f.app.workspace().session().project(), &before);
    }
}

#[test]
fn restored_mode_retires_only_its_pending_input_even_between_pumps() {
    for poll_in_read in [false, true] {
        let mut f = DomainFixture::new(AutomationMode::Off);
        let rev = revision(&f.app);
        let stamp = f.app.controller_observed_clock().unwrap().0.frame() + BLOCK as u64 + 1;
        f.pa.push(cc(&f.app, DOMAIN, stamp, 0));
        f.pb.push(cc(&f.app, OTHER, stamp, 0));
        callback_at(&mut f, 1, BLOCK);
        for slot in [f.a, f.b] {
            assert_eq!(f.app.controller_last_read(slot).unwrap().future_held, 1);
        }
        f.app
            .workspace_mut()
            .session_mut()
            .control_with(|c, p| c.set_mode(p, f.ta, AutomationMode::Read))
            .unwrap();
        if poll_in_read {
            f.app.ui_pump();
            let a = f.app.controller_last_read(f.a).unwrap();
            assert!(!a.read_performed);
            assert_eq!((a.future_held, a.future_retired), (0, 1));
            assert_eq!(f.app.controller_last_read(f.b).unwrap().future_held, 1);
        }
        f.app
            .workspace_mut()
            .session_mut()
            .control_with(|c, p| c.set_mode(p, f.ta, AutomationMode::Off))
            .unwrap();
        f.tick(2, Some(127), Some(127));
        assert_eq!(
            f.app.controller_last_read(f.a).unwrap().future_retired,
            usize::from(!poll_in_read)
        );
        assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
        assert_eq!(f.reference(f.tb), 1.0_f64.to_bits());
        f.tick(252, None, None);
        assert_eq!(revision(&f.app).0, rev.0 + 1);
        assert_eq!(f.base_value(f.ta), 0.5_f64.to_bits());
        assert_eq!(f.base_value(f.tb), 1.0_f64.to_bits());
    }
}

#[test]
fn the_same_owner_can_use_a_deferred_sample_in_the_open_off_group() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    let rev = revision(&f.app);
    f.tick(0, Some(0), None);
    f.tick(1, Some(127), None);
    assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
    beyond_next(&f, 1, 64);
    callback_at(&mut f, 2, BLOCK);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().future_held, 1);
    assert_eq!(f.reference(f.ta), 1.0_f64.to_bits());
    callback_at(&mut f, 3, BLOCK);
    let expected = (64.0_f64 / 127.0).to_bits();
    assert_eq!(f.reference(f.ta), expected);
    f.tick(252, None, None);
    assert_eq!(revision(&f.app), rev);
    f.tick(253, None, None);
    assert_eq!(revision(&f.app).0, rev.0 + 1);
    assert_eq!(f.base_value(f.ta), expected);
    assert!(f.app.workspace_mut().session_mut().undo().unwrap());
    assert_eq!(f.base_value(f.ta), 0.5_f64.to_bits());
}

#[test]
fn a_foreign_ui_gesture_cannot_lend_its_cc_to_a_later_controller_gesture() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    let rev = revision(&f.app);
    let at = synvelis_project::BeatPoint::ZERO;
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(|control, project| {
            control.gesture_begin(project, f.ta, at, rev).unwrap();
            control.gesture_update(f.ta, at, 0.25).unwrap();
        });
    beyond_next(&f, 1, 0);
    callback_at(&mut f, 1, BLOCK);
    assert_eq!(f.reference(f.ta), 0.25_f64.to_bits());
    f.app
        .workspace_mut()
        .session_mut()
        .control_mut()
        .gesture_cancel(f.ta)
        .unwrap();
    f.tick(2, Some(127), None);
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    f.tick(252, None, None);
    assert_eq!(revision(&f.app), rev);
    assert!(f.pa.is_open());
}

#[test]
fn actual_feedback_reservation_prevents_future_echo_before_hold_and_at_release() {
    use ruviform_audio_core::midi_output::{
        MidiOutputInfo, MidiPortCapabilities, MidiPortOrigin, mock::MockBackend as OutputBackend,
    };

    let mut f = DomainFixture::new(AutomationMode::Off);
    {
        let session = f.app.workspace_mut().session_mut();
        let expected = session.project().control.controller_mappings[&f.ma].clone();
        let mut spec = expected.spec();
        spec.feedback_address = Some(ControllerCcAddress::absolute7(2, 75).unwrap());
        let rev = session.revision();
        session
            .apply(
                ProjectOp::ReplaceControllerMapping {
                    mapping_id: f.ma,
                    expected,
                    spec,
                },
                rev,
            )
            .unwrap();
    }
    f.tick(1, None, None);
    let rev = revision(&f.app);
    let before = f.app.workspace().session().project().clone();
    let stamp = f.app.controller_observed_clock().unwrap().0.frame() + BLOCK as u64 + 64;
    let mut later_echo = cc(&f.app, DOMAIN, stamp, 64);
    later_echo.event.kind = MidiKind::ControlChange {
        controller: MidiController::new(75).unwrap(),
        value: MidiValue::from_u7(64),
    };
    // There is no output owner yet. The qualified normal CC can be held,
    // but that grants no actual writer authority or Learn candidate.
    f.pa.push(later_echo);
    callback_at(&mut f, 2, BLOCK);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().future_held, 1);

    let mut backend = OutputBackend::new();
    let port = backend.add_port(MidiOutputInfo::new(
        "later feedback".into(),
        "controller feedback".into(),
        MidiPortOrigin::Virtual,
        MidiPortCapabilities::midi1_unstamped(),
    ));
    let output = f
        .app
        .enumerate_controller_outputs("mock-out", &backend)
        .unwrap();
    f.app.attach_controller_output(f.a, &output[0]).unwrap();
    callback_at(&mut f, 3, BLOCK);
    let withheld = f.app.controller_last_read(f.a).unwrap();
    assert_eq!(withheld.future_held, 0);
    assert_eq!(withheld.feedback_suppressed, 1);
    assert_eq!(withheld.not_routed, 0);
    let sent = port.sent_events();
    let [echo] = sent.as_slice() else {
        panic!("one accepted current feedback output expected");
    };

    let stamp = f.app.controller_observed_clock().unwrap().0.frame() + BLOCK as u64 + 64;
    let mut observed = cc(&f.app, DOMAIN, stamp, 0);
    observed.event = *echo;
    f.pa.push(observed);
    callback_at(&mut f, 4, BLOCK);
    let withheld = f.app.controller_last_read(f.a).unwrap();
    assert_eq!(withheld.drained, 1);
    assert_eq!(withheld.feedback_suppressed, 1);
    assert_eq!(withheld.future_held, 0);
    callback_at(&mut f, 5, BLOCK);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().not_routed, 0);
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.app.workspace().session().project(), &before);
}

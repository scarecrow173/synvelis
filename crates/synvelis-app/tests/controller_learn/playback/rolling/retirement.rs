//! An unread device sample keeps its original position across transport
//! boundaries, including callbacks the input pump never observed.
use super::*;

const N: usize = 16;

fn stopped(mode: AutomationMode) -> DomainFixture {
    DomainFixture::with_preroll(mode, Scratch::new(), app(), stepped_target, PREROLL)
}

fn enqueue(f: &DomainFixture, frame: usize, value: u8) {
    f.pa.push(cc(&f.app, DOMAIN, frame as u64, value));
}

fn stopped_pump(f: &mut DomainFixture, ms: u64) {
    process(f, N);
    f.app.set_ui_now(40_000 + ms);
    f.app.ui_pump();
}

#[test]
fn rt_unread_cc_from_a_retired_graph_cannot_begin_a_stopped_gesture() {
    for polled in [false, true] {
        let mut f = stopped(AutomationMode::Off);
        let before = revision(&f.app);
        let old = f.control.rt_status().active_generation;
        let start = device(&f);
        if polled {
            stopped_pump(&mut f, 0);
        } else {
            process(&mut f, N);
        }
        publish_current(&f.app, f.control.clone());
        // Both messages first reach the port after the old span completed.
        enqueue(&f, start + 1, 0);
        enqueue(&f, start + 2, 127);
        stopped_pump(&mut f, 1);
        assert_ne!(f.control.rt_status().active_generation, old);
        assert_eq!(f.app.controller_last_read(f.a).unwrap().discarded, 2);
        assert_eq!(
            f.status(f.a),
            Some(ControllerDomainStatus::Discarded { mapping: f.ma })
        );
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
        stopped_pump(&mut f, 251);
        assert_eq!(revision(&f.app), before);
    }
}

#[test]
fn rt_unread_rolling_cc_after_stop_or_pause_cannot_enter_off_or_read() {
    for mode in [AutomationMode::Off, AutomationMode::Read] {
        for pause in [false, true] {
            let mut f = rolling_with(mode, stepped_target);
            let before = f.app.workspace().session().project().clone();
            let start = device(&f);
            advance(&mut f, N);
            let control = f.app.workspace().session().control();
            let run = control.transport_generation().unwrap();
            let pass = control.playback().pass;
            let generation = f.control.rt_status().active_generation;
            f.app.workspace_mut().session_mut().control_with(|c, p| {
                if pause {
                    c.transport_pause();
                } else {
                    c.transport_stop(p);
                }
            });
            enqueue(&f, start + 1, 0);
            let late = cc(&f.app, DOMAIN, (start + 2) as u64, 127);
            let stamp = late.stamp;
            f.pa.push(late);
            stopped_pump(&mut f, 1);
            let status = f.status(f.a);
            let Some(ControllerDomainStatus::Blocked(ControllerDomainBlock::RollingLate(pos))) =
                status
            else {
                panic!("missing late receipt for {mode:?}, pause={pause}: {status:?}");
            };
            let frame = |v: usize| EngineFrame::new(ClockEpochId::new(4), v as u64);
            assert_eq!(pos.mapping, f.ma);
            assert_eq!((pos.stamp, pos.value), (stamp, 127));
            assert_eq!(pos.frame, frame(start + 2));
            assert_eq!(pos.device, frame(start)..frame(start + N));
            assert_eq!(pos.node.generation, generation);
            assert_eq!(pos.node.call_start_frame, start as u64);
            assert_eq!(pos.node.call_frames as usize, N);
            assert_eq!(
                pos.graph.start.value(),
                i64::try_from(PREROLL + start).unwrap()
            );
            assert_eq!(
                pos.graph.end.value(),
                i64::try_from(PREROLL + start + N).unwrap()
            );
            assert_eq!(
                pos.position.value(),
                i64::try_from(PREROLL + start + 2).unwrap()
            );
            assert_eq!(pos.beat, beat(PREROLL + start + 2));
            assert_eq!((pos.transport_generation, pos.pass), (run, pass));
            assert_eq!(pos.revision, revision(&f.app));
            assert_eq!(f.app.controller_last_read(f.a).unwrap().not_routed, 2);
            assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
            assert_eq!(
                f.app.workspace().session().control().writer_state(f.ta),
                WriterState::Idle
            );
            stopped_pump(&mut f, 251);
            assert_eq!(f.app.workspace().session().project(), &before);
        }
    }
}

#[test]
fn rt_stop_watermark_splits_one_read_even_without_a_rolling_poll() {
    let mut f = stopped(AutomationMode::Off);
    let before = revision(&f.app);
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(ControlSession::transport_play);
    let start = device(&f);
    enqueue(&f, start + 1, 0);
    process(&mut f, N);
    process(&mut f, 11);
    let stop = device(&f);
    enqueue(&f, stop, 0);
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(ControlSession::transport_stop);
    enqueue(&f, stop + 1, 127);
    stopped_pump(&mut f, 1);
    let read = f.app.controller_last_read(f.a).unwrap();
    assert_eq!(
        (read.drained, read.discarded, read.future_retired),
        (3, 2, 0)
    );
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    // The first post-stop value did seed a new pickup. Only the next
    // genuine crossing may write a point and eventually one Undo edit.
    enqueue(&f, device(&f) + 1, 0);
    stopped_pump(&mut f, 2);
    assert_eq!(f.reference(f.ta), 0.0_f64.to_bits());
    stopped_pump(&mut f, 252);
    assert_eq!(revision(&f.app).0, before.0 + 1);
    assert_eq!(f.base_value(f.ta), 0.0_f64.to_bits());
    assert!(f.app.workspace_mut().session_mut().undo().unwrap());
    assert_eq!(f.base_value(f.ta), 0.5_f64.to_bits());
}

#[test]
fn rt_unpolled_same_position_seek_cannot_reassign_cc_to_the_new_transport() {
    let mut f = stopped(AutomationMode::Read);
    let start = device(&f);
    process(&mut f, N);
    f.app.workspace_mut().session_mut().control_with(|c, p| {
        c.transport_seek(p, c.playback().position);
    });
    enqueue(&f, start + 1, 0);
    enqueue(&f, start + 2, 127);
    stopped_pump(&mut f, 1);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().discarded, 2);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Discarded { mapping: f.ma })
    );
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
}

#[test]
fn rt_unread_cc_cannot_cross_a_restored_mode_but_the_other_target_is_live() {
    let mut f = stopped(AutomationMode::Read);
    let start = device(&f);
    process(&mut f, N);
    f.app.workspace_mut().session_mut().control_with(|c, p| {
        c.set_mode(p, f.ta, AutomationMode::Off).unwrap();
        c.set_mode(p, f.ta, AutomationMode::Read).unwrap();
    });
    for (frame, raw) in [(start + 1, 0), (start + 2, 127)] {
        enqueue(&f, frame, raw);
        f.pb.push(cc(&f.app, OTHER, frame as u64, raw));
    }
    stopped_pump(&mut f, 1);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().discarded, 2);
    assert_eq!(f.app.controller_last_read(f.b).unwrap().discarded, 0);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Discarded { mapping: f.ma })
    );
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    assert_eq!(f.reference(f.tb), 1.0_f64.to_bits());
}

#[test]
fn rt_unread_cc_under_a_ui_writer_cannot_become_a_new_pickup_on_release() {
    for release in ["end", "cancel", "focus"] {
        let mut f = stopped(AutomationMode::Read);
        let rev = revision(&f.app);
        let at = BeatPoint::ZERO;
        f.app.workspace_mut().session_mut().control_with(|c, p| {
            c.gesture_begin(p, f.ta, at, rev).unwrap();
            c.gesture_update(f.ta, at, 0.25).unwrap();
        });
        let start = device(&f);
        process(&mut f, N);
        f.app
            .workspace_mut()
            .session_mut()
            .control_with(|c, p| match release {
                "end" => {
                    c.gesture_end(p, f.ta).unwrap();
                }
                "cancel" => c.gesture_cancel(f.ta).unwrap(),
                "focus" => c.note_focus_lost(),
                _ => unreachable!(),
            });
        enqueue(&f, start + 1, 0);
        enqueue(&f, start + 2, 127);
        stopped_pump(&mut f, 1);
        assert_eq!(
            f.status(f.a),
            Some(ControllerDomainStatus::Discarded { mapping: f.ma }),
            "{release}"
        );
        assert_eq!(f.app.controller_last_read(f.a).unwrap().discarded, 2);
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
        enqueue(&f, device(&f) + 1, 127);
        stopped_pump(&mut f, 2);
        assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
        assert_eq!(revision(&f.app), rev);
    }
}

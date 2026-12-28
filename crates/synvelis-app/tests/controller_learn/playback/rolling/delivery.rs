//! Only the exact device boundary is still timely for the split master.

use super::*;
use ruviform_media_core::MediaTime;
use synvelis_project::{AutomationLaneId, AutomationPoint};

const STEP: usize = 13;

fn idle(f: &mut DomainFixture, now: u64) {
    f.app.set_ui_now(now);
    f.app.ui_pump();
}

fn advance_return(f: &mut DomainFixture, elapsed_ms: i64) {
    f.app
        .workspace_mut()
        .session_mut()
        .control_mut()
        .clock_advance(MediaTime::new(90 * elapsed_ms, TimeBase::COMMON_90K))
        .unwrap();
}

fn rearm(f: &mut DomainFixture) {
    assert!(f.app.revoke_controller_input(f.a));
    let mut backend = MockBackend::new();
    f.pa = backend.add_port(info("a", DOMAIN));
    let choices = f
        .app
        .enumerate_controller_inputs("rearmed", &backend)
        .unwrap();
    f.app
        .attach_controller_input(f.a, &choices[0], anchor(&f.app, DOMAIN))
        .unwrap();
}

fn pump_after_audio(f: &mut DomainFixture, now: u64) {
    let position = beat(PREROLL + device(f));
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(|control, project| {
            control.transport_advance(project, position).unwrap();
        });
    idle(f, now);
}

fn boundary(f: &mut DomainFixture, value: u8) {
    let end = device(f) + STEP;
    f.pa.push(cc(&f.app, DOMAIN, end as u64, value));
    advance(f, STEP);
}

#[test]
fn rt_rolling_read_crosses_pickup_and_changes_actual_master_pcm() {
    for (from, raw, value, gain) in [
        (127, 0, 0.0_f64, 0.0_f32),
        (0, 64, 64.0 / 127.0, 64.0 / 127.0),
        (0, 127, 1.0, 1.0),
    ] {
        let mut f = rolling_with(AutomationMode::Read, stepped_target);
        let before = f.app.workspace().session().project().clone();
        let rev = revision(&f.app);
        boundary(&mut f, from);
        assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
        let start = device(&f) + STEP;
        let now = 20_000 + (PREROLL + start) as u64;
        let stamp = cc(&f.app, DOMAIN, start as u64, raw).stamp;
        boundary(&mut f, raw);
        let frame = EngineFrame::new(ClockEpochId::new(4), start as u64);
        assert_eq!(
            f.status(f.a),
            Some(ControllerDomainStatus::Queued {
                mapping: f.ma,
                stamp,
                frame,
                value
            })
        );
        let read = f.app.controller_last_read(f.a).unwrap();
        assert_eq!(
            (read.drained, read.not_routed, read.rolling_queued),
            (1, 0, 1)
        );
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
        process_with_gain(&mut f, 23, |_| gain);
        pump_after_audio(&mut f, now + 5);
        let Some(ControllerDomainStatus::Delivered {
            position,
            value: delivered,
        }) = f.status(f.a)
        else {
            panic!("missing master receipt: {:?}", f.status(f.a));
        };
        assert_eq!(position.stamp, stamp);
        assert_eq!(position.frame, frame);
        assert_eq!(position.mapping, f.ma);
        assert_eq!(position.device.start, frame);
        assert_eq!(position.value, raw);
        assert_eq!(position.node.call_frames, 23);
        assert_eq!(position.beat, beat(PREROLL + start));
        assert_eq!(position.position, position.graph.start);
        assert_eq!(position.revision, rev);
        assert_eq!(delivered.to_bits(), value.to_bits());
        assert_eq!(f.reference(f.ta), value.to_bits());
        idle(&mut f, now + 249);
        process_with_gain(&mut f, 7, |_| gain);
        pump_after_audio(&mut f, now + 250);
        assert_eq!(
            f.status(f.a),
            Some(ControllerDomainStatus::Ended {
                mapping: f.ma,
                end: GestureEnd::Returned
            })
        );
        idle(&mut f, now + 251);
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
        process(&mut f, 19);
        assert_eq!(revision(&f.app), rev);
        assert_eq!(f.app.workspace().session().project(), &before);
    }
}

fn recording(
    mode: AutomationMode,
    armed: bool,
    enabled: bool,
    open: bool,
) -> (DomainFixture, AutomationLaneId) {
    let mut f = rolling_with(mode, |c| {
        apply(
            c,
            ProjectOp::AddAutomationLane {
                target: ParameterTargetId::new(MASTER_FADER_RAW),
            },
        );
        stepped_target(c)
    });
    let session = f.app.workspace_mut().session_mut();
    let lane = *session.project().control.lanes.keys().next().unwrap();
    let revision = session.revision();
    session.control_with(|control, project| {
        if armed {
            control.set_arm(project, f.ta, WriteArm::Armed).unwrap();
        }
        control.bind_write_lane(project, f.ta, lane).unwrap();
        control.set_record_enabled(enabled);
        if open {
            control.record_start(project, revision).unwrap();
        }
    });
    f.app.ui_pump();
    (f, lane)
}

fn queue_same_frame(f: &mut DomainFixture) -> (usize, u64) {
    let start = device(f) + STEP;
    f.pa.push_batch([0, 64, 127, 127].map(|raw| cc(&f.app, DOMAIN, start as u64, raw)));
    advance(f, STEP);
    let read = f.app.controller_last_read(f.a).unwrap();
    assert_eq!(
        (read.drained, read.rolling_queued, read.not_routed),
        (4, 1, 3)
    );
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Queued { value: 1.0, .. })
    ));
    (start, 20_000 + (PREROLL + start) as u64)
}

#[test]
fn rt_rolling_same_sample_records_one_manual_point_then_returns_or_holds_until_revoke() {
    for mode in [
        AutomationMode::Touch,
        AutomationMode::Latch,
        AutomationMode::Write,
    ] {
        let (mut f, lane) = recording(mode, true, true, true);
        let before = f.app.workspace().session().project().clone();
        let (start, now) = queue_same_frame(&mut f);
        process_with_gain(&mut f, 19, |_| 1.0);
        pump_after_audio(&mut f, now + 1);
        assert!(matches!(
            f.status(f.a),
            Some(ControllerDomainStatus::Delivered { value: 1.0, .. })
        ));
        idle(&mut f, now + 249);
        assert_eq!(
            f.app.workspace().session().control().writer_state(f.ta),
            WriterState::Gesture
        );
        idle(&mut f, now + 250);
        let end = if mode == AutomationMode::Latch {
            GestureEnd::Latched { value: 1.0 }
        } else {
            GestureEnd::Written { points: 1 }
        };
        assert_eq!(
            f.status(f.a),
            Some(ControllerDomainStatus::Ended {
                mapping: f.ma,
                end: end.clone()
            })
        );
        idle(&mut f, now + 251);
        let control = f.app.workspace().session().control();
        let points = &control.recording().unwrap().segments[&lane];
        assert_eq!(
            points,
            &[AutomationPoint {
                pos: beat(PREROLL + start),
                value: 1.0
            }]
        );
        process_with_gain(&mut f, 9, |_| 1.0);
        if mode == AutomationMode::Touch {
            advance_return(&mut f, 75);
            pump_after_audio(&mut f, now + 325);
            process_with_gain(&mut f, 21, |_| 0.75);
            advance_return(&mut f, 150);
            pump_after_audio(&mut f, now + 400);
            assert_eq!(
                f.status(f.a),
                Some(ControllerDomainStatus::Ended { mapping: f.ma, end })
            );
            assert_eq!(
                f.app
                    .workspace()
                    .session()
                    .control()
                    .recording()
                    .unwrap()
                    .segments[&lane]
                    .len(),
                1
            );
        } else {
            pump_after_audio(&mut f, now + 265);
            let recorded = f
                .app
                .workspace()
                .session()
                .control()
                .recording()
                .unwrap()
                .segments[&lane]
                .clone();
            assert_eq!(recorded.len(), 2);
            assert_eq!(recorded[1].pos, beat(PREROLL + start + 19));
            assert_eq!(recorded[1].value.to_bits(), 1.0_f64.to_bits());
            assert!(f.app.revoke_controller_input(f.a));
            assert!(f.pb.is_open());
            assert_eq!(
                f.app
                    .workspace()
                    .session()
                    .control()
                    .recording()
                    .unwrap()
                    .segments[&lane],
                recorded
            );
        }
        process(&mut f, 17);
        let session = f.app.workspace().session();
        assert_eq!(session.control().writer_state(f.ta), WriterState::Idle);
        assert_eq!(session.project(), &before);
    }
}

#[test]
fn rt_rolling_replaced_generation_cannot_record_a_held_controller_value() {
    for mode in [AutomationMode::Write, AutomationMode::Latch] {
        let (mut f, lane) = recording(mode, true, true, true);
        let (_, now) = queue_same_frame(&mut f);
        process_with_gain(&mut f, 19, |_| 1.0);
        pump_after_audio(&mut f, now + 250);
        let recorded = f
            .app
            .workspace()
            .session()
            .control()
            .recording()
            .unwrap()
            .segments[&lane]
            .clone();
        assert_eq!(recorded.len(), 1);
        publish_current(&f.app, f.control.clone());
        process(&mut f, 9);
        pump_after_audio(&mut f, now + 259);
        assert!(matches!(
            f.status(f.a),
            Some(ControllerDomainStatus::Discarded { .. })
        ));
        let control = f.app.workspace().session().control();
        assert_eq!(control.writer_state(f.ta), WriterState::Idle);
        assert_eq!(control.recording().unwrap().segments[&lane], recorded);
    }
}

#[test]
fn rt_rolling_touch_uses_the_session_return_phase_even_without_a_new_device_frame() {
    let (mut f, lane) = recording(AutomationMode::Touch, true, true, true);
    let (_, now) = queue_same_frame(&mut f);
    process_with_gain(&mut f, 19, |_| 1.0);
    pump_after_audio(&mut f, now + 250);
    advance_return(&mut f, 75);
    idle(&mut f, now + 325);
    assert_eq!(f.reference(f.ta), 0.75_f64.to_bits());
    process_with_gain(&mut f, 7, |_| 0.75);
    pump_after_audio(&mut f, now + 326);
    advance_return(&mut f, 150);
    process(&mut f, 7);
    pump_after_audio(&mut f, now + 400);
    let control = f.app.workspace().session().control();
    assert_eq!(control.writer_state(f.ta), WriterState::Idle);
    assert_eq!(control.recording().unwrap().segments[&lane].len(), 1);
}

#[test]
fn rt_rolling_equal_values_extend_one_gesture_without_repeating_its_recorded_point() {
    let (mut f, lane) = recording(AutomationMode::Touch, true, true, true);
    let (first, now) = queue_same_frame(&mut f);
    let second = first + 7;
    f.pa.push(cc(&f.app, DOMAIN, second as u64, 64));
    process_with_gain(&mut f, 7, |_| 1.0);
    pump_after_audio(&mut f, now + 113);
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Queued { frame, .. }) if frame.frame() == second as u64
    ));
    f.pa.push(cc(&f.app, DOMAIN, (second + 11) as u64, 64));
    process_with_gain(&mut f, 11, |_| 64.0 / 127.0);
    pump_after_audio(&mut f, now + 200);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::MatchedReference)
    );
    assert_eq!(f.app.controller_last_read(f.a).unwrap().rolling_queued, 0);
    process_with_gain(&mut f, 17, |_| 64.0 / 127.0);
    pump_after_audio(&mut f, now + 449);
    assert_eq!(
        f.app.workspace().session().control().writer_state(f.ta),
        WriterState::Gesture
    );
    idle(&mut f, now + 450);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Ended {
            mapping: f.ma,
            end: GestureEnd::Written { points: 2 }
        })
    );
    let record = f.app.workspace().session().control().recording().unwrap();
    assert_eq!(
        record.segments[&lane],
        [
            AutomationPoint {
                pos: beat(PREROLL + first),
                value: 1.0
            },
            AutomationPoint {
                pos: beat(PREROLL + second),
                value: 64.0 / 127.0
            },
        ]
    );
}

#[test]
fn rt_rolling_touch_can_start_a_new_group_on_its_exact_release_boundary() {
    let (mut f, lane) = recording(AutomationMode::Touch, true, true, true);
    let (start, now) = queue_same_frame(&mut f);
    let next = start + 9;
    f.pa.push(cc(&f.app, DOMAIN, next as u64, 0));
    process_with_gain(&mut f, 9, |_| 1.0);
    pump_after_audio(&mut f, now + 250);
    assert!(
        matches!(
            f.status(f.a),
            Some(ControllerDomainStatus::Queued { value: 0.0, .. })
        ),
        "new group: {:?}",
        f.status(f.a)
    );
    let record = f.app.workspace().session().control().recording().unwrap();
    assert_eq!(
        record.segments[&lane],
        [AutomationPoint {
            pos: beat(PREROLL + start),
            value: 1.0
        },]
    );
    process_with_gain(&mut f, 7, |_| 0.0);
    pump_after_audio(&mut f, now + 251);
    idle(&mut f, now + 500);
    let record = f.app.workspace().session().control().recording().unwrap();
    assert_eq!(
        record.segments[&lane],
        [
            AutomationPoint {
                pos: beat(PREROLL + start),
                value: 1.0
            },
            AutomationPoint {
                pos: beat(PREROLL + next),
                value: 0.0
            },
        ]
    );
}

#[test]
fn rt_rolling_another_port_cannot_inherit_a_release_on_the_same_poll() {
    let mut f = rolling_with(AutomationMode::Read, |_| {
        ParameterTargetId::new(MASTER_FADER_RAW)
    });
    let (start, now) = queue_same_frame(&mut f);
    f.pb.push_batch([127, 0].map(|raw| cc(&f.app, OTHER, (start + 9) as u64, raw)));
    process_with_gain(&mut f, 9, |_| 1.0);
    pump_after_audio(&mut f, now + 250);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Ended {
            mapping: f.ma,
            end: GestureEnd::Returned
        })
    );
    assert_eq!(
        f.status(f.b),
        Some(ControllerDomainStatus::Blocked(
            ControllerDomainBlock::RollingClockUnproven
        ))
    );
    assert_eq!(f.app.controller_last_read(f.b).unwrap().rolling_queued, 0);
    f.pb.push(cc(&f.app, OTHER, (start + 16) as u64, 127));
    process(&mut f, 7);
    pump_after_audio(&mut f, now + 251);
    assert_eq!(f.status(f.b), Some(ControllerDomainStatus::PickupWaiting));
}

#[test]
fn rt_rolling_competing_ports_cannot_replace_the_same_sample_writer() {
    let mut f = rolling_with(AutomationMode::Read, |_| {
        ParameterTargetId::new(MASTER_FADER_RAW)
    });
    let start = (device(&f) + STEP) as u64;
    f.pa.push_batch([0, 127].map(|raw| cc(&f.app, DOMAIN, start, raw)));
    f.pb.push_batch([127, 0].map(|raw| cc(&f.app, OTHER, start, raw)));
    advance(&mut f, STEP);
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Queued { value: 1.0, .. })
    ));
    assert_eq!(
        f.status(f.b),
        Some(ControllerDomainStatus::Blocked(ControllerDomainBlock::Busy))
    );
    assert_eq!(f.app.controller_last_read(f.b).unwrap().rolling_queued, 0);
    process_with_gain(&mut f, 9, |_| 1.0);
    pump_after_audio(&mut f, 20_400);
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Delivered { value: 1.0, .. })
    ));
    assert!(f.app.revoke_controller_input(f.b));
    process_with_gain(&mut f, 9, |_| 1.0);
    pump_after_audio(&mut f, 20_401);
    assert!(f.app.revoke_controller_input(f.a));
    process(&mut f, 9);
}

#[test]
fn rt_rolling_preview_without_all_write_gates_never_creates_recording_data() {
    for mode in [
        AutomationMode::Read,
        AutomationMode::Touch,
        AutomationMode::Latch,
        AutomationMode::Write,
    ] {
        for (armed, enabled) in [(false, true), (true, false), (true, true)] {
            let (mut f, _) = recording(mode, armed, enabled, false);
            let before = f.app.workspace().session().project().clone();
            let (_, now) = queue_same_frame(&mut f);
            process_with_gain(&mut f, 31, |_| 1.0);
            pump_after_audio(&mut f, now + 250);
            assert_eq!(
                f.status(f.a),
                Some(ControllerDomainStatus::Ended {
                    mapping: f.ma,
                    end: GestureEnd::Returned
                })
            );
            let session = f.app.workspace().session();
            assert!(session.control().recording().is_none());
            assert_eq!(session.project(), &before);
            if mode == AutomationMode::Touch {
                assert!(f.app.revoke_controller_input(f.a));
            }
            process(&mut f, 11);
        }
    }
}

#[test]
fn rt_rolling_two_ports_override_authored_steps_and_revoke_independently() {
    use synvelis_project::{
        AutomationRegion, BeatRange, ConflictPolicy, Interpolation, strip_channel_target_id,
    };

    let start = PREROLL + BLOCK + STEP;
    let mut f = rolling_with(AutomationMode::Read, |c| {
        let target = ParameterTargetId::new(MASTER_FADER_RAW);
        apply(c, ProjectOp::AddAutomationLane { target });
        let lane = *c.live().control.lanes.keys().next().unwrap();
        apply(
            c,
            ProjectOp::WriteAutomationRegion {
                lane,
                policy: ConflictPolicy::Replace,
                region: AutomationRegion {
                    range: BeatRange::try_new(beat(0), beat(1000)).unwrap(),
                    interpolation: Interpolation::Step,
                    points: [
                        (0, 0.5),
                        (start, 0.25),
                        (start + 3, 0.0),
                        (start + 7, 1.0),
                        (start + 14, 0.5),
                    ]
                    .map(|(frame, value)| AutomationPoint {
                        pos: beat(frame),
                        value,
                    })
                    .into(),
                },
            },
        );
        let strip_id = c.live().routing.buses[&c.live().routing.master].strip;
        apply(c, ProjectOp::SetStripPan { strip_id, pan: 0.5 });
        strip_channel_target_id(c.live(), strip_id, ParameterRole::Pan).unwrap()
    });
    let before = f.app.workspace().session().project().clone();
    let ticks = (start - PREROLL) as u64;
    f.pa.push_batch([0, 64].map(|raw| cc(&f.app, DOMAIN, ticks, raw)));
    f.pb.push_batch([127, 0].map(|raw| cc(&f.app, OTHER, ticks, raw)));
    process_with_gain(&mut f, STEP, |_| 0.5 * std::f32::consts::FRAC_1_SQRT_2);
    pump_at(&mut f, start);
    for slot in [f.a, f.b] {
        assert!(matches!(
            f.status(slot),
            Some(ControllerDomainStatus::Queued { .. })
        ));
    }
    process_stereo(&mut f, 12, |_, ch| [64.0 / 127.0, 0.0][ch]);
    pump_at(&mut f, start + 12);
    for (slot, mapping, raw) in [(f.a, f.ma, 64), (f.b, f.mb, 0)] {
        let Some(ControllerDomainStatus::Delivered { position, .. }) = f.status(slot) else {
            panic!("missing receipt for {slot:?}");
        };
        assert_eq!(position.mapping, mapping);
        assert_eq!(position.beat, beat(start));
        assert_eq!(position.value, raw);
    }
    assert!(f.app.revoke_controller_input(f.a));
    process_stereo(&mut f, 10, |frame, ch| {
        [if frame < start + 14 { 1.0 } else { 0.5 }, 0.0][ch]
    });
    pump_at(&mut f, start + 22);
    assert!(f.app.revoke_controller_input(f.b));
    process_with_gain(&mut f, 13, |_| 0.5 * std::f32::consts::FRAC_1_SQRT_2);
    assert_eq!(f.app.workspace().session().project(), &before);
}

#[test]
fn rt_rolling_unrouted_discrete_target_is_explicitly_unsupported() {
    let mut f = rolling_with(AutomationMode::Read, stepped_target);
    for raw in [0, 64, 127] {
        let ticks = (device(&f) + STEP) as u64;
        f.pb.push(cc(&f.app, OTHER, ticks, raw));
        advance(&mut f, STEP);
        assert_eq!(
            f.status(f.b),
            Some(ControllerDomainStatus::Blocked(
                ControllerDomainBlock::RollingUnsupported
            ))
        );
        assert_eq!(f.reference(f.tb), 0.5_f64.to_bits());
        assert_eq!(f.app.controller_last_read(f.b).unwrap().rolling_queued, 0);
    }
    process(&mut f, STEP);
}

#[test]
fn rt_rolling_queued_point_never_crosses_a_transport_grant_or_callback_boundary() {
    for change in [
        "seek",
        "loop",
        "epoch",
        "pause",
        "arm",
        "activation",
        "rearm",
        "zero",
        "failed",
        "unpublished revision",
        "advance",
        "timeout",
    ] {
        let (mut f, lane) = recording(AutomationMode::Touch, true, true, true);
        let (start, now) = queue_same_frame(&mut f);
        let pos = beat(PREROLL + start);
        let clock = anchor(&f.app, DOMAIN);
        let generation = f.control.rt_status().active_generation;
        match change {
            "activation" => publish_current(&f.app, f.control.clone()),
            "rearm" => rearm(&mut f),
            "zero" => f.callback.process(0).unwrap(),
            "failed" => assert!(f.callback.process(BLOCK + 1).is_err()),
            "unpublished revision" => apply(
                f.app.workspace_mut().session_mut().controller_mut(),
                ProjectOp::SetProjectName {
                    name: "unpublished".into(),
                },
            ),
            "timeout" => idle(&mut f, now + 250),
            _ => f
                .app
                .workspace_mut()
                .session_mut()
                .control_with(|c, p| match change {
                    "seek" => c.transport_seek(p, pos),
                    "loop" => {
                        c.set_loop(p, Some((pos, beat(PREROLL + start + 2))))
                            .unwrap();
                        c.set_loop(p, None).unwrap();
                    }
                    "epoch" => {
                        c.install_clock_anchor(
                            p,
                            ClockAnchor {
                                frame: EngineFrame::new(ClockEpochId::new(7), 0),
                                ..clock
                            },
                        );
                        c.install_clock_anchor(p, clock);
                    }
                    "pause" => {
                        c.transport_pause();
                        c.transport_resume();
                    }
                    "arm" => {
                        c.set_arm(p, f.ta, WriteArm::Disarmed).unwrap();
                        c.set_arm(p, f.ta, WriteArm::Armed).unwrap();
                    }
                    "advance" => {
                        c.transport_advance(p, beat(PREROLL + start + 1)).unwrap();
                        c.transport_advance(p, pos).unwrap();
                    }
                    _ => unreachable!(),
                }),
        }
        process(&mut f, 17);
        pump_after_audio(&mut f, now + 251);
        if change == "activation" {
            assert_ne!(generation, f.control.rt_status().active_generation);
        }
        if change == "rearm" {
            assert!(f.status(f.a).is_none());
        } else {
            assert!(
                matches!(
                    f.status(f.a),
                    Some(ControllerDomainStatus::Discarded { .. })
                ),
                "{change}: {:?}",
                f.status(f.a)
            );
        }
        let control = f.app.workspace().session().control();
        assert_eq!(control.writer_state(f.ta), WriterState::Idle, "{change}");
        assert!(
            !control.recording().unwrap().segments.contains_key(&lane),
            "{change}"
        );
        process(&mut f, 9);
    }
}

#[test]
fn rt_rolling_missed_callback_does_not_repeat_or_confirm_a_point() {
    let (mut f, lane) = recording(AutomationMode::Touch, true, true, true);
    let (_, now) = queue_same_frame(&mut f);
    process_with_gain(&mut f, 9, |_| 1.0);
    process(&mut f, 17);
    pump_after_audio(&mut f, now + 26);
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Discarded {
            reason: ControllerDomainBlock::RollingClockUnproven,
            ..
        })
    ));
    idle(&mut f, now + 250);
    let control = f.app.workspace().session().control();
    assert_eq!(control.writer_state(f.ta), WriterState::Idle);
    assert!(!control.recording().unwrap().segments.contains_key(&lane));
    process(&mut f, 13);
}

#[test]
fn rt_rolling_queue_full_revokes_the_unconfirmed_writer_and_leaves_other_ports_open() {
    let (mut f, lane) = recording(AutomationMode::Touch, true, true, true);
    let start = (device(&f) + STEP) as u64;
    f.pa.push_batch([
        cc(&f.app, DOMAIN, start, 0),
        cc(&f.app, DOMAIN, start, 127),
        cc(&f.app, DOMAIN, start + 1, 64),
    ]);
    advance(&mut f, STEP);
    let read = f.app.controller_last_read(f.a).unwrap();
    assert_eq!((read.rolling_queued, read.future_held), (1, 1));
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Queued { .. })
    ));
    process_with_gain(&mut f, 19, |_| 1.0);
    f.pa.push_batch((0..256).map(|_| cc(&f.app, DOMAIN, start + 19, 0)));
    pump_after_audio(&mut f, 21_000);
    assert_eq!(
        f.app.controller_slot_status(f.a),
        ControllerSlotStatus::Blocked(ControllerInputFault::FutureQueueFull {
            pending: 1,
            read: 256
        })
    );
    assert!(f.pa.is_closed() && f.pb.is_open());
    assert!(f.status(f.a).is_none());
    let control = f.app.workspace().session().control();
    assert_eq!(control.writer_state(f.ta), WriterState::Idle);
    assert!(!control.recording().unwrap().segments.contains_key(&lane));
    process(&mut f, 13);
}

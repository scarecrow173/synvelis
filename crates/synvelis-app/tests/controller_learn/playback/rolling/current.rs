//! Exact boundary input under exclusive split callback ownership.
use super::*;
use ruviform_media_core::MediaTime;
use synvelis_project::{
    AutomationPoint, AutomationRegion, BeatRange, ConflictPolicy, Interpolation,
};

const N: usize = 16;

fn pump(f: &mut DomainFixture, ms: u64, values: &[u8]) {
    let start = device(f);
    for value in values {
        f.pa.push(cc(&f.app, DOMAIN, start as u64, *value));
    }
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(|control, project| {
            control
                .transport_advance(project, beat(PREROLL + start))
                .unwrap();
        });
    f.app.set_ui_now(30_000 + ms);
    f.app.ui_pump();
}

fn drive(f: &mut DomainFixture, gain: impl Fn(usize, usize) -> f32) {
    let start = device(f);
    let _ = f.control.collect();
    let input = f.control.device_input().unwrap();
    for _ in 0..4 {
        let _ = f.control.pump_prefetch();
    }
    let measured = f.app.with_controller_callback(&mut f.callback, |callback| {
        allocation_counter::measure(|| callback.process(N).unwrap())
    });
    assert_eq!((measured.count_total, measured.count_current), (0, 0));
    assert_eq!(device(f), start + N);
    assert_eq!(f.control.rt_status().fault_flags, 0);
    assert_eq!(f.callback.rt().strip_control_faults(), 0);
    assert_eq!(f.control.non_finite_stats().affected_samples, 0);
    let pcm = f.callback.rt().output_reader(input).unwrap();
    for ch in 0..2 {
        for (i, sample) in pcm.data.channel(ch).unwrap()[..N].iter().enumerate() {
            let frame = PREROLL + start + i;
            let expected = fixture_sample_f32(ch, frame) * gain(ch, frame);
            assert_eq!(
                sample.to_bits(),
                expected.to_bits(),
                "frame {frame} ch {ch}"
            );
        }
    }
}

fn lane(c: &mut ProjectController) -> ParameterTargetId {
    let target = ParameterTargetId::new(MASTER_FADER_RAW);
    apply(c, ProjectOp::AddAutomationLane { target });
    stepped_target(c)
}

fn ready(mode: AutomationMode, record: bool) -> DomainFixture {
    let mut f = rolling_with(mode, lane);
    let revision = revision(&f.app);
    if record {
        f.app
            .workspace_mut()
            .session_mut()
            .control_with(|control, project| {
                let lane = *project.control.lanes.keys().next().unwrap();
                control.bind_write_lane(project, f.ta, lane).unwrap();
                control.set_arm(project, f.ta, WriteArm::Armed).unwrap();
                control.set_record_enabled(true);
                control.record_start(project, revision).unwrap();
            });
    }
    advance(&mut f, N);
    process(&mut f, N);
    pump(&mut f, 0, &[0]);
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Queued { .. })
    ));
    drive(&mut f, |_, _| 0.5);
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    f
}

#[test]
fn rt_rolling_current_read_reports_only_the_one_actual_call_and_returns_at_250_ms() {
    let mut f = ready(AutomationMode::Read, false);
    let before = f.app.workspace().session().project().clone();
    for (ms, raw, gain) in [(1, 64, 64.0_f32 / 127.0), (2, 127, 1.0), (3, 0, 0.0)] {
        let start = device(&f);
        let frame = EngineFrame::new(ClockEpochId::new(4), start as u64);
        let stamp = cc(&f.app, DOMAIN, start as u64, raw).stamp;
        let prior = f.reference(f.ta);
        pump(&mut f, ms, &[raw]);
        assert_eq!(
            f.status(f.a),
            Some(ControllerDomainStatus::Queued {
                mapping: f.ma,
                frame
            })
        );
        assert_eq!(prior, f.reference(f.ta));
        drive(&mut f, |_, _| gain);
        assert_eq!(
            f.status(f.a),
            Some(ControllerDomainStatus::Delivered {
                mapping: f.ma,
                stamp,
                frame,
                beat: beat(PREROLL + start),
                node: synvelis_player::routing_engine::ObservedBlock {
                    generation: f.control.rt_status().active_generation,
                    call_start_frame: start as u64,
                    call_frames: 16,
                },
                value: f64::from(raw) / 127.0,
            })
        );
        assert_eq!(f.app.controller_last_read(f.a).unwrap().not_routed, 0);
    }
    pump(&mut f, 252, &[]);
    drive(&mut f, |_, _| 0.0);
    pump(&mut f, 253, &[]);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Ended {
            mapping: f.ma,
            end: GestureEnd::Returned
        })
    );
    drive(&mut f, |_, _| 0.5);
    assert_eq!(f.app.workspace().session().project(), &before);
}

#[test]
fn rt_rolling_current_same_frame_writes_once_and_held_revoke_returns_to_authored_pcm() {
    for mode in [
        AutomationMode::Touch,
        AutomationMode::Latch,
        AutomationMode::Write,
    ] {
        for record in [false, true] {
            let mut f = ready(mode, record);
            let start = beat(PREROLL + device(&f));
            if record && mode != AutomationMode::Write {
                // The writer checks the budget before same-position dedup.
                // Write also has independent control-rate held columns.
                let c = f.app.workspace_mut().session_mut().control_mut();
                let mut limits = c.record_budgets();
                limits.max_points = 1;
                c.set_record_budgets(limits);
            }
            pump(&mut f, 1, &[64, 100, 127]);
            drive(&mut f, |_, _| 1.0);
            assert_eq!(f.app.controller_last_read(f.a).unwrap().not_routed, 2);
            assert!(matches!(
                f.status(f.a),
                Some(ControllerDomainStatus::Delivered { .. })
            ));
            pump(&mut f, 250, &[]);
            drive(&mut f, |_, _| 1.0);
            pump(&mut f, 251, &[]);
            let control = f.app.workspace().session().control();
            if record {
                let end = if mode == AutomationMode::Latch {
                    GestureEnd::Latched { value: 1.0 }
                } else {
                    GestureEnd::Written { points: 1 }
                };
                assert_eq!(
                    f.status(f.a),
                    Some(ControllerDomainStatus::Ended { mapping: f.ma, end })
                );
                let tx = control.recording().unwrap();
                let points = &tx.segments[&tx.fixed_lanes[&f.ta]];
                assert_eq!(
                    points
                        .iter()
                        .filter(|p| p.pos == start)
                        .copied()
                        .collect::<Vec<_>>(),
                    [AutomationPoint {
                        pos: start,
                        value: 1.0
                    }]
                );
            } else {
                assert!(control.recording().is_none());
            }
            let held = record || mode == AutomationMode::Touch;
            drive(&mut f, |_, _| if held { 1.0 } else { 0.5 });
            assert!(f.app.revoke_controller_input(f.a));
            assert_eq!(
                f.app.workspace().session().control().writer_state(f.ta),
                WriterState::Idle
            );
            pump(&mut f, 252, &[]);
            drive(&mut f, |_, _| 0.5);
        }
    }
}

#[test]
fn rt_rolling_current_same_owner_can_retouch_on_the_exact_release_boundary() {
    for mode in [
        AutomationMode::Touch,
        AutomationMode::Latch,
        AutomationMode::Write,
    ] {
        let mut f = ready(mode, true);
        let first = beat(PREROLL + device(&f));
        pump(&mut f, 1, &[127]);
        drive(&mut f, |_, _| 1.0);
        let second = beat(PREROLL + device(&f));
        pump(&mut f, 251, &[64, 0]);
        assert!(
            matches!(f.status(f.a), Some(ControllerDomainStatus::Queued { .. })),
            "{mode:?} {:?}",
            f.status(f.a)
        );
        drive(&mut f, |_, _| 0.0);
        assert!(matches!(
            f.status(f.a),
            Some(ControllerDomainStatus::Delivered { beat, .. }) if beat == second
        ));
        pump(&mut f, 501, &[]);
        let tx = f.app.workspace().session().control().recording().unwrap();
        let points = &tx.segments[&tx.fixed_lanes[&f.ta]];
        for (pos, value) in [(first, 1.0), (second, 0.0)] {
            assert_eq!(
                points
                    .iter()
                    .filter(|p| p.pos == pos)
                    .copied()
                    .collect::<Vec<_>>(),
                [AutomationPoint { pos, value }]
            );
        }
    }
}

#[test]
fn rt_rolling_current_a_second_grant_cannot_share_the_writer_or_inherit_its_pickup() {
    let mut f = rolling_with(AutomationMode::Touch, |_| {
        ParameterTargetId::new(MASTER_FADER_RAW)
    });
    process(&mut f, N);
    f.pb.push(cc(&f.app, OTHER, device(&f) as u64, 127));
    pump(&mut f, 0, &[0]);
    drive(&mut f, |_, _| 0.5);
    assert_eq!(f.status(f.b), Some(ControllerDomainStatus::PickupWaiting));
    f.pb.push(cc(&f.app, OTHER, device(&f) as u64, 0));
    pump(&mut f, 1, &[127]);
    drive(&mut f, |_, _| 1.0);
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Delivered { .. })
    ));
    assert_eq!(
        f.status(f.b),
        Some(ControllerDomainStatus::Discarded { mapping: f.mb })
    );
    f.pb.push(cc(&f.app, OTHER, device(&f) as u64, 0));
    pump(&mut f, 251, &[]);
    drive(&mut f, |_, _| 1.0);
    assert_eq!(
        f.status(f.b),
        Some(ControllerDomainStatus::Blocked(ControllerDomainBlock::Busy))
    );
    assert!(f.app.revoke_controller_input(f.a));
    pump(&mut f, 252, &[]);
    drive(&mut f, |_, _| 0.5);
    f.pb.push(cc(&f.app, OTHER, device(&f) as u64, 0));
    pump(&mut f, 253, &[]);
    drive(&mut f, |_, _| 0.5);
    assert_eq!(f.status(f.b), Some(ControllerDomainStatus::PickupWaiting));
    f.pb.push(cc(&f.app, OTHER, device(&f) as u64, 127));
    pump(&mut f, 254, &[]);
    drive(&mut f, |_, _| 1.0);
    assert!(matches!(
        f.status(f.b),
        Some(ControllerDomainStatus::Delivered { .. })
    ));
}

#[test]
fn rt_rolling_current_touch_blends_with_the_actual_lane_at_each_frame() {
    let mut f = rolling_with(AutomationMode::Touch, |c| {
        let other = lane(c);
        let lane = *c.live().control.lanes.keys().next().unwrap();
        apply(
            c,
            ProjectOp::WriteAutomationRegion {
                lane,
                region: AutomationRegion {
                    range: BeatRange::try_new(beat(0), beat(600)).unwrap(),
                    interpolation: Interpolation::Step,
                    points: [(0, 0.5), (310, 0.0), (342, 0.25), (345, 0.75)]
                        .map(|(pos, value)| AutomationPoint {
                            pos: beat(pos),
                            value,
                        })
                        .into(),
                },
                policy: ConflictPolicy::Replace,
            },
        );
        other
    });
    process(&mut f, N);
    pump(&mut f, 0, &[0]);
    drive(&mut f, |_, _| 0.5);
    pump(&mut f, 1, &[127]);
    drive(&mut f, |_, _| 1.0);
    pump(&mut f, 251, &[]);
    drive(&mut f, |_, _| 1.0);
    let c = f.app.workspace_mut().session_mut().control_mut();
    let dur = c.return_duration();
    c.clock_advance(MediaTime::new(dur.value() / 2, dur.base()))
        .unwrap();
    pump(&mut f, 252, &[]);
    drive(&mut f, |_, frame| {
        if frame < 342 {
            0.5
        } else if frame < 345 {
            0.625
        } else {
            0.875
        }
    });
    let c = f.app.workspace_mut().session_mut().control_mut();
    c.clock_advance(MediaTime::new(dur.value(), dur.base()))
        .unwrap();
    pump(&mut f, 253, &[]);
    drive(&mut f, |_, _| 0.75);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Ended {
            mapping: f.ma,
            end: GestureEnd::Returned
        })
    );
}

#[test]
fn rt_rolling_current_fails_closed_on_owner_changes_even_without_another_poll() {
    for change in [
        "seek",
        "loop",
        "epoch",
        "generation",
        "revoke",
        "mode",
        "skip",
        "failure",
    ] {
        let mut f = ready(AutomationMode::Read, false);
        pump(&mut f, 1, &[127]);
        let clock = anchor(&f.app, DOMAIN);
        let session = f.app.workspace_mut().session_mut();
        match change {
            "seek" => session.control_with(|c, p| c.transport_seek(p, c.playback().position)),
            "loop" => session.control_with(|c, p| {
                c.set_loop(p, Some((beat(0), beat(512)))).unwrap();
                c.set_loop(p, None).unwrap();
            }),
            "epoch" => session.control_with(|c, p| {
                c.install_clock_anchor(
                    p,
                    ClockAnchor {
                        frame: EngineFrame::new(ClockEpochId::new(7), 0),
                        ..clock
                    },
                );
                c.install_clock_anchor(p, clock);
            }),
            "mode" => session.control_with(|c, p| {
                c.set_mode(p, f.ta, AutomationMode::Write).unwrap();
                c.set_mode(p, f.ta, AutomationMode::Read).unwrap();
            }),
            "generation" => publish_current(&f.app, f.control.clone()),
            "revoke" => assert!(f.app.revoke_controller_input(f.a)),
            "skip" => f.app.with_controller_callback(&mut f.callback, |_| ()),
            "failure" => f.app.with_controller_callback(&mut f.callback, |cb| {
                assert!(cb.process(BLOCK + 1).is_err());
            }),
            _ => unreachable!(),
        }
        drive(&mut f, |_, _| 0.5);
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits(), "{change}");
        if change != "revoke" {
            assert_eq!(
                f.status(f.a),
                Some(ControllerDomainStatus::Discarded { mapping: f.ma }),
                "{change}"
            );
        }
    }
}

#[test]
fn rt_rolling_current_master_pan_and_fader_land_in_one_block() {
    let mut f = rolling_with(AutomationMode::Read, |c| {
        let strip_id = c.live().routing.buses[&c.live().routing.master].strip;
        apply(c, ProjectOp::SetStripPan { strip_id, pan: 0.5 });
        synvelis_project::strip_channel_target_id(c.live(), strip_id, ParameterRole::Pan).unwrap()
    });
    let center = 0.5 * std::f32::consts::FRAC_1_SQRT_2;
    process_with_gain(&mut f, N, |_| center);
    f.pb.push(cc(&f.app, OTHER, device(&f) as u64, 127));
    pump(&mut f, 0, &[0]);
    drive(&mut f, |_, _| center);
    f.pb.push(cc(&f.app, OTHER, device(&f) as u64, 0));
    pump(&mut f, 1, &[64]);
    drive(&mut f, |ch, _| if ch == 0 { 64.0 / 127.0 } else { 0.0 });
    let node = |source| match f.status(source).unwrap() {
        ControllerDomainStatus::Delivered { node, .. } => node,
        status => panic!("not delivered: {status:?}"),
    };
    assert_eq!(node(f.a), node(f.b));
    f.pb.push(cc(&f.app, OTHER, device(&f) as u64, 127));
    pump(&mut f, 2, &[127]);
    drive(&mut f, |ch, _| {
        if ch == 0 {
            std::f32::consts::FRAC_PI_2.cos()
        } else {
            1.0
        }
    });
}

#[test]
fn rt_rolling_current_does_not_promote_unbound_discrete_targets_or_replay_a_skipped_call() {
    let mut f = ready(AutomationMode::Read, false);
    f.pb.push(cc(&f.app, OTHER, device(&f) as u64, 95));
    pump(&mut f, 1, &[127]);
    assert_eq!(
        f.status(f.b),
        Some(ControllerDomainStatus::Unsupported { mapping: f.mb })
    );
    assert_eq!(f.reference(f.tb), 0.5_f64.to_bits());
    process(&mut f, N);
    pump(&mut f, 2, &[]);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Discarded { mapping: f.ma })
    );
    drive(&mut f, |_, _| 0.5);
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    pump(&mut f, 3, &[127]);
    drive(&mut f, |_, _| 0.5);
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
}

#[test]
fn rt_rolling_current_recording_gates_require_a_fixed_target_in_the_open_pass() {
    for (armed, enabled) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut f = rolling_with(AutomationMode::Latch, lane);
        f.app
            .workspace_mut()
            .session_mut()
            .control_with(|control, project| {
                if armed {
                    control.set_arm(project, f.ta, WriteArm::Armed).unwrap();
                }
                control.set_record_enabled(enabled);
            });
        advance(&mut f, N);
        process(&mut f, N);
        pump(&mut f, 0, &[0]);
        drive(&mut f, |_, _| 0.5);
        pump(&mut f, 1, &[127]);
        drive(&mut f, |_, _| 1.0);
        pump(&mut f, 251, &[]);
        assert_eq!(
            f.status(f.a),
            Some(ControllerDomainStatus::Ended {
                mapping: f.ma,
                end: GestureEnd::Returned
            })
        );
        drive(&mut f, |_, _| 0.5);
        let control = f.app.workspace().session().control();
        assert!(control.recording().is_none());
        assert_eq!(control.writer_state(f.ta), WriterState::Idle);
    }
}

#[test]
fn rt_rolling_current_queue_full_retires_active_gesture_and_the_entire_read() {
    let mut f = ready(AutomationMode::Touch, true);
    pump(&mut f, 1, &[127]);
    drive(&mut f, |_, _| 1.0);
    let future = device(&f) as u64 + 1;
    f.pa.push(cc(&f.app, DOMAIN, future, 64));
    pump(&mut f, 2, &[]);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().future_held, 1);
    drive(&mut f, |_, _| 1.0);
    pump(&mut f, 3, &[0; 256]);
    assert_eq!(
        f.app.controller_slot_status(f.a),
        ControllerSlotStatus::Blocked(ControllerInputFault::FutureQueueFull {
            pending: 1,
            read: 256
        })
    );
    drive(&mut f, |_, _| 0.5);
    let control = f.app.workspace().session().control();
    assert_eq!(control.writer_state(f.ta), WriterState::Idle);
    assert!(control.recording().unwrap().segments.is_empty());
}

#[test]
fn rt_rolling_current_generation_replaced_after_admission_cannot_consume_the_input() {
    use synvelis_workspace::EnginePort;

    let mut f = ready(AutomationMode::Read, false);
    pump(&mut f, 1, &[127]);
    let old = f.control.rt_status().active_generation;
    let session = f.app.workspace().session();
    let project = session.project().clone();
    let rev = session.revision();
    let owner = session.controller().baseline_identity();
    let mut engine = f.control.clone();
    let start = device(&f);
    f.app.with_controller_callback(&mut f.callback, |callback| {
        engine.on_project_revision_for_owner(&project, rev, &owner);
        assert!(engine.last_prepare_error().is_none());
        assert_eq!(engine.rt_status().active_generation, old);
        for _ in 0..4 {
            let _ = engine.pump_prefetch();
        }
        let measured = allocation_counter::measure(|| callback.process(N).unwrap());
        assert_eq!((measured.count_total, measured.count_current), (0, 0));
    });
    assert_ne!(f.control.rt_status().active_generation, old);
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Discarded { mapping: f.ma })
    );
    let pcm = f
        .callback
        .rt()
        .output_reader(f.control.device_input().unwrap())
        .unwrap();
    for ch in 0..2 {
        for (i, sample) in pcm.data.channel(ch).unwrap()[..N].iter().enumerate() {
            assert_eq!(
                sample.to_bits(),
                (fixture_sample_f32(ch, PREROLL + start + i) * 0.5).to_bits()
            );
        }
    }
    drop(pcm);
    process(&mut f, N);
}

#[test]
fn rt_rolling_current_records_the_manual_value_before_modulation_and_commits_one_undo() {
    use synvelis_project::{Polarity, SourceKind, Transform};
    let mut f = rolling_with(AutomationMode::Touch, |c| {
        let other = lane(c);
        apply(
            c,
            ProjectOp::AddModulationSource {
                owner: ControlOwner::Project,
                kind: SourceKind::Macro { value: 1.0 },
            },
        );
        let source = *c.live().control.sources.keys().next().unwrap();
        apply(
            c,
            ProjectOp::AddModulationAssignment {
                source,
                target: ParameterTargetId::new(MASTER_FADER_RAW),
                depth: 0.25,
                depth_source: None,
                polarity: Polarity::Bipolar,
                transform: Transform::Identity,
                enabled: true,
            },
        );
        other
    });
    let before = f.app.workspace().session().project().clone();
    let rev = revision(&f.app);
    let lane = *before.control.lanes.keys().next().unwrap();
    f.app.workspace_mut().session_mut().control_with(|c, p| {
        c.bind_write_lane(p, f.ta, lane).unwrap();
        c.set_arm(p, f.ta, WriteArm::Armed).unwrap();
        c.set_record_enabled(true);
        c.record_start(p, rev).unwrap();
    });
    process_with_gain(&mut f, N, |_| 0.75);
    pump(&mut f, 0, &[]);
    process_with_gain(&mut f, N, |_| 0.75);
    pump(&mut f, 1, &[127]);
    drive(&mut f, |_, _| 0.75);
    let pos = beat(PREROLL + device(&f));
    pump(&mut f, 2, &[32, 0]);
    drive(&mut f, |_, _| 0.25);
    pump(&mut f, 252, &[]);
    let session = f.app.workspace_mut().session_mut();
    let tx = session.control().recording().unwrap();
    assert_eq!(tx.segments[&lane], [AutomationPoint { pos, value: 0.0 }]);
    assert_eq!(tx.deliveries[&lane], [(pos, pos)]);
    assert_eq!(session.project(), &before);
    session.control_with(ControlSession::transport_stop);
    session.control_record_commit().unwrap();
    assert_ne!(session.project(), &before);
    assert!(session.undo().unwrap());
    assert_eq!(session.project(), &before);
}

#[test]
fn rt_rolling_current_does_not_add_a_late_arm_to_another_targets_transaction() {
    for mode in [
        AutomationMode::Read,
        AutomationMode::Touch,
        AutomationMode::Latch,
        AutomationMode::Write,
    ] {
        let mut f = rolling_with(mode, |c| {
            let target = stepped_target(c);
            apply(c, ProjectOp::AddAutomationLane { target });
            target
        });
        let rev = revision(&f.app);
        f.app.workspace_mut().session_mut().control_with(|c, p| {
            let lane = *p.control.lanes.keys().next().unwrap();
            c.set_mode(p, f.tb, AutomationMode::Touch).unwrap();
            c.bind_write_lane(p, f.tb, lane).unwrap();
            c.set_arm(p, f.tb, WriteArm::Armed).unwrap();
            c.set_record_enabled(true);
            c.record_start(p, rev).unwrap();
            c.set_arm(p, f.ta, WriteArm::Armed).unwrap();
        });
        advance(&mut f, N);
        process(&mut f, N);
        pump(&mut f, 0, &[0]);
        drive(&mut f, |_, _| 0.5);
        pump(&mut f, 1, &[127]);
        drive(&mut f, |_, _| 1.0);
        pump(&mut f, 251, &[]);
        drive(&mut f, |_, _| {
            if mode == AutomationMode::Touch {
                1.0
            } else {
                0.5
            }
        });
        let tx = f.app.workspace().session().control().recording().unwrap();
        assert_eq!(tx.fixed_targets, [f.tb]);
        assert!(tx.sealed.is_none());
        assert!(tx.segments.is_empty() && tx.deliveries.is_empty());
    }
}

#[test]
fn rt_rolling_current_uses_the_original_96k_stamp_and_actual_tempo_after_the_boundary() {
    let mut f = rolling_with(AutomationMode::Read, |c| {
        apply(
            c,
            ProjectOp::AddTempoEvent {
                tick: 12,
                bpm_milli: 60_000,
            },
        );
        stepped_target(c)
    });
    assert!(f.app.revoke_controller_input(f.a));
    let mut backend = MockBackend::new();
    f.pa = backend.add_port(info("a", DOMAIN));
    let choices = f.app.enumerate_controller_inputs("96k", &backend).unwrap();
    let clock = ClockAnchor {
        stamp_ticks: 3_000_000,
        stamp_base: TimeBase::sample_rate(96_000).unwrap(),
        frame: EngineFrame::new(ClockEpochId::new(4), 256),
        ..anchor(&f.app, DOMAIN)
    };
    f.app
        .attach_controller_input(f.a, &choices[0], clock)
        .unwrap();
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(|c, p| c.install_clock_anchor(p, clock));
    f.app.ui_pump();
    process(&mut f, N);
    for (ms, ticks, raw, numerator, gain) in
        [(1, 3_000_032, 0, 578, 0.5), (2, 3_000_064, 127, 605, 1.0)]
    {
        let mut event = cc(&f.app, DOMAIN, ticks, raw);
        event.stamp.base = clock.stamp_base;
        let stamp = event.stamp;
        f.pa.push(event);
        let pos = BeatPoint::new(numerator, 48_000).unwrap();
        f.app
            .workspace_mut()
            .session_mut()
            .control_with(|c, p| c.transport_advance(p, pos))
            .unwrap();
        f.app.set_ui_now(30_000 + ms);
        f.app.ui_pump();
        drive(&mut f, |_, _| gain);
        if raw == 127 {
            let Some(ControllerDomainStatus::Delivered {
                stamp: original,
                frame,
                beat,
                ..
            }) = f.status(f.a)
            else {
                panic!("missing current receipt");
            };
            assert_eq!(original, stamp);
            assert_eq!(frame.frame(), 288);
            assert_eq!(beat, pos);
        }
    }
}

#[test]
fn rt_rolling_current_new_grant_cannot_inherit_pickup_or_a_queued_value() {
    let mut f = ready(AutomationMode::Read, false);
    pump(&mut f, 1, &[127]);
    assert!(f.app.revoke_controller_input(f.a));
    let mut backend = MockBackend::new();
    f.pa = backend.add_port(info("a", DOMAIN));
    let choices = f.app.enumerate_controller_inputs("new", &backend).unwrap();
    f.app
        .attach_controller_input(f.a, &choices[0], anchor(&f.app, DOMAIN))
        .unwrap();
    drive(&mut f, |_, _| 0.5);
    pump(&mut f, 2, &[0]);
    drive(&mut f, |_, _| 0.5);
    pump(&mut f, 3, &[127]);
    drive(&mut f, |_, _| 0.5);
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    pump(&mut f, 4, &[0]);
    drive(&mut f, |_, _| 0.0);
}

#[test]
fn rt_rolling_current_an_idle_ui_poll_cannot_retimestamp_a_waiting_input() {
    let mut f = ready(AutomationMode::Touch, true);
    pump(&mut f, 1, &[127]);
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Queued { .. })
    ));
    f.app.set_ui_now(30_251);
    f.app.ui_pump();
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Discarded { mapping: f.ma })
    );
    drive(&mut f, |_, _| 0.5);
    let c = f.app.workspace().session().control();
    assert_eq!(c.writer_state(f.ta), WriterState::Idle);
    assert!(c.recording().unwrap().segments.is_empty());
}

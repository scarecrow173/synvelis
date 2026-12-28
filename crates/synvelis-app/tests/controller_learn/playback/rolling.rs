//! A late device stamp identifies a completed master callback. Timely
//! CCs at the following boundary are covered separately in delivery.

use super::*;
use ruviform_media_core::TimeBase;
use synvelis_project::BeatPoint;

const PREROLL: usize = 17;

#[path = "rolling/delivery.rs"]
mod delivery;

fn beat(frame: usize) -> BeatPoint {
    // The fixture is 120 beats/min at 48 kHz.
    BeatPoint::new(i64::try_from(frame).unwrap(), 24_000).unwrap()
}

fn device(f: &DomainFixture) -> usize {
    usize::try_from(f.app.controller_observed_clock().unwrap().0.frame()).unwrap()
}

fn pump_at(f: &mut DomainFixture, graph_end: usize) {
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(|control, project| {
            control.transport_advance(project, beat(graph_end)).unwrap();
        });
    f.app.set_ui_now(20_000 + graph_end as u64);
    f.app.ui_pump();
}

pub(super) fn rolling() -> DomainFixture {
    rolling_with(AutomationMode::Off, stepped_target)
}

fn rolling_with(
    mode: AutomationMode,
    configure: impl FnOnce(&mut ProjectController) -> ParameterTargetId,
) -> DomainFixture {
    let mut f = DomainFixture::with_preroll(mode, Scratch::new(), app(), configure, PREROLL);
    assert_eq!(device(&f), BLOCK);
    let clock = anchor(&f.app, DOMAIN);
    f.app
        .workspace_mut()
        .session_mut()
        .control_with(|control, project| {
            control.install_clock_anchor(project, clock);
            control.transport_play(project);
        });
    pump_at(&mut f, PREROLL + BLOCK);
    f
}

fn process(f: &mut DomainFixture, frames: usize) {
    process_with_gain(f, frames, |_| 0.5);
}

fn process_with_gain(f: &mut DomainFixture, frames: usize, gain: impl Fn(usize) -> f32) {
    process_stereo(f, frames, |frame, _| gain(frame));
}

fn process_stereo(f: &mut DomainFixture, frames: usize, gain: impl Fn(usize, usize) -> f32) {
    let start = device(f);
    let _ = f.control.collect();
    assert_eq!(f.control.rt_status().fault_flags, 0);
    let input = f.control.device_input().unwrap();
    for _ in 0..4 {
        let _ = f.control.pump_prefetch();
    }
    let measured = allocation_counter::measure(|| f.callback.process(frames).unwrap());
    assert_eq!((measured.count_total, measured.count_current), (0, 0));
    assert_eq!(device(f), start + frames);
    let pcm = f.callback.rt().output_reader(input).unwrap();
    for ch in 0..2 {
        for (i, sample) in pcm.data.channel(ch).unwrap()[..frames].iter().enumerate() {
            let frame = PREROLL + start + i;
            let expected = fixture_sample_f32(ch, frame) * gain(frame, ch);
            assert_eq!(
                sample.to_bits(),
                expected.to_bits(),
                "frame {frame} ch {ch}"
            );
        }
    }
    assert_eq!(f.control.non_finite_stats().affected_samples, 0);
}

#[test]
fn rt_rolling_late_fader_and_pan_leave_authored_step_automation_sample_exact() {
    use synvelis_project::{
        AutomationPoint, AutomationRegion, BeatRange, ConflictPolicy, Interpolation,
        strip_channel_target_id,
    };

    let mut f = rolling_with(AutomationMode::Read, |c| {
        let target = ParameterTargetId::new(MASTER_FADER_RAW);
        apply(c, ProjectOp::AddAutomationLane { target });
        let lane = *c.live().control.lanes.keys().next().unwrap();
        apply(
            c,
            ProjectOp::WriteAutomationRegion {
                lane,
                region: AutomationRegion {
                    range: BeatRange::try_new(beat(0), beat(512)).unwrap(),
                    interpolation: Interpolation::Step,
                    points: [
                        (0, 0.5),
                        (286, 0.0),
                        (298, 64.0 / 127.0),
                        (309, 1.0),
                        (330, 0.5),
                    ]
                    .map(|(frame, value)| AutomationPoint {
                        pos: beat(frame),
                        value,
                    })
                    .into(),
                },
                policy: ConflictPolicy::Replace,
            },
        );
        let strip_id = c.live().routing.buses[&c.live().routing.master].strip;
        apply(c, ProjectOp::SetStripPan { strip_id, pan: 0.5 });
        strip_channel_target_id(c.live(), strip_id, ParameterRole::Pan).unwrap()
    });
    let project = f.app.workspace().session().project().clone();
    let rev = revision(&f.app);
    for (raw, position) in [(127, 286), (0, 309), (64, 352)] {
        let tick = u64::try_from(position - PREROLL).unwrap();
        f.pa.push(cc(&f.app, DOMAIN, tick, raw));
        f.pb.push(cc(&f.app, OTHER, tick, 127 - raw));
        let end = PREROLL + device(&f) + 32;
        process_with_gain(&mut f, 32, |frame| {
            let fader = match frame {
                286..298 => 0.0,
                298..309 => 64.0 / 127.0,
                309..330 => 1.0,
                _ => 0.5,
            };
            fader * std::f32::consts::FRAC_1_SQRT_2
        });
        pump_at(&mut f, end);
        for (slot, mapping) in [(f.a, f.ma), (f.b, f.mb)] {
            let Some(ControllerDomainStatus::Blocked(ControllerDomainBlock::RollingLate(pos))) =
                f.status(slot)
            else {
                panic!("expected blocked CC for {slot:?}");
            };
            assert_eq!(pos.mapping, mapping);
            assert_eq!(pos.beat, beat(position));
        }
    }
    assert_eq!(f.callback.rt().strip_control_faults(), 0);
    assert_eq!(f.callback.rt().strip_control_unqualified_frames(), 0);
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.app.workspace().session().project(), &project);
}

pub(super) fn advance(f: &mut DomainFixture, frames: usize) {
    let end = PREROLL + device(f) + frames;
    process(f, frames);
    pump_at(f, end);
}

fn unproven(f: &DomainFixture) {
    let read = f.app.controller_last_read(f.a).unwrap();
    assert_eq!((read.drained, read.not_routed, read.future_held), (1, 1, 0));
    assert_eq!(
        f.status(f.a),
        Some(ControllerDomainStatus::Blocked(
            ControllerDomainBlock::RollingClockUnproven
        ))
    );
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
}

#[test]
fn rt_rolling_carried_cc_has_an_exact_late_position_and_never_changes_pcm() {
    let mut f = rolling();
    let before = f.app.workspace().session().project().clone();
    let revision_before = revision(&f.app);
    let generation = f.control.rt_status().active_generation;
    advance(&mut f, 19);
    for (value, offset, frames) in [(0, 0, 32), (64, 3, 7), (127, 30, 31)] {
        let start = device(&f);
        let event = cc(&f.app, DOMAIN, (start + offset) as u64, value);
        let stamp = event.stamp;
        f.pa.push(event);
        advance(&mut f, frames);
        let status = f.status(f.a);
        let Some(ControllerDomainStatus::Blocked(ControllerDomainBlock::RollingLate(pos))) = status
        else {
            panic!("missing completed window: {status:?}");
        };
        assert_eq!(pos.mapping, f.ma);
        assert_eq!(pos.runtime, RuntimeInstanceId(4));
        assert_eq!(pos.revision, revision_before);
        assert_eq!(pos.tempo_revision, before.tempo_map.revision);
        assert_eq!(
            pos.transport_generation,
            f.app
                .workspace()
                .session()
                .control()
                .transport_generation()
                .unwrap()
        );
        assert_eq!(pos.stamp, stamp);
        assert_eq!(pos.value, value);
        let frame = |v: usize| EngineFrame::new(ClockEpochId::new(4), v as u64);
        assert_eq!(pos.frame, frame(start + offset));
        assert_eq!(pos.device, frame(start)..frame(start + frames));
        assert_eq!(pos.node.generation, generation);
        assert_eq!(pos.graph_epoch, 0);
        assert_eq!(
            pos.pass,
            f.app.workspace().session().control().playback().pass
        );
        assert_eq!(pos.node.call_start_frame, start as u64);
        assert_eq!(pos.node.call_frames as usize, frames);
        assert_eq!(
            pos.graph.start.value(),
            i64::try_from(PREROLL + start).unwrap()
        );
        assert_eq!(
            pos.graph.end.value(),
            i64::try_from(PREROLL + start + frames).unwrap()
        );
        assert_eq!(
            pos.position.value(),
            i64::try_from(PREROLL + start + offset).unwrap()
        );
        assert_eq!(pos.position.base(), stamp.base);
        assert_eq!(pos.beat, beat(PREROLL + start + offset));
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    }
    advance(&mut f, 32);
    assert_eq!(revision(&f.app), revision_before);
    assert_eq!(f.app.workspace().session().project(), &before);
}

#[test]
fn rt_rolling_preserves_the_source_clock_across_a_project_tempo_change() {
    let mut f = DomainFixture::with_preroll(
        AutomationMode::Read,
        Scratch::new(),
        app(),
        |c| {
            // At PPQN 960, tick 12 is frame 300. Subsequent beats last 48,000 frames.
            apply(
                c,
                ProjectOp::AddTempoEvent {
                    tick: 12,
                    bpm_milli: 60_000,
                },
            );
            stepped_target(c)
        },
        PREROLL,
    );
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
    f.app.workspace_mut().session_mut().control_with(|c, p| {
        c.install_clock_anchor(p, clock);
        c.transport_play(p);
    });
    pump_at(&mut f, PREROLL + BLOCK);
    let mut event = cc(&f.app, DOMAIN, 3_000_084, 64);
    event.stamp.base = clock.stamp_base;
    let stamp = event.stamp;
    f.pa.push(event);
    process(&mut f, 48);
    f.app.workspace_mut().session_mut().control_with(|c, p| {
        c.transport_advance(p, BeatPoint::new(621, 48_000).unwrap())
            .unwrap();
    });
    f.app.set_ui_now(100_000);
    f.app.ui_pump();
    let Some(ControllerDomainStatus::Blocked(ControllerDomainBlock::RollingLate(pos))) =
        f.status(f.a)
    else {
        panic!("the stamped window must cross tick 12");
    };
    assert_eq!(pos.stamp, stamp);
    assert_eq!(pos.frame.frame(), 298);
    assert_eq!(pos.position.value(), 315);
    assert_eq!(pos.position.base(), TimeBase::sample_rate(48_000).unwrap());
    assert_eq!(pos.beat, BeatPoint::new(615, 48_000).unwrap());
    assert_eq!(pos.tempo_revision, 1);
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
}

#[test]
fn rt_rolling_does_not_reuse_a_previous_span_or_the_end_boundary() {
    let mut f = rolling();
    advance(&mut f, 19);
    f.pa.push(cc(&f.app, DOMAIN, device(&f) as u64 - 1, 127));
    advance(&mut f, 32);
    unproven(&f);
    f.pa.push(cc(&f.app, DOMAIN, device(&f) as u64 + 11, 0));
    advance(&mut f, 11);
    unproven(&f);
    f.enqueue_cc(Some(127), None);
    advance(&mut f, 16);
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Blocked(
            ControllerDomainBlock::RollingLate(_)
        ))
    ));
}

#[test]
fn rt_rolling_rejects_skips_failures_and_a_matching_device_only_playhead() {
    let mut f = rolling();
    process(&mut f, 16);
    f.enqueue_cc(Some(127), None);
    advance(&mut f, 13);
    unproven(&f);
    assert!(f.callback.process(BLOCK + 1).is_err());
    f.enqueue_cc(Some(0), None);
    advance(&mut f, 19);
    unproven(&f);
    f.callback.process(0).unwrap();
    f.enqueue_cc(Some(64), None);
    advance(&mut f, 7);
    unproven(&f);
    f.enqueue_cc(Some(127), None);
    process(&mut f, 32);
    let wrong_end = device(&f);
    pump_at(&mut f, wrong_end);
    unproven(&f);
    f.enqueue_cc(Some(0), None);
    advance(&mut f, 11);
    unproven(&f);
    f.enqueue_cc(Some(127), Some(95));
    advance(&mut f, 16);
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Blocked(
            ControllerDomainBlock::RollingLate(_)
        ))
    ));
    assert_eq!(
        f.status(f.b),
        Some(ControllerDomainStatus::Blocked(
            ControllerDomainBlock::RollingClockUnproven
        ))
    );
}

#[test]
fn rt_rolling_seek_loop_epoch_and_target_changes_between_pumps_break_ownership() {
    for change in ["seek", "loop", "epoch", "mode"] {
        let mut f = rolling();
        let rev = revision(&f.app);
        let clock = anchor(&f.app, DOMAIN);
        let pos = beat(PREROLL + device(&f));
        f.enqueue_cc(Some(127), None);
        f.app.workspace_mut().session_mut().control_with(|c, p| {
            match change {
                "seek" => c.transport_seek(p, pos),
                "loop" => {
                    let end = beat(PREROLL + BLOCK + 1);
                    c.set_loop(p, Some((pos, end))).unwrap();
                    assert!(c.transport_advance(p, end).unwrap().wrapped);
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
                "mode" => {
                    c.set_mode(p, f.ta, AutomationMode::Read).unwrap();
                    c.set_mode(p, f.ta, AutomationMode::Off).unwrap();
                }
                _ => unreachable!(),
            }
            assert_eq!(c.playback().position, pos);
        });
        advance(&mut f, 32);
        unproven(&f);
        f.enqueue_cc(Some(0), None);
        advance(&mut f, 32);
        assert!(
            matches!(
                f.status(f.a),
                Some(ControllerDomainStatus::Blocked(
                    ControllerDomainBlock::RollingLate(_)
                ))
            ),
            "{change}"
        );
        assert_eq!(revision(&f.app), rev);
        assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    }
}

fn hold_one(f: &mut DomainFixture) {
    f.pa.push(cc(&f.app, DOMAIN, device(f) as u64 + 33, 127));
    advance(f, 32);
    let read = f.app.controller_last_read(f.a).unwrap();
    assert_eq!((read.future_held, read.not_routed), (1, 0));
    assert!(f.status(f.a).is_none());
}

#[test]
fn rt_rolling_last_good_graph_cannot_supply_the_next_project_revision() {
    let mut f = rolling();
    let active = f.control.rt_status().active_generation;
    let original = revision(&f.app);
    // Bypass the EnginePort so the actual callback keeps the old plan.
    apply(
        f.app.workspace_mut().session_mut().controller_mut(),
        ProjectOp::SetProjectName {
            name: "unpublished revision".into(),
        },
    );
    let edited = revision(&f.app);
    assert_ne!(edited, original);
    for value in [0, 127] {
        f.enqueue_cc(Some(value), None);
        advance(&mut f, 32);
        assert_eq!(f.control.rt_status().active_generation, active);
        assert_eq!(revision(&f.app), edited);
        unproven(&f);
    }
}

#[test]
fn rt_rolling_activation_never_rebinds_old_input_to_a_new_node_origin() {
    let mut f = rolling();
    let old = f.control.rt_status().active_generation;
    let rev = revision(&f.app);
    hold_one(&mut f);
    publish_current(&f.app, f.control.clone());
    assert_eq!(f.control.rt_status().active_generation, old);
    let next = f.control.control_generation().unwrap();
    assert_ne!(old, next);
    f.enqueue_cc(Some(0), None);
    advance(&mut f, 11);
    assert_eq!(f.control.rt_status().active_generation, next);
    assert_eq!(f.app.controller_last_read(f.a).unwrap().future_retired, 1);
    unproven(&f);
    let start = device(&f);
    f.enqueue_cc(Some(127), None);
    advance(&mut f, 31);
    let Some(ControllerDomainStatus::Blocked(ControllerDomainBlock::RollingLate(pos))) =
        f.status(f.a)
    else {
        panic!("new generation did not establish its own window");
    };
    assert_eq!(pos.node.generation, next);
    assert_eq!(pos.node.call_start_frame, 11);
    assert_eq!(pos.device.start.frame(), start as u64);
    assert_eq!(
        pos.position.value(),
        i64::try_from(PREROLL + start + 1).unwrap()
    );
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
}

#[test]
fn rt_rolling_revoke_and_rearm_cannot_inherit_the_previous_grant_or_sample() {
    let mut f = rolling();
    hold_one(&mut f);
    assert!(f.app.revoke_controller_input(f.a));
    assert!(f.pa.is_closed());
    let mut backend = MockBackend::new();
    f.pa = backend.add_port(info("a", DOMAIN));
    let choices = f
        .app
        .enumerate_controller_inputs("replacement", &backend)
        .unwrap();
    f.app
        .attach_controller_input(f.a, &choices[0], anchor(&f.app, DOMAIN))
        .unwrap();
    f.enqueue_cc(Some(0), None);
    advance(&mut f, 11);
    let read = f.app.controller_last_read(f.a).unwrap();
    assert_eq!((read.drained, read.not_routed, read.future_held), (1, 1, 0));
    unproven(&f);
    f.enqueue_cc(Some(127), None);
    advance(&mut f, 31);
    assert!(matches!(
        f.status(f.a),
        Some(ControllerDomainStatus::Blocked(
            ControllerDomainBlock::RollingLate(_)
        ))
    ));
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
}

#[test]
fn rt_rolling_queue_full_discards_the_entire_read_and_the_held_grant() {
    let mut f = rolling();
    let rev = revision(&f.app);
    hold_one(&mut f);
    let ticks = device(&f) as u64 + 2;
    f.pa.push_batch((0..256).map(|_| cc(&f.app, DOMAIN, ticks, 0)));
    advance(&mut f, 32);
    assert_eq!(
        f.app.controller_slot_status(f.a),
        ControllerSlotStatus::Blocked(ControllerInputFault::FutureQueueFull {
            pending: 1,
            read: 256
        })
    );
    assert!(f.pa.is_closed() && f.pb.is_open());
    assert!(f.status(f.a).is_none());
    advance(&mut f, 32);
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
}

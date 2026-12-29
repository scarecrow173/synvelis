use super::*;

#[test]
fn public_block_handoff_stages_and_processes_the_carried_cc_once() {
    let mut rig = Rig::new(ValueKind::Continuous);
    rig.pickup();
    let (head, _) = rig.app.controller_observed_clock().unwrap();
    rig.position();
    rig.wait_for_runner();
    rig.cc(head.frame(), 127);
    rig.app
        .process_controller_block(&mut rig.callback, BLOCK)
        .unwrap();
    assert_eq!(rig.frame(), head.frame() + BLOCK as u64);
    rig.assert_staged(head, 1.0);
    rig.check_pcm(head.frame(), 1.0);
    // Observe the staged input through the two-block L1 delay without
    // using the following tick's parameter ledger as a value oracle.
    rig.drive(&[], 1.0);
    let view = crate::main_screen_spec(&rig.app.main_screen_cell().borrow());
    assert!(
        serde_json::to_string(&view)
            .unwrap()
            .contains(&format!("Plugin CC staged for node frame {}", head.frame()))
    );
    rig.block(&[], 1.0);
}

#[test]
fn a_future_cc_cannot_acquire_a_later_node_window() {
    let mut rig = Rig::new(ValueKind::Continuous);
    rig.pickup();
    rig.cc(rig.frame() + BLOCK as u64, 127);
    rig.block(&[], 0.5);
    let read = rig.app.controller_last_read(rig.source).unwrap();
    assert_eq!(
        (read.drained, read.future_held, read.future_retired),
        (1, 0, 1)
    );
    for _ in 0..3 {
        rig.block(&[], 0.5);
        assert!(!matches!(
            rig.status(),
            Some(SampleOutcome::PluginStaged(_))
        ));
    }
    rig.staged(&[127], 1.0);
    rig.block(&[], 1.0);
    rig.block(&[], 1.0);
}

#[test]
fn continuous_cc_and_authored_steps_share_one_plan_and_exact_pcm() {
    let mut rig = Rig::new(ValueKind::Continuous);
    rig.pickup();
    rig.staged(&[127], 1.0);
    rig.staged(&[0, 96, 64], 64.0 / 127.0);
    rig.staged(&[0], 0.0);
    rig.ms += 248;
    rig.block(&[], 0.0);
    rig.block(&[], 0.5);
    assert!(matches!(
        rig.status(),
        Some(SampleOutcome::Ended {
            end: GestureEnd::Returned,
            ..
        })
    ));
    rig.block(&[], 0.5);
    rig.block(&[], 0.5);
}

#[test]
fn discrete_cc_uses_five_legal_values_in_the_real_plugin() {
    let mut rig = Rig::new(ValueKind::Stepped { steps: 5 });
    rig.pickup();
    for (raw, value) in [(127, 1.0), (97, 0.75), (64, 0.5), (34, 0.25), (0, 0.0)] {
        rig.staged(&[raw], value);
    }
    rig.block(&[], 0.0);
    rig.block(&[], 0.0);
}

#[test]
fn revoke_rejects_a_read_at_the_head_and_drops_the_held_reference() {
    let mut rig = Rig::new(ValueKind::Continuous);
    rig.pickup();
    rig.staged(&[127], 1.0);
    rig.queue(0);
    assert!(rig.app.revoke_controller_input(rig.source));
    assert!(
        rig.app
            .workspace()
            .session()
            .control()
            .manual_reference(rig.target)
            .is_none()
    );
    rig.rearm();
    for _ in 0..3 {
        rig.block(&[], 0.5);
    }
    assert_eq!(rig.status(), None);
    rig.pickup();
    rig.staged(&[127], 1.0);
    rig.block(&[], 1.0);
    rig.block(&[], 1.0);
}

#[test]
fn late_plugin_input_and_skippable_callbacks_never_install_a_manual_reference() {
    let mut rig = Rig::new(ValueKind::Continuous);
    rig.pickup();
    let past = rig.frame() - 1;
    rig.cc(past, 127);
    rig.block(&[], 0.5);
    let Some(SampleOutcome::Blocked(PlaybackBlock::RollingLate(measured))) = rig.status() else {
        panic!("expected a measured late stamp, got {:?}", rig.status());
    };
    assert_eq!(measured.stamp.ticks, past);
    assert_eq!(measured.frame.frame(), past);
    assert_eq!(measured.beat, beat(past));
    assert_eq!(
        measured.position,
        MediaTime::new(i64::try_from(past).unwrap(), l1::frame_base())
    );
    rig.queue(127);
    let records = rig.control.control_scheduled_install_records(rig.processor);
    rig.app.with_controller_callback(&mut rig.callback, |_| {});
    assert!(matches!(
        rig.status(),
        Some(SampleOutcome::Discarded { .. })
    ));
    assert_eq!(
        rig.control.control_scheduled_install_records(rig.processor),
        records
    );
    for _ in 0..4 {
        rig.block(&[], 0.5);
    }
}

#[test]
fn latch_burst_records_one_point_and_revoke_leaves_only_authored_automation() {
    use synvelis_workspace::WriteArm;
    let mut rig = Rig::new(ValueKind::Continuous);
    let session = rig.app.workspace_mut().session_mut();
    let revision = session.revision();
    session.control_with(|control, project| {
        control
            .set_mode(project, rig.target, AutomationMode::Latch)
            .unwrap();
        let lane = project
            .control
            .lanes
            .values()
            .find(|l| l.target == rig.target)
            .unwrap()
            .id;
        control.bind_write_lane(project, rig.target, lane).unwrap();
        control
            .set_arm(project, rig.target, WriteArm::Armed)
            .unwrap();
        control.set_record_enabled(true);
        control.record_start(project, revision).unwrap();
        let mut limits = control.record_budgets();
        limits.max_points = 1;
        control.set_record_budgets(limits);
    });
    rig.block(&[], 0.5);
    rig.pickup();
    let at = beat(rig.frame());
    rig.staged(&[64, 77, 127], 1.0);
    rig.ms += 249;
    rig.block(&[], 1.0);
    let recording = rig.app.workspace().session().control().recording().unwrap();
    let points = &recording.segments[&recording.fixed_lanes[&rig.target]];
    assert_eq!(
        points.as_slice(),
        &[AutomationPoint {
            pos: at,
            value: 1.0
        }]
    );
    assert!(rig.app.revoke_controller_input(rig.source));
    for _ in 0..4 {
        rig.block(&[], 0.5);
    }
}

#[test]
fn graph_reactivation_resets_only_the_node_origin_and_requires_fresh_input() {
    let mut rig = Rig::new(ValueKind::Continuous);
    rig.pickup();
    rig.staged(&[127], 1.0);
    rig.queue(0);
    let old = rig.control.rt_status().active_generation;
    let new = publish(&rig.app, &mut rig.control);
    assert_ne!(old, new);
    assert_eq!(rig.control.rt_status().active_generation, old);
    rig.node_origin = rig.frame();
    rig.expected.clear();
    let cycles = rig.process_at_head(0.5);
    assert!(cycles.iter().all(|c| c.observations.is_empty()));
    assert_eq!(rig.control.rt_status().active_generation, new);
    assert_eq!(
        rig.control
            .control_scheduled_install_records(rig.processor)
            .as_deref(),
        Some([].as_slice())
    );
    assert!(
        rig.app
            .workspace()
            .session()
            .control()
            .manual_reference(rig.target)
            .is_none()
    );
    rig.seek_and_play();
    for _ in 0..3 {
        rig.block(&[], 0.5);
    }
    rig.pickup();
    rig.staged(&[127], 1.0);
    rig.block(&[], 1.0);
    rig.block(&[], 1.0);
}

#[test]
fn rescan_and_same_param_rebind_do_not_transfer_the_old_mapping() {
    let mut rig = Rig::with_rebind(ValueKind::Continuous, true);
    let replacement = rig.replacement.unwrap();
    rig.pickup();
    rig.staged(&[127], 1.0);
    let old = rig
        .control
        .with_control_dispatch(|d| d.binding(rig.target))
        .flatten()
        .unwrap();
    assert!(
        rig.control
            .with_control_dispatch(|d| d.binding(replacement))
            .flatten()
            .is_none()
    );
    rig.queue(64);
    rig.restore_layout(2, &[0, 2]);
    assert!(
        rig.control
            .with_control_dispatch(|d| d.binding(rig.target))
            .flatten()
            .is_none()
    );
    // RFDP preserves the still-present gain parameter. Its original host
    // token has retired, so the later authored step must not reach it.
    assert!(
        rig.control
            .with_control_dispatch(|d| d.binding(rig.sibling))
            .flatten()
            .is_none()
    );
    rig.retained_gain = Some(0.75);
    for _ in 0..4 {
        let cycles = rig.drive(&[], 0.0);
        assert_eq!(l1::find_dispatched(&cycles, rig.target, 1.0).0, 1024);
        assert!(
            rig.app
                .workspace()
                .session()
                .control()
                .manual_reference(rig.target)
                .is_none()
        );
    }
    rig.restore_layout(3, &[0, 1, 2]);
    let new = rig
        .control
        .with_control_dispatch(|d| d.binding(replacement))
        .flatten()
        .unwrap();
    assert_eq!(new.instance_id, old.instance_id);
    assert_eq!(new.graph_generation, old.graph_generation);
    assert_eq!(new.plugin_param, old.plugin_param);
    assert_ne!(new.synvelis_target, old.synvelis_target);
    for raw in [vec![], vec![0], vec![127], vec![], vec![]] {
        let start = rig.frame();
        let cycles = rig.drive(&raw, 0.125);
        assert_eq!(l1::find_dispatched(&cycles, replacement, 0.125).0, start);
        assert_eq!(l1::find_dispatched(&cycles, rig.target, 1.0).0, 1024);
        assert!(!matches!(
            rig.status(),
            Some(SampleOutcome::PluginStaged(_))
        ));
    }
}

#[test]
fn divergent_node_position_refuses_an_exact_device_edge() {
    let mut rig = Rig::new(ValueKind::Continuous);
    for _ in 0..6 {
        rig.block(&[], 0.5);
    }
    rig.pickup();
    let start = rig.frame();
    let before = rig.control.control_scheduled_install_records(rig.processor);
    rig.position();
    rig.wait_for_runner();
    rig.app.drain_control_param_notices();
    rig.app.pump_controller_inputs();
    let boundary = rig.app.controller_input.rolling.active().unwrap();
    // Correct media frame and real pin, but the beat is one frame ahead.
    assert!(matches!(
        boundary.stage_plugin(
            rig.app.workspace().session(),
            &rig.control,
            beat(start + 1),
            BLOCK,
            &[],
        ),
        Some(Err(CurrentControlError::WrongWindow))
    ));
    assert_eq!(
        rig.control.control_scheduled_install_records(rig.processor),
        before
    );
    rig.control
        .control_apply_transport(
            rig.app.workspace().session().project(),
            rig.processor,
            &[TransportApplicationCommand::Seek(beat(
                start - BLOCK as u64,
            ))],
            None,
        )
        .unwrap();
    for raw in [vec![127], vec![0], vec![127], vec![], vec![]] {
        let head = rig.frame();
        let cycles = rig.drive(&raw, 0.5);
        let node = rig
            .control
            .with_control_dispatch(|d| d.last_observed_span(rig.processor).copied())
            .flatten()
            .unwrap();
        assert_eq!(node.start.frame(), head);
        assert_eq!(
            node.ctx.position_ticks,
            i64::try_from(head - BLOCK as u64).unwrap()
        );
        assert!(
            rig.app
                .controller_input
                .rolling
                .active()
                .unwrap()
                .plugin
                .is_none()
        );
        assert!(
            rig.app
                .workspace()
                .session()
                .control()
                .manual_reference(rig.target)
                .is_none()
        );
        assert_eq!(
            rig.control.control_scheduled_install_records(rig.processor),
            before
        );
        assert!(!matches!(
            rig.status(),
            Some(SampleOutcome::PluginStaged(_))
        ));
        assert!(
            cycles
                .iter()
                .flat_map(|c| &c.observations)
                .all(|(t, obs)| *t != rig.target
                    || obs.value.map(ruviform_plugin_core::ParamValue::get) == Some(0.5))
        );
    }
}

#[test]
fn accepted_group_that_misses_its_absolute_head_is_never_reported_as_delivered() {
    let mut rig = Rig::new(ValueKind::Continuous);
    rig.block(&[], 0.5);
    rig.pickup();
    // One full callback-head drain precedes the manual install, with
    // enough capacity remaining for a successful atomic enqueue.
    let queued = rig
        .control
        .with_control_dispatch(|d| d.fill_controller_queue_for_test(rig.processor, 32))
        .flatten()
        .unwrap();
    assert_eq!(queued, 32);
    let start = rig.frame();
    let pending = rig.drive(&[127], 0.5);
    let Some(SampleOutcome::PluginStaged(receipt)) = rig.status() else {
        panic!("the SDK did not accept the install");
    };
    assert_eq!(
        l1::find_dispatched(&pending, rig.target, 0.5).0,
        start - BLOCK as u64
    );
    assert!(rig.app.revoke_controller_input(rig.source));
    let recovered = rig.drive(&[], 0.5);
    assert!(matches!(recovered[0].scheduled_control.as_slice(),
        [synvelis_player::dispatch::ScheduledControlObservation::Rejected {
            correlation, kind: ruviform_audio_plugin_bridge::ScheduledControlRejectionKind::ApplyInPast { .. }, ..
        }] if *correlation == receipt.install.correlation));
    let records = rig
        .control
        .control_scheduled_install_records(rig.processor)
        .unwrap();
    let rejected = records
        .iter()
        .find(|r| r.correlation == receipt.install.correlation)
        .unwrap();
    assert_eq!(rejected.lifecycle, PlanInstallLifecycle::Rejected);
    assert_eq!(rejected.applied_frame, None);
    for _ in 0..3 {
        rig.block(&[], 0.5);
    }
}

#[test]
fn full_node_queue_refuses_the_group_without_replaying_the_cc() {
    let mut rig = Rig::new(ValueKind::Continuous);
    rig.block(&[], 0.5);
    rig.pickup();
    let records = rig.control.control_scheduled_install_records(rig.processor);
    let prior = rig.frame() - BLOCK as u64;
    let queued = rig
        .control
        .with_control_dispatch(|d| d.fill_controller_queue_for_test(rig.processor, 128))
        .flatten()
        .unwrap();
    assert!(queued > 0);
    let cycles = rig.drive(&[127], 0.5);
    assert_eq!(
        rig.status(),
        Some(SampleOutcome::Blocked(PlaybackBlock::PluginQueueFull))
    );
    assert_eq!(
        rig.control.control_scheduled_install_records(rig.processor),
        records
    );
    // The ledger retains the latest observation per target. Both must
    // still describe the previous call, with no dispatch at the refused head.
    assert_eq!(cycles.len(), 1);
    assert_eq!(cycles[0].observations.len(), 2);
    for (target, value) in [(rig.target, 0.5), (rig.sibling, authored(prior))] {
        assert_eq!(
            l1::find_dispatched(&cycles, target, value),
            (prior, 0, i64::try_from(prior).unwrap())
        );
    }
    assert!(
        rig.app
            .workspace()
            .session()
            .control()
            .manual_reference(rig.target)
            .is_none()
    );
    let drained = rig.drive(&[], 0.5);
    assert_eq!(l1::find_dispatched(&drained, rig.target, 0.5).0, prior);
    let records = rig
        .control
        .control_scheduled_install_records(rig.processor)
        .unwrap();
    let pending = records.last().unwrap();
    assert_eq!(pending.lifecycle, PlanInstallLifecycle::Queued);
    assert_eq!(pending.applied_frame, None);
    let recovered = rig.drive(&[], 0.5);
    assert!(matches!(recovered[0].scheduled_control.as_slice(),
        [synvelis_player::dispatch::ScheduledControlObservation::Rejected {
            correlation, kind: ruviform_audio_plugin_bridge::ScheduledControlRejectionKind::ApplyInPast { .. }, ..
        }] if *correlation == pending.correlation));
    for _ in 0..2 {
        rig.block(&[], 0.5);
    }
    rig.pickup();
    rig.staged(&[127], 1.0);
    rig.block(&[], 1.0);
    rig.block(&[], 1.0);
}

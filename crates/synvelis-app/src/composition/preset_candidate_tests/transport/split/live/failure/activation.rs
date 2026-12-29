//! Exercise the first master block and the child's first reply independently.
use super::*;
use crate::composition::preset_candidate_tests::transport::gates::with_state_gate;
use std::fs;

fn assert_undo_pending(app: &mut SynvelisApp) {
    let lease = app.workspace().session().controller().revision_lease();
    let error = app.op_project_undo().unwrap_err();
    assert!(error.message.contains("ActivationPending"), "{error:?}");
    assert!(lease.is_live());
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with process gate"]
fn rt_live_first_render_is_required_even_after_the_master_switches() {
    with_state_gate("first-render", "restore", |dir| {
        let armed = dir.join("process-armed");
        fs::write(&armed, b"").unwrap();
        let mut r = Replacement::publish(PresetLayout::Distributed);
        fs::remove_file(&armed).unwrap();
        let read = || r.host.borrow().audio_counters(r.handle).unwrap();
        assert_eq!(read().completed_blocks, 0);
        assert_silent(&measure(&mut r.split, 1));
        wait_for(|| armed.is_file());
        assert_eq!((read().submitted_blocks, read().completed_blocks), (1, 0));
        assert_eq!(
            r.host.borrow().lifecycle_state(r.handle),
            Some(LifecycleState::Processing)
        );
        let control = &r.split.control;
        let pending = control.poll_activation().unwrap();
        assert_eq!(pending.state, r.published.graph.state);
        assert_eq!(
            pending.observed_active_generation,
            Some(r.next.graph_generation)
        );
        assert_eq!(pending.frames_observed, PRESET_BLOCK as u64);
        assert_eq!(pending.last_good_generation, Some(r.old.graph_generation));
        assert_eq!(r.host.borrow().lifecycle_state(r.old_handle), None);
        assert_eq!(control.poll_activation(), Some(pending.clone()));
        assert_undo_pending(&mut r.f.app);
        assert_eq!(read().completed_blocks, 0);
        fs::write(dir.join("process-go"), b"").unwrap();
        wait_for(|| read().completed_blocks == 1);
        assert_eq!(read().child_rejected_completions, 0);
        assert_undo_pending(&mut r.f.app);
        let active = control.poll_activation().unwrap();
        assert!(
            matches!(active.state, RoutingActivationState::Active { generation, .. }
            if generation == r.next.graph_generation)
        );
        assert_eq!(active.last_good_generation, Some(r.next.graph_generation));
        assert_eq!(active.frames_observed, PRESET_BLOCK as u64);
        assert_preset_pcm(
            &measure(&mut r.split, BLOCKS - 1),
            PRESET_SPAN - PRESET_BLOCK,
            PRESET_SPAN,
            PRESET_SPAN + PRESET_BLOCK,
            0.25,
        );
        assert_eq!(r.f.app.op_project_undo().unwrap()["undone"], true);
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with process gate"]
fn rt_live_exit_before_mirror_convergence_cannot_confirm_the_replacement() {
    with_state_gate("early-exit", "restore", |dir| {
        let armed = dir.join("process-armed");
        fs::write(&armed, b"").unwrap();
        let mut r = Replacement::publish(PresetLayout::Distributed);
        fs::remove_file(&armed).unwrap();
        assert_eq!(r.fast_control(), FastControlOutcome::Queued { depth: 1 });
        r.split
            .control
            .with_control_dispatch(|d| d.hold_preset_lifecycle_for_test(true))
            .unwrap();
        assert_eq!(
            r.host.borrow().runner_sharing(r.handle),
            Ok(RunnerSharing::Dedicated)
        );
        r.host.borrow_mut().kill_child(r.handle).unwrap();
        // No wait for Failed. Replay the pre-exit lifecycle read through
        // the first poll even when the driver has already observed EOF.
        assert_silent(&measure(&mut r.split, 1));
        let control = &r.split.control;
        let pending = control.poll_activation().unwrap();
        assert_eq!(
            r.host
                .borrow()
                .audio_counters(r.handle)
                .unwrap()
                .completed_blocks,
            0
        );
        assert_eq!(pending.state, r.published.graph.state);
        assert_eq!(pending.last_good_generation, Some(r.old.graph_generation));
        assert_eq!(
            pending.observed_active_generation,
            Some(r.next.graph_generation)
        );
        assert_eq!(pending.frames_observed, PRESET_BLOCK as u64);
        assert_eq!(r.host.borrow().lifecycle_state(r.old_handle), None);
        assert_undo_pending(&mut r.f.app);
        // The callback now names the replacement, but that alone must
        // not let a second write skip the queue and reach its binding.
        let mut second = r.write.clone();
        second.position = ruviform_media_core::MediaTime::new(17, second.position.base());
        second.value = 0.625;
        assert_eq!(
            control.control_fast_control(r.f.app.workspace().session().project(), second.clone()),
            Some(FastControlOutcome::Queued { depth: 2 })
        );
        let tick = r.tick();
        assert!(tick.gated);
        assert_eq!(
            (
                tick.nodes_dispatched,
                tick.queue_delivered,
                tick.queue_dropped
            ),
            (0, 0, 0)
        );
        assert_eq!(control.with_control_dispatch(|d| d.queue_depth()), Some(2));
        assert_eq!(control.poll_activation(), Some(pending));
        wait_for(|| r.host.borrow().lifecycle_state(r.handle) == Some(LifecycleState::Failed));
        control
            .with_control_dispatch(|d| d.hold_preset_lifecycle_for_test(false))
            .unwrap();
        let _ = control.poll_activation();
        assert_exit(&r.host, r.handle);
        r.assert_failed(
            r.next.graph_generation,
            r.old.graph_generation,
            PRESET_BLOCK,
        );
        r.assert_revoked(&r.tick(), &[&r.write, &second]);
        r.assert_revoked(&r.tick(), &[]);
        r.assert_committed();
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_busy_owner_gates_ordinary_undo_and_preset_redo_after_activation() {
    let (mut f, mut split) = playing(PresetLayout::Single);
    let _ = split.control.poll_activation();
    assert_eq!(f.app.op_project_undo().unwrap()["undone"], true);
    let generation = split
        .control
        .receipt()
        .unwrap()
        .published_generation
        .unwrap();
    let handle = split.control.plugin_state_handles(generation)[0].handle;
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    assert_preset_pcm(
        &measure(&mut split, BLOCKS),
        PRESET_SPAN,
        PRESET_SPAN,
        PRESET_SPAN,
        1.0,
    );
    settle_before_readback(&host.borrow(), handle);
    let active = split.control.poll_activation().unwrap();
    assert!(
        matches!(active.state, RoutingActivationState::Active { generation: g, .. } if g == generation)
    );
    let controller = f.app.workspace().session().controller();
    assert!(
        !controller
            .preset_history_pending(synvelis_project::controller::PresetHistoryDirection::Undo)
    );
    assert!(
        controller
            .preset_history_pending(synvelis_project::controller::PresetHistoryDirection::Redo)
    );
    let lease = controller.revision_lease();
    let history: Vec<_> = controller.history_states().cloned().collect();
    {
        let _busy = host.borrow_mut();
        assert_undo_pending(&mut f.app);
        let error = f.app.op_project_redo().unwrap_err();
        assert!(error.message.contains("ActivationPending"), "{error:?}");
    }
    assert!(lease.is_live());
    assert!(
        f.app
            .workspace()
            .session()
            .controller()
            .history_states()
            .eq(&history)
    );
    assert_eq!(split.control.poll_activation(), Some(active));
    assert_eq!(f.app.op_project_redo().unwrap()["redone"], true);
}

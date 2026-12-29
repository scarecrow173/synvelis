//! A completed master block can be the SDK's silence for a failed child.
use super::*;
use crate::vstpreset::Vst3PresetApplyReceipt;
use ruviform_plugin_core::{ParamEvent, ParamValue, ParamWriteMeans, TimedParamEvent};
use ruviform_plugin_host::RunnerSharing;
use synvelis_player::{BindingError, FastControlBlockKind, FastControlOutcome, FastControlWrite};
use synvelis_project::RoutingFault;

const BLOCKS: usize = PRESET_SPAN / PRESET_BLOCK;

#[path = "failure/activation.rs"]
mod activation;
#[path = "failure/active_output.rs"]
mod active_output;
#[path = "failure/admission.rs"]
mod admission;

fn measure(f: &ProjectFixture, split: &mut SessionRoutingSplit, blocks: usize) -> [Vec<f32>; 2] {
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    let generation = split
        .control
        .receipt()
        .unwrap()
        .published_generation
        .unwrap();
    let [endpoint] = split.control.plugin_state_handles(generation)[..] else {
        panic!("expected one published child")
    };
    let initial = host
        .borrow()
        .audio_counters(endpoint.handle)
        .unwrap()
        .submitted_blocks;
    measure_with(split, blocks, |calls| {
        await_submit(&host.borrow(), endpoint.handle, initial + calls as u64);
    })
}

// The test holds replies, has killed the child, or expects a busy slot.
// Do not wait for replies that must be absent in the fault window.
fn measure_unanswered(split: &mut SessionRoutingSplit, blocks: usize) -> [Vec<f32>; 2] {
    measure_with(split, blocks, |_| {})
}

fn measure_with(
    split: &mut SessionRoutingSplit,
    blocks: usize,
    completed: impl Fn(usize),
) -> [Vec<f32>; 2] {
    let SessionRoutingSplit { control, callback } = split;
    let device = control.device_input().unwrap();
    let mut pcm = std::array::from_fn(|_| vec![f32::NAN; blocks * PRESET_BLOCK]);
    for block in 0..blocks {
        let _ = control.pump_prefetch();
        measured_block(callback, device, &mut pcm, block);
        assert!(control.collect() > 0);
        assert_eq!(control.rt_status().fault_flags, 0);
        completed(block + 1);
    }
    pcm
}

fn assert_silent(pcm: &[Vec<f32>; 2]) {
    for (channel, plane) in pcm.iter().enumerate() {
        for (frame, sample) in plane.iter().enumerate() {
            assert_eq!(sample.to_bits(), 0, "ch {channel} frame {frame}");
        }
    }
}

fn playing(layout: PresetLayout) -> (ProjectFixture, SessionRoutingSplit) {
    let (f, mut split) = live_fixture(layout, true);
    let device = split.control.device_input().unwrap();
    drop(split.callback.rt().output_reader(device).unwrap());
    assert_preset_pcm(&measure(&f, &mut split, BLOCKS), PRESET_SPAN, 0, 0, 0.5);
    (f, split)
}

fn lose_child(host: &RefCell<PluginHost>, handle: PluginHandle) {
    assert_eq!(
        host.borrow().runner_sharing(handle),
        Ok(RunnerSharing::Dedicated)
    );
    assert_eq!(
        host.borrow().lifecycle_state(handle),
        Some(LifecycleState::Processing)
    );
    host.borrow_mut().kill_child(handle).unwrap();
    wait_for(|| host.borrow().lifecycle_state(handle) == Some(LifecycleState::Failed));
}

fn assert_exit(host: &RefCell<PluginHost>, handle: PluginHandle) {
    wait_for(|| {
        let Some(notice) = host.borrow_mut().try_recv_notification() else {
            return false;
        };
        let HostNotification::InstanceFailed {
            handle: failed,
            exit,
            ..
        } = notice
        else {
            panic!("{notice:?}");
        };
        assert_eq!(failed, handle);
        assert!(
            exit.code.is_some_and(|code| code != 0) || exit.signal.is_some(),
            "{notice:?}"
        );
        eprintln!("{notice:?}");
        true
    });
}

struct Replacement {
    f: ProjectFixture,
    split: SessionRoutingSplit,
    published: Vst3PresetApplyReceipt,
    host: Rc<RefCell<PluginHost>>,
    old: PluginParameterBinding,
    old_handle: PluginHandle,
    next: PluginParameterBinding,
    handle: PluginHandle,
    write: FastControlWrite,
}

impl Replacement {
    fn publish(layout: PresetLayout) -> Self {
        Self::publish_after(layout, || {})
    }

    fn publish_after(layout: PresetLayout, before_apply: impl FnOnce()) -> Self {
        let (mut f, split) = playing(layout);
        let control = &split.control;
        let old = gain_binding(&f, control);
        let old_handle = control.plugin_state_handles(old.graph_generation)[0].handle;
        assert_eq!(
            control.poll_activation().unwrap().last_good_generation,
            Some(old.graph_generation)
        );
        let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
        settle_before_readback(&host.borrow(), old_handle);
        let preview = f.select();
        before_apply();
        let published = f.apply(&preview).unwrap();
        let next = gain_binding(&f, control);
        let handle = control.plugin_state_handles(next.graph_generation)[0].handle;
        assert_ne!(old_handle, handle);
        assert_eq!(
            published.graph.published_generation,
            Some(next.graph_generation)
        );
        assert_eq!(
            published.graph.observed_active_generation,
            Some(old.graph_generation)
        );
        let write = FastControlWrite {
            target: next.synvelis_target,
            value: 0.375,
            means: ParamWriteMeans::TimedEvent,
            position: ruviform_media_core::MediaTime::new(0, control.control_frame_base().unwrap()),
            project_revision: published.revision,
            transport_generation: None,
        };
        Self {
            f,
            split,
            published,
            host,
            old,
            old_handle,
            next,
            handle,
            write,
        }
    }

    fn fast_control(&self) -> FastControlOutcome {
        let session = self.f.app.workspace().session();
        let mut write = self.write.clone();
        write.project_revision = session.revision();
        self.split
            .control
            .control_fast_control(session.project(), write)
            .unwrap()
    }

    fn tick(&self) -> synvelis_player::TickReport {
        self.split
            .control
            .control_tick(
                self.f.app.workspace().session().project(),
                synvelis_project::BeatPoint::new(0, 1).unwrap(),
                self.write.position,
            )
            .unwrap()
    }

    fn assert_revoked(&self, tick: &synvelis_player::TickReport, writes: &[&FastControlWrite]) {
        self.assert_revoked_for(
            tick,
            writes,
            &synvelis_player::FastControlDiscardReason::PluginUnavailable,
        );
    }

    fn assert_revoked_for(
        &self,
        tick: &synvelis_player::TickReport,
        writes: &[&FastControlWrite],
        reason: &synvelis_player::FastControlDiscardReason,
    ) {
        assert_eq!(tick.queue_delivered, 0);
        assert_eq!(tick.queue_dropped, writes.len());
        assert_eq!(tick.queue_revoked.len(), writes.len());
        for (discard, write) in tick.queue_revoked.iter().zip(writes) {
            assert_eq!(discard.generation, self.next.graph_generation);
            assert_eq!(discard.accepted_generation, self.next.graph_generation);
            assert_eq!(&discard.reason, reason);
            assert_eq!(&discard.write, *write);
        }
    }

    fn reject_replay(&self, binding: &PluginParameterBinding) -> BindingError {
        let event = TimedParamEvent {
            position: self.write.position,
            event: ParamEvent {
                param_id: binding.plugin_param,
                value: ParamValue::new(0.625).unwrap(),
            },
        };
        let control = &self.split.control;
        let active = control.rt_status().active_generation;
        let result = control
            .with_control_dispatch(|d| {
                d.dispatch_binding_write(self.f.processor, binding, &event, Some(active))
            })
            .unwrap();
        let Err(error) = result else {
            panic!("retired binding was not rejected")
        };
        error
    }

    fn assert_failed(&self, observed: u64, last_good: u64, frames: usize) {
        self.assert_failed_with(observed, last_good, frames, RoutingFault::PluginUnavailable);
    }

    fn assert_failed_with(
        &self,
        observed: u64,
        last_good: u64,
        frames: usize,
        fault: RoutingFault,
    ) {
        let control = &self.split.control;
        let mut expected = self.published.graph.clone();
        expected.state = RoutingActivationState::Failed {
            fault,
            last_good_generation: Some(last_good),
        };
        expected.last_good_generation = Some(last_good);
        expected.fault = Some(fault);
        expected.frames_observed = frames as u64;
        expected.observed_active_generation = Some(observed);
        assert_eq!(control.receipt(), Some(expected.clone()));
        assert_eq!(control.poll_activation(), Some(expected));
        assert_eq!(control.rt_status().active_generation, observed);
        assert_eq!(control.control_generation(), None);
        assert_eq!(control.with_control_dispatch(|d| d.queue_depth()), Some(0));
        assert_eq!(
            self.fast_control(),
            FastControlOutcome::Blocked(FastControlBlockKind::NoSurface)
        );
        for binding in [&self.old, &self.next] {
            assert!(matches!(
                self.reject_replay(binding),
                BindingError::TargetNotBound
            ));
        }
    }

    fn assert_committed(&mut self) {
        let app = &mut self.f.app;
        let controller = app.workspace().session().controller();
        let lease = controller.revision_lease();
        let history: Vec<_> = controller.history_states().cloned().collect();
        assert!(controller.redo_candidate().is_none());
        let error = app.op_project_undo().unwrap_err();
        assert!(error.message.contains("ActivationFailed"), "{error:?}");
        assert!(lease.is_live());
        let session = app.workspace().session();
        assert!(session.controller().history_states().eq(&history));
        assert_eq!(session.revision(), self.published.revision);
        assert_eq!(
            saved_ref_digest(&self.f.app, self.f.processor),
            self.published.adopted_digest
        );
        for gain in [0.5, 0.25] {
            let blob = preset_blob(self.f.layout, gain);
            let path = self
                .f
                .root
                .path()
                .join("project/plugin-state/blobs")
                .join(sha256_hex(&blob));
            assert_eq!(std::fs::read(path).unwrap(), blob);
        }
    }
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_failed_replacement_cannot_activate_on_silence() {
    let mut r = Replacement::publish(PresetLayout::Single);
    assert_eq!(r.fast_control(), FastControlOutcome::Queued { depth: 1 });
    lose_child(&r.host, r.handle);
    let submits = |handle| {
        r.host
            .borrow()
            .audio_counters(handle)
            .unwrap()
            .submitted_blocks
    };
    let before = submits(r.old_handle);
    assert_silent(&measure_unanswered(&mut r.split, 1));
    assert_eq!(submits(r.old_handle), before);
    assert_eq!(submits(r.handle), 0);
    // The raw generation has switched before the activation poll.
    let tick = r.tick();
    assert_eq!(
        (tick.nodes_dispatched, tick.events, tick.queue_delivered),
        (0, 0, 0)
    );
    r.assert_revoked(&tick, &[&r.write]);
    r.assert_revoked(&r.tick(), &[]);
    assert_eq!(
        r.split.control.with_control_dispatch(|d| d.queue_depth()),
        Some(0)
    );
    let _ = r.split.control.poll_activation();
    assert_exit(&r.host, r.handle);
    r.assert_failed(
        r.next.graph_generation,
        r.old.graph_generation,
        PRESET_BLOCK,
    );
    assert_eq!(r.host.borrow().lifecycle_state(r.old_handle), None);
    assert_silent(&measure_unanswered(&mut r.split, BLOCKS));
    r.assert_committed();
    r.assert_failed(
        r.next.graph_generation,
        r.old.graph_generation,
        PRESET_BLOCK,
    );
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_failed_before_switch_revokes_queued_control_and_fences_retirement() {
    let mut r = Replacement::publish(PresetLayout::Distributed);
    let old = r.old.graph_generation;
    assert_eq!(r.fast_control(), FastControlOutcome::Queued { depth: 1 });
    lose_child(&r.host, r.handle);
    r.f.app.ui_pump();
    r.assert_revoked(&r.f.app.last_control_tick().unwrap(), &[&r.write]);
    let status = r.f.app.op_control_status();
    let tick = &status["tick"];
    assert_eq!(tick["queue_dropped"], 1);
    assert_eq!(tick["queue_delivered"], 0);
    let discard = &tick["queue_revoked"][0];
    assert_eq!(discard["generation"], r.next.graph_generation);
    assert_eq!(discard["reason"], "PluginUnavailable");
    assert_eq!(discard["target"], r.write.target.to_tagged());
    assert_eq!(discard["position"]["ticks"], r.write.position.value());
    assert_eq!(discard["value"], r.write.value);
    assert_eq!(discard["project_revision"], r.published.revision.0);
    assert_exit(&r.host, r.handle);
    r.assert_failed(old, old, 0);
    r.assert_committed();
    assert_old_state(&r.host, r.old_handle, r.f.layout, 0.5);
    assert_eq!(
        r.split.control.plugin_state_handles(old)[0].handle,
        r.old_handle
    );
    assert_eq!(
        r.split
            .control
            .with_control_dispatch(|d| d.preset_activation_pending()),
        Some(true)
    );
    assert_silent(&measure_unanswered(&mut r.split, BLOCKS));
    r.f.app.ui_pump();
    r.assert_revoked(&r.f.app.last_control_tick().unwrap(), &[]);
    r.assert_failed(r.next.graph_generation, old, PRESET_SPAN);
    assert_eq!(r.host.borrow().lifecycle_state(r.old_handle), None);
    assert!(r.split.control.plugin_state_handles(old).is_empty());
    assert_eq!(
        r.split
            .control
            .with_control_dispatch(|d| d.preset_activation_pending()),
        Some(false)
    );
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_failed_after_activation_revokes_the_active_binding() {
    let mut r = Replacement::publish(PresetLayout::Distributed);
    let next = r.next.graph_generation;
    assert_preset_pcm(
        &measure(&r.f, &mut r.split, BLOCKS),
        PRESET_SPAN,
        PRESET_SPAN,
        PRESET_SPAN,
        0.25,
    );
    assert!(
        matches!(r.split.control.poll_activation().unwrap().state, RoutingActivationState::Active { generation, .. } if generation == next)
    );
    settle_before_readback(&r.host.borrow(), r.handle);
    lose_child(&r.host, r.handle);
    // A direct control write can race ahead of the next UI pump.
    assert_eq!(
        r.fast_control(),
        FastControlOutcome::Blocked(FastControlBlockKind::NoSurface)
    );
    r.f.app.ui_pump();
    assert_exit(&r.host, r.handle);
    r.assert_failed(next, next, PRESET_SPAN);
    r.assert_committed();
    assert_silent(&measure_unanswered(&mut r.split, BLOCKS));
    let session = r.f.app.workspace().session();
    let report = r
        .split
        .control
        .reconcile(session.project(), session.revision());
    assert_eq!(report.fault, Some(RoutingFault::PluginUnavailable));
    r.assert_failed(next, next, PRESET_SPAN);
    assert_rebuilt_from_committed_state(&mut r, 3 * PRESET_SPAN);
}

fn assert_rebuilt_from_committed_state(r: &mut Replacement, elapsed: usize) {
    let next = r.next.graph_generation;
    // Renaming would normally reuse an equivalent graph. The failed
    // instance must be replaced from the already committed state.
    let session = r.f.app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName {
                name: "Recovered".into(),
            },
            session.revision(),
        )
        .unwrap();
    let replacement = gain_binding(&r.f, &r.split.control);
    assert_ne!(replacement.graph_generation, next);
    let new_handle = r
        .split
        .control
        .plugin_state_handles(replacement.graph_generation)[0]
        .handle;
    assert_ne!(new_handle, r.handle);
    assert_old_state(&r.host, new_handle, r.f.layout, 0.25);
    // The ordinary rebuild starts a new reader at frame zero. Starting at
    // block 15 or 18, two 8-block refills fall behind the moving device
    // cursor. The third catches up. Assert both the resync
    // silence and the separate two-block VST3 lookahead.
    let catch_up = 2 * PRESET_BLOCK;
    let first = elapsed + catch_up;
    let pcm = measure(&r.f, &mut r.split, BLOCKS + 2);
    assert_silent(&std::array::from_fn(|ch| pcm[ch][..catch_up].to_vec()));
    let aligned = std::array::from_fn(|ch| pcm[ch][catch_up..].to_vec());
    assert_preset_pcm(&aligned, PRESET_SPAN, first, first, 0.25);
    let recovered = r.split.control.poll_activation().unwrap();
    assert!(
        matches!(recovered.state, RoutingActivationState::Active { generation, .. } if generation == replacement.graph_generation)
    );
    assert_eq!(r.host.borrow().lifecycle_state(r.handle), None);
    for binding in [&r.old, &r.next] {
        assert!(matches!(r.reject_replay(binding),
            BindingError::GraphGeneration { expected, actual }
            if expected == replacement.graph_generation && actual == binding.graph_generation));
    }
    assert_eq!(r.fast_control(), FastControlOutcome::Delivered);
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_failed_undo_keeps_the_history_edge_and_blocks_further_steps() {
    let (mut f, mut split) = playing(PresetLayout::Single);
    let old = split
        .control
        .poll_activation()
        .unwrap()
        .last_good_generation;
    assert_eq!(f.app.op_project_undo().unwrap()["undone"], true);
    let digest = saved_ref_digest(&f.app, f.processor);
    let controller = f.app.workspace().session().controller();
    let lease = controller.revision_lease();
    let history: Vec<_> = controller.history_states().cloned().collect();
    assert!(controller.redo_candidate().is_some());
    assert!(
        !controller
            .preset_history_pending(synvelis_project::controller::PresetHistoryDirection::Undo)
    );
    let generation = split
        .control
        .receipt()
        .unwrap()
        .published_generation
        .unwrap();
    let handle = split.control.plugin_state_handles(generation)[0].handle;
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    lose_child(&host, handle);
    assert_silent(&measure_unanswered(&mut split, BLOCKS));
    let failed = split.control.poll_activation().unwrap();
    assert_exit(&host, handle);
    assert_eq!(failed.last_good_generation, old);
    assert_eq!(failed.fault, Some(RoutingFault::PluginUnavailable));
    let undo = f.app.op_project_undo().unwrap_err();
    assert!(undo.message.contains("ActivationFailed"), "{undo:?}");
    let redo = f.app.op_project_redo().unwrap_err();
    assert!(redo.message.contains("ActivationFailed"), "{redo:?}");
    assert!(lease.is_live());
    assert_eq!(saved_ref_digest(&f.app, f.processor), digest);
    let controller = f.app.workspace().session().controller();
    assert!(controller.history_states().eq(&history));
    assert_eq!(split.control.poll_activation(), Some(failed));
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_retiring_child_exit_does_not_poison_the_new_instance() {
    let mut r = Replacement::publish(PresetLayout::Single);
    lose_child(&r.host, r.old_handle);
    assert_eq!(
        r.split.control.poll_activation(),
        Some(r.published.graph.clone())
    );
    assert_exit(&r.host, r.old_handle);
    assert_preset_pcm(
        &measure(&r.f, &mut r.split, BLOCKS),
        PRESET_SPAN,
        PRESET_SPAN,
        PRESET_SPAN,
        0.25,
    );
    {
        let _busy = r.host.borrow_mut();
        assert_eq!(
            r.split.control.poll_activation(),
            Some(r.published.graph.clone())
        );
        assert_eq!(
            r.split.control.plugin_state_handles(r.old.graph_generation)[0].handle,
            r.old_handle
        );
    }
    let active = r.split.control.poll_activation().unwrap();
    assert!(
        matches!(active.state, RoutingActivationState::Active { generation, .. } if generation == r.next.graph_generation)
    );
    assert_eq!(active.last_good_generation, Some(r.next.graph_generation));
    assert_eq!(r.host.borrow().lifecycle_state(r.old_handle), None);
    assert_eq!(
        r.split.control.control_generation(),
        Some(r.next.graph_generation)
    );
    assert_eq!(r.fast_control(), FastControlOutcome::Delivered);
}

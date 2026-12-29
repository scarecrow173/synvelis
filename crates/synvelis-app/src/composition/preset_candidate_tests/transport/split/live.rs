//! Real Dedicated VST3 replacements on a single callback owner.
use super::*;
use std::{path::Path, sync::atomic::AtomicBool};
use synvelis_player::PluginParameterBinding;

// A held restore spans more guard retirements than the SDK queue
// can buffer without servicing the active graph.
const RESTORE_BLOCKS: usize = 6;

#[path = "live/failure.rs"]
mod failure;
#[path = "live/multiple.rs"]
mod multiple;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Playback {
    BoundClip,
    UnboundClip,
    TwoTracks,
}

fn live_fixture(layout: PresetLayout, bind_gain: bool) -> (ProjectFixture, SessionRoutingSplit) {
    let (mut f, policy) = if bind_gain {
        ProjectFixture::new("live", layout)
    } else {
        ProjectFixture::with_processor("live-ui", layout, add_pcm_track)
    };
    // Start from a real, verified history edge, then reconnect its authored
    // state through the split composition before the first callback.
    compose_product_routing_with_policy(
        &mut f.app,
        Some(f.root.path().join("project")),
        policy.clone(),
    )
    .unwrap();
    f.play();
    establish_predecessor(&mut f);
    reconnect(f, &policy)
}

fn establish_predecessor(f: &mut ProjectFixture) {
    let (_, endpoint) = active_preset_endpoint(&f.app, f.processor);
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    await_staged(
        &mut host.borrow_mut(),
        endpoint.handle,
        (PRESET_SPAN / PRESET_BLOCK) as u64,
    );
    f.app.transport_set(false);
    let preview = f.select();
    f.apply(&preview).unwrap_or_else(|error| {
        panic!(
            "initial Apply failed: {error:?}, old audio {:?}, outcomes {:?}",
            host.borrow().audio_counters(endpoint.handle),
            f.app.last_control_drain().process_outcomes
        )
    });
}

fn gain_binding(f: &ProjectFixture, control: &SessionRoutingControl) -> PluginParameterBinding {
    let target = f
        .app
        .workspace()
        .session()
        .project()
        .control
        .targets
        .values()
        .find(|target| target.owner == synvelis_project::ControlOwner::Processor(f.processor))
        .unwrap();
    control
        .with_control_dispatch(|d| d.binding(target.id))
        .unwrap()
        .unwrap()
}

fn reconnect(
    mut f: ProjectFixture,
    policy: &ProductRoutingReattachPolicy,
) -> (ProjectFixture, SessionRoutingSplit) {
    f.file = gain_file(&f.entry, f.layout, 0.25);
    let (mut f, split) = attach_split(f, policy);
    f.app.transport_set(true);
    assert!(split.control.pump_prefetch() > 0);
    (f, split)
}

#[test]
#[ignore = "requires locked VST3 artifact and runner"]
fn rt_live_single_apply_undo_redo() {
    transaction(PresetLayout::Single, None, Playback::BoundClip);
}

#[test]
#[ignore = "requires locked VST3 artifact and runner with distributed restore gate"]
fn rt_live_distributed_apply_undo_redo_during_callbacks() {
    super::super::gates::with_state_gate("live", "restore", |dir| {
        std::fs::write(dir.join("process-armed"), b"").unwrap();
        transaction(PresetLayout::Distributed, Some(dir), Playback::BoundClip);
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and runner"]
fn rt_live_ui_pump_observes_replacement() {
    transaction(PresetLayout::Single, None, Playback::UnboundClip);
}

fn arm_restore(dir: &Path) {
    std::fs::remove_file(dir.join("armed")).unwrap();
    std::fs::remove_file(dir.join("go")).unwrap();
}

fn fill_command_batch(control: &SessionRoutingControl) {
    control
        .with_control_dispatch(
            synvelis_player::RoutingControlDispatch::oversize_next_preset_for_test,
        )
        .unwrap();
}

fn reject_history_step(f: &mut ProjectFixture, control: &SessionRoutingControl, index: usize) {
    let session = f.app.workspace().session();
    let lease = session.controller().revision_lease();
    let project = session.project().clone();
    let history: Vec<_> = session.controller().history_states().cloned().collect();
    let active = control.receipt().unwrap();
    let generation = active.observed_active_generation.unwrap();
    let [old] = control.plugin_state_handles(generation)[..] else {
        panic!("missing predecessor")
    };
    let token = control.control_endpoint_detach_token(f.processor).unwrap();
    fill_command_batch(control);
    let (result, gain) = match index {
        2 => (f.app.op_project_undo(), 0.25),
        3 => (f.app.op_project_redo(), 0.5),
        _ => unreachable!(),
    };
    let error = result.unwrap_err();
    assert!(error.message.contains("CommandChannelFull"), "{error:?}");
    let session = f.app.workspace().session();
    assert!(lease.is_live());
    assert_eq!(session.project(), &project);
    assert!(session.controller().history_states().eq(&history));
    assert_eq!(control.poll_activation(), Some(active));
    assert_eq!(
        control.control_endpoint_detach_token(f.processor),
        Some(token)
    );
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    assert_old_state(&host, old.handle, f.layout, gain);
}

fn publish_step(
    f: &mut ProjectFixture,
    control: &SessionRoutingControl,
    index: usize,
    state: &[u8],
    history: usize,
) {
    match index {
        1 => {
            let preview = f.select();
            let receipt = f
                .apply(&preview)
                .unwrap_or_else(|e| panic!("{e:?}, RT {:?}", control.rt_status()));
            assert_eq!(
                receipt.previous_digest,
                ContentDigest::sha256(&preset_blob(f.layout, 0.5))
            );
            assert_eq!(receipt.adopted_digest, ContentDigest::sha256(state));
            assert_eq!(receipt.graph, control.receipt().unwrap());
            assert_eq!(
                f.app
                    .workspace()
                    .session()
                    .controller()
                    .history_states()
                    .count(),
                history + 1
            );
        }
        2 => {
            f.app
                .op_project_undo()
                .unwrap_or_else(|e| panic!("{e:?}, RT {:?}", control.rt_status()));
        }
        _ => {
            f.app
                .op_project_redo()
                .unwrap_or_else(|e| panic!("{e:?}, RT {:?}", control.rt_status()));
        }
    }
}

fn assert_pending_history(f: &mut ProjectFixture, control: &SessionRoutingControl) {
    let tick = control
        .control_tick(
            f.app.workspace().session().project(),
            synvelis_project::BeatPoint::new(0, 1).unwrap(),
            ruviform_media_core::MediaTime::new(0, control.control_frame_base().unwrap()),
        )
        .unwrap();
    assert!(tick.gated && tick.nodes_dispatched == 0 && tick.events == 0);
    let controller = f.app.workspace().session().controller();
    let lease = controller.revision_lease();
    let redo = controller.redo_candidate().is_some();
    let error = f.app.op_project_undo().unwrap_err();
    assert!(error.message.contains("ActivationPending"));
    if redo {
        let error = f.app.op_project_redo().unwrap_err();
        assert!(error.message.contains("ActivationPending"));
    } else {
        assert_eq!(f.app.op_project_redo().unwrap()["redone"], false);
    }
    assert!(lease.is_live());
}

fn activate(
    f: &mut ProjectFixture,
    control: &SessionRoutingControl,
    prior: Option<(u64, PluginHandle)>,
    revision: ProjectRevision,
    state: &[u8],
    bind_gain: bool,
    pump: impl Fn(),
) -> (u64, PluginHandle) {
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    let pending = control.poll_activation().unwrap();
    let RoutingActivationState::Published {
        generation,
        project_revision,
    } = pending.state
    else {
        panic!("{pending:?}")
    };
    assert_eq!(project_revision, revision);
    assert_eq!(f.app.workspace().session().revision(), revision);
    assert_eq!(
        saved_ref_digest(&f.app, f.processor),
        ContentDigest::sha256(state)
    );
    let [next] = control.plugin_state_handles(generation)[..] else {
        panic!("pending")
    };
    if let Some((old_gen, old)) = prior {
        assert_eq!(control.rt_status().active_generation, old_gen);
        assert_eq!(control.plugin_state_handles(old_gen)[0].handle, old);
        assert_ne!(old, next.handle);
        assert_eq!(
            host.borrow().lifecycle_state(old),
            Some(LifecycleState::Processing)
        );
        assert_pending_history(f, control);
        assert_eq!(control.receipt(), Some(pending));
    }
    assert!(matches!(
        host.borrow_mut().execute(HostCommand::SaveState { handle: next.handle }),
        Ok(HostReply::State {bytes}) if bytes == state
    ));
    let submitted = |handle| {
        host.borrow()
            .audio_counters(handle)
            .unwrap()
            .submitted_blocks
    };
    let before = prior.map(|(_, old)| submitted(old));
    assert_eq!(submitted(next.handle), 0);
    pump();
    assert_eq!(submitted(next.handle), 1);
    assert_eq!(prior.map(|(_, old)| submitted(old)), before);
    let mut calls = 1;
    if let Some((old_gen, old)) = prior {
        for _ in 0..PRESET_LOOKAHEAD {
            let warmup = control.poll_activation().unwrap();
            assert!(
                matches!(warmup.state, RoutingActivationState::Published { generation: g, .. } if g == generation)
            );
            assert_eq!(warmup.last_good_generation, Some(old_gen));
            assert_eq!(warmup.observed_active_generation, Some(generation));
            assert_eq!(host.borrow().lifecycle_state(old), None);
            assert_eq!(
                control.preset_audio_readiness(generation, f.processor),
                Some(synvelis_player::PresetAudioReadiness::Pending)
            );
            pump();
            calls += 1;
        }
        assert_first_output(control.preset_audio_readiness(generation, f.processor));
    }
    // An active UI tick on a bound target dispatches its base value.
    // The live preset lane requires no intervening parameter writes.
    if bind_gain {
        let _ = control.poll_activation();
    } else {
        f.app.ui_pump();
        assert_eq!(f.app.last_control_tick().unwrap().nodes_dispatched, 0);
    }
    let receipt = control.receipt().unwrap();
    assert!(
        matches!(receipt.state, RoutingActivationState::Active {generation:g, project_revision:r,..} if g==generation && r==revision)
    );
    assert_eq!(receipt.frames_observed, (calls * PRESET_BLOCK) as u64);
    assert_eq!(receipt.observed_active_generation, Some(generation));
    assert_eq!(control.control_generation(), Some(generation));
    assert_control_bindings(&f.app, usize::from(bind_gain));
    if let Some((g, old)) = prior {
        assert!(control.plugin_state_handles(g).is_empty());
        assert_eq!(host.borrow().lifecycle_state(old), None);
        assert_eq!(control.collect(), 0);
    }
    for _ in calls..PRESET_SPAN / PRESET_BLOCK {
        pump();
    }
    assert_first_output(control.preset_audio_readiness(generation, f.processor));
    (generation, next.handle)
}

fn transaction(layout: PresetLayout, gate: Option<&Path>, playback: Playback) {
    if let Some(dir) = gate {
        replies::enable(dir);
    }
    let bind_gain = playback != Playback::UnboundClip;
    let (mut f, SessionRoutingSplit { control, callback }) = match playback {
        Playback::TwoTracks => multiple::fixture(layout),
        _ => live_fixture(layout, bind_gain),
    };
    let device = control.device_input().unwrap();
    let extra = if gate.is_some() { RESTORE_BLOCKS } else { 1 };
    let span = PRESET_SPAN + PRESET_BLOCK * extra;
    let mut pcm = std::array::from_fn(|_| vec![0.0; span * 4]);
    let initial = f.app.workspace().session().revision();
    let history = f
        .app
        .workspace()
        .session()
        .controller()
        .history_states()
        .count();
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    let assert_span = |handle| await_submit(&host.borrow(), handle, (span / PRESET_BLOCK) as u64);
    let callback = std::thread::scope(|scope| {
        let (request, rx) = channel();
        let (tx, progress) = channel();
        let planes = &mut pcm;
        let restore = gate.map(|dir| replies::Restore::new(dir, &control));
        let thread = scope.spawn(move || {
            split_pump::<RESTORE_BLOCKS>(
                callback,
                device,
                planes,
                restore.as_ref(),
                Path::new(""),
                &rx,
                &tx,
            )
        });
        let wait = || progress.recv_timeout(Duration::from_secs(15)).unwrap();
        let pump = || {
            let _ = control.pump_prefetch();
            request.send(None).unwrap();
            wait();
            assert!(control.collect() > 0);
            assert_eq!(control.rt_status().fault_flags, 0);
            await_split_submit(&control, &host.borrow());
        };
        let mut prior: Option<(u64, PluginHandle)> = None;
        for (index, gain) in [0.5, 0.25, 0.5, 0.25].into_iter().enumerate() {
            let revision = ProjectRevision(initial.0 + index as u64);
            let state = preset_blob(layout, gain);
            if index != 0 {
                if let Some(dir) = gate {
                    arm_restore(dir);
                } else if bind_gain && index >= 2 {
                    // The next block must still be the previous PCM, then
                    // retry exactly the same Undo or Redo edge.
                    reject_history_step(&mut f, &control, index);
                }
                let probes = gate.map_or_else(Vec::new, |dir| {
                    replies::arm(
                        dir,
                        &mut host.borrow_mut(),
                        prior.unwrap().1,
                        RESTORE_BLOCKS,
                    )
                });
                request.send(Some((Attempt::Valid, probes))).unwrap();
                if gate.is_none() {
                    wait();
                }
                publish_step(&mut f, &control, index, &state, history);
                if gate.is_some() {
                    wait();
                }
                assert_span(prior.unwrap().1);
            }
            prior = Some(activate(
                &mut f, &control, prior, revision, &state, bind_gain, pump,
            ));
        }
        for _ in 0..extra {
            pump();
        }
        drop(request);
        let callback = thread.join().unwrap();
        assert_span(prior.unwrap().1);
        callback
    });
    assert_eq!(control.non_finite_output_frames(), (span * 4) as u64);
    assert_transaction_pcm(&pcm, span, playback);
    f.app.transport_set(false);
    f.app.project_save().unwrap();
    assert_saved_preset_blob(&f.app, ContentDigest::sha256(&preset_blob(layout, 0.25)));
    drop(callback);
    drop(control);
    drop(host);
    reopen(f, playback);
}

fn assert_transaction_pcm(pcm: &[Vec<f32>; 2], span: usize, playback: Playback) {
    for (index, gain) in [0.5, 0.25, 0.5, 0.25].into_iter().enumerate() {
        let first = index * span;
        let segment = std::array::from_fn(|ch| pcm[ch][first..first + span].to_vec());
        if playback == Playback::TwoTracks {
            multiple::assert_pcm(&segment, span, first, |_| gain);
        } else {
            assert_preset_pcm(&segment, span, first, first, gain);
        }
    }
}

fn reopen(mut f: ProjectFixture, playback: Playback) {
    f.app
        .project_open(f.root.path().join("project").to_str().unwrap())
        .unwrap();
    let after = preset_blob(f.layout, 0.25);
    assert_eq!(
        saved_ref_digest(&f.app, f.processor),
        ContentDigest::sha256(&after)
    );
    if playback == Playback::TwoTracks {
        multiple::assert_reopened(&mut f);
        return;
    }
    check_adoption(
        &f.app,
        f.processor,
        None,
        usize::from(playback != Playback::UnboundClip),
        &after,
        0.25,
        0,
    );
}

fn pump_through_publication(
    callback: &mut crate::SessionRoutingCallback,
    device: synvelis_player::PortId,
    pcm: &mut [Vec<f32>; 2],
    restore: &replies::Restore<'_>,
    probes: &[LivenessProbe],
    publication: &replies::Publication,
    initial: usize,
) -> usize {
    // The snapshot reader registers on each callback thread.
    // Warm only the guard, without processing any audio.
    drop(callback.rt().output_reader(device).unwrap());
    let dir = restore.dir;
    wait_for(|| std::fs::read(dir.join("armed")).is_ok_and(|data| data == b"restore"));
    let mut block = initial;
    loop {
        // Continue through release, readback and actual publication.
        // One callback starts strictly after the caller returns.
        let last = publication.returned.load(Ordering::Acquire);
        let probe = &probes[block - initial];
        assert_eq!(probe.poll(), LivenessProbePoll::Pending);
        measured_block(callback, device, pcm, block);
        block += 1;
        restore.after_callback(block, probe, Some(publication));
        if block == initial + RESTORE_BLOCKS {
            std::fs::write(dir.join("go"), b"").unwrap();
        }
        if last {
            break block;
        }
    }
}

fn watch_teardown(dir: &Path) -> [PathBuf; 2] {
    let markers = [dir.join("stop-called"), dir.join("deactivate-called")];
    for marker in &markers {
        if marker.exists() {
            std::fs::remove_file(marker).unwrap();
        }
    }
    markers
}

fn assert_retired_after_switch(
    control: &SessionRoutingControl,
    host: &RefCell<PluginHost>,
    generation: u64,
    before: PluginHandle,
    after: PluginHandle,
    teardown: &[PathBuf],
    replacement_blocks: usize,
) {
    assert!(teardown.iter().all(|marker| !marker.exists()));
    let switched = control.poll_activation().unwrap();
    assert_eq!(switched.observed_active_generation, Some(generation));
    assert_eq!(
        switched.frames_observed,
        (replacement_blocks * PRESET_BLOCK) as u64
    );
    assert_eq!(host.borrow().lifecycle_state(before), None);
    assert!(
        teardown
            .iter()
            .all(|marker| std::fs::read(marker).is_ok_and(|data| data == b"called"))
    );
    assert_eq!(
        host.borrow().lifecycle_state(after),
        Some(LifecycleState::Processing)
    );
    if replacement_blocks <= PRESET_LOOKAHEAD {
        assert!(matches!(
            switched.state,
            RoutingActivationState::Published { .. }
        ));
    } else {
        assert!(matches!(
            switched.state,
            RoutingActivationState::Active { .. }
        ));
    }
}

fn prime_before_publication(
    split: &mut SessionRoutingSplit,
    host: &RefCell<PluginHost>,
    pcm: &mut [Vec<f32>; 2],
    initial: usize,
) -> PluginHandle {
    let SessionRoutingSplit { control, callback } = split;
    let device = control.device_input().unwrap();
    drop(callback.rt().output_reader(device).unwrap());
    for block in 0..initial {
        measured_block(callback, device, pcm, block);
        await_split_submit(control, &host.borrow());
        assert!(control.collect() > 0);
    }
    let old = control
        .poll_activation()
        .unwrap()
        .observed_active_generation
        .unwrap();
    let [before] = control.plugin_state_handles(old)[..] else {
        panic!("missing predecessor")
    };
    before.handle
}

#[test]
#[ignore = "requires locked VST3 artifact and runner with distributed restore gate"]
fn rt_live_callbacks_cross_publication() {
    super::super::gates::with_state_gate("live-continuous", "restore", |dir| {
        replies::enable(dir);
        std::fs::write(dir.join("process-armed"), b"").unwrap();
        let (mut f, mut split) = live_fixture(PresetLayout::Distributed, true);
        let mut pcm = std::array::from_fn(|_| vec![0.0; PRESET_SOURCE_FRAMES]);
        let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
        let initial = PRESET_SPAN / PRESET_BLOCK;
        let before = prime_before_publication(&mut split, &host, &mut pcm, initial);
        let SessionRoutingSplit {
            control,
            mut callback,
        } = split;
        let device = control.device_input().unwrap();
        let preview = f.select();
        let teardown = watch_teardown(dir);
        arm_restore(dir);
        let publication = replies::Publication::default();
        let restore = replies::Restore::new(dir, &control);
        // The actual switch point is deliberately unconstrained. Reserve
        // enough probes for any cut that fits the fixture's PCM buffer.
        let probes = replies::arm(
            dir,
            &mut host.borrow_mut(),
            before,
            pcm[0].len() / PRESET_BLOCK - 2 * initial,
        );
        let (receipt, blocks) = std::thread::scope(|scope| {
            let stream = scope.spawn(|| {
                pump_through_publication(
                    &mut callback,
                    device,
                    &mut pcm,
                    &restore,
                    &probes,
                    &publication,
                    initial,
                )
            });
            let result = f.apply(&preview);
            publication.returned.store(true, Ordering::Release);
            if let Ok(receipt) = &result {
                let generation = receipt.graph.published_generation.unwrap();
                let [next] = control.plugin_state_handles(generation)[..] else {
                    panic!("missing replacement")
                };
                publication.service(&mut host.borrow_mut(), before, next.handle, || {
                    stream.is_finished()
                });
            }
            let blocks = stream.join().unwrap();
            (
                result.unwrap_or_else(|e| {
                    panic!(
                        "{e:?}, RT {:?} after {blocks} callbacks",
                        control.rt_status()
                    )
                }),
                blocks,
            )
        });
        let generation = receipt.graph.published_generation.unwrap();
        let [after] = control.plugin_state_handles(generation)[..] else {
            panic!("missing replacement")
        };
        let _ = control.collect();
        assert_eq!(control.rt_status().fault_flags, 0);
        let cut = replies::publication_cut(
            &mut host.borrow_mut(),
            before,
            after.handle,
            initial,
            blocks,
            &probes,
        );
        assert!(cut >= initial + RESTORE_BLOCKS);
        assert_retired_after_switch(
            &control,
            &host,
            generation,
            before,
            after.handle,
            &teardown,
            blocks - cut,
        );
        for block in blocks..blocks + initial {
            measured_block(&mut callback, device, &mut pcm, block);
            await_submit(&host.borrow(), after.handle, (block + 1 - cut) as u64);
            assert!(control.collect() > 0);
        }
        assert!(
            matches!(control.poll_activation().unwrap().state, RoutingActivationState::Active { generation: g, .. } if g == generation)
        );
        assert_first_output(control.preset_audio_readiness(generation, f.processor));
        assert_cut_pcm(&pcm, cut, blocks + initial);
    });
}

fn assert_cut_pcm(pcm: &[Vec<f32>; 2], cut: usize, end: usize) {
    for (start, stop, gain) in [(0, cut, 0.5), (cut, end, 0.25)] {
        let first = start * PRESET_BLOCK;
        let frames = (stop - start) * PRESET_BLOCK;
        let segment = std::array::from_fn(|ch| pcm[ch][first..first + frames].to_vec());
        assert_preset_pcm(&segment, frames, first, first, gain);
    }
}

#[test]
#[ignore = "requires locked VST3 artifact and runner with distributed restore gate"]
fn rt_live_rejection_preserves_pcm_attachment_and_history() {
    super::super::gates::with_state_gate("live-refuse", "restore", |dir| {
        std::fs::write(dir.join("process-armed"), b"").unwrap();
        refusal_matrix(dir);
    });
}

#[derive(Clone, Copy, Debug)]
enum Refusal {
    Controller,
    Overflow,
    Cancel,
    Corrupt,
}

fn inject_refusal(
    f: &mut ProjectFixture,
    split: &mut SessionRoutingSplit,
    pcm: &mut [Vec<f32>; 2],
    start: usize,
    dir: &Path,
    case: Refusal,
) {
    let SessionRoutingSplit { control, callback } = split;
    let device = control.device_input().unwrap();
    let mut bytes = preset_blob(f.layout, 0.25);
    if matches!(case, Refusal::Controller) {
        // Component accepts its state before the invalid controller bytes.
        *bytes.last_mut().unwrap() ^= 1;
    }
    let file = encode_v1(&bytes, f.select().component_class_id, f.layout).unwrap();
    let selected = f
        .app
        .inspect_selected_vst3_preset(f.selected, &f.entry, f.layout, file.as_slice())
        .unwrap();
    if matches!(case, Refusal::Overflow) {
        fill_command_batch(control);
    }
    let candidate = f
        .root
        .path()
        .join("project/plugin-state/blobs")
        .join(&selected.decoded_state_digest);
    let cancel = AtomicBool::new(false);
    arm_restore(dir);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            drop(callback.rt().output_reader(device).unwrap());
            wait_for(|| std::fs::read(dir.join("armed")).is_ok_and(|data| data == b"restore"));
            measured_block(callback, device, pcm, start);
            match case {
                Refusal::Cancel => cancel.store(true, Ordering::Release),
                Refusal::Corrupt => {
                    assert_eq!(std::fs::read(&candidate).unwrap(), bytes);
                    std::fs::write(&candidate, b"corrupt").unwrap();
                }
                _ => {}
            }
            std::fs::write(dir.join("go"), b"").unwrap();
        });
        f.app.apply_selected_vst3_preset_with_cancel(
            f.selected,
            &f.entry,
            &selected,
            file.as_slice(),
            &cancel,
        )
    });
    let Err(Vst3PresetApplyError::Publication(reason)) = result else {
        panic!("{case:?}: {result:?}")
    };
    assert!(
        reason.contains(match case {
            Refusal::Controller => "PluginUnavailable",
            Refusal::Overflow => "CommandChannelFull",
            Refusal::Cancel => "preset transaction cancelled",
            Refusal::Corrupt => "Precommit",
        }),
        "{case:?}: {reason}"
    );
}

fn reject_stale_previews(f: &mut ProjectFixture, preview: &Vst3PresetPreview) {
    let mut stale = std::array::from_fn::<_, 6, _>(|_| preview.clone());
    stale[0].host_instance.token.push_str("-retired");
    stale[1].binding.graph_generation += 1;
    stale[2].binding.capability_revision += 1;
    stale[3].base_revision.0 -= 1;
    let first = if preview.artifact_digest.starts_with('0') {
        "1"
    } else {
        "0"
    };
    stale[4].artifact_digest.replace_range(..1, first);
    stale[5].component_class_id.0[0] ^= 1;
    for pin in stale {
        assert!(matches!(
            f.apply(&pin),
            Err(Vst3PresetApplyError::SelectionChanged)
        ));
    }
    let layout = PresetLayout::Single;
    let file = encode_v1(
        &preset_blob(layout, 0.25),
        preview.component_class_id,
        layout,
    )
    .unwrap();
    let selected = f
        .app
        .inspect_selected_vst3_preset(f.selected, &f.entry, layout, file.as_slice())
        .unwrap();
    assert!(matches!(
        f.app
            .apply_selected_vst3_preset(f.selected, &f.entry, &selected, file.as_slice()),
        Err(Vst3PresetApplyError::SelectionChanged)
    ));
}

fn refusal_matrix(dir: &Path) {
    let (mut f, mut split) = live_fixture(PresetLayout::Distributed, true);
    let control = split.control.clone();
    let device = control.device_input().unwrap();
    let cases = [
        Refusal::Controller,
        Refusal::Overflow,
        Refusal::Cancel,
        Refusal::Corrupt,
    ];
    let blocks = PRESET_SPAN / PRESET_BLOCK;
    let frames = (blocks + cases.len() * 3) * PRESET_BLOCK;
    let mut pcm = std::array::from_fn(|_| vec![0.0; frames]);
    drop(split.callback.rt().output_reader(device).unwrap());
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    for block in 0..blocks {
        measured_block(&mut split.callback, device, &mut pcm, block);
        await_split_submit(&control, &host.borrow());
        assert!(control.collect() > 0);
    }
    let original = control.poll_activation().unwrap();
    let generation = original.observed_active_generation.unwrap();
    let [old] = control.plugin_state_handles(generation)[..] else {
        panic!("old")
    };
    let token = control.control_endpoint_detach_token(f.processor).unwrap();
    let session = f.app.workspace().session();
    let revision = session.revision();
    let project = session.project().clone();
    let history: Vec<_> = session.controller().history_states().cloned().collect();
    let lease = session.controller().revision_lease();
    let preview = f.select();
    reject_stale_previews(&mut f, &preview);
    for (i, case) in cases.into_iter().enumerate() {
        let start = blocks + i * 3;
        let _ = control.pump_prefetch();
        inject_refusal(&mut f, &mut split, &mut pcm, start, dir, case);
        let _ = control.collect();
        await_submit(&host.borrow(), old.handle, (start + 1) as u64);
        for block in start + 1..=start + 2 {
            measured_block(&mut split.callback, device, &mut pcm, block);
            await_submit(&host.borrow(), old.handle, (block + 1) as u64);
        }
        assert!(control.collect() > 0);
        assert_eq!(control.rt_status().fault_flags, 0);
        assert_eq!(control.poll_activation(), Some(original.clone()));
        assert_eq!(control.rt_status().active_generation, generation);
        assert_eq!(
            control.control_endpoint_detach_token(f.processor),
            Some(token)
        );
        assert_eq!(
            control.plugin_state_handles(generation)[0].handle,
            old.handle
        );
        assert!(lease.is_live());
        let session = f.app.workspace().session();
        assert_eq!(session.revision(), revision);
        assert_eq!(session.project(), &project);
        assert!(session.controller().history_states().eq(&history));
        assert_old_state(&host, old.handle, f.layout, 0.5);
    }
    assert_preset_pcm(&pcm, frames, 0, 0, 0.5);
}

#[test]
#[ignore = "requires locked VST3 artifact and runner"]
fn rt_live_rejects_intervening_control_delivery() {
    let (
        mut f,
        SessionRoutingSplit {
            control,
            mut callback,
        },
    ) = live_fixture(PresetLayout::Single, true);
    let mut pcm = std::array::from_fn(|_| vec![0.0; PRESET_SPAN]);
    let device = control.device_input().unwrap();
    drop(callback.rt().output_reader(device).unwrap());
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    for block in 0..PRESET_SPAN / PRESET_BLOCK {
        measured_block(&mut callback, device, &mut pcm, block);
        await_split_submit(&control, &host.borrow());
        assert!(control.collect() > 0);
    }
    assert_preset_pcm(&pcm, PRESET_SPAN, 0, 0, 0.5);
    let active = control.poll_activation().unwrap();
    let lease = f.app.workspace().session().controller().revision_lease();
    let preview = f.select();
    f.app.ui_pump();
    let tick = f.app.last_control_tick().unwrap();
    assert_eq!((tick.nodes_dispatched, tick.events), (1, 1));
    assert!(matches!(
        f.apply(&preview),
        Err(Vst3PresetApplyError::Publication(_))
    ));
    assert_eq!(control.receipt(), Some(active));
    assert!(lease.is_live());
}

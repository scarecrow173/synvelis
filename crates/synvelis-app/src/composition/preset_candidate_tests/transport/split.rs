//! The session's stopped flag cannot fence a continuously pumped RT owner.
use super::*;
use ruviform_audio_plugin_bridge::EndpointDetachToken;
use ruviform_plugin_host::{
    LivenessProbe, LivenessProbePoll, ProcessOutcomeProvenance, ProcessOutcomeSubstitution,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use synvelis_project::preset_state::{
    PluginPresetStateRef, Vst3PresetStateLayout, Vst3PresetStateTarget,
};

fn split_fixture(label: &str, layout: PresetLayout) -> (ProjectFixture, SessionRoutingSplit) {
    let (f, policy) = ProjectFixture::new(label, layout);
    attach_split(f, &policy)
}

#[path = "split/live.rs"]
mod live;
#[path = "split/replies.rs"]
mod replies;

fn attach_split(
    mut f: ProjectFixture,
    policy: &ProductRoutingReattachPolicy,
) -> (ProjectFixture, SessionRoutingSplit) {
    let mut routes = policy.rebuild_plugins().unwrap();
    replies::observe(&mut routes);
    let processors =
        processors_for_routes(routes.plugins, routes.out_of_process, routes.boundaries).unwrap();
    let config = product_engine_config(f.root.path().join("project/media"));
    let mut split = finish_split_composition(&mut f.app, config, processors);
    let session = f.app.workspace().session();
    split.control.on_project_revision_for_owner(
        session.project(),
        session.revision(),
        &session.controller().baseline_identity(),
    );
    (f, split)
}

#[test]
#[ignore = "requires current-lock real VST3 runner and stateful_single"]
fn real_split_callback_remains_playable_while_stopped_adoption_is_refused() {
    let (
        mut f,
        SessionRoutingSplit {
            control,
            mut callback,
        },
    ) = split_fixture("split", PresetLayout::Single);
    let session = f.app.workspace().session();
    let device = control.device_input().unwrap();
    let blocks = PRESET_SPAN / PRESET_BLOCK;
    assert!(control.pump_prefetch() > 0);
    let mut pcm = std::array::from_fn(|_| vec![0.0_f32; PRESET_SPAN * 2]);
    let project = session.project().clone();
    let lease = session.controller().revision_lease();
    f.app.transport_set(true);
    let completed = AtomicUsize::new(0);
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    let (generation, token) = std::thread::scope(|scope| {
        let progress = &completed;
        let planes = &mut pcm;
        let (ready, next) = channel();

        let thread = scope.spawn(move || {
            // RF snapshot readers need one plan read on the callback
            // thread during setup. No audio is processed or discarded.
            drop(callback.rt().output_reader(device).unwrap());
            for block in 0..2 * blocks {
                measured_block(&mut callback, device, planes, block);
                progress.store(block + 1, Ordering::Release);
                next.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            callback
        });

        for block in 0..blocks {
            wait_for(|| completed.load(Ordering::Acquire) > block);
            await_split_submit(&control, &host.borrow());
            let _ = control.pump_prefetch();
            ready.send(()).unwrap();
        }
        let graph = control.poll_activation().unwrap();
        let generation = graph.observed_active_generation.unwrap();
        let [endpoint] = control.plugin_state_handles(generation)[..] else {
            panic!("expected the active split attachment");
        };
        let token = control.control_endpoint_detach_token(f.processor).unwrap();
        let preview = f.select();
        // Neither a fresh playing instance with no verified predecessor
        // nor a stopped split session may issue a preparatory host command.
        let held = host.borrow_mut();
        wait_for(|| completed.load(Ordering::Acquire) > blocks);
        await_submit(&held, endpoint.handle, (blocks + 1) as u64);
        ready.send(()).unwrap();
        assert!(matches!(
            f.apply(&preview),
            Err(Vst3PresetApplyError::UnsupportedBoundary)
        ));
        f.app.transport_set(false);
        assert!(matches!(
            f.apply(&preview),
            Err(Vst3PresetApplyError::UnsupportedBoundary)
        ));
        // At most one block was already in progress at refusal.
        let before = completed.load(Ordering::Acquire);
        for block in blocks + 1..2 * blocks {
            wait_for(|| completed.load(Ordering::Acquire) > block);
            await_submit(&held, endpoint.handle, (block + 1) as u64);
            ready.send(()).unwrap();
        }
        assert!(completed.load(Ordering::Acquire) >= before + 2);
        let _callback = thread.join().unwrap();
        assert_eq!(
            held.lifecycle_state(endpoint.handle),
            Some(LifecycleState::Processing)
        );
        (generation, token)
    });
    assert!(lease.is_live());
    assert_eq!(f.app.workspace().session().project(), &project);
    assert_split_output(&mut f, &control, generation, token, &pcm, PRESET_SPAN * 2);
}

fn assert_split_output(
    f: &mut ProjectFixture,
    control: &SessionRoutingControl,
    generation: u64,
    token: EndpointDetachToken,
    pcm: &[Vec<f32>; 2],
    frames: usize,
) {
    assert_eq!(control.rt_status().active_generation, generation);
    assert_eq!(
        control.control_endpoint_detach_token(f.processor),
        Some(token)
    );
    f.app.drain_control_reports();
    let outcomes = f.app.last_control_drain().process_outcomes;
    assert_eq!(outcomes.outcomes.len(), frames / PRESET_BLOCK);
    for (block, observation) in outcomes.outcomes.iter().enumerate() {
        assert_eq!(observation.endpoint_detach_token, Some(token));
        assert_eq!(observation.generation, generation);
        assert_eq!(
            usize::try_from(observation.report.frames).unwrap(),
            PRESET_BLOCK
        );
        assert_eq!(observation.report.start, (block * PRESET_BLOCK) as u64);
        assert_eq!(
            observation.report.provenance,
            if block < PRESET_LOOKAHEAD {
                ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup)
            } else {
                ProcessOutcomeProvenance::Observed
            }
        );
    }
    assert_preset_pcm(pcm, frames, 0, 0, 1.0);
}

fn await_split_submit(control: &SessionRoutingControl, host: &PluginHost) {
    let generation = control.rt_status().active_generation;
    let [endpoint] = control.plugin_state_handles(generation)[..] else {
        panic!("expected one active child")
    };
    settle_before_readback(host, endpoint.handle);
}

fn measured_block(
    callback: &mut crate::SessionRoutingCallback,
    device: synvelis_player::PortId,
    pcm: &mut [Vec<f32>; 2],
    block: usize,
) {
    measured_span(callback, device, pcm, block * PRESET_BLOCK, PRESET_BLOCK);
}

fn measured_span(
    callback: &mut crate::SessionRoutingCallback,
    device: synvelis_player::PortId,
    pcm: &mut [Vec<f32>; 2],
    start: usize,
    frames: usize,
) {
    let info = allocation_counter::measure(|| {
        callback.process(frames).unwrap();
        let output = callback.rt().output_reader(device).unwrap();
        for (channel, plane) in pcm.iter_mut().enumerate() {
            plane[start..start + frames]
                .copy_from_slice(&output.data.channel(channel).unwrap()[..frames]);
        }
    });
    assert_eq!(
        (info.count_total, info.count_current),
        (0, 0),
        "frame {start}"
    );
}

#[test]
#[ignore = "requires current-lock real VST3 runner and stateful_single"]
fn real_split_single_checks_an_unpublished_preset_graph() {
    check_split_graph(PresetLayout::Single, None);
}

#[test]
#[ignore = "requires current-lock real VST3 runner and gated stateful"]
fn real_split_distributed_keeps_playing_during_restore_and_rejection() {
    super::gates::with_state_gate("split", "restore", |dir| {
        std::fs::write(dir.join("process-armed"), b"").unwrap();
        check_split_graph(PresetLayout::Distributed, Some(dir));
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attempt {
    InvalidState,
    Valid,
    CorruptDuringRestore,
}

type PumpAttempt = Option<(Attempt, Vec<LivenessProbe>)>;

fn staged_states(f: &ProjectFixture, gain: f64) -> (PluginPresetStateRef, PluginPresetStateRef) {
    let project = f.app.workspace().session().project();
    let mut store = f.app.store.as_ref().unwrap().plugin_state_store().unwrap();
    let (_, artifact) = artifact_receipt("SYNVELIS_PRESET_VST3_ARTIFACT");
    let target = Vst3PresetStateTarget {
        project_id: project.project_id,
        processor: f.processor,
        instance: f.selected,
        plugin: project.plugin_instances.instances[&f.processor]
            .plugin
            .clone(),
        artifact_digest: format!("sha256:{}", artifact.as_str()).parse().unwrap(),
        class_id: PresetClassId::from_native_descriptor_id(f.entry.descriptor.id)
            .unwrap()
            .0,
        layout: match f.layout {
            PresetLayout::Single => Vst3PresetStateLayout::Single,
            PresetLayout::Distributed => Vst3PresetStateLayout::Distributed,
            _ => unreachable!(),
        },
    };
    let mut blob = preset_blob(f.layout, gain);
    let good = PluginPresetStateRef::stage(&mut store, target.clone(), &blob).unwrap();
    *blob.last_mut().unwrap() ^= 1;
    let bad = PluginPresetStateRef::stage(&mut store, target, &blob).unwrap();
    (good, bad)
}

fn verify_check(
    result: Result<crate::vstpreset::Vst3PresetGraphCheck, Vst3PresetApplyError>,
    case: Attempt,
    control: &crate::SessionRoutingControl,
    generation: u64,
    layout: PresetLayout,
) {
    match case {
        Attempt::InvalidState => assert!(
            matches!(
                &result,
                Err(Vst3PresetApplyError::GraphPreparation(
                    synvelis_project::RoutingFault::PluginUnavailable
                ))
            ),
            "{result:?}"
        ),
        Attempt::Valid => {
            let report = result.unwrap();
            assert_eq!(
                report.digest,
                synvelis_project::ContentDigest::sha256(&preset_blob(layout, 0.5))
            );
            assert_eq!(report.active_generation, generation);
            assert!(report.discarded_generation > generation);
            assert!(
                control
                    .plugin_state_handles(report.discarded_generation)
                    .is_empty()
            );
        }
        Attempt::CorruptDuringRestore => {
            assert!(
                matches!(result, Err(Vst3PresetApplyError::Blob(_))),
                "{result:?}"
            );
        }
    }
}

fn split_pump<const RESTORE_BLOCKS: usize>(
    mut callback: crate::SessionRoutingCallback,
    device: synvelis_player::PortId,
    pcm: &mut [Vec<f32>; 2],
    gate: Option<&replies::Restore<'_>>,
    cas_path: &std::path::Path,
    requests: &Receiver<PumpAttempt>,
    completed: &Sender<()>,
) -> crate::SessionRoutingCallback {
    drop(callback.rt().output_reader(device).unwrap());
    let mut block = 0;
    for attempt in requests {
        // Only the Distributed fixture exposes a barrier inside setState.
        let held = gate.filter(|_| attempt.is_some());
        if let Some(gate) = held {
            wait_for(|| std::fs::read(gate.dir.join("armed")).is_ok_and(|data| data == b"restore"));
        }
        let count = if held.is_some() { RESTORE_BLOCKS } else { 1 };
        for i in 0..count {
            let fence = held.filter(|_| count > 1).map(|gate| {
                let probe = &attempt.as_ref().unwrap().1[i];
                assert_eq!(probe.poll(), LivenessProbePoll::Pending);
                (gate, probe)
            });
            measured_block(&mut callback, device, pcm, block);
            block += 1;
            if let Some((gate, probe)) = fence {
                gate.after_callback(block, probe, None);
            }
        }
        if let Some(gate) = held {
            if matches!(attempt, Some((Attempt::CorruptDuringRestore, _))) {
                std::fs::write(cas_path, b"corrupt").unwrap();
            }
            std::fs::write(gate.dir.join("go"), b"").unwrap();
        }
        completed.send(()).unwrap();
    }
    callback
}

fn check_split_graph(layout: PresetLayout, gate: Option<&std::path::Path>) {
    let (mut f, SessionRoutingSplit { control, callback }) = split_fixture("split-graph", layout);
    let (good, bad) = staged_states(&f, 0.5);
    let device = control.device_input().unwrap();
    assert!(control.pump_prefetch() > 0);
    f.app.transport_set(true);
    // Publishing a plan alone has not established an active RT owner.
    let pending = control.receipt().unwrap();
    let synvelis_project::RoutingActivationState::Published { generation, .. } = pending.state
    else {
        panic!("expected a published plan before the first callback")
    };
    let token = control.control_endpoint_detach_token(f.processor).unwrap();
    assert_ne!(control.rt_status().active_generation, generation);
    assert!(matches!(
        f.app.check_live_vst3_preset_graph(
            f.app.workspace().session().revision(),
            generation,
            token,
            &good,
        ),
        Err(Vst3PresetApplyError::SelectionChanged)
    ));
    assert_eq!(control.receipt(), Some(pending));
    let mut cases = vec![(Attempt::InvalidState, &bad), (Attempt::Valid, &good)];
    if gate.is_some() {
        cases.push((Attempt::CorruptDuringRestore, &good));
    }
    let frames = (cases.len() + 2) * 3 * PRESET_BLOCK;
    let cas_path = f
        .root
        .path()
        .join("project/plugin-state/blobs")
        .join(good.digest().to_string().strip_prefix("sha256:").unwrap());
    let mut pcm = std::array::from_fn(|_| vec![0.0_f32; frames]);
    let (generation, token) = std::thread::scope(|scope| {
        let planes = &mut pcm;
        let (progress, completed) = channel();
        let (start, resume) = channel();
        let restore = gate.map(|dir| replies::Restore::new(dir, &control));
        let thread = scope.spawn(move || {
            split_pump::<1>(
                callback,
                device,
                planes,
                restore.as_ref(),
                &cas_path,
                &resume,
                &progress,
            )
        });
        let result = exercise_checks(&f, &control, gate, &cases, &good, &start, &completed);
        drop(start);
        let _callback = thread.join().unwrap();
        assert_eq!(control.non_finite_output_frames(), frames as u64);
        result
    });
    assert_split_output(&mut f, &control, generation, token, &pcm, frames);
}

fn assert_old_state(
    host: &RefCell<PluginHost>,
    handle: PluginHandle,
    layout: PresetLayout,
    gain: f64,
) {
    settle_before_readback(&host.borrow(), handle);
    assert_eq!(
        host.borrow().lifecycle_state(handle),
        Some(LifecycleState::Processing)
    );
    let HostReply::State { bytes } = host
        .borrow_mut()
        .execute(HostCommand::SaveState { handle })
        .unwrap()
    else {
        panic!("old state")
    };
    assert_eq!(bytes, preset_blob(layout, gain));
}

fn exercise_checks(
    f: &ProjectFixture,
    control: &SessionRoutingControl,
    gate: Option<&std::path::Path>,
    cases: &[(Attempt, &PluginPresetStateRef)],
    good: &PluginPresetStateRef,
    start: &Sender<PumpAttempt>,
    completed: &Receiver<()>,
) -> (u64, EndpointDetachToken) {
    let session = f.app.workspace().session();
    let revision = session.revision();
    let project = session.project().clone();
    let history: Vec<_> = session.controller().history_states().cloned().collect();
    let lease = session.controller().revision_lease();
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    let wait = || completed.recv_timeout(Duration::from_secs(30)).unwrap();
    start.send(None).unwrap();
    wait();
    let graph = control.poll_activation().unwrap();
    let generation = graph.observed_active_generation.unwrap();
    let token = control.control_endpoint_detach_token(f.processor).unwrap();
    let [endpoint] = control.plugin_state_handles(generation)[..] else {
        panic!("active attachment")
    };
    let pump = || {
        settle_before_readback(&host.borrow(), endpoint.handle);
        let _ = control.pump_prefetch();
        start.send(None).unwrap();
        wait();
    };
    pump();
    pump();
    let foreign = EndpointDetachToken::from_parts(
        token.host_run() ^ 1,
        token.slot(),
        token.instance_generation(),
        token.attach_sequence(),
    );
    let stale = synvelis_project::ProjectRevision(revision.0 - 1);
    for (base, graph, attach) in [
        (stale, generation, token),
        (revision, generation + 1, token),
        (revision, generation, foreign),
    ] {
        assert!(matches!(
            f.app
                .check_live_vst3_preset_graph(base, graph, attach, good),
            Err(Vst3PresetApplyError::SelectionChanged)
        ));
    }
    assert_eq!(
        control.non_finite_output_frames(),
        (3 * PRESET_BLOCK) as u64
    );
    for (attempt, (case, state)) in cases.iter().copied().enumerate() {
        settle_before_readback(&host.borrow(), endpoint.handle);
        if let Some(dir) = gate {
            if dir.join("armed").exists() {
                std::fs::remove_file(dir.join("armed")).unwrap();
            }
            std::fs::remove_file(dir.join("go")).unwrap();
        }
        start.send(Some((case, Vec::new()))).unwrap();
        verify_check(
            f.app
                .check_live_vst3_preset_graph(revision, generation, token, state),
            case,
            control,
            generation,
            f.layout,
        );
        wait();
        pump();
        pump();
        assert_eq!(
            control.non_finite_output_frames(),
            ((attempt + 2) * 3 * PRESET_BLOCK) as u64
        );
        assert_eq!(control.receipt(), Some(graph.clone()));
        assert_eq!(
            control.control_endpoint_detach_token(f.processor),
            Some(token)
        );
        assert!(lease.is_live());
        assert_eq!(session.project(), &project);
        assert_eq!(session.revision(), revision);
        assert!(session.controller().history_states().eq(&history));
        assert_old_state(&host, endpoint.handle, f.layout, 1.0);
    }
    for _ in 0..3 {
        pump();
    }
    (generation, token)
}

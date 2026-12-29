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
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_split_calls_wait_for_the_frame_horizon() {
    use synvelis_player::PresetAudioReadiness;
    let mut r = Replacement::publish(PresetLayout::Single);
    let SessionRoutingSplit { control, callback } = &mut r.split;
    let device = control.device_input().unwrap();
    let generation = r.next.graph_generation;
    let split = 73;
    let mut pcm = std::array::from_fn(|_| vec![f32::NAN; 3 * PRESET_BLOCK]);
    let mut start = 0;
    for (ordinal, frames) in [split, PRESET_BLOCK - split]
        .into_iter()
        .cycle()
        .take(6)
        .enumerate()
    {
        let _ = control.pump_prefetch();
        measured_span(callback, device, &mut pcm, start, frames);
        assert!(control.collect() > 0);
        assert_eq!(control.rt_status().fault_flags, 0);
        await_submit(&r.host.borrow(), r.handle, ordinal as u64 + 1);
        r.f.app.drain_control_reports();
        let drain = r.f.app.last_control_drain().process_outcomes;
        let [outcome] = drain.outcomes.as_slice() else {
            panic!("{drain:?}")
        };
        assert_eq!(outcome.generation, generation);
        let call = outcome.report;
        assert_eq!((call.start, call.frames as usize), (start as u64, frames));
        let receipt = control.poll_activation().unwrap();
        let audio = control.preset_audio_readiness(generation, r.f.processor);
        eprintln!(
            "split call {ordinal} {call:?}, audio {audio:?}, activation {:?}",
            receipt.state
        );
        if ordinal < 4 {
            assert_eq!(
                call.provenance,
                ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup)
            );
            assert_eq!(audio, Some(PresetAudioReadiness::Pending));
            assert_eq!(receipt.state, r.published.graph.state);
            assert_eq!(receipt.last_good_generation, Some(r.old.graph_generation));
            assert_undo_pending(&mut r.f.app);
        } else {
            assert_eq!(call.provenance, ProcessOutcomeProvenance::Observed);
            let Some(PresetAudioReadiness::Observed(first)) = audio else {
                panic!("{audio:?}")
            };
            assert_eq!((first.start, first.frames as usize), (512, split));
            assert_eq!(receipt.frames_observed, 512 + split as u64);
            assert_eq!(receipt.last_good_generation, Some(generation));
            assert!(
                matches!(receipt.state, RoutingActivationState::Active { generation: g, .. } if g == generation)
            );
        }
        start += frames;
    }
    assert_preset_pcm(&pcm, start, PRESET_SPAN, PRESET_SPAN, 0.25);
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with reply gate"]
fn rt_live_split_calls_cannot_use_a_reply_the_host_has_not_processed() {
    use synvelis_player::{PresetAudioReadiness, PresetOutputFailure};
    with_state_gate("split-late", "restore", |dir| {
        replies::enable(dir);
        fs::write(dir.join("process-armed"), b"").unwrap();
        let mut r = Replacement::publish(PresetLayout::Distributed);
        let SessionRoutingSplit { control, callback } = &mut r.split;
        let device = control.device_input().unwrap();
        let mut pcm = std::array::from_fn(|_| vec![f32::NAN; 512 + 73]);
        let mut pump = |start, frames| {
            let _ = control.pump_prefetch();
            measured_span(callback, device, &mut pcm, start, frames);
            assert!(control.collect() > 0);
            assert_eq!(control.rt_status().fault_flags, 0);
        };
        pump(0, 73);
        await_submit(&r.host.borrow(), r.handle, 1);
        pump(73, 183);
        await_staged(&mut r.host.borrow_mut(), r.handle, 2);
        // The third actual BlockDone is already in the fixture log, but
        // its completion and the following Scan reply cannot reach the SDK.
        let probes = replies::arm(dir, &mut r.host.borrow_mut(), r.handle, 1);
        let hold = dir.join("hold-audio");
        fs::write(&hold, b"").unwrap();
        pump(256, 73);
        wait_for(|| dir.join("audio-held").exists());
        pump(329, 183);
        assert_eq!(
            control.poll_activation().unwrap().state,
            r.published.graph.state
        );
        pump(512, 73);
        assert_silent(&pcm);
        let audio = r.host.borrow().audio_counters(r.handle).unwrap();
        assert_eq!(
            (
                audio.submitted_blocks,
                audio.completed_blocks,
                audio.dropped_submits
            ),
            (5, 2, 0)
        );
        assert_eq!(probes[0].poll(), LivenessProbePoll::Pending);
        let failed = control.poll_activation().unwrap();
        assert_eq!(failed.fault, Some(RoutingFault::PresetOutputUnavailable));
        assert_eq!(failed.last_good_generation, Some(r.old.graph_generation));
        let Some(PresetAudioReadiness::Failed(PresetOutputFailure::Outcome(missed))) =
            control.preset_audio_readiness(r.next.graph_generation, r.f.processor)
        else {
            panic!("missing output evidence")
        };
        assert_eq!((missed.start, missed.frames), (512, 73));
        assert_eq!(
            missed.provenance,
            ProcessOutcomeProvenance::Unobservable(
                ruviform_plugin_host::ProcessOutcomeUnobservability::Missing
            )
        );
        fs::remove_file(hold).unwrap();
        wait_for(|| probes[0].poll() == LivenessProbePoll::Answered);
        await_staged(&mut r.host.borrow_mut(), r.handle, 5);
        assert_eq!(control.poll_activation(), Some(failed));
        eprintln!("held split output {missed:?}, pending at 2/5, acknowledged at 5/5");
        r.assert_committed();
    });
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
        assert_silent(&measure_unanswered(&mut r.split, 1));
        wait_for(|| armed.is_file());
        assert_eq!((read().submitted_blocks, read().completed_blocks), (1, 0));
        assert_eq!(
            r.host.borrow().lifecycle_state(r.handle),
            Some(LifecycleState::Processing)
        );
        let control = r.split.control.clone();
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
        assert_eq!(control.poll_activation(), Some(pending));
        for block in 1..=PRESET_LOOKAHEAD {
            let pcm = measure(&r.f, &mut r.split, 1);
            assert_preset_pcm(
                &pcm,
                PRESET_BLOCK,
                PRESET_SPAN,
                PRESET_SPAN + block * PRESET_BLOCK,
                0.25,
            );
            if block < PRESET_LOOKAHEAD {
                let still = control.poll_activation().unwrap();
                assert_eq!(still.state, r.published.graph.state);
                assert_eq!(still.last_good_generation, Some(r.old.graph_generation));
                assert_undo_pending(&mut r.f.app);
            }
        }
        let active = control.poll_activation().unwrap();
        assert!(
            matches!(active.state, RoutingActivationState::Active { generation, .. }
            if generation == r.next.graph_generation)
        );
        assert_eq!(active.last_good_generation, Some(r.next.graph_generation));
        let due = (PRESET_LOOKAHEAD + 1) * PRESET_BLOCK;
        assert_eq!(active.frames_observed, due as u64);
        assert_first_output(control.preset_audio_readiness(r.next.graph_generation, r.f.processor));
        r.f.app.drain_control_reports();
        let reported = r.f.app.last_control_drain().process_outcomes;
        assert_eq!(reported.outcomes.len(), PRESET_LOOKAHEAD + 1);
        assert_eq!(
            reported.outcomes.last().unwrap().report.provenance,
            ProcessOutcomeProvenance::Observed
        );
        r.f.app.drain_control_reports();
        assert!(
            r.f.app
                .last_control_drain()
                .process_outcomes
                .outcomes
                .is_empty()
        );
        assert_preset_pcm(
            &measure(&r.f, &mut r.split, BLOCKS - PRESET_LOOKAHEAD - 1),
            PRESET_SPAN - due,
            PRESET_SPAN,
            PRESET_SPAN + due,
            0.25,
        );
        assert_eq!(r.f.app.op_project_undo().unwrap()["undone"], true);
    });
}

fn miss_first_output(dir: &Path) -> Replacement {
    let armed = dir.join("process-armed");
    fs::write(&armed, b"").unwrap();
    let mut r = Replacement::publish(PresetLayout::Distributed);
    fs::remove_file(&armed).unwrap();
    let read = || r.host.borrow().audio_counters(r.handle).unwrap();
    assert_eq!(r.fast_control(), FastControlOutcome::Queued { depth: 1 });
    assert_silent(&measure_unanswered(&mut r.split, 1));
    wait_for(|| armed.is_file());
    assert_silent(&measure_unanswered(&mut r.split, PRESET_LOOKAHEAD));
    let calls = PRESET_LOOKAHEAD as u64 + 1;
    assert_eq!(
        (read().submitted_blocks, read().completed_blocks),
        (calls, 0)
    );
    r
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with process gate"]
fn rt_live_missing_output_fails_before_reply_or_ordinary_drain() {
    use ruviform_plugin_host::ProcessOutcomeUnobservability;
    use synvelis_player::{PresetAudioReadiness, PresetOutputFailure};
    with_state_gate("missing-on-poll", "restore", |dir| {
        let mut r = miss_first_output(dir);
        let control = &r.split.control;
        let receipt = control.poll_activation().unwrap();
        assert_eq!(receipt.fault, Some(RoutingFault::PresetOutputUnavailable));
        assert_eq!(receipt.last_good_generation, Some(r.old.graph_generation));
        assert_eq!(
            r.host
                .borrow()
                .audio_counters(r.handle)
                .unwrap()
                .completed_blocks,
            0
        );
        let Some(PresetAudioReadiness::Failed(PresetOutputFailure::Outcome(report))) =
            control.preset_audio_readiness(r.next.graph_generation, r.f.processor)
        else {
            panic!("no evidence retained after revocation")
        };
        assert_eq!(report.start, (PRESET_LOOKAHEAD * PRESET_BLOCK) as u64);
        assert_eq!(report.frames as usize, PRESET_BLOCK);
        assert_eq!(
            report.provenance,
            ProcessOutcomeProvenance::Unobservable(ProcessOutcomeUnobservability::Missing)
        );
        fs::write(dir.join("process-go"), b"").unwrap();
        await_submit(&r.host.borrow(), r.handle, PRESET_LOOKAHEAD as u64 + 1);
        assert_eq!(control.poll_activation(), Some(receipt));
        r.assert_revoked_for(
            &r.tick(),
            &[&r.write],
            &synvelis_player::FastControlDiscardReason::PresetOutputUnavailable,
        );
        r.assert_revoked(&r.tick(), &[]);
        r.assert_committed();
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with process gate"]
fn rt_live_late_reply_cannot_repair_a_missing_first_output() {
    use ruviform_plugin_host::ProcessOutcomeUnobservability;
    with_state_gate("late-reply", "restore", |dir| {
        let mut r = miss_first_output(dir);
        let read = || r.host.borrow().audio_counters(r.handle).unwrap();
        let calls = PRESET_LOOKAHEAD as u64 + 1;
        fs::write(dir.join("process-go"), b"").unwrap();
        wait_for(|| read().completed_blocks == calls);
        assert_eq!(read().child_rejected_completions, 0);
        r.f.app.drain_control_reports();
        let drain = r.f.app.last_control_drain().process_outcomes;
        assert_eq!(drain.outcomes.len(), PRESET_LOOKAHEAD + 1);
        for (block, observation) in drain.outcomes.iter().enumerate() {
            assert_eq!(observation.generation, r.next.graph_generation);
            assert_eq!(observation.report.start, (block * PRESET_BLOCK) as u64);
            assert_eq!(observation.report.frames as usize, PRESET_BLOCK);
            assert_eq!(
                observation.report.provenance,
                if block < PRESET_LOOKAHEAD {
                    ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup)
                } else {
                    ProcessOutcomeProvenance::Unobservable(ProcessOutcomeUnobservability::Missing)
                }
            );
        }
        let receipt = r.split.control.poll_activation().unwrap();
        eprintln!(
            "first due {:?}, late completions {}, activation {:?}, last good {:?}",
            drain.outcomes.last().unwrap().report,
            read().completed_blocks,
            receipt.state,
            receipt.last_good_generation
        );
        assert_eq!(
            receipt.state,
            RoutingActivationState::Failed {
                fault: RoutingFault::PresetOutputUnavailable,
                last_good_generation: Some(r.old.graph_generation)
            }
        );
        assert_eq!(receipt.fault, Some(RoutingFault::PresetOutputUnavailable));
        assert_eq!(
            r.split
                .control
                .preset_audio_readiness(r.next.graph_generation, r.f.processor),
            Some(synvelis_player::PresetAudioReadiness::Failed(
                synvelis_player::PresetOutputFailure::Outcome(
                    drain.outcomes.last().unwrap().report
                )
            ))
        );
        assert_eq!(receipt.last_good_generation, Some(r.old.graph_generation));
        assert_eq!(
            receipt.observed_active_generation,
            Some(r.next.graph_generation)
        );
        assert_eq!(r.split.control.poll_activation(), Some(receipt));
        r.assert_revoked_for(
            &r.tick(),
            &[&r.write],
            &synvelis_player::FastControlDiscardReason::PresetOutputUnavailable,
        );
        r.assert_revoked(&r.tick(), &[]);
        assert_sticky_after_late_replies(&mut r);
        r.assert_committed();
    });
}

fn assert_sticky_after_late_replies(r: &mut Replacement) {
    let calls = PRESET_LOOKAHEAD + 1;
    let due = calls * PRESET_BLOCK;
    r.assert_failed_with(
        r.next.graph_generation,
        r.old.graph_generation,
        due,
        RoutingFault::PresetOutputUnavailable,
    );
    // L1 tries to submit before draining late results. Block 3 still
    // finds block 0's slot occupied, then renders the queued block 1.
    let recovered = measure_with(&mut r.split, 1, |_| {
        let audio = r.host.borrow().audio_counters(r.handle).unwrap();
        assert_eq!(audio.submitted_blocks, calls as u64);
        assert_eq!(audio.completed_blocks, calls as u64);
        assert_eq!(audio.dropped_submits, 1);
        assert_eq!(audio.dropped_submits_slot_busy, 1);
        assert_eq!(audio.dropped_submits_chan_full, 0);
        assert_eq!(audio.results_dropped, 0);
        eprintln!("after the missed horizon {audio:?}");
    });
    assert_preset_pcm(
        &recovered,
        PRESET_BLOCK,
        PRESET_SPAN,
        PRESET_SPAN + due,
        0.25,
    );
    r.assert_failed_with(
        r.next.graph_generation,
        r.old.graph_generation,
        due,
        RoutingFault::PresetOutputUnavailable,
    );
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_graph_activation_alone_cannot_qualify_a_preset_source() {
    let (mut f, mut split) = live_fixture(PresetLayout::Single, true);
    let device = split.control.device_input().unwrap();
    drop(split.callback.rt().output_reader(device).unwrap());
    assert_silent(&measure(&f, &mut split, 1));
    let active = split.control.poll_activation().unwrap();
    let generation = active.observed_active_generation.unwrap();
    assert!(matches!(
        active.state,
        RoutingActivationState::Active { .. }
    ));
    assert_eq!(
        split
            .control
            .preset_audio_readiness(generation, f.processor),
        Some(synvelis_player::PresetAudioReadiness::Pending)
    );
    let preview = f.select();
    let lease = f.app.workspace().session().controller().revision_lease();
    let error = f.apply(&preview).unwrap_err();
    assert!(
        matches!(&error, Vst3PresetApplyError::Publication(message) if message.contains("PresetOutputUnavailable")),
        "{error:?}"
    );
    assert!(lease.is_live());
    assert_eq!(split.control.poll_activation(), Some(active));
    assert_preset_pcm(
        &measure(&f, &mut split, BLOCKS - 1),
        PRESET_SPAN - PRESET_BLOCK,
        0,
        PRESET_BLOCK,
        0.5,
    );
    assert_first_output(
        split
            .control
            .preset_audio_readiness(generation, f.processor),
    );
    let next = f.apply(&preview).unwrap();
    assert_ne!(next.graph.published_generation, Some(generation));
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with process gate"]
fn rt_live_reopen_reports_missing_audio_independently_of_graph_activation() {
    use ruviform_plugin_host::ProcessOutcomeUnobservability;
    use synvelis_player::{PresetAudioReadiness, PresetOutputFailure};

    with_state_gate("reopen-late", "restore", |dir| {
        let armed = dir.join("process-armed");
        fs::write(&armed, b"").unwrap();
        let (mut f, split) = playing(PresetLayout::Distributed);
        split.control.poll_activation().unwrap();
        f.app.transport_set(false);
        f.app.project_save().unwrap();
        let digest = saved_ref_digest(&f.app, f.processor);
        drop(split);
        f.app
            .project_open(f.root.path().join("project").to_str().unwrap())
            .unwrap();
        assert_eq!(saved_ref_digest(&f.app, f.processor), digest);

        let engine = f.app.routing_engine.clone().unwrap();
        let generation = engine.receipt().unwrap().published_generation.unwrap();
        let handle = engine.plugin_state_handles(generation)[0].handle;
        let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
        let readiness = || engine.preset_audio_readiness(generation, f.processor);
        assert_eq!(readiness(), None);
        fs::remove_file(&armed).unwrap();
        for block in 0..=PRESET_LOOKAHEAD {
            let step = engine.run(1, PumpPolicy::Every(1)).unwrap();
            assert_eq!(step.frames, PRESET_BLOCK as u64);
            assert!(step.pcm.iter().flatten().all(|s| s.to_bits() == 0));
            if block == 0 {
                wait_for(|| armed.is_file());
            }
            assert!(
                matches!(engine.receipt().unwrap().state, RoutingActivationState::Active {generation: g, ..} if g == generation)
            );
            if block < PRESET_LOOKAHEAD {
                assert_eq!(readiness(), Some(PresetAudioReadiness::Pending));
            }
        }
        let due = PRESET_LOOKAHEAD as u64 + 1;
        let counters = host.borrow().audio_counters(handle).unwrap();
        assert_eq!(
            (counters.submitted_blocks, counters.completed_blocks),
            (due, 0)
        );
        let Some(PresetAudioReadiness::Failed(PresetOutputFailure::Outcome(missed))) = readiness()
        else {
            panic!("absent first render was not exposed: {:?}", readiness())
        };
        assert_eq!(missed.start, (PRESET_LOOKAHEAD * PRESET_BLOCK) as u64);
        assert_eq!(missed.frames as usize, PRESET_BLOCK);
        assert_eq!(
            missed.provenance,
            ProcessOutcomeProvenance::Unobservable(ProcessOutcomeUnobservability::Missing)
        );
        fs::write(dir.join("process-go"), b"").unwrap();
        await_submit(&host.borrow(), handle, due);
        let expected = Some(PresetAudioReadiness::Failed(PresetOutputFailure::Outcome(
            missed,
        )));
        assert_eq!(readiness(), expected);
        f.app.drain_control_reports();
        let reported = f.app.last_control_drain().process_outcomes;
        assert_eq!(reported.outcomes.len(), PRESET_LOOKAHEAD + 1);
        assert_eq!(reported.outcomes.last().unwrap().report, missed);
        f.app.drain_control_reports();
        assert!(
            f.app
                .last_control_drain()
                .process_outcomes
                .outcomes
                .is_empty()
        );
        assert_eq!(readiness(), expected);
        eprintln!(
            "reopened graph {:?}, audio {expected:?}",
            engine.receipt().unwrap().state
        );
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with process gate"]
fn rt_live_exit_before_mirror_convergence_cannot_confirm_the_replacement() {
    with_state_gate("early-exit", "restore", |dir| {
        let armed = dir.join("process-armed");
        fs::write(&armed, b"").unwrap();
        let gate = replies::delay_exit(dir);
        let mut r = Replacement::publish_after(PresetLayout::Distributed, || {
            fs::write(gate.join("arm"), b"").unwrap();
        });
        fs::remove_file(&armed).unwrap();
        assert_eq!(r.fast_control(), FastControlOutcome::Queued { depth: 1 });
        assert_eq!(
            r.host.borrow().runner_sharing(r.handle),
            Ok(RunnerSharing::Dedicated)
        );
        // The gate kills and waits for the real replacement, retaining the
        // pipes until release. Observe the live SDK mirror and counters.
        fs::write(gate.join("kill"), b"").unwrap();
        wait_for(|| {
            fs::read_to_string(gate.join("killed"))
                .ok()
                .and_then(|s| s.parse::<i32>().ok())
                .is_some_and(|code| code != 0)
        });
        assert_silent(&measure_unanswered(&mut r.split, 1));
        let control = &r.split.control;
        let pending = control.poll_activation().unwrap();
        let counters = r.host.borrow().audio_counters(r.handle).unwrap();
        assert_eq!(
            (counters.submitted_blocks, counters.completed_blocks),
            (1, 0)
        );
        assert_eq!(counters.terminal_inflight_abandoned, 0);
        eprintln!("runner exited before EOF {counters:?}");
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
        assert_eq!(
            r.host.borrow().lifecycle_state(r.handle),
            Some(LifecycleState::Processing)
        );
        fs::write(gate.join("release"), b"").unwrap();
        wait_for(|| r.host.borrow().lifecycle_state(r.handle) == Some(LifecycleState::Failed));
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
        &measure(&f, &mut split, BLOCKS),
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

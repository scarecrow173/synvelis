//! A genuine `BlockDone` delayed on the way to the SDK after Active.
//! The runner stays Processing. Compare delivery just before and after
//! the same frame deadline, without depending on scheduling or sleeps.
use super::*;
use crate::composition::preset_candidate_tests::transport::gates::with_state_gate;
use ruviform_plugin_host::ProcessOutcomeUnobservability;
use std::{fs, path::Path};
use synvelis_player::{FastControlDiscardReason, PresetAudioReadiness, PresetOutputFailure};

const DUE: usize = BLOCKS + PRESET_LOOKAHEAD;
const MISSING: ProcessOutcomeProvenance =
    ProcessOutcomeProvenance::Unobservable(ProcessOutcomeUnobservability::Missing);

fn drain_due(r: &mut Replacement, expected: &[ProcessOutcomeProvenance]) {
    r.f.app.drain_control_reports();
    let drain = r.f.app.last_control_drain().process_outcomes;
    assert_eq!(drain.outcomes.len(), expected.len());
    for (offset, (entry, provenance)) in drain.outcomes.iter().zip(expected).enumerate() {
        assert_eq!(entry.generation, r.next.graph_generation);
        assert_eq!(entry.processor, r.f.processor);
        assert_eq!(entry.report.start, ((DUE + offset) * PRESET_BLOCK) as u64);
        assert_eq!(entry.report.frames as usize, PRESET_BLOCK);
        assert_eq!(entry.report.provenance, *provenance);
        eprintln!(
            "active output {:?}, generation {}",
            entry.report, entry.generation
        );
    }
    r.f.app.drain_control_reports();
    assert!(
        r.f.app
            .last_control_drain()
            .process_outcomes
            .outcomes
            .is_empty()
    );
}

fn activate_and_drain(r: &mut Replacement) -> synvelis_project::RoutingActivationReceipt {
    assert_preset_pcm(
        &measure(&r.f, &mut r.split, BLOCKS),
        PRESET_SPAN,
        PRESET_SPAN,
        PRESET_SPAN,
        0.25,
    );
    await_staged(&mut r.host.borrow_mut(), r.handle, BLOCKS as u64);
    let active = r.split.control.poll_activation().unwrap();
    let next = r.next.graph_generation;
    assert!(
        matches!(active.state, RoutingActivationState::Active { generation, .. } if generation == next)
    );
    assert_eq!(active.last_good_generation, Some(next));
    assert_eq!(active.frames_observed, PRESET_SPAN as u64);
    assert_first_output(r.split.control.preset_audio_readiness(next, r.f.processor));
    assert_eq!(r.host.borrow().lifecycle_state(r.old_handle), None);
    r.f.app.drain_control_reports();
    assert_eq!(
        r.f.app.last_control_drain().process_outcomes.outcomes.len(),
        BLOCKS
    );
    active
}

fn hold_after_activation(dir: &Path, layout: PresetLayout) -> Replacement {
    replies::enable(dir);
    fs::write(dir.join("process-armed"), b"").unwrap();
    let mut r = Replacement::publish(layout);
    assert_eq!(r.fast_control(), FastControlOutcome::Queued { depth: 1 });
    let active = activate_and_drain(&mut r);
    let next = r.next.graph_generation;
    fs::write(dir.join("hold-audio"), b"").unwrap();
    for block in BLOCKS..DUE {
        let pcm = measure_unanswered(&mut r.split, 1);
        wait_for(|| dir.join("audio-held").is_file());
        assert_preset_pcm(
            &pcm,
            PRESET_BLOCK,
            PRESET_SPAN,
            PRESET_SPAN + block * PRESET_BLOCK,
            0.25,
        );
        assert_eq!(r.split.control.poll_activation(), Some(active.clone()));
    }
    // Only drain physical reports here. The full app drain also issues a
    // command to the same runner, whose replies are intentionally held.
    let active_generation = r.split.control.rt_status().active_generation;
    let reports = r
        .split
        .control
        .with_control_dispatch(|dispatch| {
            dispatch.drain_process_outcomes(next, Some(active_generation))
        })
        .unwrap();
    assert_eq!(reports.outcomes.len(), PRESET_LOOKAHEAD);
    for (block, entry) in (BLOCKS..DUE).zip(reports.outcomes) {
        assert_eq!(entry.generation, next);
        assert_eq!(entry.report.start, (block * PRESET_BLOCK) as u64);
        assert_eq!(entry.report.provenance, ProcessOutcomeProvenance::Observed);
    }
    assert_held(&r, DUE);
    r
}

fn assert_held(r: &Replacement, submitted: usize) {
    let host = r.host.borrow();
    let audio = host.audio_counters(r.handle).unwrap();
    assert_eq!(
        host.lifecycle_state(r.handle),
        Some(LifecycleState::Processing)
    );
    assert_eq!(
        (
            audio.submitted_blocks,
            audio.completed_blocks,
            audio.dropped_submits
        ),
        (submitted as u64, BLOCKS as u64, 0)
    );
}

fn miss_deadline(r: &mut Replacement) {
    let fallback = measure_unanswered(&mut r.split, 1);
    assert_held(r, DUE + 1);
    // Unlike a missing first render, L1 now has a last output. It repeats
    // that entire span instead of producing the next quarter-gain span.
    assert_preset_pcm(
        &fallback,
        PRESET_BLOCK,
        PRESET_SPAN,
        PRESET_SPAN + (DUE - 1) * PRESET_BLOCK,
        0.25,
    );
}

fn release(dir: &Path, r: &Replacement, submitted: usize) {
    fs::remove_file(dir.join("hold-audio")).unwrap();
    await_staged(&mut r.host.borrow_mut(), r.handle, submitted as u64);
    eprintln!("host acknowledged {submitted}/{submitted} with child still Processing");
    assert_eq!(
        r.host.borrow().lifecycle_state(r.handle),
        Some(LifecycleState::Processing)
    );
}

fn after_late_reply(dir: &Path, layout: PresetLayout) -> Replacement {
    let mut r = hold_after_activation(dir, layout);
    miss_deadline(&mut r);
    release(dir, &r, DUE + 1);
    r
}

fn assert_lost_output(r: &mut Replacement) {
    let next = r.next.graph_generation;
    let receipt = r.split.control.poll_activation().unwrap();
    let audio = r.split.control.preset_audio_readiness(next, r.f.processor);
    eprintln!("after deadline {:?}, retained {audio:?}", receipt.state);
    let Some(PresetAudioReadiness::Failed(PresetOutputFailure::Outcome(call))) = audio else {
        panic!("missing physical failure evidence")
    };
    assert_eq!(
        (call.start, call.frames as usize),
        ((DUE * PRESET_BLOCK) as u64, PRESET_BLOCK)
    );
    assert_eq!(call.provenance, MISSING);
    r.assert_failed_with(
        next,
        next,
        PRESET_SPAN,
        RoutingFault::PresetOutputUnavailable,
    );
    r.assert_revoked_for(
        &r.tick(),
        &[&r.write],
        &FastControlDiscardReason::PresetOutputUnavailable,
    );
    r.assert_revoked(&r.tick(), &[]);
    r.assert_committed();
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with reply gate"]
fn rt_live_active_inflight_reply_before_deadline_keeps_control() {
    with_state_gate("active-in-time", "restore", |dir| {
        let mut r = hold_after_activation(dir, PresetLayout::Single);
        let active = r.split.control.receipt();
        release(dir, &r, DUE);
        let pcm = measure(&r.f, &mut r.split, 1);
        assert_preset_pcm(
            &pcm,
            PRESET_BLOCK,
            PRESET_SPAN,
            PRESET_SPAN + DUE * PRESET_BLOCK,
            0.25,
        );
        assert_eq!(r.split.control.poll_activation(), active);
        drain_due(&mut r, &[ProcessOutcomeProvenance::Observed]);
        let tick = r.tick();
        assert_eq!((tick.queue_delivered, tick.queue_dropped), (1, 0));
        assert_eq!(tick.queue_revoked, []);
        assert_eq!(r.split.control.poll_activation(), active);
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with reply gate"]
fn rt_live_active_missing_output_revokes_before_the_reply_returns() {
    with_state_gate("active-missed", "restore", |dir| {
        let mut r = hold_after_activation(dir, PresetLayout::Distributed);
        miss_deadline(&mut r);
        let failed = r.split.control.poll_activation().unwrap();
        let generation = r.split.control.control_generation();
        eprintln!("held {BLOCKS}/{} produced {:?}", DUE + 1, failed.state);
        release(dir, &r, DUE + 1);
        assert_eq!(failed.fault, Some(RoutingFault::PresetOutputUnavailable));
        assert_eq!(generation, None);
        assert_lost_output(&mut r);
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with reply gate"]
fn rt_live_active_late_completion_cannot_mask_loss_at_the_public_drain() {
    with_state_gate("active-drain", "restore", |dir| {
        let mut r = after_late_reply(dir, PresetLayout::Single);
        // The very next output is on time. Its input slot is still busy:
        // L1 submits before RT dequeues the late reply from that slot.
        let pcm = measure_unanswered(&mut r.split, 1);
        let audio = r.host.borrow().audio_counters(r.handle).unwrap();
        assert_eq!(audio.submitted_blocks, (DUE + 1) as u64);
        assert_eq!(audio.completed_blocks, audio.submitted_blocks);
        assert_eq!(
            (audio.dropped_submits, audio.dropped_submits_slot_busy),
            (1, 1)
        );
        assert_preset_pcm(
            &pcm,
            PRESET_BLOCK,
            PRESET_SPAN,
            PRESET_SPAN + (DUE + 1) * PRESET_BLOCK,
            0.25,
        );
        drain_due(&mut r, &[MISSING, ProcessOutcomeProvenance::Observed]);
        assert_lost_output(&mut r);
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with reply gate"]
fn rt_live_active_late_reply_blocks_a_write_ahead_of_poll() {
    with_state_gate("active-write", "restore", |dir| {
        let mut r = after_late_reply(dir, PresetLayout::Distributed);
        assert_eq!(
            r.fast_control(),
            FastControlOutcome::Blocked(FastControlBlockKind::NoSurface)
        );
        assert_lost_output(&mut r);
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with reply gate"]
fn rt_live_active_late_reply_blocks_undo_ahead_of_poll() {
    with_state_gate("active-undo", "restore", |dir| {
        let mut r = after_late_reply(dir, PresetLayout::Single);
        r.assert_committed();
        assert_lost_output(&mut r);
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with reply gate"]
fn rt_live_active_reconcile_cannot_reuse_a_missed_output() {
    with_state_gate("active-reconcile", "restore", |dir| {
        let mut r = after_late_reply(dir, PresetLayout::Distributed);
        let session = r.f.app.workspace().session();
        let report = r
            .split
            .control
            .reconcile(session.project(), session.revision());
        assert_eq!(report.fault, Some(RoutingFault::PresetOutputUnavailable));
        assert_eq!(r.split.control.control_generation(), None);
        assert_lost_output(&mut r);
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner with reply gate"]
fn rt_live_active_edit_rebuilds_without_retargeting_the_queued_write() {
    with_state_gate("active-edit", "restore", |dir| {
        let mut r = after_late_reply(dir, PresetLayout::Single);
        // No poll, drain or write between the deadline and the edit.
        assert_rebuilt_from_committed_state(&mut r, PRESET_SPAN + (DUE + 1) * PRESET_BLOCK);
        r.assert_revoked_for(
            &r.tick(),
            &[&r.write],
            &FastControlDiscardReason::PresetOutputUnavailable,
        );
        r.assert_revoked(&r.tick(), &[]);
    });
}

#[test]
#[ignore = "requires locked VST3 artifact and dedicated runner"]
fn rt_live_active_report_budget_resets_only_on_the_public_drain() {
    use ruviform_audio_plugin_bridge::REPORT_CHANNEL_CAPACITY as CAP;
    const FRAMES: usize = 64;
    const CALLS: usize = 2 * CAP + 1;
    let mut r = Replacement::publish(PresetLayout::Single);
    let active = activate_and_drain(&mut r);
    let SessionRoutingSplit { control, callback } = &mut r.split;
    let device = control.device_input().unwrap();
    let next = r.next.graph_generation;
    let mut pcm = std::array::from_fn(|_| vec![f32::NAN; CALLS * FRAMES]);
    for i in 0..CALLS {
        let _ = control.pump_prefetch();
        measured_span(callback, device, &mut pcm, i * FRAMES, FRAMES);
        assert!(control.collect() > 0);
        assert_eq!(control.rt_status().fault_flags, 0);
        await_submit(&r.host.borrow(), r.handle, (BLOCKS + i + 1) as u64);
        if i < 2 * CAP {
            assert_eq!(
                control.poll_activation().as_ref(),
                Some(&active),
                "call {i}"
            );
        }
        if i + 1 == CAP {
            r.f.app.drain_control_reports();
            let drain = r.f.app.last_control_drain().process_outcomes;
            assert_eq!(drain.outcomes.len(), CAP);
            for (j, entry) in drain.outcomes.iter().enumerate() {
                assert_eq!(entry.generation, next);
                assert_eq!(entry.report.start, (PRESET_SPAN + j * FRAMES) as u64);
                assert_eq!(entry.report.provenance, ProcessOutcomeProvenance::Observed);
            }
        }
    }
    assert_preset_pcm(&pcm, CALLS * FRAMES, PRESET_SPAN, 2 * PRESET_SPAN, 0.25);
    assert_eq!(
        control.poll_activation().unwrap().fault,
        Some(RoutingFault::PresetOutputUnavailable)
    );
    assert_eq!(
        control.preset_audio_readiness(next, r.f.processor),
        Some(PresetAudioReadiness::Failed(PresetOutputFailure::Undrained))
    );
    r.assert_failed_with(
        next,
        next,
        PRESET_SPAN,
        RoutingFault::PresetOutputUnavailable,
    );
    r.assert_committed();
}

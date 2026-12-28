use super::*;
use crate::controller_input::ControllerInputOwner;
use ruviform_audio_core::midi_input::{
    MidiInputInfo, MidiPortCapabilities, MidiPortOrigin, TimedMidiInput,
    mock::{MockBackend, MockPort},
};
use ruviform_media_core::{
    ClockEpochId, EngineFrame, InputStamp, MidiChannel, MidiController, MidiEvent, MidiGroup,
    MidiKind, MidiValue, TimeBase,
};
use synvelis_project::{
    CounterIdGenerator, Project, ProjectController, ProjectId, RuntimeClockEpochRef,
    RuntimeInstanceId,
};

const DOMAIN: ClockDomainId = ClockDomainId::new(70);
const NO_ECHO: fn(&ControllerCcSample) -> bool = |_| false;

fn project() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(1), "deferred controller"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn witness(c: &ProjectController, now: u64) -> ControllerClockWitness {
    ControllerClockWitness {
        baseline: c.baseline_identity(),
        runtime: RuntimeInstanceId(17),
        geometry: 3,
        max_callback_frames: 8,
        device_epoch: RuntimeClockEpochRef(4),
        now: EngineFrame::new(ClockEpochId::new(4), now),
        frame_base: TimeBase::sample_rate(48_000).unwrap(),
    }
}

fn anchor(clock: &ControllerClockWitness) -> ClockAnchor {
    ClockAnchor {
        domain: DOMAIN,
        stamp_ticks: 0,
        stamp_base: clock.frame_base,
        frame: EngineFrame::new(clock.now.epoch(), 0),
        calibration: TimestampProvenance::Carried,
    }
}

fn context<'a>(
    grant: ControllerGrantId,
    c: &ProjectController,
    clock: &'a ControllerClockWitness,
) -> ReadContext<'a> {
    ReadContext {
        grant,
        revision: c.live_revision(),
        generation: 1,
        callback_frames: None,
        witness: clock,
        anchor: anchor(clock),
        purpose: Purpose::Normal,
        binding: &|_| Some(PendingBinding::Unmapped),
        accept_after: 100,
        // Explicit fixture bound, not a measured physical OS geometry.
        lookahead_frames: 8,
    }
}

impl PendingCc {
    fn new(context: ReadContext<'_>) -> Self {
        assert_eq!(context.purpose, Purpose::Normal);
        Self::at_grant(
            context.grant,
            context.revision,
            context.generation,
            context.witness,
            context.anchor,
        )
    }
}

fn cc(clock: &ControllerClockWitness, frame: u64, channel: u8, raw: u8) -> TimedMidiInput {
    TimedMidiInput {
        stamp: InputStamp {
            ticks: frame,
            base: clock.frame_base,
            domain: DOMAIN,
            provenance: TimestampProvenance::Carried,
        },
        event: MidiEvent {
            group: MidiGroup::ZERO,
            channel: MidiChannel::new(channel).unwrap(),
            kind: MidiKind::ControlChange {
                controller: MidiController::new(74).unwrap(),
                value: MidiValue::from_u7(raw),
            },
        },
    }
}

fn fixture(c: &ProjectController) -> (ControllerInputOwner, MockPort, ControllerGrantId) {
    let mut backend = MockBackend::new();
    let port = backend.add_port(MidiInputInfo::new(
        "a".into(),
        "knob".into(),
        MidiPortOrigin::External,
        MidiPortCapabilities::stamped(false, DOMAIN),
    ));
    let clock = witness(c, 100);
    let mut owner = ControllerInputOwner::default();
    let choices = owner
        .enumerate("mock", &backend, c.baseline_identity())
        .unwrap();
    let grant = owner
        .attach(&choices[0], &clock, anchor(&clock), c.live_revision(), 1)
        .unwrap();
    assert!(port.is_open());
    (owner, port, grant)
}

/// Actual raw subscription read and the pinned SDK's original stamp
/// conversion. This is deliberately not the production `Grant::read`
/// path, which still refuses future stamps until the integration Issue
/// is completed. The witness is an explicit deterministic fixture.
fn read(owner: &mut ControllerInputOwner, ctx: ReadContext<'_>) -> Vec<ControllerCcSample> {
    let grant = owner.grants.get_mut(&ctx.grant).unwrap();
    let mut raw = Vec::new();
    let stats = grant.input.read(&mut raw, MAX_READ).unwrap();
    assert_eq!(stats.dropped, 0);
    raw.into_iter()
        .map(|event| {
            let MidiKind::ControlChange { controller, value } = event.event.kind else {
                panic!("fixture supplies only MIDI1 CC");
            };
            let mapped = map_stamp_to_frame(
                &event.stamp,
                &ctx.anchor,
                ctx.witness.frame_base,
                ctx.witness.now,
            )
            .unwrap();
            ControllerCcSample {
                grant: ctx.grant,
                channel: event.event.channel,
                controller,
                value: MidiValue::as_u7(value),
                stamp: event.stamp,
                frame: mapped.frame,
            }
        })
        .collect()
}

fn sample(ctx: ReadContext<'_>, frame: u64, raw: u8) -> ControllerCcSample {
    ControllerCcSample {
        grant: ctx.grant,
        channel: MidiChannel::new(2).unwrap(),
        controller: MidiController::new(74).unwrap(),
        value: raw,
        stamp: cc(ctx.witness, frame, 2, raw).stamp,
        frame: EngineFrame::new(ctx.witness.now.epoch(), frame),
    }
}

#[test]
fn actual_raw_read_retains_boundary_and_releases_equal_stamps_in_original_order_once() {
    let c = project();
    let before = c.live().clone();
    let (mut owner, port, grant) = fixture(&c);
    let attach = witness(&c, 100);
    let mut pending = PendingCc::new(context(grant, &c, &attach));
    let w104 = witness(&c, 104);
    let now = context(grant, &c, &w104);
    // 112 is exactly the finite 8-frame fixture horizon.
    port.push_batch([cc(&w104, 101, 2, 11), cc(&w104, 112, 2, 22)]);
    let actual = read(&mut owner, now);
    assert_eq!(actual.len(), 2);
    let first = pending.observe(now, &actual, NO_ECHO).unwrap();
    assert_eq!(first.ready, [actual[0]]);
    assert_eq!(first.held, 1);
    // Same witness, no real new read and no fabricated release.
    let same = pending.observe(now, &[], NO_ECHO).unwrap();
    assert_eq!(same.ready, []);
    assert_eq!(same.held, 1);

    let w112 = witness(&c, 112);
    let now = context(grant, &c, &w112);
    port.push_batch([cc(&w112, 112, 2, 33), cc(&w112, 113, 2, 44)]);
    let later = read(&mut owner, now);
    let released = pending.observe(now, &later, NO_ECHO).unwrap();
    assert_eq!(released.ready, [actual[1], later[0]]);
    assert_eq!(released.held, 1);
    assert_eq!(released.ready[0].stamp, actual[1].stamp);
    let w113 = witness(&c, 113);
    let now = context(grant, &c, &w113);
    let last = pending.observe(now, &[], NO_ECHO).unwrap();
    assert_eq!(last.ready, [later[1]]);
    assert_eq!(last.held, 0);
    assert_eq!(
        pending.observe(now, &[], NO_ECHO).unwrap().ready,
        [] as [ControllerCcSample; 0]
    );
    assert_eq!(c.live(), &before);
    assert_eq!(port.pending_len(), 0);
}

#[test]
fn a_first_read_of_an_old_frame_cannot_adopt_the_receiving_graph_generation() {
    let c = project();
    let grant = ControllerGrantId(1);
    let attach = witness(&c, 100);
    let w104 = witness(&c, 104);
    let w108 = witness(&c, 108);
    let mut q = PendingCc::new(context(grant, &c, &attach));
    let old = context(grant, &c, &w104);
    q.observe(old, &[], NO_ECHO).unwrap();
    let mut next = context(grant, &c, &w108);
    next.generation = 2;
    let delayed = sample(old, 102, 0);
    let fresh = sample(next, 108, 127);
    let result = q.observe(next, &[delayed, fresh], NO_ECHO).unwrap();
    assert_eq!(result.ready, [fresh]);
    assert_eq!(result.discarded.samples, [delayed]);
    assert!(!result.discarded.trailing);
    assert_eq!(result.held, 0);
}

#[test]
fn a_replacement_needs_one_measured_reservation_between_the_observed_endpoints() {
    let c = project();
    let grant = ControllerGrantId(1);
    let w104 = witness(&c, 104);
    let w108 = witness(&c, 108);
    for frames in [None, Some(3), Some(4), Some(5)] {
        let mut q = PendingCc::new(context(grant, &c, &w104));
        let mut next = context(grant, &c, &w108);
        next.generation = 2;
        next.callback_frames = frames;
        let prior = sample(next, 103, 0);
        let within = sample(next, 105, 127);
        let result = q.observe(next, &[prior, within], NO_ECHO).unwrap();
        if frames == Some(4) {
            assert_eq!(result.ready, [within]);
            assert_eq!(result.discarded.samples, [prior]);
            assert!(!result.discarded.trailing);
        } else {
            assert_eq!(result.ready, [] as [ControllerCcSample; 0]);
            assert_eq!(result.discarded.samples, [prior, within]);
            assert!(result.discarded.trailing);
        }
    }
}

#[test]
fn a_new_past_sample_without_a_live_binding_is_not_ready() {
    let c = project();
    let grant = ControllerGrantId(1);
    let attach = witness(&c, 100);
    let w104 = witness(&c, 104);
    let mut q = PendingCc::new(context(grant, &c, &attach));
    let mut now = context(grant, &c, &w104);
    now.binding = &|_| None;
    let delayed = sample(now, 102, 45);
    let result = q.observe(now, &[delayed], NO_ECHO).unwrap();
    assert_eq!(result.ready, [] as [ControllerCcSample; 0]);
    assert_eq!(result.discarded.samples, [delayed]);
    assert!(result.discarded.trailing);
    assert_eq!(result.held, 0);
}

#[test]
fn revision_generation_learn_and_watermark_retire_pending_without_rebinding() {
    let c = project();
    let grant = ControllerGrantId(1);
    let attach = witness(&c, 100);
    let w104 = witness(&c, 104);
    let w108 = witness(&c, 108);
    let old = context(grant, &c, &w104);
    let held = sample(old, 107, 50);
    let mut q = PendingCc::new(context(grant, &c, &attach));
    assert_eq!(q.observe(old, &[held], NO_ECHO).unwrap().held, 1);
    let mut current = context(grant, &c, &w108);
    current.revision = ProjectRevision(current.revision.0 + 1);
    let fresh = sample(current, 108, 51);
    let changed = q.observe(current, &[fresh], NO_ECHO).unwrap();
    assert_eq!(changed.ready, [fresh]);
    assert_eq!(changed.retired, 1);

    // A graph replacement can occur at the same device epoch and
    // revision; it invalidates only the retained prior intent.
    let mut q = PendingCc::new(context(grant, &c, &attach));
    assert_eq!(q.observe(old, &[held], NO_ECHO).unwrap().held, 1);
    let mut new_generation = context(grant, &c, &w108);
    new_generation.generation = 2;
    let fresh = sample(new_generation, 108, 53);
    let changed = q.observe(new_generation, &[fresh], NO_ECHO).unwrap();
    assert_eq!(changed.ready, [fresh]);
    assert_eq!(changed.retired, 1);

    let mut q = PendingCc::new(context(grant, &c, &attach));
    assert_eq!(q.observe(old, &[held], NO_ECHO).unwrap().held, 1);
    let mut new_purpose = context(grant, &c, &w108);
    new_purpose.purpose = Purpose::Learn(ControllerLearnId(9));
    let fresh = sample(new_purpose, 108, 52);
    let changed = q.observe(new_purpose, &[fresh], NO_ECHO).unwrap();
    assert_eq!(changed.ready, [fresh]);
    assert_eq!(changed.retired, 1);

    let mut q = PendingCc::new(context(grant, &c, &attach));
    q.observe(old, &[held], NO_ECHO).unwrap();
    let mut watermark = context(grant, &c, &w108);
    watermark.accept_after = 107;
    let result = q.observe(watermark, &[], NO_ECHO).unwrap();
    assert_eq!(result.ready, []);
    assert_eq!(result.retired, 1);
    assert_eq!(q.retire(), 0);
}

#[test]
fn future_echo_is_never_retained_or_released_after_new_reservation() {
    let c = project();
    let grant = ControllerGrantId(1);
    let attach = witness(&c, 100);
    let w104 = witness(&c, 104);
    let now = context(grant, &c, &w104);
    let mut q = PendingCc::new(context(grant, &c, &attach));
    let echo = sample(now, 106, 40);
    let candidate = sample(now, 107, 41);
    let first = q
        .observe(now, &[echo, candidate], |s| s.value == 40)
        .unwrap();
    assert_eq!(first.ready, []);
    assert_eq!(first.held, 1);
    assert_eq!(first.echo_suppressed, 1);
    // The previously admitted candidate becomes reserved before release.
    let w108 = witness(&c, 108);
    let now = context(grant, &c, &w108);
    let released = q.observe(now, &[], |s| s.value == 41).unwrap();
    assert_eq!(released.ready, []);
    assert_eq!(released.held, 0);
    assert_eq!(released.echo_suppressed, 1);
}

#[test]
fn capacity_far_future_and_untrusted_batch_refuse_all_ready_and_retire() {
    let c = project();
    let grant = ControllerGrantId(1);
    let attach = witness(&c, 100);
    let w104 = witness(&c, 104);
    let first = context(grant, &c, &attach);
    let now = context(grant, &c, &w104);
    let early = sample(now, 101, 10);
    let far = sample(now, 113, 20);
    let mut q = PendingCc::new(first);
    let err = q.observe(now, &[early, far], NO_ECHO).unwrap_err();
    assert_eq!(err.kind, FutureFault::TooFar);
    assert_eq!(err.discarded_read, 2);
    assert_eq!(
        q.observe(now, &[], NO_ECHO).unwrap_err().kind,
        FutureFault::Retired
    );

    let mut q = PendingCc::new(first);
    let held = sample(now, 108, 20);
    let queued = vec![held; MAX_READ];
    assert_eq!(q.observe(now, &queued, NO_ECHO).unwrap().held, MAX_READ);
    let w108 = witness(&c, 108);
    let later = context(grant, &c, &w108);
    let err = q
        .observe(later, &[sample(later, 108, 22)], NO_ECHO)
        .unwrap_err();
    assert_eq!(err.kind, FutureFault::Capacity);
    assert_eq!(err.discarded_pending, MAX_READ);

    let mut q = PendingCc::new(first);
    let mut forged = sample(now, 103, 5);
    forged.frame = EngineFrame::new(now.witness.now.epoch(), 104);
    let err = q.observe(now, &[early, forged], NO_ECHO).unwrap_err();
    assert_eq!(err.kind, FutureFault::UntrustedSample);
    assert_eq!(err.discarded_read, 2);

    let mut q = PendingCc::new(first);
    let mut other = sample(now, 103, 6);
    other.stamp.domain = ClockDomainId::new(71);
    assert_eq!(
        q.observe(now, &[early, other], NO_ECHO).unwrap_err().kind,
        FutureFault::UntrustedSample
    );

    let mut q = PendingCc::new(first);
    assert_eq!(
        q.observe(now, &[sample(now, 103, 5), early], NO_ECHO)
            .unwrap_err()
            .kind,
        FutureFault::NonMonotonic
    );
}

#[test]
fn wrong_owner_anchor_epoch_and_unreached_next_witness_are_terminal() {
    let c = project();
    let grant = ControllerGrantId(1);
    let attach = witness(&c, 100);
    let w104 = witness(&c, 104);
    let now = context(grant, &c, &w104);
    let held = sample(now, 108, 20);
    let w105 = witness(&c, 105);
    let mut q = PendingCc::new(context(grant, &c, &attach));
    q.observe(now, &[held], NO_ECHO).unwrap();
    let not_reached = q
        .observe(context(grant, &c, &w105), &[], NO_ECHO)
        .unwrap_err();
    assert_eq!(not_reached.kind, FutureFault::UnreachedAtNextWitness);
    assert_eq!(not_reached.discarded_pending, 1);

    let w108 = witness(&c, 108);
    let mut contexts = vec![context(ControllerGrantId(2), &c, &w108)];
    let mut changed_anchor = context(grant, &c, &w108);
    changed_anchor.anchor.stamp_ticks = 1;
    contexts.push(changed_anchor);
    let mut different_runtime = w108.clone();
    different_runtime.runtime = RuntimeInstanceId(18);
    contexts.push(context(grant, &c, &different_runtime));
    let mut different_epoch = w108.clone();
    different_epoch.device_epoch = RuntimeClockEpochRef(5);
    different_epoch.now = EngineFrame::new(ClockEpochId::new(5), 108);
    contexts.push(context(grant, &c, &different_epoch));
    contexts.push(context(grant, &c, &attach));
    for changed in contexts {
        let mut q = PendingCc::new(context(grant, &c, &attach));
        q.observe(now, &[held], NO_ECHO).unwrap();
        let denied = q.observe(changed, &[], NO_ECHO).unwrap_err();
        assert_eq!(denied.kind, FutureFault::ChangedOwner);
        assert_eq!(denied.discarded_pending, 1);
    }

    let mut q = PendingCc::new(context(grant, &c, &attach));
    q.observe(now, &[held], NO_ECHO).unwrap();
    assert_eq!(q.retire(), 1);
    assert_eq!(
        q.observe(context(grant, &c, &w108), &[], NO_ECHO)
            .unwrap_err()
            .kind,
        FutureFault::Retired
    );
}

#[test]
fn learn_future_and_unadvanced_read_do_not_admit_a_candidate() {
    let c = project();
    let grant = ControllerGrantId(1);
    let attach = witness(&c, 100);
    let w104 = witness(&c, 104);
    let first = context(grant, &c, &attach);
    let mut learn = context(grant, &c, &w104);
    learn.purpose = Purpose::Learn(ControllerLearnId(1));
    let mut q = PendingCc::new(first);
    assert_eq!(
        q.observe(learn, &[sample(learn, 105, 64)], NO_ECHO)
            .unwrap_err()
            .kind,
        FutureFault::FutureLearnUnsupported
    );
    let mut q = PendingCc::new(first);
    let now = context(grant, &c, &w104);
    let mut limit = now;
    limit.lookahead_frames = 0;
    assert_eq!(
        q.observe(limit, &[sample(limit, 105, 64)], NO_ECHO)
            .unwrap_err()
            .kind,
        FutureFault::TooFar
    );
    let mut q = PendingCc::new(first);
    q.observe(now, &[], NO_ECHO).unwrap();
    assert_eq!(
        q.observe(now, &[sample(now, 104, 64)], NO_ECHO)
            .unwrap_err()
            .kind,
        FutureFault::UnadvancedWitness
    );
}

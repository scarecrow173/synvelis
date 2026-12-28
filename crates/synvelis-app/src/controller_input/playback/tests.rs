//! The real bounded mock subscription feeds the actual existing domain
//! writer. These tests are not RT, hosted plugin, or physical MIDI evidence.

use super::*;
use ruviform_audio_core::midi_input::{
    MidiInputInfo, MidiPortCapabilities, MidiPortOrigin, TimedMidiInput,
    mock::{MockBackend, MockPort},
};
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, InputStamp, MidiChannel, MidiController,
    MidiEvent, MidiGroup, MidiKind, MidiValue, TimeBase, TimestampProvenance,
};
use synvelis_project::{
    AutomationTimeScope, ControllerMappingSpec, CounterIdGenerator, ParamMapping, ParameterRole,
    ParameterTargetId, Project, ProjectController, ProjectId, ProjectOp, RuntimeClockEpochRef,
    RuntimeInstanceId, ValueKind,
};
use synvelis_workspace::ControlSession;

const A_DOMAIN: ClockDomainId = ClockDomainId::new(701);
const B_DOMAIN: ClockDomainId = ClockDomainId::new(702);

fn base() -> TimeBase {
    TimeBase::sample_rate(48_000).unwrap()
}

fn witness(session: &ProjectSession, frame: u64) -> ControllerClockWitness {
    ControllerClockWitness {
        baseline: session.controller().baseline_identity(),
        runtime: RuntimeInstanceId(17),
        geometry: 1,
        max_callback_frames: 256,
        device_epoch: RuntimeClockEpochRef(4),
        now: EngineFrame::new(ClockEpochId::new(4), frame),
        frame_base: base(),
    }
}

fn anchor(domain: ClockDomainId) -> ClockAnchor {
    ClockAnchor {
        domain,
        stamp_ticks: 0,
        stamp_base: base(),
        frame: EngineFrame::new(ClockEpochId::new(4), 0),
        calibration: TimestampProvenance::Carried,
    }
}

fn info(id: &str, domain: ClockDomainId) -> MidiInputInfo {
    MidiInputInfo::new(
        id.into(),
        "same display name".into(),
        MidiPortOrigin::External,
        MidiPortCapabilities::stamped(false, domain),
    )
}

fn cc(domain: ClockDomainId, frame: u64, raw: u8) -> TimedMidiInput {
    TimedMidiInput {
        stamp: InputStamp {
            ticks: frame,
            base: base(),
            domain,
            provenance: TimestampProvenance::Carried,
        },
        event: MidiEvent {
            group: MidiGroup::ZERO,
            channel: MidiChannel::new(0).unwrap(),
            kind: MidiKind::ControlChange {
                controller: MidiController::new(74).unwrap(),
                value: MidiValue::from_u7(raw),
            },
        },
    }
}

fn apply(session: &mut ProjectSession, op: ProjectOp) {
    session.apply(op, session.revision()).unwrap();
}

fn add_target(session: &mut ProjectSession, name: &str, kind: ValueKind) -> ParameterTargetId {
    apply(
        session,
        ProjectOp::AddParameterTarget {
            name: name.into(),
            owner: ControlOwner::Project,
            role: ParameterRole::Generic,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind,
            mapping: ParamMapping::Linear,
            capability: None,
            base: 0.5,
        },
    );
    session
        .project()
        .control
        .targets
        .values()
        .find(|row| row.name == name)
        .unwrap()
        .id
}

fn add_mapping(
    session: &mut ProjectSession,
    name: &str,
    target: ParameterTargetId,
) -> (ControllerSourceId, ControllerMappingId) {
    let source = ControllerSourceId::new(session.controller().peek_raw_id());
    apply(
        session,
        ProjectOp::AddControllerSource { name: name.into() },
    );
    let mapping = ControllerMappingId::new(session.controller().peek_raw_id());
    apply(
        session,
        ProjectOp::AddControllerMapping {
            spec: ControllerMappingSpec::new(
                source,
                ControllerCcAddress::absolute7(0, 74).unwrap(),
                target,
            ),
        },
    );
    (source, mapping)
}

struct ActualRead {
    sample: ControllerCcSample,
    revision: ProjectRevision,
    clock: ControllerClockWitness,
    transport: ReadTransport,
}

struct Fixture {
    session: ProjectSession,
    owner: ControllerInputOwner,
    playback: ControllerPlayback,
    slots: BTreeMap<ControllerSourceId, ControllerGrantId>,
    a: ControllerSourceId,
    b: ControllerSourceId,
    ta: ParameterTargetId,
    tb: ParameterTargetId,
    ma: ControllerMappingId,
    mb: ControllerMappingId,
    pa: MockPort,
    pb: MockPort,
    frame: u64,
}

impl Fixture {
    fn new(mode: AutomationMode) -> Self {
        let mut session = ProjectSession::new(ProjectController::new(
            Project::new(ProjectId::new(1498), "physical subscription domain"),
            Box::new(CounterIdGenerator::new(1)),
        ));
        let ta = add_target(&mut session, "A", ValueKind::Continuous);
        let tb = add_target(&mut session, "B", ValueKind::Stepped { steps: 5 });
        let (a, ma) = add_mapping(&mut session, "A", ta);
        let (b, mb) = add_mapping(&mut session, "B", tb);
        for target in [ta, tb] {
            session
                .control_with(|control, p| control.set_mode(p, target, mode))
                .unwrap();
        }
        let mut backend = MockBackend::new();
        let pa = backend.add_port(info("a", A_DOMAIN));
        let pb = backend.add_port(info("b", B_DOMAIN));
        let clock = witness(&session, 100);
        let mut owner = ControllerInputOwner::default();
        let choices = owner
            .enumerate("mock", &backend, session.controller().baseline_identity())
            .unwrap();
        let ga = owner
            .attach(&choices[0], &clock, anchor(A_DOMAIN), session.revision(), 1)
            .unwrap();
        let gb = owner
            .attach(&choices[1], &clock, anchor(B_DOMAIN), session.revision(), 1)
            .unwrap();
        assert!(pa.is_open() && pb.is_open());
        Self {
            session,
            owner,
            playback: ControllerPlayback::default(),
            slots: BTreeMap::from([(a, ga), (b, gb)]),
            a,
            b,
            ta,
            tb,
            ma,
            mb,
            pa,
            pb,
            frame: 100,
        }
    }

    fn poll(&mut self, now_ms: u64) -> Vec<EndOutcome> {
        let clock = witness(&self.session, self.frame);
        let access = LiveAccess {
            slots: &self.slots,
            owner: &self.owner,
            clock: Some(&clock),
            active_generation: 1,
        };
        self.playback
            .poll(&mut self.session, &access, now_ms, false)
    }

    fn push_read(&mut self, source: ControllerSourceId, raw: u8, now_ms: u64) -> ActualRead {
        // The fixture has no graph callback. Observe the live revision
        // before the interval containing this newly generated CC, including
        // after an Off commit or Undo. No old input may be carried over.
        let revision = self.session.revision();
        let prior = witness(&self.session, self.frame);
        let empty = self
            .owner
            .pump(self.slots[&source], &prior, revision, now_ms)
            .unwrap();
        assert_eq!(empty.drained, 0);
        assert_eq!(empty.samples, [] as [ControllerCcSample; 0]);
        self.frame += 2;
        if source == self.a {
            self.pa.push(cc(A_DOMAIN, self.frame - 1, raw));
        } else {
            assert_eq!(source, self.b);
            self.pb.push(cc(B_DOMAIN, self.frame - 1, raw));
        }
        let clock = witness(&self.session, self.frame);
        let read = self
            .owner
            .pump(self.slots[&source], &clock, revision, now_ms)
            .unwrap();
        assert!(read.read_performed);
        assert_eq!(read.samples.len(), 1);
        ActualRead {
            sample: read.samples[0],
            revision,
            clock,
            transport: ReadTransport::capture(&self.session),
        }
    }

    fn handoff(
        &mut self,
        source: ControllerSourceId,
        sample: &ActualRead,
        now_ms: u64,
    ) -> SampleOutcome {
        let clock = witness(&self.session, self.frame);
        let access = LiveAccess {
            slots: &self.slots,
            owner: &self.owner,
            clock: Some(&clock),
            active_generation: 1,
        };
        let read = ReadOwner {
            source,
            grant: sample.sample.grant,
            revision: sample.revision,
            clock: &sample.clock,
            transport: sample.transport,
            rolling: &RollingHistory::default(),
        };
        self.playback
            .sample(&mut self.session, &read, &access, sample.sample, now_ms)
    }

    fn sample(&mut self, source: ControllerSourceId, raw: u8, now_ms: u64) -> SampleOutcome {
        let sample = self.push_read(source, raw, now_ms);
        let _ = self.poll(now_ms);
        self.handoff(source, &sample, now_ms)
    }

    fn reference(&self, target: ParameterTargetId) -> u64 {
        self.session
            .control()
            .evaluate(self.session.project(), target, BeatPoint::ZERO)
            .unwrap()
            .reference
            .to_bits()
    }
}

#[test]
fn rolling_read_cannot_reenter_a_stopped_writer_at_handoff() {
    for mode in [AutomationMode::Off, AutomationMode::Read] {
        let mut f = Fixture::new(mode);
        f.session.control_with(ControlSession::transport_play);
        let read = f.push_read(f.a, 0, 1);
        f.session.control_with(ControlSession::transport_stop);
        let _ = f.poll(1);
        assert_eq!(
            f.handoff(f.a, &read, 1),
            SampleOutcome::Blocked(PlaybackBlock::RollingClockUnproven)
        );
        assert_eq!(f.sample(f.a, 127, 2), SampleOutcome::PickupWaiting);
        assert_eq!(f.session.control().writer_state(f.ta), WriterState::Idle);
    }
}

#[test]
fn actual_read_two_slots_same_cc_keep_independent_read_owners_and_revoke() {
    let mut f = Fixture::new(AutomationMode::Read);
    let baseline = f.session.project().clone();
    let rev = f.session.revision();
    assert_eq!(f.sample(f.a, 0, 1), SampleOutcome::PickupWaiting);
    assert_eq!(f.sample(f.b, 127, 2), SampleOutcome::PickupWaiting);
    assert_eq!(
        f.sample(f.a, 64, 3),
        SampleOutcome::Previewed {
            mapping: f.ma,
            value: 64.0 / 127.0
        }
    );
    assert_eq!(
        f.sample(f.b, 32, 4),
        SampleOutcome::Previewed {
            mapping: f.mb,
            value: 0.25
        }
    );
    assert_eq!(f.reference(f.ta), (64.0_f64 / 127.0).to_bits());
    assert_eq!(f.reference(f.tb), 0.25_f64.to_bits());
    // The real subscription is revoked; only this source's exact
    // pending writer is retired. Focus loss cannot retarget controller B.
    assert!(f.owner.revoke(f.slots.remove(&f.a).unwrap()));
    f.playback.retire_source(&mut f.session, f.a);
    f.session.control_mut().note_focus_lost();
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    assert_eq!(f.reference(f.tb), 0.25_f64.to_bits());
    assert_eq!(f.session.control().writer_state(f.ta), WriterState::Idle);
    assert_eq!(f.session.control().writer_state(f.tb), WriterState::Gesture);
    assert_eq!(f.poll(253), [] as [EndOutcome; 0]);
    assert_eq!(
        f.poll(254),
        [EndOutcome {
            mapping: f.mb,
            status: SampleOutcome::Ended {
                mapping: f.mb,
                end: GestureEnd::Returned
            }
        }]
    );
    assert_eq!(f.reference(f.tb), 0.5_f64.to_bits());
    assert_eq!(f.session.revision(), rev);
    assert_eq!(f.session.project(), &baseline);
}

#[test]
fn stopped_off_crossing_one_group_one_undo_retired_revision_does_not_write() {
    let mut f = Fixture::new(AutomationMode::Off);
    let baseline = f.session.project().clone();
    let h = f.session.controller().history_states().count();
    assert_eq!(f.sample(f.a, 0, 0), SampleOutcome::PickupWaiting);
    assert_eq!(
        f.sample(f.a, 64, 1),
        SampleOutcome::Previewed {
            mapping: f.ma,
            value: 64.0 / 127.0
        }
    );
    assert_eq!(
        f.sample(f.a, 127, 2),
        SampleOutcome::Previewed {
            mapping: f.ma,
            value: 1.0
        }
    );
    assert_eq!(f.sample(f.a, 127, 2), SampleOutcome::MatchedReference);
    assert_eq!(f.poll(251), [] as [EndOutcome; 0]);
    assert_eq!(f.session.project(), &baseline);
    assert_eq!(
        f.poll(252),
        [EndOutcome {
            mapping: f.ma,
            status: SampleOutcome::Ended {
                mapping: f.ma,
                end: GestureEnd::BaseEdit { value: 1.0 }
            }
        }]
    );
    assert_eq!(f.session.controller().history_states().count(), h + 1);
    assert_eq!(
        f.session.project().control.targets[&f.ta].base.to_bits(),
        1.0_f64.to_bits()
    );
    assert_eq!(
        f.session.project().control.targets[&f.tb].base.to_bits(),
        0.5_f64.to_bits()
    );
    assert!(f.session.undo().unwrap());
    assert_eq!(f.session.project(), &baseline);
    let sample = f.push_read(f.b, 127, 300);
    assert_eq!(sample.revision, f.session.revision());
    apply(
        &mut f.session,
        ProjectOp::SetProjectName {
            name: "other revision".into(),
        },
    );
    let prior = f.session.project().clone();
    let retired = f.poll(300);
    assert_eq!(
        retired,
        [EndOutcome {
            mapping: f.ma,
            status: SampleOutcome::Blocked(PlaybackBlock::StaleAuthority)
        }]
    );
    assert_eq!(
        f.handoff(f.b, &sample, 300),
        SampleOutcome::Blocked(PlaybackBlock::StaleAuthority)
    );
    assert_eq!(f.session.project(), &prior);
}

#[test]
fn active_ui_rolling_or_wrong_slot_never_gain_controller_authority() {
    let mut f = Fixture::new(AutomationMode::Off);
    let rev = f.session.revision();
    f.session
        .control_with(|c, p| c.gesture_begin(p, f.ta, BeatPoint::ZERO, rev))
        .unwrap();
    f.session
        .control_mut()
        .gesture_update(f.ta, BeatPoint::ZERO, 0.75)
        .unwrap();
    assert_eq!(
        f.sample(f.a, 127, 0),
        SampleOutcome::Blocked(PlaybackBlock::Busy)
    );
    assert_eq!(f.reference(f.ta), 0.75_f64.to_bits());
    f.session.control_mut().gesture_cancel(f.ta).unwrap();
    let sample = f.push_read(f.a, 0, 1);
    assert_eq!(f.poll(1), [] as [EndOutcome; 0]);
    assert_eq!(
        f.handoff(f.b, &sample, 1),
        SampleOutcome::Blocked(PlaybackBlock::StaleAuthority)
    );
    assert_eq!(f.reference(f.tb), 0.5_f64.to_bits());
    f.session.control_with(ControlSession::transport_play);
    assert_eq!(
        f.sample(f.a, 127, 2),
        SampleOutcome::Blocked(PlaybackBlock::RollingClockUnproven)
    );
    assert_eq!(f.reference(f.ta), 0.5_f64.to_bits());
    f.playback.clear(&mut f.session);
    assert_eq!(f.session.revision(), rev);
}

#[test]
fn two_stopped_off_groups_keep_separate_undo_and_pickup_after_own_commit() {
    let mut f = Fixture::new(AutomationMode::Off);
    let before = f.session.project().clone();
    let history = f.session.controller().history_states().count();
    assert_eq!(f.sample(f.a, 0, 0), SampleOutcome::PickupWaiting);
    assert_eq!(f.sample(f.b, 0, 0), SampleOutcome::PickupWaiting);
    assert_eq!(
        f.sample(f.a, 127, 1),
        SampleOutcome::Previewed {
            mapping: f.ma,
            value: 1.0
        }
    );
    assert_eq!(
        f.sample(f.b, 95, 2),
        SampleOutcome::Previewed {
            mapping: f.mb,
            value: 0.75
        }
    );
    assert_eq!(
        f.poll(251),
        [EndOutcome {
            mapping: f.ma,
            status: SampleOutcome::Ended {
                mapping: f.ma,
                end: GestureEnd::BaseEdit { value: 1.0 }
            }
        }]
    );
    // A's separate edit cannot invalidate B's already qualified writer.
    assert_eq!(f.reference(f.tb), 0.75_f64.to_bits());
    assert_eq!(f.session.control().writer_state(f.tb), WriterState::Gesture);
    assert_eq!(
        f.poll(252),
        [EndOutcome {
            mapping: f.mb,
            status: SampleOutcome::Ended {
                mapping: f.mb,
                end: GestureEnd::BaseEdit { value: 0.75 }
            }
        }]
    );
    assert_eq!(f.session.controller().history_states().count(), history + 2);
    assert_eq!(
        f.session.project().control.targets[&f.ta].base.to_bits(),
        1.0_f64.to_bits()
    );
    assert_eq!(
        f.session.project().control.targets[&f.tb].base.to_bits(),
        0.75_f64.to_bits()
    );
    // A subsequent actual knob move still owns its pickup (the exact
    // same target reference), without fabricating a first value event.
    let moved = 64.0_f64 / 127.0;
    assert_eq!(
        f.sample(f.a, 64, 253),
        SampleOutcome::Previewed {
            mapping: f.ma,
            value: moved
        }
    );
    assert_eq!(
        f.poll(503),
        [EndOutcome {
            mapping: f.ma,
            status: SampleOutcome::Ended {
                mapping: f.ma,
                end: GestureEnd::BaseEdit { value: moved }
            }
        }]
    );
    assert_eq!(f.session.controller().history_states().count(), history + 3);
    assert!(f.session.undo().unwrap());
    assert!(f.session.undo().unwrap());
    assert!(f.session.undo().unwrap());
    assert_eq!(f.session.project(), &before);
}

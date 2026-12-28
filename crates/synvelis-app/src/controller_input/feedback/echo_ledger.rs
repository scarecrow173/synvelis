//! Bound lifetime of accepted feedback addresses without time-based
//! echo guesses. The actual App connection must observe real input
//! grant identities, never an address or label alone.

use std::collections::{BTreeMap, BTreeSet};

use ruviform_audio_core::device::{DeviceError, DeviceResult};
use synvelis_project::ControllerCcAddress;

use super::super::ControllerGrantId;

const MAX_ECHO_ASSOCIATIONS: usize = 4096;

#[derive(Default)]
pub(super) struct EchoReservations {
    addresses: BTreeMap<ControllerCcAddress, BTreeSet<ControllerGrantId>>,
}

/// One non-forwardable plan for a particular attempted send. Only a
/// successful acceptance by the current output owner commits this plan.
/// A failed output call drops it without changing any existing proof.
struct BeforeSend {
    address: ControllerCcAddress,
    additions: BTreeSet<ControllerGrantId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum EchoReservationFault {
    Exhausted,
    Backend(DeviceError),
}

impl EchoReservations {
    fn retire_inactive(&mut self, active: &BTreeSet<ControllerGrantId>) {
        self.addresses.retain(|_, grants| {
            grants.retain(|grant| active.contains(grant));
            !grants.is_empty()
        });
    }

    /// Prepare the bounded additions before an actual send call. Caller
    /// owns the ledger exclusively until the result of that non-RT call
    /// is known (no intervening plans/retirement/change). There is no
    /// storage/deferred delivery of a plan. Active IDs come from the
    /// current App input owner, not an arbitrary selected label.
    fn before_send(
        &mut self,
        address: ControllerCcAddress,
        active: &BTreeSet<ControllerGrantId>,
    ) -> Result<BeforeSend, EchoReservationFault> {
        self.retire_inactive(active);
        if active.len() > MAX_ECHO_ASSOCIATIONS {
            return Err(EchoReservationFault::Exhausted);
        }
        let mut additions = active.clone();
        if let Some(prior) = self.addresses.get(&address) {
            additions.retain(|id| !prior.contains(id));
        }
        let current: usize = self.addresses.values().map(BTreeSet::len).sum();
        if current
            .checked_add(additions.len())
            .is_none_or(|count| count > MAX_ECHO_ASSOCIATIONS)
        {
            return Err(EchoReservationFault::Exhausted);
        }
        Ok(BeforeSend { address, additions })
    }

    /// Call immediately after actual output queue acceptance. The
    /// exclusive before-send plan has already proven storage capacity.
    /// Failed sends never reach here; retain unrelated prior reservations.
    fn sent(&mut self, plan: BeforeSend) {
        if !plan.additions.is_empty() {
            self.addresses
                .entry(plan.address)
                .or_default()
                .extend(plan.additions);
        }
    }

    /// Prove reservation capacity before actual output acceptance and
    /// commit only on success. The borrow spans the synchronous non-RT
    /// send, preventing a second outstanding reservation plan.
    pub(super) fn send(
        &mut self,
        address: ControllerCcAddress,
        active: &BTreeSet<ControllerGrantId>,
        deliver: impl FnOnce() -> DeviceResult<()>,
    ) -> Result<(), EchoReservationFault> {
        let plan = self.before_send(address, active)?;
        deliver().map_err(EchoReservationFault::Backend)?;
        self.sent(plan);
        Ok(())
    }

    /// Union with the current eligible output reservations before both
    /// Learn and normal input dispatch. Retain old sent addresses even
    /// across mapping/output change so a newly colliding input cannot
    /// misinterpret a returned CC while old input grants remain live.
    pub(super) fn active_addresses(
        &mut self,
        current_grants: &BTreeSet<ControllerGrantId>,
    ) -> BTreeSet<ControllerCcAddress> {
        self.retire_inactive(current_grants);
        self.addresses.keys().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller_input::{ControllerClockWitness, ControllerInputOwner};
    use ruviform_audio_core::midi_input::{
        MidiInputInfo, MidiPortCapabilities, MidiPortOrigin, mock::MockBackend,
    };
    use ruviform_audio_core::midi_output::{
        MidiOutput, MidiOutputInfo, MidiOutputPort,
        mock::{MockBackend as MockOutputBackend, MockPort as MockOutputPort},
    };
    use ruviform_media_core::{
        ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, MidiChannel, MidiController,
        MidiEvent, MidiGroup, MidiKind, MidiValue, TimeBase, TimestampProvenance,
    };
    use synvelis_project::{
        CounterIdGenerator, Project, ProjectController, ProjectId, RuntimeClockEpochRef,
        RuntimeInstanceId,
    };

    fn clock(c: &ProjectController) -> ControllerClockWitness {
        ControllerClockWitness {
            baseline: c.baseline_identity(),
            runtime: RuntimeInstanceId(5),
            geometry: 2,
            max_callback_frames: 256,
            device_epoch: RuntimeClockEpochRef(1),
            now: EngineFrame::new(ClockEpochId::new(1), 100),
            frame_base: TimeBase::sample_rate(48_000).unwrap(),
        }
    }

    fn anchor(domain: ClockDomainId, witness: &ControllerClockWitness) -> ClockAnchor {
        ClockAnchor {
            domain,
            stamp_ticks: 0,
            stamp_base: witness.frame_base,
            frame: EngineFrame::new(witness.now.epoch(), 0),
            calibration: TimestampProvenance::Carried,
        }
    }

    fn info(id: &str, domain: ClockDomainId) -> MidiInputInfo {
        MidiInputInfo::new(
            id.into(),
            "same label".into(),
            MidiPortOrigin::Virtual,
            MidiPortCapabilities::stamped(false, domain),
        )
    }

    fn output() -> (MockOutputPort, Box<dyn MidiOutput>) {
        let mut backend = MockOutputBackend::new();
        let port = backend.add_port(MidiOutputInfo::new(
            "output".into(),
            "output".into(),
            MidiPortOrigin::Virtual,
            MidiPortCapabilities::midi1_unstamped(),
        ));
        let output = port.open().unwrap();
        (port, output)
    }

    fn event(address: ControllerCcAddress) -> MidiEvent {
        MidiEvent {
            group: MidiGroup::ZERO,
            channel: MidiChannel::new(address.channel()).unwrap(),
            kind: MidiKind::ControlChange {
                controller: MidiController::new(address.controller()).unwrap(),
                value: MidiValue::from_u7(64),
            },
        }
    }

    #[test]
    fn old_sent_address_lives_until_every_actual_previous_input_grant_retires() {
        let c = ProjectController::new(
            Project::new(ProjectId::new(0), "echo-lifetime"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let witness = clock(&c);
        let mut backend = MockBackend::new();
        let da = ClockDomainId::new(20);
        let db = ClockDomainId::new(21);
        let dc = ClockDomainId::new(22);
        let a = backend.add_port(info("a", da));
        let b = backend.add_port(info("b", db));
        let mut owner = ControllerInputOwner::default();
        let choices = owner
            .enumerate("input", &backend, c.baseline_identity())
            .unwrap();
        let ga = owner
            .attach(
                &choices[0],
                &witness,
                anchor(da, &witness),
                c.live_revision(),
                1,
            )
            .unwrap();
        let gb = owner
            .attach(
                &choices[1],
                &witness,
                anchor(db, &witness),
                c.live_revision(),
                1,
            )
            .unwrap();
        assert!(a.is_open() && b.is_open());
        let active = || owner.active_ids().into_iter().collect::<BTreeSet<_>>();
        let address = ControllerCcAddress::absolute7(2, 75).unwrap();
        let mut ledger = EchoReservations::default();
        let (port, mut output) = output();
        ledger
            .send(address, &active(), || output.send(event(address)))
            .unwrap();
        assert_eq!(port.sent_events(), [event(address)]);
        // Revoking physical output does not grant permission for a
        // delayed echo to reach still-live input subscriptions.
        output.close();
        assert!(port.is_closed());
        assert_eq!(
            ledger.active_addresses(&active()),
            BTreeSet::from([address])
        );
        assert!(owner.revoke(ga));
        assert!(a.is_closed());
        let mut fresh = MockBackend::new();
        let replacement = fresh.add_port(info("a", dc));
        // The other old grant stays live in its original namespace.
        let choices = owner
            .enumerate("fresh-input", &fresh, c.baseline_identity())
            .unwrap();
        let gc = owner
            .attach(
                &choices[0],
                &witness,
                anchor(dc, &witness),
                c.live_revision(),
                1,
            )
            .unwrap();
        assert_ne!(gc, ga);
        assert_ne!(gc, gb);
        assert!(replacement.is_open() && b.is_open());
        let both = owner.active_ids().into_iter().collect::<BTreeSet<_>>();
        assert_eq!(ledger.active_addresses(&both), BTreeSet::from([address]));
        assert!(owner.revoke(gb));
        assert!(b.is_closed());
        assert_eq!(
            ledger.active_addresses(&BTreeSet::from([gc])),
            BTreeSet::new()
        );
        assert!(replacement.is_open() && !replacement.is_closed());
    }

    #[test]
    fn failed_plan_does_not_become_sent_evidence_and_unrelated_prior_stays() {
        let mut ledger = EchoReservations::default();
        let ga = ControllerGrantId(1);
        let gb = ControllerGrantId(2);
        let a = ControllerCcAddress::absolute7(0, 1).unwrap();
        let b = ControllerCcAddress::absolute7(0, 2).unwrap();
        let (port, mut output) = output();
        ledger
            .send(a, &BTreeSet::from([ga]), || output.send(event(a)))
            .unwrap();
        let active = BTreeSet::from([ga, gb]);
        // Actual RF mock rejection must not add either a new address
        // or another grant identity to an existing reservation.
        port.fail_next_send(DeviceError::StreamInvalidated);
        assert_eq!(
            ledger.send(b, &active, || output.send(event(b))),
            Err(EchoReservationFault::Backend(
                DeviceError::StreamInvalidated
            ))
        );
        port.fail_next_send(DeviceError::StreamInvalidated);
        assert_eq!(
            ledger.send(a, &active, || output.send(event(a))),
            Err(EchoReservationFault::Backend(
                DeviceError::StreamInvalidated
            ))
        );
        assert_eq!(port.sent_events(), [event(a)]);
        assert_eq!(ledger.active_addresses(&active), BTreeSet::from([a]));
        assert_eq!(
            ledger.active_addresses(&BTreeSet::from([gb])),
            BTreeSet::new()
        );
    }

    #[test]
    fn bound_rejects_before_send_and_never_evicts_prior_live_reservations() {
        let a = ControllerCcAddress::absolute7(0, 1).unwrap();
        let b = ControllerCcAddress::absolute7(0, 2).unwrap();
        let ids = (1..=MAX_ECHO_ASSOCIATIONS)
            .map(|i| ControllerGrantId(i as u64))
            .collect::<BTreeSet<_>>();
        let mut ledger = EchoReservations::default();
        let (port, mut output) = output();
        ledger.send(a, &ids, || output.send(event(a))).unwrap();
        assert_eq!(
            ledger.send(b, &ids, || output.send(event(b))),
            Err(EchoReservationFault::Exhausted)
        );
        assert_eq!(port.sent_events(), [event(a)]);
        assert_eq!(ledger.active_addresses(&ids), BTreeSet::from([a]));
        // Reuse on the same address adds no pair. Retirement permits a
        // new address only after actual old grants are no longer current.
        ledger.send(a, &ids, || output.send(event(a))).unwrap();
        assert_eq!(ledger.active_addresses(&BTreeSet::new()), BTreeSet::new());
        ledger
            .send(b, &BTreeSet::from([ControllerGrantId(5000)]), || {
                output.send(event(b))
            })
            .unwrap();
        assert_eq!(
            ledger.active_addresses(&BTreeSet::from([ControllerGrantId(5000)])),
            BTreeSet::from([b])
        );
    }
}

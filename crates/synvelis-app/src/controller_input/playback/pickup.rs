//! Pickup examines normalized, legally quantized *reference* values.
//! It neither authorizes input nor performs or reports a parameter write.

use synvelis_project::{ControllerRange, Error, ParameterTarget, control::quantize_value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PickupDecision {
    Waiting,
    OutOfRange,
    MatchedReference,
    Write(f64),
}

/// The decision may be installed only once, synchronously, after the
/// real owner accepts it. A failed writer/clock check retires the state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PickupProposal {
    pub decision: PickupDecision,
    pub next: PickupState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PickupState {
    last_physical: Option<f64>,
    expected_reference: Option<f64>,
    acquired: bool,
}

impl PickupState {
    /// Use the same authored range and target-kind quantization as the
    /// project contract. Reversed and discrete ranges remain legal.
    ///
    /// No epsilon or raw-value clamping is used: continuous crossings
    /// are closed intervals; discrete equality means the same legal step.
    #[allow(clippy::float_cmp)]
    pub fn propose(
        self,
        range: ControllerRange,
        target: &ParameterTarget,
        raw: u8,
        reference: f64,
    ) -> Result<PickupProposal, Error> {
        if target.is_readonly() || !reference.is_finite() || !(0.0..=1.0).contains(&reference) {
            return Err(Error::Validation(
                "controller pickup reference unavailable".into(),
            ));
        }
        let mapped = range.map_value(raw, target)?;
        let first = range.map_value(0, target)?;
        let last = range.map_value(127, target)?;
        let reference = quantize_value(target.kind, reference);
        if !(first.min(last)..=first.max(last)).contains(&reference) {
            return Ok(PickupProposal {
                decision: PickupDecision::OutOfRange,
                next: Self::default(),
            });
        }
        // A different observed reference has priority over a physical
        // position held by this owner. Do not use an interval from before
        // that change, even if it would have crossed the new reference.
        let same_reference = self.expected_reference == Some(reference);
        let crossed = same_reference
            && self
                .last_physical
                .is_some_and(|prior| (prior.min(mapped)..=prior.max(mapped)).contains(&reference));
        let acquired = mapped == reference || crossed || (same_reference && self.acquired);
        let (decision, expected_reference) = if !acquired {
            (PickupDecision::Waiting, reference)
        } else if mapped == reference {
            // A matched first sample or a repeated legal step has no
            // value side effect (including no empty gesture or Undo).
            (PickupDecision::MatchedReference, reference)
        } else {
            (PickupDecision::Write(mapped), mapped)
        };
        Ok(PickupProposal {
            decision,
            next: Self {
                last_physical: Some(mapped),
                expected_reference: Some(expected_reference),
                acquired,
            },
        })
    }
}

pub(super) const IDLE_MS: u64 = 250;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum IdleBoundary {
    Idle,
    Active,
    End,
    ClockRegressed,
}

/// Non-RT virtual monotonic idle-group clock. Never used as a music
/// timestamp. The caller tests the boundary *before* admitting a sample.
#[derive(Copy, Clone, Debug, Default)]
pub(super) struct GestureIdle {
    last_input_ms: Option<u64>,
}

impl GestureIdle {
    #[must_use]
    pub const fn boundary(self, now_ms: u64) -> IdleBoundary {
        match self.last_input_ms {
            None => IdleBoundary::Idle,
            Some(last) => match now_ms.checked_sub(last) {
                None => IdleBoundary::ClockRegressed,
                Some(elapsed) if elapsed >= IDLE_MS => IdleBoundary::End,
                Some(_) => IdleBoundary::Active,
            },
        }
    }

    /// Record genuine input activity after an admitted gesture begins.
    /// A repeated value need not emit a point to count as activity.
    /// The previous group must be ended or retired before restarting.
    pub fn note_input(&mut self, now_ms: u64) -> Result<(), IdleBoundary> {
        match self.boundary(now_ms) {
            IdleBoundary::Idle | IdleBoundary::Active => {
                self.last_input_ms = Some(now_ms);
                Ok(())
            }
            boundary => Err(boundary),
        }
    }

    pub fn clear(&mut self) {
        self.last_input_ms = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synvelis_project::{
        ParameterTargetId, StripId, ValueKind,
        control::{ControlModel, MASTER_FADER_RAW},
    };

    fn target(kind: ValueKind) -> ParameterTarget {
        let mut target = ControlModel::bootstrap(StripId::new(1)).targets
            [&ParameterTargetId::new(MASTER_FADER_RAW)]
            .clone();
        target.kind = kind;
        target
    }

    fn observe(
        state: &mut PickupState,
        range: ControllerRange,
        target: &ParameterTarget,
        raw: u8,
        reference: f64,
    ) -> PickupDecision {
        let proposal = state.propose(range, target, raw, reference).unwrap();
        // Tests act as the accepting owner. Product installs a write
        // candidate only after the existing gesture/dispatch admission.
        *state = proposal.next;
        proposal.decision
    }

    #[test]
    fn continuous_pickup_crosses_inclusive_reference_and_does_not_write_equal_values() {
        let target = target(ValueKind::Continuous);
        let mut state = PickupState::default();
        let range = ControllerRange::default();
        assert_eq!(
            observe(&mut state, range, &target, 0, 0.5),
            PickupDecision::Waiting
        );
        let middle = 64.0_f64 / 127.0;
        assert_eq!(
            observe(&mut state, range, &target, 64, 0.5),
            PickupDecision::Write(middle)
        );
        assert_eq!(
            observe(&mut state, range, &target, 64, middle),
            PickupDecision::MatchedReference
        );
        assert_eq!(
            observe(&mut state, range, &target, 127, middle),
            PickupDecision::Write(1.0)
        );

        let mut endpoint = PickupState::default();
        assert_eq!(
            observe(&mut endpoint, range, &target, 127, 1.0),
            PickupDecision::MatchedReference
        );
        assert_eq!(
            observe(&mut endpoint, range, &target, 0, 1.0),
            PickupDecision::Write(0.0)
        );
    }

    #[test]
    fn near_crossing_does_not_use_tolerance_and_external_reference_change_resets() {
        let target = target(ValueKind::Continuous);
        let range = ControllerRange::default();
        let mut state = PickupState::default();
        let near = f64::from_bits((64.0_f64 / 127.0).to_bits() + 1);
        assert_eq!(
            observe(&mut state, range, &target, 64, near),
            PickupDecision::Waiting
        );
        assert_eq!(
            observe(&mut state, range, &target, 65, near),
            PickupDecision::Write(65.0 / 127.0)
        );
        // Crossing 0.51 now would use an interval from before a different
        // source changed the reference. A new physical observation starts.
        assert_eq!(
            observe(&mut state, range, &target, 0, 0.51),
            PickupDecision::Waiting
        );
        assert_eq!(
            observe(&mut state, range, &target, 127, 0.51),
            PickupDecision::Write(1.0)
        );
    }

    #[test]
    fn reversed_range_is_exact_and_outside_cannot_accumulate_pending_crossings() {
        let target = target(ValueKind::Continuous);
        let range = ControllerRange::new(0.75, 0.25).unwrap();
        let mut state = PickupState::default();
        assert_eq!(
            observe(&mut state, range, &target, 0, 0.875),
            PickupDecision::OutOfRange
        );
        assert_eq!(
            observe(&mut state, range, &target, 127, 0.5),
            PickupDecision::Waiting
        );
        assert_eq!(
            observe(&mut state, range, &target, 0, 0.5),
            PickupDecision::Write(0.75)
        );
        assert_eq!(
            observe(&mut state, range, &target, 127, 0.75),
            PickupDecision::Write(0.25)
        );
        assert!(state.propose(range, &target, 128, 0.25).is_err());
        for reference in [f64::NAN, f64::INFINITY, -0.01, 1.01] {
            assert!(state.propose(range, &target, 64, reference).is_err());
        }
    }

    #[test]
    fn legal_five_step_and_boolean_pickup_use_step_equality() {
        let target = target(ValueKind::Stepped { steps: 5 });
        let range = ControllerRange::default();
        let mut state = PickupState::default();
        assert_eq!(
            observe(&mut state, range, &target, 0, 0.5),
            PickupDecision::Waiting
        );
        assert_eq!(
            observe(&mut state, range, &target, 32, 0.5),
            PickupDecision::Waiting
        );
        assert_eq!(
            observe(&mut state, range, &target, 64, 0.5),
            PickupDecision::MatchedReference
        );
        assert_eq!(
            observe(&mut state, range, &target, 95, 0.5),
            PickupDecision::Write(0.75)
        );
        assert_eq!(
            observe(&mut state, range, &target, 96, 0.75),
            PickupDecision::MatchedReference
        );
        assert_eq!(
            observe(&mut state, range, &target, 127, 0.75),
            PickupDecision::Write(1.0)
        );

        let boolean_target = self::target(ValueKind::Boolean);
        let mut boolean = PickupState::default();
        assert_eq!(
            observe(&mut boolean, range, &boolean_target, 63, 1.0),
            PickupDecision::Waiting
        );
        assert_eq!(
            observe(&mut boolean, range, &boolean_target, 64, 1.0),
            PickupDecision::MatchedReference
        );
        assert_eq!(
            observe(&mut boolean, range, &boolean_target, 127, 1.0),
            PickupDecision::MatchedReference
        );
        assert_eq!(
            observe(&mut boolean, range, &boolean_target, 0, 1.0),
            PickupDecision::Write(0.0)
        );
    }

    #[test]
    fn failed_writer_proposal_has_no_effect_until_installed() {
        let target = target(ValueKind::Continuous);
        let range = ControllerRange::default();
        let mut state = PickupState::default();
        assert_eq!(
            observe(&mut state, range, &target, 0, 0.5),
            PickupDecision::Waiting
        );
        let pending = state;
        assert_eq!(
            state.propose(range, &target, 127, 0.5).unwrap().decision,
            PickupDecision::Write(1.0)
        );
        assert_eq!(state, pending);
        // Rejecting an attempted write retires the owner/physical history.
        state = PickupState::default();
        assert_eq!(
            observe(&mut state, range, &target, 127, 0.5),
            PickupDecision::Waiting
        );
    }

    #[test]
    fn idle_group_boundary_is_inclusive_monotonic_and_does_not_reissue_values() {
        let mut idle = GestureIdle::default();
        assert_eq!(idle.boundary(0), IdleBoundary::Idle);
        idle.note_input(1000).unwrap();
        assert_eq!(idle.boundary(1249), IdleBoundary::Active);
        assert_eq!(idle.boundary(1250), IdleBoundary::End);
        assert_eq!(idle.boundary(1251), IdleBoundary::End);
        assert_eq!(idle.note_input(1250), Err(IdleBoundary::End));
        idle.clear();
        idle.note_input(1250).unwrap();
        idle.note_input(1250).unwrap(); // same monotonic tick
        idle.note_input(1499).unwrap(); // genuine repeat extends inactivity
        assert_eq!(idle.boundary(1748), IdleBoundary::Active);
        assert_eq!(idle.boundary(1749), IdleBoundary::End);
        assert_eq!(idle.boundary(1498), IdleBoundary::ClockRegressed);
        assert_eq!(idle.note_input(1498), Err(IdleBoundary::ClockRegressed));
        // A very large monotonic clock does not overflow last + 250.
        idle.clear();
        idle.note_input(u64::MAX - 10).unwrap();
        assert_eq!(idle.boundary(u64::MAX), IdleBoundary::Active);
    }
}

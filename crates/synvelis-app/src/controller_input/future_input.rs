//! Bounded non-RT retention of already timestamp-qualified CC samples.
//! Readiness is only device reservation coverage, not transport or delivery.

use super::{
    ClockAnchor, ClockDomainId, ControllerCcSample, ControllerClockWitness, ControllerGrantId,
    ControllerLearnId, MAX_READ, ProjectRevision, TimestampProvenance, map_stamp_to_frame,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    Normal,
    Learn(ControllerLearnId),
}

/// The actual input owner supplies every field at the current read boundary.
/// `lookahead_frames` is an upper bound from an independently qualified
/// reservation geometry, not a transport position, tick or prediction.
/// A zero bound preserves refusal of all future samples.
#[derive(Clone, Copy)]
pub(super) struct ReadContext<'a> {
    pub grant: ControllerGrantId,
    pub revision: ProjectRevision,
    pub generation: u64,
    pub witness: &'a ControllerClockWitness,
    pub anchor: ClockAnchor,
    pub purpose: Purpose,
    pub accept_after: u64,
    pub lookahead_frames: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FutureFault {
    Retired,
    ChangedOwner,
    UnadvancedWitness,
    UntrustedSample,
    NonMonotonic,
    Capacity,
    TooFar,
    UnreachedAtNextWitness,
    FutureLearnUnsupported,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Refused {
    pub kind: FutureFault,
    pub discarded_pending: usize,
    pub discarded_read: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ReadCandidates {
    pub ready: Vec<ControllerCcSample>,
    pub held: usize,
    pub retired: usize,
    pub echo_suppressed: usize,
}

struct Basis {
    grant: ControllerGrantId,
    revision: ProjectRevision,
    generation: u64,
    witness: ControllerClockWitness,
    anchor: ClockAnchor,
    purpose: Purpose,
}

impl From<ReadContext<'_>> for Basis {
    fn from(context: ReadContext<'_>) -> Self {
        Self {
            grant: context.grant,
            revision: context.revision,
            generation: context.generation,
            witness: context.witness.clone(),
            anchor: context.anchor,
            purpose: context.purpose,
        }
    }
}

/// One grant-local finite candidate queue. Its owner must retire it when
/// closing the actual subscription. An invalid batch retires the whole
/// queue and cannot expose a partial ready prefix.
pub(super) struct PendingCc {
    basis: Basis,
    pending: Vec<ControllerCcSample>,
    retired: bool,
}

struct QualifiedBatch {
    ready: Vec<ControllerCcSample>,
    pending: Vec<ControllerCcSample>,
    retired: usize,
    echo_suppressed: usize,
}

impl PendingCc {
    pub fn new(context: ReadContext<'_>) -> Self {
        Self {
            basis: context.into(),
            pending: Vec::new(),
            retired: false,
        }
    }

    pub fn retire(&mut self) -> usize {
        self.retired = true;
        let count = self.pending.len();
        self.pending.clear();
        count
    }

    /// Recheck every candidate against the exact current source anchor
    /// and real reservation witness. Previous revision/generation/phase/watermark
    /// and current echo reservations are not a reusable authority.
    /// No current or deferred sample is delivered to an engine here.
    pub fn observe(
        &mut self,
        context: ReadContext<'_>,
        samples: &[ControllerCcSample],
        reserved: impl Fn(&ControllerCcSample) -> bool,
    ) -> Result<ReadCandidates, Refused> {
        match self.qualify(context, samples, &reserved) {
            Ok(batch) => {
                self.basis = context.into();
                self.pending = batch.pending;
                Ok(ReadCandidates {
                    ready: batch.ready,
                    held: self.pending.len(),
                    retired: batch.retired,
                    echo_suppressed: batch.echo_suppressed,
                })
            }
            Err(kind) => {
                let discarded_pending = self.retire();
                Err(Refused {
                    kind,
                    discarded_pending,
                    discarded_read: samples.len(),
                })
            }
        }
    }

    fn qualify(
        &self,
        context: ReadContext<'_>,
        samples: &[ControllerCcSample],
        reserved: &impl Fn(&ControllerCcSample) -> bool,
    ) -> Result<QualifiedBatch, FutureFault> {
        if self.retired {
            return Err(FutureFault::Retired);
        }
        if self.basis.grant != context.grant
            || self.basis.anchor != context.anchor
            || !self.basis.witness.same_owner(context.witness)
            || context.accept_after > context.witness.now.frame()
        {
            return Err(FutureFault::ChangedOwner);
        }
        let advanced = context.witness.now.frame() > self.basis.witness.now.frame();
        if !advanced && !samples.is_empty() {
            return Err(FutureFault::UnadvancedWitness);
        }
        let same_intent = self.basis.revision == context.revision
            && self.basis.generation == context.generation
            && self.basis.purpose == context.purpose;
        let previous = if same_intent {
            self.pending.as_slice()
        } else {
            &[]
        };
        let total = previous
            .len()
            .checked_add(samples.len())
            .filter(|len| *len <= MAX_READ)
            .ok_or(FutureFault::Capacity)?;
        let mut result = QualifiedBatch {
            ready: Vec::with_capacity(total),
            pending: Vec::new(),
            retired: self.pending.len() - previous.len(),
            echo_suppressed: 0,
        };
        let mut last = None;
        for (is_previous, sample) in previous
            .iter()
            .map(|sample| (true, sample))
            .chain(samples.iter().map(|sample| (false, sample)))
        {
            Self::validate_sample(context, sample)?;
            let coordinate = (sample.stamp.ticks, sample.frame.frame());
            if last
                .is_some_and(|prior: (u64, u64)| coordinate.0 < prior.0 || coordinate.1 < prior.1)
            {
                return Err(FutureFault::NonMonotonic);
            }
            last = Some(coordinate);
            if sample.frame.frame() <= context.accept_after {
                result.retired += 1;
                continue;
            }
            let now = context.witness.now.frame();
            if !is_previous && sample.frame.frame() > now {
                if context.purpose != Purpose::Normal {
                    return Err(FutureFault::FutureLearnUnsupported);
                }
                if sample.frame.frame() - now > u64::from(context.lookahead_frames) {
                    return Err(FutureFault::TooFar);
                }
            }
            if reserved(sample) {
                result.echo_suppressed += 1;
                continue;
            }
            if sample.frame.frame() <= now {
                // A same-witness poll cannot make a previous future
                // sample current. Every ready sample has a real
                // observed reservation covering its original frame.
                result.ready.push(*sample);
            } else {
                if is_previous && advanced {
                    // Never wait an unbounded number of callbacks
                    // or extrapolate an unobserved reservation.
                    return Err(FutureFault::UnreachedAtNextWitness);
                }
                result.pending.push(*sample);
            }
        }
        Ok(result)
    }

    fn validate_sample(
        context: ReadContext<'_>,
        sample: &ControllerCcSample,
    ) -> Result<(), FutureFault> {
        if sample.grant != context.grant
            || sample.stamp.domain == ClockDomainId::UNKNOWN
            || sample.stamp.provenance == TimestampProvenance::Estimated
            || sample.value > 127
            || sample.controller.get() >= 120
            || !sample.frame.same_epoch(context.witness.now)
        {
            return Err(FutureFault::UntrustedSample);
        }
        let mapped = map_stamp_to_frame(
            &sample.stamp,
            &context.anchor,
            context.witness.frame_base,
            context.witness.now,
        )
        .map_err(|_| FutureFault::UntrustedSample)?;
        if mapped.provenance == TimestampProvenance::Estimated || mapped.frame != sample.frame {
            return Err(FutureFault::UntrustedSample);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

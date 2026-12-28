//! One revocable reference per master control, valid for one call only.
//! The callback never owns a ticket, allocates, retries or waits.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering, fence},
};

use ruviform_media_core::EngineFrame;
use synvelis_project::{ParameterRole, control::ManualReference};

use super::{CallbackClock, ObservedCallback, RoutingControl};

/// Refusal at the split master's current callback boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MasterQueueError {
    /// An earlier ticket for this control is still outstanding.
    QueueFull,
    /// Wrong owner, changed graph, missed boundary or exhausted clock.
    Stale,
    /// This processor cannot apply the requested reference.
    Unsupported,
}

#[derive(Debug, Default)]
pub(super) struct MasterSlot {
    supported: AtomicBool,
    // Zero is free. Each nonzero even ticket can be claimed once (odd).
    ticket: AtomicU64,
    at_entry: AtomicU64,
    call: AtomicU64,
    generation: AtomicU64,
    value: AtomicU64,
    weight: AtomicU64,
}

impl MasterSlot {
    pub(super) fn snapshot(&self) {
        self.at_entry
            .store(self.ticket.load(Ordering::Acquire), Ordering::Relaxed);
    }

    pub(super) fn take(
        &self,
        supported: bool,
        call: u64,
        generation: u64,
    ) -> Option<ManualReference> {
        self.supported.store(supported, Ordering::Relaxed);
        let ticket = self.at_entry.load(Ordering::Relaxed);
        if !supported
            || ticket == 0
            || ticket & 1 != 0
            || self.call.load(Ordering::Relaxed) != call
            || self.generation.load(Ordering::Relaxed) != generation
        {
            return None;
        }
        let reference = ManualReference {
            value: f64::from_bits(self.value.load(Ordering::Relaxed)),
            automation_weight: f64::from_bits(self.weight.load(Ordering::Relaxed)),
        };
        // Snapshot before claiming. Cancellation and replacement can race
        // this read, but no replacement reuses the observed ticket.
        fence(Ordering::Acquire);
        self.ticket
            .compare_exchange(ticket, ticket | 1, Ordering::AcqRel, Ordering::Relaxed)
            .ok()
            .map(|_| reference)
    }
}

/// Non-RT ownership of one queued reference. Dropping it revokes a
/// pending claim. Nothing retracts samples already taken by the strip.
#[derive(Debug)]
#[must_use]
pub struct QueuedMasterReference {
    clock: Arc<CallbackClock>,
    index: usize,
    ticket: u64,
    sequence: u64,
}

impl QueuedMasterReference {
    /// True if this revoked an unclaimed reference. A call that already
    /// took it can still be confirmed against its completed observation.
    #[must_use]
    pub fn cancel_pending(&self) -> bool {
        self.clock.master[self.index]
            .ticket
            .compare_exchange(self.ticket, 1, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }

    /// A completed call of this master claimed the reference. This is
    /// neither a plugin install nor a plugin parameter report.
    #[must_use]
    pub fn delivered_in(&self, current: &ObservedCallback) -> bool {
        Arc::ptr_eq(&self.clock, &current.owner)
            && self.sequence == current.sequence
            && self.clock.master[self.index].ticket.load(Ordering::Acquire) == self.ticket | 1
    }
}

impl Drop for QueuedMasterReference {
    fn drop(&mut self) {
        // The sole producer never overwrites an outstanding ticket.
        self.clock.master[self.index]
            .ticket
            .store(0, Ordering::Release);
    }
}

impl RoutingControl {
    /// Queue only at the measured terminal cursor. The actual next call
    /// must run this generation's master. Its length is never predicted.
    /// Skips, zero-length calls and failed activations cannot replay it.
    ///
    /// # Errors
    /// See [`MasterQueueError`]. No generic semantic queue is used.
    pub fn queue_master_reference(
        &mut self,
        boundary: &ObservedCallback,
        frame: EngineFrame,
        role: ParameterRole,
        reference: ManualReference,
    ) -> Result<QueuedMasterReference, MasterQueueError> {
        let index = match role {
            ParameterRole::Fader => 0,
            ParameterRole::Pan => 1,
            _ => return Err(MasterQueueError::Unsupported),
        };
        let current = self.observed_callback().ok_or(MasterQueueError::Stale)?;
        let max =
            u64::try_from(self.engine.engine.block_frames).map_err(|_| MasterQueueError::Stale)?;
        if !current.same_graph(boundary)
            || current.sequence != boundary.sequence
            || current.device_end != frame
            || frame.frame().checked_add(max).is_none()
            || current
                .block
                .call_start_frame
                .checked_add(u64::from(current.block.call_frames))
                .and_then(|end| end.checked_add(max))
                .is_none()
            || current
                .graph
                .end
                .value()
                .checked_add_unsigned(max)
                .is_none()
        {
            return Err(MasterQueueError::Stale);
        }
        let slot = &current.owner.master[index];
        if !slot.supported.load(Ordering::Relaxed)
            || !(0.0..=1.0).contains(&reference.value)
            || !(0.0..=1.0).contains(&reference.automation_weight)
        {
            return Err(MasterQueueError::Unsupported);
        }
        if slot.ticket.load(Ordering::Acquire) != 0 {
            return Err(MasterQueueError::QueueFull);
        }
        let sequence = current
            .sequence
            .checked_add(2)
            .ok_or(MasterQueueError::Stale)?;
        let ticket = self
            .master_ticket
            .checked_add(2)
            .ok_or(MasterQueueError::Stale)?;
        self.master_ticket = ticket;
        fence(Ordering::Release);
        slot.call.store(sequence - 1, Ordering::Relaxed);
        slot.generation
            .store(current.block.generation, Ordering::Relaxed);
        slot.value
            .store(reference.value.to_bits(), Ordering::Relaxed);
        slot.weight
            .store(reference.automation_weight.to_bits(), Ordering::Relaxed);
        slot.ticket.store(ticket, Ordering::Release);
        if !current.is_latest()
            && slot
                .ticket
                .compare_exchange(ticket, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            return Err(MasterQueueError::Stale);
        }
        Ok(QueuedMasterReference {
            clock: current.owner,
            index,
            ticket,
            sequence,
        })
    }
}

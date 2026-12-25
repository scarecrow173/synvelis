//! Opt-in, session-local retention and read-only preview of sealed loop
//! automation takes. Capture and selection never arm playback or write a schema.

/// Explicit approval and single-writer merge for a selected retained take.
pub mod merge;

use std::collections::BTreeMap;

use ruviform_media_core::ClockEpochId;
use synvelis_project::{BeatPoint, Project, ProjectId, ProjectRevision};

use super::{
    ControlSession, LoopPassId, PlaybackStatus, RecordingTransaction, RecordingTransactionId,
    RecordingTxnState, SealReason,
};

const TAKE_CAP: usize = 64;
const ENTRY_CAP: usize = 262_144;

/// Bound on retained passes and aggregate point/metadata entries.
/// Buffers are charged by reserved capacity, not just populated length.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomationTakeLimits {
    takes: usize,
    entries: usize,
}

impl AutomationTakeLimits {
    /// Reject zero and requests above 64 passes or 262,144 entries.
    ///
    /// # Errors
    /// Returns [`AutomationTakeError::InvalidLimits`] for an invalid bound.
    pub fn new(takes: usize, entries: usize) -> Result<Self, AutomationTakeError> {
        if !(1..=TAKE_CAP).contains(&takes) || !(1..=ENTRY_CAP).contains(&entries) {
            return Err(AutomationTakeError::InvalidLimits);
        }
        Ok(Self { takes, entries })
    }
}

/// Why an explicit opt-in, retain, or select was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomationTakeError {
    /// At least one bound is zero or above its hard limit.
    InvalidLimits,
    /// A collection already exists; explicitly finish it first.
    AlreadyEnabled,
    /// Capturing takes requires a rolling loop with no pending write.
    NotReady,
    /// There is no capture collection.
    Disabled,
    /// A non-wrap boundary ended capture; retained takes are still inspectable.
    CaptureClosed,
    /// The caller's transaction id is not the pending transaction.
    WrongTransaction,
    /// The transaction is not a fresh pending pass sealed by loop wrap.
    NotSealed,
    /// The queue still owns deliveries from the pass; no lossless proof yet.
    PendingDelivery,
    /// The pass has no points or its delivery/gap ledger is incomplete.
    Incomplete,
    /// Project, revision, epoch, loop or target/lane basis drifted.
    ContextChanged,
    /// The collection cannot retain more entries or passes.
    Capacity,
    /// The requested preview id does not belong to this collection.
    UnknownTake,
}

#[derive(Debug)]
struct CapturePins {
    project: ProjectId,
    revision: ProjectRevision,
    epoch: ClockEpochId,
    loop_range: (BeatPoint, BeatPoint),
}

/// Owned session-local take records, never an active project series.
/// Capturing, inspecting, choosing and finishing do not touch Project/Undo.
#[derive(Debug)]
pub struct RetainedAutomationTakes {
    pins: CapturePins,
    accepting: bool,
    limits: AutomationTakeLimits,
    charged: usize,
    passes: BTreeMap<RecordingTransactionId, RecordingTransaction>,
    selected: Option<RecordingTransactionId>,
    failed_wrap_flush: Option<RecordingTransactionId>,
    pending_merge: Option<merge::PendingAutomationMerge>,
    merge_basis_retired: bool,
}

impl RetainedAutomationTakes {
    /// True until a non-wrap recording boundary ends this collection.
    /// A specific pass still needs matching pins, delivery, and capacity.
    #[must_use]
    pub const fn capture_open(&self) -> bool {
        self.accepting
    }

    /// Retained transactions in monotonic transaction-id order.
    #[must_use]
    pub fn passes(&self) -> &BTreeMap<RecordingTransactionId, RecordingTransaction> {
        &self.passes
    }

    /// The selected take for inert inspection, if any.
    #[must_use]
    pub fn selected(&self) -> Option<&RecordingTransaction> {
        self.selected.and_then(|id| self.passes.get(&id))
    }

    /// Retained loop range in half-open project coordinates.
    #[must_use]
    pub const fn loop_range(&self) -> (BeatPoint, BeatPoint) {
        self.pins.loop_range
    }

    pub(super) fn close_capture(&mut self) {
        self.accepting = false;
        self.pending_merge = None;
    }

    pub(super) fn note_failed_wrap_flush(&mut self, id: RecordingTransactionId) {
        self.failed_wrap_flush = Some(id);
    }

    fn verify_pass(
        &self,
        c: &ControlSession,
        project: &Project,
        revision: ProjectRevision,
        tx: &RecordingTransaction,
    ) -> Result<usize, AutomationTakeError> {
        use AutomationTakeError as Refusal;
        if !self.accepting {
            return Err(Refusal::CaptureClosed);
        }
        if tx.sealed != Some(SealReason::LoopWrap) || tx.state != RecordingTxnState::Pending {
            return Err(Refusal::NotSealed);
        }
        if !c.record_consumer.is_empty() {
            return Err(Refusal::PendingDelivery);
        }
        if self.failed_wrap_flush == Some(tx.id)
            || tx.record_dropped > 0
            || tx.record_gaps_merged > 0
            || tx.deliveries_dropped > 0
            || !tx.record_gaps.is_empty()
            || !tx.segments.values().any(|points| !points.is_empty())
            || tx
                .segments
                .values()
                .flatten()
                .any(|point| !(0. ..=1.).contains(&point.value))
        {
            return Err(Refusal::Incomplete);
        }
        if !self.matches_context(c, project, revision, tx) {
            return Err(Refusal::ContextChanged);
        }
        if self.passes.len() >= self.limits.takes {
            return Err(Refusal::Capacity);
        }
        charge(tx)
            .and_then(|entries| self.charged.checked_add(entries))
            .filter(|&new_charge| new_charge <= self.limits.entries)
            .ok_or(Refusal::Capacity)
    }

    fn matches_context(
        &self,
        c: &ControlSession,
        project: &Project,
        revision: ProjectRevision,
        tx: &RecordingTransaction,
    ) -> bool {
        c.playback.status == PlaybackStatus::Playing
            && self.pins.project == project.project_id
            && self.pins.revision == revision
            && tx.fixed_revision == revision
            && self.pins.epoch == c.playback.epoch
            && tx.epoch == self.pins.epoch
            && c.playback.loop_range == Some(self.pins.loop_range)
            && tx.pass >= LoopPassId(1)
            && tx.pass < c.playback.pass
            && tx.started_at >= self.pins.loop_range.0
            && tx.started_at < self.pins.loop_range.1
            && tx.fixed_lanes.len() == tx.fixed_scopes.len()
            && tx.fixed_lanes.iter().all(|(target, lane)| {
                project
                    .control
                    .lanes
                    .get(lane)
                    .is_some_and(|l| l.target == *target)
                    && project.control.targets.get(target).is_some_and(|p| {
                        tx.fixed_scopes.get(target) == Some(&(p.owner, p.time_scope))
                    })
            })
            && self.passes.last_key_value().is_none_or(|(_, last)| {
                last.pass < tx.pass
                    && last.fixed_targets == tx.fixed_targets
                    && last.fixed_lanes == tx.fixed_lanes
                    && last.fixed_scopes == tx.fixed_scopes
            })
    }
}

/// One conservative entry charge for each owned map key, target slot,
/// point, delivered-interval, and gap buffer slot.
fn charge(tx: &RecordingTransaction) -> Option<usize> {
    [
        tx.fixed_targets.capacity(),
        tx.fixed_lanes.len(),
        tx.fixed_scopes.len(),
        tx.coverage_end.len(),
        tx.segments.len(),
        tx.deliveries.len(),
        tx.record_gaps.len(),
    ]
    .into_iter()
    .chain(tx.segments.values().map(Vec::capacity))
    .chain(tx.deliveries.values().map(Vec::capacity))
    .chain(tx.record_gaps.values().map(Vec::capacity))
    .try_fold(1, usize::checked_add)
}

impl ControlSession {
    pub(crate) fn begin_automation_takes(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        limits: AutomationTakeLimits,
    ) -> Result<(), AutomationTakeError> {
        if self.retained_takes.is_some() {
            return Err(AutomationTakeError::AlreadyEnabled);
        }
        let Some(loop_range) = self.playback.loop_range else {
            return Err(AutomationTakeError::NotReady);
        };
        if self.playback.status != PlaybackStatus::Playing
            || self.recording.is_some()
            || !self.record_consumer.is_empty()
        {
            return Err(AutomationTakeError::NotReady);
        }
        self.retained_takes = Some(RetainedAutomationTakes {
            pins: CapturePins {
                project: project.project_id,
                revision,
                epoch: self.playback.epoch,
                loop_range,
            },
            accepting: true,
            limits,
            charged: 0,
            passes: BTreeMap::new(),
            selected: None,
            failed_wrap_flush: None,
            pending_merge: None,
            merge_basis_retired: false,
        });
        Ok(())
    }

    pub(crate) fn retain_automation_take(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        id: RecordingTransactionId,
    ) -> Result<(), AutomationTakeError> {
        let takes = self
            .retained_takes
            .as_ref()
            .ok_or(AutomationTakeError::Disabled)?;
        let tx = self
            .recording
            .as_ref()
            .filter(|tx| tx.id == id)
            .ok_or(AutomationTakeError::WrongTransaction)?;
        let new_charge = takes.verify_pass(self, project, revision, tx)?;
        // No fallible admission step follows consuming the pending pass.
        // Both borrows are exclusive session state on the non-RT caller.
        let takes = self
            .retained_takes
            .as_mut()
            .ok_or(AutomationTakeError::Disabled)?;
        let tx = self
            .recording
            .take()
            .ok_or(AutomationTakeError::WrongTransaction)?;
        self.recording_loop_end = None;
        takes.passes.insert(id, tx);
        takes.charged = new_charge;
        Ok(())
    }

    /// Access the retained collection for inspection without changing selection.
    #[must_use]
    pub const fn retained_automation_takes(&self) -> Option<&RetainedAutomationTakes> {
        self.retained_takes.as_ref()
    }

    /// Select a retained pass for preview only; no writers or Project are changed.
    ///
    /// # Errors
    /// Returns [`AutomationTakeError::Disabled`] or [`AutomationTakeError::UnknownTake`].
    pub fn select_automation_take(
        &mut self,
        id: RecordingTransactionId,
    ) -> Result<(), AutomationTakeError> {
        let takes = self
            .retained_takes
            .as_mut()
            .ok_or(AutomationTakeError::Disabled)?;
        if !takes.passes.contains_key(&id) {
            return Err(AutomationTakeError::UnknownTake);
        }
        if takes.selected != Some(id) {
            takes.pending_merge = None;
            takes.selected = Some(id);
        }
        Ok(())
    }

    /// Finish capture and transfer the bounded in-memory collection to
    /// the caller for inspection. A separate pending pass remains pending.
    #[must_use]
    pub fn finish_automation_take_collection(&mut self) -> Option<RetainedAutomationTakes> {
        let mut collection = self.retained_takes.take()?;
        collection.close_capture();
        Some(collection)
    }
}

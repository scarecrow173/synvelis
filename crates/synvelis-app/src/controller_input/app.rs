//! Actual App ownership of the authored logical slot → current input
//! subscription binding. Physical capabilities never enter a Project
//! snapshot; reviewed Learn and stopped internal Off commits use the
//! existing single Project writer. Runtime domain previews are not delivery.

use std::collections::BTreeMap;

#[cfg(test)]
mod rolling_plugin;

use ruviform_audio_core::{
    midi_input::{MidiInputEnumerator, MidiInputInfo},
    midi_output::{MidiOutputEnumerator, MidiOutputInfo},
};
use ruviform_media_core::{ClockAnchor, EngineFrame, TimeBase};
use synvelis_player::routing_control::{
    CurrentControlError, CurrentPluginReadback, PluginReadbackBlock,
};
use synvelis_project::{
    Command, ControllerCcAddress, ControllerMapping, ControllerMappingId, ControllerMappingSpec,
    ControllerSourceId, Error as ProjectError, ParameterTargetId, ProjectOp, ProjectRevision,
    RoutingActivationState, controller::ProjectBaselineIdentity,
};

use synvelis_workspace::{GestureEnd, ProjectSession};

use super::{
    ControllerClockWitness, ControllerGrantId, ControllerInputFault, ControllerInputOwner,
    ControllerLearnCandidate, ControllerLearnId, ControllerLearnStatus, ControllerPortChoice,
    ControllerRead, PendingAdmission,
    feedback::{AppFeedback, FeedbackOutcome, OutputChoice, OutputFault, OutputGrantStamp},
    playback::{
        ControllerPlayback, LiveAccess, PlaybackBlock, ReadOwner, ReadTransport, SampleOutcome,
    },
    rolling::{RollingBoundary, RollingHistory},
};
use crate::{
    SessionRoutingControl, SessionRoutingEngine, SynvelisApp, midi_input::ControllerPortConflict,
};

fn plugin_stage_block(error: &CurrentControlError) -> PlaybackBlock {
    use ruviform_audio_plugin_bridge::ScheduledControlError;
    use synvelis_player::{BoundarySessionError, BoundaryStageError};
    match error {
        CurrentControlError::Stage(BoundaryStageError::Session(
            BoundarySessionError::ScheduledControl(ScheduledControlError::Full),
        )) => PlaybackBlock::PluginQueueFull,
        CurrentControlError::Busy => PlaybackBlock::Busy,
        _ => PlaybackBlock::PluginStageRefused,
    }
}

/// An unavailable or rejected controller operation. Neither a port label
/// nor a previously observed MIDI event supplies authority.
#[derive(Debug, Clone, PartialEq)]
pub enum ControllerAppError {
    /// The current input owner rejected the operation.
    Input(ControllerInputFault),
    /// No current device-timeline observation is available.
    NoClock,
    /// The authored logical slot is missing.
    UnknownSlot(ControllerSourceId),
    /// The logical slot already owns a subscription.
    SlotAlreadyBound,
    /// The logical slot has no current input permission.
    UnboundSlot,
    /// An instrument/record/clock input already owns this endpoint.
    EndpointInUse,
    /// The existing input owner's identity cannot establish distinct endpoints.
    UnprovenOtherEndpoint,
    /// The selected semantic target does not exist.
    UnknownTarget(ParameterTargetId),
    /// The selected target is read-only.
    ReadOnlyTarget,
    /// Existing mapping requires an explicit replacement choice.
    ReplaceRequired,
    /// The submitted review no longer describes the exact live candidate.
    StaleReview,
    /// The authoritative Project transaction rejected the edit.
    Project(ProjectError),
}

impl std::fmt::Display for ControllerAppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "controller operation rejected: {self:?}")
    }
}
impl std::error::Error for ControllerAppError {}
impl From<ControllerInputFault> for ControllerAppError {
    fn from(value: ControllerInputFault) -> Self {
        Self::Input(value)
    }
}
impl From<ProjectError> for ControllerAppError {
    fn from(value: ProjectError) -> Self {
        Self::Project(value)
    }
}

/// Runtime status of a logical slot. This is a read-only observation,
/// never a persisted connection profile or a reusable permission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControllerSlotStatus {
    /// The authored source slot does not exist.
    Unknown,
    /// No current input grant.
    Unbound,
    /// The explicitly opened current handle.
    Connected {
        /// Backend namespace of the selected handle.
        backend: String,
        /// Backend-supplied port metadata for display/inspection.
        info: MidiInputInfo,
    },
    /// The previous owner was retired; a fresh explicit selection is needed.
    Blocked(ControllerInputFault),
}

/// Non-RT backend read evidence. A qualified domain preview or Off edit
/// is separately observed; no sample in this counter is an RT receipt.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ControllerReadObservation {
    /// Whether the current device cursor allowed an actual backend read.
    pub read_performed: bool,
    /// Number of events drained from that subscription.
    pub drained: usize,
    /// Qualified samples outside Learn, not delivered to an engine.
    /// Domain preview/commit observations are separately inspectable.
    pub not_routed: usize,
    /// Normal CCs with an exact position inside a completed rolling interval.
    pub rolling_late: usize,
    /// Newly read normal CCs rejected without a proven late position.
    pub discarded: usize,
    /// Backend-reported queue pressure notifications; these are not
    /// event loss, and actual dropped input retires the current grant.
    pub pressure_notifications: u64,
    /// Backend-reported unsupported messages, not learned.
    pub unsupported: u64,
    /// Qualified feedback-reserved events withheld before Learn and normal delivery.
    pub feedback_suppressed: usize,
    /// Qualified normal candidates waiting for one next actual device reservation.
    pub future_held: usize,
    /// Candidates retired by a changed intent, target ownership, watermark or Learn boundary.
    pub future_retired: usize,
}

/// The current Learn phase. The candidate itself is obtainable only through
/// a fresh, revision-aware review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControllerLearnProgress {
    /// No Learn has been armed.
    Idle,
    /// Waiting for a new qualified CC on the selected grant.
    Armed(ControllerLearnId),
    /// One address is frozen pending explicit user review.
    Candidate(ControllerLearnId),
    /// The pending Learn was cancelled without a Project edit.
    Cancelled(ControllerLearnId),
    /// The reviewed mapping was committed.
    Confirmed(ControllerLearnId),
    /// A stale, expired or otherwise invalid Learn is not confirmable.
    Blocked(ControllerLearnId, ControllerInputFault),
}

/// Opaque exact review of one observed input address and its current
/// authored-row conflict. Only the App's explicit confirmation entry
/// accepts this value, and then rechecks every owner/revision field.
#[derive(Clone, Debug, PartialEq)]
pub struct ControllerLearnReview {
    candidate: ControllerLearnCandidate,
    source: ControllerSourceId,
    address: ControllerCcAddress,
    existing: Option<ControllerMapping>,
}

impl ControllerLearnReview {
    /// Identity of the pending Learn.
    #[must_use]
    pub const fn id(&self) -> ControllerLearnId {
        self.candidate.id()
    }
    /// Project-local source selected for the observed handle.
    #[must_use]
    pub const fn source(&self) -> ControllerSourceId {
        self.source
    }
    /// Fixed semantic parameter selected when Learn was armed.
    #[must_use]
    pub const fn target(&self) -> ParameterTargetId {
        self.candidate.target()
    }
    /// Project revision the review refers to.
    #[must_use]
    pub const fn revision(&self) -> ProjectRevision {
        self.candidate.revision()
    }
    /// Frozen absolute MIDI1 address.
    #[must_use]
    pub const fn address(&self) -> ControllerCcAddress {
        self.address
    }
    /// Actual seven-bit observation; this value is not written to the target.
    #[must_use]
    pub const fn value(&self) -> u8 {
        self.candidate.sample.value
    }
    /// Exact backend stamp of the frozen physical observation.
    #[must_use]
    pub const fn stamp(&self) -> ruviform_media_core::InputStamp {
        self.candidate.sample.stamp
    }
    /// Qualified device-timeline frame, not a transport position.
    #[must_use]
    pub const fn frame(&self) -> EngineFrame {
        self.candidate.sample.frame
    }
    /// Existing authored row at this source/address, if any.
    #[must_use]
    pub const fn conflict(&self) -> Option<&ControllerMapping> {
        self.existing.as_ref()
    }
}

/// Explicit choice at the confirmation boundary.
#[derive(Clone, Debug, PartialEq)]
pub enum ControllerLearnChoice {
    /// Create only if the reviewed address has no mapping.
    Create,
    /// Replace exactly the reviewed row; retain its stable identity and
    /// authored range/takeover/feedback settings.
    Replace(ControllerMapping),
}

/// One successful authored mapping edit from the reviewed input.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ControllerLearnApplied {
    /// Authoritative mapping identity.
    pub mapping: ControllerMappingId,
    /// Revision after the single Project transaction.
    pub revision: ProjectRevision,
}

enum ClockRoute {
    Legacy(SessionRoutingEngine),
    Split(SessionRoutingControl),
}

impl ClockRoute {
    fn published_generation(&self, session: &ProjectSession) -> Option<u64> {
        let receipt = match self {
            Self::Legacy(engine) => engine.receipt(),
            Self::Split(engine) => engine.receipt(),
        }?;
        let key = receipt.build_key?;
        if key.project_id != session.project().project_id
            || key.project_revision != session.revision()
        {
            return None;
        }
        match receipt.state {
            RoutingActivationState::Published { generation, .. }
            | RoutingActivationState::Active { generation, .. } => Some(generation),
            _ => None,
        }
    }

    /// Query only the attached actual engine against its observed
    /// active graph, never the workspace's estimated report channel.
    fn current_plugin_feedback(
        &self,
        session: &ProjectSession,
        clock: &ControllerClockWitness,
        generation: u64,
        target: ParameterTargetId,
    ) -> Option<CurrentPluginReadback> {
        let current = || match self {
            Self::Legacy(engine) => engine
                .controller_clock_witness_with_generation(session.controller().baseline_identity()),
            Self::Split(engine) => engine
                .controller_clock_witness_with_generation(session.controller().baseline_identity()),
        };
        let same_owner = |(actual, active): (ControllerClockWitness, u64)| {
            active == generation && actual.same_owner(clock)
        };
        if !current().is_some_and(same_owner) {
            return None;
        }
        let read = |dispatch: &mut synvelis_player::RoutingControlDispatch| {
            let project = session.project();
            let revision = session.revision();
            let active = Some(generation);
            match dispatch.current_plugin_readback(project, revision, target, active) {
                Ok(report) => Some(report),
                Err(PluginReadbackBlock::NotRequested) => {
                    // The explicit current output is eligible to request
                    // an initial observation. Empty+notice+accepted actual
                    // report still need to happen on real drain cadence.
                    let _ = dispatch.request_plugin_readback(project, revision, target, active);
                    None
                }
                Err(_) => None,
            }
        };
        let value = match self {
            Self::Legacy(engine) => engine.with_control_dispatch(read),
            Self::Split(engine) => engine.with_control_dispatch(read),
        }
        .flatten()?;
        current().is_some_and(same_owner).then_some(value)
    }
}

struct QualifiedRead {
    slot: ControllerSourceId,
    grant: ControllerGrantId,
    revision: ProjectRevision,
    generation: u64,
    transport: ReadTransport,
    clock: ControllerClockWitness,
    read: ControllerRead,
}

#[derive(Default)]
pub(crate) struct ControllerInputApp {
    owner: ControllerInputOwner,
    slots: BTreeMap<ControllerSourceId, ControllerGrantId>,
    blocked: BTreeMap<ControllerSourceId, ControllerInputFault>,
    last_reads: BTreeMap<ControllerSourceId, ControllerReadObservation>,
    last_domain: BTreeMap<ControllerSourceId, (ProjectRevision, SampleOutcome)>,
    playback: ControllerPlayback,
    rolling: RollingHistory,
    feedback: AppFeedback,
    route: Option<ClockRoute>,
}

impl ControllerInputApp {
    pub(crate) fn clear(&mut self, session: &mut ProjectSession) {
        self.rolling = RollingHistory::default();
        self.playback.clear(session);
        self.last_domain.clear();
        self.feedback.clear();
        self.owner.reset_session();
        self.slots.clear();
        self.blocked.clear();
        self.last_reads.clear();
        self.route = None;
    }

    pub(crate) fn clear_grants(&mut self, session: &mut ProjectSession) {
        self.rolling = RollingHistory::default();
        self.playback.clear(session);
        self.last_domain.clear();
        self.feedback.clear_origins();
        self.owner.clear();
        self.slots.clear();
        self.blocked.clear();
        self.last_reads.clear();
    }

    pub(crate) fn attach_legacy(
        &mut self,
        session: &mut ProjectSession,
        engine: SessionRoutingEngine,
    ) {
        self.clear(session);
        self.route = Some(ClockRoute::Legacy(engine));
    }

    pub(crate) fn attach_split(
        &mut self,
        session: &mut ProjectSession,
        engine: SessionRoutingControl,
    ) {
        self.clear(session);
        self.route = Some(ClockRoute::Split(engine));
    }

    fn witness(&self, baseline: ProjectBaselineIdentity) -> Option<ControllerClockWitness> {
        match self.route.as_ref()? {
            ClockRoute::Legacy(engine) => engine.controller_clock_witness(baseline),
            ClockRoute::Split(engine) => engine.controller_clock_witness(baseline),
        }
    }

    fn witness_with_generation(
        &self,
        baseline: ProjectBaselineIdentity,
    ) -> Option<(ControllerClockWitness, u64)> {
        match self.route.as_ref()? {
            ClockRoute::Legacy(engine) => engine.controller_clock_witness_with_generation(baseline),
            ClockRoute::Split(engine) => engine.controller_clock_witness_with_generation(baseline),
        }
    }

    fn retire_missing(&mut self, session: &mut ProjectSession) {
        let missing = self
            .slots
            .keys()
            .filter(|slot| {
                !session
                    .project()
                    .control
                    .controller_sources
                    .contains_key(slot)
            })
            .copied()
            .collect::<Vec<_>>();
        for slot in missing {
            self.revoke(session, slot);
        }
        self.blocked.retain(|slot, _| {
            session
                .project()
                .control
                .controller_sources
                .contains_key(slot)
        });
        self.last_reads.retain(|slot, _| {
            session
                .project()
                .control
                .controller_sources
                .contains_key(slot)
        });
        self.last_domain.retain(|slot, _| {
            session
                .project()
                .control
                .controller_sources
                .contains_key(slot)
        });
    }

    fn retire_inactive(&mut self, session: &mut ProjectSession) {
        let retired = self
            .slots
            .iter()
            .filter_map(|(slot, grant)| (!self.owner.active(*grant)).then_some(*slot))
            .collect::<Vec<_>>();
        for slot in retired {
            self.revoke(session, slot);
            self.blocked.insert(slot, ControllerInputFault::StaleGrant);
        }
    }

    fn revoke(&mut self, session: &mut ProjectSession, slot: ControllerSourceId) -> bool {
        self.playback.retire_source(session, slot);
        self.last_domain.remove(&slot);
        self.blocked.remove(&slot);
        self.last_reads.remove(&slot);
        self.slots
            .remove(&slot)
            .is_some_and(|grant| self.owner.revoke(grant))
    }

    fn slot_status(&self, slot: ControllerSourceId) -> ControllerSlotStatus {
        if let Some(grant) = self.slots.get(&slot)
            && let Some((backend, info)) = self.owner.grant_info(*grant)
        {
            return ControllerSlotStatus::Connected {
                backend: backend.into(),
                info: info.clone(),
            };
        }
        self.blocked
            .get(&slot)
            .cloned()
            .map_or(ControllerSlotStatus::Unbound, ControllerSlotStatus::Blocked)
    }

    fn retire_untrusted_clock(&mut self, session: &mut ProjectSession) {
        self.rolling = RollingHistory::default();
        let removed = std::mem::take(&mut self.slots);
        self.feedback.clear();
        self.owner.clear();
        self.playback.clear(session);
        self.last_domain.clear();
        self.last_reads.clear();
        for slot in removed.keys() {
            self.blocked
                .insert(*slot, ControllerInputFault::UntrustedClock);
        }
    }

    fn collect_reads(&mut self, session: &mut ProjectSession, now_ms: u64) -> Vec<QualifiedRead> {
        let slots = self
            .slots
            .iter()
            .map(|(slot, grant)| (*slot, *grant))
            .collect::<Vec<_>>();
        let mut reads = Vec::new();
        for (slot, grant) in slots {
            let Some((clock, generation)) =
                self.witness_with_generation(session.controller().baseline_identity())
            else {
                self.retire_untrusted_clock(session);
                return Vec::new();
            };
            let revision = session.revision();
            let reserved =
                self.feedback
                    .reservations(session, &clock, generation, &self.slots, now_ms);
            let callback_frames = match &self.route {
                Some(ClockRoute::Split(engine))
                    if session.control().playback().status
                        == synvelis_workspace::PlaybackStatus::Stopped =>
                {
                    engine.controller_reservation_frames(&clock, revision, generation)
                }
                _ => None,
            };
            let admission = PendingAdmission {
                revision,
                generation,
                callback_frames,
                reserved: &reserved,
                binding: &|sample| self.playback.pending_binding(session, slot, sample),
            };
            match self
                .owner
                .pump_with_reservations(grant, &clock, now_ms, admission)
            {
                Ok(read) => reads.push(QualifiedRead {
                    slot,
                    grant,
                    revision,
                    generation,
                    transport: ReadTransport::capture(session),
                    clock,
                    read,
                }),
                Err(fault) => {
                    self.revoke(session, slot);
                    self.blocked.insert(slot, fault);
                }
            }
        }
        reads
    }

    fn poll_domain(
        &mut self,
        session: &mut ProjectSession,
        clock: &ControllerClockWitness,
        active_generation: u64,
        now_ms: u64,
    ) -> Option<RollingBoundary> {
        let access = LiveAccess {
            slots: &self.slots,
            owner: &self.owner,
            clock: Some(clock),
            active_generation,
        };
        let prior = self.rolling.active();
        let current = match &self.route {
            Some(ClockRoute::Split(engine)) if !self.slots.is_empty() => {
                RollingBoundary::capture(session, engine, &access, prior)
            }
            _ => None,
        };
        let continuous = prior
            .zip(current.as_ref())
            .is_some_and(|(start, end)| end.same_head(start) || end.after(start).is_some());
        let outcomes = self.playback.poll(session, &access, now_ms, continuous);
        if outcomes.iter().any(|outcome| {
            matches!(
                outcome.status,
                SampleOutcome::Ended {
                    end: GestureEnd::BaseEdit { .. },
                    ..
                }
            )
        }) {
            self.playback.note_stopped_off_plan(
                self.route
                    .as_ref()
                    .and_then(|route| route.published_generation(session)),
            );
        }
        for outcome in outcomes {
            if let Some(mapping) = session
                .project()
                .control
                .controller_mappings
                .get(&outcome.mapping)
            {
                self.last_domain
                    .insert(mapping.source, (session.revision(), outcome.status));
            }
        }
        current.and_then(|boundary| boundary.bind_owners(session, &access, &self.playback))
    }

    fn process_read(
        &mut self,
        session: &mut ProjectSession,
        batch: QualifiedRead,
        now_ms: u64,
        rolling: &RollingHistory,
    ) {
        if self.slots.get(&batch.slot) != Some(&batch.grant) {
            return;
        }
        let mut observation = ControllerReadObservation {
            read_performed: batch.read.read_performed,
            drained: batch.read.drained,
            not_routed: batch.read.samples.len() + batch.read.discarded.samples.len(),
            rolling_late: 0,
            discarded: 0,
            pressure_notifications: batch.read.pressure_notifications,
            unsupported: batch.read.unsupported,
            feedback_suppressed: batch.read.feedback_suppressed,
            future_held: batch.read.future_held,
            future_retired: batch.read.future_retired,
        };
        let read_owner = ReadOwner {
            source: batch.slot,
            grant: batch.grant,
            revision: batch.revision,
            clock: &batch.clock,
            transport: batch.transport,
            rolling,
        };
        // Rejections can supply a measured late receipt, never a writer.
        // Keep backend ordering for the latest source outcome if the same
        // read also contains a legitimate post-stop crossing.
        let mut rejected = None;
        for sample in batch.read.discarded.samples {
            let status = self
                .playback
                .discarded(session, &read_owner, batch.generation, sample);
            if matches!(
                status,
                SampleOutcome::Blocked(PlaybackBlock::RollingLate(_))
            ) {
                observation.rolling_late += 1;
            } else {
                observation.discarded += 1;
            }
            rejected = Some(status);
        }
        for sample in batch.read.samples {
            // No deferred host queue: each actual sample is checked again
            // synchronously against the current clock/grant/Project.
            let Some((current, generation)) =
                self.witness_with_generation(session.controller().baseline_identity())
            else {
                self.retire_untrusted_clock(session);
                return;
            };
            if generation != batch.generation {
                // The physical grant is still independent of the graph.
                // Do not rebind an earlier candidate to a new active
                // graph (or revoke another current domain gesture).
                self.last_domain.insert(
                    batch.slot,
                    (
                        session.revision(),
                        SampleOutcome::Blocked(PlaybackBlock::StaleAuthority),
                    ),
                );
                continue;
            }
            let access = LiveAccess {
                slots: &self.slots,
                owner: &self.owner,
                clock: Some(&current),
                active_generation: generation,
            };
            let status = self
                .playback
                .sample(session, &read_owner, &access, sample, now_ms);
            if matches!(
                status,
                SampleOutcome::Blocked(PlaybackBlock::RollingLate(_))
            ) {
                observation.rolling_late += 1;
            }
            if let SampleOutcome::Previewed { mapping, value } = &status {
                self.feedback
                    .note_preview(session, &current, *mapping, batch.grant, *value);
            }
            self.last_domain
                .insert(batch.slot, (session.revision(), status));
        }
        if batch.read.discarded.trailing
            && let Some(status) = rejected
        {
            self.last_domain
                .insert(batch.slot, (session.revision(), status));
        }
        if self.slots.get(&batch.slot) == Some(&batch.grant) {
            self.last_reads.insert(batch.slot, observation);
        }
    }

    fn pump(&mut self, session: &mut ProjectSession, now_ms: u64) {
        self.retire_missing(session);
        self.retire_inactive(session);
        self.last_reads.clear();
        if self.slots.is_empty() {
            self.rolling = RollingHistory::default();
            self.playback.clear(session);
            if !self.feedback.has_grants() {
                return;
            }
        }
        // Observe backend loss/disconnect first, before an idle Off write.
        // These owned read batches live only on this non-RT stack; no queued
        // sample may survive a revision change at the group end boundary.
        let reads = self.collect_reads(session, now_ms);
        let Some((clock, generation)) =
            self.witness_with_generation(session.controller().baseline_identity())
        else {
            self.retire_untrusted_clock(session);
            return;
        };
        let current = self.poll_domain(session, &clock, generation, now_ms);
        let mut history = std::mem::take(&mut self.rolling);
        history.observe(session.control().playback().status, current);
        for batch in reads {
            self.process_read(session, batch, now_ms, &history);
        }
        // Input may have changed the Project or runtime since read.
        // Re-observe current actual generation before pulling feedback.
        let Some((clock, generation)) =
            self.witness_with_generation(session.controller().baseline_identity())
        else {
            self.feedback.clear();
            return;
        };
        if !self.slots.is_empty() {
            self.rolling = history;
        }
        let route = self.route.as_ref();
        self.feedback
            .publish(session, &clock, generation, &self.slots, now_ms, |target| {
                route?.current_plugin_feedback(session, &clock, generation, target)
            });
    }
}

impl SynvelisApp {
    /// Current observed device-timeline reservation cursor, independent
    /// of the transport and plugin-node scheduler. Not hardware playback
    /// completion or a guessed clock. The composition owner may use this
    /// to establish a current controller clock anchor.
    #[must_use]
    pub fn controller_observed_clock(&self) -> Option<(EngineFrame, TimeBase)> {
        let clock = self
            .controller_input
            .witness(self.workspace.session().controller().baseline_identity())?;
        Some((clock.now, clock.frame_base))
    }

    /// Enumerate exact live input selections in the host-owned controller
    /// path. No open, Project write, or permission is implied by listing.
    ///
    /// # Errors
    /// Enumeration or stale/invalid backend selection.
    pub fn enumerate_controller_inputs(
        &mut self,
        backend: &str,
        enumerator: &dyn MidiInputEnumerator,
    ) -> Result<Vec<ControllerPortChoice>, ControllerAppError> {
        let session = self.workspace.session_mut();
        self.controller_input.retire_missing(session);
        let controller = session.controller();
        let result = self.controller_input.owner.enumerate(
            backend,
            enumerator,
            controller.baseline_identity(),
        );
        self.controller_input.retire_inactive(session);
        Ok(result?)
    }

    /// Explicitly select and permit one current enumerated MIDI1 input
    /// for a Project logical slot. The supplied anchor comes from the
    /// trusted composition's calibrated selected device; the actual
    /// current engine clock is independently observed by the App.
    ///
    /// # Errors
    /// Unknown/occupied slot, overlapping or unproven other endpoint,
    /// unavailable device clock, stale selection or backend rejection.
    pub fn attach_controller_input(
        &mut self,
        slot: ControllerSourceId,
        choice: &ControllerPortChoice,
        anchor: ClockAnchor,
    ) -> Result<(), ControllerAppError> {
        let session = self.workspace.session_mut();
        self.controller_input.retire_missing(session);
        self.controller_input.retire_inactive(session);
        let controller = session.controller();
        if !controller
            .live()
            .control
            .controller_sources
            .contains_key(&slot)
        {
            return Err(ControllerAppError::UnknownSlot(slot));
        }
        if self.controller_input.slots.contains_key(&slot) {
            return Err(ControllerAppError::SlotAlreadyBound);
        }
        self.live_midi_inputs
            .controller_attachment_available(choice.backend(), &choice.info().id)
            .map_err(|conflict| match conflict {
                ControllerPortConflict::SharedEndpoint => ControllerAppError::EndpointInUse,
                ControllerPortConflict::UnprovenOtherEndpoint => {
                    ControllerAppError::UnprovenOtherEndpoint
                }
            })?;
        let (clock, generation) = self
            .controller_input
            .witness_with_generation(controller.baseline_identity())
            .ok_or(ControllerAppError::NoClock)?;
        let stream = match self.controller_input.route.as_ref() {
            Some(ClockRoute::Legacy(engine)) => engine.controller_device_clock(),
            Some(ClockRoute::Split(engine)) => engine.controller_device_clock(),
            None => None,
        }
        .ok_or(ControllerAppError::NoClock)?;
        let grant = self.controller_input.owner.attach(
            choice,
            &clock,
            anchor,
            session.revision(),
            generation,
        )?;
        if self.controller_input.slots.is_empty() {
            session.control_mut().bind_controller_device_clock(stream);
        }
        self.controller_input.slots.insert(slot, grant);
        self.controller_input.blocked.remove(&slot);
        Ok(())
    }

    // Mounted output consent is tied to an independently observed stopped
    // clock owner. A changing cursor is allowed, a replacement is not.
    pub(crate) fn controller_output_clock_for_view(&self) -> Option<ControllerClockWitness> {
        let session = self.workspace.session();
        if session.control().playback().status != synvelis_workspace::PlaybackStatus::Stopped {
            return None;
        }
        let clock = self
            .controller_input
            .witness(session.controller().baseline_identity())?;
        (clock.now.frame() > 0 && clock.same_owner(&clock)).then_some(clock)
    }

    // Include retired-clock handles until the existing owner actually
    // releases them. The view must not hide the effect of enumeration.
    pub(crate) fn controller_output_grant_stamps(&self) -> Vec<OutputGrantStamp> {
        self.controller_input.feedback.grant_stamps()
    }

    /// Enumerate exact current output ports. Listing does not open or
    /// permit sending, even when the slot already owns an input.
    ///
    /// # Errors
    /// The current output catalog or backend rejected enumeration.
    pub fn enumerate_controller_outputs(
        &mut self,
        backend: &str,
        enumerator: &dyn MidiOutputEnumerator,
    ) -> Result<Vec<OutputChoice>, OutputFault> {
        self.controller_input.feedback.enumerate(
            backend,
            enumerator,
            self.workspace.session().controller().baseline_identity(),
        )
    }

    /// Explicitly open one selected output for an authored logical slot.
    /// This does not grant input access or restore permission from a Project.
    ///
    /// # Errors
    /// Missing slot, stale selection, untrusted current device clock,
    /// conflicting output ownership or backend rejection.
    pub fn attach_controller_output(
        &mut self,
        slot: ControllerSourceId,
        choice: &OutputChoice,
    ) -> Result<(), OutputFault> {
        let session = self.workspace.session();
        let clock = self
            .controller_input
            .witness(session.controller().baseline_identity())
            .ok_or(OutputFault::UntrustedClock)?;
        self.controller_input
            .feedback
            .attach(slot, choice, session.project(), &clock)
    }

    /// Revoke only the selected output direction. Accepted feedback
    /// addresses remain reserved for their previously live input grants.
    pub fn revoke_controller_output(&mut self, slot: ControllerSourceId) -> bool {
        self.controller_input.feedback.revoke(slot)
    }

    /// Metadata of the explicitly opened current output, not a receipt.
    #[must_use]
    pub fn controller_output_info(&self, slot: ControllerSourceId) -> Option<&MidiOutputInfo> {
        let session = self.workspace.session();
        let clock = self
            .controller_input
            .witness(session.controller().baseline_identity())?;
        self.controller_input
            .feedback
            .connected_info(slot, session.project(), &clock)
    }

    /// Latest cadence's decision in the current revision and active
    /// generation. A successful backend send is not device delivery.
    #[must_use]
    pub fn controller_last_feedback(
        &self,
        mapping: ControllerMappingId,
    ) -> Option<Result<FeedbackOutcome, OutputFault>> {
        let session = self.workspace.session();
        let (_, generation) = self
            .controller_input
            .witness_with_generation(session.controller().baseline_identity())?;
        self.controller_input
            .feedback
            .last(mapping, session.revision(), generation)
    }

    /// Close the current subscription and revoke its pending input and Learn.
    pub fn revoke_controller_input(&mut self, slot: ControllerSourceId) -> bool {
        self.controller_input
            .revoke(self.workspace.session_mut(), slot)
    }

    /// Latest non-persisted slot observation. It is not a permission token.
    #[must_use]
    pub fn controller_slot_status(&self, slot: ControllerSourceId) -> ControllerSlotStatus {
        if !self
            .workspace
            .session()
            .project()
            .control
            .controller_sources
            .contains_key(&slot)
        {
            return ControllerSlotStatus::Unknown;
        }
        self.controller_input.slot_status(slot)
    }

    /// Last read evidence for the slot, never an actual parameter-delivery receipt.
    #[must_use]
    pub fn controller_last_read(
        &self,
        slot: ControllerSourceId,
    ) -> Option<ControllerReadObservation> {
        self.controller_input.last_reads.get(&slot).copied()
    }

    /// Latest domain observation for this source slot and revision.
    /// Only Delivered attests an actual master call. No variant certifies
    /// application by a hosted plugin.
    #[must_use]
    pub fn controller_last_domain_status(&self, slot: ControllerSourceId) -> Option<SampleOutcome> {
        let session = self.workspace.session();
        let grant = *self.controller_input.slots.get(&slot)?;
        let current = self
            .controller_input
            .witness(session.controller().baseline_identity());
        if !current
            .as_ref()
            .is_some_and(|clock| self.controller_input.owner.current_grant(grant, clock))
        {
            return Some(SampleOutcome::Blocked(PlaybackBlock::StaleAuthority));
        }
        let (revision, status) = self.controller_input.last_domain.get(&slot)?;
        (*revision == session.revision()).then_some(status.clone())
    }

    /// Non-RT handoff for a split owner driving one callback at a time.
    /// Pump inputs at the verified transport boundary first. Within that
    /// same service cadence, call `process` once inside `run`. Only the
    /// enclosed `callback.process` is RT work. A detached callback without
    /// this handoff still runs ordinary authored automation. A skippable
    /// closure cannot stage plugin writes. Use [`Self::process_controller_block`]
    /// for the direct, full-block plugin cadence.
    pub fn with_controller_callback<R>(
        &mut self,
        callback: &mut crate::SessionRoutingCallback,
        run: impl FnOnce(&mut crate::SessionRoutingCallback) -> R,
    ) -> R {
        self.controller_handoff(callback, None, run)
    }

    /// Run the UI pump and one split callback with exclusive ownership.
    /// The caller first synchronizes the session and plugin transports.
    /// Current plugin admission requires the configured block size, one
    /// latency-bearing node at the graph input, its physical call diagnostics
    /// and a fresh host publication. Only `callback.process` is RT.
    ///
    /// The caller cannot skip or resize a callback after enqueue. The
    /// returned status describes processing only. A staged plugin event
    /// requires separate host evidence and has no cancellation contract.
    ///
    /// # Errors
    /// Propagates the actual callback's process error.
    pub fn process_controller_block(
        &mut self,
        callback: &mut crate::SessionRoutingCallback,
        frames: usize,
    ) -> Result<(), ruviform_audio::typed::ProcessError> {
        self.ui_pump_with_control(|app| {
            app.controller_handoff(callback, Some(frames), |callback| callback.process(frames))
        })
    }

    fn controller_handoff<R>(
        &mut self,
        callback: &mut crate::SessionRoutingCallback,
        direct_frames: Option<usize>,
        run: impl FnOnce(&mut crate::SessionRoutingCallback) -> R,
    ) -> R {
        if direct_frames.is_some() {
            if self
                .controller_input
                .rolling
                .active()
                .is_some_and(|b| b.plugin.is_some())
            {
                // The scheduled group replaces this tick's sole automation
                // batch, including on pickup and release.
                self.ui.last_control_tick = None;
            } else {
                self.pump_control();
            }
        }
        let session = self.workspace.session_mut();
        let input = &mut self.controller_input;
        let baseline = session.controller().baseline_identity();
        let witness = input.witness_with_generation(baseline.clone());
        let access = LiveAccess {
            slots: &input.slots,
            owner: &input.owner,
            clock: witness.as_ref().map(|(clock, _)| clock),
            active_generation: witness.as_ref().map_or(0, |(_, generation)| *generation),
        };
        let engine = match &input.route {
            Some(ClockRoute::Split(engine)) => Some(engine),
            _ => None,
        };
        let prior = input.rolling.active().filter(|prior| {
            engine.is_some_and(|engine| {
                (prior.plugin.is_none() || direct_frames == Some(engine.controller_block_frames()))
                    && RollingBoundary::capture(session, engine, &access, Some(prior))
                        .is_some_and(|live| live.same_head(prior))
            })
        });
        let head = prior.and_then(|prior| prior.current_head(callback.rt()));
        let plugin = prior.and_then(|p| p.plugin.as_ref());
        let revision = session.revision();
        let batch =
            input
                .playback
                .prepare_current(session, &access, head, self.ui.clock.get(), plugin);
        let stage = prior
            .and_then(|boundary| {
                boundary.stage_plugin(session, engine?, head?, direct_frames?, &batch.plugin)
            })
            .map(|result| match result {
                Ok((tick, install)) => {
                    self.ui.last_control_tick = Some(tick);
                    Ok(install)
                }
                Err(reason) => Err(plugin_stage_block(&reason)),
            });
        let admission = prior.and_then(|prior| {
            callback
                .rt()
                .stage_master_references(&prior.callback, batch.references)
        });
        let result = run(callback);
        let actual = engine
            .and_then(|engine| engine.controller_callback(&baseline, revision))
            .filter(|actual| callback.rt().current_input_head(actual).is_some());
        if let (Some(frames), Some(engine), Some(actual)) = (direct_frames, engine, actual.as_ref())
            && u32::try_from(frames) == Ok(actual.block.call_frames)
        {
            engine.observe_controller_block(actual);
        }
        let observed = actual.filter(|actual| {
            prior.is_some_and(|prior| actual.follows(&prior.callback))
                && (stage.is_some()
                    || (admission.is_some() && actual.master_references == batch.references))
        });
        for (slot, status) in
            input
                .playback
                .complete_current(session, batch, observed.as_ref(), stage.as_ref())
        {
            if matches!(
                status,
                SampleOutcome::Delivered { .. } | SampleOutcome::PluginStaged(_)
            ) && let Some(read) = input.last_reads.get_mut(&slot)
            {
                read.not_routed = read.not_routed.saturating_sub(1);
            }
            input.last_domain.insert(slot, (revision, status));
        }
        result
    }

    /// Pump the already opened current input owners once. Only the
    /// controller service cadence calls this, never the audio callback.
    pub(crate) fn pump_controller_inputs(&mut self) {
        self.controller_input
            .pump(self.workspace.session_mut(), self.ui.clock.get());
    }

    /// Arm one Learn against an explicit logical slot and semantic target.
    ///
    /// # Errors
    /// Unbound source, unknown/read-only target, another active Learn,
    /// unavailable current clock, or an unproven input queue boundary.
    pub fn begin_controller_learn(
        &mut self,
        slot: ControllerSourceId,
        target: ParameterTargetId,
    ) -> Result<ControllerLearnId, ControllerAppError> {
        let session = self.workspace.session_mut();
        self.controller_input.retire_missing(session);
        self.controller_input.retire_inactive(session);
        if !session
            .project()
            .control
            .controller_sources
            .contains_key(&slot)
        {
            return Err(ControllerAppError::UnknownSlot(slot));
        }
        let t = session
            .project()
            .control
            .targets
            .get(&target)
            .ok_or(ControllerAppError::UnknownTarget(target))?;
        if t.is_readonly() {
            return Err(ControllerAppError::ReadOnlyTarget);
        }
        let grant = *self
            .controller_input
            .slots
            .get(&slot)
            .ok_or(ControllerAppError::UnboundSlot)?;
        let clock = self
            .controller_input
            .witness(session.controller().baseline_identity())
            .ok_or(ControllerAppError::NoClock)?;
        let learn = match self.controller_input.owner.begin_learn(
            grant,
            target,
            session.revision(),
            &clock,
            self.ui.clock.get(),
        ) {
            Ok(learn) => learn,
            Err(error) => {
                self.controller_input.retire_inactive(session);
                return Err(error.into());
            }
        };
        // A Learn grant cannot finish an old normal gesture while its
        // physical input is reserved for review.
        self.controller_input.playback.retire_source(session, slot);
        self.controller_input.last_domain.remove(&slot);
        Ok(learn)
    }

    /// The Learn state as of the current service cadence; candidate review
    /// itself always performs a fresh owner/revision/deadline check.
    #[must_use]
    pub fn controller_learn_progress(&self) -> ControllerLearnProgress {
        match self.controller_input.owner.status() {
            ControllerLearnStatus::Idle => ControllerLearnProgress::Idle,
            ControllerLearnStatus::Armed(id) => ControllerLearnProgress::Armed(id),
            ControllerLearnStatus::Candidate(review) => {
                ControllerLearnProgress::Candidate(review.id())
            }
            ControllerLearnStatus::Cancelled(id) => ControllerLearnProgress::Cancelled(id),
            ControllerLearnStatus::Confirmed(id) => ControllerLearnProgress::Confirmed(id),
            ControllerLearnStatus::Blocked(id, fault) => {
                ControllerLearnProgress::Blocked(id, fault)
            }
        }
    }

    /// Review the actual qualified CC, fixed target and existing authored
    /// conflict without writing anything.
    ///
    /// # Errors
    /// Stale/expired/no candidate, missing source or target, read-only target.
    pub fn review_controller_learn(
        &mut self,
        id: ControllerLearnId,
    ) -> Result<ControllerLearnReview, ControllerAppError> {
        let session = self.workspace.session_mut();
        self.controller_input.retire_missing(session);
        self.controller_input.retire_inactive(session);
        let clock = self
            .controller_input
            .witness(session.controller().baseline_identity())
            .ok_or(ControllerAppError::NoClock)?;
        let candidate = self.controller_input.owner.review(
            id,
            &clock,
            session.revision(),
            self.ui.clock.get(),
        )?;
        let source = self
            .controller_input
            .slots
            .iter()
            .find_map(|(slot, grant)| (*grant == candidate.sample.grant).then_some(*slot))
            .ok_or(ControllerAppError::StaleReview)?;
        let target = session
            .project()
            .control
            .targets
            .get(&candidate.target())
            .ok_or(ControllerAppError::UnknownTarget(candidate.target()))?;
        if target.is_readonly() {
            return Err(ControllerAppError::ReadOnlyTarget);
        }
        let address = ControllerCcAddress::absolute7(
            candidate.sample.channel.get(),
            candidate.sample.controller.get(),
        )?;
        let existing = session
            .project()
            .control
            .controller_mappings
            .values()
            .find(|row| row.source == source && row.cc == address)
            .cloned();
        Ok(ControllerLearnReview {
            candidate,
            source,
            address,
            existing,
        })
    }

    /// Explicitly confirm the exact current review. This is the only
    /// Learn-to-Project write; a Learn observation alone is read-only.
    ///
    /// # Errors
    /// Stale/expired/changed review, unapproved existing-row replacement,
    /// missing target, or rejected Project transaction.
    pub fn confirm_controller_learn(
        &mut self,
        review: &ControllerLearnReview,
        choice: ControllerLearnChoice,
    ) -> Result<ControllerLearnApplied, ControllerAppError> {
        let current = self.review_controller_learn(review.id())?;
        if &current != review {
            return Err(ControllerAppError::StaleReview);
        }
        let session = self.workspace.session();
        let clock = self
            .controller_input
            .witness(session.controller().baseline_identity())
            .ok_or(ControllerAppError::NoClock)?;
        let (mapping, op) = match (choice, current.conflict()) {
            (ControllerLearnChoice::Create, None) => (
                ControllerMappingId::new(session.controller().peek_raw_id()),
                ProjectOp::AddControllerMapping {
                    spec: ControllerMappingSpec::new(
                        current.source(),
                        current.address(),
                        current.target(),
                    ),
                },
            ),
            (ControllerLearnChoice::Replace(expected), Some(actual)) if &expected == actual => {
                let mut spec = expected.spec();
                spec.target = current.target();
                spec.enabled = true;
                (
                    actual.id,
                    ProjectOp::ReplaceControllerMapping {
                        mapping_id: actual.id,
                        expected,
                        spec,
                    },
                )
            }
            (ControllerLearnChoice::Create, Some(_)) => {
                return Err(ControllerAppError::ReplaceRequired);
            }
            _ => return Err(ControllerAppError::StaleReview),
        };
        let session = self.workspace.session_mut();
        let revision = session.controller_mut().apply(Command {
            expected_revision: current.revision(),
            op,
        })?;
        // The Project edit is now committed. Projection retirement is
        // not allowed to report this committed revision as a failed edit.
        if self
            .controller_input
            .owner
            .confirmed(current.id(), &clock)
            .is_err()
        {
            self.controller_input.revoke(session, current.source());
            self.controller_input
                .blocked
                .insert(current.source(), ControllerInputFault::StaleGrant);
        }
        session.notify_committed_change();
        Ok(ControllerLearnApplied { mapping, revision })
    }

    /// Cancel the exact pending Learn without modifying the Project.
    ///
    /// # Errors
    /// Stale Learn or unavailable/currently invalid device clock.
    pub fn cancel_controller_learn(
        &mut self,
        id: ControllerLearnId,
    ) -> Result<(), ControllerAppError> {
        let session = self.workspace.session();
        let clock = self
            .controller_input
            .witness(session.controller().baseline_identity())
            .ok_or(ControllerAppError::NoClock)?;
        Ok(self.controller_input.owner.cancel(
            id,
            &clock,
            session.revision(),
            self.ui.clock.get(),
        )?)
    }
}

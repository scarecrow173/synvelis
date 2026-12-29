//! Private non-RT controller-to-domain writer bridge. A qualified input
//! is not itself permission to deliver to an engine or plugin.

mod current;
mod pickup;

use std::collections::BTreeMap;

use synvelis_project::{
    BeatPoint, ControlOwner, ControllerCcAddress, ControllerMapping, ControllerMappingId,
    ControllerSourceId, Error, ParameterTarget, ParameterTargetId, ProjectRevision,
};
use synvelis_workspace::{
    AutomationMode, GestureEnd, LoopPassId, PlaybackStatus, ProjectSession, RecordingTransactionId,
    WriteArm, WriterState,
    control::{ControllerGestureError, ControllerGestureLease},
};

use super::rolling::{ControllerRollingPosition, RollingHistory};
use super::{ControllerCcSample, ControllerClockWitness, ControllerGrantId, ControllerInputOwner};
use pickup::{GestureIdle, IdleBoundary, PickupDecision, PickupState};

/// Observed input owner and Project revision at the actual read boundary.
/// The current App must independently supply live access again.
pub(super) struct ReadOwner<'a> {
    pub source: ControllerSourceId,
    pub grant: ControllerGrantId,
    pub revision: ProjectRevision,
    pub clock: &'a ControllerClockWitness,
    pub transport: ReadTransport,
    pub rolling: &'a RollingHistory,
}

/// Snapshot before the idle poll. A rolling read cannot fall through to
/// a stopped gesture if the run changes before the actual handoff.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ReadTransport {
    status: PlaybackStatus,
    generation: Option<u64>,
}

impl ReadTransport {
    pub fn capture(session: &ProjectSession) -> Self {
        Self {
            status: session.control().playback().status,
            generation: session.control().transport_generation(),
        }
    }
}

/// Current live App state, not an externally constructible permission.
pub(super) struct LiveAccess<'a> {
    pub slots: &'a BTreeMap<ControllerSourceId, ControllerGrantId>,
    pub owner: &'a ControllerInputOwner,
    pub clock: Option<&'a ControllerClockWitness>,
    pub active_generation: u64,
}

impl LiveAccess<'_> {
    fn permits(&self, source: ControllerSourceId, grant: ControllerGrantId) -> bool {
        self.slots.get(&source) == Some(&grant)
            && self
                .clock
                .is_some_and(|clock| self.owner.current_grant(grant, clock))
    }
}

/// Why an actual read was refused by the controller domain path.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaybackBlock {
    /// The grant, authored owner, revision or clock changed.
    StaleAuthority,
    /// Invalid MIDI1 absolute CC address.
    InvalidAddress,
    /// The authored mapping is disabled.
    Disabled,
    /// The current semantic target no longer exists.
    UnavailableTarget,
    /// The target is no longer writable.
    ReadOnly,
    /// A rolling position must come from an actual qualified transport
    /// span, not the device reservation cursor or a GUI poll time.
    RollingClockUnproven,
    /// The sample belongs to an already completed graph callback.
    /// No gesture, control write or replay was issued.
    RollingLate(Box<ControllerRollingPosition>),
    /// This finite domain bridge cannot establish actual RT delivery.
    /// Never persist a plugin value as a substitute for that delivery.
    DeliveryUnproven,
    /// The atomic scheduled group was refused before any node enqueue.
    PluginQueueFull,
    /// The current plugin window or its binding refused the group.
    PluginStageRefused,
    /// A different UI or controller writer already owns the target.
    Busy,
    /// Non-RT idle-group time moved backwards.
    ClockRegressed,
    /// The current service cadence has not completed its idle boundary.
    CadenceRequired,
    /// The existing Project evaluation or writer rejected the operation.
    Project(Error),
    /// The existing gesture writer rejected the operation.
    Gesture(ControllerGestureError),
}

impl From<Error> for PlaybackBlock {
    fn from(error: Error) -> Self {
        Self::Project(error)
    }
}

impl From<ControllerGestureError> for PlaybackBlock {
    fn from(error: ControllerGestureError) -> Self {
        match error {
            ControllerGestureError::Busy => Self::Busy,
            ControllerGestureError::Retired => Self::StaleAuthority,
            other @ ControllerGestureError::Project(_) => Self::Gesture(other),
        }
    }
}

/// One input included in an accepted plugin plan. Application and output
/// reports must be examined separately on the host ledger.
#[derive(Clone, Debug, PartialEq)]
pub struct ControllerPluginStage {
    /// Mapping owning the gesture.
    pub mapping: ControllerMappingId,
    /// Unmodified input timestamp.
    pub stamp: ruviform_media_core::InputStamp,
    /// Corresponding device start frame.
    pub frame: ruviform_media_core::EngineFrame,
    /// Verified beat at the graph input.
    pub beat: BeatPoint,
    /// Normalized manual reference before modulation.
    pub value: f64,
    /// Full generation-scoped instance and target.
    pub binding: synvelis_player::PluginParameterBinding,
    /// Scheduled physical node frame, capability, plan and correlation.
    pub install: synvelis_player::routing_control::ScheduledPlanInstallEvidence,
}

/// Latest controller observation. Only Delivered confirms a master call.
#[derive(Clone, Debug, PartialEq)]
pub enum SampleOutcome {
    /// No authored mapping at the qualified slot and address.
    Unmapped,
    /// The current domain operation was refused.
    Blocked(PlaybackBlock),
    /// A boundary-stamped input awaiting the actual callback owner.
    Queued {
        /// Current mapping.
        mapping: ControllerMappingId,
        /// Exact original device frame.
        frame: ruviform_media_core::EngineFrame,
    },
    /// A first-read or queued input lost authority or missed its window.
    Discarded {
        /// Mapping associated with the rejected address.
        mapping: ControllerMappingId,
    },
    /// No current delivery or cancellation contract for this target.
    Unsupported {
        /// Original mapping.
        mapping: ControllerMappingId,
    },
    /// Accepted by the current node queue. This does not certify plugin
    /// execution, a returned `ParamReport` or cancellability after enqueue.
    PluginStaged(Box<ControllerPluginStage>),
    /// A successful current master strip callback consumed this sample.
    /// This is not a plugin application report.
    Delivered {
        /// Mapping admitted by the current writer.
        mapping: ControllerMappingId,
        /// Original MIDI stamp.
        stamp: ruviform_media_core::InputStamp,
        /// Actual device start.
        frame: ruviform_media_core::EngineFrame,
        /// Actual project position at the first frame.
        beat: BeatPoint,
        /// Actual master node window.
        node: synvelis_player::routing_engine::ObservedBlock,
        /// Normalized, pre-modulation reference.
        value: f64,
    },
    /// The physical control has not reached/crossed the reference.
    PickupWaiting,
    /// The current reference is outside the effective mapped range.
    OutOfRange,
    /// The control matches the reference; no value point was emitted.
    MatchedReference,
    /// The existing domain writer updated one preview point. This is
    /// deliberately *not* a delivered or applied engine receipt.
    Previewed {
        /// Current authored mapping.
        mapping: ControllerMappingId,
        /// Legally quantized normalized reference.
        value: f64,
    },
    /// One idle group released via the normal project/session writer.
    Ended {
        /// Current authored mapping.
        mapping: ControllerMappingId,
        /// Existing domain result, not engine delivery.
        end: GestureEnd,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct EndOutcome {
    pub mapping: ControllerMappingId,
    pub status: SampleOutcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TransportOwner {
    status: PlaybackStatus,
    epoch: ruviform_media_core::ClockEpochId,
    pass: LoopPassId,
    generation: Option<u64>,
    pickup_generation: Option<u64>,
    position: BeatPoint,
    mode: AutomationMode,
    arm: WriteArm,
    record_enabled: bool,
    recording: Option<RecordingTransactionId>,
}

/// Per-address authority in addition to the queue's grant, revision and
/// active generation. An unmapped CC can still become a reserved echo.
#[derive(PartialEq, Eq)]
pub(super) enum PendingBinding {
    Unmapped,
    Mapped {
        mapping: ControllerMappingId,
        target: ParameterTargetId,
        transport: TransportOwner,
        writer_available: bool,
    },
}

impl PendingBinding {
    pub fn can_defer(&self) -> bool {
        !matches!(
            self,
            Self::Mapped {
                writer_available: false,
                ..
            }
        )
    }
}

fn mapped_cc(
    session: &ProjectSession,
    source: ControllerSourceId,
    sample: ControllerCcSample,
) -> Result<Option<&ControllerMapping>, PlaybackBlock> {
    let address = ControllerCcAddress::absolute7(sample.channel.get(), sample.controller.get())
        .map_err(|_| PlaybackBlock::InvalidAddress)?;
    Ok(session
        .project()
        .control
        .controller_mappings
        .values()
        .find(|row| row.source == source && row.cc == address))
}

fn check_writer(
    session: &ProjectSession,
    target: ParameterTargetId,
    lease: Option<&ControllerGestureLease>,
) -> Result<(), PlaybackBlock> {
    let control = session.control();
    match lease {
        Some(lease) if lease.target() != target || !control.owns_controller_gesture(lease) => {
            Err(PlaybackBlock::StaleAuthority)
        }
        None if !control.controller_gesture_available(target) => Err(PlaybackBlock::Busy),
        _ => Ok(()),
    }
}

impl TransportOwner {
    fn current(session: &ProjectSession, target: &ParameterTarget) -> Self {
        let control = session.control();
        let playback = control.playback();
        Self {
            status: playback.status,
            epoch: playback.epoch,
            pass: playback.pass,
            generation: control.transport_generation(),
            pickup_generation: control.controller_pickup_generation(target.id),
            position: playback.position,
            mode: control.mode(target.id),
            arm: control.arm(target.id),
            record_enabled: control.record_enabled(),
            recording: control.recording().map(|transaction| transaction.id),
        }
    }

    fn check_stopped(&self, target: &ParameterTarget) -> Result<(), PlaybackBlock> {
        if self.status != PlaybackStatus::Stopped || self.generation.is_none() {
            return Err(PlaybackBlock::RollingClockUnproven);
        }
        if self.pickup_generation.is_none() {
            return Err(PlaybackBlock::StaleAuthority);
        }
        if !matches!(self.mode, AutomationMode::Off | AutomationMode::Read)
            || matches!(target.owner, ControlOwner::Processor(_))
            || target.capability.is_some()
        {
            return Err(PlaybackBlock::DeliveryUnproven);
        }
        Ok(())
    }
}

struct BindingOwner {
    mapping: ControllerMapping,
    target: ParameterTarget,
    grant: ControllerGrantId,
    revision: ProjectRevision,
    clock: ControllerClockWitness,
    transport: TransportOwner,
}

impl BindingOwner {
    fn matches(&self, session: &ProjectSession, access: &LiveAccess<'_>) -> bool {
        session.revision() == self.revision && self.matches_current_content(session, access)
    }

    fn matches_current_content(&self, session: &ProjectSession, access: &LiveAccess<'_>) -> bool {
        let project = session.project();
        access.permits(self.mapping.source, self.grant)
            && self.clock.baseline.matches(session.controller())
            && access
                .clock
                .is_some_and(|clock| self.clock.same_owner(clock))
            && project
                .control
                .controller_sources
                .contains_key(&self.mapping.source)
            && project.control.controller_mappings.get(&self.mapping.id) == Some(&self.mapping)
            && project.control.targets.get(&self.target.id) == Some(&self.target)
            && self.transport == TransportOwner::current(session, &self.target)
    }
}

struct BindingState {
    basis: BindingOwner,
    // Stable across this mapping's own successful release only. The
    // basis still checks the current generation on every admission.
    pickup_origin: Option<u64>,
    pickup: PickupState,
    idle: GestureIdle,
    lease: Option<ControllerGestureLease>,
    queued: Option<ControllerCcSample>,
}

impl BindingState {
    fn new(basis: BindingOwner) -> Self {
        Self {
            pickup_origin: basis.transport.pickup_generation,
            basis,
            pickup: PickupState::default(),
            idle: GestureIdle::default(),
            lease: None,
            queued: None,
        }
    }

    fn retire(self, session: &mut ProjectSession) {
        if let Some(lease) = self.lease {
            let _ = session.control_mut().retire_controller_gesture(&lease);
        }
    }

    fn reference(&self, session: &ProjectSession) -> Result<f64, PlaybackBlock> {
        Ok(session
            .control()
            .evaluate(
                session.project(),
                self.basis.target.id,
                self.basis.transport.position,
            )?
            .reference)
    }

    fn ensure_owned(&mut self, session: &mut ProjectSession) -> Result<(), PlaybackBlock> {
        let target = self.basis.target.id;
        let pos = self.basis.transport.position;
        let revision = self.basis.revision;
        if let Some(lease) = &self.lease {
            if !session.control().owns_controller_gesture(lease) {
                return Err(PlaybackBlock::StaleAuthority);
            }
            if session.control().writer_state(target) != WriterState::Gesture {
                session.control_with(|control, project| {
                    control.controller_gesture_resume(project, lease, pos, revision)
                })?;
            }
        } else {
            self.lease = Some(session.control_with(|control, project| {
                control.controller_gesture_begin(project, target, pos, revision)
            })?);
        }
        Ok(())
    }

    fn update(
        &mut self,
        session: &mut ProjectSession,
        value: f64,
        now_ms: u64,
    ) -> Result<(), PlaybackBlock> {
        // The cadence must close a due group before admitting a sample.
        match self.idle.boundary(now_ms) {
            IdleBoundary::ClockRegressed => return Err(PlaybackBlock::ClockRegressed),
            IdleBoundary::End => return Err(PlaybackBlock::CadenceRequired),
            _ => {}
        }
        self.ensure_owned(session)?;
        let lease = self.lease.as_ref().ok_or(PlaybackBlock::StaleAuthority)?;
        session.control_mut().controller_gesture_update(
            lease,
            self.basis.transport.position,
            value,
        )?;
        self.idle
            .note_input(now_ms)
            .map_err(|_| PlaybackBlock::ClockRegressed)
    }

    fn sample(
        &mut self,
        session: &mut ProjectSession,
        raw: u8,
        now_ms: u64,
    ) -> Result<SampleOutcome, PlaybackBlock> {
        check_writer(session, self.basis.target.id, self.lease.as_ref())?;
        let reference = self.reference(session)?;
        let proposal =
            self.pickup
                .propose(self.basis.mapping.range, &self.basis.target, raw, reference)?;
        let result = match proposal.decision {
            PickupDecision::Waiting => SampleOutcome::PickupWaiting,
            PickupDecision::OutOfRange => SampleOutcome::OutOfRange,
            PickupDecision::MatchedReference => {
                if self.idle.boundary(now_ms) == IdleBoundary::Active {
                    self.idle
                        .note_input(now_ms)
                        .map_err(|_| PlaybackBlock::ClockRegressed)?;
                }
                SampleOutcome::MatchedReference
            }
            PickupDecision::Write(value) => {
                self.update(session, value, now_ms)?;
                SampleOutcome::Previewed {
                    mapping: self.basis.mapping.id,
                    value,
                }
            }
        };
        // A failed owner never acquires a pickup. Install only after the
        // actual domain writer accepted the proposal, if it needed one.
        self.pickup = proposal.next;
        Ok(result)
    }

    fn finish(&mut self, session: &mut ProjectSession) -> Result<GestureEnd, PlaybackBlock> {
        let Some(lease) = self.lease.take() else {
            return Err(PlaybackBlock::StaleAuthority);
        };
        self.idle.clear();
        match session.control_controller_gesture_end(&lease) {
            Ok(result) => {
                if session.control().owns_controller_gesture(&lease) {
                    self.lease = Some(lease);
                }
                // Only the mapping that successfully ended this exact
                // lease can carry its pickup across the release.
                self.basis.transport.pickup_generation = session
                    .control()
                    .controller_pickup_generation(self.basis.target.id);
                Ok(result)
            }
            Err(error) => {
                let _ = session.control_mut().retire_controller_gesture(&lease);
                Err(error.into())
            }
        }
    }
}

/// Per-mapping pickup and the exclusive session gesture owner.
#[derive(Default)]
pub(super) struct ControllerPlayback {
    bindings: BTreeMap<ControllerMappingId, BindingState>,
    last_ms: Option<u64>,
    active_generation: Option<u64>,
    stopped_off_plan: Option<u64>,
}

impl ControllerPlayback {
    pub fn pending_binding(
        &self,
        session: &ProjectSession,
        source: ControllerSourceId,
        sample: ControllerCcSample,
    ) -> Option<PendingBinding> {
        let Some(mapping) = mapped_cc(session, source, sample).ok()? else {
            return Some(PendingBinding::Unmapped);
        };
        let target = session.project().control.targets.get(&mapping.target)?;
        if !session
            .control()
            .controller_input_after_boundary(target.id, sample.frame)
        {
            return None;
        }
        let lease = self
            .bindings
            .get(&mapping.id)
            .filter(|state| state.basis.grant == sample.grant)
            .and_then(|state| state.lease.as_ref());
        Some(PendingBinding::Mapped {
            mapping: mapping.id,
            target: target.id,
            transport: TransportOwner::current(session, target),
            // The idle poll may release a writer before immediate handoff.
            // Only deferred input needs permission to keep this binding now.
            writer_available: check_writer(session, target.id, lease).is_ok()
                && !(session.control().playback().status == PlaybackStatus::Playing
                    && matches!(target.owner, ControlOwner::Processor(_))),
        })
    }

    /// Report a rejected stamp without entering pickup or disturbing an
    /// unrelated writer that may already own the target.
    pub fn discarded(
        &self,
        session: &ProjectSession,
        read: &ReadOwner<'_>,
        generation: u64,
        sample: ControllerCcSample,
    ) -> SampleOutcome {
        if session.revision() != read.revision || self.active_generation != Some(generation) {
            return SampleOutcome::Blocked(PlaybackBlock::StaleAuthority);
        }
        match mapped_cc(session, read.source, sample) {
            Ok(Some(mapping)) if !mapping.enabled => {
                SampleOutcome::Blocked(PlaybackBlock::Disabled)
            }
            Ok(Some(_)) if read.transport.status == PlaybackStatus::Playing => {
                SampleOutcome::Blocked(PlaybackBlock::RollingClockUnproven)
            }
            Ok(Some(mapping)) if read.rolling.observed_through(sample) => {
                Self::retired_rolling(session, read, generation, mapping.id, sample)
            }
            Ok(Some(mapping)) => SampleOutcome::Discarded {
                mapping: mapping.id,
            },
            Ok(None) => SampleOutcome::Unmapped,
            Err(reason) => SampleOutcome::Blocked(reason),
        }
    }

    fn retired_rolling(
        session: &ProjectSession,
        read: &ReadOwner<'_>,
        generation: u64,
        mapping: ControllerMappingId,
        sample: ControllerCcSample,
    ) -> SampleOutcome {
        let position = read
            .rolling
            .retired_position(session, read, generation, mapping, sample);
        SampleOutcome::Blocked(
            position.map_or(PlaybackBlock::RollingClockUnproven, |position| {
                PlaybackBlock::RollingLate(Box::new(position))
            }),
        )
    }

    pub fn clear(&mut self, session: &mut ProjectSession) {
        for state in std::mem::take(&mut self.bindings).into_values() {
            state.retire(session);
        }
        self.last_ms = None;
        self.active_generation = None;
        self.stopped_off_plan = None;
    }

    /// A stopped `BaseEdit` can republish the graph. Only its exact plan
    /// may preserve the revalidated bindings when observed active later.
    pub fn note_stopped_off_plan(&mut self, generation: Option<u64>) {
        self.stopped_off_plan = generation;
    }

    fn observe_graph_replacement(&mut self, active: u64) -> bool {
        if self.active_generation == Some(active) {
            return false;
        }
        let previous = self.active_generation.replace(active);
        let expected = self.stopped_off_plan.take();
        previous.is_some() && expected != Some(active)
    }

    fn retire_mapping(&mut self, session: &mut ProjectSession, mapping: ControllerMappingId) {
        if let Some(state) = self.bindings.remove(&mapping) {
            state.retire(session);
        }
    }

    pub fn retire_source(&mut self, session: &mut ProjectSession, source: ControllerSourceId) {
        let stale: Vec<_> = self
            .bindings
            .iter()
            .filter_map(|(id, state)| (state.basis.mapping.source == source).then_some(*id))
            .collect();
        for id in stale {
            self.retire_mapping(session, id);
        }
    }

    fn retire_read_basis(&mut self, session: &mut ProjectSession, read: &ReadOwner<'_>) {
        let stale: Vec<_> = self
            .bindings
            .iter()
            .filter_map(|(id, state)| {
                (state.basis.mapping.source == read.source
                    && state.basis.grant == read.grant
                    && state.basis.revision == read.revision
                    && state.basis.clock.baseline == read.clock.baseline)
                    .then_some(*id)
            })
            .collect();
        for id in stale {
            self.retire_mapping(session, id);
        }
    }

    /// Run once per App cadence before the actual sample handoff. Only
    /// a current owner may finish an idle group; stale owners are retired,
    /// never committed. App/system revisions are checked again for each
    /// group because one Off commit can advance the Project.
    pub fn poll(
        &mut self,
        session: &mut ProjectSession,
        access: &LiveAccess<'_>,
        now_ms: u64,
        continuous: bool,
    ) -> Vec<EndOutcome> {
        let new_cadence = self.last_ms != Some(now_ms);
        let regressed = self.last_ms.is_some_and(|last| now_ms < last);
        let graph_replaced = self.observe_graph_replacement(access.active_generation);
        if !regressed {
            self.last_ms = Some(now_ms);
        }
        let keys: Vec<_> = self.bindings.keys().copied().collect();
        let mut outcomes = Vec::new();
        for mapping in keys {
            let Some(mut state) = self.bindings.remove(&mapping) else {
                continue;
            };
            let rolling = state.basis.transport.status == PlaybackStatus::Playing;
            // A direct callback without the handoff has already passed
            // this candidate or interrupted the held writer.
            let missed = rolling
                && ((state.queued.is_some() && new_cadence)
                    || access
                        .clock
                        .is_none_or(|clock| clock.now != state.basis.clock.now));
            if rolling && continuous {
                state.basis.transport.position = session.control().playback().position;
            }
            // clock_advance prunes a completed Touch return without
            // invalidating pickup. A real ownership change still fails
            // the generation and binding checks below.
            let idle = state.idle.boundary(now_ms);
            if state.basis.transport.mode == AutomationMode::Touch
                && idle == IdleBoundary::Idle
                && session.control().writer_state(state.basis.target.id) == WriterState::Idle
            {
                state.lease = None;
            }
            let blocked = if regressed {
                Some(PlaybackBlock::ClockRegressed)
            } else if let Err(block) =
                check_writer(session, state.basis.target.id, state.lease.as_ref())
            {
                Some(block)
            } else if (rolling && (!continuous || missed))
                || graph_replaced
                || !state.basis.matches(session, access)
            {
                Some(PlaybackBlock::StaleAuthority)
            } else {
                None
            };
            if let Some(reason) = blocked {
                let status = if state.queued.is_some() {
                    SampleOutcome::Discarded { mapping }
                } else {
                    SampleOutcome::Blocked(reason)
                };
                state.retire(session);
                outcomes.push(EndOutcome { mapping, status });
            } else if let Some(clock) = access.clock {
                state.basis.clock = clock.clone();
                if idle != IdleBoundary::End {
                    self.bindings.insert(mapping, state);
                    continue;
                }
                let before = session.revision();
                let edited = state.basis.target.id;
                let result = state.finish(session);
                if let Ok(GestureEnd::BaseEdit { value }) = &result
                    && before.0.checked_add(1) == Some(session.revision().0)
                {
                    self.revalidate_stopped_off_siblings(session, access, before, edited);
                    state.basis.target.base = *value;
                    state.basis.revision = session.revision();
                }
                if result.is_ok() && state.basis.matches(session, access) {
                    // The group ended, not the absolute pickup binding.
                    // The next input always evaluates the new reference.
                    self.bindings.insert(mapping, state);
                }
                let status = match result {
                    Ok(end) => SampleOutcome::Ended { mapping, end },
                    Err(reason) => SampleOutcome::Blocked(reason),
                };
                outcomes.push(EndOutcome { mapping, status });
            }
        }
        outcomes
    }

    // A successful existing SetParameterBase changes only that target.
    // Revalidate an already admitted *different* stopped Off preview
    // against the new revision; do not rebase a recording writer, a
    // stale input packet, or any ordinary foreign revision. A pending
    // pickup still re-evaluates the reference on its next actual read.
    fn revalidate_stopped_off_siblings(
        &mut self,
        session: &ProjectSession,
        access: &LiveAccess<'_>,
        prior: ProjectRevision,
        edited: ParameterTargetId,
    ) {
        for state in self.bindings.values_mut() {
            if state.basis.revision == prior
                && state.basis.target.id != edited
                && state.basis.transport.mode == AutomationMode::Off
                && state.basis.transport.status == PlaybackStatus::Stopped
                && state.basis.transport.recording.is_none()
                && state
                    .lease
                    .as_ref()
                    .is_none_or(|lease| session.control().owns_controller_gesture(lease))
                && state.basis.matches_current_content(session, access)
            {
                state.basis.revision = session.revision();
            }
        }
    }

    /// Accept only an already-read sample from the current grant owner.
    /// A completed rolling position is late. Its exact right edge can
    /// be queued without touching the writer until the callback handoff.
    pub fn sample(
        &mut self,
        session: &mut ProjectSession,
        read: &ReadOwner<'_>,
        access: &LiveAccess<'_>,
        sample: ControllerCcSample,
        now_ms: u64,
    ) -> SampleOutcome {
        // Non-RT caller must have polled this exact virtual clock first.
        if self.last_ms != Some(now_ms) {
            return SampleOutcome::Blocked(PlaybackBlock::CadenceRequired);
        }
        let clock_is_current = access.clock.is_some_and(|clock| {
            read.clock.same_owner(clock)
                && sample.frame.same_epoch(read.clock.now)
                && sample.frame.frame() <= read.clock.now.frame()
                && sample.frame.same_epoch(clock.now)
                && sample.frame.frame() <= clock.now.frame()
        });
        if sample.grant != read.grant
            || self.active_generation != Some(access.active_generation)
            || !access.permits(read.source, read.grant)
            || session.revision() != read.revision
            || !read.clock.baseline.matches(session.controller())
            || !clock_is_current
        {
            self.retire_read_basis(session, read);
            return SampleOutcome::Blocked(PlaybackBlock::StaleAuthority);
        }
        let mapping = match mapped_cc(session, read.source, sample) {
            Ok(Some(mapping)) => mapping.clone(),
            Ok(None) => return SampleOutcome::Unmapped,
            Err(block) => return SampleOutcome::Blocked(block),
        };
        let mapping_id = mapping.id;
        // A known rolling frame always goes through rolling admission,
        // including a transport transition between read and handoff.
        if session.control().playback().status != PlaybackStatus::Playing
            && (read.transport.status == PlaybackStatus::Playing
                || read.rolling.observed_through(sample))
        {
            return Self::retired_rolling(
                session,
                read,
                access.active_generation,
                mapping_id,
                sample,
            );
        }
        if read.transport != ReadTransport::capture(session) || read.transport.generation.is_none()
        {
            return SampleOutcome::Discarded {
                mapping: mapping_id,
            };
        }
        let basis = match Self::admit(session, read, access, mapping) {
            Ok(basis) => basis,
            Err(reason) => {
                self.retire_mapping(session, mapping_id);
                return SampleOutcome::Blocked(reason);
            }
        };
        if basis.transport.status == PlaybackStatus::Playing {
            return self.queue_current(session, read, access, basis, sample);
        }
        let mut state = if let Some(state) = self.bindings.remove(&mapping_id) {
            if state.basis.matches(session, access) {
                state
            } else {
                state.retire(session);
                BindingState::new(basis)
            }
        } else {
            BindingState::new(basis)
        };
        match state.sample(session, sample.value, now_ms) {
            Ok(outcome) => {
                self.bindings.insert(mapping_id, state);
                outcome
            }
            Err(reason) => {
                state.retire(session);
                SampleOutcome::Blocked(reason)
            }
        }
    }

    fn admit(
        session: &ProjectSession,
        read: &ReadOwner<'_>,
        access: &LiveAccess<'_>,
        mapping: ControllerMapping,
    ) -> Result<BindingOwner, PlaybackBlock> {
        if !mapping.enabled {
            return Err(PlaybackBlock::Disabled);
        }
        let target = session
            .project()
            .control
            .targets
            .get(&mapping.target)
            .ok_or(PlaybackBlock::UnavailableTarget)?
            .clone();
        if target.is_readonly() {
            return Err(PlaybackBlock::ReadOnly);
        }
        let transport = TransportOwner::current(session, &target);
        if transport.status != PlaybackStatus::Playing {
            transport.check_stopped(&target)?;
        }
        let basis = BindingOwner {
            mapping,
            target,
            transport,
            grant: read.grant,
            revision: read.revision,
            clock: access.clock.ok_or(PlaybackBlock::StaleAuthority)?.clone(),
        };
        if !basis.matches(session, access) {
            return Err(PlaybackBlock::StaleAuthority);
        }
        Ok(basis)
    }
}

#[cfg(test)]
mod tests;

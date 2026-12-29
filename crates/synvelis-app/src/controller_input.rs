//! Non-RT ownership and timestamp qualification for an explicitly
//! selected MIDI controller input. This module owns physical reads only;
//! the App binds the opaque grant to a logical Project slot, confirms an
//! authored mapping by CAS, and routes qualified stopped domain input.
//! Current master delivery requires an exclusive split callback handoff.
//! No physical port/permission/candidate is a persisted Project value.

mod app;
mod feedback;
mod future_input;
mod playback;
mod rolling;
pub(crate) use app::ControllerInputApp;
pub use app::{
    ControllerAppError, ControllerLearnApplied, ControllerLearnChoice, ControllerLearnProgress,
    ControllerLearnReview, ControllerReadObservation, ControllerSlotStatus,
};
pub(crate) use feedback::OutputGrantStamp;
pub use feedback::{
    FeedbackOutcome as ControllerFeedbackOutcome, OutputChoice as ControllerOutputChoice,
    OutputFault as ControllerOutputFault,
};
pub use playback::{
    ControllerPluginStage, PlaybackBlock as ControllerDomainBlock,
    SampleOutcome as ControllerDomainStatus,
};
pub use rolling::ControllerRollingPosition;

use std::collections::{BTreeMap, BTreeSet};

use future_input::{Discarded, FutureFault, PendingCc, Purpose, ReadContext, Refused};

use ruviform_audio_core::{
    device::DeviceError,
    midi_input::{
        MidiInput, MidiInputEnumerator, MidiInputInfo, MidiInputPort, MidiSupport, TimedMidiInput,
    },
};
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, EngineFrame, InputStamp, MidiChannel, MidiController, MidiGroup,
    MidiKind, MidiValue, TimeBase, TimestampProvenance, map_stamp_to_frame,
};
use synvelis_project::{
    ControllerCcAddress, ParameterTargetId, ProjectRevision, RuntimeClockEpochRef,
    RuntimeInstanceId, controller::ProjectBaselineIdentity,
};

const MAX_READ: usize = 256;
const MAX_PREARM_READS: usize = 4;
const LEARN_TIMEOUT_MS: u64 = 15_000;

/// Process-local actual controller clock observation. The App obtains
/// this from the active device callback, not a UI-supplied MIDI timestamp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ControllerClockWitness {
    pub baseline: ProjectBaselineIdentity,
    pub runtime: RuntimeInstanceId,
    pub geometry: u64,
    /// Prepared maximum frames per callback, not a predicted next interval.
    pub max_callback_frames: u32,
    pub device_epoch: RuntimeClockEpochRef,
    pub now: EngineFrame,
    pub frame_base: TimeBase,
}

impl ControllerClockWitness {
    pub(crate) fn same_owner(&self, current: &Self) -> bool {
        self.baseline == current.baseline
            && self.runtime == current.runtime
            && self.geometry == current.geometry
            && self.max_callback_frames == current.max_callback_frames
            && self.device_epoch == current.device_epoch
            && self.frame_base == current.frame_base
            && self.now.same_epoch(current.now)
            && self.now.epoch().get() == self.device_epoch.0
            && current.now.epoch().get() == current.device_epoch.0
            && current.now.frame() >= self.now.frame()
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ControllerGrantId(u64);

/// Opaque process-local identity of one explicitly armed Learn review.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ControllerLearnId(u64);

/// An exact current port selection returned by the App's enumeration.
/// Display metadata supplies no authority to mint a new selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControllerPortChoice {
    catalog: u64,
    backend: String,
    info: MidiInputInfo,
}

impl ControllerPortChoice {
    /// Backend namespace for this current selected enumeration handle.
    #[must_use]
    pub fn backend(&self) -> &str {
        &self.backend
    }

    /// Live enumeration metadata for display, not a persisted grant.
    #[must_use]
    pub const fn info(&self) -> &MidiInputInfo {
        &self.info
    }
}

/// Typed reason a current controller owner or pending Learn is unavailable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControllerInputFault {
    /// The enumeration choice or its Project owner was retired.
    StaleSelection,
    /// That exact endpoint already has an open controller subscription.
    DuplicateEndpoint,
    /// The backend advertised multiple handles under one identity.
    AmbiguousSelection,
    /// Only the declared native MIDI1 controller dialect is supported.
    UnsupportedProtocol,
    /// A current device clock/calibration could not be established.
    UntrustedClock,
    /// The current permission, Project or device-clock identity has retired.
    StaleGrant,
    /// The selected endpoint no longer matches its exact description.
    ChangedEndpoint,
    /// An actual backend operation failed.
    Backend(DeviceError),
    /// The backend exceeded the bounded read contract.
    OversizedRead,
    /// The backend reported dropped events.
    LostEvents,
    /// Source timestamps moved backwards.
    NonMonotonic,
    /// A timestamp lies beyond the observed device timeline.
    FutureStamp,
    /// The one-read candidate budget could not contain all exact work.
    FutureQueueFull {
        /// Previously retained candidates discarded with the rejected batch.
        pending: usize,
        /// New candidates discarded with the rejected batch.
        read: usize,
    },
    /// The next advanced actual reservation did not cover the held stamp.
    FutureReservationMissed {
        /// Previously retained candidates discarded with the rejected batch.
        pending: usize,
        /// New candidates discarded with the rejected batch.
        read: usize,
    },
    /// An event contradicts the declared native seven-bit MIDI1 format.
    WrongFormat,
    /// The monotonic token or deadline domain is exhausted.
    Exhausted,
    /// Another Learn is already armed or under review.
    Busy,
    /// The bounded pre-arm drain did not establish an empty read boundary.
    Backlog,
    /// This exact Learn/revision/permission is no longer reviewable.
    StaleLearn,
    /// The exclusive review deadline was reached.
    TimedOut,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ControllerCcSample {
    pub grant: ControllerGrantId,
    pub channel: MidiChannel,
    pub controller: MidiController,
    pub value: u8,
    pub stamp: InputStamp,
    pub frame: EngineFrame,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ControllerRead {
    pub samples: Vec<ControllerCcSample>,
    discarded: Discarded,
    pub drained: usize,
    pub pressure_notifications: u64,
    pub unsupported: u64,
    pub feedback_suppressed: usize,
    pub future_held: usize,
    pub future_retired: usize,
    pub read_performed: bool,
}

struct CatalogPort {
    info: MidiInputInfo,
    port: Box<dyn MidiInputPort>,
}

struct Catalog {
    id: u64,
    backend: String,
    baseline: ProjectBaselineIdentity,
    ports: Vec<CatalogPort>,
}

struct Grant {
    backend: String,
    info: MidiInputInfo,
    port: Box<dyn MidiInputPort>,
    input: Box<dyn MidiInput>,
    owner: ControllerClockWitness,
    anchor: ClockAnchor,
    accept_after: u64,
    last_ticks: Option<u64>,
    batch: Vec<TimedMidiInput>,
    pending: PendingCc,
    retired_pending: usize,
}

#[derive(Clone, Copy)]
struct PendingAdmission<'a> {
    revision: ProjectRevision,
    generation: u64,
    callback_frames: Option<u32>,
    reserved: &'a BTreeSet<ControllerCcAddress>,
    binding: &'a dyn Fn(ControllerCcSample) -> Option<playback::PendingBinding>,
}

impl From<Refused> for ControllerInputFault {
    fn from(fault: Refused) -> Self {
        match fault.kind {
            FutureFault::Retired | FutureFault::ChangedOwner | FutureFault::UnadvancedWitness => {
                Self::StaleGrant
            }
            FutureFault::UntrustedSample => Self::UntrustedClock,
            FutureFault::NonMonotonic => Self::NonMonotonic,
            FutureFault::TooFar | FutureFault::FutureLearnUnsupported => Self::FutureStamp,
            FutureFault::Capacity => Self::FutureQueueFull {
                pending: fault.discarded_pending,
                read: fault.discarded_read,
            },
            FutureFault::UnreachedAtNextWitness => Self::FutureReservationMissed {
                pending: fault.discarded_pending,
                read: fault.discarded_read,
            },
        }
    }
}

impl Grant {
    fn read(
        &mut self,
        id: ControllerGrantId,
        clock: &ControllerClockWitness,
        allow_normal_future: bool,
    ) -> Result<ControllerRead, ControllerInputFault> {
        if !self.owner.same_owner(clock) {
            return Err(ControllerInputFault::StaleGrant);
        }
        if self.port.info() != self.info {
            return Err(ControllerInputFault::ChangedEndpoint);
        }
        self.batch.clear();
        let stats = self
            .input
            .read(&mut self.batch, MAX_READ)
            .map_err(ControllerInputFault::Backend)?;
        if self.batch.len() > MAX_READ {
            return Err(ControllerInputFault::OversizedRead);
        }
        if stats.dropped != 0 {
            return Err(ControllerInputFault::LostEvents);
        }
        let mut samples = Vec::with_capacity(self.batch.len());
        let mut ticks = self.last_ticks;
        // No event escapes until the *whole* current read passes. The
        // backend's arrival order remains the order within equal stamps.
        for event in &self.batch {
            if ticks.is_some_and(|previous| event.stamp.ticks < previous) {
                return Err(ControllerInputFault::NonMonotonic);
            }
            ticks = Some(event.stamp.ticks);
            if event.stamp.domain == ClockDomainId::UNKNOWN
                || event.stamp.provenance == TimestampProvenance::Estimated
            {
                return Err(ControllerInputFault::UntrustedClock);
            }
            let mapped =
                map_stamp_to_frame(&event.stamp, &self.anchor, clock.frame_base, clock.now)
                    .map_err(|_| ControllerInputFault::UntrustedClock)?;
            if mapped.provenance == TimestampProvenance::Estimated {
                return Err(ControllerInputFault::UntrustedClock);
            }
            let future = mapped.frame.frame() > clock.now.frame();
            if future && !allow_normal_future {
                return Err(ControllerInputFault::FutureStamp);
            }
            if event.event.group != MidiGroup::ZERO {
                return Err(ControllerInputFault::WrongFormat);
            }
            let MidiKind::ControlChange { controller, value } = event.event.kind else {
                // Only qualified absolute CC can be retained. Other
                // MIDI data keeps the existing strict future boundary.
                if future {
                    return Err(ControllerInputFault::FutureStamp);
                }
                continue;
            };
            // Channel-mode messages are valid MIDI1 but not initial
            // absolute controller mappings.
            if controller.get() >= 120 {
                if future {
                    return Err(ControllerInputFault::FutureStamp);
                }
                continue;
            }
            let value7 = MidiValue::as_u7(value);
            if MidiValue::from_u7(value7) != value {
                return Err(ControllerInputFault::WrongFormat);
            }
            if mapped.frame.frame() > self.accept_after {
                samples.push(ControllerCcSample {
                    grant: id,
                    channel: event.event.channel,
                    controller,
                    value: value7,
                    stamp: event.stamp,
                    frame: mapped.frame,
                });
            }
        }
        self.last_ticks = ticks;
        self.owner.now = clock.now;
        Ok(ControllerRead {
            samples,
            discarded: Discarded::default(),
            drained: self.batch.len(),
            pressure_notifications: stats.pressure_notifications,
            unsupported: stats.unsupported,
            feedback_suppressed: 0,
            future_held: 0,
            future_retired: 0,
            read_performed: true,
        })
    }

    fn discard_future(&mut self) {
        self.retired_pending = self
            .retired_pending
            .saturating_add(self.pending.discard_future());
    }

    fn read_for_pump(
        &mut self,
        id: ControllerGrantId,
        clock: &ControllerClockWitness,
        purpose: Purpose,
        admission: PendingAdmission<'_>,
    ) -> Result<ControllerRead, ControllerInputFault> {
        if !self.owner.same_owner(clock) {
            return Err(ControllerInputFault::StaleGrant);
        }
        if self.port.info() != self.info {
            return Err(ControllerInputFault::ChangedEndpoint);
        }
        let mut read = if self.owner.now == clock.now {
            ControllerRead {
                samples: Vec::new(),
                discarded: Discarded::default(),
                drained: 0,
                pressure_notifications: 0,
                unsupported: 0,
                feedback_suppressed: 0,
                future_held: 0,
                future_retired: 0,
                read_performed: false,
            }
        } else {
            self.read(id, clock, purpose == Purpose::Normal)?
        };
        let context = ReadContext {
            grant: id,
            revision: admission.revision,
            generation: admission.generation,
            callback_frames: admission.callback_frames,
            witness: clock,
            anchor: self.anchor,
            purpose,
            binding: admission.binding,
            accept_after: self.accept_after,
            lookahead_frames: clock.max_callback_frames,
        };
        // Every raw event was already timestamp/format/loss validated.
        // Check the current reservation on both fresh and deferred CCs,
        // before either Learn or normal domain delivery.
        let candidates = self.pending.observe(context, &read.samples, |sample| {
            !ControllerCcAddress::absolute7(sample.channel.get(), sample.controller.get())
                .is_ok_and(|address| !admission.reserved.contains(&address))
        })?;
        read.samples = candidates.ready;
        read.discarded = candidates.discarded;
        read.feedback_suppressed = candidates.echo_suppressed;
        read.future_held = candidates.held;
        read.future_retired =
            std::mem::take(&mut self.retired_pending).saturating_add(candidates.retired);
        Ok(read)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LearnArm {
    id: ControllerLearnId,
    grant: ControllerGrantId,
    target: ParameterTargetId,
    revision: ProjectRevision,
    owner: ControllerClockWitness,
    deadline: u64,
    watermark: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ControllerLearnCandidate {
    arm: LearnArm,
    pub sample: ControllerCcSample,
}

impl ControllerLearnCandidate {
    pub(crate) const fn id(&self) -> ControllerLearnId {
        self.arm.id
    }
    pub(crate) const fn target(&self) -> ParameterTargetId {
        self.arm.target
    }
    pub(crate) const fn revision(&self) -> ProjectRevision {
        self.arm.revision
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ControllerLearnStatus {
    Idle,
    Armed(ControllerLearnId),
    Candidate(ControllerLearnCandidate),
    Cancelled(ControllerLearnId),
    Confirmed(ControllerLearnId),
    Blocked(ControllerLearnId, ControllerInputFault),
}

#[derive(Default)]
pub(crate) struct ControllerInputOwner {
    // Monotonic across project/catalog/grant replacement. A retired
    // permission/subscription identity cannot be minted again.
    next_id: u64,
    catalog: Option<Catalog>,
    grants: BTreeMap<ControllerGrantId, Grant>,
    arm: Option<LearnArm>,
    status: Option<ControllerLearnStatus>,
    last_ui_ms: Option<u64>,
}

impl ControllerInputOwner {
    fn issue(&mut self) -> Result<u64, ControllerInputFault> {
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(ControllerInputFault::Exhausted)?;
        Ok(self.next_id)
    }

    /// Enumerate exact live handles. Refreshing one backend retires its
    /// previous input permissions and selection tokens; visible labels
    /// cannot reconnect a former owner.
    pub(crate) fn enumerate(
        &mut self,
        backend: &str,
        ports: &dyn MidiInputEnumerator,
        baseline: ProjectBaselineIdentity,
    ) -> Result<Vec<ControllerPortChoice>, ControllerInputFault> {
        let retired = self
            .grants
            .iter()
            .filter_map(|(id, g)| (g.backend == backend).then_some(*id))
            .collect::<Vec<_>>();
        for id in retired {
            self.revoke(id);
        }
        self.catalog = None;
        if backend.trim().is_empty() {
            return Err(ControllerInputFault::StaleSelection);
        }
        let id = self.issue()?;
        let ports = ports
            .input_ports()
            .map_err(ControllerInputFault::Backend)?
            .into_iter()
            .map(|port| CatalogPort {
                info: port.info(),
                port,
            })
            .collect::<Vec<_>>();
        let choices = ports
            .iter()
            .map(|entry| ControllerPortChoice {
                catalog: id,
                backend: backend.into(),
                info: entry.info.clone(),
            })
            .collect();
        self.catalog = Some(Catalog {
            id,
            backend: backend.into(),
            baseline,
            ports,
        });
        Ok(choices)
    }

    /// Opens only the selected enumeration handle, with a current
    /// calibrated native-MIDI1 clock. The App separately rules out
    /// overlap with other input owners and a second logical-slot grant.
    pub(crate) fn attach(
        &mut self,
        choice: &ControllerPortChoice,
        clock: &ControllerClockWitness,
        anchor: ClockAnchor,
        revision: ProjectRevision,
        generation: u64,
    ) -> Result<ControllerGrantId, ControllerInputFault> {
        if self
            .grants
            .values()
            .any(|grant| grant.backend == choice.backend && grant.info.id == choice.info.id)
        {
            return Err(ControllerInputFault::DuplicateEndpoint);
        }
        let catalog = self
            .catalog
            .as_mut()
            .filter(|catalog| {
                catalog.id == choice.catalog
                    && catalog.backend == choice.backend
                    && catalog.baseline == clock.baseline
            })
            .ok_or(ControllerInputFault::StaleSelection)?;
        let matches = catalog
            .ports
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.info.id == choice.info.id)
            .collect::<Vec<_>>();
        if matches.len() > 1 {
            return Err(ControllerInputFault::AmbiguousSelection);
        }
        let [(index, entry)] = matches.as_slice() else {
            return Err(ControllerInputFault::StaleSelection);
        };
        let index = *index;
        if entry.info != choice.info || entry.port.info() != entry.info || choice.info.id.is_empty()
        {
            return Err(ControllerInputFault::ChangedEndpoint);
        }
        let caps = entry.info.capabilities;
        if caps.supports_ump
            || caps.protocols.midi1_channel_voice != MidiSupport::Supported
            || caps.protocols.ump_midi1_channel_voice != MidiSupport::Unsupported
            || caps.protocols.ump_midi2_channel_voice != MidiSupport::Unsupported
        {
            return Err(ControllerInputFault::UnsupportedProtocol);
        }
        if !caps.provides_timestamps
            || caps.clock_domain != Some(anchor.domain)
            || anchor.domain == ClockDomainId::UNKNOWN
            || !anchor.frame.same_epoch(clock.now)
            || anchor.frame.frame() > clock.now.frame()
            || clock.now.epoch().get() != clock.device_epoch.0
            || anchor.calibration == TimestampProvenance::Estimated
        {
            return Err(ControllerInputFault::UntrustedClock);
        }
        let CatalogPort { info, port } = catalog.ports.remove(index);
        let id = ControllerGrantId(self.issue()?);
        let mut input = port.open().map_err(ControllerInputFault::Backend)?;
        if port.info() != info {
            input.close();
            return Err(ControllerInputFault::ChangedEndpoint);
        }
        self.grants.insert(
            id,
            Grant {
                backend: choice.backend.clone(),
                info,
                port,
                input,
                owner: clock.clone(),
                anchor,
                accept_after: clock.now.frame(),
                last_ticks: None,
                batch: Vec::with_capacity(MAX_READ),
                pending: PendingCc::at_grant(id, revision, generation, clock, anchor),
                retired_pending: 0,
            },
        );
        Ok(id)
    }

    pub(crate) fn active(&self, id: ControllerGrantId) -> bool {
        self.grants.contains_key(&id)
    }

    pub(crate) fn grant_info(&self, id: ControllerGrantId) -> Option<(&str, &MidiInputInfo)> {
        let grant = self.grants.get(&id)?;
        Some((&grant.backend, &grant.info))
    }

    pub(crate) fn reset_session(&mut self) {
        self.clear();
        self.status = None;
        self.last_ui_ms = None;
    }

    fn current_grant(&self, id: ControllerGrantId, current: &ControllerClockWitness) -> bool {
        self.grants
            .get(&id)
            .is_some_and(|grant| grant.owner.same_owner(current) && grant.port.info() == grant.info)
    }

    pub(crate) fn active_ids(&self) -> Vec<ControllerGrantId> {
        self.grants.keys().copied().collect()
    }

    pub(crate) fn revoke(&mut self, id: ControllerGrantId) -> bool {
        let Some(mut grant) = self.grants.remove(&id) else {
            return false;
        };
        grant.input.close();
        if self.arm.as_ref().is_some_and(|arm| arm.grant == id) {
            self.block_learn(ControllerInputFault::StaleGrant, None);
        }
        true
    }

    pub(crate) fn clear(&mut self) {
        for id in self.active_ids() {
            self.revoke(id);
        }
        self.catalog = None;
    }

    fn read_raw(
        &mut self,
        id: ControllerGrantId,
        clock: &ControllerClockWitness,
    ) -> Result<ControllerRead, ControllerInputFault> {
        let result = self
            .grants
            .get_mut(&id)
            .ok_or(ControllerInputFault::StaleGrant)?
            .read(id, clock, false);
        self.finish_read(id, result)
    }

    fn finish_read(
        &mut self,
        id: ControllerGrantId,
        result: Result<ControllerRead, ControllerInputFault>,
    ) -> Result<ControllerRead, ControllerInputFault> {
        if let Err(ref fault) = result {
            // A failed/ambiguous subscription is not reused as a
            // current permission. Retiring it also retires Learn.
            if self.arm.as_ref().is_some_and(|arm| arm.grant == id) {
                self.block_learn(fault.clone(), None);
            }
            self.revoke(id);
        }
        result
    }

    fn resume_after(&mut self, id: ControllerGrantId, clock: &ControllerClockWitness) {
        if let Some(grant) = self.grants.get_mut(&id)
            && grant.owner.same_owner(clock)
        {
            grant.accept_after = grant.accept_after.max(clock.now.frame());
            grant.discard_future();
        }
    }

    fn block_learn(&mut self, fault: ControllerInputFault, clock: Option<&ControllerClockWitness>) {
        if let Some(arm) = self.arm.take() {
            if let Some(clock) = clock {
                self.resume_after(arm.grant, clock);
            }
            self.status = Some(ControllerLearnStatus::Blocked(arm.id, fault));
        }
    }

    fn tick_learn(
        &mut self,
        clock: &ControllerClockWitness,
        revision: ProjectRevision,
        now_ms: u64,
    ) {
        let backwards = self.last_ui_ms.is_some_and(|last| now_ms < last);
        self.last_ui_ms = Some(self.last_ui_ms.map_or(now_ms, |last| last.max(now_ms)));
        if let Some(arm) = self.arm.as_ref() {
            let fault = if backwards
                || !arm.owner.same_owner(clock)
                || arm.revision != revision
                || !self.current_grant(arm.grant, clock)
            {
                Some(ControllerInputFault::StaleLearn)
            } else if now_ms >= arm.deadline {
                Some(ControllerInputFault::TimedOut)
            } else {
                None
            };
            if let Some(fault) = fault {
                self.block_learn(fault, Some(clock));
            }
        }
    }

    /// Bounded pre-arm drain proves the queue boundary; merely opening
    /// a device or popping one queued CC is not permission to learn it.
    pub(crate) fn begin_learn(
        &mut self,
        grant: ControllerGrantId,
        target: ParameterTargetId,
        revision: ProjectRevision,
        clock: &ControllerClockWitness,
        now_ms: u64,
    ) -> Result<ControllerLearnId, ControllerInputFault> {
        let backwards = self.last_ui_ms.is_some_and(|last| now_ms < last);
        self.tick_learn(clock, revision, now_ms);
        if backwards {
            return Err(ControllerInputFault::StaleLearn);
        }
        if self.arm.is_some() {
            return Err(ControllerInputFault::Busy);
        }
        // A prior normal candidate must not become the first new Learn
        // observation. The pre-arm drain is still the existing strict
        // raw boundary, not a future-enabled read.
        if let Some(owner) = self.grants.get_mut(&grant) {
            owner.discard_future();
        }
        let mut empty = false;
        for _ in 0..MAX_PREARM_READS {
            let read = self.read_raw(grant, clock)?;
            if read.drained == 0 {
                empty = true;
                break;
            }
        }
        if !empty {
            return Err(ControllerInputFault::Backlog);
        }
        self.resume_after(grant, clock);
        let deadline = now_ms
            .checked_add(LEARN_TIMEOUT_MS)
            .ok_or(ControllerInputFault::Exhausted)?;
        let id = ControllerLearnId(self.issue()?);
        self.arm = Some(LearnArm {
            id,
            grant,
            target,
            revision,
            owner: clock.clone(),
            deadline,
            watermark: clock.now.frame(),
        });
        self.status = Some(ControllerLearnStatus::Armed(id));
        Ok(id)
    }

    /// One real physical read. While selected for Learn the grant's
    /// samples are not also returned for normal delivery; the first
    /// qualified address after the arm boundary is frozen.
    #[cfg(test)]
    fn pump(
        &mut self,
        grant: ControllerGrantId,
        clock: &ControllerClockWitness,
        revision: ProjectRevision,
        now_ms: u64,
    ) -> Result<ControllerRead, ControllerInputFault> {
        self.pump_with_reservations(
            grant,
            clock,
            now_ms,
            PendingAdmission {
                revision,
                generation: 1,
                callback_frames: None,
                reserved: &BTreeSet::new(),
                binding: &|_| Some(playback::PendingBinding::Unmapped),
            },
        )
    }

    fn pump_with_reservations(
        &mut self,
        grant: ControllerGrantId,
        clock: &ControllerClockWitness,
        now_ms: u64,
        admission: PendingAdmission<'_>,
    ) -> Result<ControllerRead, ControllerInputFault> {
        let purpose = self
            .arm
            .as_ref()
            .filter(|arm| arm.grant == grant)
            .map_or(Purpose::Normal, |arm| Purpose::Learn(arm.id));
        self.tick_learn(clock, admission.revision, now_ms);
        // Recheck retained candidates even on the same witness; no
        // backend read or ready sample is manufactured without progress.
        // Preserve the prior Learn phase across timeout/cancel in this
        // cadence, exactly as the old was-learning suppression did.
        let result = self
            .grants
            .get_mut(&grant)
            .ok_or(ControllerInputFault::StaleGrant)?
            .read_for_pump(grant, clock, purpose, admission);
        let mut read = self.finish_read(grant, result)?;
        if purpose != Purpose::Normal {
            if let Some(arm) = self.arm.as_ref()
                && matches!(self.status, Some(ControllerLearnStatus::Armed(_)))
                && let Some(sample) = read
                    .samples
                    .iter()
                    .find(|sample| sample.frame.frame() > arm.watermark)
            {
                self.status = Some(ControllerLearnStatus::Candidate(ControllerLearnCandidate {
                    arm: arm.clone(),
                    sample: *sample,
                }));
            }
            read.samples.clear();
        }
        Ok(read)
    }

    pub(crate) fn status(&self) -> ControllerLearnStatus {
        self.status.clone().unwrap_or(ControllerLearnStatus::Idle)
    }

    /// Inspect the exact current candidate at an explicit confirmation
    /// boundary. The caller's Project CAS—not this input owner—writes
    /// an authored mapping, after checking the conflicting row.
    pub(crate) fn review(
        &mut self,
        id: ControllerLearnId,
        clock: &ControllerClockWitness,
        revision: ProjectRevision,
        now_ms: u64,
    ) -> Result<ControllerLearnCandidate, ControllerInputFault> {
        self.tick_learn(clock, revision, now_ms);
        match &self.status {
            Some(ControllerLearnStatus::Candidate(candidate))
                if candidate.id() == id
                    && self.arm.as_ref().is_some_and(|arm| {
                        arm.id == id && self.current_grant(arm.grant, clock)
                    }) =>
            {
                Ok(candidate.clone())
            }
            Some(ControllerLearnStatus::Blocked(blocked, fault)) if *blocked == id => {
                Err(fault.clone())
            }
            _ => Err(ControllerInputFault::StaleLearn),
        }
    }

    /// Called only after the same reviewed Project edit succeeds.
    pub(crate) fn confirmed(
        &mut self,
        id: ControllerLearnId,
        clock: &ControllerClockWitness,
    ) -> Result<(), ControllerInputFault> {
        if !matches!(&self.status,Some(ControllerLearnStatus::Candidate(candidate)) if candidate.id()==id)
        {
            return Err(ControllerInputFault::StaleLearn);
        }
        if !self.arm.as_ref().is_some_and(|arm| {
            arm.id == id && arm.owner.same_owner(clock) && self.current_grant(arm.grant, clock)
        }) {
            self.block_learn(ControllerInputFault::StaleLearn, Some(clock));
            return Err(ControllerInputFault::StaleLearn);
        }
        let arm = self.arm.take().ok_or(ControllerInputFault::StaleLearn)?;
        self.resume_after(arm.grant, clock);
        self.status = Some(ControllerLearnStatus::Confirmed(id));
        Ok(())
    }

    pub(crate) fn cancel(
        &mut self,
        id: ControllerLearnId,
        clock: &ControllerClockWitness,
        revision: ProjectRevision,
        now_ms: u64,
    ) -> Result<(), ControllerInputFault> {
        self.tick_learn(clock, revision, now_ms);
        if let Some(ControllerLearnStatus::Blocked(blocked, fault)) = &self.status
            && *blocked == id
        {
            return Err(fault.clone());
        }
        if !self.arm.as_ref().is_some_and(|arm| {
            arm.id == id && arm.owner.same_owner(clock) && self.current_grant(arm.grant, clock)
        }) {
            return Err(ControllerInputFault::StaleLearn);
        }
        let arm = self.arm.take().ok_or(ControllerInputFault::StaleLearn)?;
        self.resume_after(arm.grant, clock);
        self.status = Some(ControllerLearnStatus::Cancelled(id));
        Ok(())
    }
}

impl Drop for ControllerInputOwner {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruviform_audio_core::midi_input::{
        MidiPortCapabilities, MidiPortOrigin,
        mock::{MockBackend, MockPort},
    };
    use ruviform_media_core::{ClockEpochId, MidiEvent, NoteKey};
    use synvelis_project::{
        Command, CounterIdGenerator, MASTER_FADER_RAW, Project, ProjectController, ProjectId,
        ProjectOp,
    };

    const DOMAIN: ClockDomainId = ClockDomainId::new(70);
    const OTHER: ClockDomainId = ClockDomainId::new(71);
    fn controller() -> ProjectController {
        ProjectController::new(
            Project::new(ProjectId::new(0), "learn"),
            Box::new(CounterIdGenerator::new(1)),
        )
    }
    fn frame_base() -> TimeBase {
        TimeBase::sample_rate(48_000).unwrap()
    }
    fn clock(c: &ProjectController, frame: u64, epoch: u64) -> ControllerClockWitness {
        ControllerClockWitness {
            baseline: c.baseline_identity(),
            runtime: RuntimeInstanceId(17),
            geometry: 3,
            max_callback_frames: 256,
            device_epoch: RuntimeClockEpochRef(epoch),
            now: EngineFrame::new(ClockEpochId::new(epoch), frame),
            frame_base: frame_base(),
        }
    }
    fn anchor(domain: ClockDomainId, epoch: u64) -> ClockAnchor {
        ClockAnchor {
            domain,
            stamp_ticks: 0,
            stamp_base: frame_base(),
            frame: EngineFrame::new(ClockEpochId::new(epoch), 0),
            calibration: TimestampProvenance::Carried,
        }
    }
    fn info(id: &str, domain: ClockDomainId) -> MidiInputInfo {
        MidiInputInfo::new(
            id.into(),
            "Same knob".into(),
            MidiPortOrigin::External,
            MidiPortCapabilities::stamped(false, domain),
        )
    }
    fn cc(
        domain: ClockDomainId,
        at: u64,
        channel: u8,
        controller: u8,
        value: u8,
    ) -> TimedMidiInput {
        TimedMidiInput {
            stamp: InputStamp {
                ticks: at,
                base: frame_base(),
                domain,
                provenance: TimestampProvenance::Carried,
            },
            event: MidiEvent {
                group: MidiGroup::ZERO,
                channel: MidiChannel::new(channel).unwrap(),
                kind: MidiKind::ControlChange {
                    controller: MidiController::new(controller).unwrap(),
                    value: MidiValue::from_u7(value),
                },
            },
        }
    }
    fn target() -> ParameterTargetId {
        ParameterTargetId::new(MASTER_FADER_RAW)
    }

    fn attach_at(
        owner: &mut ControllerInputOwner,
        c: &ProjectController,
        choice: &ControllerPortChoice,
        domain: ClockDomainId,
        frame: u64,
    ) -> Result<ControllerGrantId, ControllerInputFault> {
        owner.attach(
            choice,
            &clock(c, frame, 4),
            anchor(domain, 4),
            c.live_revision(),
            1,
        )
    }

    fn fixture(c: &ProjectController) -> (ControllerInputOwner, MockPort, ControllerGrantId) {
        let mut backend = MockBackend::new();
        let port = backend.add_port(info("a", DOMAIN));
        let mut owner = ControllerInputOwner::default();
        let choices = owner
            .enumerate("mock", &backend, c.baseline_identity())
            .unwrap();
        let grant = attach_at(&mut owner, c, &choices[0], DOMAIN, 100).unwrap();
        assert!(port.is_open());
        (owner, port, grant)
    }

    #[test]
    fn real_mock_subscription_and_prearm_boundary_freeze_first_candidate_without_duplicate_delivery()
     {
        let c = controller();
        let prior = c.live().clone();
        let mut backend = MockBackend::new();
        let a = backend.add_port(info("a", DOMAIN));
        let b = backend.add_port(info("b", OTHER));
        let mut owner = ControllerInputOwner::default();
        let choices = owner
            .enumerate("mock", &backend, c.baseline_identity())
            .unwrap();
        assert_eq!(choices[0].info.name, choices[1].info.name);
        assert_ne!(choices[0].info.id, choices[1].info.id);
        let grant = attach_at(&mut owner, &c, &choices[0], DOMAIN, 100).unwrap();
        assert_eq!(owner.active_ids(), [grant]);
        assert!(!b.is_open());
        assert!(matches!(
            attach_at(&mut owner, &c, &choices[0], DOMAIN, 100),
            Err(ControllerInputFault::DuplicateEndpoint)
        ));
        // Real queued old CC and an event on the *unopened* same-name
        // device cannot establish the candidate.
        a.push(cc(DOMAIN, 95, 1, 75, 1));
        b.push(cc(OTHER, 101, 1, 74, 99));
        let learn = owner
            .begin_learn(grant, target(), c.live_revision(), &clock(&c, 100, 4), 100)
            .unwrap();
        assert_eq!(a.pending_len(), 0);
        assert_eq!(b.pending_len(), 1);
        assert_eq!(owner.status(), ControllerLearnStatus::Armed(learn));
        assert_eq!(
            owner.begin_learn(grant, target(), c.live_revision(), &clock(&c, 100, 4), 100),
            Err(ControllerInputFault::Busy)
        );
        a.push_batch([
            cc(DOMAIN, 100, 1, 76, 3),
            cc(DOMAIN, 101, 2, 74, 64),
            cc(DOMAIN, 102, 3, 77, 127),
        ]);
        let read = owner
            .pump(grant, &clock(&c, 110, 4), c.live_revision(), 101)
            .unwrap();
        assert_eq!(read.drained, 3);
        assert_eq!(read.pressure_notifications, 0);
        assert_eq!(read.samples, [] as [ControllerCcSample; 0]);
        let review = owner
            .review(learn, &clock(&c, 110, 4), c.live_revision(), 101)
            .unwrap();
        assert_eq!(review.id(), learn);
        assert_eq!(review.target(), target());
        assert_eq!(review.revision(), c.live_revision());
        assert_eq!(
            (
                review.sample.channel.get(),
                review.sample.controller.get(),
                review.sample.value
            ),
            (2, 74, 64)
        );
        assert_eq!(review.sample.grant, grant);
        assert_eq!(review.sample.frame.frame(), 101);
        // A later change is neither a replacement Learn candidate nor a
        // normal mapped input while the user reviews the frozen candidate.
        a.push(cc(DOMAIN, 111, 4, 78, 4));
        assert_eq!(
            owner
                .pump(grant, &clock(&c, 120, 4), c.live_revision(), 102)
                .unwrap()
                .samples,
            [] as [ControllerCcSample; 0]
        );
        assert_eq!(
            owner
                .review(learn, &clock(&c, 120, 4), c.live_revision(), 102)
                .unwrap(),
            review
        );
        assert_eq!(c.live(), &prior);
        owner.confirmed(learn, &clock(&c, 120, 4)).unwrap();
        assert_eq!(owner.status(), ControllerLearnStatus::Confirmed(learn));
        assert_eq!(
            owner.review(learn, &clock(&c, 120, 4), c.live_revision(), 103),
            Err(ControllerInputFault::StaleLearn)
        );
        // A queued pre-confirm sample is not retrospectively delivered.
        a.push_batch([cc(DOMAIN, 119, 2, 74, 2), cc(DOMAIN, 121, 2, 74, 3)]);
        let next = owner
            .pump(grant, &clock(&c, 130, 4), c.live_revision(), 104)
            .unwrap();
        assert_eq!(next.samples.len(), 1);
        assert_eq!(next.samples[0].value, 3);
        assert_eq!(next.samples[0].frame.frame(), 121);
        assert_eq!(c.live(), &prior);
        owner.clear();
        assert!(!owner.active(grant));
        assert!(a.is_closed());
    }

    #[test]
    fn timeout_is_exclusive_and_cancel_never_confirms() {
        let c = controller();
        for (elapsed, eligible) in [
            (LEARN_TIMEOUT_MS - 1, true),
            (LEARN_TIMEOUT_MS, false),
            (LEARN_TIMEOUT_MS + 1, false),
        ] {
            let (mut owner, port, grant) = fixture(&c);
            let learn = owner
                .begin_learn(grant, target(), c.live_revision(), &clock(&c, 100, 4), 7)
                .unwrap();
            port.push(cc(DOMAIN, 101, 0, 74, 1));
            assert_eq!(
                owner
                    .pump(grant, &clock(&c, 110, 4), c.live_revision(), 7 + elapsed)
                    .unwrap()
                    .samples,
                [] as [ControllerCcSample; 0]
            );
            let result = owner.review(learn, &clock(&c, 110, 4), c.live_revision(), 7 + elapsed);
            assert_eq!(result.is_ok(), eligible);
            if eligible {
                owner
                    .cancel(learn, &clock(&c, 110, 4), c.live_revision(), 7 + elapsed)
                    .unwrap();
                assert_eq!(owner.status(), ControllerLearnStatus::Cancelled(learn));
                assert_eq!(
                    owner.confirmed(learn, &clock(&c, 110, 4)),
                    Err(ControllerInputFault::StaleLearn)
                );
                port.push_batch([cc(DOMAIN, 109, 0, 74, 2), cc(DOMAIN, 111, 0, 74, 3)]);
                let next = owner
                    .pump(
                        grant,
                        &clock(&c, 120, 4),
                        c.live_revision(),
                        7 + elapsed + 1,
                    )
                    .unwrap();
                assert_eq!(next.samples.len(), 1);
                assert_eq!(next.samples[0].value, 3);
            } else {
                assert_eq!(result, Err(ControllerInputFault::TimedOut));
                assert_eq!(
                    owner.status(),
                    ControllerLearnStatus::Blocked(learn, ControllerInputFault::TimedOut)
                );
            }
            assert_eq!(c.live_revision(), ProjectRevision(0));
        }
    }

    #[test]
    fn current_permission_is_not_a_name_or_saved_project_id() {
        let c = controller();
        let mut first_backend = MockBackend::new();
        let old = first_backend.add_port(info("same", DOMAIN));
        let mut owner = ControllerInputOwner::default();
        let choices = owner
            .enumerate("mock", &first_backend, c.baseline_identity())
            .unwrap();
        let grant = attach_at(&mut owner, &c, &choices[0], DOMAIN, 100).unwrap();
        let learn = owner
            .begin_learn(grant, target(), c.live_revision(), &clock(&c, 100, 4), 0)
            .unwrap();
        old.push(cc(DOMAIN, 101, 0, 74, 5));
        owner
            .pump(grant, &clock(&c, 110, 4), c.live_revision(), 1)
            .unwrap();
        let mut next_backend = MockBackend::new();
        let replacement = next_backend.add_port(info("same", OTHER));
        let next_choice = owner
            .enumerate("mock", &next_backend, c.baseline_identity())
            .unwrap();
        assert!(old.is_closed());
        assert_eq!(
            owner.status(),
            ControllerLearnStatus::Blocked(learn, ControllerInputFault::StaleGrant)
        );
        assert_eq!(
            attach_at(&mut owner, &c, &choices[0], DOMAIN, 110),
            Err(ControllerInputFault::StaleSelection)
        );
        assert_eq!(
            owner.pump(grant, &clock(&c, 110, 4), c.live_revision(), 2),
            Err(ControllerInputFault::StaleGrant)
        );
        let next = attach_at(&mut owner, &c, &next_choice[0], OTHER, 110).unwrap();
        assert_ne!(next, grant);
        let other = controller(); // same saved ID and revision, different loaded baseline
        assert_eq!(other.live().project_id, c.live().project_id);
        assert_eq!(other.live_revision(), c.live_revision());
        replacement.push(cc(OTHER, 111, 0, 74, 15));
        assert_eq!(
            owner.pump(next, &clock(&other, 120, 4), other.live_revision(), 3),
            Err(ControllerInputFault::StaleGrant)
        );
        assert!(replacement.is_closed());
        assert!(!owner.revoke(next));
    }

    #[test]
    fn ambiguity_and_untrusted_clock_never_open_a_subscription() {
        let c = controller();
        let mut backend = MockBackend::new();
        let a = backend.add_port(info("duplicate", DOMAIN));
        let b = backend.add_port(info("duplicate", OTHER));
        let mut owner = ControllerInputOwner::default();
        let choices = owner
            .enumerate("mock", &backend, c.baseline_identity())
            .unwrap();
        assert_eq!(
            attach_at(&mut owner, &c, &choices[0], DOMAIN, 100),
            Err(ControllerInputFault::AmbiguousSelection)
        );
        assert!(!a.is_open());
        assert!(!b.is_open());
        let mut backend = MockBackend::new();
        let port = backend.add_port(MidiInputInfo::new(
            "unstamped".into(),
            "only bytes".into(),
            MidiPortOrigin::Unknown,
            MidiPortCapabilities::midi1_unstamped(),
        ));
        let choices = owner
            .enumerate("mock", &backend, c.baseline_identity())
            .unwrap();
        assert_eq!(
            attach_at(&mut owner, &c, &choices[0], DOMAIN, 100),
            Err(ControllerInputFault::UntrustedClock)
        );
        assert!(!port.is_open());
    }

    #[test]
    fn dropped_or_noncanonical_or_wrong_epoch_batch_never_partly_learns() {
        let c = controller();
        for fault in [
            ControllerInputFault::LostEvents,
            ControllerInputFault::WrongFormat,
            ControllerInputFault::NonMonotonic,
            ControllerInputFault::FutureStamp,
            ControllerInputFault::UntrustedClock,
            ControllerInputFault::Backend(DeviceError::StreamInvalidated),
        ] {
            let (mut owner, port, grant) = fixture(&c);
            let learn = owner
                .begin_learn(grant, target(), c.live_revision(), &clock(&c, 100, 4), 0)
                .unwrap();
            port.push(cc(DOMAIN, 101, 0, 74, 5)); // valid item first, not a partial candidate
            match fault {
                ControllerInputFault::LostEvents => port.inject_dropped(1),
                ControllerInputFault::WrongFormat => {
                    let mut bad = cc(DOMAIN, 102, 0, 75, 6);
                    bad.event.kind = MidiKind::ControlChange {
                        controller: MidiController::new(75).unwrap(),
                        value: 6,
                    };
                    port.push(bad);
                }
                ControllerInputFault::NonMonotonic => port.push(cc(DOMAIN, 100, 0, 75, 6)),
                ControllerInputFault::FutureStamp => port.push(cc(DOMAIN, 1000, 0, 75, 6)),
                ControllerInputFault::UntrustedClock => port.push(cc(OTHER, 102, 0, 75, 6)),
                ControllerInputFault::Backend(error) => port.fail_next_read(error),
                _ => unreachable!(),
            }
            assert_eq!(
                owner.pump(grant, &clock(&c, 110, 4), c.live_revision(), 1),
                Err(fault.clone())
            );
            assert_eq!(owner.status(), ControllerLearnStatus::Blocked(learn, fault));
            assert!(!owner.active(grant));
            assert!(port.is_closed());
        }
        let (mut owner, port, grant) = fixture(&c);
        port.push(cc(DOMAIN, 101, 0, 74, 5));
        assert_eq!(
            owner.pump(grant, &clock(&c, 110, 5), c.live_revision(), 1),
            Err(ControllerInputFault::StaleGrant)
        );
        assert!(port.is_closed());
    }

    #[test]
    fn backlog_is_bounded_and_non_cc_messages_are_not_candidates() {
        let c = controller();
        let (mut owner, port, grant) = fixture(&c);
        port.push_batch((0..MAX_PREARM_READS * MAX_READ).map(|_| cc(DOMAIN, 99, 0, 74, 1)));
        assert_eq!(
            owner.begin_learn(grant, target(), c.live_revision(), &clock(&c, 100, 4), 0),
            Err(ControllerInputFault::Backlog)
        );
        assert_eq!(port.pending_len(), 0);
        let learn = owner
            .begin_learn(grant, target(), c.live_revision(), &clock(&c, 100, 4), 1)
            .unwrap();
        let mut note = cc(DOMAIN, 101, 0, 74, 2);
        note.event.kind = MidiKind::NoteOn {
            key: NoteKey::new(60).unwrap(),
            velocity: MidiValue::from_u7(10),
        };
        port.inject_unsupported(1);
        port.push_batch([note, cc(DOMAIN, 102, 0, 120, 2)]);
        let read = owner
            .pump(grant, &clock(&c, 110, 4), c.live_revision(), 2)
            .unwrap();
        assert_eq!(read.unsupported, 1);
        assert_eq!(read.drained, 2);
        assert_eq!(owner.status(), ControllerLearnStatus::Armed(learn));
        assert_eq!(read.samples, [] as [ControllerCcSample; 0]);
        port.push(cc(DOMAIN, 111, 0, 74, 3));
        owner
            .pump(grant, &clock(&c, 120, 4), c.live_revision(), 3)
            .unwrap();
        assert!(
            owner
                .review(learn, &clock(&c, 120, 4), c.live_revision(), 3)
                .is_ok()
        );
        assert!(owner.revoke(grant));
        assert!(port.is_closed());
    }

    #[test]
    fn project_revision_change_retires_candidate_but_not_an_unrelated_edit() {
        let mut c = controller();
        let (mut owner, port, grant) = fixture(&c);
        let learn = owner
            .begin_learn(grant, target(), c.live_revision(), &clock(&c, 100, 4), 0)
            .unwrap();
        port.push(cc(DOMAIN, 101, 0, 74, 1));
        owner
            .pump(grant, &clock(&c, 110, 4), c.live_revision(), 1)
            .unwrap();
        c.apply(Command {
            expected_revision: c.live_revision(),
            op: ProjectOp::SetProjectName {
                name: "edited".into(),
            },
        })
        .unwrap();
        let after = c.live().clone();
        assert_eq!(
            owner.review(learn, &clock(&c, 110, 4), c.live_revision(), 2),
            Err(ControllerInputFault::StaleLearn)
        );
        assert_eq!(c.live(), &after);
        assert!(owner.active(grant));
        assert_eq!(
            owner.confirmed(learn, &clock(&c, 110, 4)),
            Err(ControllerInputFault::StaleLearn)
        );
    }
    #[test]
    fn two_independent_current_grants_do_not_share_learn_delivery() {
        let c = controller();
        let mut backend = MockBackend::new();
        let a = backend.add_port(info("a", DOMAIN));
        let b = backend.add_port(info("b", OTHER));
        let mut owner = ControllerInputOwner::default();
        let choices = owner
            .enumerate("mock", &backend, c.baseline_identity())
            .unwrap();
        let ca = attach_at(&mut owner, &c, &choices[0], DOMAIN, 100).unwrap();
        let cb = attach_at(&mut owner, &c, &choices[1], OTHER, 100).unwrap();
        let learn = owner
            .begin_learn(ca, target(), c.live_revision(), &clock(&c, 100, 4), 10)
            .unwrap();
        b.push(cc(OTHER, 101, 0, 74, 12));
        let independent = owner
            .pump(cb, &clock(&c, 110, 4), c.live_revision(), 11)
            .unwrap();
        assert_eq!(independent.samples.len(), 1);
        assert_eq!(independent.samples[0].grant, cb);
        assert_eq!(owner.status(), ControllerLearnStatus::Armed(learn));
        a.push(cc(DOMAIN, 101, 0, 74, 87));
        assert_eq!(
            owner
                .pump(ca, &clock(&c, 110, 4), c.live_revision(), 11)
                .unwrap()
                .samples,
            [] as [ControllerCcSample; 0]
        );
        let review = owner
            .review(learn, &clock(&c, 110, 4), c.live_revision(), 11)
            .unwrap();
        assert_eq!(review.sample.value, 87);
        assert_eq!(review.sample.grant, ca);
        assert!(owner.revoke(cb));
        assert!(b.is_closed());
        assert!(a.is_open());
        assert_eq!(
            owner
                .review(learn, &clock(&c, 110, 4), c.live_revision(), 11)
                .unwrap(),
            review
        );
        assert_eq!(
            owner.review(learn, &clock(&c, 110, 4), c.live_revision(), 10),
            Err(ControllerInputFault::StaleLearn)
        );
        assert!(owner.active(ca));
    }

    #[test]
    fn a_non_midi1_group_is_not_silently_interpreted_as_a_controller() {
        let c = controller();
        let (mut owner, port, grant) = fixture(&c);
        let learn = owner
            .begin_learn(grant, target(), c.live_revision(), &clock(&c, 100, 4), 0)
            .unwrap();
        let mut bad = cc(DOMAIN, 101, 0, 74, 1);
        bad.event.group = MidiGroup::new(1).unwrap();
        port.push(bad);
        assert_eq!(
            owner.pump(grant, &clock(&c, 110, 4), c.live_revision(), 1),
            Err(ControllerInputFault::WrongFormat)
        );
        assert_eq!(
            owner.status(),
            ControllerLearnStatus::Blocked(learn, ControllerInputFault::WrongFormat)
        );
        assert!(port.is_closed());
    }
    #[test]
    fn unchanged_device_cursor_does_not_drain_or_claim_clock_progress() {
        let c = controller();
        let (mut owner, port, grant) = fixture(&c);
        let learn = owner
            .begin_learn(grant, target(), c.live_revision(), &clock(&c, 100, 4), 0)
            .unwrap();
        port.push(cc(DOMAIN, 101, 0, 74, 9));
        let idle = owner
            .pump(grant, &clock(&c, 100, 4), c.live_revision(), 1)
            .unwrap();
        assert!(!idle.read_performed);
        assert_eq!(idle.drained, 0);
        assert_eq!(port.pending_len(), 1);
        assert_eq!(owner.status(), ControllerLearnStatus::Armed(learn));
        let actual = owner
            .pump(grant, &clock(&c, 110, 4), c.live_revision(), 2)
            .unwrap();
        assert!(actual.read_performed);
        assert_eq!(actual.drained, 1);
        assert_eq!(actual.samples, [] as [ControllerCcSample; 0]);
        assert_eq!(
            owner
                .review(learn, &clock(&c, 110, 4), c.live_revision(), 2)
                .unwrap()
                .sample
                .value,
            9
        );
        let idle = owner
            .pump(
                grant,
                &clock(&c, 110, 4),
                c.live_revision(),
                LEARN_TIMEOUT_MS,
            )
            .unwrap();
        assert!(!idle.read_performed);
        assert_eq!(
            owner.status(),
            ControllerLearnStatus::Blocked(learn, ControllerInputFault::TimedOut)
        );
        assert_eq!(
            owner.review(
                learn,
                &clock(&c, 110, 4),
                c.live_revision(),
                LEARN_TIMEOUT_MS
            ),
            Err(ControllerInputFault::TimedOut)
        );
    }
}

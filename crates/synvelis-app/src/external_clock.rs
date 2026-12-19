//! Candidate-only MIDI 1.0 clock observation on the app/control thread.
//!
//! Input is a borrowed batch from one explicitly approved sync subscription
//! (or the same stamped batch from a replay). The musical input owner can
//! still route the original voice messages; this observer never opens a
//! device, routes notes, starts transport or writes project state.

use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_audio_core::midi_input::MidiReadStats;
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, MapRejection, MidiLive1, MidiSync1,
    TimeBase, TimedMidiLive1, TimestampProvenance, map_stamp_to_frame,
};
use synvelis_player::LiveMidiInputHandle;
use synvelis_project::controller::ProjectBaselineIdentity;
use synvelis_project::{Error as ProjectError, ProcessorId, ProjectId, ProjectRevision};

const PULSES_PER_BEAT: u8 = 24;
const WINDOW: usize = PULSES_PER_BEAT as usize;
/// Maximum ordered messages accepted by one non-RT observation.
pub const MAX_EXTERNAL_CLOCK_BATCH: usize = 256;
static NEXT_RUN: AtomicU64 = AtomicU64::new(1);

/// Why a formerly usable observation was discarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockGap {
    /// Batch did not come from the approved port.
    WrongPort,
    /// Backend reported missing events.
    BackendDrop,
    /// Caller exceeded the bounded per-pump batch size.
    OversizedBatch,
    /// Either clock now belongs to a different engine epoch.
    EpochChanged,
    /// Timestamp was non-monotonic, or a pulse repeated the same frame.
    NonMonotonic,
    /// No identified domain or the time was only estimated.
    UntrustedTimestamp,
    /// No usable relationship between the stamp and the calibrated anchor.
    Mapping(MapRejection),
    /// The source reported an event in the future of the observation.
    FutureTimestamp,
    /// An interval falls outside the inclusive +/-10% window.
    IntervalOutlier,
    /// At least three median pulse intervals elapsed without a pulse.
    Timeout,
    /// Continuity IDs were exhausted; never reuse one.
    RunExhausted,
}

/// The app-side observation, not a transport command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClockStatus {
    /// No port is approved.
    Unbound,
    /// Fewer than 24 successive intervals have been observed.
    Pending {
        /// Successive accepted intervals, excluding the first pulse.
        intervals: usize,
    },
    /// History was invalidated for the stated reason.
    Discontinuous(ClockGap),
    /// All 24 observed intervals are within the permitted window.
    Stable(ClockEstimate),
}

/// Exact median interval and evidence for a stable observation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockEstimate {
    /// The approved input's backend-scoped stable ID.
    pub port_id: Box<str>,
    /// Calibrated source clock used for the estimate.
    pub clock_domain: ClockDomainId,
    /// Engine clock epoch within which all pulses were measured.
    pub epoch: ClockEpochId,
    /// Last accepted pulse's calibrated engine frame.
    pub as_of_frame: u64,
    /// Engine sample frames per second.
    pub sample_rate: u32,
    /// The interval in sample frames, as an exact numerator over 2.
    pub interval_twice: u128,
    /// Phase of the last pulse. Unknown until a trusted Start was observed.
    pub phase_mod24: Option<u8>,
}

impl ClockEstimate {
    /// Convert only at the Project boundary: nearest milli-BPM, ties to even.
    #[must_use]
    pub fn bpm_milli(&self) -> Option<u32> {
        let denominator = u128::from(PULSES_PER_BEAT).checked_mul(self.interval_twice)?;
        let numerator = 120_000 * u128::from(self.sample_rate);
        let whole = numerator.checked_div(denominator)?;
        let remainder = numerator % denominator;
        let twice_remainder = remainder.checked_mul(2)?;
        let round_up = twice_remainder > denominator
            || (twice_remainder == denominator && !whole.is_multiple_of(2));
        let bpm = u32::try_from(whole + u128::from(round_up)).ok()?;
        (1..=999_999_999).contains(&bpm).then_some(bpm)
    }
}

/// An opaque review receipt. Receiving MIDI cannot mint or execute a Project edit.
#[derive(Debug, Clone)]
pub struct ExternalTempoCandidate {
    pub(crate) baseline: ProjectBaselineIdentity,
    pub(crate) run: u64,
    pub(crate) project: ProjectId,
    pub(crate) revision: ProjectRevision,
    pub(crate) target_tick: i64,
    pub(crate) bpm_milli: u32,
    pub(crate) estimate: ClockEstimate,
}

impl ExternalTempoCandidate {
    /// The explicitly requested project tick.
    #[must_use]
    pub const fn target_tick(&self) -> i64 {
        self.target_tick
    }
    /// Rounded candidate display value, not the current Project tempo.
    #[must_use]
    pub const fn bpm_milli(&self) -> u32 {
        self.bpm_milli
    }
    /// The complete measured estimate the user is being asked to approve.
    #[must_use]
    pub const fn estimate(&self) -> &ClockEstimate {
        &self.estimate
    }
}

/// Selection, review, or explicit confirmation was refused.
#[derive(Debug)]
pub enum ExternalClockError {
    /// An approved port, known domain, trustworthy anchor and nonzero rate are required.
    InvalidSelection,
    /// A complete estimate in valid Project tempo range is required.
    NotStable,
    /// Stream continuity, exact interval, or Project/revision no longer matches.
    StaleCandidate,
    /// Transport, recording, or automation write must stop before confirmation.
    SessionBusy,
    /// The normal Project writer rejected the change.
    Project(ProjectError),
}

struct RoutedClock {
    handle: LiveMidiInputHandle,
    baseline: ProjectBaselineIdentity,
}

#[derive(Default)]
pub(crate) struct ExternalClock {
    stream: Option<Stream>,
    routed: Option<RoutedClock>,
}

impl ExternalClock {
    pub(crate) fn select(
        &mut self,
        port_id: &str,
        anchor: ClockAnchor,
        rate: u32,
    ) -> Result<(), ExternalClockError> {
        self.clear();
        let frame_base =
            TimeBase::sample_rate(rate).map_err(|_| ExternalClockError::InvalidSelection)?;
        if port_id.trim().is_empty()
            || anchor.domain == ClockDomainId::UNKNOWN
            || anchor.calibration == TimestampProvenance::Estimated
        {
            return Err(ExternalClockError::InvalidSelection);
        }
        self.stream = Some(Stream {
            port_id: port_id.into(),
            anchor,
            rate,
            frame_base,
            now: None,
            retired: false,
            last_sync: None,
            last_pulse: None,
            intervals: [0; WINDOW],
            count: 0,
            interval_twice: None,
            next_phase: None,
            phase: None,
            run: None,
            gap: None,
        });
        Ok(())
    }

    pub(crate) fn clear(&mut self) {
        self.stream = None;
        self.routed = None;
    }

    pub(crate) fn routed_handle(&self) -> Option<LiveMidiInputHandle> {
        Some(self.routed.as_ref()?.handle)
    }

    pub(crate) fn observe(
        &mut self,
        port_id: &str,
        batch: &[TimedMidiLive1],
        stats: MidiReadStats,
        now: EngineFrame,
    ) -> ClockStatus {
        self.ingest(port_id, batch, stats, now);
        self.stream
            .as_ref()
            .map_or(ClockStatus::Unbound, Stream::status)
    }

    pub(crate) fn ingest(
        &mut self,
        port_id: &str,
        batch: &[TimedMidiLive1],
        stats: MidiReadStats,
        now: EngineFrame,
    ) {
        let Some(stream) = self.stream.as_mut() else {
            return;
        };
        if stream.advance_now(now) {
            if port_id != stream.port_id.as_ref() {
                stream.reset(ClockGap::WrongPort);
            } else if stats.dropped != 0 {
                stream.reset(ClockGap::BackendDrop);
            } else if batch.len() > MAX_EXTERNAL_CLOCK_BATCH {
                stream.reset(ClockGap::OversizedBatch);
            } else {
                for event in batch {
                    stream.observe_event(event, now);
                }
                stream.expire();
            }
        }
    }

    pub(crate) fn status(&mut self, now: EngineFrame) -> ClockStatus {
        let Some(stream) = self.stream.as_mut() else {
            return ClockStatus::Unbound;
        };
        if stream.advance_now(now) {
            stream.expire();
        }
        stream.status()
    }

    pub(crate) fn stable(&mut self, now: EngineFrame) -> Option<(u64, ClockEstimate)> {
        if let ClockStatus::Stable(estimate) = self.status(now) {
            Some((self.stream.as_ref()?.run?, estimate))
        } else {
            None
        }
    }
}

struct Stream {
    port_id: Box<str>,
    anchor: ClockAnchor,
    rate: u32,
    frame_base: TimeBase,
    now: Option<u64>,
    retired: bool,
    last_sync: Option<u64>,
    last_pulse: Option<u64>,
    intervals: [u64; WINDOW],
    count: usize,
    interval_twice: Option<u128>,
    next_phase: Option<u8>,
    phase: Option<u8>,
    run: Option<u64>,
    gap: Option<ClockGap>,
}

impl Stream {
    fn reset(&mut self, gap: ClockGap) {
        self.last_sync = None;
        self.last_pulse = None;
        self.count = 0;
        self.interval_twice = None;
        self.next_phase = None;
        self.phase = None;
        self.run = None;
        self.gap = Some(gap);
    }

    fn advance_now(&mut self, now: EngineFrame) -> bool {
        if self.retired || !self.anchor.frame.same_epoch(now) {
            self.retired = true;
            self.reset(ClockGap::EpochChanged);
            return false;
        }
        if self.now.is_some_and(|last| now.frame() < last) {
            self.reset(ClockGap::NonMonotonic);
            return false;
        }
        self.now = Some(now.frame());
        true
    }

    fn observe_event(&mut self, event: &TimedMidiLive1, now: EngineFrame) {
        let MidiLive1::Sync(sync) = event.event else {
            return;
        };
        if event.stamp.domain == ClockDomainId::UNKNOWN
            || event.stamp.provenance == TimestampProvenance::Estimated
        {
            self.reset(ClockGap::UntrustedTimestamp);
            return;
        }
        let mapped = match map_stamp_to_frame(&event.stamp, &self.anchor, self.frame_base, now) {
            Ok(mapped) => mapped,
            Err(error) => {
                self.reset(ClockGap::Mapping(error));
                return;
            }
        };
        let frame = mapped.frame.frame();
        if frame > now.frame() {
            self.reset(ClockGap::FutureTimestamp);
            return;
        }
        if self.last_sync.is_some_and(|last| frame < last) {
            self.reset(ClockGap::NonMonotonic);
            return;
        }
        self.last_sync = Some(frame);
        match sync {
            MidiSync1::Clock => self.pulse(frame),
            MidiSync1::Start => {
                self.next_phase = Some(0);
                self.phase = None;
            }
            MidiSync1::Stop | MidiSync1::Continue | MidiSync1::SongPosition(_) => {
                self.next_phase = None;
                self.phase = None;
            }
            _ => {}
        }
    }

    fn pulse(&mut self, frame: u64) {
        if let Some(last) = self.last_pulse {
            let Some(dt) = frame.checked_sub(last).filter(|dt| *dt > 0) else {
                self.reset(ClockGap::NonMonotonic);
                return;
            };
            if self
                .interval_twice
                .is_some_and(|median| !in_tolerance(dt, median))
                || !self.push_interval(dt)
            {
                self.reset(ClockGap::IntervalOutlier);
                self.seed(frame);
                return;
            }
            self.last_pulse = Some(frame);
        } else {
            self.seed(frame);
        }
        if self.run.is_some() {
            self.gap = None;
            self.phase = self.next_phase;
            self.next_phase = self.phase.map(|phase| (phase + 1) % PULSES_PER_BEAT);
        }
    }

    fn seed(&mut self, frame: u64) {
        self.run = NEXT_RUN
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .ok();
        if self.run.is_some() {
            self.last_sync = Some(frame);
            self.last_pulse = Some(frame);
        } else {
            self.reset(ClockGap::RunExhausted);
        }
    }

    fn push_interval(&mut self, dt: u64) -> bool {
        if self.count == WINDOW {
            self.intervals.rotate_left(1);
            self.intervals[WINDOW - 1] = dt;
        } else {
            self.intervals[self.count] = dt;
            self.count += 1;
        }
        if self.count < WINDOW {
            return true;
        }
        let mut sorted = self.intervals;
        sorted.sort_unstable();
        let median = u128::from(sorted[WINDOW / 2 - 1]) + u128::from(sorted[WINDOW / 2]);
        if !sorted.iter().all(|dt| in_tolerance(*dt, median)) {
            return false;
        }
        self.interval_twice = Some(median);
        true
    }

    fn expire(&mut self) {
        if let (Some(now), Some(last), Some(median)) =
            (self.now, self.last_pulse, self.interval_twice)
            && 2 * u128::from(now - last) >= 3 * median
        {
            self.reset(ClockGap::Timeout);
        }
    }

    fn status(&self) -> ClockStatus {
        if let Some(gap) = self.gap {
            return ClockStatus::Discontinuous(gap);
        }
        let (Some(interval_twice), Some(as_of_frame)) = (self.interval_twice, self.last_pulse)
        else {
            return ClockStatus::Pending {
                intervals: self.count,
            };
        };
        ClockStatus::Stable(ClockEstimate {
            port_id: self.port_id.clone(),
            clock_domain: self.anchor.domain,
            epoch: self.anchor.frame.epoch(),
            as_of_frame,
            sample_rate: self.rate,
            interval_twice,
            phase_mod24: self.phase,
        })
    }
}

fn in_tolerance(interval: u64, median_twice: u128) -> bool {
    10 * (2 * u128::from(interval)).abs_diff(median_twice) <= median_twice
}

impl crate::SynvelisApp {
    /// Approve observation from one backend-scoped port and calibrated engine epoch.
    /// Input acquisition remains with the caller, so this cannot open or dispatch MIDI.
    ///
    /// # Errors
    /// Invalid/missing clock authority, rate or port ID. An old selection is cleared.
    pub fn approve_external_clock(
        &mut self,
        port_id: &str,
        anchor: ClockAnchor,
        sample_rate: u32,
    ) -> Result<(), ExternalClockError> {
        self.external_clock.select(port_id, anchor, sample_rate)
    }

    /// Select the specific composed live-input subscription for external MIDI clock.
    /// Approval neither opens a device nor changes transport. A voice-only input
    /// cannot be approved, and changing or revoking the route invalidates receipts.
    ///
    /// # Errors
    /// The processor and port must identify one currently attached full-stream
    /// subscription with a trusted anchor in an observed engine epoch. An old
    /// selection is cleared even when this approval fails.
    pub fn approve_routed_external_clock(
        &mut self,
        processor: ProcessorId,
        port_id: &str,
    ) -> Result<(), ExternalClockError> {
        self.external_clock.clear();
        let engine = self
            .routing_engine
            .as_ref()
            .ok_or(ExternalClockError::InvalidSelection)?;
        let generation = engine
            .control_generation()
            .ok_or(ExternalClockError::InvalidSelection)?;
        let handle = self
            .live_midi_inputs
            .handle(generation, processor)
            .ok_or(ExternalClockError::InvalidSelection)?;
        let (routed_port, anchor) = self
            .live_midi_inputs
            .clock_port(processor)
            .ok_or(ExternalClockError::InvalidSelection)?;
        let (now, rate) = engine
            .observed_live_input_clock(handle)
            .ok_or(ExternalClockError::InvalidSelection)?;
        if routed_port != port_id || !anchor.frame.same_epoch(now) {
            return Err(ExternalClockError::InvalidSelection);
        }
        self.external_clock.select(routed_port, anchor, rate)?;
        self.external_clock.routed = Some(RoutedClock {
            handle,
            baseline: self.workspace.session().controller().baseline_identity(),
        });
        Ok(())
    }

    fn routed_external_clock_observation(&self) -> Option<(LiveMidiInputHandle, EngineFrame)> {
        let route = self.external_clock.routed.as_ref()?;
        let handle = route.handle;
        if !route
            .baseline
            .matches(self.workspace.session().controller())
            || self
                .live_midi_inputs
                .handle(handle.generation(), handle.processor())
                != Some(handle)
        {
            return None;
        }
        let (now, _) = self
            .routing_engine
            .as_ref()?
            .observed_live_input_clock(handle)?;
        Some((handle, now))
    }

    /// Current observed engine time of the explicitly approved App route. No
    /// timestamp is manufactured before the route has an observed callback.
    #[must_use]
    pub fn routed_external_clock_frame(&self) -> Option<EngineFrame> {
        self.routed_external_clock_observation().map(|(_, now)| now)
    }

    pub(crate) fn validate_routed_external_clock(
        &mut self,
    ) -> Option<(LiveMidiInputHandle, EngineFrame)> {
        let observed = self.routed_external_clock_observation();
        if observed.is_none() && self.external_clock.routed.is_some() {
            self.external_clock.clear();
        }
        observed
    }

    fn external_clock_now(&mut self, provided: EngineFrame) -> Option<EngineFrame> {
        if self.external_clock.routed.is_some() {
            self.validate_routed_external_clock().map(|(_, now)| now)
        } else {
            Some(provided)
        }
    }

    /// Revoke the clock selection and all outstanding tempo candidates.
    pub fn clear_external_clock(&mut self) {
        self.external_clock.clear();
    }

    /// Observe one bounded ordered control-thread read, without consuming voice
    /// events. The port ID, drop stats and epoch are from the same subscription.
    /// Read errors/disconnects must call [`Self::clear_external_clock`]; this
    /// method accepts only explicit successful reads from the trusted host.
    /// Supply a fresh engine-frame observation, never a UI-provided timestamp.
    /// When an App route is approved, only its owned read is accepted; this
    /// entrypoint will report the current status without ingesting the batch.
    pub fn observe_external_clock(
        &mut self,
        port_id: &str,
        batch: &[TimedMidiLive1],
        stats: MidiReadStats,
        now: EngineFrame,
    ) -> ClockStatus {
        if self.external_clock.routed.is_some() {
            self.external_clock_status(now)
        } else {
            self.external_clock.observe(port_id, batch, stats, now)
        }
    }

    /// Observe time passing with no new input, including while transport is stopped.
    /// An approved App route uses its actual observed engine time instead of the
    /// caller-supplied manual/replay timestamp.
    pub fn external_clock_status(&mut self, now: EngineFrame) -> ClockStatus {
        let Some(now) = self.external_clock_now(now) else {
            return ClockStatus::Unbound;
        };
        self.external_clock.status(now)
    }

    /// Preview a candidate at an explicitly selected musical tick. Does not
    /// change the live project, transport, or recording state.
    ///
    /// # Errors
    /// The clock has no current stable estimate within the Project tempo range.
    pub fn preview_external_tempo(
        &mut self,
        target_tick: i64,
        now: EngineFrame,
    ) -> Result<ExternalTempoCandidate, ExternalClockError> {
        let now = self
            .external_clock_now(now)
            .ok_or(ExternalClockError::NotStable)?;
        let (run, estimate) = self
            .external_clock
            .stable(now)
            .ok_or(ExternalClockError::NotStable)?;
        let bpm_milli = estimate.bpm_milli().ok_or(ExternalClockError::NotStable)?;
        let session = self.workspace.session();
        Ok(ExternalTempoCandidate {
            baseline: session.controller().baseline_identity(),
            run,
            project: session.project().project_id,
            revision: session.revision(),
            target_tick,
            bpm_milli,
            estimate,
        })
    }

    /// Explicitly adopt a reviewed candidate through the ordinary project writer.
    /// A newer identical stable observation is allowed within the same live
    /// stream. Stale/busy/rejected edits do not mutate Project or transport.
    /// An already equal tempo at that tick needs no history entry.
    ///
    /// # Errors
    /// Stale or changed estimate, project/revision mismatch, a busy session,
    /// or a normal project validation error.
    pub fn confirm_external_tempo(
        &mut self,
        candidate: &ExternalTempoCandidate,
        now: EngineFrame,
    ) -> Result<ProjectRevision, ExternalClockError> {
        let now = self
            .external_clock_now(now)
            .ok_or(ExternalClockError::StaleCandidate)?;
        let (run, estimate) = self
            .external_clock
            .stable(now)
            .ok_or(ExternalClockError::StaleCandidate)?;
        let session = self.workspace.session();
        if !candidate.baseline.matches(session.controller())
            || run != candidate.run
            || estimate.interval_twice != candidate.estimate.interval_twice
            || session.project().project_id != candidate.project
            || session.revision() != candidate.revision
            || candidate.revision.0 == u64::MAX
        {
            return Err(ExternalClockError::StaleCandidate);
        }
        if self.recorder.active() {
            return Err(ExternalClockError::SessionBusy);
        }
        crate::app::project_mutation_gate(session, "adopting external MIDI tempo")
            .map_err(|_| ExternalClockError::SessionBusy)?;
        if session
            .project()
            .tempo_map
            .tempo_events
            .iter()
            .any(|event| {
                event.tick == candidate.target_tick && event.bpm_milli == candidate.bpm_milli
            })
        {
            return Ok(candidate.revision);
        }
        self.workspace
            .session_mut()
            .apply(
                synvelis_project::tempo::SetTempoAtTick {
                    tick: candidate.target_tick,
                    bpm_milli: candidate.bpm_milli,
                },
                candidate.revision,
            )
            .map_err(ExternalClockError::Project)
    }
}

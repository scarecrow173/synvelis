//! Non-RT, one-pass staging of values already read from a MIDI subscription.
//! A completed stage is not a registered Take and does not modify a Project.

use crate::{BoundedVec, CapturePiece, GateSchedule, GateScheduler, GateSpec, gate::evaluate_gate};
use ruviform_audio_core::midi_input::{MidiReadStats, TimedMidiInput};
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, EngineFrame, MapRejection, MappedStamp, MidiGroup, MidiKind,
    TimeBase, map_stamp_to_frame,
};
use synvelis_project::{LaneId, MusicalTick, Project, SessionFrame, SessionRange, TickTimeMapping};

/// Maximum in-gate events in the first bounded, single-pass staging format.
pub const MAX_STAGED_EVENTS: usize = synvelis_project::recorded_midi::MAX_RECORDED_MIDI_EVENTS;

/// User-selected bounds: session zero is at the transport start, not at punch-in.
#[derive(Clone, Copy, Debug)]
pub struct MidiPunch {
    /// Single destination lane.
    pub lane: LaneId,
    /// Project tick corresponding to `engine_origin`.
    pub transport_start: MusicalTick,
    /// Inclusive punch-in.
    pub punch_in: MusicalTick,
    /// Exclusive punch-out.
    pub punch_out: MusicalTick,
    /// Engine stamp corresponding to session frame zero.
    pub engine_origin: EngineFrame,
    /// Maximum retained in-gate events.
    pub capacity: usize,
}

/// Explicitly rejected start or incomplete stage. No partial event list is returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiStageError {
    /// Missing lane, invalid bounds, rate or capacity.
    InvalidPlan,
    /// There is no active stage.
    NotStarted,
    /// A stage already owns the subscription.
    Busy,
    /// Subscription or project owner/revision is no longer current.
    Stale,
    /// The backend read failed.
    ReadFailed,
    /// The backend reported lost input events.
    Dropped,
    /// Unrepresentable traffic or backend-reported unsupported input.
    Unsupported,
    /// The RF clock mapping rejected a stamp.
    Clock(MapRejection),
    /// Mapped input went backwards.
    Reversed,
    /// The bounded in-gate event buffer filled.
    Capacity,
    /// Ordinal or frame arithmetic failed.
    Overflow,
}

/// Unmodified input value plus its separate placement in this capture session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagedMidiEvent {
    /// Arrival order among all reads for this stage (including out-of-gate events).
    pub ordinal: u64,
    /// Original stamp and canonical RF event, not reconstructed OS wire bytes.
    pub original: TimedMidiInput,
    /// RF mapping, including epoch and effective provenance.
    pub mapped: MappedStamp,
    /// Frame relative to transport start.
    pub session: SessionFrame,
}

/// Observed values only, not a persisted or finalized Take.
#[derive(Debug)]
pub struct StagedMidiInput {
    /// Frozen lane, time selection, and session-frame origin.
    pub punch: MidiPunch,
    /// The original mapping snapshot used to project input stamps.
    pub anchor: ClockAnchor,
    /// Attached engine timebase when the stage started.
    pub frame_base: TimeBase,
    /// Frozen half-open punch interval in relative session frames.
    pub gate: SessionRange,
    /// Bounded in-gate events in original read order.
    pub events: Vec<StagedMidiEvent>,
    /// Number of otherwise valid events outside the half-open gate.
    pub outside_gate: u64,
}

/// Frozen single-pass recording gate; never used by the audio callback.
pub struct MidiInputStage {
    punch: MidiPunch,
    anchor: ClockAnchor,
    frame_base: TimeBase,
    gate: SessionRange,
    schedule: GateSchedule,
    pieces: BoundedVec<CapturePiece>,
    events: Vec<StagedMidiEvent>,
    seen: u64,
    outside: u64,
    last: Option<EngineFrame>,
    failure: Option<MidiStageError>,
}

impl MidiInputStage {
    /// Compile a finite punch gate using the existing recording scheduler, for the
    /// current project tempo, registered processor anchor and actual engine rate.
    /// # Errors
    /// Returns a typed error for a missing lane, invalid gate, clock or budget.
    pub fn start(
        project: &Project,
        punch: MidiPunch,
        anchor: ClockAnchor,
        frame_base: TimeBase,
    ) -> Result<Self, MidiStageError> {
        if !project.lanes.contains_key(&punch.lane)
            || punch.capacity == 0
            || punch.capacity > MAX_STAGED_EVENTS
            || punch.transport_start > punch.punch_in
            || punch.punch_in >= punch.punch_out
            || frame_base.numerator() != 1
        {
            return Err(MidiStageError::InvalidPlan);
        }
        punch
            .punch_out
            .value()
            .checked_sub(punch.punch_in.value())
            .ok_or(MidiStageError::Overflow)?;
        if anchor.domain == ClockDomainId::UNKNOWN {
            return Err(MidiStageError::Clock(MapRejection::UnmappedDomain));
        }
        if !punch.engine_origin.same_epoch(anchor.frame) {
            return Err(MidiStageError::Clock(MapRejection::EpochMismatch));
        }
        let mapping =
            TickTimeMapping::new(&project.tempo_map).map_err(|_| MidiStageError::InvalidPlan)?;
        let rate = frame_base.denominator();
        let to_frame = |tick| {
            mapping
                .tick_to_media(tick, 1, rate)
                .map(|t| t.value())
                .map_err(|_| MidiStageError::InvalidPlan)
        };
        let start = to_frame(punch.transport_start)?;
        let stop = to_frame(punch.punch_out)?;
        let open = to_frame(punch.punch_in)?;
        if open >= stop {
            return Err(MidiStageError::InvalidPlan);
        }
        let end = SessionFrame::new(stop.checked_sub(start).ok_or(MidiStageError::Overflow)?)
            .map_err(|_| MidiStageError::InvalidPlan)?;
        let gate_start =
            SessionFrame::new(open.checked_sub(start).ok_or(MidiStageError::Overflow)?)
                .map_err(|_| MidiStageError::InvalidPlan)?;
        let gate =
            SessionRange::try_new(gate_start, end).map_err(|_| MidiStageError::InvalidPlan)?;
        let ticks: Vec<_> = project
            .tempo_map
            .tempo_events
            .iter()
            .map(|e| e.tick)
            .collect();
        let scheduler = GateScheduler::new(
            &mapping,
            rate,
            punch.punch_out,
            GateSpec::Punch {
                punch_in: punch.punch_in,
                punch_out: punch.punch_out,
            },
            start,
            end,
            &ticks,
        )
        .map_err(|_| MidiStageError::InvalidPlan)?;
        let mut schedule =
            GateSchedule::new(ticks.len().checked_add(1).ok_or(MidiStageError::Overflow)?);
        scheduler
            .extend(&mut schedule, end)
            .map_err(|_| MidiStageError::InvalidPlan)?;
        if schedule.scheduled_until() != end {
            return Err(MidiStageError::InvalidPlan);
        }
        Ok(Self {
            punch,
            anchor,
            frame_base,
            gate,
            schedule,
            pieces: BoundedVec::with_capacity(1),
            events: Vec::with_capacity(punch.capacity),
            seen: 0,
            outside: 0,
            last: None,
            failure: None,
        })
    }

    /// Mark incomplete, preserving the first observed failure.
    pub fn fail(&mut self, reason: MidiStageError) {
        self.failure.get_or_insert(reason);
    }

    /// Observe only the suffix appended by this non-RT backend read. Does not
    /// consume/reorder events from the monitoring/processor delivery path.
    pub fn observe(&mut self, values: &[TimedMidiInput], stats: MidiReadStats) {
        if self.failure.is_some() {
            return;
        }
        if stats.dropped != 0 {
            self.fail(MidiStageError::Dropped);
            return;
        }
        if stats.unsupported != 0 {
            self.fail(MidiStageError::Unsupported);
            return;
        }
        for value in values {
            if let Err(reason) = self.push(*value) {
                self.fail(reason);
                break;
            }
        }
    }

    fn push(&mut self, original: TimedMidiInput) -> Result<(), MidiStageError> {
        let ordinal = self.seen;
        self.seen = self.seen.checked_add(1).ok_or(MidiStageError::Overflow)?;
        if original.event.group != MidiGroup::ZERO
            || !matches!(
                original.event.kind,
                MidiKind::NoteOn { .. }
                    | MidiKind::NoteOff { .. }
                    | MidiKind::ControlChange { .. }
                    | MidiKind::PitchBend { .. }
            )
        {
            return Err(MidiStageError::Unsupported);
        }
        let mapped = map_stamp_to_frame(
            &original.stamp,
            &self.anchor,
            self.frame_base,
            self.punch.engine_origin,
        )
        .map_err(MidiStageError::Clock)?;
        if self
            .last
            .is_some_and(|last| last.frame() > mapped.frame.frame())
        {
            return Err(MidiStageError::Reversed);
        }
        self.last = Some(mapped.frame);
        if let Some(relative) = mapped
            .frame
            .frame()
            .checked_sub(self.punch.engine_origin.frame())
        {
            let relative = i64::try_from(relative).map_err(|_| MidiStageError::Overflow)?;
            if relative < self.gate.end().value() {
                let frame = SessionFrame::new(relative).map_err(|_| MidiStageError::Overflow)?;
                let next =
                    SessionFrame::new(relative.checked_add(1).ok_or(MidiStageError::Overflow)?)
                        .map_err(|_| MidiStageError::Overflow)?;
                let range =
                    SessionRange::try_new(frame, next).map_err(|_| MidiStageError::Overflow)?;
                self.pieces.clear();
                evaluate_gate(&mut self.schedule, range, &mut self.pieces)
                    .map_err(|_| MidiStageError::InvalidPlan)?;
                if !self.pieces.is_empty() {
                    if self.events.len() == self.punch.capacity {
                        return Err(MidiStageError::Capacity);
                    }
                    self.events.push(StagedMidiEvent {
                        ordinal,
                        original,
                        mapped,
                        session: frame,
                    });
                    return Ok(());
                }
            }
        }
        self.outside = self
            .outside
            .checked_add(1)
            .ok_or(MidiStageError::Overflow)?;
        Ok(())
    }

    /// Stop observing. An empty stage retains its gate-out count; it is not a Take.
    /// # Errors
    /// Returns the first incomplete reason, never the partial input.
    pub fn stop(self) -> Result<StagedMidiInput, MidiStageError> {
        if let Some(reason) = self.failure {
            return Err(reason);
        }
        Ok(StagedMidiInput {
            punch: self.punch,
            anchor: self.anchor,
            frame_base: self.frame_base,
            gate: self.gate,
            events: self.events,
            outside_gate: self.outside,
        })
    }
}

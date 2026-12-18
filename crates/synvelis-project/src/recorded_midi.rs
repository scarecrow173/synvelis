//! Persisted live MIDI capture without a synthetic PCM source.

use std::collections::BTreeSet;

use ruviform_media_core::{
    ClockAnchor, ClockDomainId, ClockEpochId as EngineEpoch, EngineFrame, InputStamp, MappedStamp,
    MidiChannel, MidiController, MidiEvent, MidiGroup, MidiKind, NoteKey, TimeBase,
    TimestampProvenance, map_stamp_to_frame,
};
use serde::{Deserialize, Serialize, de};

use crate::{
    CaptureStream, CaptureStreamId, ClockEpoch, ClockEpochId, Error, IdGenerator, LaneId,
    ProcessorId, Project, ProjectId, ProjectRevision, RecordingPass, RecordingPassId,
    RecordingSession, RecordingSessionId, SessionFrame, SessionRange, SessionState, TakeId,
    WELL_KNOWN_BASE, controller::Operation, is_issuable_raw,
};

/// Maximum captured MIDI messages retained in a single v1 Take.
pub const MAX_RECORDED_MIDI_EVENTS: usize = 65_536;

/// Exact native timebase, not rounded to project ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiCaptureBase {
    /// Numerator in seconds per source tick.
    pub numerator: u32,
    /// Denominator in seconds per source tick.
    pub denominator: u32,
}

impl From<TimeBase> for MidiCaptureBase {
    fn from(base: TimeBase) -> Self {
        Self {
            numerator: base.numerator(),
            denominator: base.denominator(),
        }
    }
}

impl MidiCaptureBase {
    fn decode(self) -> Result<TimeBase, Error> {
        let base = TimeBase::new(self.numerator, self.denominator)
            .map_err(|_| invalid("invalid timebase"))?;
        if Self::from(base) != self {
            return Err(invalid("noncanonical timebase"));
        }
        Ok(base)
    }
}

/// Frozen source clock and RF transport placement for the whole Take.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiCaptureClock {
    /// Declared native clock domain ID.
    pub domain: u64,
    /// Unmodified native timebase.
    pub native_base: MidiCaptureBase,
    /// Native timestamp at calibration.
    pub anchor_ticks: u64,
    /// Engine sample position at calibration.
    pub anchor_frame: u64,
    /// Calibration provenance.
    pub calibration: MidiCaptureProvenance,
    /// RF engine clock epoch, not the project's stable clock-epoch ID.
    pub engine_epoch: u64,
    /// Engine frame corresponding to session frame zero.
    pub engine_origin: u64,
    /// Engine sample timebase.
    pub frame_base: MidiCaptureBase,
}

impl MidiCaptureClock {
    /// Retain the values used by the RF stamping port.
    ///
    /// # Errors
    /// Rejects mismatched epochs or unknown timestamp provenance.
    pub fn from_rf(
        anchor: ClockAnchor,
        origin: EngineFrame,
        frame_base: TimeBase,
    ) -> Result<Self, Error> {
        if !anchor.frame.same_epoch(origin) {
            return Err(invalid("mismatched engine epoch"));
        }
        Ok(Self {
            domain: anchor.domain.get(),
            native_base: anchor.stamp_base.into(),
            anchor_ticks: anchor.stamp_ticks,
            anchor_frame: anchor.frame.frame(),
            calibration: anchor.calibration.try_into()?,
            engine_epoch: origin.epoch().get(),
            engine_origin: origin.frame(),
            frame_base: frame_base.into(),
        })
    }

    fn decode(self) -> Result<(ClockAnchor, TimeBase, EngineFrame), Error> {
        if self.domain == ClockDomainId::UNKNOWN.get() || self.frame_base.numerator != 1 {
            return Err(invalid("unknown domain or non-sample engine base"));
        }
        let epoch = EngineEpoch::new(self.engine_epoch);
        Ok((
            ClockAnchor {
                domain: ClockDomainId::new(self.domain),
                stamp_base: self.native_base.decode()?,
                stamp_ticks: self.anchor_ticks,
                frame: EngineFrame::new(epoch, self.anchor_frame),
                calibration: self.calibration.into(),
            },
            self.frame_base.decode()?,
            EngineFrame::new(epoch, self.engine_origin),
        ))
    }
}

/// RF timestamp provenance persisted redundantly for audits and verification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MidiCaptureProvenance {
    /// Reported directly by the device, or directly calibrated.
    Carried,
    /// Derived from declared rates or other information.
    Derived,
    /// Estimated rather than measured.
    Estimated,
}

impl TryFrom<TimestampProvenance> for MidiCaptureProvenance {
    type Error = Error;

    fn try_from(value: TimestampProvenance) -> Result<Self, Error> {
        match value {
            TimestampProvenance::Carried => Ok(Self::Carried),
            TimestampProvenance::Derived => Ok(Self::Derived),
            TimestampProvenance::Estimated => Ok(Self::Estimated),
            _ => Err(invalid("unsupported timestamp provenance")),
        }
    }
}

impl From<MidiCaptureProvenance> for TimestampProvenance {
    fn from(value: MidiCaptureProvenance) -> Self {
        match value {
            MidiCaptureProvenance::Carried => Self::Carried,
            MidiCaptureProvenance::Derived => Self::Derived,
            MidiCaptureProvenance::Estimated => Self::Estimated,
        }
    }
}

/// MIDI1 channel message as delivered (canonical RF value widths).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum MidiCaptureMessage {
    /// Key attack; zero velocity is retained rather than rewritten.
    NoteOn {
        /// MIDI key.
        key: u8,
        /// Canonical velocity.
        velocity: u32,
    },
    /// Key release.
    NoteOff {
        /// MIDI key.
        key: u8,
        /// Canonical release velocity.
        velocity: u32,
    },
    /// MIDI control change, including CC64.
    ControlChange {
        /// Controller number.
        controller: u8,
        /// Canonical controller value.
        value: u32,
    },
    /// Channel pitch bend, centered at zero.
    PitchBend {
        /// Canonical signed bend.
        value: i32,
    },
}

impl MidiCaptureMessage {
    fn from_rf(event: MidiEvent) -> Result<Self, Error> {
        if event.group != MidiGroup::ZERO {
            return Err(invalid("nonzero MIDI group"));
        }
        match event.kind {
            MidiKind::NoteOn { key, velocity } => Ok(Self::NoteOn {
                key: key.get(),
                velocity,
            }),
            MidiKind::NoteOff { key, velocity } => Ok(Self::NoteOff {
                key: key.get(),
                velocity,
            }),
            MidiKind::ControlChange { controller, value } => Ok(Self::ControlChange {
                controller: controller.get(),
                value,
            }),
            MidiKind::PitchBend { value } => Ok(Self::PitchBend { value }),
            _ => Err(invalid("unsupported MIDI message")),
        }
    }

    fn decode(self) -> Result<MidiKind, Error> {
        let checked_key = |key| NoteKey::new(key).map_err(|_| invalid("invalid MIDI key"));
        Ok(match self {
            Self::NoteOn { key, velocity } => MidiKind::NoteOn {
                key: checked_key(key)?,
                velocity,
            },
            Self::NoteOff { key, velocity } => MidiKind::NoteOff {
                key: checked_key(key)?,
                velocity,
            },
            Self::ControlChange { controller, value } => MidiKind::ControlChange {
                controller: MidiController::new(controller)
                    .map_err(|_| invalid("invalid MIDI controller"))?,
                value,
            },
            Self::PitchBend { value } => MidiKind::PitchBend { value },
        })
    }
}

/// The unmodified native event and independent placement in the punch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedMidiEvent {
    /// Arrival order, including gaps for outside-gate events.
    pub ordinal: u64,
    /// Original native ticks.
    pub ticks: u64,
    /// Original native tick base.
    pub base: MidiCaptureBase,
    /// Original native clock domain.
    pub domain: u64,
    /// Original stamp provenance.
    pub provenance: MidiCaptureProvenance,
    /// Original MIDI1 channel.
    pub channel: u8,
    /// Original MIDI1 payload.
    pub message: MidiCaptureMessage,
    /// Independently projected session frame.
    pub frame: SessionFrame,
    /// Provenance after applying clock calibration.
    pub mapped_provenance: MidiCaptureProvenance,
}

impl RecordedMidiEvent {
    /// Convert from values actually observed at the input subscription.
    ///
    /// # Errors
    /// Returns a validation error for an unsupported protocol/group/message.
    pub fn from_rf(
        ordinal: u64,
        source: InputStamp,
        event: MidiEvent,
        mapped: MappedStamp,
        frame: SessionFrame,
    ) -> Result<Self, Error> {
        Ok(Self {
            ordinal,
            ticks: source.ticks,
            base: source.base.into(),
            domain: source.domain.get(),
            provenance: source.provenance.try_into()?,
            channel: event.channel.get(),
            message: MidiCaptureMessage::from_rf(event)?,
            frame,
            mapped_provenance: mapped.provenance.try_into()?,
        })
    }

    /// Original SDK values, without PPQN resampling or velocity folding.
    ///
    /// # Errors
    /// Returns a validation error for malformed persisted values.
    pub fn original(self) -> Result<(InputStamp, MidiEvent), Error> {
        Ok((
            InputStamp {
                ticks: self.ticks,
                base: self.base.decode()?,
                domain: ClockDomainId::new(self.domain),
                provenance: self.provenance.into(),
            },
            MidiEvent {
                group: MidiGroup::ZERO,
                channel: MidiChannel::new(self.channel).map_err(|_| invalid("invalid channel"))?,
                kind: self.message.decode()?,
            },
        ))
    }
}

/// Finite, single-punch v1 payload; the intake is one actual App subscription.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedMidiCapture {
    /// Processor whose subscription supplied the events (historical identity).
    pub processor: ProcessorId,
    /// Subscription routing generation at arm.
    pub routing_generation: u64,
    /// Original arm revision; distinguishes new captures after Undo reseeds IDs.
    pub armed_revision: ProjectRevision,
    /// Destination lane.
    pub lane_id: LaneId,
    /// Frozen clocks.
    pub clock: MidiCaptureClock,
    /// Valid recording interval in session frames, inclusive/exclusive.
    pub gate: SessionRange,
    /// Number of well-formed events excluded by the gate.
    pub outside_gate: u64,
    /// Original input order within the gate.
    #[serde(deserialize_with = "bounded_events")]
    pub events: Vec<RecordedMidiEvent>,
}

impl RecordedMidiCapture {
    /// The same validation oracle runs before commit and after reload.
    ///
    /// # Errors
    /// Rejects invalid gate, clocks, event placement/order, or count.
    pub fn validate(&self) -> Result<(), Error> {
        if self.events.is_empty() || self.events.len() > MAX_RECORDED_MIDI_EVENTS {
            return Err(invalid("empty or oversized Take"));
        }
        if self.gate.start().value() < 0 || self.gate.start() >= self.gate.end() {
            return Err(invalid("invalid punch bounds"));
        }
        let (anchor, frame_base, origin) = self.clock.decode()?;
        let seen = u64::try_from(self.events.len())
            .ok()
            .and_then(|len| len.checked_add(self.outside_gate))
            .ok_or_else(|| invalid("event count overflow"))?;
        let mut previous: Option<RecordedMidiEvent> = None;
        for event in &self.events {
            if event.ordinal >= seen
                || previous.is_some_and(|p| p.ordinal >= event.ordinal || p.frame > event.frame)
                || event.frame < self.gate.start()
                || event.frame >= self.gate.end()
            {
                return Err(invalid("event order or punch membership"));
            }
            let (original, _) = event.original()?;
            let mapped = map_stamp_to_frame(&original, &anchor, frame_base, origin)
                .map_err(|_| invalid("clock mapping rejected native stamp"))?;
            let relative = mapped
                .frame
                .frame()
                .checked_sub(origin.frame())
                .and_then(|v| i64::try_from(v).ok());
            if relative != Some(event.frame.value())
                || MidiCaptureProvenance::try_from(mapped.provenance)? != event.mapped_provenance
            {
                return Err(invalid("derived placement diverges from native stamp"));
            }
            previous = Some(*event);
        }
        Ok(())
    }
}

fn bounded_events<'de, D: de::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<RecordedMidiEvent>, D::Error> {
    struct Bounded;
    impl<'de> de::Visitor<'de> for Bounded {
        type Value = Vec<RecordedMidiEvent>;

        fn expecting(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(fmt, "at most {MAX_RECORDED_MIDI_EVENTS} captured events")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(
            self,
            mut sequence: A,
        ) -> Result<Self::Value, A::Error> {
            let mut out = Vec::with_capacity(
                sequence
                    .size_hint()
                    .unwrap_or_default()
                    .min(MAX_RECORDED_MIDI_EVENTS),
            );
            while let Some(event) = sequence.next_element()? {
                if out.len() == MAX_RECORDED_MIDI_EVENTS {
                    return Err(de::Error::custom("oversized MIDI Take"));
                }
                out.push(event);
            }
            Ok(out)
        }
    }
    deserializer.deserialize_seq(Bounded)
}

/// Stable identities that are returned identically on commit or replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedMidiReceipt {
    /// Registered Take ID, in the same allocation space as PCM Takes.
    pub take_id: TakeId,
    /// Stable request and session ID.
    pub session_id: RecordingSessionId,
    /// First and only pass.
    pub pass_id: RecordingPassId,
    /// Stream connected to the destination lane.
    pub stream_id: CaptureStreamId,
    /// Persistent project clock identity.
    pub clock_id: ClockEpochId,
    /// Destination lane.
    pub lane_id: LaneId,
}

/// A verified MIDI Take owns a native observation instead of PCM segments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedMidiTake {
    /// Stable identities and request receipt.
    pub receipt: RecordedMidiReceipt,
    /// Canonical observation; no raw OS wire bytes are claimed.
    pub capture_v1: RecordedMidiCapture,
}

impl Project {
    /// Read a receipt by session/request identity without comparing revisions.
    #[must_use]
    pub fn recorded_midi_by_session(&self, id: RecordingSessionId) -> Option<&RecordedMidiTake> {
        self.recording
            .midi_takes
            .values()
            .find(|take| take.receipt.session_id == id)
    }

    pub(crate) fn validate_recorded_midi(&self) -> Result<(), Error> {
        let mut sessions = BTreeSet::new();
        for (id, take) in &self.recording.midi_takes {
            let receipt = take.receipt;
            if *id != receipt.take_id
                || !is_issuable_raw(id.raw())
                || self.recording.takes.contains_key(id)
                || !sessions.insert(receipt.session_id)
                || self
                    .recording
                    .applied_commits
                    .contains_key(&receipt.session_id)
                || self
                    .recording
                    .takes
                    .values()
                    .any(|audio| audio.session_id == receipt.session_id)
            {
                return Err(invalid("mixed or duplicate recording identity"));
            }
            validate_owner(self, take)?;
            take.capture_v1.validate()?;
        }
        Ok(())
    }
}

fn validate_owner(project: &Project, take: &RecordedMidiTake) -> Result<(), Error> {
    let receipt = take.receipt;
    let registry = &project.recording;
    if receipt.lane_id != take.capture_v1.lane_id
        || !project.lanes.contains_key(&receipt.lane_id)
        || project
            .clock_epochs
            .get(&receipt.clock_id)
            .is_none_or(|clock| clock.id != receipt.clock_id)
        || !registry
            .sessions
            .get(&receipt.session_id)
            .is_some_and(|session| {
                session.id == receipt.session_id && session.state == SessionState::Finalized
            })
        || !registry.passes.get(&receipt.pass_id).is_some_and(|pass| {
            pass.id == receipt.pass_id && pass.session_id == receipt.session_id && pass.index == 0
        })
        || !registry
            .streams
            .get(&receipt.stream_id)
            .is_some_and(|stream| {
                stream.id == receipt.stream_id
                    && stream.session_id == receipt.session_id
                    && stream.lane_id == receipt.lane_id
                    && stream.clock_epoch_id == receipt.clock_id
            })
        || registry
            .passes
            .values()
            .filter(|p| p.session_id == receipt.session_id)
            .count()
            != 1
        || registry
            .streams
            .values()
            .filter(|s| s.session_id == receipt.session_id)
            .count()
            != 1
        || registry
            .segments
            .values()
            .any(|s| s.stream_id == receipt.stream_id)
    {
        return Err(invalid("inconsistent session/pass/stream/lane/clock owner"));
    }
    Ok(())
}

/// One finalized session, pass, stream, and Take through the existing writer.
pub struct RegisterMidiTake {
    /// Logical project expected by the caller.
    pub project_id: ProjectId,
    /// Request identity reserved on the originating controller at seal.
    pub session_id: RecordingSessionId,
    /// Checked in-gate events from one completed stage.
    pub capture: RecordedMidiCapture,
}

impl Operation for RegisterMidiTake {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        if self.project_id != project.project_id
            || !project.lanes.contains_key(&self.capture.lane_id)
        {
            return Err(invalid("foreign project or lane"));
        }
        if !is_issuable_raw(self.session_id.raw())
            || project.recording.sessions.contains_key(&self.session_id)
            || project
                .max_issuable_id_raw()
                .is_some_and(|max| max >= self.session_id.raw())
        {
            return Err(invalid("session identity is not fresh"));
        }
        self.capture.validate()
    }

    fn apply(&self, project: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error> {
        // The seal reserves only the request ID. Allocate all other IDs once,
        // inside this operation, using the same allocator as PCM and all edits.
        let required = ids
            .peek()
            .checked_add(4)
            .ok_or_else(|| invalid("ID space exhausted"))?;
        if required >= WELL_KNOWN_BASE || self.session_id.raw() >= ids.peek() {
            return Err(invalid("unreserved session or exhausted ID space"));
        }
        let receipt = RecordedMidiReceipt {
            take_id: TakeId::new(ids.next()),
            session_id: self.session_id,
            pass_id: RecordingPassId::new(ids.next()),
            stream_id: CaptureStreamId::new(ids.next()),
            clock_id: ClockEpochId::new(ids.next()),
            lane_id: self.capture.lane_id,
        };
        let registry = &mut project.recording;
        project.clock_epochs.insert(
            receipt.clock_id,
            ClockEpoch {
                id: receipt.clock_id,
                description: "Live MIDI clock".into(),
            },
        );
        registry.sessions.insert(
            receipt.session_id,
            RecordingSession {
                id: receipt.session_id,
                name: "Live MIDI".into(),
                state: SessionState::Finalized,
            },
        );
        registry.passes.insert(
            receipt.pass_id,
            RecordingPass {
                id: receipt.pass_id,
                session_id: receipt.session_id,
                index: 0,
            },
        );
        registry.streams.insert(
            receipt.stream_id,
            CaptureStream {
                id: receipt.stream_id,
                session_id: receipt.session_id,
                lane_id: receipt.lane_id,
                clock_epoch_id: receipt.clock_id,
            },
        );
        registry.midi_takes.insert(
            receipt.take_id,
            RecordedMidiTake {
                receipt,
                capture_v1: self.capture.clone(),
            },
        );
        Ok(())
    }
}

fn invalid(reason: &str) -> Error {
    Error::Validation(format!("recorded MIDI: {reason}"))
}

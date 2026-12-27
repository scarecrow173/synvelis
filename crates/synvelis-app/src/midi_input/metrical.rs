//! Explicit, non-RT interpretation of a finalized native MIDI1 capture.
//! The capture has no saved musical origin/tempo: placement is newly
//! selected, and no recording-time beat or native SMF bytes are invented.

use std::{cell::Cell, collections::BTreeMap};

use ruviform_media_core::MidiValue;
use synvelis_project::{
    ClipExtent, ClipId, ClipPlacement, ClipPlayback, CounterIdGenerator, Error, IdGenerator,
    LaneId, MediaTimeValue, MidiTick, MusicalDuration, MusicalTick, Operation, PlaybackMapping,
    Project, ProjectController, ProjectId, ProjectOp, ProjectRevision, SessionState, SmfFormat,
    SourceFrame, SourceId, SourceRange, TakeId, TickTimeMapping, TimeAnchor, WELL_KNOWN_BASE,
    controller::ProjectBaselineIdentity,
    is_issuable_raw,
    recorded_midi::{MidiCaptureMessage, MidiCaptureProvenance, RecordedMidiTake},
    smf::{SmfDocument, SmfEvent, SmfEventKind, SmfTrack},
};

use crate::SynvelisApp;

/// Typed refusal of the finite exact metrical interpretation.
#[derive(Debug)]
#[non_exhaustive]
pub enum RecordedMidiMetricalError {
    /// The selected finalized native Take no longer exists.
    MissingTake,
    /// The selected destination lane does not exist.
    MissingLane,
    /// Transport, recording or MIDI staging is still active.
    Busy,
    /// The current loaded owner or revision differs from the preview's.
    Stale,
    /// The current project does not have one known constant tempo/grid.
    UnsupportedTempo,
    /// The original frame clock/provenance is not qualified.
    UnsupportedClock,
    /// Some native events were outside the recorded half-open gate.
    OutsideGate,
    /// This relative frame, extent or selected anchor cannot map exactly.
    InexactTime,
    /// Unsupported MIDI1 message or non-representable wire value.
    UnsupportedMessage,
    /// A note pair is missing, duration zero or same-key/channel overlaps.
    InvalidPairing,
    /// Checked arithmetic or new entity allocation cannot be represented.
    Overflow,
    /// Existing capture validation or the Project writer refused.
    Project(Error),
}

impl From<Error> for RecordedMidiMetricalError {
    fn from(error: Error) -> Self {
        Self::Project(error)
    }
}

type Result<T> = std::result::Result<T, RecordedMidiMetricalError>;
use RecordedMidiMetricalError as Refusal;

/// What the explicit preview will create; not a recorded-time position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordedMidiMetricalSummary {
    /// Original finalized native Take, retained as-is.
    pub take_id: TakeId,
    /// Explicit current destination lane.
    pub lane_id: LaneId,
    /// New project-musical placement of the capture gate start.
    pub anchor: MusicalTick,
    /// Current project grid used as the generated source division.
    pub ppqn: u32,
    /// Current constant project tempo.
    pub bpm_milli: u32,
    /// Captured mapped engine frames per second (not OS accuracy).
    pub frame_rate: u32,
    /// Full captured gate length in exact new musical ticks.
    pub length: MusicalDuration,
    /// Number of balanced notes retained as playable notes.
    pub note_count: usize,
}

/// In-memory, single-use preview. No project edit, ID allocation or Save
/// has occurred. Dropping it is cancellation.
pub struct PreparedRecordedMidiMetrical {
    owner: ProjectBaselineIdentity,
    revision: ProjectRevision,
    plan: Plan,
}

impl PreparedRecordedMidiMetrical {
    /// Explicit selection and exact projected extent, not the original beat.
    #[must_use]
    pub const fn summary(&self) -> RecordedMidiMetricalSummary {
        self.plan.summary
    }

    /// Read-only synthesized event document; its provenance is `None`.
    #[must_use]
    pub const fn document(&self) -> &SmfDocument {
        &self.plan.document
    }
}

/// In-memory result of the single successful new-source/clip write.
/// No durable derivation relationship is claimed after reopen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordedMidiMetricalReceipt {
    /// Original native Take.
    pub take_id: TakeId,
    /// New synthesized MIDI source.
    pub source_id: SourceId,
    /// New explicit musical clip.
    pub clip_id: ClipId,
    /// Committed Project revision.
    pub revision: ProjectRevision,
}

#[derive(PartialEq)]
struct Plan {
    project_id: ProjectId,
    take: RecordedMidiTake,
    summary: RecordedMidiMetricalSummary,
    document: SmfDocument,
}

struct ExactGrid {
    ppqn: u32,
    bpm_milli: u32,
    rate: u32,
    mapping: TickTimeMapping,
    anchor: MusicalTick,
    anchor_frame: i64,
}

fn exact_ratio(value: i64, multiplier: i128, denominator: i128) -> Result<i64> {
    let numerator = i128::from(value)
        .checked_mul(multiplier)
        .ok_or(Refusal::Overflow)?;
    if denominator <= 0 || numerator % denominator != 0 {
        return Err(Refusal::InexactTime);
    }
    i64::try_from(numerator / denominator).map_err(|_| Refusal::Overflow)
}

impl ExactGrid {
    fn new(project: &Project, anchor: MusicalTick, rate: u32) -> Result<Self> {
        let ppqn = project.ppqn.0;
        let data = &project.tempo_map;
        let tempo = data.tempo_events.first().ok_or(Refusal::UnsupportedTempo)?;
        if !(1..=32767).contains(&ppqn)
            || ppqn != data.ppqn
            || tempo.bpm_milli == 0
            || data
                .tempo_events
                .iter()
                .any(|point| point.bpm_milli != tempo.bpm_milli)
        {
            return Err(Refusal::UnsupportedTempo);
        }
        let mapping = TickTimeMapping::new(data)?;
        let bpm_milli = tempo.bpm_milli;
        let tick_factor = i128::from(bpm_milli) * i128::from(ppqn);
        let frame_factor = i128::from(rate) * 60_000;
        // The selected anchor itself must be exactly on this sample grid.
        // A rounded inverse conversion alone would not prove that.
        let anchor_frame = exact_ratio(anchor.value(), frame_factor, tick_factor)?;
        let grid = Self {
            ppqn,
            bpm_milli,
            rate,
            mapping,
            anchor,
            anchor_frame,
        };
        grid.check_roundtrip(anchor, anchor_frame)?;
        Ok(grid)
    }

    fn check_roundtrip(&self, tick: MusicalTick, frame: i64) -> Result<()> {
        let actual = self.mapping.tick_to_media(tick, 1, self.rate)?;
        if actual.value() != frame
            || self
                .mapping
                .media_to_tick(MediaTimeValue::new(frame, 1, self.rate)?)?
                != tick
        {
            return Err(Refusal::InexactTime);
        }
        Ok(())
    }

    fn ticks(&self, delta_frames: i64) -> Result<i64> {
        let tick_factor = i128::from(self.bpm_milli) * i128::from(self.ppqn);
        let frame_factor = i128::from(self.rate) * 60_000;
        let delta = exact_ratio(delta_frames, tick_factor, frame_factor)?;
        let tick = self.anchor.checked_add(delta)?;
        let frame = self
            .anchor_frame
            .checked_add(delta_frames)
            .ok_or(Refusal::Overflow)?;
        self.check_roundtrip(tick, frame)?;
        Ok(delta)
    }
}

fn qualified_take(
    project: &Project,
    take_id: TakeId,
    lane_id: LaneId,
) -> Result<&RecordedMidiTake> {
    if !project.lanes.contains_key(&lane_id) {
        return Err(Refusal::MissingLane);
    }
    let take = project
        .recording
        .midi_takes
        .get(&take_id)
        .ok_or(Refusal::MissingTake)?;
    if take.receipt.take_id != take_id
        || project
            .recording
            .sessions
            .get(&take.receipt.session_id)
            .is_none_or(|s| s.state != SessionState::Finalized)
    {
        return Err(Refusal::MissingTake);
    }
    let capture = &take.capture_v1;
    capture.validate()?;
    if capture.outside_gate != 0 {
        return Err(Refusal::OutsideGate);
    }
    if capture.clock.frame_base.numerator != 1
        || capture.clock.frame_base.denominator == 0
        || capture.clock.calibration == MidiCaptureProvenance::Estimated
        || capture.events.iter().any(|event| {
            event.provenance == MidiCaptureProvenance::Estimated
                || event.mapped_provenance == MidiCaptureProvenance::Estimated
        })
    {
        return Err(Refusal::UnsupportedClock);
    }
    Ok(take)
}

fn note_message(channel: u8, payload: MidiCaptureMessage) -> Result<(u8, SmfEventKind, bool)> {
    match payload {
        MidiCaptureMessage::NoteOn { key, velocity } if velocity != 0 => {
            let v = MidiValue::as_u7(velocity);
            if v == 0 || MidiValue::from_u7(v) != velocity {
                return Err(Refusal::UnsupportedMessage);
            }
            Ok((
                key,
                SmfEventKind::NoteOn {
                    channel,
                    key,
                    velocity: v,
                },
                true,
            ))
        }
        MidiCaptureMessage::NoteOff { key, velocity: 0 }
        | MidiCaptureMessage::NoteOn { key, velocity: 0 } => Ok((
            key,
            SmfEventKind::NoteOff {
                channel,
                key,
                velocity: 0,
            },
            false,
        )),
        _ => Err(Refusal::UnsupportedMessage),
    }
}

fn synthesize(
    take: &RecordedMidiTake,
    grid: &ExactGrid,
    length: i64,
) -> Result<(SmfDocument, usize)> {
    let capture = &take.capture_v1;
    let mut active = BTreeMap::new();
    let mut events = Vec::with_capacity(capture.events.len() + 1);
    let mut note_count = 0;
    for entry in &capture.events {
        let relative = entry
            .frame
            .value()
            .checked_sub(capture.gate.start().value())
            .ok_or(Refusal::Overflow)?;
        let tick = grid.ticks(relative)?;
        let (key, kind, attack) = note_message(entry.channel, entry.message)?;
        if attack {
            if active.insert((entry.channel, key), tick).is_some() {
                return Err(Refusal::InvalidPairing);
            }
        } else {
            let start = active
                .remove(&(entry.channel, key))
                .ok_or(Refusal::InvalidPairing)?;
            if start >= tick {
                return Err(Refusal::InvalidPairing);
            }
            note_count += 1;
        }
        events.push(SmfEvent {
            tick: MidiTick::new(tick)?,
            kind,
        });
    }
    if !active.is_empty() || note_count == 0 {
        return Err(Refusal::InvalidPairing);
    }
    events.push(SmfEvent {
        tick: MidiTick::new(length)?,
        kind: SmfEventKind::EndOfTrack,
    });
    let document = SmfDocument {
        format: SmfFormat::Format0,
        division: grid.ppqn,
        tracks: vec![SmfTrack { events }],
        provenance: None,
    };
    document.validate()?;
    if document.paired_notes()?.len() != note_count {
        return Err(Refusal::InvalidPairing);
    }
    Ok((document, note_count))
}

impl Plan {
    fn new(
        project: &Project,
        take_id: TakeId,
        lane_id: LaneId,
        anchor: MusicalTick,
    ) -> Result<Self> {
        let take = qualified_take(project, take_id, lane_id)?;
        let capture = &take.capture_v1;
        let grid = ExactGrid::new(project, anchor, capture.clock.frame_base.denominator)?;
        let frames = capture
            .gate
            .end()
            .value()
            .checked_sub(capture.gate.start().value())
            .ok_or(Refusal::Overflow)?;
        let length = grid.ticks(frames)?;
        if length <= 0 {
            return Err(Refusal::InexactTime);
        }
        let (document, note_count) = synthesize(take, &grid, length)?;
        Ok(Self {
            project_id: project.project_id,
            take: take.clone(),
            summary: RecordedMidiMetricalSummary {
                take_id,
                lane_id,
                anchor,
                ppqn: grid.ppqn,
                bpm_milli: grid.bpm_milli,
                frame_rate: grid.rate,
                length: MusicalDuration::new(length)?,
                note_count,
            },
            document,
        })
    }

    fn clip(&self, source_id: SourceId) -> std::result::Result<ProjectOp, Error> {
        Ok(ProjectOp::AddClip {
            lane_id: self.summary.lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(self.summary.anchor),
                extent: ClipExtent::Musical(self.summary.length),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(self.summary.length.value())?,
                )?,
                mapping: PlaybackMapping::Natural,
            },
        })
    }

    fn check_allocation(&self, project: &Project, first: u128) -> Result<()> {
        let count = u128::try_from(self.summary.note_count).map_err(|_| Refusal::Overflow)?;
        if first < project.id_watermark
            || !is_issuable_raw(first)
            || first
                .checked_add(count)
                .and_then(|v| v.checked_add(2))
                .is_none_or(|next| next >= WELL_KNOWN_BASE)
        {
            return Err(Refusal::Overflow);
        }
        Ok(())
    }
}

fn invalid_write() -> Error {
    Error::Validation("recorded MIDI metrical projection basis changed".into())
}

fn write(
    project: &mut Project,
    ids: &mut dyn IdGenerator,
    plan: &Plan,
) -> std::result::Result<(SourceId, ClipId), Error> {
    // Reuse the existing import and clip operations on the *same*
    // scratch project, capturing their actual new IDs. No interim
    // live revision and no new persisted entity/owner is created.
    let source = SourceId::new(ids.peek());
    let import = ProjectOp::ImportMidiSmf {
        document: plan.document.clone(),
    };
    import.validate(project)?;
    import.apply(project, ids)?;
    let clip = ClipId::new(ids.peek());
    let placement = plan.clip(source)?;
    placement.validate(project)?;
    placement.apply(project, ids)?;
    Ok((source, clip))
}

struct MetricalWrite<'a> {
    plan: Plan,
    first: u128,
    created: &'a Cell<Option<(SourceId, ClipId)>>,
}

impl Operation for MetricalWrite<'_> {
    fn validate(&self, project: &Project) -> std::result::Result<(), Error> {
        let s = self.plan.summary;
        let current =
            Plan::new(project, s.take_id, s.lane_id, s.anchor).map_err(|_| invalid_write())?;
        if current != self.plan {
            return Err(invalid_write());
        }
        self.plan
            .check_allocation(project, self.first)
            .map_err(|_| invalid_write())?;
        // Validate both existing operations and the final references
        // with dry IDs before the real generator or history moves.
        let mut scratch = project.clone();
        let mut dry = CounterIdGenerator::new(self.first);
        write(&mut scratch, &mut dry, &self.plan)?;
        scratch.validate_references()
    }

    fn apply(
        &self,
        project: &mut Project,
        ids: &mut dyn IdGenerator,
    ) -> std::result::Result<(), Error> {
        if ids.peek() != self.first {
            return Err(invalid_write());
        }
        self.created.set(Some(write(project, ids, &self.plan)?));
        Ok(())
    }
}

impl SynvelisApp {
    fn metrical_midi_idle(&self) -> bool {
        let session = self.workspace.session();
        !session.transport().playing
            && session.control().recording().is_none()
            && !self.recorder.active()
            && self.live_midi_inputs.active.is_none()
    }

    /// Preview exact mapped-frame interpretation at a newly selected current
    /// lane and musical anchor. Does not reconstruct the recording position.
    /// No IDs, project revision, engine mutation or Save.
    ///
    /// # Errors
    /// Current owner not idle, unsupported capture/grid or inexact time.
    pub fn preview_recorded_midi_metrical(
        &self,
        take_id: TakeId,
        lane_id: LaneId,
        anchor: MusicalTick,
    ) -> Result<PreparedRecordedMidiMetrical> {
        if !self.metrical_midi_idle() {
            return Err(Refusal::Busy);
        }
        let controller = self.workspace.session().controller();
        let plan = Plan::new(controller.live(), take_id, lane_id, anchor)?;
        plan.check_allocation(controller.live(), controller.peek_raw_id())?;
        Ok(PreparedRecordedMidiMetrical {
            owner: controller.baseline_identity(),
            revision: controller.live_revision(),
            plan,
        })
    }

    /// Consume exactly one current preview using the existing session writer.
    /// The original native Take/receipt and tempo are untouched. A separate
    /// Save publishes the new authored document and clip; no durable link
    /// from them to the Take is asserted.
    ///
    /// # Errors
    /// Stale/foreign preview, non-idle state, validation or writer rejection.
    pub fn apply_recorded_midi_metrical(
        &mut self,
        preview: PreparedRecordedMidiMetrical,
    ) -> Result<RecordedMidiMetricalReceipt> {
        if !self.metrical_midi_idle() {
            return Err(Refusal::Busy);
        }
        let session = self.workspace.session_mut();
        let controller: &ProjectController = session.controller();
        if !preview.owner.matches(controller) || preview.revision != controller.live_revision() {
            return Err(Refusal::Stale);
        }
        let first = controller.peek_raw_id();
        preview.plan.check_allocation(controller.live(), first)?;
        let take_id = preview.plan.summary.take_id;
        let created = Cell::new(None);
        let revision = session.apply(
            MetricalWrite {
                plan: preview.plan,
                first,
                created: &created,
            },
            preview.revision,
        )?;
        let (source_id, clip_id) = created
            .get()
            .ok_or_else(|| Refusal::Project(invalid_write()))?;
        Ok(RecordedMidiMetricalReceipt {
            take_id,
            source_id,
            clip_id,
            revision,
        })
    }
}

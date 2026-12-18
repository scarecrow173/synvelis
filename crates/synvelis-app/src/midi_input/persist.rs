//! Non-RT transactional adoption of a sealed App MIDI stage.

use synvelis_project::{
    Error, ProjectId, ProjectRevision, RecordingSessionId, WELL_KNOWN_BASE,
    controller::ProjectBaselineIdentity,
    recorded_midi::{
        MidiCaptureClock, RecordedMidiCapture, RecordedMidiEvent, RecordedMidiReceipt,
        RegisterMidiTake,
    },
};

use crate::SynvelisApp;

use super::MidiStageError;

/// Sealed App-owned request; values and identity are fixed together.
pub struct PreparedMidiTake {
    project: ProjectId,
    baseline: ProjectBaselineIdentity,
    revision: ProjectRevision,
    session: RecordingSessionId,
    capture: RecordedMidiCapture,
}

impl PreparedMidiTake {
    /// Stable identity used for retrying the same sealed request.
    #[must_use]
    pub const fn session_id(&self) -> RecordingSessionId {
        self.session
    }
}

/// Explicit failure to seal or register a MIDI Take.
#[derive(Debug)]
pub enum MidiTakeCommitError {
    /// Staging did not yield a complete input.
    Stage(MidiStageError),
    /// The original baseline or revision is no longer current.
    Stale,
    /// The reserved identity exists but differs from the sealed payload.
    Conflict,
    /// Typed constructor, ID allocation or project writer refusal.
    Project(Error),
}

impl From<Error> for MidiTakeCommitError {
    fn from(error: Error) -> Self {
        Self::Project(error)
    }
}

impl From<MidiStageError> for MidiTakeCommitError {
    fn from(error: MidiStageError) -> Self {
        Self::Stage(error)
    }
}

impl SynvelisApp {
    /// Stop an active stage and seal it for the existing Project CAS.
    /// An empty, unarmed, or incomplete stage never reserves a Take request.
    /// No backend read, Project edit, media registration or Save occurs here.
    ///
    /// # Errors
    /// Returns a staging or Project validation error and consumes the stage.
    pub fn prepare_live_midi_take(
        &mut self,
    ) -> Result<Option<PreparedMidiTake>, MidiTakeCommitError> {
        self.revalidate_midi_stage();
        let active = self
            .live_midi_inputs
            .active
            .take()
            .ok_or(MidiStageError::NotStarted)?;
        let stage = active.stage.stop()?;
        if stage.events.is_empty() {
            return Ok(None);
        }
        let capture = RecordedMidiCapture {
            processor: active.handle.processor(),
            routing_generation: active.handle.generation(),
            armed_revision: active.revision,
            lane_id: stage.punch.lane,
            clock: MidiCaptureClock::from_rf(
                stage.anchor,
                stage.punch.engine_origin,
                stage.frame_base,
            )?,
            gate: stage.gate,
            outside_gate: stage.outside_gate,
            events: stage
                .events
                .into_iter()
                .map(|entry| {
                    RecordedMidiEvent::from_rf(
                        entry.ordinal,
                        entry.original.stamp,
                        entry.original.event,
                        entry.mapped,
                        entry.session,
                    )
                })
                .collect::<Result<_, _>>()?,
        };
        capture.validate()?;
        let controller = self.workspace.session_mut().controller_mut();
        if !active.baseline.matches(controller) || active.revision != controller.live_revision() {
            return Err(MidiTakeCommitError::Stale);
        }
        if controller
            .peek_raw_id()
            .checked_add(5)
            .is_none_or(|last| last >= WELL_KNOWN_BASE)
        {
            return Err(Error::Validation("recorded MIDI: no IDs remaining".into()).into());
        }
        let session = RecordingSessionId::new(controller.draw_raw_id());
        Ok(Some(PreparedMidiTake {
            project: controller.live().project_id,
            baseline: active.baseline,
            revision: active.revision,
            session,
            capture,
        }))
    }

    /// Apply exactly one undoable edit, or return the identical receipt for
    /// an already applied request. Save is separate. A current owner and
    /// the original arm revision are required for any mutation.
    ///
    /// # Errors
    /// Rejects foreign or stale owners, conflicting retries, and invalid data.
    pub fn commit_live_midi_take(
        &mut self,
        prepared: &PreparedMidiTake,
    ) -> Result<RecordedMidiReceipt, MidiTakeCommitError> {
        let session = self.workspace.session_mut();
        let controller = session.controller();
        if controller.live().project_id != prepared.project {
            return Err(MidiTakeCommitError::Stale);
        }
        if let Some(previous) = controller.live().recorded_midi_by_session(prepared.session) {
            return if previous.capture_v1 == prepared.capture {
                Ok(previous.receipt)
            } else {
                Err(MidiTakeCommitError::Conflict)
            };
        }
        if !prepared.baseline.matches(controller) || controller.live_revision() != prepared.revision
        {
            return Err(MidiTakeCommitError::Stale);
        }
        session.apply(
            RegisterMidiTake {
                project_id: prepared.project,
                session_id: prepared.session,
                capture: prepared.capture.clone(),
            },
            prepared.revision,
        )?;
        let take = session
            .controller()
            .live()
            .recorded_midi_by_session(prepared.session);
        take.map(|take| take.receipt).ok_or_else(|| {
            Error::Validation("recorded MIDI: applied receipt missing".into()).into()
        })
    }
}

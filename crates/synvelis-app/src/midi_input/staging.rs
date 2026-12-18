//! Optional non-RT staging on the same backend read as monitor delivery.
use ruviform_audio_core::device::DeviceResult;
use ruviform_audio_core::midi_input::{MidiInput, MidiReadStats, TimedMidiInput};
use ruviform_media_core::ClockEpochId;
use synvelis_player::LiveMidiInputHandle;
use synvelis_project::{ProcessorId, ProjectRevision, controller::ProjectBaselineIdentity};
use synvelis_recording::midi_stage::{MidiInputStage, MidiPunch, MidiStageError, StagedMidiInput};

use crate::SynvelisApp;

pub(super) struct ActiveStage {
    pub(super) handle: LiveMidiInputHandle,
    pub(super) stage: MidiInputStage,
    pub(super) baseline: ProjectBaselineIdentity,
    pub(super) revision: ProjectRevision,
    epoch: ClockEpochId,
}

/// The RF bridge owns the scratch vector and may retain old, deferred events
/// in its prefix. Observe the newly appended suffix only; never read twice.
pub(super) struct ObservedRead<'a> {
    pub(super) backend: &'a mut dyn MidiInput,
    pub(super) stage: &'a mut MidiInputStage,
}

impl MidiInput for ObservedRead<'_> {
    fn read(
        &mut self,
        out: &mut Vec<TimedMidiInput>,
        max_events: usize,
    ) -> DeviceResult<MidiReadStats> {
        let previous = out.len();
        let stats = self.backend.read(out, max_events)?;
        self.stage.observe(&out[previous..], stats);
        Ok(stats)
    }
}

impl SynvelisApp {
    /// Explicitly begin observing this live processor subscription for one
    /// selected lane. Ordinary playback, arm and the UI pump do not start it.
    /// No file, device, Project revision, or undo entry is created.
    /// # Errors
    /// Rejects missing or old routing, mismatched clocks, invalid ranges or an
    /// already active stage. A separate stop is required after a failed stage.
    pub fn start_live_midi_stage(
        &mut self,
        processor: ProcessorId,
        punch: MidiPunch,
    ) -> Result<(), MidiStageError> {
        if self.live_midi_inputs.active.is_some() {
            return Err(MidiStageError::Busy);
        }
        let engine = self.routing_engine.as_ref().ok_or(MidiStageError::Stale)?;
        let generation = engine.control_generation().ok_or(MidiStageError::Stale)?;
        let handle = self
            .live_midi_inputs
            .handle(generation, processor)
            .ok_or(MidiStageError::Stale)?;
        let slot = self
            .live_midi_inputs
            .slots
            .get(&processor)
            .ok_or(MidiStageError::Stale)?;
        let frame_base = engine
            .control_frame_base()
            .ok_or(MidiStageError::InvalidPlan)?;
        let epoch = engine
            .with_control_dispatch(|d| d.clock_epoch(processor))
            .flatten()
            .ok_or(MidiStageError::Stale)?;
        if epoch != punch.engine_origin.epoch() {
            return Err(MidiStageError::Clock(
                ruviform_media_core::MapRejection::EpochMismatch,
            ));
        }
        let controller = self.workspace.session().controller();
        let stage = MidiInputStage::start(controller.live(), punch, slot.anchor, frame_base)?;
        self.live_midi_inputs.active = Some(ActiveStage {
            handle,
            stage,
            baseline: controller.baseline_identity(),
            revision: controller.live_revision(),
            epoch,
        });
        Ok(())
    }

    pub(crate) fn revalidate_midi_stage(&mut self) {
        let Some(active) = self.live_midi_inputs.active.as_mut() else {
            return;
        };
        let c = self.workspace.session().controller();
        let stale = !active.baseline.matches(c)
            || active.revision != c.live_revision()
            || !self.routing_engine.as_ref().is_some_and(|e| {
                e.control_generation() == Some(active.handle.generation())
                    && self
                        .live_midi_inputs
                        .registry
                        .handle(active.handle.generation(), active.handle.processor())
                        == Some(active.handle)
            });
        if stale {
            active.stage.fail(MidiStageError::Stale);
        } else if self
            .routing_engine
            .as_ref()
            .and_then(|e| e.with_control_dispatch(|d| d.clock_epoch(active.handle.processor())))
            .flatten()
            != Some(active.epoch)
        {
            active.stage.fail(MidiStageError::Clock(
                ruviform_media_core::MapRejection::EpochMismatch,
            ));
        }
    }

    /// Stop observing this subscription and take only the already-pumped stage.
    /// No backend read is performed here. This is not a persisted Take.
    /// # Errors
    /// Returns the first incomplete reason without exposing partial input.
    pub fn stop_live_midi_stage(&mut self) -> Result<StagedMidiInput, MidiStageError> {
        self.revalidate_midi_stage();
        self.live_midi_inputs
            .active
            .take()
            .ok_or(MidiStageError::NotStarted)?
            .stage
            .stop()
    }
}

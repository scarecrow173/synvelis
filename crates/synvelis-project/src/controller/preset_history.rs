//! Domain side of the preset transaction. The caller may commit only in
//! the prepared engine's non-RT, reserved publish callback.

use super::{
    Error, HistoryContentProvenance, HistoryEntry, Project, ProjectBaselineIdentity,
    ProjectController, ProjectRevision, ProjectRevisionLease,
};
use crate::{
    ProcessorId,
    plugin_state::PluginStateStore,
    preset_state::{PluginPresetStateRef, PreparedPresetStateChange},
};

/// Which stored preset history edge to prepare for an engine transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetHistoryDirection {
    /// Re-adopt the exact before-state.
    Undo,
    /// Re-adopt the exact after-state.
    Redo,
}

/// A pinned, non-mutating preview of one transactional history edge.
pub struct PreparedPresetHistoryStep {
    direction: PresetHistoryDirection,
    processor: ProcessorId,
    baseline: ProjectBaselineIdentity,
    lease: ProjectRevisionLease,
    revision: ProjectRevision,
    next_revision: ProjectRevision,
    watermark: u128,
    original: Project,
    candidate: Project,
}

fn state_at(project: &Project, processor: ProcessorId) -> Result<&PluginPresetStateRef, Error> {
    let owner = project
        .plugin_instances
        .instances
        .get(&processor)
        .ok_or_else(|| Error::Validation("preset history owner absent".into()))?;
    let state = owner
        .authored_state
        .as_ref()
        .ok_or_else(|| Error::Validation("preset history state absent".into()))?;
    state.validate_owner(project.project_id, processor, owner)?;
    Ok(state)
}

fn verify_pair(
    controller: &ProjectController,
    entry: &HistoryEntry,
    processor: ProcessorId,
    store: &dyn PluginStateStore,
) -> Result<(), Error> {
    let old = state_at(controller.live(), processor)?;
    let new = state_at(&entry.project, processor)?;
    if !old.same_binding(new) {
        return Err(Error::Validation("preset history binding changed".into()));
    }
    for (state, provenance) in [
        (old, controller.live_content_provenance()),
        (new, &entry.provenance),
    ] {
        state.check_saved_state(provenance, store)?;
        state
            .read_verified(store)
            .map_err(|error| Error::Validation(error.to_string()))?;
    }
    Ok(())
}

impl ProjectController {
    fn preset_history_entry(&self, direction: PresetHistoryDirection) -> Option<&HistoryEntry> {
        match direction {
            PresetHistoryDirection::Undo => self.undo.last(),
            PresetHistoryDirection::Redo => self.redo.last(),
        }
    }

    /// Whether the next history operation requires the preset-specific
    /// adoption path. A regular undo/redo must not move this edge.
    #[must_use]
    pub fn preset_history_pending(&self, direction: PresetHistoryDirection) -> bool {
        self.preset_history_entry(direction)
            .is_some_and(|entry| entry.preset_processor.is_some())
    }

    /// Commit the verified Project/history half of a preset state change.
    /// Call only from a non-RT prepared engine precommit that has reserved
    /// every fallible publication resource. It must not call an ordinary
    /// rebuild if this succeeds. A successful return is Project evidence,
    /// not proof of RT activation.
    ///
    /// # Errors
    /// Stale preparation, altered CAS, or invalid state pair; neither
    /// Project nor history moves on error.
    pub fn commit_prepared_preset_state(
        &mut self,
        prepared: PreparedPresetStateChange,
        store: &dyn PluginStateStore,
    ) -> Result<ProjectRevision, Error> {
        prepared.recheck(self, store)?;
        let next_revision = prepared.next_revision();
        let (processor, mut predecessor, mut candidate) = prepared.into_images();
        if predecessor == candidate {
            return Err(Error::Validation(
                "preset would not change the state".into(),
            ));
        }
        self.validate_recording_retirements(&predecessor)?;
        self.validate_recording_retirements(&candidate)?;
        predecessor.id_watermark = self.generator.peek();
        candidate.id_watermark = predecessor.id_watermark;
        let predecessor_provenance = if predecessor == self.live {
            self.live_provenance.clone()
        } else {
            // The exact observed prior bytes can enrich a previously
            // saved/manifest-correlated Project image. Never pretend
            // this different authored content is the old saved HEAD.
            HistoryContentProvenance::unsaved(&predecessor, self.live_revision())
        };
        let candidate_provenance = HistoryContentProvenance::unsaved(&candidate, next_revision);
        self.retire_revision_lease();
        self.live = candidate;
        self.live_provenance = candidate_provenance;
        self.undo.push(HistoryEntry {
            project: predecessor,
            provenance: predecessor_provenance,
            preset_processor: Some(processor),
        });
        self.redo.clear();
        self.live_revision = next_revision.0;
        Ok(next_revision)
    }

    /// Prepare the next preset history edge without moving the history.
    /// Non-preset edges return `Ok(None)` for the regular undo/redo path.
    ///
    /// # Errors
    /// Invalid owner, altered CAS, or exhausted revision counter.
    pub fn prepare_preset_history_step(
        &self,
        direction: PresetHistoryDirection,
        store: &dyn PluginStateStore,
    ) -> Result<Option<PreparedPresetHistoryStep>, Error> {
        let Some(entry) = self.preset_history_entry(direction) else {
            return Ok(None);
        };
        let Some(processor) = entry.preset_processor else {
            return Ok(None);
        };
        verify_pair(self, entry, processor, store)?;
        let next_revision =
            ProjectRevision(self.live_revision.checked_add(1).ok_or_else(|| {
                Error::Validation("preset history project revision exhausted".into())
            })?);
        Ok(Some(PreparedPresetHistoryStep {
            direction,
            processor,
            baseline: self.baseline_identity(),
            lease: self.revision_lease(),
            revision: self.live_revision(),
            next_revision,
            watermark: self.snapshot_id_watermark(),
            original: self.live.clone(),
            candidate: entry.project.clone(),
        }))
    }

    /// Commit exactly the prepared history transition after the engine
    /// reserves publication, preserving the same edge for the opposite
    /// operation. Never use this as an RT-activation receipt.
    ///
    /// # Errors
    /// Stale controller/history, missing owner, modified blob or exhausted
    /// revision. The Project and both stacks remain unchanged on error.
    #[expect(clippy::needless_pass_by_value)] // consumed one-shot history preparation
    pub fn commit_prepared_preset_history(
        &mut self,
        prepared: PreparedPresetHistoryStep,
        store: &dyn PluginStateStore,
    ) -> Result<ProjectRevision, Error> {
        let entry = self
            .preset_history_entry(prepared.direction)
            .ok_or_else(|| Error::Validation("prepared preset history edge gone".into()))?;
        if prepared.revision != self.live_revision()
            || !prepared.baseline.matches(self)
            || !self.owns_revision_lease(&prepared.lease)
            || self.snapshot_id_watermark() != prepared.watermark
            || self.live != prepared.original
            || entry.preset_processor != Some(prepared.processor)
            || entry.project != prepared.candidate
        {
            return Err(Error::Validation("prepared preset history changed".into()));
        }
        verify_pair(self, entry, prepared.processor, store)?;
        self.validate_recording_retirements(&entry.project)?;
        let restored = match prepared.direction {
            PresetHistoryDirection::Undo => self.undo.pop(),
            PresetHistoryDirection::Redo => self.redo.pop(),
        }
        .ok_or_else(|| Error::Validation("prepared preset history edge gone".into()))?;
        self.retire_revision_lease();
        let to = match prepared.direction {
            PresetHistoryDirection::Undo => &mut self.redo,
            PresetHistoryDirection::Redo => &mut self.undo,
        };
        let current = std::mem::replace(&mut self.live, restored.project);
        let current_provenance = std::mem::replace(&mut self.live_provenance, restored.provenance);
        to.push(HistoryEntry {
            project: current,
            provenance: current_provenance,
            preset_processor: Some(prepared.processor),
        });
        self.live_revision = prepared.next_revision.0;
        self.generator
            .reseed(self.live.id_watermark.max(self.retirement_floor()));
        Ok(prepared.next_revision)
    }
}

impl PreparedPresetHistoryStep {
    /// Exact semantic owner of this history edge.
    #[must_use]
    pub const fn processor(&self) -> ProcessorId {
        self.processor
    }

    /// Prospective Project prepared for the new generation.
    #[must_use]
    pub const fn candidate(&self) -> &Project {
        &self.candidate
    }

    /// Prospective revision, not yet committed.
    #[must_use]
    pub const fn next_revision(&self) -> ProjectRevision {
        self.next_revision
    }
}

//! The content an explicitly deferred save may serialize. No store authority.

use std::sync::Arc;

use super::{
    Error, ProjectController, ProjectRevision, SCHEMA_VERSION, SavedContentState, SavedState,
    SnapshotEnvelope,
};
use crate::{ProjectId, snapshot::ContentDigest};

/// A frozen current snapshot that a worker may validate and serialize.
pub struct FrozenSaveInput(SnapshotEnvelope);

/// The verified bytes of one capture, reusable without reading Live again.
#[derive(Clone)]
pub struct FrozenSaveSnapshot {
    project: ProjectId,
    revision: ProjectRevision,
    watermark: u128,
    bytes: Arc<[u8]>,
    digest: ContentDigest,
}

impl FrozenSaveInput {
    /// Serialize and validate the fixed state, off the App owner.
    ///
    /// # Errors
    /// The exact version does not satisfy snapshot validation or encoding.
    pub fn prepare(self) -> Result<FrozenSaveSnapshot, Error> {
        let envelope = self.0;
        let project = &envelope.project;
        if let Some(picture) = &project.picture {
            picture.validate(project)?;
        }
        if !project.cues.is_empty() {
            project.validate_cues(&crate::tempo::TickTimeMapping::new(&project.tempo_map)?)?;
        }
        let bytes: Arc<[u8]> = serde_json::to_vec(&envelope)?.into();
        Ok(FrozenSaveSnapshot {
            project: envelope.project_id,
            revision: envelope.revision,
            watermark: project.id_watermark,
            digest: ContentDigest::sha256(&bytes),
            bytes,
        })
    }
}

impl FrozenSaveSnapshot {
    /// Project identity encoded in the private envelope.
    #[must_use]
    pub const fn project_id(&self) -> ProjectId {
        self.project
    }
    /// Fixed live revision encoded in the private envelope.
    #[must_use]
    pub const fn revision(&self) -> ProjectRevision {
        self.revision
    }
    /// SHA-256 of the exact bytes, not an ID of a filesystem or a job.
    #[must_use]
    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }
    /// Validated canonical bytes of this frozen capture.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl ProjectController {
    /// Capture the explicit live revision without changing it or any history.
    ///
    /// # Errors
    /// The requested revision is not current.
    pub fn freeze_save(&self, expected: ProjectRevision) -> Result<FrozenSaveInput, Error> {
        self.require_resolved_retirements()?;
        if expected != self.live_revision() {
            return Err(Error::StaleRevision {
                expected: expected.0,
                actual: self.live_revision,
            });
        }
        let mut project = self.live.clone();
        project.id_watermark = self.generator.peek();
        Ok(FrozenSaveInput(SnapshotEnvelope {
            schema_version: SCHEMA_VERSION,
            project_id: project.project_id,
            revision: expected,
            project,
        }))
    }

    /// Adopt only a store-proven HEAD receipt for this exact fixed capture.
    /// Older saved content never rewrites newer Live or its history.
    ///
    /// # Errors
    /// Mismatched project, expected controller HEAD, or non-advancing revision.
    pub fn adopt_frozen_head(
        &mut self,
        receipt: crate::store::FrozenSaveHead,
    ) -> Result<SavedState, Error> {
        let (snapshot, expected, head) = receipt.into_parts();
        let revision = snapshot.revision();
        if snapshot.project != self.live.project_id || revision.0 > self.live_revision {
            return Err(Error::WrongOwner("frozen save".to_owned()));
        }
        if self.saved.as_ref().map(|s| s.head.as_str()) != expected.as_deref()
            || self
                .saved
                .as_ref()
                .is_some_and(|s| s.revision.0 >= revision.0)
        {
            return Err(Error::IllegalTransition(
                "frozen save does not advance saved HEAD".to_owned(),
            ));
        }
        let state = SavedState { revision, head };
        if revision.0 == self.live_revision {
            self.live.id_watermark = snapshot.watermark;
            self.live_provenance.mark_saved(SavedContentState {
                revision,
                head: state.head.clone(),
            });
        }
        self.saved = Some(state.clone());
        Ok(state)
    }
}

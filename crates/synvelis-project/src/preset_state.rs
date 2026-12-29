//! Revision-owned, opaque VST3 preset state. CAS integrity and metadata
//! pinning are not proof of plugin ABI compatibility or graph adoption.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    ContentDigest, Error, PluginInstanceId, PluginRef, ProcessorId, Project, ProjectController,
    ProjectId, ProjectRevision,
    controller::{
        ProjectBaselineIdentity, ProjectRevisionLease,
        history_provenance::{HistoryContentProvenance, ManifestCorrelation},
    },
    plugin_instance::PluginInstanceIdentity,
    plugin_state::{
        PluginStateOutcome, PluginStateStore, PluginStateStoreError, parse_plugin_state_manifest,
    },
};

/// The shared bound for one opaque preset state blob. File/container
/// overhead may make the VST3 adapter's admissible file payload smaller.
pub const MAX_PRESET_STATE_BYTES: usize = 16 * 1024 * 1024;

/// The adapter's VST3 state framing selected and qualified by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vst3PresetStateLayout {
    /// One component, no separate controller chunk.
    Single,
    /// Component and separately encoded controller state.
    Distributed,
}

/// Versioned opaque byte contract, independent of the Project schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresetStateEncoding {
    /// SDK VST3 v1 component/controller length framing.
    Vst3StateV1,
}

/// Permanent owner and exact artifact/class metadata supplied by the
/// trusted plugin state preparation path. Runtime handles, capture
/// tokens, and graph generations are deliberately not persisted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vst3PresetStateTarget {
    /// Project whose stable instance namespace owns this state.
    pub project_id: ProjectId,
    /// Semantic processor owning the state.
    pub processor: ProcessorId,
    /// Stable instance issued for this exact authored binding.
    pub instance: PluginInstanceId,
    /// Authored descriptor, version and capability revision.
    pub plugin: PluginRef,
    /// Exact registered artifact SHA-256, not a path or friendly name.
    pub artifact_digest: ContentDigest,
    /// Exact component class bytes as observed by the adapter.
    pub class_id: [u8; 16],
    /// Component/controller framing accepted by the host.
    pub layout: Vst3PresetStateLayout,
}

/// A revision-owned reference to immutable opaque state. Its existence
/// is no authority to execute a plugin or to claim an exact restore.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginPresetStateRef {
    target: Vst3PresetStateTarget,
    encoding: PresetStateEncoding,
    digest: ContentDigest,
    byte_len: u64,
}

/// Failure to stage or reopen an opaque state blob.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PresetStateBlobError {
    /// Empty/oversized blob or invalid metadata.
    InvalidShape,
    /// Immutable CAS content did not agree with the reference.
    Integrity,
    /// Store failure.
    Store(PluginStateStoreError),
    /// Indeterminate publish could not be reconciled.
    ReadbackFailed {
        /// Original publish error.
        publish_error: PluginStateStoreError,
        /// Independent readback failure.
        readback_error: PluginStateStoreError,
    },
}

impl fmt::Display for PresetStateBlobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "preset state CAS: {self:?}")
    }
}

impl std::error::Error for PresetStateBlobError {}

impl PluginPresetStateRef {
    /// Stage immutable bytes and verify independent readback. No HEAD,
    /// manifest, Project, history, or plugin mutation is performed. The
    /// caller must derive target metadata and bytes from actual trusted
    /// ABI qualification before any later transaction uses this reference.
    ///
    /// # Errors
    /// Empty/oversized blob, invalid metadata, conflicting existing bytes,
    /// store denial, or indeterminate/unverified readback.
    pub fn stage(
        store: &mut dyn PluginStateStore,
        target: Vst3PresetStateTarget,
        bytes: &[u8],
    ) -> Result<Self, PresetStateBlobError> {
        if bytes.is_empty() || bytes.len() > MAX_PRESET_STATE_BYTES {
            return Err(PresetStateBlobError::InvalidShape);
        }
        let reference = Self {
            target,
            encoding: PresetStateEncoding::Vst3StateV1,
            digest: ContentDigest::sha256(bytes),
            byte_len: u64::try_from(bytes.len()).map_err(|_| PresetStateBlobError::InvalidShape)?,
        };
        let bound = reference.checked_len()?;
        // Never overwrite an already present conflicting content address,
        // even when a test/custom store incorrectly allows replacement.
        match store.read_blob_bounded(&reference.digest, bound) {
            Ok(existing) => {
                if existing != bytes {
                    return Err(PresetStateBlobError::Integrity);
                }
                return Ok(reference);
            }
            Err(PluginStateStoreError::NotFound) => {}
            Err(error) => return Err(PresetStateBlobError::Store(error)),
        }
        let indeterminate = match store.put_blob(&reference.digest, bytes) {
            Ok(()) => None,
            Err(error) if error.requires_readback() => Some(error),
            Err(error) => return Err(PresetStateBlobError::Store(error)),
        };
        match (reference.read_verified(store), indeterminate) {
            (Ok(existing), _) if existing == bytes => Ok(reference),
            (Err(PresetStateBlobError::Store(readback_error)), Some(publish_error))
                if readback_error != PluginStateStoreError::NotFound =>
            {
                Err(PresetStateBlobError::ReadbackFailed {
                    publish_error,
                    readback_error,
                })
            }
            (_, Some(error)) => Err(PresetStateBlobError::Store(error)),
            (Err(error), None) => Err(error),
            (Ok(_), None) => Err(PresetStateBlobError::Integrity),
        }
    }

    /// Reopen exactly this content address, with independent length/hash
    /// checks and the finite byte bound. No plugin hook is invoked.
    ///
    /// # Errors
    /// Missing, oversized, corrupt or unreadable blob/reference.
    pub fn read_verified(
        &self,
        store: &dyn PluginStateStore,
    ) -> Result<Vec<u8>, PresetStateBlobError> {
        let bound = self.checked_len()?;
        let bytes = store
            .read_blob_bounded(&self.digest, bound)
            .map_err(PresetStateBlobError::Store)?;
        if bytes.len() != bound || ContentDigest::sha256(&bytes) != self.digest {
            return Err(PresetStateBlobError::Integrity);
        }
        Ok(bytes)
    }

    fn checked_len(&self) -> Result<usize, PresetStateBlobError> {
        let len = usize::try_from(self.byte_len).map_err(|_| PresetStateBlobError::InvalidShape)?;
        if len == 0
            || len > MAX_PRESET_STATE_BYTES
            || self.target.instance.get() == 0
            || self.target.plugin.descriptor.is_empty()
            || self.target.plugin.version.is_empty()
        {
            return Err(PresetStateBlobError::InvalidShape);
        }
        Ok(len)
    }

    /// Metadata pinned to the authored owner.
    #[must_use]
    pub const fn target(&self) -> &Vst3PresetStateTarget {
        &self.target
    }

    /// Versioned opaque framing.
    #[must_use]
    pub const fn encoding(&self) -> PresetStateEncoding {
        self.encoding
    }

    /// Immutable state content address.
    #[must_use]
    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }

    /// Length required at each CAS readback.
    #[must_use]
    pub const fn byte_len(&self) -> u64 {
        self.byte_len
    }

    pub(crate) fn same_binding(&self, other: &Self) -> bool {
        self.target == other.target && self.encoding == other.encoding
    }

    // The preset transaction bypasses post-Undo manifest restoration.
    // A uniquely correlated Save can veto a conflicting state, never
    // qualify the bytes (even a matching BestEffort still needs the
    // independently verified reference and live capture).
    pub(crate) fn check_saved_state(
        &self,
        provenance: &HistoryContentProvenance,
        store: &dyn PluginStateStore,
    ) -> Result<(), Error> {
        let ManifestCorrelation::Selected {
            manifest_name,
            manifest_digest,
        } = provenance.manifest_correlation()
        else {
            return Ok(());
        };
        let bytes = store
            .read_manifest(manifest_name)
            .map_err(|e| Error::Store(e.to_string()))?;
        // Selected already pins the exact schema, project, revision and
        // HEAD. Only those same manifest bytes may supply this check.
        if ContentDigest::sha256(&bytes) != *manifest_digest {
            return Err(Error::Validation("saved preset manifest changed".into()));
        }
        let manifest = parse_plugin_state_manifest(&bytes).map_err(Error::Validation)?;
        let mut records = manifest
            .entries
            .iter()
            .filter(|r| r.processor_id == self.target.processor);
        let Some(record) = records.next() else {
            return Ok(());
        };
        if records.next().is_some() || record.project_revision != manifest.project_revision {
            return Err(Error::Validation("ambiguous saved preset record".into()));
        }
        if let PluginStateOutcome::Captured {
            blob_digest,
            blob_len,
            ..
        } = record.outcome
            && (blob_digest != self.digest || blob_len != self.byte_len)
        {
            return Err(Error::Validation(
                "preset state conflicts with the correlated Save".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn verify_for_adoption(
        &self,
        provenance: Option<&HistoryContentProvenance>,
        store: &dyn PluginStateStore,
    ) -> Result<(), Error> {
        if let Some(provenance) = provenance {
            self.check_saved_state(provenance, store)?;
        }
        self.read_verified(store)
            .map_err(|error| Error::Validation(error.to_string()))?;
        Ok(())
    }

    pub(crate) fn validate_owner(
        &self,
        project_id: ProjectId,
        processor: ProcessorId,
        owner: &PluginInstanceIdentity,
    ) -> Result<(), Error> {
        self.checked_len()
            .map_err(|error| Error::Validation(error.to_string()))?;
        if self.target.project_id != project_id
            || self.target.processor != processor
            || self.target.instance != owner.id
            || self.target.plugin != owner.plugin
        {
            return Err(Error::Validation(format!(
                "preset state owner/binding mismatch for processor {processor}"
            )));
        }
        Ok(())
    }
}

/// A targeted adoption keeps other physical instances attached. Their
/// authored bytes still have to survive the edit for a later Undo or open.
pub(crate) fn verify_retained_presets(
    controller: &ProjectController,
    selected: ProcessorId,
    store: &dyn PluginStateStore,
) -> Result<(), Error> {
    let project = controller.live();
    for (&id, owner) in &project.plugin_instances.instances {
        if id != selected
            && let Some(state) = &owner.authored_state
        {
            state.validate_owner(project.project_id, id, owner)?;
            state.verify_for_adoption(Some(controller.live_content_provenance()), store)?;
        }
    }
    Ok(())
}

/// Read-only candidate Project images for a later transactional engine
/// adoption. The predecessor is explicitly enriched with the exact
/// prior captured bytes; do not associate its changed content digest
/// with old saved-manifest provenance. This does not commit either image.
pub struct PreparedPresetStateChange {
    baseline: ProjectBaselineIdentity,
    lease: ProjectRevisionLease,
    revision: ProjectRevision,
    next_revision: ProjectRevision,
    watermark: u128,
    processor: ProcessorId,
    original: Project,
    predecessor: Project,
    candidate: Project,
}

impl PreparedPresetStateChange {
    /// Pin two exact CAS references to one currently authored owner.
    /// The host must separately qualify old/new ABI state and runtime
    /// ports. The old reference represents the actual before-state even
    /// when the live Project previously had no authored attachment.
    ///
    /// # Errors
    /// Stale revision, invalid owner or target pair, invalid resulting
    /// project, revision overflow, or unverified CAS readback.
    pub fn prepare(
        controller: &ProjectController,
        expected: ProjectRevision,
        previous: PluginPresetStateRef,
        candidate: PluginPresetStateRef,
        store: &dyn PluginStateStore,
    ) -> Result<Self, Error> {
        if expected != controller.live_revision() {
            return Err(Error::StaleRevision {
                expected: expected.0,
                actual: controller.live_revision().0,
            });
        }
        let next_revision =
            ProjectRevision(expected.0.checked_add(1).ok_or_else(|| {
                Error::Validation("preset state project revision exhausted".into())
            })?);
        let processor = previous.target.processor;
        let original = controller.live();
        let owner = original
            .plugin_instances
            .instances
            .get(&processor)
            .ok_or_else(|| Error::NotFound(format!("preset state owner {processor}")))?;
        previous.validate_owner(original.project_id, processor, owner)?;
        // A fresh capture may update the bytes, but it must not silently
        // rebind an already-authored instance and strand the older Undo edge.
        if !previous.same_binding(&candidate)
            || owner
                .authored_state
                .as_ref()
                .is_some_and(|state| !state.same_binding(&previous))
        {
            return Err(Error::Validation(
                "preset state binding differs from the owner or candidate".into(),
            ));
        }
        candidate.validate_owner(original.project_id, processor, owner)?;
        verify_retained_presets(controller, processor, store)?;
        previous.verify_for_adoption(Some(controller.live_content_provenance()), store)?;
        candidate.verify_for_adoption(None, store)?;
        let image = |state: PluginPresetStateRef| -> Result<Project, Error> {
            let mut project = original.clone();
            project
                .plugin_instances
                .instances
                .get_mut(&processor)
                .ok_or_else(|| Error::NotFound(format!("preset state owner {processor}")))?
                .authored_state = Some(state);
            project.validate_references()?;
            Ok(project)
        };
        let predecessor = image(previous)?;
        let candidate = image(candidate)?;
        Ok(Self {
            baseline: controller.baseline_identity(),
            lease: controller.revision_lease(),
            revision: expected,
            next_revision,
            watermark: controller.snapshot_id_watermark(),
            processor,
            original: original.clone(),
            predecessor,
            candidate,
        })
    }

    /// Recheck the writer, revision, original content and reserved-ID
    /// watermark before any later adoption. This is not a commit or RT
    /// activation receipt.
    ///
    /// # Errors
    /// Stale revision or invalidated owner/baseline.
    pub fn recheck(
        &self,
        controller: &ProjectController,
        store: &dyn PluginStateStore,
    ) -> Result<(), Error> {
        if controller.live_revision() != self.revision {
            return Err(Error::StaleRevision {
                expected: self.revision.0,
                actual: controller.live_revision().0,
            });
        }
        if !self.baseline.matches(controller)
            || !controller.owns_revision_lease(&self.lease)
            || controller.live() != &self.original
            || controller.snapshot_id_watermark() != self.watermark
        {
            return Err(Error::Validation(
                "preset state preparation baseline changed".into(),
            ));
        }
        verify_retained_presets(controller, self.processor, store)?;
        for (project, provenance) in [
            (
                &self.predecessor,
                Some(controller.live_content_provenance()),
            ),
            (&self.candidate, None),
        ] {
            let state = project
                .plugin_instances
                .instances
                .get(&self.processor)
                .and_then(|owner| owner.authored_state.as_ref())
                .ok_or_else(|| {
                    Error::Validation("prepared preset state reference missing".into())
                })?;
            state.verify_for_adoption(provenance, store)?;
        }
        Ok(())
    }

    // Called only by the controller after recheck. The complete images
    // are consumed; no re-derivation of the selected state is allowed.
    pub(crate) fn into_images(self) -> (ProcessorId, Project, Project) {
        (self.processor, self.predecessor, self.candidate)
    }

    /// Expected current revision.
    #[must_use]
    pub const fn revision(&self) -> ProjectRevision {
        self.revision
    }

    /// Prospective next revision, never yet committed.
    #[must_use]
    pub const fn next_revision(&self) -> ProjectRevision {
        self.next_revision
    }

    /// Exact prior authored content with the just-captured state reference.
    #[must_use]
    pub const fn predecessor(&self) -> &Project {
        &self.predecessor
    }

    /// Prospective next content for isolated graph preparation.
    #[must_use]
    pub const fn candidate(&self) -> &Project {
        &self.candidate
    }
}

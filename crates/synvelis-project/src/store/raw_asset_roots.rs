//! Read-only project media root observations. This module never opens a blob,
//! acquires a writer lease, or authorizes a sweep.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs, io,
    path::{Path, PathBuf},
};

use crate::{
    Error, Project, ProjectController, ProjectId, ProjectRevision, SavedState,
    snapshot::{ContentDigest, SnapshotCancel, SnapshotError, SnapshotLocator, SnapshotResolver},
};

use super::{DirectoryBundleStore, ProjectStore, snapshot_revision};

/// Where a media digest was seen in the project state.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ProjectRawAssetRoot {
    /// Current Live.
    Live,
    /// A project snapshot still accessible through Undo or Redo.
    History,
    /// The durable, actual Saved HEAD snapshot.
    Saved,
}

/// Identity of the saved snapshot that was read, not an ownership token.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservedSavedAssetRoots {
    /// The controller's saved state, matched to the actual store.
    pub state: SavedState,
    /// Digest of the exact immutable envelope bytes that were read.
    pub envelope_digest: ContentDigest,
}

/// Project references observed inside one explicitly selected local bundle.
///
/// Not a list of all storage roots, proof of exclusivity, or evidence that
/// an unlisted digest can be removed. Does not observe import manifests,
/// sidecars, jobs, other saved history, or external writers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectRawAssetRootObservation {
    /// Canonical directory on the concrete local store that was read.
    pub bundle: PathBuf,
    /// Identity expected by the caller and confirmed in the project.
    pub project_id: ProjectId,
    /// Live revision on the inspected controller.
    pub live_revision: ProjectRevision,
    /// Current Saved root, absent only if both the controller and disk had no HEAD.
    pub saved: Option<ObservedSavedAssetRoots>,
    /// Canonically deduplicated SHA-256 addresses seen at each project root.
    pub sha256: BTreeMap<ContentDigest, BTreeSet<ProjectRawAssetRoot>>,
    /// Legacy or opaque identifiers retained as observations, not reinterpreted as SHA.
    pub other_identities: BTreeMap<String, BTreeSet<ProjectRawAssetRoot>>,
}

/// A project root could not be observed or did not match the expected basis.
#[derive(Debug)]
pub enum RawAssetRootError {
    /// The named directory is not the local bundle the store was opened on.
    ForeignBundle,
    /// Live, history, or the saved body does not match the requested project.
    ForeignProject,
    /// HEAD, its canonical name, or the saved envelope revision disagrees.
    SavedBasisMismatch,
    /// A control entry is not the expected regular file or directory.
    NonRegularEntry(&'static str),
    /// A directory or its HEAD entry could not be inspected.
    Io(io::Error),
    /// Reading HEAD, decoding the immutable snapshot, or validating it failed.
    Snapshot(SnapshotError),
    /// A digest declared as SHA-256 was malformed.
    InvalidSha256,
}

impl fmt::Display for RawAssetRootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForeignBundle => f.write_str("store does not match the selected bundle"),
            Self::ForeignProject => f.write_str("media root belongs to a different project"),
            Self::SavedBasisMismatch => f.write_str("saved media root does not match current HEAD"),
            Self::NonRegularEntry(entry) => write!(f, "{entry} is not a regular bundle entry"),
            Self::Io(error) => write!(f, "cannot inspect media root: {error}"),
            Self::Snapshot(error) => write!(f, "cannot resolve saved media root: {error}"),
            Self::InvalidSha256 => f.write_str("project contains an invalid SHA-256 reference"),
        }
    }
}

impl std::error::Error for RawAssetRootError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Snapshot(error) => Some(error),
            _ => None,
        }
    }
}

/// A held bundle maintenance lease.
///
/// The lease uses the same atomic `HEAD.lock` protocol as save CAS. It is
/// proof only for cooperating Synvelis bundle writers and must be checked
/// again before a destructive maintenance operation.
pub struct RawAssetMaintenanceLease {
    lock: super::HeadLock,
}

impl RawAssetMaintenanceLease {
    /// Whether the lock file still carries this lease's fencing token.
    #[must_use]
    pub fn still_ours(&self) -> bool {
        self.lock.still_ours()
    }
}

impl fmt::Debug for RawAssetMaintenanceLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawAssetMaintenanceLease")
            .finish_non_exhaustive()
    }
}

impl DirectoryBundleStore {
    /// Attempts to acquire the bundle maintenance lease without waiting or
    /// breaking an existing lock.
    ///
    /// `Ok(None)` means another writer may hold the lease. The returned
    /// guard releases the lock on drop. This lease does not make arbitrary
    /// external filesystem writers cooperate; callers must treat that
    /// possibility as an incomplete maintenance scope.
    ///
    /// # Errors
    /// [`Error::Store`] when the lock entry cannot be inspected or created.
    pub fn try_acquire_raw_asset_maintenance_lease(
        &self,
    ) -> Result<Option<RawAssetMaintenanceLease>, Error> {
        self.try_acquire_head_lock()
            .map(|lock| lock.map(|lock| RawAssetMaintenanceLease { lock }))
    }

    /// Observes Live, actual Undo/Redo, and the current durable Saved root.
    ///
    /// The caller explicitly specifies the known bundle and project. The
    /// immutable saved read is verified against the controller's last
    /// adopted HEAD and revision, including the ID in the snapshot body.
    /// Does not load the controller, read blob bytes, or change the store.
    /// This non-RT inspection cannot authorize deletion, even when all
    /// three observed roots agreed. No concurrency/ABA fence is held.
    ///
    /// # Errors
    /// Returns a typed error without any partial observation if bundle
    /// identity, live/history identity, HEAD, immutable contents or
    /// declared SHA-256 references cannot be reconciled.
    pub fn observe_project_raw_asset_roots(
        &self,
        expected_bundle: &Path,
        project_id: ProjectId,
        controller: &ProjectController,
    ) -> Result<ProjectRawAssetRootObservation, RawAssetRootError> {
        let bundle = self.root.canonicalize().map_err(RawAssetRootError::Io)?;
        let expected = expected_bundle
            .canonicalize()
            .map_err(RawAssetRootError::Io)?;
        if bundle != expected {
            return Err(RawAssetRootError::ForeignBundle);
        }
        require_directory(&bundle, "bundle")?;
        if controller.live().project_id != project_id {
            return Err(RawAssetRootError::ForeignProject);
        }
        // Resolve relative aliases once; the observation must use the same
        // bundle it reports. This is not a pin against directory replacement.
        let store = Self {
            root: bundle.clone(),
        };
        let head = read_head(&store)?;
        if head.as_deref() != controller.saved().map(|saved| saved.head.as_str()) {
            return Err(RawAssetRootError::SavedBasisMismatch);
        }

        let mut observed = ProjectRawAssetRootObservation {
            bundle,
            project_id,
            live_revision: controller.live_revision(),
            saved: None,
            sha256: BTreeMap::new(),
            other_identities: BTreeMap::new(),
        };
        observed.add(controller.live(), ProjectRawAssetRoot::Live)?;
        for history in controller.history_states() {
            observed.add(history, ProjectRawAssetRoot::History)?;
        }

        if let Some(saved) = controller.saved() {
            if snapshot_revision(&saved.head) != Some(saved.revision) {
                return Err(RawAssetRootError::SavedBasisMismatch);
            }
            let snapshots = store.snapshots_dir();
            require_directory(&snapshots, "snapshots")?;
            require_file(&snapshots.join(&saved.head), "snapshot")?;
            let fixed = SnapshotResolver::new()
                .resolve_saved(
                    &store,
                    &SnapshotLocator::Saved {
                        project_id,
                        head_ref: Some(saved.head.clone()),
                    },
                    &SnapshotCancel::new(),
                    None,
                )
                .map_err(RawAssetRootError::Snapshot)?;
            if fixed.projection.source_revision() != Some(saved.revision) {
                return Err(RawAssetRootError::SavedBasisMismatch);
            }
            observed.add(fixed.projection.project(), ProjectRawAssetRoot::Saved)?;
            observed.saved = Some(ObservedSavedAssetRoots {
                state: saved.clone(),
                envelope_digest: fixed.identity.digest,
            });
        }

        require_directory(&store.root, "bundle")?;
        if read_head(&store)? != head {
            return Err(RawAssetRootError::SavedBasisMismatch);
        }
        Ok(observed)
    }
}

impl ProjectRawAssetRootObservation {
    fn add(
        &mut self,
        project: &Project,
        root: ProjectRawAssetRoot,
    ) -> Result<(), RawAssetRootError> {
        if project.project_id != self.project_id {
            return Err(RawAssetRootError::ForeignProject);
        }
        // Playback and import replay use distinct references. Media may
        // have been retargeted since an applied import recorded its
        // original blob, so none of the three can stand in for another.
        let digests = project
            .assets
            .values()
            .map(|asset| asset.digest.as_str())
            .chain(
                project
                    .sources
                    .values()
                    .map(|source| source.content_digest.as_str()),
            )
            .chain(
                project
                    .applied_imports
                    .values()
                    .map(|applied| applied.content_hash.as_str()),
            );
        for raw in digests {
            if raw.starts_with("sha256:") {
                let digest = raw
                    .to_ascii_lowercase()
                    .parse::<ContentDigest>()
                    .map_err(|_| RawAssetRootError::InvalidSha256)?;
                self.sha256.entry(digest).or_default().insert(root);
            } else {
                self.other_identities
                    .entry(raw.to_owned())
                    .or_default()
                    .insert(root);
            }
        }
        Ok(())
    }
}

fn require_directory(path: &Path, name: &'static str) -> Result<(), RawAssetRootError> {
    if fs::symlink_metadata(path)
        .map_err(RawAssetRootError::Io)?
        .file_type()
        .is_dir()
    {
        Ok(())
    } else {
        Err(RawAssetRootError::NonRegularEntry(name))
    }
}

fn require_file(path: &Path, name: &'static str) -> Result<(), RawAssetRootError> {
    if fs::symlink_metadata(path)
        .map_err(RawAssetRootError::Io)?
        .file_type()
        .is_file()
    {
        Ok(())
    } else {
        Err(RawAssetRootError::NonRegularEntry(name))
    }
}

fn read_head(store: &DirectoryBundleStore) -> Result<Option<String>, RawAssetRootError> {
    let path = store.root.join("HEAD");
    match require_file(&path, "HEAD") {
        Ok(()) => store
            .head()
            .map_err(|error| RawAssetRootError::Snapshot(SnapshotError::Store(error)))?
            .map(Some)
            .ok_or(RawAssetRootError::SavedBasisMismatch),
        Err(RawAssetRootError::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

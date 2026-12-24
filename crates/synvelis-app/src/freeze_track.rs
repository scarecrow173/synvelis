//! Explicit first-party track freeze/adopt and verified original restoration.
//! Uses the selected local bundle, canonical writer lease, and existing
//! portable verified-buffer publication. No implicit save or alternate source.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use ruviform_io_file::{
    DurabilityEvidence, FileError, FileErrorKind,
    rooted::{FollowMode, RelativePath, RootedDir},
};
use synvelis_library::{
    BlobPublishError, CanonicalPublication, DigestAlgorithm, DirectorySync, ImportStore,
    PrincipalId, ProviderContext, PublishDurability, StagedBlobPublisher,
};
use synvelis_player::EngineConfig;
use synvelis_player::blob::{BlobSnapshotError, read_blob_snapshot};
use synvelis_player::error::ResolveError;
use synvelis_player::freeze_wav::verify_frozen_originals;
use synvelis_project::track_freeze::FrozenTrack;
use synvelis_project::{
    AssetId, ContentDigest, Error, IdGenerator, Operation, Project, ProjectOp, ProjectRevision,
    SourceId, SourceState, TrackId,
};
use synvelis_render::ExportJob;
use synvelis_render::track_freeze::{
    FreezeError, FreezeIntent, FreezeStageError, FreezeWavSnapshot,
};

use crate::SynvelisApp;
use crate::app::{LibraryImportBinding, project_mutation_gate};

/// One accepted authoring edit, distinct from engine activation or a saved
/// revision. The optional publication fact describes only a newly written
/// blob, not an existing verified reuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FreezeApplied {
    /// Track whose authoritative pre-fader binding changed.
    pub track: TrackId,
    /// Derived rooted media asset.
    pub asset: AssetId,
    /// Derived verified audio source.
    pub source: SourceId,
    /// Accepted live revision.
    pub revision: ProjectRevision,
    /// Observed publication evidence when this call created the CAS object.
    pub publication: Option<FreezePublication>,
}

/// Honest durability result for this publication, not the requested level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FreezePublication {
    /// File or file-and-directory sync actually achieved.
    pub durability: DurabilityEvidence,
    /// Directory sync unsupported/available evidence from the publisher.
    pub directory_sync: DirectorySync,
}

/// Typed refusal before a new freeze/unfreeze authoring revision.
#[derive(Debug)]
pub enum FreezeApplyError {
    /// A selected directory bundle and its canonical media root are required.
    NoLocalBundle,
    /// Transport/recording disallows this explicit operation.
    MutationUnavailable,
    /// The original cut is unsupported, changed or unreadable.
    Prepare(FreezeError),
    /// The real freeze stage, complete readback or recheck failed.
    Stage(FreezeStageError),
    /// The portable publisher did not establish a successful publication.
    Publication(BlobPublishError),
    /// The observed successful receipt did not establish even the promised file sync.
    PublicationEvidence,
    /// The derived CAS leaf could not be reopened or verified.
    Derived(BlobSnapshotError),
    /// The selected directory identity changed before the edit.
    StaleBundle,
    /// Directory identity or selection failed.
    Directory(FileError),
    /// The media-root writer lease or staging admission failed.
    MediaIo(String),
    /// Original input pins did not verify during restoration.
    Original(ResolveError),
    /// Originals that must be restored before Unfreeze.
    OriginalOffline(Vec<SourceId>),
    /// No frozen binding exists for this track.
    NotFrozen,
    /// Cancellation before the project command.
    Cancelled,
    /// Project revision/cut validation or commit failed.
    Project(Error),
}

impl From<FileError> for FreezeApplyError {
    fn from(error: FileError) -> Self {
        Self::Directory(error)
    }
}

struct Adopt<'a> {
    snapshot: &'a FreezeWavSnapshot,
    ids: &'a Cell<Option<(AssetId, SourceId)>>,
}

impl Operation for Adopt<'_> {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        let receipt = self.snapshot.receipt();
        if project.frozen_tracks.contains_key(&receipt.track) {
            return Err(Error::Validation("track already frozen".into()));
        }
        self.snapshot.validate_authoring(project)
    }

    fn apply(&self, project: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error> {
        let digest = ContentDigest::sha256(self.snapshot.as_bytes()).to_string();
        let asset = AssetId::new(ids.peek());
        apply_step(
            project,
            ids,
            &ProjectOp::RegisterAsset {
                digest: digest.clone(),
            },
        )?;
        let source = SourceId::new(ids.peek());
        apply_step(
            project,
            ids,
            &ProjectOp::RegisterSource {
                asset_id: asset,
                content_digest: digest,
            },
        )?;
        apply_step(
            project,
            ids,
            &ProjectOp::SetSourceState {
                source_id: source,
                state: SourceState::Verified,
            },
        )?;
        let binding = self.snapshot.frozen_binding(source);
        binding.validate_for(project)?;
        project.frozen_tracks.insert(binding.cut.track, binding);
        self.ids.set(Some((asset, source)));
        Ok(())
    }
}

fn apply_step(
    project: &mut Project,
    ids: &mut dyn IdGenerator,
    op: &ProjectOp,
) -> Result<(), Error> {
    op.validate(project)?;
    op.apply(project, ids)
}

struct Release {
    binding: FrozenTrack,
}

impl Operation for Release {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        if project.frozen_tracks.get(&self.binding.cut.track) != Some(&self.binding) {
            return Err(Error::Validation(
                "frozen binding changed before restoration".into(),
            ));
        }
        self.binding.validate_for(project)
    }

    fn apply(&self, project: &mut Project, _ids: &mut dyn IdGenerator) -> Result<(), Error> {
        // The ordinary verified media remains rooted by the Project; no
        // deletion or rewriting of original or derived bytes here.
        project.frozen_tracks.remove(&self.binding.cut.track);
        Ok(())
    }
}

struct Bundle {
    selected: PathBuf,
    store: ImportStore,
}

// The portable publisher is path-based. These checks constrain the selected
// bundle and refuse changed/non-directory/link namespaces, but do not claim
// the atomic held-parent guarantee of the separate strict Linux API.
fn sha_namespace(media: &RootedDir) -> Result<Option<RootedDir>, FreezeApplyError> {
    let blobs = media.open_dir(&RelativePath::new("blobs")?, FollowMode::NoFollow)?;
    match blobs.open_dir(&RelativePath::new("sha256")?, FollowMode::NoFollow) {
        Ok(dir) => Ok(Some(dir)),
        Err(error) if error.kind() == FileErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn checked_publication(
    receipt: &synvelis_library::BlobPublishReceipt,
) -> Result<FreezePublication, FreezeApplyError> {
    match (receipt.durability, receipt.directory_sync) {
        (DurabilityEvidence::FileAndDirectorySynced, DirectorySync::Supported)
        | (DurabilityEvidence::FileSynced, DirectorySync::Unsupported) => Ok(FreezePublication {
            durability: receipt.durability,
            directory_sync: receipt.directory_sync,
        }),
        _ => Err(FreezeApplyError::PublicationEvidence),
    }
}

fn readback_snapshot(
    media: &Path,
    digest: ContentDigest,
    expected: &[u8],
    job: &ExportJob,
) -> Result<(), FreezeApplyError> {
    let (bytes, strong) = read_blob_snapshot(media, &digest.to_string(), expected.len(), &|| {
        job.cancel.is_cancelled()
    })
    .map_err(FreezeApplyError::Derived)?;
    if strong != digest || bytes != expected {
        return Err(FreezeApplyError::Derived(BlobSnapshotError::Resolve(
            ResolveError::Corrupt {
                detail: "freeze CAS bytes differ from the independently verified stage".into(),
            },
        )));
    }
    Ok(())
}

fn publish_snapshot(
    bundle: &Bundle,
    snapshot: &FreezeWavSnapshot,
    job: &ExportJob,
) -> Result<(CanonicalPublication, Option<FreezePublication>), FreezeApplyError> {
    let media = bundle.store.media_root();
    let digest = ContentDigest::sha256(snapshot.as_bytes());
    // The continuous guard exists before a canonical object write and
    // outlives the caller's successful CAS (or any refusal).
    let publication_guard = CanonicalPublication::acquire(media)
        .map_err(|error| FreezeApplyError::MediaIo(error.to_string()))?;
    let publication = match readback_snapshot(media, digest, snapshot.as_bytes(), job) {
        Err(FreezeApplyError::Derived(BlobSnapshotError::Resolve(
            ResolveError::MissingMedia { .. },
        ))) => {
            if job.cancel.is_cancelled() {
                return Err(FreezeApplyError::Cancelled);
            }
            let expected =
                synvelis_library::ContentDigest::new(DigestAlgorithm::Sha256, digest.as_bytes());
            let destination = bundle.store.blob_path(&expected);
            let mut context = ProviderContext::new(
                PrincipalId::new("track-freeze")
                    .map_err(|error| FreezeApplyError::MediaIo(error.to_string()))?,
            );
            context.limits.max_bytes = snapshot.receipt().byte_len;
            // The immutable buffer is bounded. The actual ExportJob token
            // is rechecked after the publisher returns, before any edit. A
            // cancelled operation may leave a verified unreferenced blob.
            let receipt = StagedBlobPublisher
                .publish_verified_buffer(
                    snapshot.as_bytes(),
                    &expected,
                    &destination,
                    PublishDurability::FileAndDirectorySync,
                    &context,
                )
                .map_err(FreezeApplyError::Publication)?;
            Some(checked_publication(&receipt)?)
        }
        result => {
            result?;
            None
        }
    };
    Ok((publication_guard, publication))
}

impl SynvelisApp {
    fn freeze_bundle(&self) -> Result<Bundle, FreezeApplyError> {
        let LibraryImportBinding::LocalBundle(Some(ports)) = &self.library_import else {
            return Err(FreezeApplyError::NoLocalBundle);
        };
        let root = self
            .bundle_path
            .as_deref()
            .ok_or(FreezeApplyError::NoLocalBundle)?;
        Ok(Bundle {
            selected: PathBuf::from(root),
            store: ports.store.clone(),
        })
    }

    /// Render, independently verify and explicitly adopt a closed first-party
    /// track cut. The entire Project change is one command; a previously
    /// valid blob may be reused without an invented durability result.
    ///
    /// # Errors
    /// Unsupported cut/geometry, original or derived integrity failure,
    /// cancellation, changed bundle, failed publication or stale
    /// revision. No Project edit on refusal; a published but unadopted blob
    /// can remain for normal orphan collection.
    ///
    /// # Panics
    /// Internal invariant only: if the session reports a successful commit
    /// without executing the adoption operation that records both minted IDs.
    pub fn freeze_track(
        &mut self,
        track: TrackId,
        engine: EngineConfig,
        job: &ExportJob,
    ) -> Result<FreezeApplied, FreezeApplyError> {
        if self.recorder.active() {
            return Err(FreezeApplyError::MutationUnavailable);
        }
        project_mutation_gate(self.workspace.session(), "freezing a track")
            .map_err(|_| FreezeApplyError::MutationUnavailable)?;
        let bundle = self.freeze_bundle()?;
        let controller = self.workspace.session().controller();
        let media = bundle.store.media_root();
        let intent =
            FreezeIntent::prepare(controller, media.to_path_buf(), track, engine, &job.cancel)
                .map_err(FreezeApplyError::Prepare)?;
        let root = RootedDir::open(&bundle.selected)?;
        let expected_media = root.open_dir(&RelativePath::new("media")?, FollowMode::NoFollow)?;
        if RootedDir::open(media)?.dir_identity()? != expected_media.dir_identity()? {
            return Err(FreezeApplyError::StaleBundle);
        }
        let existing_sha = sha_namespace(&expected_media)?;
        std::fs::create_dir_all(bundle.store.staging_root())
            .map_err(|error| FreezeApplyError::MediaIo(error.to_string()))?;
        let mut stage = intent
            .stage_wav(
                &bundle.store.staging_root().join("track-freeze.wav"),
                &job.cancel,
            )
            .map_err(FreezeApplyError::Stage)?;
        let snapshot = stage
            .detach_for(controller, u64::MAX, &job.cancel)
            .map_err(FreezeApplyError::Stage)?;
        let digest = ContentDigest::sha256(snapshot.as_bytes());

        let (publication_guard, publication) = publish_snapshot(&bundle, &snapshot, job)?;
        stage
            .verify_for(self.workspace.session().controller(), &job.cancel)
            .map_err(FreezeApplyError::Stage)?;
        let current_root = RootedDir::open(&bundle.selected)?;
        if current_root.dir_identity()? != root.dir_identity()?
            || RootedDir::open(media)?.dir_identity()? != expected_media.dir_identity()?
            || !publication_guard.covers_media_root(media)
        {
            return Err(FreezeApplyError::StaleBundle);
        }
        let final_sha = sha_namespace(&expected_media)?.ok_or(FreezeApplyError::StaleBundle)?;
        let final_identity = final_sha.dir_identity()?;
        if let Some(existing_sha) = &existing_sha
            && existing_sha.dir_identity()? != final_identity
        {
            return Err(FreezeApplyError::StaleBundle);
        }
        if RootedDir::open(&bundle.store.blob_dir().join("sha256"))?.dir_identity()?
            != final_identity
        {
            return Err(FreezeApplyError::StaleBundle);
        }
        readback_snapshot(media, digest, snapshot.as_bytes(), job)?;
        if sha_namespace(&expected_media)?
            .ok_or(FreezeApplyError::StaleBundle)?
            .dir_identity()?
            != final_identity
        {
            return Err(FreezeApplyError::StaleBundle);
        }
        project_mutation_gate(self.workspace.session(), "adopting a freeze")
            .map_err(|_| FreezeApplyError::MutationUnavailable)?;
        if job.cancel.is_cancelled() {
            return Err(FreezeApplyError::Cancelled);
        }
        let ids = Cell::new(None);
        let revision = self
            .workspace
            .session_mut()
            .apply(
                Adopt {
                    snapshot: &snapshot,
                    ids: &ids,
                },
                intent.revision(),
            )
            .map_err(FreezeApplyError::Project)?;
        let (asset, source) = ids
            .get()
            .expect("successful freeze adoption records both IDs");
        // Keep the guard across project publication and engine notification.
        drop(publication_guard);
        Ok(FreezeApplied {
            track,
            asset,
            source,
            revision,
            publication,
        })
    }

    /// Explicitly restore the original authored playback only after the
    /// original content pins are reverified. A missing derived artifact
    /// does not prevent recovering verified originals.
    ///
    /// # Errors
    /// Stale/not-frozen Project, active transport/recording, missing/changed
    /// original metadata or bytes, cancellation/commit refusal. No new
    /// revision or undo entry on failure.
    pub fn unfreeze_track(
        &mut self,
        track: TrackId,
        job: &ExportJob,
    ) -> Result<ProjectRevision, FreezeApplyError> {
        if self.recorder.active() {
            return Err(FreezeApplyError::MutationUnavailable);
        }
        project_mutation_gate(self.workspace.session(), "restoring a frozen track")
            .map_err(|_| FreezeApplyError::MutationUnavailable)?;
        let bundle = self.freeze_bundle()?;
        let session = self.workspace.session();
        let binding = session
            .project()
            .frozen_tracks
            .get(&track)
            .ok_or(FreezeApplyError::NotFrozen)?
            .clone();
        let revision = session.revision();
        let missing = verify_frozen_originals(
            session.project(),
            &binding,
            bundle.store.media_root(),
            &job.cancel,
        )
        .map_err(FreezeApplyError::Original)?;
        if !missing.is_empty() {
            return Err(FreezeApplyError::OriginalOffline(missing));
        }
        if job.cancel.is_cancelled() {
            return Err(FreezeApplyError::Cancelled);
        }
        self.workspace
            .session_mut()
            .apply(Release { binding }, revision)
            .map_err(FreezeApplyError::Project)
    }
}

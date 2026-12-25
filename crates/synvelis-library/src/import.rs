//! Streaming verified import (ALIB-02, Synvelis #86).
//!
//! Imports a [`PinnedAssetRef`] from any [`AssetProvider`] into the
//! project's SHA-256 blob namespace with bounded memory:
//!
//! ```text
//! Started → Staged → Verified → Published → Committed
//! ```
//!
//! - **Staging** streams provider bytes into
//!   `<staging_root>/import-<id>/source.bin` while measuring SHA-256
//!   and byte length — never a whole-file `Vec`.
//! - **Verify** re-reads the staged file and re-measures, catching
//!   staging drift before anything is published.
//! - **Published** lands the bytes at
//!   `<media_root>/blobs/sha256/<64hex>` through the [`BlobPublisher`]
//!   port (`ruviform_io_file`'s `StagedFile`/`SealedFile` pipeline in
//!   production). Existing blobs are re-verified and reused; a
//!   digest-mismatched occupant is an [`ImportError::IntegrityMismatch`],
//!   never an overwrite.
//! - **Committed** applies [`CommitVerifiedImport`] — one atomic
//!   `Operation` registering asset + source + applied-import receipt
//!   (+ optional clip) at the manifest-persisted
//!   `expected_project_revision`. A stale revision is a typed
//!   [`ImportError::StaleRevision`]; the only resolution is an
//!   explicit [`rebase_import`].
//!
//! Idempotency authority is `project.applied_imports`: same
//! `ImportId` + same content replays to the same receipt
//! (`reused = true`); same `ImportId` + different content is
//! [`ImportError::IntegrityConflict`]. Crash recovery is driven by
//! the durable [`ImportManifest`]; [`inspect_imports`] and
//! [`rebase_import`] are the explicit recovery surface.
//! The legacy [`gc_orphans`] entry refuses to reclaim without
//! complete roots and a writer lease. `CommittedLive` (live revision) is never reported as
//! `SavedRevision`/`HEAD` — saving stays the caller's
//! `ProjectController::save` concern.
//!
//! The committed [`Source`] state is `Imported`: this pipeline
//! verifies *byte integrity* (SHA-256 + length, staged readback,
//! published-blob re-verify), not media decodability — advancing
//! `SourceState` is a consumer's `SetSourceState` responsibility.
//!
//! Everything here is blocking, non-RT worker code: no Tokio, no
//! callbacks into real-time threads.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use ruviform_io_file::{
    Durability, DurabilityEvidence, PublishEffect, PublishFailureKind, PublishMode, PublishOptions,
    PublishPhase, StagedFile, rooted::RootedDir,
};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use synvelis_project::{
    AppliedImport, Asset, AssetId, Clip, ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command,
    DirectoryBundleStore, IdGenerator, ImportId, LaneId, Operation, Project, ProjectController,
    ProjectId, ProjectRevision, RecordingSessionId, Source, SourceId, SourceState, TrackId,
    store::raw_asset_roots::{ProjectRawAssetRoot, RawAssetMaintenanceLease},
};

use crate::context::ProviderContext;
use crate::digest::stream_digest;
use crate::error::{ProviderError, ProviderErrorKind};
use crate::project::{LocalBlobDir, ProjectBlobStore};
use crate::provider::AssetProvider;
use crate::refs::{ContentDigest, DigestAlgorithm, ObjectIdentity, PinnedAssetRef};

/// Staging copy chunk size — matches the digest pipeline's bound.
const COPY_CHUNK: usize = 1 << 16;

/// Manifest file name inside each `import-<id>/` staging directory.
const MANIFEST_NAME: &str = "import-manifest.json";

/// Permanent lock inode coordinating verified-import writers with explicit
/// orphan collection. The file itself is never a blob or job manifest.
const IMPORT_WRITE_GUARD_NAME: &str = ".synvelis-import-write.guard";

/// Current manifest format version.
const MANIFEST_FORMAT: u32 = 1;

/// SHA-256 of the empty byte string — the only digest consistent with
/// a measured zero byte length.
const EMPTY_SHA256_HEX: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// Where an imported clip should land — recorded in the intent and
/// enforced atomically at commit time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportTarget {
    /// Track the lane must belong to. A lane owned by a different
    /// track is rejected — cross-track misplacement cannot commit.
    pub track_id: TrackId,
    /// Lane receiving the clip.
    pub lane_id: LaneId,
    /// Timeline placement (anchor + extent).
    pub placement: ClipPlacement,
    /// Source read window and project→source mapping.
    pub playback: ClipPlayback,
}

/// One verified-import request.
///
/// `import_id` is the idempotency key: replaying the same intent
/// converges to the same receipt; reusing the id for different
/// content is an integrity conflict. `expected_project_revision` is
/// captured into the manifest at import start and is the *only*
/// revision the commit may use — it is never silently replaced by
/// the live revision.
#[derive(Clone, Debug)]
pub struct ImportIntent {
    /// Idempotency identity (project `ImportId`).
    pub import_id: ImportId,
    /// Project revision the commit expects.
    pub expected_project_revision: ProjectRevision,
    /// The pinned provider asset to import.
    pub source: PinnedAssetRef,
    /// Optional clip placement committed atomically with the
    /// asset/source registration.
    pub target: Option<ImportTarget>,
}

/// Pipeline stage persisted in the manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImportStage {
    /// Manifest reserved; source bytes not yet fully staged.
    Started,
    /// `source.bin` complete; SHA-256 + byte length measured.
    Staged,
    /// Staged bytes re-verified by readback (digest + size).
    Verified,
    /// Immutable blob published (or confirmed reused) under the
    /// SHA-256 namespace.
    Published,
    /// Live project commit applied.
    Committed,
}

/// How the verified blob landed in the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlobMaterialization {
    /// The blob was written and published during this import.
    Created,
    /// An identical-digest blob already satisfied the store.
    Reused,
}

/// Directory-sync outcome recorded on a publish — honest capability
/// evidence, never inferred from the request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DirectorySync {
    /// File+directory sync requested and completed.
    Supported,
    /// Directory sync unsupported on this platform; file sync still
    /// applied. Recorded, never reported as "not published".
    Unsupported,
    /// Only file sync was requested.
    NotRequested,
    /// Directory sync failed after the file was published.
    Failed,
    /// Publish outcome was indeterminate — directory-sync state is
    /// unknowable and was not proven.
    Unknown,
}

/// Durable per-import job state at
/// `<staging_root>/import-<id>/import-manifest.json`.
///
/// Written atomically at every stage transition; a crash at any
/// point resumes from the last recorded stage. Unknown fields are
/// rejected: additive manifest changes must advance `format_version`
/// rather than being silently dropped at this integrity boundary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportManifest {
    /// Manifest format version.
    pub format_version: u32,
    /// Idempotency identity.
    pub import_id: ImportId,
    /// Reserved asset identity (drawn before any commit attempt).
    pub asset_id: AssetId,
    /// Reserved source identity.
    pub source_id: SourceId,
    /// Reserved clip identity when [`ImportIntent::target`] is set.
    pub clip_id: Option<ClipId>,
    /// Revision expectation captured at import start.
    pub expected_project_revision: ProjectRevision,
    /// The pin being imported — needed to resume the fetch.
    pub source: PinnedAssetRef,
    /// Optional clip target.
    pub target: Option<ImportTarget>,
    /// Measured content identity — `None` until staging completes.
    pub content_digest: Option<ContentDigest>,
    /// Measured byte length.
    pub byte_len: u64,
    /// Pipeline stage reached.
    pub stage: ImportStage,
    /// An indeterminate publish was observed (reconciled by stat).
    pub publish_indeterminate: bool,
    /// How the blob materialized, once published.
    pub materialized: Option<BlobMaterialization>,
    /// Achieved durability evidence label (never the request).
    pub durability: Option<String>,
    /// Directory-sync evidence.
    pub directory_sync: Option<DirectorySync>,
}

/// Filesystem layout for verified imports.
///
/// `staging_root` holds resumable `import-<id>/` job directories;
/// `media_root` holds the `blobs/` object store the
/// [`crate::LocalBlobDir`] read port is bound to.
#[derive(Clone, Debug)]
pub struct ImportStore {
    staging_root: PathBuf,
    media_root: PathBuf,
}

impl ImportStore {
    /// A store over `staging_root` + `media_root`.
    #[must_use]
    pub fn new(staging_root: impl Into<PathBuf>, media_root: impl Into<PathBuf>) -> Self {
        Self {
            staging_root: staging_root.into(),
            media_root: media_root.into(),
        }
    }

    /// The staging root.
    #[must_use]
    pub fn staging_root(&self) -> &Path {
        &self.staging_root
    }

    /// The media root.
    #[must_use]
    pub fn media_root(&self) -> &Path {
        &self.media_root
    }

    /// `<staging_root>/import-<32hex>/` for `import_id`.
    #[must_use]
    pub fn staging_dir(&self, import_id: ImportId) -> PathBuf {
        self.staging_root
            .join(format!("import-{:032x}", import_id.raw()))
    }

    /// `<media_root>/blobs` — the [`crate::LocalBlobDir`] root.
    #[must_use]
    pub fn blob_dir(&self) -> PathBuf {
        self.media_root.join("blobs")
    }

    /// `<media_root>/blobs/<alg>/<hex>` — the algorithm-namespaced
    /// blob path. SHA-256 is the only algorithm today, so this is
    /// `blobs/sha256/<64hex>`.
    #[must_use]
    pub fn blob_path(&self, digest: &ContentDigest) -> PathBuf {
        self.blob_dir()
            .join(digest.algorithm().tag())
            .join(digest.hex())
    }

    /// The [`ObjectIdentity`] under which `digest` resolves through
    /// [`crate::LocalBlobDir`] — the `"sha256:<hex>"` tagged form.
    ///
    /// # Panics
    /// Never in practice — a digest's display form is never empty.
    #[must_use]
    pub fn blob_identity(&self, digest: &ContentDigest) -> ObjectIdentity {
        ObjectIdentity::new(digest.to_string()).expect("digest display is non-empty")
    }
}

fn open_blob_write_guard(media_root: &Path) -> io::Result<File> {
    fs::create_dir_all(media_root)?;
    let path = media_root.join(IMPORT_WRITE_GUARD_NAME);
    if let Ok(metadata) = fs::symlink_metadata(&path)
        && !metadata.file_type().is_file()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "import write guard {} is not a regular file",
                path.display()
            ),
        ));
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
}

/// Shared writer lease over one media root's SHA-256 blob namespace.
///
/// Explicit orphan collection takes the complementary exclusive lock on
/// the same permanent inode, so holding this lease from before a blob
/// publish/adopt operation until its commit boundary prevents a concurrent
/// sweep from classifying the not-yet-rooted bytes as orphaned. The lease is
/// deliberately non-cloneable: the commit boundary must consume the same
/// ownership token the publisher borrowed, making an accidentally dropped
/// writer lease visible to the caller instead of silent.
pub struct BlobWriteLease {
    _guard: File,
    media_root: PathBuf,
}

impl fmt::Debug for BlobWriteLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlobWriteLease")
            .field("media_root", &self.media_root)
            .finish_non_exhaustive()
    }
}

impl BlobWriteLease {
    /// Acquire a shared writer lease for `media_root`, creating the root
    /// when needed. The caller is responsible for acquiring this before
    /// publish/adopt starts and keeping it alive through commit completion.
    ///
    /// # Errors
    /// Media-root or guard creation/opening/locking failure, including a
    /// non-regular-file guard occupant.
    pub fn acquire(media_root: &Path) -> io::Result<Self> {
        Self::acquire_inner(media_root, false).map(|(lease, _)| lease)
    }

    // Canonical recording publication also retains a directory-object
    // witness from lease acquisition. Ordinary generic leases do not
    // depend on the availability of the rooted-directory backend.
    fn acquire_inner(
        media_root: &Path,
        retain_root: bool,
    ) -> io::Result<(Self, Option<RootedDir>)> {
        fs::create_dir_all(media_root)?;
        let canonical_root = fs::canonicalize(media_root)?;
        let root = if retain_root {
            RootedDir::open(&canonical_root).ok()
        } else {
            None
        };
        let guard = open_blob_write_guard(&canonical_root)?;
        guard.lock_shared()?;
        let root = root.filter(|root| same_directory(root, &canonical_root));
        Ok((
            Self {
                _guard: guard,
                media_root: canonical_root,
            },
            root,
        ))
    }

    /// Canonical media root covered by this lease.
    #[must_use]
    pub fn media_root(&self) -> &Path {
        &self.media_root
    }

    /// Whether this lease covers `media_root` after canonicalization.
    #[must_use]
    pub fn covers_media_root(&self, media_root: &Path) -> bool {
        fs::canonicalize(media_root).is_ok_and(|path| path == self.media_root)
    }
}

// Compare actual live directory objects, not just their path strings.
fn same_directory(expected: &RootedDir, current: &Path) -> bool {
    let Ok(current) = RootedDir::open(current) else {
        return false;
    };
    let (Ok(expected), Ok(observed)) = (expected.dir_identity(), current.dir_identity()) else {
        return false;
    };
    expected == observed
}

/// A recording-specific scope established by observing the published
/// bytes under the same live lease. Session IDs alone are insufficient
/// because independent project/staging stores can allocate identical IDs.
struct RecordingPublicationBinding {
    session_id: RecordingSessionId,
    session_dir: PathBuf,
    session_scope: RootedDir,
    sha_namespace: Option<RootedDir>,
    streams: BTreeMap<u16, (String, String)>,
}

/// Capability keeping one media root's writer lease alive across a
/// canonical blob publication and its commit. A fresh capability carries
/// no recording publication evidence. Recording publication additionally
/// binds its checked SHA-256 media to the exact session and stream
/// identities; the generic lease-only users keep their existing contract.
/// The capability is non-cloneable and never exposes its lease by value.
pub struct CanonicalPublication {
    write_lease: BlobWriteLease,
    recording_root: Option<RootedDir>,
    recording: Option<RecordingPublicationBinding>,
}

impl fmt::Debug for CanonicalPublication {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CanonicalPublication")
            .field("media_root", &self.write_lease.media_root())
            .finish_non_exhaustive()
    }
}

impl CanonicalPublication {
    /// Acquire the writer lease backing a canonical publication. This is
    /// the publish-time primitive: it must be called before the first
    /// write of the publication it will cover, and the returned object
    /// must outlive every commit of that publication.
    ///
    /// # Errors
    /// Same as [`BlobWriteLease::acquire`].
    pub fn acquire(media_root: &Path) -> io::Result<Self> {
        let (write_lease, recording_root) = BlobWriteLease::acquire_inner(media_root, true)?;
        Ok(Self {
            write_lease,
            recording_root,
            recording: None,
        })
    }

    /// Bind a recording publication to the successful, observed media.
    ///
    /// Each entry is (stream index, canonical SHA-256 digest, raw digest,
    /// canonical byte length). Check the actual bytes through the
    /// lease's media root; never accept a report of success alone.
    /// Called once after the publisher has completed its session's
    /// publish/reuse pass. A later explicit re-publication creates a
    /// new capability; neither a failed bind nor a fresh lease attests
    /// a recording. No persistent schema is changed. Non-RT.
    ///
    /// # Errors
    /// An already-bound capability, duplicate stream, invalid content
    /// identity, missing or replaced media/staging directory, or failed
    /// blob verification.
    pub fn bind_recorded_media<'a>(
        &mut self,
        session_id: RecordingSessionId,
        session_dir: &Path,
        streams: impl IntoIterator<Item = (u16, &'a str, &'a str, u64)>,
        cx: &ProviderContext,
    ) -> Result<(), ImportError> {
        if self.recording.is_some() {
            return Err(ImportError::Corrupt {
                detail: "recording publication is already bound".into(),
            });
        }
        let session_dir = fs::canonicalize(session_dir)
            .map_err(|e| io_import("canonicalize recording session directory", e))?;
        let session_scope = RootedDir::open(&session_dir).map_err(|e| ImportError::Corrupt {
            detail: format!("identify recording session directory: {e}"),
        })?;
        let observed_root = self
            .recording_root
            .as_ref()
            .filter(|root| same_directory(root, self.media_root()))
            .ok_or_else(|| ImportError::Corrupt {
                detail: "recording publication media root no longer matches its lease".into(),
            })?;
        let mut streams = streams.into_iter().peekable();
        let sha_path = self.media_root().join("blobs").join("sha256");
        // A skipped/legacy stream set may have no canonical namespace at
        // all. Retain a witness only for actual SHA-256 publication.
        let sha_namespace = if streams.peek().is_some() {
            Some(
                RootedDir::open(&sha_path).map_err(|e| ImportError::Corrupt {
                    detail: format!("identify recording SHA-256 namespace: {e}"),
                })?,
            )
        } else {
            None
        };
        let store = LocalBlobDir::new(self.media_root().join("blobs"));
        let mut verified = BTreeMap::new();
        for (index, sha256, raw, len) in streams {
            if raw.is_empty() || verified.contains_key(&index) {
                return Err(ImportError::Corrupt {
                    detail: format!("invalid or repeated recording stream {index}"),
                });
            }
            let digest = ContentDigest::parse(sha256)?;
            let identity = ObjectIdentity::new(digest.to_string())?;
            verify_existing_blob(&store, &identity, &digest, len, cx)?;
            verified.insert(index, (sha256.to_owned(), raw.to_owned()));
        }
        if !same_directory(observed_root, self.media_root())
            || !same_directory(&session_scope, &session_dir)
            || sha_namespace
                .as_ref()
                .is_some_and(|scope| !same_directory(scope, &sha_path))
        {
            return Err(ImportError::Corrupt {
                detail: "recording publication directory changed during binding".into(),
            });
        }
        self.recording = Some(RecordingPublicationBinding {
            session_id,
            session_dir,
            session_scope,
            sha_namespace,
            streams: verified,
        });
        Ok(())
    }

    /// Whether all requested streams are attested by this recording
    /// publication, under its original live writer lease. Matching
    /// bytes alone are insufficient: the session, staging directory,
    /// stream index and raw provenance must also agree.
    ///
    /// This proves the media root that the capability actually observed,
    /// not a separate project root selected outside this API. Non-RT.
    #[must_use]
    pub fn covers_recorded_media<'a>(
        &self,
        session_id: RecordingSessionId,
        session_dir: &Path,
        streams: impl IntoIterator<Item = (u16, &'a str, Option<&'a str>)>,
    ) -> bool {
        self.recording.as_ref().is_some_and(|binding| {
            binding.session_id == session_id
                && self.covers_media_root(self.media_root())
                && fs::canonicalize(session_dir).is_ok_and(|path| {
                    path == binding.session_dir && same_directory(&binding.session_scope, &path)
                })
                && binding.sha_namespace.as_ref().is_none_or(|scope| {
                    same_directory(scope, &self.media_root().join("blobs").join("sha256"))
                })
                && streams.into_iter().all(|(index, digest, raw)| {
                    binding
                        .streams
                        .get(&index)
                        .is_some_and(|(d, r)| d == digest && Some(r.as_str()) == raw)
                })
        })
    }

    /// The continuous writer lease. Shared borrows only — the lease
    /// itself never leaves the capability.
    #[must_use]
    pub fn write_lease(&self) -> &BlobWriteLease {
        &self.write_lease
    }

    /// Canonical media root covered by this publication.
    #[must_use]
    pub fn media_root(&self) -> &Path {
        self.write_lease.media_root()
    }

    /// Whether this publication covers `media_root` after canonicalization.
    /// Bound recording evidence also requires the original directory object.
    #[must_use]
    pub fn covers_media_root(&self, media_root: &Path) -> bool {
        self.write_lease.covers_media_root(media_root)
            && (self.recording.is_none()
                || self
                    .recording_root
                    .as_ref()
                    .is_some_and(|root| same_directory(root, media_root)))
    }
}

/// Commit a prepared SMPTE SMF while borrowing the canonical-publication
/// capability for the commit duration. This thin ownership boundary
/// exists in the media-root-owning crate because
/// [`synvelis_project::smf::native_import::commit_smpte_smf`] is
/// deliberately storage-agnostic and cannot name the capability type
/// without inverting the crate dependency. The capability is not
/// interpreted here; the borrow keeps its writer lease alive through
/// commit completion (success or failure), and the caller keeps
/// continuity across retries by holding the same object.
///
/// # Errors
/// Same as [`synvelis_project::smf::native_import::commit_smpte_smf`].
pub fn commit_smpte_smf_with_canonical_publication(
    controller: &mut ProjectController,
    resolver: &synvelis_project::SnapshotResolver,
    plan: &synvelis_project::smf::native_import::NativeSmfProjectPlan,
    read_back: &[u8],
    cancel: &synvelis_project::SnapshotCancel,
    publication: &CanonicalPublication,
) -> Result<
    synvelis_project::smf::native_import::SmpteSmfCommit,
    synvelis_project::smf::native_import::SmpteSmfCommitError,
> {
    let _write_lease = publication.write_lease();
    synvelis_project::smf::native_import::commit_smpte_smf(
        controller, resolver, plan, read_back, cancel,
    )
}

fn open_import_write_guard(store: &ImportStore) -> Result<File, ImportError> {
    open_blob_write_guard(store.media_root()).map_err(|e| io_import("open import write guard", e))
}

fn lock_import_write_shared(store: &ImportStore) -> Result<BlobWriteLease, ImportError> {
    BlobWriteLease::acquire(store.media_root())
        .map_err(|e| io_import("acquire shared import write lease", e))
}

fn try_lock_import_write_exclusive(store: &ImportStore) -> Result<Option<File>, ImportError> {
    let guard = open_import_write_guard(store)?;
    match guard.try_lock() {
        Ok(()) => Ok(Some(guard)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => {
            Err(io_import("acquire exclusive import write lease", error))
        }
    }
}

/// Durability level requested of a blob publish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishDurability {
    /// File contents synced before the atomic rename.
    FileSync,
    /// File sync plus post-publish directory sync where supported.
    FileAndDirectorySync,
}

/// What a successful blob publish achieved — the *observed* evidence,
/// never the requested level.
#[derive(Clone, Debug)]
pub struct BlobPublishReceipt {
    /// The published destination.
    pub destination: PathBuf,
    /// Sync work actually observed to succeed.
    pub durability: DurabilityEvidence,
    /// Directory-sync capability/failure evidence.
    pub directory_sync: DirectorySync,
}

/// A failed publish preserving the honest
/// not-published / published / indeterminate trichotomy.
#[derive(Clone, Debug)]
pub struct BlobPublishFailure {
    /// Failure class.
    pub kind: PublishFailureKind,
    /// Pipeline stage that failed.
    pub phase: PublishPhase,
    /// What the publish did to the destination.
    pub effect: PublishEffect,
    /// Sync evidence achieved before the failure.
    pub durability: DurabilityEvidence,
    /// Directory-sync evidence.
    pub directory_sync: DirectorySync,
    /// Human-readable diagnostic.
    pub detail: String,
}

/// Publish-path error.
#[derive(Debug)]
pub enum BlobPublishError {
    /// Classified publish failure.
    Publish(BlobPublishFailure),
    /// Cooperative cancel/deadline/budget during the copy.
    Interrupted(ProviderError),
    /// Unclassified I/O (temp create, source open, parent mkdir).
    Io(std::io::Error),
    /// The staged source did not match the expected digest/length —
    /// verified bytes drifted between verify and publish.
    IntegrityMismatch(String),
}

/// Write-side port for the SHA-256 blob namespace.
///
/// Implementations stream the *verified* file at `staged_source`
/// through the platform's atomic-publish primitive, re-checking
/// `expected`/`expected_len` while copying. The production adapter is
/// [`StagedBlobPublisher`]; fault-injecting doubles return scripted
/// [`BlobPublishError`]s — they prove classification, never real
/// durability.
pub trait BlobPublisher: Send + Sync {
    /// Publishes the verified file at `staged_source` to
    /// `destination` atomically at the requested durability.
    ///
    /// # Errors
    /// [`BlobPublishError`] — classified per stage; an
    /// [`PublishEffect::Indeterminate`] effect means the destination
    /// state is unknowable and must be reconciled by the caller.
    fn publish(
        &self,
        staged_source: &Path,
        expected: &ContentDigest,
        expected_len: u64,
        destination: &Path,
        durability: PublishDurability,
        cx: &ProviderContext,
    ) -> Result<BlobPublishReceipt, BlobPublishError>;
}

fn io_err(op: &'static str, e: impl std::fmt::Display) -> BlobPublishError {
    BlobPublishError::Io(std::io::Error::other(format!("{op}: {e}")))
}

/// Production [`BlobPublisher`] over `ruviform_io_file`'s
/// `StagedFile`/`SealedFile` type-state pipeline.
///
/// Publish mode is always [`PublishMode::CreateNew`] — a
/// content-addressed blob is never overwritten; an existing
/// destination surfaces as `DestinationExists`/`NotPublished` and the
/// pipeline's reuse path re-verifies instead.
#[derive(Copy, Clone, Debug, Default)]
pub struct StagedBlobPublisher;

impl StagedBlobPublisher {
    /// Publish an already owned, bounded, immutable byte buffer through the
    /// same independently verified [`PublishMode::CreateNew`] pipeline as
    /// staged-file import.
    ///
    /// The caller supplies a digest it has already certified. The operation
    /// grants neither a project reference nor an artifact/cache lease.
    /// A successful result may remain an unreferenced blob if a later
    /// project command cannot commit. This operation is non-RT.
    ///
    /// This finite entry accepts at most eight MiB, or the provider limit
    /// when smaller. Its slice cannot grow while read; a refused digest,
    /// empty input, preflight interruption or over-budget request creates no directory.
    ///
    /// # Errors
    /// [`BlobPublishError`] for disallowed input, cancellation, durability
    /// failure, or a pre-existing destination (never replaced).
    pub fn publish_verified_buffer(
        &self,
        bytes: &[u8],
        expected: &ContentDigest,
        destination: &Path,
        durability: PublishDurability,
        cx: &ProviderContext,
    ) -> Result<BlobPublishReceipt, BlobPublishError> {
        // Deliberate cap for the already-in-memory entry point. File-based
        // imports continue using their own streaming contract.
        const MAX_BUFFER_BYTES: u64 = 8 * 1024 * 1024;
        cx.check_interrupts()
            .map_err(BlobPublishError::Interrupted)?;
        let limit = MAX_BUFFER_BYTES.min(cx.limits.max_bytes);
        let len = u64::try_from(bytes.len())
            .ok()
            .filter(|len| *len <= limit)
            .ok_or_else(|| {
                BlobPublishError::Interrupted(ProviderError::new(
                    ProviderErrorKind::BudgetExceeded,
                    "verified buffer exceeds publication byte cap",
                ))
            })?;
        if len == 0 {
            return Err(BlobPublishError::IntegrityMismatch(
                "empty verified buffer".into(),
            ));
        }
        let actual = ContentDigest::new(DigestAlgorithm::Sha256, &sha2::Sha256::digest(bytes));
        if actual != *expected {
            return Err(BlobPublishError::IntegrityMismatch(format!(
                "verified buffer digest {actual} does not match {expected}"
            )));
        }
        cx.check_interrupts()
            .map_err(BlobPublishError::Interrupted)?;
        // Each attempt reads the same immutable slice from offset zero.
        Self::publish_at_level(destination, durability, |level| {
            let mut input = bytes;
            Self::publish_reader(&mut input, expected, len, destination, level, cx)
        })
    }

    fn publish_reader(
        input: &mut dyn Read,
        expected: &ContentDigest,
        expected_len: u64,
        destination: &Path,
        level: PublishDurability,
        cx: &ProviderContext,
    ) -> Result<BlobPublishReceipt, BlobPublishError> {
        let mut staged =
            StagedFile::create(destination).map_err(|e| io_err("create staged file", e))?;
        let mut hasher = sha2::Sha256::new();
        let mut buf = vec![0u8; COPY_CHUNK];
        let mut total = 0u64;
        loop {
            cx.check_interrupts()
                .map_err(BlobPublishError::Interrupted)?;
            let n = input
                .read(&mut buf)
                .map_err(|e| io_err("read staged source", e))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            hasher.update(&buf[..n]);
            staged
                .write_all(&buf[..n])
                .map_err(|e| io_err("write staged file", e))?;
        }
        staged.flush().map_err(|e| io_err("flush staged file", e))?;
        // Integrity gate before sealing: the staged source must still
        // measure exactly the verified digest/length.
        let measured = ContentDigest::new(DigestAlgorithm::Sha256, &hasher.finalize());
        if total != expected_len || measured != *expected {
            let _ = staged.abort();
            return Err(BlobPublishError::IntegrityMismatch(format!(
                "staged source drifted: {measured}/{total}B != expected {expected}/{expected_len}B"
            )));
        }
        let mut sealed = staged.seal();
        // Readback verify: the publish temp must carry the same bytes.
        let readback_ok = {
            let mut readback = sealed
                .open_readback()
                .map_err(|e| io_err("open publish readback", e))?;
            let mut reader = readback.reader();
            let (digest, bytes) = stream_digest(
                &mut reader,
                &cx.cancel,
                cx.limits.deadline,
                cx.limits.max_bytes,
            )
            .map_err(BlobPublishError::Interrupted)?;
            digest == *expected && bytes == expected_len
        };
        if !readback_ok {
            let _ = sealed.abort();
            return Err(BlobPublishError::IntegrityMismatch(
                "publish readback mismatch".into(),
            ));
        }
        let ruviform_durability = match level {
            PublishDurability::FileSync => Durability::FileSync,
            PublishDurability::FileAndDirectorySync => Durability::FileAndDirectorySync,
        };
        match sealed.publish(PublishOptions::new(
            PublishMode::CreateNew,
            ruviform_durability,
        )) {
            Ok(receipt) => Ok(BlobPublishReceipt {
                destination: receipt.destination().to_path_buf(),
                durability: receipt.durability(),
                directory_sync: match level {
                    PublishDurability::FileSync => DirectorySync::NotRequested,
                    PublishDurability::FileAndDirectorySync => DirectorySync::Supported,
                },
            }),
            Err(mut failure) => {
                // Best-effort temp cleanup — the classification is
                // already decided; the temp is never the destination.
                if let Some(handle) = failure.take_recovery_handle() {
                    let _ = handle.cleanup();
                }
                let dir_sync = match (level, failure.phase(), failure.kind()) {
                    (PublishDurability::FileSync, _, _) => DirectorySync::NotRequested,
                    (_, PublishPhase::DirectorySync, _) => DirectorySync::Failed,
                    (_, _, PublishFailureKind::Unsupported) => DirectorySync::Unsupported,
                    _ => DirectorySync::NotRequested,
                };
                Err(BlobPublishError::Publish(BlobPublishFailure {
                    kind: failure.kind(),
                    phase: failure.phase(),
                    effect: failure.effect(),
                    durability: failure.durability(),
                    directory_sync: dir_sync,
                    detail: failure.to_string(),
                }))
            }
        }
    }

    fn publish_at_level(
        destination: &Path,
        durability: PublishDurability,
        mut attempt: impl FnMut(PublishDurability) -> Result<BlobPublishReceipt, BlobPublishError>,
    ) -> Result<BlobPublishReceipt, BlobPublishError> {
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| io_err("create blob dir", e))?;
        }
        // Fall back only on an unsupported, not-published durability attempt.
        let receipt = attempt(durability);
        if let (PublishDurability::FileAndDirectorySync, Err(BlobPublishError::Publish(f))) =
            (durability, &receipt)
            && f.kind == PublishFailureKind::Unsupported
            && f.effect == PublishEffect::NotPublished
        {
            return attempt(PublishDurability::FileSync).map(|mut r| {
                r.directory_sync = DirectorySync::Unsupported;
                r
            });
        }
        receipt
    }
}

impl BlobPublisher for StagedBlobPublisher {
    fn publish(
        &self,
        staged_source: &Path,
        expected: &ContentDigest,
        expected_len: u64,
        destination: &Path,
        durability: PublishDurability,
        cx: &ProviderContext,
    ) -> Result<BlobPublishReceipt, BlobPublishError> {
        Self::publish_at_level(destination, durability, |level| {
            let mut input =
                File::open(staged_source).map_err(|e| io_err("open staged source", e))?;
            Self::publish_reader(&mut input, expected, expected_len, destination, level, cx)
        })
    }
}

/// Receipt of the blob publication — separate from the project
/// commit receipt per the Issue #24 contract.
#[derive(Clone, Debug)]
pub struct BlobImportReceipt {
    /// The object identity (`"sha256:<hex>"`) naming the blob.
    pub identity: ObjectIdentity,
    /// Published destination path.
    pub destination: PathBuf,
    /// Blob byte length.
    pub byte_len: u64,
    /// Created or reused.
    pub materialized: BlobMaterialization,
    /// Achieved durability evidence label (never the request).
    pub durability: String,
    /// Directory-sync evidence.
    pub directory_sync: DirectorySync,
}

/// Receipt of the expected-revision project mutation.
#[derive(Clone, Debug)]
pub struct CommitReceipt {
    /// Revision returned by `ProjectController::apply`.
    pub revision: ProjectRevision,
    /// Registered asset.
    pub asset_id: AssetId,
    /// Registered source.
    pub source_id: SourceId,
    /// Placed clip when the intent carried a target.
    pub clip_id: Option<ClipId>,
}

/// Result of [`import_verified`].
#[derive(Clone, Debug)]
pub struct ImportOutcome {
    /// Idempotency identity.
    pub import_id: ImportId,
    /// Measured SHA-256 content identity.
    pub content_digest: ContentDigest,
    /// Byte length of the verified content.
    pub byte_len: u64,
    /// Blob publication receipt.
    pub blob: BlobImportReceipt,
    /// Project mutation receipt.
    pub commit: CommitReceipt,
    /// `true` when the project registry already held this import —
    /// nothing was registered twice.
    pub reused: bool,
    /// An indeterminate publish was observed and reconciled during
    /// this run — recorded, never hidden.
    pub publish_indeterminate: bool,
    /// The committed source state. Byte-only imports report `Imported`;
    /// the decoded audio placement path reports its verified state.
    pub source_state: SourceState,
}

/// Typed import failure — per stage, never a silent partial state.
#[derive(Debug)]
pub enum ImportError {
    /// Provider-side failure (open/stat/pin/fetch).
    Provider(ProviderError),
    /// Filesystem failure in staging/manifest/publish-adjacent IO.
    Io {
        /// Operation tag.
        op: &'static str,
        /// Diagnostic detail.
        detail: String,
    },
    /// Persisted state failed verification (manifest parse, staged
    /// bytes drifted, existing blob mismatch is `IntegrityMismatch`).
    Corrupt {
        /// Diagnostic detail.
        detail: String,
    },
    /// Content identity mismatch — digest or byte length differed
    /// from the pin expectation or an existing blob.
    IntegrityMismatch {
        /// Diagnostic detail.
        detail: String,
    },
    /// Same `ImportId` already applied with different content.
    IntegrityConflict {
        /// The conflicting import identity.
        import_id: ImportId,
    },
    /// The manifest's `expected_project_revision` is stale — an
    /// explicit [`rebase_import`] or a new intent is required.
    StaleRevision {
        /// Revision the manifest expected.
        expected: u64,
        /// Revision actually live.
        actual: u64,
    },
    /// The project commit was rejected; the published blob is
    /// retained as a protected orphan for retry/review.
    CommitRejected {
        /// The import identity.
        import_id: ImportId,
        /// The project error.
        source: synvelis_project::Error,
    },
    /// The publish pipeline failed; `effect` says whether the
    /// destination may exist — never assume "not published".
    PublishFailed {
        /// Failure class.
        kind: PublishFailureKind,
        /// Pipeline stage that failed.
        phase: PublishPhase,
        /// Destination effect.
        effect: PublishEffect,
        /// Directory-sync evidence.
        directory_sync: DirectorySync,
        /// Diagnostic detail.
        detail: String,
    },
    /// Publish stayed indeterminate after reconciliation — inspect
    /// `destination` before retrying.
    PublishIndeterminate {
        /// The destination whose state is unknowable.
        destination: PathBuf,
    },
    /// Job-state or scope precondition failure (missing or foreign
    /// manifest, illegal rebase, or an unsafe rootless collection request).
    JobState {
        /// Diagnostic detail.
        detail: String,
    },
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Provider(e) => write!(f, "provider: {e}"),
            Self::Io { op, detail } => write!(f, "io {op}: {detail}"),
            Self::Corrupt { detail } => write!(f, "corrupt: {detail}"),
            Self::IntegrityMismatch { detail } => write!(f, "integrity mismatch: {detail}"),
            Self::IntegrityConflict { import_id } => {
                write!(f, "import {import_id} integrity conflict")
            }
            Self::StaleRevision { expected, actual } => {
                write!(f, "stale revision: expected {expected}, live {actual}")
            }
            Self::CommitRejected { import_id, source } => {
                write!(f, "commit rejected for import {import_id}: {source}")
            }
            Self::PublishFailed {
                kind,
                phase,
                effect,
                detail,
                ..
            } => write!(f, "publish failed ({kind} at {phase}, {effect}): {detail}"),
            Self::PublishIndeterminate { destination } => {
                write!(f, "publish indeterminate: {}", destination.display())
            }
            Self::JobState { detail } => write!(f, "job state: {detail}"),
        }
    }
}

impl std::error::Error for ImportError {}

impl From<ProviderError> for ImportError {
    fn from(e: ProviderError) -> Self {
        Self::Provider(e)
    }
}

fn io_import(op: &'static str, e: impl fmt::Display) -> ImportError {
    ImportError::Io {
        op,
        detail: e.to_string(),
    }
}

fn manifest_path(stage_dir: &Path) -> PathBuf {
    stage_dir.join(MANIFEST_NAME)
}

fn read_manifest(path: &Path) -> Result<ImportManifest, ImportError> {
    let bytes = fs::read(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ImportError::JobState {
                detail: format!("manifest {} not found", path.display()),
            }
        } else {
            io_import("read manifest", e)
        }
    })?;
    let manifest: ImportManifest =
        serde_json::from_slice(&bytes).map_err(|e| ImportError::Corrupt {
            detail: format!("manifest {}: {e}", path.display()),
        })?;
    if manifest.format_version != MANIFEST_FORMAT {
        return Err(ImportError::Corrupt {
            detail: format!(
                "manifest {} format {} unsupported",
                path.display(),
                manifest.format_version
            ),
        });
    }
    Ok(manifest)
}

/// Atomically rewrites the manifest via the staged-publish
/// primitive (`Replace` + file sync — the manifest is recoverable
/// job state, not the authoritative snapshot).
fn write_manifest(stage_dir: &Path, manifest: &ImportManifest) -> Result<(), ImportError> {
    let bytes = serde_json::to_vec_pretty(manifest).map_err(|e| ImportError::Corrupt {
        detail: format!("manifest serialize: {e}"),
    })?;
    let path = manifest_path(stage_dir);
    let mut staged = StagedFile::create(&path).map_err(|e| io_import("stage manifest", e))?;
    staged
        .write_all(&bytes)
        .and_then(|()| staged.flush())
        .map_err(|e| io_import("write manifest", e))?;
    staged
        .seal()
        .publish(PublishOptions::new(
            PublishMode::Replace,
            Durability::FileSync,
        ))
        .map_err(|e| io_import("publish manifest", e))?;
    Ok(())
}

/// A validated durable import recovery record.
///
/// The manifest remains the authority; this type centralizes the one
/// derivation recovery callers need — the exact [`ImportIntent`] the
/// durable pin/revision/target evidence represents. It never mints a
/// new pin, reserves no IDs, and performs no commit.
#[derive(Clone, Debug)]
pub struct ImportRecovery {
    /// The validated manifest read from the requested import's staging
    /// directory.
    pub manifest: ImportManifest,
}

impl ImportRecovery {
    /// The intent a user-targeted retry/rebase may adopt verbatim.
    #[must_use]
    pub fn intent(&self) -> ImportIntent {
        ImportIntent {
            import_id: self.manifest.import_id,
            expected_project_revision: self.manifest.expected_project_revision,
            source: self.manifest.source.clone(),
            target: self.manifest.target,
        }
    }
}

/// Strict failure taxonomy for reading a durable recovery intent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportRecoveryError {
    /// No manifest exists for the requested import id.
    Missing {
        /// Requested import identity.
        import_id: ImportId,
    },
    /// The manifest bytes or required v1 field relationships are invalid.
    Corrupt {
        /// Requested import identity.
        import_id: ImportId,
        /// Diagnostic detail.
        detail: String,
    },
    /// The manifest contains a field this format does not define.
    UnknownField {
        /// Requested import identity.
        import_id: ImportId,
        /// The unknown field name.
        field: String,
    },
    /// The manifest inside the requested id's directory names another id.
    ForeignImportId {
        /// Requested import identity.
        requested: ImportId,
        /// Identity inside the manifest.
        found: ImportId,
    },
    /// The manifest format is not the version this reader understands.
    UnknownFormat {
        /// Requested import identity.
        import_id: ImportId,
        /// Format tag found in the manifest.
        format_version: u32,
    },
    /// Filesystem failure while reading the manifest.
    Io {
        /// Operation tag.
        op: &'static str,
        /// Diagnostic detail.
        detail: String,
    },
}

impl fmt::Display for ImportRecoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing { import_id } => write!(f, "no manifest for import {import_id}"),
            Self::Corrupt { import_id, detail } => {
                write!(f, "manifest for import {import_id} corrupt: {detail}")
            }
            Self::UnknownField { import_id, field } => write!(
                f,
                "manifest for import {import_id} contains unknown field `{field}`"
            ),
            Self::ForeignImportId { requested, found } => write!(
                f,
                "manifest for import {requested} names foreign import {found}"
            ),
            Self::UnknownFormat {
                import_id,
                format_version,
            } => write!(
                f,
                "manifest for import {import_id} has unsupported format {format_version}"
            ),
            Self::Io { op, detail } => write!(f, "io {op}: {detail}"),
        }
    }
}

impl std::error::Error for ImportRecoveryError {}

impl From<ImportRecoveryError> for ImportError {
    fn from(e: ImportRecoveryError) -> Self {
        match e {
            ImportRecoveryError::Missing { import_id } => Self::JobState {
                detail: format!("no manifest for import {import_id}"),
            },
            ImportRecoveryError::Corrupt { detail, .. } => Self::Corrupt { detail },
            ImportRecoveryError::UnknownField { import_id, field } => Self::Corrupt {
                detail: format!("manifest for import {import_id} contains unknown field `{field}`"),
            },
            ImportRecoveryError::ForeignImportId { requested, found } => Self::Corrupt {
                detail: format!("manifest import_id {found} != requested {requested}"),
            },
            ImportRecoveryError::UnknownFormat { format_version, .. } => Self::Corrupt {
                detail: format!("manifest format {format_version} unsupported"),
            },
            ImportRecoveryError::Io { op, detail } => Self::Io { op, detail },
        }
    }
}

fn recovery_corrupt(import_id: ImportId, detail: impl Into<String>) -> ImportRecoveryError {
    ImportRecoveryError::Corrupt {
        import_id,
        detail: detail.into(),
    }
}

/// Extracts the field name serde reported for a `deny_unknown_fields`
/// violation. Serde carries this diagnosis in its display text rather
/// than a structured accessor, so the strict reader isolates the one
/// translation here instead of spreading string matching through callers.
fn serde_unknown_field(error: &serde_json::Error) -> Option<String> {
    let text = error.to_string();
    let rest = text.strip_prefix("unknown field `")?;
    let end = rest.find('`')?;
    Some(rest[..end].to_string())
}

fn recovery_decode_error(
    import_id: ImportId,
    path: &Path,
    error: &serde_json::Error,
) -> ImportRecoveryError {
    if let Some(field) = serde_unknown_field(error) {
        return ImportRecoveryError::UnknownField { import_id, field };
    }
    ImportRecoveryError::Corrupt {
        import_id,
        detail: format!("manifest {}: {error}", path.display()),
    }
}

/// Validates every digest/size relationship the pin itself makes
/// objective. `object_identity` is provider-opaque and is deliberately
/// not digest evidence; providers express content digests through
/// `digest_hint` or a `ContentHash` proof. Pins without content-digest
/// evidence cannot prove a coherent manifest substitution; callers
/// must not claim otherwise.
fn validate_pin_consistency(manifest: &ImportManifest) -> Result<(), ImportRecoveryError> {
    let import_id = manifest.import_id;
    let pin = &manifest.source;
    let proof_digest = match &pin.proof {
        crate::PinProof::ConditionalStrong {
            token: crate::StrongRevisionToken::ContentHash { digest },
        } => Some(digest),
        _ => None,
    };
    if let (Some(hint), Some(proof)) = (&pin.digest_hint, proof_digest)
        && hint != proof
    {
        return Err(recovery_corrupt(
            import_id,
            format!("pin digest hint {hint} disagrees with content-hash proof {proof}"),
        ));
    }
    if let Some(measured) = &manifest.content_digest {
        for expected in expected_digests(pin) {
            if *measured != expected {
                return Err(recovery_corrupt(
                    import_id,
                    format!("measured digest {measured} disagrees with pinned {expected}"),
                ));
            }
        }
    }
    if manifest.stage >= ImportStage::Staged
        && let Some(expected_size) = pin.expected_size
        && manifest.byte_len != expected_size
    {
        return Err(recovery_corrupt(
            import_id,
            format!(
                "byte length {} disagrees with pinned expected_size {expected_size}",
                manifest.byte_len
            ),
        ));
    }
    Ok(())
}

/// Validates the field relationships a recovery caller may rely on.
/// Stage evidence is checked only where the v1 pipeline makes it
/// invariant; pin-carried digest/size evidence is checked wherever the
/// v1 pin itself makes it objective. This is not a re-verification of
/// blob bytes, which the import pipeline itself performs before use.
fn validate_recovery_manifest(manifest: &ImportManifest) -> Result<(), ImportRecoveryError> {
    let import_id = manifest.import_id;
    if manifest.target.is_some() != manifest.clip_id.is_some() {
        return Err(recovery_corrupt(
            import_id,
            "target and reserved clip id disagree",
        ));
    }
    match manifest.stage {
        ImportStage::Started => {
            if manifest.content_digest.is_some() || manifest.byte_len != 0 {
                return Err(recovery_corrupt(
                    import_id,
                    "started manifest already carries measured content",
                ));
            }
        }
        ImportStage::Staged
        | ImportStage::Verified
        | ImportStage::Published
        | ImportStage::Committed => {
            if manifest.content_digest.is_none() {
                return Err(recovery_corrupt(
                    import_id,
                    format!("{:?} manifest has no measured digest", manifest.stage),
                ));
            }
        }
    }
    if let Some(digest) = &manifest.content_digest {
        let empty_digest = digest.hex() == EMPTY_SHA256_HEX;
        if (manifest.byte_len == 0) != empty_digest {
            return Err(recovery_corrupt(
                import_id,
                "byte length contradicts the measured digest",
            ));
        }
    }

    validate_pin_consistency(manifest)?;

    if manifest.stage >= ImportStage::Published
        && (manifest.materialized.is_none()
            || manifest.durability.is_none()
            || manifest.directory_sync.is_none())
    {
        return Err(recovery_corrupt(
            import_id,
            "published manifest lacks materialization or durability evidence",
        ));
    }
    Ok(())
}

/// Reads and validates the durable recovery intent for exactly
/// `import_id` — the explicit user-targeted recovery boundary.
///
/// The read is strict about identity, shape, and format: a missing
/// file, invalid bytes or field relationships, an unknown field, a
/// foreign embedded id, and an unknown format are distinct typed
/// failures. No receipt is synthesized and no project mutation occurs
/// here.
///
/// # Errors
/// [`ImportRecoveryError`] for the typed failure taxonomy above.
pub fn read_import_recovery(
    store: &ImportStore,
    import_id: ImportId,
) -> Result<ImportRecovery, ImportRecoveryError> {
    let path = manifest_path(&store.staging_dir(import_id));
    let bytes = fs::read(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ImportRecoveryError::Missing { import_id }
        } else {
            ImportRecoveryError::Io {
                op: "read recovery manifest",
                detail: e.to_string(),
            }
        }
    })?;
    decode_import_recovery_at(&bytes, import_id, &path)
}

/// Strictly validates already-captured recovery manifest bytes using the
/// same codec and field checks as the ordinary local recovery read.
///
/// # Errors
/// Returns the same typed manifest format, identity, and integrity errors
/// as the filesystem reader; does not read files or change project state.
pub fn decode_import_recovery(
    bytes: &[u8],
    import_id: ImportId,
) -> Result<ImportRecovery, ImportRecoveryError> {
    decode_import_recovery_at(bytes, import_id, Path::new(MANIFEST_NAME))
}

fn decode_import_recovery_at(
    bytes: &[u8],
    import_id: ImportId,
    path: &Path,
) -> Result<ImportRecovery, ImportRecoveryError> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| ImportRecoveryError::Corrupt {
            import_id,
            detail: format!("manifest {}: {e}", path.display()),
        })?;
    let format_version = value
        .get("format_version")
        .and_then(serde_json::Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| recovery_corrupt(import_id, "format_version missing or malformed"))?;
    if format_version != MANIFEST_FORMAT {
        return Err(ImportRecoveryError::UnknownFormat {
            import_id,
            format_version,
        });
    }
    let manifest: ImportManifest =
        serde_json::from_value(value).map_err(|e| recovery_decode_error(import_id, path, &e))?;
    if manifest.import_id != import_id {
        return Err(ImportRecoveryError::ForeignImportId {
            requested: import_id,
            found: manifest.import_id,
        });
    }
    validate_recovery_manifest(&manifest)?;
    Ok(ImportRecovery { manifest })
}

/// Scans every manifest under `staging_root` and returns the maximum
/// reserved raw ID — the floor new reservations must exceed so a
/// generator restored from an older save cannot re-issue IDs that
/// durable manifests still reference.
///
/// Only generator-drawn reservations count: `asset_id`/`source_id`/
/// `clip_id`. `import_id` is the caller-chosen idempotency key — it
/// is never issued by the generator, so sibling manifests (or their
/// staging dir names) must not inflate the floor; counting
/// hash-scale import ids rejected legitimate small ids as job-state
/// errors and could stretch `draw_reserved` into astronomical skip
/// loops (synvelis#1001). Import-id uniqueness stays owned by the
/// staging dir + manifest replay/conflict + `applied_imports`.
fn reservation_floor(staging_root: &Path) -> u128 {
    let mut floor = 0u128;
    let Ok(entries) = fs::read_dir(staging_root) else {
        return floor;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Ok(manifest) = read_manifest(&manifest_path(&path)) else {
            continue;
        };
        let mut max = manifest.asset_id.raw();
        max = max.max(manifest.source_id.raw());
        if let Some(clip) = manifest.clip_id {
            max = max.max(clip.raw());
        }
        floor = floor.max(max);
    }
    floor
}

/// Draws IDs from `controller` until `count` values strictly greater
/// than `floor` are produced, returning them in draw order.
fn draw_reserved(controller: &mut ProjectController, floor: u128, count: usize) -> Vec<u128> {
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let raw = controller.draw_raw_id();
        if raw > floor {
            out.push(raw);
        }
    }
    out
}

fn validate_intent(provider: &dyn AssetProvider, intent: &ImportIntent) -> Result<(), ImportError> {
    if intent.source.asset.provider != provider.id() {
        return Err(ImportError::JobState {
            detail: format!(
                "pin belongs to provider {}, not {}",
                intent.source.asset.provider,
                provider.id()
            ),
        });
    }
    Ok(())
}

/// Digests the pin expects the fetched bytes to have — the optional
/// `digest_hint` plus a `ContentHash` proof token when present.
fn expected_digests(pin: &PinnedAssetRef) -> Vec<ContentDigest> {
    let mut out = Vec::new();
    if let Some(hint) = &pin.digest_hint {
        out.push(hint.clone());
    }
    if let crate::PinProof::ConditionalStrong {
        token: crate::StrongRevisionToken::ContentHash { digest },
    } = &pin.proof
        && !out.contains(digest)
    {
        out.push(digest.clone());
    }
    out
}

/// Verifies the measured staging result against every digest/size
/// expectation the pin carries.
fn check_pin_expectations(
    pin: &PinnedAssetRef,
    digest: &ContentDigest,
    byte_len: u64,
) -> Result<(), ImportError> {
    for expected in expected_digests(pin) {
        if expected != *digest {
            return Err(ImportError::IntegrityMismatch {
                detail: format!("measured {digest} != pinned {expected}"),
            });
        }
    }
    if let Some(expected_size) = pin.expected_size
        && byte_len != expected_size
    {
        return Err(ImportError::IntegrityMismatch {
            detail: format!("byte length {byte_len} != pinned expected_size {expected_size}"),
        });
    }
    Ok(())
}

/// Stage: stream the pinned provider asset into `source.bin` while
/// measuring SHA-256 + byte length. Bounded memory; cancel/deadline/
/// byte-budget checked per chunk.
fn stage_source(
    provider: &dyn AssetProvider,
    pin: &PinnedAssetRef,
    stage_dir: &Path,
    manifest: &mut ImportManifest,
    cx: &ProviderContext,
) -> Result<(), ImportError> {
    let mut pinned = provider.open_pinned(pin, cx)?;
    // Provider-opaque identity is separate from digest/length evidence.
    if pinned.claims.object_identity != pin.object_identity {
        return Err(ImportError::IntegrityMismatch {
            detail: "provider claim does not match the pinned object identity".into(),
        });
    }
    let staged_path = stage_dir.join("source.bin");
    let mut out = File::create(&staged_path).map_err(|e| io_import("create staged file", e))?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = vec![0u8; COPY_CHUNK];
    let mut total = 0u64;
    loop {
        cx.check_interrupts()?;
        match pinned.reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total += n as u64;
                if total > cx.limits.max_bytes {
                    return Err(ProviderError::new(
                        ProviderErrorKind::BudgetExceeded,
                        format!("content exceeds byte budget {}", cx.limits.max_bytes),
                    )
                    .into());
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n])
                    .map_err(|e| io_import("write staged file", e))?;
            }
            Err(e) => {
                // A typed provider error may be embedded in the io
                // error or recorded in the completion slot.
                if let Some(typed) = e
                    .get_ref()
                    .and_then(|inner| inner.downcast_ref::<ProviderError>())
                {
                    return Err(ImportError::Provider(typed.clone()));
                }
                if let Some(Err(typed)) = pinned.completion.take() {
                    return Err(ImportError::Provider(typed));
                }
                return Err(io_import("stage read", e));
            }
        }
    }
    out.sync_all()
        .map_err(|e| io_import("sync staged file", e))?;
    drop(out);
    if let Some(outcome) = pinned.completion.take() {
        match outcome {
            Err(typed) => return Err(ImportError::Provider(typed)),
            Ok(receipt) => {
                if receipt.object_identity != pin.object_identity {
                    return Err(ImportError::IntegrityMismatch {
                        detail: "provider receipt does not match the pinned object identity".into(),
                    });
                }
                // The provider's measured digest must agree with ours
                // — both are SHA-256 over the same bytes.
                if let Some(provider_digest) = receipt.digest
                    && provider_digest
                        != ContentDigest::new(DigestAlgorithm::Sha256, &hasher.clone().finalize())
                {
                    return Err(ImportError::Corrupt {
                        detail: format!(
                            "provider receipt digest {provider_digest} disagrees with staged measurement"
                        ),
                    });
                }
            }
        }
    }
    let digest = ContentDigest::new(DigestAlgorithm::Sha256, &hasher.finalize());
    check_pin_expectations(pin, &digest, total)?;
    manifest.content_digest = Some(digest);
    manifest.byte_len = total;
    manifest.stage = ImportStage::Staged;
    write_manifest(stage_dir, manifest)
}

/// Verify: re-read `source.bin` and re-measure — catches staging
/// drift before anything is published.
fn verify_staged(
    stage_dir: &Path,
    manifest: &mut ImportManifest,
    cx: &ProviderContext,
) -> Result<(), ImportError> {
    let mut file =
        File::open(stage_dir.join("source.bin")).map_err(|e| io_import("open staged file", e))?;
    let (digest, bytes) = stream_digest(
        &mut file,
        &cx.cancel,
        cx.limits.deadline,
        cx.limits.max_bytes,
    )?;
    let expected_digest = manifest
        .content_digest
        .clone()
        .ok_or_else(|| ImportError::JobState {
            detail: "verify without measured digest".into(),
        })?;
    if digest != expected_digest || bytes != manifest.byte_len {
        return Err(ImportError::Corrupt {
            detail: format!(
                "staged bytes drifted: {digest}/{bytes}B != {expected_digest}/{}B",
                manifest.byte_len
            ),
        });
    }
    manifest.stage = ImportStage::Verified;
    write_manifest(stage_dir, manifest)
}

/// Opens `identity` through the blob read port and re-measures its
/// content — the reuse/reconcile check for an existing destination.
fn verify_existing_blob(
    blobs: &dyn ProjectBlobStore,
    identity: &ObjectIdentity,
    expected: &ContentDigest,
    expected_len: u64,
    cx: &ProviderContext,
) -> Result<(), ImportError> {
    let object = blobs.open(identity)?;
    // One extra byte is sufficient to detect a longer wrong occupant.
    // Do not hash an arbitrary oversized file before rejecting it.
    let mut reader = object.reader.take(expected_len.saturating_add(1));
    let (digest, bytes) = stream_digest(&mut reader, &cx.cancel, cx.limits.deadline, u64::MAX)?;
    if digest != *expected || bytes != expected_len {
        return Err(ImportError::IntegrityMismatch {
            detail: format!(
                "existing blob {} measures {digest}/{bytes}B != {expected}/{expected_len}B",
                identity.as_str()
            ),
        });
    }
    Ok(())
}

/// Bound on stat→publish observe rounds in [`publish_blob`]. Each
/// lost `CreateNew` race re-observes the destination; the bound only
/// trips when the destination keeps appearing and vanishing under
/// interference outside this pipeline — reported as an honest
/// publish failure, never retried forever.
const PUBLISH_OBSERVE_ROUNDS: u32 = 4;

/// Publish: land the verified staged bytes under the SHA-256 blob
/// namespace, or confirm an identical existing blob.
#[allow(clippy::too_many_lines)] // fault trichotomy must stay explicit
fn publish_blob(
    store: &ImportStore,
    blobs: &dyn ProjectBlobStore,
    publisher: &dyn BlobPublisher,
    stage_dir: &Path,
    manifest: &mut ImportManifest,
    cx: &ProviderContext,
) -> Result<(), ImportError> {
    let digest = manifest
        .content_digest
        .clone()
        .ok_or_else(|| ImportError::JobState {
            detail: "publish without measured digest".into(),
        })?;
    let identity = store.blob_identity(&digest);
    let destination = store.blob_path(&digest);
    let staged_source = stage_dir.join("source.bin");

    // The blob namespace is content-addressed: a concurrent
    // same-digest import can win the atomic `CreateNew` between the
    // stat below and this publish. `DestinationExists`/
    // `NotPublished` then reports a lost create race — a verified
    // peer landed the same content — not a publish failure. Each
    // loss re-enters the observe path, which verifies the winner's
    // bytes and takes the reuse branch (synvelis#1001).
    let mut round = 0u32;
    loop {
        round += 1;
        // Existing destination? Re-verify content, then reuse —
        // never overwrite and never trust the name alone.
        match blobs.stat(&identity) {
            Ok(_) => {
                verify_existing_blob(blobs, &identity, &digest, manifest.byte_len, cx)?;
                manifest.materialized = Some(BlobMaterialization::Reused);
                manifest.durability = Some("preexisting-verified".into());
                manifest.directory_sync = Some(DirectorySync::NotRequested);
                manifest.stage = ImportStage::Published;
                return write_manifest(stage_dir, manifest);
            }
            Err(e) if e.kind() == ProviderErrorKind::NotFound => {}
            Err(e) => return Err(ImportError::Provider(e)),
        }

        match publisher.publish(
            &staged_source,
            &digest,
            manifest.byte_len,
            &destination,
            PublishDurability::FileAndDirectorySync,
            cx,
        ) {
            Ok(receipt) => {
                manifest.materialized = Some(BlobMaterialization::Created);
                manifest.durability = Some(receipt.durability.to_string());
                manifest.directory_sync = Some(receipt.directory_sync);
            }
            Err(BlobPublishError::Publish(failure)) => match failure.effect {
                // The file landed; only a post-publish guarantee failed.
                // Verify the destination, then record honestly.
                PublishEffect::Published => {
                    verify_existing_blob(blobs, &identity, &digest, manifest.byte_len, cx)?;
                    manifest.materialized = Some(BlobMaterialization::Created);
                    manifest.durability = Some(failure.durability.to_string());
                    // Publish landed but a post-publish guarantee failed —
                    // record exactly what the failure reported.
                    manifest.directory_sync = Some(failure.directory_sync);
                }
                PublishEffect::Indeterminate => {
                    manifest.publish_indeterminate = true;
                    write_manifest(stage_dir, manifest)?;
                    // Reconcile by observation — never assume either way.
                    match blobs.stat(&identity) {
                        Ok(_) => {
                            verify_existing_blob(blobs, &identity, &digest, manifest.byte_len, cx)?;
                            manifest.materialized = Some(BlobMaterialization::Created);
                            manifest.durability = Some(failure.durability.to_string());
                            manifest.directory_sync = Some(DirectorySync::Unknown);
                        }
                        Err(e) if e.kind() == ProviderErrorKind::NotFound => {
                            // Definitively absent now — one fresh attempt.
                            match publisher.publish(
                                &staged_source,
                                &digest,
                                manifest.byte_len,
                                &destination,
                                PublishDurability::FileAndDirectorySync,
                                cx,
                            ) {
                                Ok(receipt) => {
                                    manifest.materialized = Some(BlobMaterialization::Created);
                                    manifest.durability = Some(receipt.durability.to_string());
                                    manifest.directory_sync = Some(receipt.directory_sync);
                                }
                                Err(BlobPublishError::Publish(f2))
                                    if f2.effect == PublishEffect::Indeterminate =>
                                {
                                    return Err(ImportError::PublishIndeterminate { destination });
                                }
                                Err(BlobPublishError::Publish(f2))
                                    if f2.effect == PublishEffect::NotPublished
                                        && f2.kind == PublishFailureKind::DestinationExists
                                        && round < PUBLISH_OBSERVE_ROUNDS =>
                                {
                                    // A concurrent same-digest publish
                                    // landed between the reconcile stat
                                    // and this retry — observe it on
                                    // the next round.
                                    continue;
                                }
                                Err(BlobPublishError::Publish(f2)) => {
                                    return Err(publish_failed(f2));
                                }
                                Err(e) => return Err(map_publish_error(e)),
                            }
                        }
                        Err(e) => return Err(ImportError::Provider(e)),
                    }
                }
                // A concurrent same-digest publish won the atomic
                // create — observe the winner on the next round
                // while rounds remain; past the bound the loss is an
                // honest publish failure with the real diagnostic.
                PublishEffect::NotPublished
                    if failure.kind == PublishFailureKind::DestinationExists
                        && round < PUBLISH_OBSERVE_ROUNDS =>
                {
                    continue;
                }
                _ => return Err(publish_failed(failure)),
            },
            Err(e) => return Err(map_publish_error(e)),
        }
        manifest.stage = ImportStage::Published;
        return write_manifest(stage_dir, manifest);
    }
}

fn publish_failed(f: BlobPublishFailure) -> ImportError {
    ImportError::PublishFailed {
        kind: f.kind,
        phase: f.phase,
        effect: f.effect,
        directory_sync: f.directory_sync,
        detail: f.detail,
    }
}

fn map_publish_error(e: BlobPublishError) -> ImportError {
    match e {
        BlobPublishError::Publish(f) => publish_failed(f),
        BlobPublishError::Interrupted(p) => ImportError::Provider(p),
        BlobPublishError::Io(io) => io_import("publish io", io),
        BlobPublishError::IntegrityMismatch(d) => ImportError::Corrupt { detail: d },
    }
}

/// The atomic project mutation of a verified import.
///
/// Registers the asset, the `Imported` source, the applied-import
/// receipt, and — when `target` is set — the clip, in one
/// `Operation`. `apply` reseeds the ID generator past the reserved
/// IDs when a reload left it behind, and `validate` rejects
/// reserved-ID collisions, foreign-track lanes, and illegal clip
/// contracts before anything mutates.
#[derive(Clone, Debug)]
pub struct CommitVerifiedImport {
    /// Idempotency identity reserved by the manifest.
    pub import_id: ImportId,
    /// Reserved asset identity.
    pub asset_id: AssetId,
    /// Reserved source identity.
    pub source_id: SourceId,
    /// Reserved clip identity when a target is present.
    pub clip_id: Option<ClipId>,
    /// Verified content digest (`"sha256:<hex>"`).
    pub content_digest: String,
    /// Optional clip target.
    pub target: Option<ImportTarget>,
}

impl Operation for CommitVerifiedImport {
    fn validate(&self, project: &Project) -> Result<(), synvelis_project::Error> {
        use synvelis_project::Error;
        // This op's contract is verified SHA-256 import — a legacy or
        // opaque digest must never enter the project through it
        // unverified (synvelis#86 typed-digest rule).
        if !synvelis_project::project::AssetDigest::parse(&self.content_digest)
            .is_content_addressed()
        {
            return Err(Error::Validation(
                "commit digest is not a sha256 content address".into(),
            ));
        }
        if let Some(applied) = project.applied_imports.get(&self.import_id) {
            return Err(Error::Validation(
                if applied.content_hash == self.content_digest {
                    format!("import {} already applied", self.import_id)
                } else {
                    format!("import {} integrity conflict", self.import_id)
                },
            ));
        }
        if project.assets.contains_key(&self.asset_id)
            || project.contains_source(&self.source_id)
            || self
                .clip_id
                .is_some_and(|clip| project.clips.contains_key(&clip))
        {
            return Err(Error::Validation("import reserved-id collision".into()));
        }
        if let Some(target) = &self.target {
            let lane = project
                .lanes
                .get(&target.lane_id)
                .ok_or_else(|| Error::NotFound(format!("lane {}", target.lane_id)))?;
            if lane.track_id != target.track_id {
                return Err(Error::WrongOwner(format!(
                    "lane {} belongs to track {}, not {}",
                    target.lane_id, lane.track_id, target.track_id
                )));
            }
            if !project.tracks.contains_key(&target.track_id) {
                return Err(Error::NotFound(format!("track {}", target.track_id)));
            }
            // Mirrors placement::validate_clip_contract through the
            // public surface; validate_references re-checks it as the
            // final authority inside apply.
            if target.placement.extent.is_empty() {
                return Err(Error::Validation("clip extent is empty".into()));
            }
            match &target.placement.extent {
                ClipExtent::Absolute(dur) => {
                    let frames = u64::try_from(dur.frames_at(dur.denominator()))
                        .map_err(|_| Error::Negative)?;
                    target.playback.validate_window(frames)?;
                }
                ClipExtent::Musical(_) => target.playback.validate_window(0)?,
            }
        }
        Ok(())
    }

    fn apply(
        &self,
        project: &mut Project,
        ids: &mut dyn IdGenerator,
    ) -> Result<(), synvelis_project::Error> {
        // Reseed past the reserved IDs only when the generator was
        // restored behind them (older save/undo) — never move it
        // backwards.
        let mut max_reserved = self
            .import_id
            .raw()
            .max(self.asset_id.raw())
            .max(self.source_id.raw());
        if let Some(clip) = self.clip_id {
            max_reserved = max_reserved.max(clip.raw());
        }
        let needed = max_reserved.saturating_add(1);
        if needed > ids.peek() {
            ids.reseed(needed);
        }
        project.assets.insert(
            self.asset_id,
            Asset {
                id: self.asset_id,
                digest: self.content_digest.clone(),
            },
        );
        project.sources.insert(
            self.source_id,
            Source {
                id: self.source_id,
                asset_id: self.asset_id,
                content_digest: self.content_digest.clone(),
                state: SourceState::Imported,
            },
        );
        project.applied_imports.insert(
            self.import_id,
            AppliedImport {
                content_hash: self.content_digest.clone(),
                asset_id: self.asset_id,
                source_id: self.source_id,
            },
        );
        if let (Some(target), Some(clip_id)) = (&self.target, self.clip_id) {
            project.clips.insert(
                clip_id,
                Clip {
                    id: clip_id,
                    lane_id: target.lane_id,
                    source_id: self.source_id,
                    placement: target.placement,
                    playback: target.playback,
                    muted: false,
                },
            );
            if let Some(lane) = project.lanes.get_mut(&target.lane_id) {
                lane.clip_ids.push(clip_id);
            }
        }
        Ok(())
    }
}

/// Builds the commit operation from a manifest at the Published
/// stage or later.
fn commit_op(manifest: &ImportManifest) -> Result<CommitVerifiedImport, ImportError> {
    let content_digest = manifest
        .content_digest
        .clone()
        .ok_or_else(|| ImportError::JobState {
            detail: "commit without measured digest".into(),
        })?
        .to_string();
    Ok(CommitVerifiedImport {
        import_id: manifest.import_id,
        asset_id: manifest.asset_id,
        source_id: manifest.source_id,
        clip_id: manifest.clip_id,
        content_digest,
        target: manifest.target,
    })
}

/// Reconcile the actual canonical blob before a generic byte-only
/// import can commit or issue a reused applied-import receipt.
/// An existing wrong blob is never overwritten. Only a genuinely
/// missing destination can use the normal qualified staged publisher.
fn ensure_generic_receipt_blob(
    store: &ImportStore,
    blobs: &dyn ProjectBlobStore,
    publisher: &dyn BlobPublisher,
    stage_dir: &Path,
    manifest: &mut ImportManifest,
    cx: &ProviderContext,
) -> Result<(), ImportError> {
    let digest = manifest
        .content_digest
        .clone()
        .ok_or_else(|| ImportError::JobState {
            detail: "receipt without measured digest".into(),
        })?;
    let identity = store.blob_identity(&digest);
    match blobs.stat(&identity) {
        Ok(_) => {
            verify_existing_blob(blobs, &identity, &digest, manifest.byte_len, cx)?;
            if manifest.materialized.is_none() {
                manifest.materialized = Some(BlobMaterialization::Reused);
                manifest.durability = Some("preexisting-verified".into());
                manifest.directory_sync = Some(DirectorySync::NotRequested);
            }
        }
        Err(e) if e.kind() == ProviderErrorKind::NotFound => {
            publish_blob(store, blobs, publisher, stage_dir, manifest, cx)?;
            verify_existing_blob(blobs, &identity, &digest, manifest.byte_len, cx)?;
        }
        Err(e) => return Err(ImportError::Provider(e)),
    }
    Ok(())
}

/// The registry-replay check shared by the entry fast path and the
/// post-staging path. Returns `Some(outcome)` when the import is
/// already applied — reconciling the manifest to `Committed` only
/// after the caller's byte qualification.
fn applied_replay(
    project: &Project,
    live_revision: ProjectRevision,
    manifest: &mut ImportManifest,
    stage_dir: &Path,
    store: &ImportStore,
    qualify_blob: impl FnOnce(&mut ImportManifest) -> Result<(), ImportError>,
) -> Result<Option<ImportOutcome>, ImportError> {
    let Some(content_digest) = manifest.content_digest.clone() else {
        return Ok(None);
    };
    let Some(applied) = project.applied_imports.get(&manifest.import_id) else {
        return Ok(None);
    };
    if applied.content_hash != content_digest.to_string() {
        return Err(ImportError::IntegrityConflict {
            import_id: manifest.import_id,
        });
    }
    qualify_blob(manifest)?;
    // The registry is authoritative for the committed identities —
    // sync the manifest (a manifest-less replay reserves fresh IDs
    // that must not leak into the receipt). The clip is only reported
    // when this import carried a target; prefer the manifest's
    // reserved clip id, falling back to a source scan.
    manifest.asset_id = applied.asset_id;
    manifest.source_id = applied.source_id;
    manifest.clip_id = if manifest.target.is_some() {
        manifest
            .clip_id
            .filter(|clip| {
                project
                    .clips
                    .get(clip)
                    .is_some_and(|c| c.source_id == applied.source_id)
            })
            .or_else(|| {
                project
                    .clips
                    .values()
                    .find(|clip| clip.source_id == applied.source_id)
                    .map(|clip| clip.id)
            })
    } else {
        None
    };
    if manifest.stage != ImportStage::Committed {
        manifest.stage = ImportStage::Committed;
    }
    write_manifest(stage_dir, manifest)?;
    Ok(Some(outcome_from(
        manifest,
        store,
        applied.asset_id,
        applied.source_id,
        manifest.clip_id,
        live_revision,
        true,
    )))
}

/// Assembles the public outcome from manifest + receipt fields.
#[allow(clippy::too_many_arguments)]
fn outcome_from(
    manifest: &ImportManifest,
    store: &ImportStore,
    asset_id: AssetId,
    source_id: SourceId,
    clip_id: Option<ClipId>,
    revision: ProjectRevision,
    reused: bool,
) -> ImportOutcome {
    let digest = manifest
        .content_digest
        .clone()
        .expect("outcome requires measured digest");
    ImportOutcome {
        import_id: manifest.import_id,
        content_digest: digest.clone(),
        byte_len: manifest.byte_len,
        blob: BlobImportReceipt {
            identity: store.blob_identity(&digest),
            destination: store.blob_path(&digest),
            byte_len: manifest.byte_len,
            materialized: manifest.materialized.unwrap_or(BlobMaterialization::Reused),
            durability: manifest.durability.clone().unwrap_or_default(),
            directory_sync: manifest
                .directory_sync
                .unwrap_or(DirectorySync::NotRequested),
        },
        commit: CommitReceipt {
            revision,
            asset_id,
            source_id,
            clip_id,
        },
        reused,
        publish_indeterminate: manifest.publish_indeterminate,
        source_state: SourceState::Imported,
    }
}

/// Runs the verified-import pipeline against `controller`.
///
/// Order of effects: staged copy → verify → manifest → blob publish →
/// single atomic `CommitVerifiedImport`. The caller owns `save`
/// afterwards — `CommittedLive` and `SavedRevision`/`HEAD` stay
/// separate receipts.
///
/// # Errors
/// [`ImportError`] — typed per stage; no variant leaves a partial
/// project mutation. A published-but-uncommitted blob is a
/// protected orphan resumable by retrying this call.
pub fn import_verified(
    provider: &dyn AssetProvider,
    intent: &ImportIntent,
    store: &ImportStore,
    blobs: &dyn ProjectBlobStore,
    publisher: &dyn BlobPublisher,
    controller: &mut ProjectController,
    cx: &ProviderContext,
) -> Result<ImportOutcome, ImportError> {
    cx.check_interrupts()?;
    validate_intent(provider, intent)?;
    let _import_write_lease = lock_import_write_shared(store)?;
    let (mut manifest, replay) = prepare_import_stage(
        provider, intent, store, blobs, publisher, controller, cx, false,
    )?;
    if let Some(outcome) = replay {
        return Ok(outcome);
    }
    let stage_dir = store.staging_dir(intent.import_id);
    // ---- Live commit --------------------------------------------------
    // Last cooperative checkpoint before the point of no return: a
    // cancel that landed during the publish tail or the blob re-stat
    // parks the job at `Published` — the verified blob stays
    // manifest-protected and a retry converges without re-publishing.
    // Once `apply` returns the commit is a fact, so no checkpoint may
    // follow it (a `Cancelled` there would misreport a committed
    // import); a crash between apply and the manifest write is
    // reconciled by `applied_replay` on the next call.
    cx.check_interrupts()?;
    let op = commit_op(&manifest)?;
    let revision = controller
        .apply(Command {
            expected_revision: ProjectRevision(manifest.expected_project_revision.0),
            op,
        })
        .map_err(|e| match e {
            synvelis_project::Error::StaleRevision { expected, actual } => {
                ImportError::StaleRevision { expected, actual }
            }
            other => ImportError::CommitRejected {
                import_id: manifest.import_id,
                source: other,
            },
        })?;
    manifest.stage = ImportStage::Committed;
    write_manifest(&stage_dir, &manifest)?;

    Ok(outcome_from(
        &manifest,
        store,
        manifest.asset_id,
        manifest.source_id,
        manifest.clip_id,
        revision,
        false,
    ))
}

/// Staging/publishing is shared by byte imports and decoded placements.
/// The caller holds the shared writer lease through its terminal commit.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn prepare_import_stage(
    provider: &dyn AssetProvider,
    intent: &ImportIntent,
    store: &ImportStore,
    blobs: &dyn ProjectBlobStore,
    publisher: &dyn BlobPublisher,
    controller: &mut ProjectController,
    cx: &ProviderContext,
    audio: bool,
) -> Result<(ImportManifest, Option<ImportOutcome>), ImportError> {
    let stage_dir = store.staging_dir(intent.import_id);
    let manifest_file = manifest_path(&stage_dir);
    let mut manifest = match fs::metadata(&manifest_file) {
        Ok(_) => {
            // Consumption is the strict boundary too: a caller-side
            // recovery precheck can never vouch for the separate copy
            // this pipeline is about to trust. In particular an unknown
            // format must not become a v1 replay merely because every
            // v1 field happens to decode.
            let manifest = read_import_recovery(store, intent.import_id)
                .map_err(ImportError::from)?
                .manifest;
            // A replay must address the same object — a different pin
            // under the same ImportId is an integrity conflict.
            if manifest.source.object_identity != intent.source.object_identity
                || manifest.source.asset != intent.source.asset
                || (audio && (manifest.source != intent.source || manifest.target != intent.target))
            {
                return Err(ImportError::IntegrityConflict {
                    import_id: intent.import_id,
                });
            }
            manifest
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // New import: reserve IDs strictly past every durable
            // manifest reservation so a generator restored from an
            // older save cannot re-issue them. The floor is computed
            // BEFORE this job's directory exists so it cannot count
            // itself. It constrains generator draws only — the
            // caller-chosen `import_id` is the idempotency key, not
            // a reservation, and sibling staging state must not
            // reject it (synvelis#1001).
            let floor = reservation_floor(store.staging_root());
            fs::create_dir_all(&stage_dir).map_err(|e| io_import("create staging dir", e))?;
            let count = if intent.target.is_some() { 4 } else { 3 };
            let raws = draw_reserved(controller, floor, count);
            let manifest = ImportManifest {
                format_version: MANIFEST_FORMAT,
                import_id: intent.import_id,
                asset_id: AssetId::new(raws[0]),
                source_id: SourceId::new(raws[1]),
                clip_id: raws.get(3).copied().map(ClipId::new),
                expected_project_revision: intent.expected_project_revision,
                source: intent.source.clone(),
                target: intent.target,
                content_digest: None,
                byte_len: 0,
                stage: ImportStage::Started,
                publish_indeterminate: false,
                materialized: None,
                durability: None,
                directory_sync: None,
            };
            write_manifest(&stage_dir, &manifest)?;
            manifest
        }
        Err(e) => return Err(io_import("stat manifest", e)),
    };

    // The decoded placement path independently verifies the actual blob
    // before adoption. Generic byte imports have no later verification
    // boundary, so they must qualify the blob before issuing a receipt.
    let qualify_replay_blob = |manifest: &mut ImportManifest| {
        if audio {
            Ok(())
        } else {
            ensure_generic_receipt_blob(store, blobs, publisher, &stage_dir, manifest, cx)
        }
    };

    // Registry fast-path: reconcile the previously applied import.
    if audio {
        validate_audio_replay(controller.live(), &manifest)?;
    }
    if let Some(outcome) = applied_replay(
        controller.live(),
        controller.live_revision(),
        &mut manifest,
        &stage_dir,
        store,
        qualify_replay_blob,
    )? {
        return Ok((manifest, Some(outcome)));
    }

    // ---- Staging -----------------------------------------------------
    if manifest.stage == ImportStage::Started {
        let pin = manifest.source.clone();
        stage_source(provider, &pin, &stage_dir, &mut manifest, cx)?;
    }
    // Post-staging replay check: catches a manifest-less replay whose
    // digest only became known after streaming.
    if audio {
        validate_audio_replay(controller.live(), &manifest)?;
    }
    if let Some(outcome) = applied_replay(
        controller.live(),
        controller.live_revision(),
        &mut manifest,
        &stage_dir,
        store,
        qualify_replay_blob,
    )? {
        return Ok((manifest, Some(outcome)));
    }

    // ---- Verify ------------------------------------------------------
    if manifest.stage == ImportStage::Staged {
        verify_staged(&stage_dir, &mut manifest, cx)?;
    }

    // ---- Published ----------------------------------------------------
    if manifest.stage < ImportStage::Published {
        publish_blob(store, blobs, publisher, &stage_dir, &mut manifest, cx)?;
    }
    if audio {
        // Explicit audio preparation retains its existing missing-blob
        // reconciliation; decode and commit reverify independently.
        let digest = manifest
            .content_digest
            .clone()
            .ok_or_else(|| ImportError::JobState {
                detail: "commit without measured digest".into(),
            })?;
        let identity = store.blob_identity(&digest);
        match blobs.stat(&identity) {
            Ok(_) => {}
            Err(e) if e.kind() == ProviderErrorKind::NotFound => {
                publish_blob(store, blobs, publisher, &stage_dir, &mut manifest, cx)?;
            }
            Err(e) => return Err(ImportError::Provider(e)),
        }
    } else {
        // A generic commit requires actual byte evidence, not just a
        // successful stat of a resumed or newly-published object.
        ensure_generic_receipt_blob(store, blobs, publisher, &stage_dir, &mut manifest, cx)?;
    }

    Ok((manifest, None))
}

fn validate_audio_replay(project: &Project, manifest: &ImportManifest) -> Result<(), ImportError> {
    let (Some(applied), Some(digest)) = (
        project.applied_imports.get(&manifest.import_id),
        &manifest.content_digest,
    ) else {
        return Ok(());
    };
    let Some(target) = manifest.target else {
        return Err(ImportError::IntegrityConflict {
            import_id: manifest.import_id,
        });
    };
    let digest = digest.to_string();
    let matches = applied.asset_id == manifest.asset_id
        && applied.source_id == manifest.source_id
        && applied.content_hash == digest
        && project
            .assets
            .get(&manifest.asset_id)
            .is_some_and(|a| a.digest == digest)
        && project.sources.get(&manifest.source_id).is_some_and(|s| {
            s.asset_id == manifest.asset_id
                && s.content_digest == digest
                && s.state >= SourceState::Verified
        })
        && manifest
            .clip_id
            .and_then(|id| project.clips.get(&id))
            .is_some_and(|clip| {
                clip.source_id == manifest.source_id
                    && clip.lane_id == target.lane_id
                    && clip.placement == target.placement
                    && clip.playback == target.playback
            })
        && project
            .lanes
            .get(&target.lane_id)
            .is_some_and(|lane| lane.track_id == target.track_id);
    if !matches {
        return Err(ImportError::IntegrityConflict {
            import_id: manifest.import_id,
        });
    }
    Ok(())
}

/// A staged, byte-verified audio placement. It carries no claim of
/// decodability and keeps the original writer lease until consumed.
/// The media consumer must verify the actual blob before committing it.
#[derive(Debug)]
pub struct PreparedImportBytes {
    manifest: ImportManifest,
    lease: BlobWriteLease,
    project_id: ProjectId,
    replayed: bool,
    digest: ContentDigest,
    target: ImportTarget,
    staging_root: PathBuf,
}

impl PreparedImportBytes {
    /// The published content identity.
    #[must_use]
    pub const fn content_digest(&self) -> &ContentDigest {
        &self.digest
    }

    /// Measured byte count.
    #[must_use]
    pub const fn byte_len(&self) -> u64 {
        self.manifest.byte_len
    }

    /// Reserved source to which the decoder's evidence applies.
    #[must_use]
    pub const fn source_id(&self) -> SourceId {
        self.manifest.source_id
    }

    /// Fixed source/placement window.
    #[must_use]
    pub const fn target(&self) -> ImportTarget {
        self.target
    }

    /// Publication evidence, not project-commit evidence.
    #[must_use]
    pub fn durability(&self) -> String {
        format!(
            "{} dirsync={:?}",
            self.manifest.durability.as_deref().unwrap_or_default(),
            self.manifest
                .directory_sync
                .unwrap_or(DirectorySync::NotRequested),
        )
    }

    /// Actual media root covered by the live publication lease.
    #[must_use]
    pub fn media_root(&self) -> &Path {
        self.lease.media_root()
    }

    /// Commit a placement after the media consumer has decoded this exact
    /// prepared object. This is a trusted non-RT consumer API, not a
    /// deserializable proof or a directly callable IPC operation. The
    /// player's opaque decoded receipt fences the decoder and owner.
    ///
    /// # Errors
    /// A changed manifest/blob, foreign project/store, stale revision,
    /// rejected target, or interrupted context leaves the project unchanged.
    pub fn commit_decoded_audio(
        self,
        store: &ImportStore,
        controller: &mut ProjectController,
        cx: &ProviderContext,
    ) -> Result<ImportOutcome, ImportError> {
        cx.check_interrupts()?;
        let staging_root = fs::canonicalize(store.staging_root())
            .map_err(|e| io_import("resolve staging root", e))?;
        if controller.live().project_id != self.project_id
            || !self.lease.covers_media_root(store.media_root())
            || staging_root != self.staging_root
        {
            return Err(ImportError::JobState {
                detail: "prepared placement belongs to another project or media store".into(),
            });
        }
        let mut manifest = read_import_recovery(store, self.manifest.import_id)?.manifest;
        if manifest != self.manifest {
            return Err(ImportError::IntegrityConflict {
                import_id: self.manifest.import_id,
            });
        }
        let digest = self.content_digest();
        // Verify the canonical filesystem object (not an arbitrary
        // supplied read port) again at the commit boundary.
        verify_existing_blob(
            &LocalBlobDir::new(store.blob_dir()),
            &store.blob_identity(digest),
            digest,
            manifest.byte_len,
            cx,
        )?;
        let stage_dir = store.staging_dir(manifest.import_id);
        validate_audio_replay(controller.live(), &manifest)?;
        if self.replayed {
            let mut outcome = applied_replay(
                controller.live(),
                controller.live_revision(),
                &mut manifest,
                &stage_dir,
                store,
                |_| Ok(()), // Canonical bytes were just reverified above.
            )?
            .ok_or_else(|| ImportError::JobState {
                detail: "applied audio placement retired before replay".into(),
            })?;
            outcome.source_state = controller.live().sources[&outcome.commit.source_id].state;
            return Ok(outcome);
        }
        cx.check_interrupts()?;
        let op = CommitDecodedImport(commit_op(&manifest)?);
        let revision = controller
            .apply(Command {
                expected_revision: manifest.expected_project_revision,
                op,
            })
            .map_err(|e| match e {
                synvelis_project::Error::StaleRevision { expected, actual } => {
                    ImportError::StaleRevision { expected, actual }
                }
                other => ImportError::CommitRejected {
                    import_id: manifest.import_id,
                    source: other,
                },
            })?;
        manifest.stage = ImportStage::Committed;
        // A completed live apply cannot be reported as rejected just
        // because its manifest update failed. The applied registry
        // is authoritative; replay repairs the durable stage.
        let _ = write_manifest(&stage_dir, &manifest);
        let mut outcome = outcome_from(
            &manifest,
            store,
            manifest.asset_id,
            manifest.source_id,
            manifest.clip_id,
            revision,
            false,
        );
        outcome.source_state = SourceState::Verified;
        Ok(outcome)
    }
}

#[derive(Debug)]
struct CommitDecodedImport(CommitVerifiedImport);

impl Operation for CommitDecodedImport {
    fn validate(&self, project: &Project) -> Result<(), synvelis_project::Error> {
        self.0.validate(project)
    }

    fn apply(
        &self,
        project: &mut Project,
        ids: &mut dyn IdGenerator,
    ) -> Result<(), synvelis_project::Error> {
        self.0.apply(project, ids)?;
        let transition = synvelis_project::ProjectOp::SetSourceState {
            source_id: self.0.source_id,
            state: SourceState::Verified,
        };
        transition.validate(project)?;
        transition.apply(project, ids)
    }
}

/// Prepare the durable byte stage of an explicit audio placement.
/// The caller may pass a detached controller for ID reservation; no
/// operation is applied to it or to the live project. The returned
/// capability must remain live during media verification and commit.
///
/// # Errors
/// Provider, manifest, byte verification, scope, or publication errors.
pub fn prepare_audio_import_bytes(
    provider: &dyn AssetProvider,
    intent: &ImportIntent,
    store: &ImportStore,
    blobs: &dyn ProjectBlobStore,
    publisher: &dyn BlobPublisher,
    controller: &mut ProjectController,
    cx: &ProviderContext,
) -> Result<PreparedImportBytes, ImportError> {
    let target = intent.target.ok_or_else(|| ImportError::JobState {
        detail: "audio placement requires an explicit target".into(),
    })?;
    cx.check_interrupts()?;
    validate_intent(provider, intent)?;
    let lease = lock_import_write_shared(store)?;
    let (manifest, replay) = prepare_import_stage(
        provider, intent, store, blobs, publisher, controller, cx, true,
    )?;
    if replay.is_none() && controller.live_revision() != manifest.expected_project_revision {
        return Err(ImportError::StaleRevision {
            expected: manifest.expected_project_revision.0,
            actual: controller.live_revision().0,
        });
    }
    let digest = manifest
        .content_digest
        .clone()
        .ok_or_else(|| ImportError::JobState {
            detail: "prepared placement has no measured digest".into(),
        })?;
    let staging_root =
        fs::canonicalize(store.staging_root()).map_err(|e| io_import("resolve staging root", e))?;
    Ok(PreparedImportBytes {
        manifest,
        lease,
        project_id: controller.live().project_id,
        replayed: replay.is_some(),
        digest,
        target,
        staging_root,
    })
}

/// Explicitly moves an import's project-revision expectation — the
/// only resolution for [`ImportError::StaleRevision`] on the same
/// `ImportId`. Rejected when the import is already applied.
///
/// # Errors
/// [`ImportError::JobState`] when no manifest exists or the import is
/// already applied; [`ImportError::Corrupt`] on manifest mismatch;
/// [`ImportError::Io`] on manifest write failure.
pub fn rebase_import(
    store: &ImportStore,
    import_id: ImportId,
    expected_project_revision: ProjectRevision,
    project: &Project,
) -> Result<(), ImportError> {
    if project.applied_imports.contains_key(&import_id) {
        return Err(ImportError::JobState {
            detail: format!("import {import_id} already applied"),
        });
    }
    let _import_write_lease = lock_import_write_shared(store)?;
    let stage_dir = store.staging_dir(import_id);
    let mut manifest = read_import_recovery(store, import_id)
        .map_err(ImportError::from)?
        .manifest;
    manifest.expected_project_revision = expected_project_revision;
    write_manifest(&stage_dir, &manifest)
}

/// One inspected import job.
#[derive(Clone, Debug)]
pub struct ImportJobInfo {
    /// Idempotency identity.
    pub import_id: ImportId,
    /// Last recorded stage.
    pub stage: ImportStage,
    /// Measured content identity once staged.
    pub content_digest: Option<ContentDigest>,
    /// Measured byte length.
    pub byte_len: u64,
    /// Persisted revision expectation.
    pub expected_project_revision: ProjectRevision,
    /// Whether the project registry already applied this import.
    pub applied: bool,
    /// An indeterminate publish was observed.
    pub publish_indeterminate: bool,
}

/// Lists every import job under the staging root with its registry
/// state — the recovery/review surface.
///
/// # Errors
/// [`ImportError::Io`] on staging-root read failures. Manifests that
/// fail to parse are reported as `Started`/empty-digest jobs rather
/// than silently dropped — they still reserve their directory.
pub fn inspect_imports(
    store: &ImportStore,
    project: &Project,
) -> Result<Vec<ImportJobInfo>, ImportError> {
    let mut jobs = Vec::new();
    let entries = match fs::read_dir(store.staging_root()) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(jobs),
        Err(e) => return Err(io_import("read staging root", e)),
    };
    for entry in entries {
        let entry = entry.map_err(|e| io_import("read staging entry", e))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(hex) = name.to_str().and_then(|n| n.strip_prefix("import-")) else {
            continue;
        };
        let Ok(raw) = u128::from_str_radix(hex, 16) else {
            continue;
        };
        let import_id = ImportId::new(raw);
        let manifest = read_manifest(&manifest_path(&path)).ok();
        jobs.push(ImportJobInfo {
            import_id,
            stage: manifest.as_ref().map_or(ImportStage::Started, |m| m.stage),
            content_digest: manifest.as_ref().and_then(|m| m.content_digest.clone()),
            byte_len: manifest.as_ref().map_or(0, |m| m.byte_len),
            expected_project_revision: manifest
                .as_ref()
                .map_or(ProjectRevision(0), |m| m.expected_project_revision),
            applied: project.applied_imports.contains_key(&import_id),
            publish_indeterminate: manifest.as_ref().is_some_and(|m| m.publish_indeterminate),
        });
    }
    jobs.sort_by_key(|job| job.import_id.raw());
    Ok(jobs)
}

/// Report reason for a retained blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlobRetainReason {
    /// Referenced by the controller's live project.
    ReferencedByProject,
    /// Referenced by an undo/redo project snapshot still reachable in the controller.
    ReferencedByHistory,
    /// Referenced by the immutable snapshot named by the store's current HEAD.
    ReferencedBySaved,
    /// Named by an active (non-deleted) import manifest.
    ActiveImport,
}

/// Legacy report reason for a retained staging directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagingRetainReason {
    /// Stage before `Committed` — resumable job state.
    Incomplete,
    /// `Committed` but the project registry no longer applies it
    /// (e.g. undone) — needed for replay/re-commit.
    CommittedNotApplied,
    /// Manifest unreadable — never auto-delete what cannot be
    /// understood.
    UnreadableManifest,
}

/// Result schema for orphan collection.
#[derive(Clone, Debug, Default)]
pub struct OrphanGcReport {
    /// Deleted blob identities in sha256-namespaced form.
    pub deleted_blobs: Vec<String>,
    /// Retained blobs with reasons.
    pub retained_blobs: Vec<(String, BlobRetainReason)>,
    /// Entries under `blobs/sha256/` that are not canonical `<64hex>`
    /// content-matching regular files — never touched (foreign names,
    /// legacy objects, corrupt occupants, temps, links, dirs).
    pub skipped_foreign_blobs: usize,
    /// Deleted staging directories' import IDs.
    pub deleted_staging: Vec<ImportId>,
    /// Retained staging directories with reasons.
    pub retained_staging: Vec<(ImportId, StagingRetainReason)>,
}

fn gc_incomplete(detail: impl Into<String>) -> ImportError {
    ImportError::JobState {
        detail: format!("orphan GC incomplete: {}", detail.into()),
    }
}

fn resolve_scoped_path(path: &Path) -> Result<PathBuf, ImportError> {
    let mut missing = Vec::<OsString>::new();
    let mut cursor = path.to_path_buf();
    loop {
        match cursor.canonicalize() {
            Ok(mut resolved) => {
                for component in missing.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let Some(component) = cursor.file_name() else {
                    return Err(gc_incomplete(format!(
                        "import store path {} does not have an existing anchor",
                        path.display()
                    )));
                };
                missing.push(component.to_os_string());
                if !cursor.pop() {
                    return Err(gc_incomplete(format!(
                        "import store path {} does not have an existing anchor",
                        path.display()
                    )));
                }
            }
            Err(error) => {
                return Err(gc_incomplete(format!(
                    "import store path {} cannot be inspected: {error}",
                    path.display()
                )));
            }
        }
    }
}

fn validate_scope_paths(store: &ImportStore, bundle_root: &Path) -> Result<(), ImportError> {
    let bundle = bundle_root
        .canonicalize()
        .map_err(|error| gc_incomplete(format!("selected bundle cannot be inspected: {error}")))?;
    for (name, raw) in [
        ("staging", store.staging_root()),
        ("media", store.media_root()),
    ] {
        if raw.components().any(|component| {
            matches!(
                component,
                std::path::Component::CurDir | std::path::Component::ParentDir
            )
        }) {
            return Err(gc_incomplete(format!(
                "import {name} root {} is not a canonical scoped path",
                raw.display()
            )));
        }
    }
    let staging = resolve_scoped_path(store.staging_root())?;
    let media = resolve_scoped_path(store.media_root())?;
    for (name, raw, path) in [
        ("staging", store.staging_root(), &staging),
        ("media", store.media_root(), &media),
    ] {
        if *path == bundle || !path.starts_with(&bundle) {
            return Err(gc_incomplete(format!(
                "import {name} root {} is outside the selected bundle {}",
                path.display(),
                bundle.display()
            )));
        }
        if let Ok(metadata) = fs::symlink_metadata(raw)
            && !metadata.file_type().is_dir()
        {
            return Err(gc_incomplete(format!(
                "import {name} root {} is not a regular directory",
                raw.display()
            )));
        }
    }
    if staging.starts_with(&media) || media.starts_with(&staging) {
        return Err(gc_incomplete(
            "import staging and media roots overlap, so ownership is incomplete",
        ));
    }
    Ok(())
}

struct GcJobDir {
    import_id: ImportId,
    path: PathBuf,
    manifest: ImportManifest,
    manifest_bytes: Vec<u8>,
}

fn scan_gc_jobs(store: &ImportStore) -> Result<Vec<GcJobDir>, ImportError> {
    let metadata = match fs::symlink_metadata(store.staging_root()) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(gc_incomplete(format!(
                "import staging root cannot be inspected: {error}"
            )));
        }
    };
    if !metadata.file_type().is_dir() {
        return Err(gc_incomplete(
            "import staging root is not a regular directory",
        ));
    }
    let entries = fs::read_dir(store.staging_root())
        .map_err(|error| gc_incomplete(format!("import staging root cannot be listed: {error}")))?;
    let mut jobs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            gc_incomplete(format!("import staging entry cannot be listed: {error}"))
        })?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(gc_incomplete(
                "foreign import staging entry has non-unicode name",
            ));
        };
        let Some(hex) = name.strip_prefix("import-") else {
            return Err(gc_incomplete(format!(
                "foreign import staging entry `{name}` makes roots incomplete"
            )));
        };
        if hex.len() != 32
            || !hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(gc_incomplete(format!(
                "foreign import staging entry `{name}` makes roots incomplete"
            )));
        }
        let raw = u128::from_str_radix(hex, 16).map_err(|error| {
            gc_incomplete(format!("import staging entry `{name}` is invalid: {error}"))
        })?;
        let import_id = ImportId::new(raw);
        let file_type = entry.file_type().map_err(|error| {
            gc_incomplete(format!(
                "import staging entry `{name}` cannot be inspected: {error}"
            ))
        })?;
        if !file_type.is_dir() {
            return Err(gc_incomplete(format!(
                "import staging entry `{name}` is not a regular directory"
            )));
        }
        let recovery = read_import_recovery(store, import_id).map_err(|error| {
            gc_incomplete(format!(
                "import manifest for {import_id} cannot be read as a complete root: {error}"
            ))
        })?;
        let manifest_file = manifest_path(&entry.path());
        let manifest_bytes = fs::read(&manifest_file).map_err(|error| {
            gc_incomplete(format!(
                "import manifest {} cannot be re-read: {error}",
                manifest_file.display()
            ))
        })?;
        jobs.push(GcJobDir {
            import_id,
            path: entry.path(),
            manifest: recovery.manifest,
            manifest_bytes,
        });
    }
    jobs.sort_by_key(|job| job.import_id.raw());
    Ok(jobs)
}

fn assert_gc_jobs_unchanged(jobs: &[GcJobDir]) -> Result<(), ImportError> {
    for job in jobs {
        let path = manifest_path(&job.path);
        let bytes = fs::read(&path).map_err(|error| {
            gc_incomplete(format!(
                "import manifest {} changed or became unreadable during collection: {error}",
                path.display()
            ))
        })?;
        if bytes != job.manifest_bytes {
            return Err(gc_incomplete(format!(
                "import manifest {} changed during collection",
                path.display()
            )));
        }
    }
    Ok(())
}

fn digest_file(path: &Path) -> std::io::Result<ContentDigest> {
    let mut input = File::open(path)?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(ContentDigest::new(
        DigestAlgorithm::Sha256,
        &hasher.finalize(),
    ))
}

struct GcBlob {
    path: PathBuf,
    identity: String,
    roots: Option<BTreeSet<ProjectRawAssetRoot>>,
    manifest_protected: bool,
}

fn scan_gc_blobs(
    store: &ImportStore,
    project_roots: &BTreeMap<String, BTreeSet<ProjectRawAssetRoot>>,
    manifest_digests: &BTreeSet<String>,
) -> Result<(Vec<GcBlob>, usize), ImportError> {
    let sha_dir = store.blob_dir().join(DigestAlgorithm::Sha256.tag());
    let metadata = match fs::symlink_metadata(&sha_dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(error) => {
            return Err(gc_incomplete(format!(
                "sha256 blob directory cannot be inspected: {error}"
            )));
        }
    };
    if !metadata.file_type().is_dir() {
        return Err(gc_incomplete(
            "sha256 blob directory is not a regular directory",
        ));
    }
    let entries = fs::read_dir(&sha_dir).map_err(|error| {
        gc_incomplete(format!("sha256 blob directory cannot be listed: {error}"))
    })?;
    let mut blobs = Vec::new();
    let mut skipped_foreign = 0;
    for entry in entries {
        let entry = entry.map_err(|error| {
            gc_incomplete(format!("sha256 blob entry cannot be listed: {error}"))
        })?;
        let name = entry.file_name();
        let Some(hex) = name.to_str() else {
            skipped_foreign += 1;
            continue;
        };
        let canonical = hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !canonical {
            skipped_foreign += 1;
            continue;
        }
        let file_type = entry.file_type().map_err(|error| {
            gc_incomplete(format!("sha256 blob `{hex}` cannot be inspected: {error}"))
        })?;
        if !file_type.is_file() {
            skipped_foreign += 1;
            continue;
        }
        let identity = format!("{}:{hex}", DigestAlgorithm::Sha256.tag());
        let actual = digest_file(&entry.path()).map_err(|error| {
            gc_incomplete(format!("sha256 blob `{hex}` cannot be read: {error}"))
        })?;
        if actual.hex() != hex {
            skipped_foreign += 1;
            continue;
        }
        blobs.push(GcBlob {
            path: entry.path(),
            roots: project_roots.get(&identity).cloned(),
            manifest_protected: manifest_digests.contains(&identity),
            identity,
        });
    }
    blobs.sort_by(|left, right| left.identity.cmp(&right.identity));
    Ok((blobs, skipped_foreign))
}

fn validate_required_blob_digests(
    project_roots: &BTreeMap<String, BTreeSet<ProjectRawAssetRoot>>,
    manifest_digests: &BTreeSet<String>,
    blobs: &[GcBlob],
) -> Result<(), ImportError> {
    let verified: BTreeSet<&str> = blobs.iter().map(|blob| blob.identity.as_str()).collect();
    for digest in project_roots.keys().chain(manifest_digests.iter()) {
        if !verified.contains(digest.as_str()) {
            return Err(gc_incomplete(format!(
                "root or manifest digest `{digest}` has no verified canonical blob"
            )));
        }
    }
    Ok(())
}

fn validate_app_sidecar(
    path: &Path,
    name: &str,
    project_id: ProjectId,
    format: &str,
    entries_key: &str,
) -> Result<(), ImportError> {
    let bytes = fs::read(path).map_err(|error| {
        gc_incomplete(format!(
            "known bundle sidecar `{name}` cannot be read: {error}"
        ))
    })?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
        gc_incomplete(format!(
            "known bundle sidecar `{name}` is malformed: {error}"
        ))
    })?;
    let valid = value.as_object().is_some_and(|object| {
        object.len() == 3
            && object.get("format").and_then(serde_json::Value::as_str) == Some(format)
            && object.get("project_id").and_then(serde_json::Value::as_str)
                == Some(project_id.to_tagged().as_str())
            && object
                .get(entries_key)
                .is_some_and(serde_json::Value::is_array)
    });
    if !valid {
        return Err(gc_incomplete(format!(
            "known bundle sidecar `{name}` does not match its versioned ownership contract"
        )));
    }
    Ok(())
}

fn validate_main_project_file(
    path: &Path,
    bundle_root: &Path,
    saved_head: Option<&str>,
) -> Result<(), ImportError> {
    let Some(head) = saved_head else {
        return Err(gc_incomplete(
            "main.json is present without a saved HEAD snapshot",
        ));
    };
    let main = fs::read(path).map_err(|error| {
        gc_incomplete(format!(
            "known bundle project file `main.json` cannot be read: {error}"
        ))
    })?;
    let snapshot = fs::read(bundle_root.join("snapshots").join(head)).map_err(|error| {
        gc_incomplete(format!(
            "saved HEAD snapshot `{head}` for main.json validation cannot be read: {error}"
        ))
    })?;
    if main != snapshot {
        return Err(gc_incomplete(
            "main.json does not carry the exact current saved HEAD snapshot bytes",
        ));
    }
    Ok(())
}

fn reject_unknown_bundle_entries(
    store: &ImportStore,
    bundle_root: &Path,
    project_id: ProjectId,
    saved_head: Option<&str>,
) -> Result<(), ImportError> {
    let staging = resolve_scoped_path(store.staging_root())?;
    let media = resolve_scoped_path(store.media_root())?;
    let entries = fs::read_dir(bundle_root).map_err(|error| {
        gc_incomplete(format!(
            "bundle root {} cannot be listed: {error}",
            bundle_root.display()
        ))
    })?;
    for entry in entries {
        let entry = entry
            .map_err(|error| gc_incomplete(format!("bundle entry cannot be listed: {error}")))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(gc_incomplete(
                "non-unicode bundle entry makes roots incomplete",
            ));
        };
        if matches!(name, "HEAD" | "HEAD.lock" | "snapshots") {
            continue;
        }
        let resolved = resolve_scoped_path(&entry.path())?;
        if resolved == staging || resolved == media {
            continue;
        }
        let file_type = entry.file_type().map_err(|error| {
            gc_incomplete(format!(
                "bundle entry `{name}` cannot be inspected: {error}"
            ))
        })?;
        match name {
            "main.json" if file_type.is_file() => {
                validate_main_project_file(&entry.path(), bundle_root, saved_head)?;
            }
            "library-jobs.json" if file_type.is_file() => {
                validate_app_sidecar(
                    &entry.path(),
                    name,
                    project_id,
                    "synvelis-library-jobs/1",
                    "jobs",
                )?;
            }
            "plugin-docks.json" if file_type.is_file() => {
                validate_app_sidecar(
                    &entry.path(),
                    name,
                    project_id,
                    "synvelis-plugin-docks/1",
                    "panels",
                )?;
            }
            "plugin-state" if file_type.is_dir() => {}
            _ => {
                return Err(gc_incomplete(format!(
                    "unknown bundle root `{name}` makes roots incomplete"
                )));
            }
        }
    }
    Ok(())
}

fn reject_unknown_snapshot_history(
    bundle_root: &Path,
    observation: &synvelis_project::store::raw_asset_roots::ProjectRawAssetRootObservation,
) -> Result<(), ImportError> {
    let snapshots = bundle_root.join("snapshots");
    let expected = observation
        .saved
        .as_ref()
        .map(|saved| saved.state.head.as_str());
    let entries = match fs::read_dir(&snapshots) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if expected.is_some() {
                return Err(gc_incomplete("saved HEAD snapshot directory is missing"));
            }
            return Ok(());
        }
        Err(error) => {
            return Err(gc_incomplete(format!(
                "snapshot directory cannot be listed: {error}"
            )));
        }
    };
    for entry in entries {
        let entry = entry
            .map_err(|error| gc_incomplete(format!("snapshot entry cannot be listed: {error}")))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(gc_incomplete(
                "non-unicode snapshot history entry makes roots incomplete",
            ));
        };
        if Some(name) == expected {
            continue;
        }
        return Err(gc_incomplete(format!(
            "non-HEAD snapshot history entry `{name}` makes roots incomplete"
        )));
    }
    Ok(())
}

fn blob_retain_reason(
    roots: Option<&BTreeSet<ProjectRawAssetRoot>>,
    manifest_protected: bool,
) -> Option<BlobRetainReason> {
    if roots.is_some_and(|roots| roots.contains(&ProjectRawAssetRoot::Live)) {
        Some(BlobRetainReason::ReferencedByProject)
    } else if roots.is_some_and(|roots| roots.contains(&ProjectRawAssetRoot::History)) {
        Some(BlobRetainReason::ReferencedByHistory)
    } else if roots.is_some_and(|roots| roots.contains(&ProjectRawAssetRoot::Saved)) {
        Some(BlobRetainReason::ReferencedBySaved)
    } else if manifest_protected {
        Some(BlobRetainReason::ActiveImport)
    } else {
        None
    }
}

fn apply_gc_deletions(
    blobs: Vec<GcBlob>,
    jobs: &[GcJobDir],
    project: &Project,
    bundle_lease: &RawAssetMaintenanceLease,
    skipped_foreign_blobs: usize,
) -> Result<OrphanGcReport, ImportError> {
    let mut report = OrphanGcReport {
        skipped_foreign_blobs,
        ..OrphanGcReport::default()
    };
    for blob in blobs {
        if let Some(reason) = blob_retain_reason(blob.roots.as_ref(), blob.manifest_protected) {
            report.retained_blobs.push((blob.identity, reason));
        } else {
            if !bundle_lease.still_ours() {
                return Err(gc_incomplete("writer lease was lost before blob deletion"));
            }
            fs::remove_file(&blob.path).map_err(|e| io_import("delete orphan blob", e))?;
            report.deleted_blobs.push(blob.identity);
        }
    }

    for job in jobs {
        if job.manifest.stage == ImportStage::Committed
            && project.applied_imports.contains_key(&job.import_id)
        {
            if !bundle_lease.still_ours() {
                return Err(gc_incomplete(
                    "writer lease was lost before staging deletion",
                ));
            }
            fs::remove_dir_all(&job.path).map_err(|e| io_import("delete staging dir", e))?;
            report.deleted_staging.push(job.import_id);
        } else {
            report.retained_staging.push((
                job.import_id,
                if job.manifest.stage == ImportStage::Committed {
                    StagingRetainReason::CommittedNotApplied
                } else {
                    StagingRetainReason::Incomplete
                },
            ));
        }
    }

    report.deleted_blobs.sort();
    report
        .retained_blobs
        .sort_by(|left, right| left.0.cmp(&right.0));
    report.deleted_staging.sort_by_key(|id| id.raw());
    report.retained_staging.sort_by_key(|(id, _)| id.raw());
    if !bundle_lease.still_ours() {
        return Err(gc_incomplete("writer lease was lost during deletion"));
    }
    Ok(report)
}

/// Explicit orphan collection for one already identified local owner.
///
/// The scope is complete only when `store` lives inside `bundle_root`,
/// `snapshots` is that bundle's store, `controller` is the current project
/// owner, both writer leases are held, and Live + every reachable
/// Undo/Redo state + the immutable current Saved HEAD + every readable
/// import manifest can be reconciled. Any foreign, corrupt, changing, or
/// unknown root refuses the sweep before deletion. Only canonical regular
/// files under `blobs/sha256/` whose bytes measure their SHA-256 name and
/// which have no root are deleted.
///
/// The legacy [`gc_orphans`] entry remains rootless and refuses. This
/// scoped entry is explicit caller-driven maintenance; no automatic or
/// background collection is installed by calling it.
///
/// # Errors
/// [`ImportError::JobState`] when roots, ownership, or the writer lease is
/// incomplete; [`ImportError::Io`] when a selected deletion itself fails.
pub fn gc_orphans_scoped(
    store: &ImportStore,
    bundle_root: &Path,
    snapshots: &DirectoryBundleStore,
    controller: &mut ProjectController,
) -> Result<OrphanGcReport, ImportError> {
    validate_scope_paths(store, bundle_root)?;
    let project_id = controller.live().project_id;
    // Validate the concrete store before taking either lease. In particular,
    // a foreign `DirectoryBundleStore` must not receive even a transient
    // `HEAD.lock` merely because the caller selected it by mistake. The
    // authoritative observation is repeated after both leases are held.
    let pre_lease_observation = snapshots
        .observe_project_raw_asset_roots(bundle_root, project_id, controller)
        .map_err(|error| gc_incomplete(format!("project root observation failed: {error}")))?;
    reject_unknown_snapshot_history(bundle_root, &pre_lease_observation)?;
    reject_unknown_bundle_entries(
        store,
        bundle_root,
        project_id,
        pre_lease_observation
            .saved
            .as_ref()
            .map(|saved| saved.state.head.as_str()),
    )?;
    let bundle_lease = snapshots
        .try_acquire_raw_asset_maintenance_lease()
        .map_err(|error| gc_incomplete(format!("writer lease cannot be acquired: {error}")))?
        .ok_or_else(|| gc_incomplete("writer lease is held by another bundle writer"))?;
    let _import_lease = try_lock_import_write_exclusive(store)?
        .ok_or_else(|| gc_incomplete("writer lease is held by an active verified-import writer"))?;
    if !bundle_lease.still_ours() {
        return Err(gc_incomplete(
            "writer lease was lost before root collection",
        ));
    }
    let observed = snapshots
        .observe_project_raw_asset_roots(bundle_root, project_id, controller)
        .map_err(|error| gc_incomplete(format!("project root observation failed: {error}")))?;
    reject_unknown_snapshot_history(bundle_root, &observed)?;
    reject_unknown_bundle_entries(
        store,
        bundle_root,
        project_id,
        observed
            .saved
            .as_ref()
            .map(|saved| saved.state.head.as_str()),
    )?;
    let jobs = scan_gc_jobs(store)?;
    let project_roots: BTreeMap<String, BTreeSet<ProjectRawAssetRoot>> = observed
        .sha256
        .iter()
        .map(|(digest, roots)| (digest.to_string(), roots.clone()))
        .collect();
    let manifest_digests: BTreeSet<String> = jobs
        .iter()
        .filter_map(|job| {
            job.manifest
                .content_digest
                .as_ref()
                .map(ToString::to_string)
        })
        .collect();
    let (blobs, skipped_foreign_blobs) = scan_gc_blobs(store, &project_roots, &manifest_digests)?;
    validate_required_blob_digests(&project_roots, &manifest_digests, &blobs)?;

    let rechecked = snapshots
        .observe_project_raw_asset_roots(bundle_root, project_id, controller)
        .map_err(|error| gc_incomplete(format!("project root observation changed: {error}")))?;
    if rechecked != observed {
        return Err(gc_incomplete("project roots changed during collection"));
    }
    reject_unknown_snapshot_history(bundle_root, &rechecked)?;
    reject_unknown_bundle_entries(
        store,
        bundle_root,
        project_id,
        rechecked
            .saved
            .as_ref()
            .map(|saved| saved.state.head.as_str()),
    )?;
    assert_gc_jobs_unchanged(&jobs)?;
    if !bundle_lease.still_ours() {
        return Err(gc_incomplete("writer lease was lost before deletion"));
    }

    apply_gc_deletions(
        blobs,
        &jobs,
        controller.live(),
        &bundle_lease,
        skipped_foreign_blobs,
    )
}

/// Refuses collection through the legacy rootless API.
///
/// The current project and storage paths cannot establish complete
/// reachability or exclusivity against bundle/media writers. Unlike the
/// old behavior, this entry does not inspect, prune, or delete anything,
/// including applied staging jobs that might previously have been removed.
///
/// # Errors
/// Always returns [`ImportError::JobState`] for an incomplete collection
/// scope before accessing the filesystem.
pub fn gc_orphans(_store: &ImportStore, _project: &Project) -> Result<OrphanGcReport, ImportError> {
    Err(ImportError::JobState {
        detail:
            "orphan GC refused: complete roots and a current exclusive writer lease are required"
                .to_owned(),
    })
}

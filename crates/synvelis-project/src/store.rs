//! Persistence: the `ProjectStore` port plus two implementations.
//!
//! The snapshot envelope is strict (`deny_unknown_fields`), versioned, and
//! serialized deterministically (declaration-ordered fields, `BTreeMap`
//! sorted keys). Bundle-scoped *sidecars* (`save_sidecar`/`read_sidecar`)
//! carry mutable app-owned documents alongside the snapshots — they publish
//! with `Replace` semantics instead of the immutable `CreateNew` snapshots
//! use. `DirectoryBundleStore` follows the architecture's save
//! protocol through `ruviform-io-file`'s staged publish:
//! `StagedFile` → `SealedFile` → classified `publish` — snapshots are
//! immutable (`PublishMode::CreateNew`), HEAD is atomically replaced.
//! An accepted same-name collision re-publishes the kept bytes
//! (`Replace`): the save only completes when the snapshot's own
//! directory-entry durability is (re-)established, so an existing
//! name is never trusted as proof of it.
//! A failure reports its classified effect: `NotPublished` leaves the
//! previous HEAD intact, while `Published`/`Indeterminate` may have
//! already repointed it — `head()` remains the honest readback.

use std::{
    collections::BTreeMap,
    fmt, fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use ruviform_io_file::{
    Durability, PublishEffect, PublishFailure, PublishFailureKind, PublishMode, PublishOptions,
    StagedFile,
};
use serde::{Deserialize, Serialize};

use crate::{controller::ProjectRevision, error::Error, id::ProjectId, project::Project};

/// Read-only project media root observations for a local bundle.
pub mod raw_asset_roots;
/// Durable recording reservation retirement metadata and allocator evidence.
pub mod recording_reservations;

/// The schema version this build writes. Reading accepts every version
/// reachable through `crate::migration`'s ordered step registry.
/// v2 adds `Project::control` (the issue-#40 Parameter Control Model);
/// v3 replaces the clip anchor/offset pair with the normalized
/// placement+playback contract and adds the comping registry (MD-A).
/// v4 adds `Project::notes` — the clip-local note entities anchoring
/// `ControlOwner::Note` (issue #43). v5 adds `Project::midi_sources` —
/// project-owned MIDI note sequences sharing the `SourceId` space
/// (issue #52). v6 adds `Project::routing` — the Semantic Routing
/// Model (issue #104); v5 bodies are read through the ordered
/// migration registry which projects the legacy clip→master route.
/// v7 splits `ControlScope` into `ControlOwner` +
/// `AutomationTimeScope` + `ParameterRole` (issue #121); v6 bodies are
/// read through the same registry which projects the legacy scope
/// into owner + derived time scope. v8 seeds the bootstrap
/// master-strip fader `ParameterTarget` (synvelis#185); v7 bodies are
/// read through the same registry which inserts the well-known
/// target when absent. v9 adds `Project::smf_documents` — SMF
/// provenance documents for imported MIDI sources (issue #126); v8
/// bodies are read through the same registry which needs no
/// projection (the map defaults empty). v10 registers the strip
/// channel parameter set — `Fader`/`Pan`/`Mute`/`Solo`
/// `ParameterTarget`s on every strip (issue #122); v9 bodies are read
/// through the same registry which seeds the missing roles. v11 types
/// the asset-digest contract — `Asset.digest`/`Source.content_digest`/
/// `AppliedImport.content_hash` stay verbatim strings classified by
/// `project::AssetDigest`, and applied-import receipts must name live
/// asset/source entities with non-empty digests (synvelis#86); v10
/// and older bodies are read through the same registry which enforces
/// that integrity floor without rewriting any digest. v12 adds
/// `Project::monitoring` — authored Arm/Monitor/channel-map/lane
/// declarations and punch marks (synvelis#117); v11 and older bodies
/// are read through the same registry which needs no projection (the
/// map defaults empty — v11 carried no monitor declarations). v13 adds
/// `Project::plugin_instances` — the persisted plugin-instance
/// identity store with its own monotonic u64 watermark (Issue #101,
/// PC-C4-05); v12 and older bodies are read through the same registry
/// which backfills one identity per `Resolved` processor in
/// `ProcessorId` order.
/// New maps are `#[serde(default)]`, so an older body still
/// deserializes; each version bump records the intentional format
/// advance. v1–v4 snapshots are not migrated.
/// v14 adds `Project::variant_sets` (synvelis#278 Creative Branch
/// variant model) — `#[serde(default)]`, so the v13→v14 step is a
/// pass-through.
/// v15 adds `Project::render_policy` (synvelis#518 declared render
/// preference, opaque JSON owned semantically by synvelis-render's
/// `PolicyPatch`) — `#[serde(default)]`, so the v14→v15 step is a
/// pass-through.
/// v16 canonicalizes the fixed persisted spec of internal strip
/// channel/send-level control targets (synvelis#122): the v15→v16
/// step rewrites `kind`/`mapping`/`time_scope` to the canonical values
/// and clears `capability`, preserving IDs, owners, roles, names and
/// authored base values.
/// v17 adds `SmfDocument::provenance` (synvelis#1007 SMF raw source
/// bytes / opaque chunk inventory) — `#[serde(default)]`, so the
/// v16→v17 step is a pass-through and pre-v17 documents simply carry
/// no byte-identity path.
/// v18 adds project cues (#1056). Older snapshots have no cues.
/// v19 adds an optional visual-only reference edition.
/// v20 adds authored absolute-time `RandomHoldV1` modulation sources.
/// v21 adds authored, non-playable SMPTE SMF original references.
/// v22 adds bounded, stamp-preserving live MIDI Takes (#1133).
/// v23 adds full-length SMPTE clips in the normal arrangement lane order.
/// v24 adds authored Note On velocity overrides on individual clips (#280).
/// v25 distinguishes path-based solo in new projects from the legacy strip policy.
/// v26 adds optional revision-owned opaque preset state references to plugin instances.
/// v27 adds explicit verified derived pre-fader frozen track bindings (#1046).
/// v28 adds explicit non-automatable Solo Safe / per-pre-send source-mute policy (#1516).
/// v29 adds separately authored, non-destructive automation bake results (#1536).
/// v30 adds project-local logical MIDI controller sources and authored mappings (#1496).
/// v31 adds explicit unplaced `NativeOnly` recording observations (#1538).
/// v32 adds explicit retained Punch Handle provenance and Body-only adoption (#1521).
pub const SCHEMA_VERSION: u32 = 34;

/// Versioned snapshot wrapper. Unknown fields are rejected on load so a
/// newer format fails loudly instead of being silently degraded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotEnvelope {
    /// Snapshot schema version (must equal [`SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// The project's stable identity.
    pub project_id: ProjectId,
    /// Live revision at save time.
    pub revision: ProjectRevision,
    /// The complete project aggregate.
    pub project: Project,
}

/// How long a `HEAD.lock` file is trusted as held by a live writer
/// before a contender may break it as stale (syn-io-02-head-cas).
///
/// The lock guards only the read-compare-publish critical section —
/// two staged publishes of small files — so tens of seconds is
/// already far beyond any legitimate hold. A crashed writer's lock
/// becomes breakable once its recorded creation time is older than
/// this.
pub const HEAD_LOCK_STALE_AFTER: Duration = Duration::from_secs(20);

/// How long [`ProjectStore::save_cas`] waits for a *fresh* `HEAD.lock`
/// before reporting [`HeadCasError::Store`]. Deliberately longer than
/// [`HEAD_LOCK_STALE_AFTER`] so a wedged lock is broken and the call
/// proceeds within a single attempt instead of erroring first.
pub const HEAD_LOCK_BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// Poll interval while waiting on a held `HEAD.lock`.
const HEAD_LOCK_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Monotonic suffix for unique lock tokens and stale-lock aside names.
static LOCK_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Failure of [`ProjectStore::save_cas`].
///
/// Unlike [`Error`], this type keeps the expected-head conflict
/// structured so a caller can distinguish "HEAD moved under me"
/// (retryable after reload) from ordinary store failures — a CAS
/// conflict is never reported as success, and never disguised as a
/// generic I/O error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadCasError {
    /// The store's HEAD no longer names `expected` — a competing
    /// writer (or external edit) moved it between the caller's read
    /// and this save. `actual` is the HEAD observed inside the
    /// critical section (`None` = absent). No HEAD repoint happened;
    /// the snapshot publish is skipped entirely on this path, so no
    /// orphan is left behind either.
    Conflict {
        /// The HEAD name the caller asserted (`None` = asserted absent).
        expected: Option<String>,
        /// The HEAD name actually observed (`None` = absent).
        actual: Option<String>,
    },
    /// The store does not implement expected-head CAS — the default
    /// [`ProjectStore::save_cas`] body. Callers that require the
    /// guarantee must use a store known to implement it
    /// ([`DirectoryBundleStore`], [`InMemoryStore`]).
    Unsupported,
    /// Any other failure: lock acquisition, snapshot publish, HEAD
    /// publish, or I/O. The wrapped [`Error`] keeps the existing
    /// store classification (publish effect/phase/durability).
    Store(Error),
}

impl fmt::Display for HeadCasError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict { expected, actual } => write!(
                f,
                "head CAS conflict: expected {expected:?}, actual {actual:?}"
            ),
            Self::Unsupported => write!(f, "store does not support head CAS"),
            Self::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for HeadCasError {}

impl From<Error> for HeadCasError {
    fn from(err: Error) -> Self {
        Self::Store(err)
    }
}

impl From<HeadCasError> for Error {
    fn from(err: HeadCasError) -> Self {
        match err {
            HeadCasError::Conflict { expected, actual } => Self::Store(format!(
                "head CAS conflict: expected {expected:?}, actual {actual:?}"
            )),
            HeadCasError::Unsupported => Self::Store("store does not support head CAS".to_owned()),
            HeadCasError::Store(e) => e,
        }
    }
}

/// Persistence port: stores canonical snapshot bytes and a HEAD pointer.
pub trait ProjectStore {
    /// Persists `bytes` immutably and repoints HEAD, returning the
    /// snapshot name.
    ///
    /// # Errors
    /// Any I/O/store failure. A `NotPublished` effect leaves the
    /// previous HEAD intact; `Published`/`Indeterminate` effects mean
    /// HEAD may already have been repointed — re-read `head()` to
    /// reconcile instead of assuming the old pointer.
    fn save(
        &mut self,
        project_id: &str,
        revision: ProjectRevision,
        bytes: &[u8],
    ) -> Result<String, Error>;

    /// Persists `bytes` immutably and repoints HEAD **only if** HEAD
    /// still names `expected_head` — the expected-head compare-and-swap
    /// (syn-io-02-head-cas).
    ///
    /// `expected_head` is exactly what [`Self::head`] reports: the
    /// snapshot name HEAD currently points at, or `None` to assert
    /// HEAD is absent. The comparison happens inside the store's
    /// mutual-exclusion boundary, so two cooperating `save_cas`
    /// callers on the same root cannot both observe the same expected
    /// HEAD and both commit — the loser receives
    /// [`HeadCasError::Conflict`] instead of silently repointing HEAD
    /// (the lost-update `save` cannot prevent).
    ///
    /// The default implementation returns
    /// [`HeadCasError::Unsupported`]; stores that cannot honor the
    /// precondition must not silently degrade to unconditional
    /// `save`. [`DirectoryBundleStore`] implements the contract with a
    /// `HEAD.lock` create-new mutex plus stale-lock breaking;
    /// [`InMemoryStore`] mirrors the same compare semantics.
    ///
    /// # Errors
    /// [`HeadCasError::Conflict`] when HEAD moved, `Unsupported` when
    /// the store lacks CAS, [`HeadCasError::Store`] for any other
    /// failure — same publish-effect honesty rules as [`Self::save`]
    /// (`NotPublished` leaves HEAD intact; `Published`/
    /// `Indeterminate` may already have repointed it — re-read
    /// `head()`).
    fn save_cas(
        &mut self,
        project_id: &str,
        expected_head: Option<&str>,
        revision: ProjectRevision,
        bytes: &[u8],
    ) -> Result<String, HeadCasError> {
        let _ = (project_id, expected_head, revision, bytes);
        Err(HeadCasError::Unsupported)
    }

    /// The snapshot name HEAD currently points at.
    ///
    /// # Errors
    /// Store read failures.
    fn head(&self) -> Result<Option<String>, Error>;

    /// Reads a snapshot by name.
    ///
    /// # Errors
    /// Missing snapshot or read failure.
    fn read_snapshot(&self, name: &str) -> Result<Vec<u8>, Error>;

    /// Persists a mutable bundle-scoped sidecar document (e.g. an
    /// app-owned ledger snapshot) — `name` is a single file name like
    /// `"library-jobs.json"`, never a path. Unlike snapshots, sidecars
    /// are *replaced* in place through the same staged publish —
    /// they are the bundle's mutable document surface, while snapshots
    /// stay immutable by name.
    ///
    /// The default returns [`Error::Store`]; stores without a sidecar
    /// surface must not silently fabricate one.
    ///
    /// # Errors
    /// Invalid name or I/O/store failure — same publish-effect
    /// honesty rules as [`Self::save`].
    fn save_sidecar(&mut self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        let _ = (name, bytes);
        Err(Error::Store("store does not support sidecars".to_owned()))
    }

    /// Reads a sidecar — `Ok(None)` when absent. Absent is not an
    /// error: the writer only creates the sidecar on its first save.
    ///
    /// # Errors
    /// Invalid name or read failure.
    fn read_sidecar(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let _ = name;
        Ok(None)
    }

    /// Read a size-bounded sidecar. Concrete disk stores enforce the
    /// bound before an unbounded allocation; the compatibility default
    /// validates the bytes from the existing sidecar port.
    ///
    /// # Errors
    /// Read failure or bytes outside the supplied budget.
    fn read_sidecar_bounded(&self, name: &str, limit: usize) -> Result<Option<Vec<u8>>, Error> {
        let bytes = self.read_sidecar(name)?;
        if bytes.as_ref().is_some_and(|bytes| bytes.len() > limit) {
            return Err(Error::Store(format!("sidecar {name} exceeds read budget")));
        }
        Ok(bytes)
    }
}

/// Rejects anything that is not a plain file name under the bundle
/// root — sidecars sit alongside `HEAD`, so separators, `..`
/// traversal, and the store's own layout names are all refused.
fn check_sidecar_name(name: &str) -> Result<(), Error> {
    let reserved = name == "HEAD" || name == "snapshots" || name.starts_with("HEAD.lock");
    if name.is_empty() || name.contains(['/', '\\']) || name.contains("..") || reserved {
        return Err(Error::Store(format!("invalid sidecar name: {name}")));
    }
    Ok(())
}

fn check_sidecar_write_name(name: &str) -> Result<(), Error> {
    check_sidecar_name(name)?;
    if name == recording_reservations::RECORDING_RETIREMENTS_SIDECAR {
        return Err(Error::Store(
            "recording reservation retirement requires its dedicated authority".into(),
        ));
    }
    Ok(())
}

/// Deterministic snapshot file name for a revision.
#[must_use]
pub fn snapshot_name(revision: ProjectRevision) -> String {
    format!("r{}.json", revision.0)
}

/// Parses a canonical snapshot name back into its revision — the
/// inverse of [`snapshot_name`]. Non-canonical names (`r01.json`,
/// foreign prefixes, missing suffix) return `None` rather than being
/// silently accepted.
#[must_use]
pub fn snapshot_revision(name: &str) -> Option<ProjectRevision> {
    let rev = name
        .strip_prefix('r')?
        .strip_suffix(".json")?
        .parse::<u64>()
        .ok()?;
    (snapshot_name(ProjectRevision(rev)) == name).then_some(ProjectRevision(rev))
}

/// The revision the store's HEAD snapshot records.
///
/// `Ok(None)` means the store has no HEAD (never saved). A HEAD that
/// exists but does not name a canonical `r<rev>.json` snapshot is a
/// store integrity problem and returns [`Error::Store`] — callers must
/// not treat it as "unsaved".
///
/// # Errors
/// Store read failures or a non-canonical HEAD snapshot name.
pub fn head_revision(store: &dyn ProjectStore) -> Result<Option<ProjectRevision>, Error> {
    match store.head()? {
        None => Ok(None),
        Some(name) => snapshot_revision(&name)
            .map(Some)
            .ok_or_else(|| Error::Store(format!("HEAD names non-canonical snapshot: {name}"))),
    }
}

/// How an existing snapshot at the target name relates to incoming
/// bytes.
enum SnapshotCollision {
    /// Byte-identical, or the same logical snapshot whose stored
    /// `id_watermark` is at least the incoming one — the stored
    /// bytes are the winner. The durable-publish guarantee is still
    /// owed: existence proves nothing about directory-entry
    /// durability, so the stored bytes are re-published.
    Satisfied,
    /// The same logical snapshot — [`SnapshotEnvelope`] identical
    /// modulo `Project::id_watermark` — carrying a newer watermark.
    /// The incoming bytes are the winner: they refresh the file so
    /// the monotone watermark record is not lost.
    Refresh,
    /// Different content under the immutable name — a real conflict.
    Conflict,
}

/// Classifies an existing snapshot's bytes against an incoming save.
///
/// `ProjectController::save` stamps `id_watermark = generator.peek()`
/// into the envelope, so `draw_raw_id` reservations made since the
/// last apply change the canonical bytes of the *same* revision —
/// and a journaled committed state can likewise differ from what a
/// crashed save published. Two envelopes that differ only in that
/// bookkeeping field are the same logical snapshot: the watermark
/// record is monotone, so the file may advance to the newer bytes
/// ([`SnapshotCollision::Refresh`]) or keep the newer record it
/// already holds ([`SnapshotCollision::Satisfied`]). Genuinely
/// different content under the same immutable name — a stale writer,
/// a foreign project, or corrupt bytes — is a real conflict.
///
/// The classification only decides *which bytes* the immutable name
/// must end up holding; both accepted outcomes still owe the
/// `FileAndDirectorySync` publish before HEAD may advance — the
/// file's prior existence is no proof the earlier publish ever
/// completed its directory sync.
fn snapshot_collision(existing: &[u8], incoming: &[u8]) -> SnapshotCollision {
    if existing == incoming {
        return SnapshotCollision::Satisfied;
    }
    let (Ok(mut stored), Ok(mut next)) = (
        serde_json::from_slice::<SnapshotEnvelope>(existing),
        serde_json::from_slice::<SnapshotEnvelope>(incoming),
    ) else {
        return SnapshotCollision::Conflict;
    };
    let stored_watermark = stored.project.id_watermark;
    let next_watermark = next.project.id_watermark;
    stored.project.id_watermark = 0;
    next.project.id_watermark = 0;
    if stored != next {
        return SnapshotCollision::Conflict;
    }
    if next_watermark > stored_watermark {
        SnapshotCollision::Refresh
    } else {
        SnapshotCollision::Satisfied
    }
}

/// Worker-prepared bytes and owned temporary sibling. Dropping it never
/// publishes a snapshot or HEAD.
pub struct StagedFrozenSave {
    snapshot: crate::FrozenSaveSnapshot,
    sealed: ruviform_io_file::SealedFile,
    replacement: Option<ruviform_io_file::SealedFile>,
}

impl StagedFrozenSave {
    /// The exact version this staging receipt is allowed to publish.
    #[must_use]
    pub const fn snapshot(&self) -> &crate::FrozenSaveSnapshot {
        &self.snapshot
    }
}

/// Owned temporary sibling of an explicitly named bundle sidecar.
pub struct StagedFrozenSidecar(ruviform_io_file::SealedFile);

/// Proof returned only after the existing HEAD CAS and durability fence.
pub struct FrozenSaveHead {
    snapshot: crate::FrozenSaveSnapshot,
    expected: Option<String>,
    head: String,
}

impl FrozenSaveHead {
    /// The exact version associated with the landed HEAD.
    #[must_use]
    pub const fn snapshot(&self) -> &crate::FrozenSaveSnapshot {
        &self.snapshot
    }
    pub(crate) fn into_parts(self) -> (crate::FrozenSaveSnapshot, Option<String>, String) {
        (self.snapshot, self.expected, self.head)
    }
    /// The predecessor HEAD observed under the lock.
    #[must_use]
    pub fn expected(&self) -> Option<&str> {
        self.expected.as_deref()
    }
    /// The snapshot named by the landed HEAD.
    #[must_use]
    pub fn head(&self) -> &str {
        &self.head
    }
}

/// Exact outcome of the deferred save's single, non-waiting HEAD attempt.
#[derive(Debug)]
pub enum FrozenSaveCasError {
    /// Existing lock. No waiting, stale-lock breaking or HEAD write occurred.
    Busy,
    /// The existing compare step rejected the requested predecessor.
    Conflict {
        /// The HEAD the job carried.
        expected: Option<String>,
        /// The HEAD observed in the critical section.
        actual: Option<String>,
    },
    /// Failed before attempting to replace HEAD; the staged snapshot may be orphaned.
    BeforeHead(Error),
    /// HEAD publication was attempted, but its durable result is unconfirmed.
    DurabilityUnconfirmed(Error),
}

/// Directory-bundle store: `<root>/snapshots/<name>` + `<root>/HEAD`.
pub struct DirectoryBundleStore {
    root: PathBuf,
}

impl DirectoryBundleStore {
    /// Open an existing bundle without creating any directories. This does not
    /// validate or pin its HEAD; use the read or save contract for that operation.
    ///
    /// # Errors
    /// Returns a store error if the snapshots directory is absent or inaccessible.
    pub fn open_existing(root: impl AsRef<Path>) -> Result<Self, Error> {
        let store = Self {
            root: root.as_ref().to_path_buf(),
        };
        let metadata = fs::metadata(store.snapshots_dir())
            .map_err(|e| Error::Store(format!("open bundle snapshots: {e}")))?;
        if !metadata.is_dir() {
            return Err(Error::Store("bundle snapshots is not a directory".into()));
        }
        Ok(store)
    }

    /// Opens (creating if needed) a bundle directory.
    ///
    /// # Errors
    /// I/O failures creating the directory tree.
    pub fn create(root: impl AsRef<Path>) -> Result<Self, Error> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(root.join("snapshots"))
            .map_err(|e| Error::Store(format!("create bundle: {e}")))?;
        Ok(Self { root })
    }

    /// Opens the bundle-owned plugin-state store at
    /// `<bundle>/plugin-state`, creating its immutable object directories
    /// when needed. Keeping this factory here makes the bundle store the
    /// single owner of the bundle layout; callers never assemble the
    /// subtree path themselves.
    ///
    /// # Errors
    /// [`crate::plugin_state::PluginStateStoreError`] on filesystem errors.
    pub fn plugin_state_store(
        &self,
    ) -> Result<
        crate::plugin_state::DirectoryPluginStateStore,
        crate::plugin_state::PluginStateStoreError,
    > {
        crate::plugin_state::DirectoryPluginStateStore::create(self.root.join("plugin-state"))
    }

    /// Bind a lazy read view of the bundle-owned plugin-state location
    /// without creating directories, validating HEAD, or changing the
    /// legacy save contract. Missing/corrupt objects remain ordinary
    /// typed read errors; later writer publication is visible through
    /// this same location. Call `plugin_state_store` for creation and
    /// publication instead.
    #[must_use]
    pub fn plugin_state_read_view(&self) -> crate::plugin_state::DirectoryPluginStateStore {
        crate::plugin_state::DirectoryPluginStateStore::bind_root(self.root.join("plugin-state"))
    }

    /// Stages `bytes` and publishes at `path` with the requested
    /// `mode`/`durability` — atomic visibility required
    /// (`VisibilityRequirement::RequireAtomic`).
    ///
    /// `Ok` is returned only when every requested guarantee was
    /// achieved; failures keep the [`PublishFailure`] classification
    /// so the caller can decide recovery before mapping to
    /// [`Error::Store`].
    fn publish_staged(
        path: &Path,
        bytes: &[u8],
        mode: PublishMode,
        durability: Durability,
    ) -> Result<(), PublishStepError> {
        let sealed = Self::seal_staged(path, bytes)?;
        Self::publish_sealed(sealed, mode, durability)
    }

    fn seal_staged(
        path: &Path,
        bytes: &[u8],
    ) -> Result<ruviform_io_file::SealedFile, PublishStepError> {
        let mut staged = StagedFile::create(path).map_err(PublishStepError::Stage)?;
        if let Err(source) = staged.write_all(bytes) {
            let temp = staged.temp_path().map(Path::to_path_buf);
            return Err(PublishStepError::Write { source, temp });
        }
        Ok(staged.seal())
    }

    fn publish_sealed(
        sealed: ruviform_io_file::SealedFile,
        mode: PublishMode,
        durability: Durability,
    ) -> Result<(), PublishStepError> {
        let mut receipt = sealed
            .publish(PublishOptions::new(mode, durability))
            .map_err(PublishStepError::Publish)?;
        // A retained temp after a successful publish is an orphan;
        // best-effort cleanup never changes the publish result.
        if let Some(handle) = receipt.take_recovery_handle() {
            let _ = handle.cleanup();
        }
        Ok(())
    }

    /// Maps a staged-publish failure into [`Error::Store`],
    /// transcribing the full `PublishFailure` classification
    /// (phase/kind/effect/achieved durability/operation id) plus the
    /// staged temp path.
    ///
    /// A `NotPublished`/`Published` leftover is cleaned up
    /// best-effort; an `Indeterminate` leftover is preserved for
    /// recovery and never auto-deleted (the `ruviform-io-file`
    /// contract).
    fn publish_error(path: &Path, error: PublishStepError) -> Error {
        match error {
            PublishStepError::DeferredCollision => {
                Error::Store("frozen save collision requires explicit retry".to_owned())
            }
            PublishStepError::Stage(e) => {
                Error::Store(format!("stage create {}: {e}", path.display()))
            }
            PublishStepError::Write { source, temp } => {
                let temp = temp.map_or_else(|| "unknown".to_owned(), |p| p.display().to_string());
                Error::Store(format!(
                    "stage write {}: {source}; temp {temp}",
                    path.display()
                ))
            }
            PublishStepError::Publish(mut failure) => {
                if failure.effect() != PublishEffect::Indeterminate
                    && let Some(handle) = failure.take_recovery_handle()
                {
                    let _ = handle.cleanup();
                }
                let temp = failure
                    .info()
                    .temp_path()
                    .map_or_else(|| "unknown".to_owned(), |p| p.display().to_string());
                let cause = std::error::Error::source(&failure)
                    .map_or_else(String::new, |s| format!("; cause {s}"));
                Error::Store(format!(
                    "publish {}: {failure}; temp {temp}{cause}",
                    path.display()
                ))
            }
        }
    }

    fn snapshots_dir(&self) -> PathBuf {
        self.root.join("snapshots")
    }

    /// Publishes the immutable snapshot `r<revision>.json` and
    /// returns its name. Shared by the unconditional `save` path and
    /// the CAS path — the collision/durability rules are identical;
    /// only the HEAD precondition differs.
    fn publish_snapshot(&self, revision: ProjectRevision, bytes: &[u8]) -> Result<String, Error> {
        let name = snapshot_name(revision);
        let target = self.snapshots_dir().join(&name);
        Self::publish_snapshot_using(
            &target,
            &name,
            bytes,
            false,
            || {
                Self::publish_staged(
                    &target,
                    bytes,
                    PublishMode::CreateNew,
                    Durability::FileAndDirectorySync,
                )
            },
            |winning| {
                Self::publish_staged(
                    &target,
                    winning,
                    PublishMode::Replace,
                    Durability::FileAndDirectorySync,
                )
            },
        )
    }

    fn publish_snapshot_using(
        target: &Path,
        name: &str,
        bytes: &[u8],
        exact: bool,
        create: impl FnOnce() -> Result<(), PublishStepError>,
        replace: impl FnOnce(&[u8]) -> Result<(), PublishStepError>,
    ) -> Result<String, Error> {
        match create() {
            Ok(()) => {}
            // Immutable snapshots are idempotent under retry: an
            // existing snapshot holding the same logical content is
            // accepted (a crash between the original snapshot
            // publish and the HEAD repoint leaves an orphan that
            // recovery legitimately restores to, and `id_watermark`
            // bookkeeping may advance the same revision's bytes —
            // see `snapshot_collision`). Acceptance is not a skip:
            // the kept bytes are re-published so this save still
            // owes — and re-establishes — the full durability
            // guarantee on the snapshot's own directory entry.
            Err(PublishStepError::Publish(mut failure))
                if failure.kind() == PublishFailureKind::DestinationExists =>
            {
                if failure.effect() != PublishEffect::Indeterminate
                    && let Some(handle) = failure.take_recovery_handle()
                {
                    let _ = handle.cleanup();
                }
                match fs::read(target) {
                    Err(e) => {
                        // The refused publish left the destination
                        // untouched but we cannot prove equivalence —
                        // surface the read error rather than masking
                        // it behind the collision.
                        return Err(Error::Store(format!(
                            "publish {}: {failure}; snapshot exists but could not be read to resolve: {e}",
                            target.display()
                        )));
                    }
                    Ok(existing) => {
                        // Content-verified winner bytes: the stored
                        // bytes for `Satisfied` (byte-identical, or
                        // the stored newer watermark is kept), the
                        // incoming bytes for `Refresh`. Accepting
                        // the collision re-publishes the winner
                        // through the full staged pipeline — the only
                        // public operation that re-establishes
                        // `FileAndDirectorySync` for this directory
                        // entry. A bare existing name is never taken
                        // as proof of achieved durability, and a
                        // failed re-publish propagates instead of
                        // letting HEAD advance onto an undurable name.
                        let winning: &[u8] = match snapshot_collision(&existing, bytes) {
                            SnapshotCollision::Satisfied if !exact || existing == bytes => {
                                existing.as_slice()
                            }
                            SnapshotCollision::Satisfied => {
                                return Err(Error::Store(
                                    "frozen save collision: existing snapshot bytes differ".into(),
                                ));
                            }
                            SnapshotCollision::Refresh => bytes,
                            SnapshotCollision::Conflict => {
                                return Err(Self::publish_error(
                                    target,
                                    PublishStepError::Publish(failure),
                                ));
                            }
                        };
                        replace(winning).map_err(|e| Self::publish_error(target, e))?;
                    }
                }
            }
            Err(e) => return Err(Self::publish_error(target, e)),
        }
        Ok(name.to_owned())
    }

    /// Repoints `HEAD` at `name` — the unconditional `Replace`
    /// publish shared by `save` and the CAS critical section.
    fn publish_head(&self, name: &str) -> Result<(), Error> {
        let path = self.root.join("HEAD");
        Self::publish_staged(
            &path,
            name.as_bytes(),
            PublishMode::Replace,
            Durability::FileAndDirectorySync,
        )
        .map_err(|e| Self::publish_error(&path, e))
    }

    // ----- HEAD lock (save_cas mutual exclusion) -----
    //
    // `HEAD.lock` is acquired with an atomic `CreateNew` publish —
    // the only no-replace primitive the File API exposes — and held
    // across the read-compare-publish critical section. The lock file
    // carries `created_ns` + a unique `token`; a contender that finds
    // it may break it once it is older than [`HEAD_LOCK_STALE_AFTER`]
    // by renaming it aside (atomic claim — only one contender's
    // rename wins) and deleting the aside. Release is
    // verify-then-delete so a broken-and-recreated lock belonging to
    // another writer is never removed.

    /// Path of the HEAD mutual-exclusion lock file.
    fn head_lock_path(&self) -> PathBuf {
        self.root.join("HEAD.lock")
    }

    /// Freshness classification of an existing `HEAD.lock`.
    fn head_lock_state(path: &Path) -> HeadLockState {
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return HeadLockState::Gone,
            // Unreadable (permissions, not-a-file, …) cannot prove a
            // live holder — treat as breakable; the break itself
            // surfaces real rename errors.
            Err(_) => return HeadLockState::Stale,
        };
        let created_ns = content
            .lines()
            .find_map(|line| line.strip_prefix("created_ns=")?.parse::<u128>().ok());
        let Some(created_ns) = created_ns else {
            // Malformed content cannot prove freshness — breakable.
            return HeadLockState::Stale;
        };
        let age = now_unix_nanos().saturating_sub(created_ns);
        if age > HEAD_LOCK_STALE_AFTER.as_nanos() {
            HeadLockState::Stale
        } else {
            HeadLockState::Held
        }
    }

    /// Claims a stale/absent `HEAD.lock` by renaming it to a unique
    /// aside name and deleting the aside. The rename is the atomic
    /// arbitration: only one contender moves the source, the rest see
    /// `NotFound` and simply retry `CreateNew`.
    fn break_head_lock(path: &Path) -> Result<(), Error> {
        let aside = path.with_file_name(format!(
            "HEAD.lock.stale-{}-{}-{}",
            std::process::id(),
            LOCK_COUNTER.fetch_add(1, Ordering::Relaxed),
            now_unix_nanos()
        ));
        match fs::rename(path, &aside) {
            Ok(()) => {
                // The aside is normally the lock file; remove_dir_all
                // covers the degenerate case of `HEAD.lock` being a
                // directory so no `*.stale-*` garbage is left behind.
                let _ = fs::remove_file(&aside).or_else(|_| fs::remove_dir_all(&aside));
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::Store(format!(
                "break stale HEAD lock {}: {e}",
                path.display()
            ))),
        }
    }

    /// Acquires `HEAD.lock`, waiting out fresh holders and breaking
    /// stale ones, until [`HEAD_LOCK_BUSY_TIMEOUT`] elapses.
    fn acquire_head_lock(&self) -> Result<HeadLock, HeadCasError> {
        let path = self.head_lock_path();
        let deadline = Instant::now() + HEAD_LOCK_BUSY_TIMEOUT;
        loop {
            if let Some(lock) = self.try_acquire_head_lock().map_err(HeadCasError::Store)? {
                return Ok(lock);
            }
            match Self::head_lock_state(&path) {
                HeadLockState::Held => {
                    if Instant::now() >= deadline {
                        return Err(HeadCasError::Store(Error::Store(format!(
                            "HEAD lock busy: {}",
                            path.display()
                        ))));
                    }
                    std::thread::sleep(HEAD_LOCK_POLL_INTERVAL);
                }
                HeadLockState::Stale => {
                    Self::break_head_lock(&path).map_err(HeadCasError::Store)?;
                }
                HeadLockState::Gone => {}
            }
        }
    }

    fn try_acquire_head_lock(&self) -> Result<Option<HeadLock>, Error> {
        let path = self.head_lock_path();
        let token = format!(
            "{}-{}-{}",
            std::process::id(),
            LOCK_COUNTER.fetch_add(1, Ordering::Relaxed),
            now_unix_nanos()
        );
        let content = format!(
            "synvelis-head-lock/1\ncreated_ns={}\ntoken={token}\n",
            now_unix_nanos()
        );
        match Self::publish_staged(
            &path,
            content.as_bytes(),
            PublishMode::CreateNew,
            Durability::BestEffort,
        ) {
            Ok(()) => Ok(Some(HeadLock { path, token })),
            Err(PublishStepError::Publish(mut error))
                if error.kind() == PublishFailureKind::DestinationExists =>
            {
                if error.effect() != PublishEffect::Indeterminate
                    && let Some(handle) = error.take_recovery_handle()
                {
                    let _ = handle.cleanup();
                }
                Ok(None)
            }
            Err(error) => Err(Self::publish_error(&path, error)),
        }
    }

    /// Stage, seal and independently read back one exact capture.
    /// This does not acquire the HEAD lock or publish either final name.
    ///
    /// # Errors
    /// I/O failure or a mismatch in the staged bytes.
    pub fn stage_frozen_save(
        &self,
        snapshot: crate::FrozenSaveSnapshot,
    ) -> Result<StagedFrozenSave, Error> {
        let target = self
            .snapshots_dir()
            .join(snapshot_name(snapshot.revision()));
        let mut sealed = Self::seal_staged(&target, snapshot.bytes())
            .map_err(|error| Self::publish_error(&target, error))?;
        {
            let mut readback = sealed
                .open_readback()
                .map_err(|e| Error::Store(e.to_string()))?;
            let mut blocks = [0; 8192];
            for expected in snapshot.bytes().chunks(blocks.len()) {
                std::io::Read::read_exact(&mut readback, &mut blocks[..expected.len()])
                    .map_err(|e| Error::Store(e.to_string()))?;
                if &blocks[..expected.len()] != expected {
                    return Err(Error::Store("staged frozen snapshot differs".to_owned()));
                }
            }
            if std::io::Read::read(&mut readback, &mut blocks[..1])
                .map_err(|e| Error::Store(e.to_string()))?
                != 0
            {
                return Err(Error::Store(
                    "staged frozen snapshot has extra bytes".to_owned(),
                ));
            }
        }
        // Only an already-present collision earns a second temp. A new
        // racing collision must be explicitly retried, not written out on
        // the owner thread while it holds HEAD.
        let replacement = if target
            .try_exists()
            .map_err(|e| Error::Store(e.to_string()))?
        {
            Some(
                Self::seal_staged(&target, snapshot.bytes())
                    .map_err(|e| Self::publish_error(&target, e))?,
            )
        } else {
            None
        };
        Ok(StagedFrozenSave {
            snapshot,
            sealed,
            replacement,
        })
    }

    /// Stage a regular bundle sidecar, to be published only after HEAD succeeds.
    ///
    /// # Errors
    /// The sidecar name is reserved or staging fails.
    pub fn stage_frozen_sidecar(
        &self,
        name: &str,
        bytes: &[u8],
    ) -> Result<StagedFrozenSidecar, Error> {
        check_sidecar_write_name(name)?;
        let path = self.root.join(name);
        Self::seal_staged(&path, bytes)
            .map(StagedFrozenSidecar)
            .map_err(|e| Self::publish_error(&path, e))
    }

    /// Publish an already staged sidecar from the post-HEAD hook.
    ///
    /// # Errors
    /// Different destination or I/O/durability failure.
    pub fn publish_frozen_sidecar(
        &mut self,
        name: &str,
        sidecar: StagedFrozenSidecar,
    ) -> Result<(), Error> {
        check_sidecar_write_name(name)?;
        let path = self.root.join(name);
        if sidecar.0.destination() != path {
            return Err(Error::WrongOwner("staged frozen sidecar".to_owned()));
        }
        Self::publish_sealed(
            sidecar.0,
            PublishMode::Replace,
            Durability::FileAndDirectorySync,
        )
        .map_err(|e| Self::publish_error(&path, e))
    }

    /// Compare and publish a prepared capture without waiting on a held lock.
    /// The after-HEAD hook runs under that same lock, but is neither part of
    /// the HEAD atomic operation nor proof of atomicity for sidecars.
    ///
    /// # Errors
    /// Busy, conflict, wrong store, or a classified publication failure.
    pub fn commit_frozen_save<T>(
        &mut self,
        staged: StagedFrozenSave,
        expected: Option<String>,
        after_head: impl FnOnce(&mut Self, &crate::FrozenSaveSnapshot) -> T,
    ) -> Result<(FrozenSaveHead, T), FrozenSaveCasError> {
        let StagedFrozenSave {
            snapshot,
            sealed,
            replacement,
        } = staged;
        let name = snapshot_name(snapshot.revision());
        let target = self.snapshots_dir().join(&name);
        if sealed.destination() != target {
            return Err(FrozenSaveCasError::BeforeHead(Error::WrongOwner(
                "staged frozen snapshot".to_owned(),
            )));
        }
        let lock = self
            .try_acquire_head_lock()
            .map_err(FrozenSaveCasError::BeforeHead)?
            .ok_or(FrozenSaveCasError::Busy)?;
        let head = self.commit_locked_snapshot(&lock, expected.as_deref(), || {
            self.require_snapshot_retirement_compatibility(snapshot.bytes())?;
            Self::publish_snapshot_using(
                &target,
                &name,
                snapshot.bytes(),
                true,
                || {
                    Self::publish_sealed(
                        sealed,
                        PublishMode::CreateNew,
                        Durability::FileAndDirectorySync,
                    )
                },
                |winning| {
                    debug_assert_eq!(winning, snapshot.bytes());
                    let replacement = replacement.ok_or(PublishStepError::DeferredCollision)?;
                    Self::publish_sealed(
                        replacement,
                        PublishMode::Replace,
                        Durability::FileAndDirectorySync,
                    )
                },
            )
        })?;
        let effects = after_head(self, &snapshot);
        if !lock.still_ours() {
            return Err(FrozenSaveCasError::DurabilityUnconfirmed(Error::Store(
                "HEAD CAS indeterminate: lock lost after HEAD publish".to_owned(),
            )));
        }
        Ok((
            FrozenSaveHead {
                snapshot,
                expected,
                head,
            },
            effects,
        ))
    }

    fn commit_locked_snapshot(
        &self,
        lock: &HeadLock,
        expected: Option<&str>,
        publish_snapshot: impl FnOnce() -> Result<String, Error>,
    ) -> Result<String, FrozenSaveCasError> {
        let actual = self.head().map_err(FrozenSaveCasError::BeforeHead)?;
        if actual.as_deref() != expected {
            return Err(FrozenSaveCasError::Conflict {
                expected: expected.map(str::to_owned),
                actual,
            });
        }
        let name = publish_snapshot().map_err(FrozenSaveCasError::BeforeHead)?;
        if !lock.still_ours() {
            return Err(FrozenSaveCasError::BeforeHead(Error::Store(format!(
                "HEAD lock lost during CAS save: {}",
                self.head_lock_path().display()
            ))));
        }
        self.publish_head(&name)
            .map_err(FrozenSaveCasError::DurabilityUnconfirmed)?;
        if !lock.still_ours() {
            return Err(FrozenSaveCasError::DurabilityUnconfirmed(Error::Store(
                format!(
                    "HEAD CAS indeterminate: lock lost during HEAD publish: {}",
                    self.head_lock_path().display()
                ),
            )));
        }
        Ok(name)
    }
}

/// Freshness of an existing `HEAD.lock` file.
enum HeadLockState {
    /// Created recently enough to belong to a live writer.
    Held,
    /// Older than [`HEAD_LOCK_STALE_AFTER`], malformed, or unreadable
    /// — safe to break via rename-aside.
    Stale,
    /// Vanished between the failed `CreateNew` and the read.
    Gone,
}

/// Unix epoch nanoseconds — the lock file's creation timestamp.
fn now_unix_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// A held `HEAD.lock`. Dropping verifies the file still carries this
/// writer's token before deleting — a lock that was broken as stale
/// and recreated by another writer is never removed by the loser.
struct HeadLock {
    /// Lock file path (`<root>/HEAD.lock`).
    path: PathBuf,
    /// Unique token this holder published.
    token: String,
}

impl HeadLock {
    /// Whether `HEAD.lock` still names this holder's token — the
    /// fencing check run before repointing HEAD.
    fn still_ours(&self) -> bool {
        fs::read_to_string(&self.path).is_ok_and(|content| {
            content
                .lines()
                .any(|line| line.strip_prefix("token=") == Some(self.token.as_str()))
        })
    }
}

impl Drop for HeadLock {
    fn drop(&mut self) {
        if self.still_ours() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Failure inside [`DirectoryBundleStore::publish_staged`].
///
/// `Publish` keeps the `ruviform-io-file` [`PublishFailure`] intact so
/// the store can classify before flattening to [`Error::Store`].
enum PublishStepError {
    DeferredCollision,
    /// `StagedFile::create` failed before any bytes were written; the
    /// destination was never touched.
    Stage(ruviform_io_file::FileError),
    /// Writing the staged temp failed; the dropped temp is cleaned
    /// best-effort by the staged file's `Drop`.
    Write {
        /// The underlying write failure.
        source: std::io::Error,
        /// The staged temp path at failure time (cleaned on drop).
        temp: Option<PathBuf>,
    },
    /// `SealedFile::publish` failed — effect/phase/durability and the
    /// recovery handle are preserved.
    Publish(PublishFailure),
}

impl DirectoryBundleStore {
    // Called inside the same HEAD lock as cooperating CAS/frozen saves.
    // A stale owner must not publish an otherwise valid snapshot that
    // reintroduces a reservation retired since its initial observation.
    fn require_snapshot_retirement_compatibility(&self, bytes: &[u8]) -> Result<(), Error> {
        let Some(metadata) = self.read_sidecar_bounded(
            recording_reservations::RECORDING_RETIREMENTS_SIDECAR,
            recording_reservations::MAX_LEDGER_BYTES,
        )?
        else {
            return Ok(());
        };
        let envelope: SnapshotEnvelope = serde_json::from_slice(bytes)?;
        if envelope.schema_version != SCHEMA_VERSION
            || envelope.project_id != envelope.project.project_id
        {
            return Err(Error::Store(
                "retirement ledger requires matching current snapshot identity".into(),
            ));
        }
        let ledger = recording_reservations::RecordingRetirementLedger::from_bytes(
            &metadata,
            envelope.project_id,
        )?;
        ledger.validate_project(&envelope.project)?;
        if envelope.project.id_watermark < ledger.allocator_floor() {
            return Err(Error::Store(
                "snapshot allocator precedes retired reservation floor".into(),
            ));
        }
        Ok(())
    }
}

impl ProjectStore for DirectoryBundleStore {
    fn save(
        &mut self,
        _project_id: &str,
        revision: ProjectRevision,
        bytes: &[u8],
    ) -> Result<String, Error> {
        // Unconditional publish — the single-writer/journal-restore
        // path. Callers that need lost-update protection use
        // `save_cas`; this method deliberately takes no lock and
        // keeps its historical semantics.
        self.require_snapshot_retirement_compatibility(bytes)?;
        let name = self.publish_snapshot(revision, bytes)?;
        self.publish_head(&name)?;
        Ok(name)
    }

    fn save_cas(
        &mut self,
        _project_id: &str,
        expected_head: Option<&str>,
        revision: ProjectRevision,
        bytes: &[u8],
    ) -> Result<String, HeadCasError> {
        // The whole compare-and-swap runs inside the HEAD.lock
        // critical section: acquire → read HEAD → compare → publish
        // snapshot → fence-check → publish HEAD → release. Two
        // cooperating save_cas callers on the same root serialize
        // here, so the second always observes the first's committed
        // HEAD and reports Conflict instead of repointing blindly.
        let lock = self.acquire_head_lock()?;
        self.commit_locked_snapshot(&lock, expected_head, || {
            self.require_snapshot_retirement_compatibility(bytes)?;
            self.publish_snapshot(revision, bytes)
        })
        .map_err(|error| match error {
            FrozenSaveCasError::Conflict { expected, actual } => {
                HeadCasError::Conflict { expected, actual }
            }
            FrozenSaveCasError::BeforeHead(error)
            | FrozenSaveCasError::DurabilityUnconfirmed(error) => HeadCasError::Store(error),
            FrozenSaveCasError::Busy => {
                unreachable!("the synchronous lock has already been acquired")
            }
        })
    }

    fn head(&self) -> Result<Option<String>, Error> {
        match fs::read_to_string(self.root.join("HEAD")) {
            Ok(name) => Ok(Some(name.trim().to_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::Store(e.to_string())),
        }
    }

    fn read_snapshot(&self, name: &str) -> Result<Vec<u8>, Error> {
        if name.contains(['/', '\\']) || name.contains("..") {
            return Err(Error::Store(format!("invalid snapshot name: {name}")));
        }
        fs::read(self.snapshots_dir().join(name))
            .map_err(|e| Error::Store(format!("read snapshot {name}: {e}")))
    }

    fn save_sidecar(&mut self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        check_sidecar_write_name(name)?;
        let path = self.root.join(name);
        // Sidecars are the mutable document surface — `Replace`
        // publish, never the snapshots' `CreateNew` collision rules.
        Self::publish_staged(
            &path,
            bytes,
            PublishMode::Replace,
            Durability::FileAndDirectorySync,
        )
        .map_err(|e| Self::publish_error(&path, e))
    }

    fn read_sidecar(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        check_sidecar_name(name)?;
        match fs::read(self.root.join(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::Store(format!("read sidecar {name}: {e}"))),
        }
    }

    fn read_sidecar_bounded(&self, name: &str, limit: usize) -> Result<Option<Vec<u8>>, Error> {
        check_sidecar_name(name)?;
        let root = ruviform_io_file::rooted::RootedDir::open(&self.root)
            .map_err(|e| Error::Store(format!("open bundle sidecar root: {e}")))?;
        recording_reservations::read_rooted_optional(&root, name, limit)
    }
}

/// In-memory store holding canonical snapshot bytes (round-trips through
/// the same serialization path as the directory store).
#[derive(Default)]
pub struct InMemoryStore {
    snapshots: BTreeMap<String, Vec<u8>>,
    head: Option<String>,
    sidecars: BTreeMap<String, Vec<u8>>,
}

impl InMemoryStore {
    /// Creates an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl ProjectStore for InMemoryStore {
    fn save(
        &mut self,
        _project_id: &str,
        revision: ProjectRevision,
        bytes: &[u8],
    ) -> Result<String, Error> {
        let name = snapshot_name(revision);
        // The immutable-name contract of `DirectoryBundleStore`:
        // a satisfied collision keeps the stored bytes, a refresh
        // stores the newer-watermark bytes, a conflict is rejected.
        // (The directory store additionally re-publishes the kept
        // bytes to re-establish FS directory-entry durability —
        // in memory there is no such dimension.)
        match self
            .snapshots
            .get(&name)
            .map(|existing| snapshot_collision(existing, bytes))
        {
            None | Some(SnapshotCollision::Satisfied) => {}
            Some(SnapshotCollision::Refresh) => {
                self.snapshots.insert(name.clone(), bytes.to_vec());
            }
            Some(SnapshotCollision::Conflict) => {
                return Err(Error::Store(format!("snapshot {name} already exists")));
            }
        }
        self.snapshots
            .entry(name.clone())
            .or_insert_with(|| bytes.to_vec());
        self.head = Some(name.clone());
        Ok(name)
    }

    fn save_cas(
        &mut self,
        project_id: &str,
        expected_head: Option<&str>,
        revision: ProjectRevision,
        bytes: &[u8],
    ) -> Result<String, HeadCasError> {
        // Port parity with `DirectoryBundleStore`: the expected-head
        // compare runs against the same value `head()` reports, and a
        // mismatch is the typed conflict — never a silent repoint.
        // (`&mut self` already serializes callers of one instance;
        // there is no cross-instance or on-disk dimension to lock.)
        if self.head.as_deref() != expected_head {
            return Err(HeadCasError::Conflict {
                expected: expected_head.map(str::to_owned),
                actual: self.head.clone(),
            });
        }
        self.save(project_id, revision, bytes)
            .map_err(HeadCasError::Store)
    }

    fn head(&self) -> Result<Option<String>, Error> {
        Ok(self.head.clone())
    }

    fn read_snapshot(&self, name: &str) -> Result<Vec<u8>, Error> {
        self.snapshots
            .get(name)
            .cloned()
            .ok_or_else(|| Error::Store(format!("missing snapshot {name}")))
    }

    fn save_sidecar(&mut self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        check_sidecar_name(name)?;
        self.sidecars.insert(name.to_owned(), bytes.to_vec());
        Ok(())
    }

    fn read_sidecar(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        check_sidecar_name(name)?;
        Ok(self.sidecars.get(name).cloned())
    }
}

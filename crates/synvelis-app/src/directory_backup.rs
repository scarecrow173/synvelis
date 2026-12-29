//! Fixed-saved, same-identity Directory backup. Pin the selected root on
//! admission; copying and verifying never transfer live controller authority.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use ruviform_io_file::{
    Durability, FileErrorKind, PublishMode, PublishOptions, StagedFile,
    rooted::{EntryFlow, FollowMode, NodeKind, RelativePath, RootedDir},
};
use ruviform_ui::{
    CallOutcome, JobContext, JobSpec,
    ipc::{ErrorBody, codes},
};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use synvelis_library::{ImportStage, decode_import_recovery};
use synvelis_project::{
    AppliedImport, DirectoryBundleStore, Error, ImportId, Project, ProjectId, ProjectRevision,
    ProjectStore, RecordingRegistry, SavedState, SessionState,
    snapshot::{SnapshotCancel, SnapshotLimits, SnapshotLocator, SnapshotResolver},
    snapshot_revision,
    store::recording_reservations::{
        MAX_LEDGER_BYTES, RECORDING_RETIREMENTS_SIDECAR, RecordingRetirementLedger,
    },
};
use synvelis_workspace::{LibraryJobState, LibraryJobTerminal};

use super::{PLUGIN_DOCKS_FORMAT, PluginDocksSidecar, SynvelisApp};
use crate::library_jobs::LibraryJobsSidecar;

#[path = "directory_backup/branch_profile.rs"]
mod branch_profile;
#[path = "directory_backup/freeze_profile.rs"]
mod freeze_profile;
#[path = "directory_backup/picture_profile.rs"]
mod picture_profile;
#[cfg(test)]
#[path = "directory_backup/picture_profile_tests.rs"]
mod picture_profile_tests;
#[path = "directory_backup/plugin_profile.rs"]
mod plugin_profile;
#[cfg(test)]
#[path = "directory_backup/plugin_profile_tests.rs"]
mod plugin_profile_tests;
#[path = "directory_backup/recording_profile.rs"]
mod recording_profile;
#[path = "directory_backup/save_as.rs"]
pub(crate) mod save_as;

const MAX_ENTRIES: usize = 100_000;
const SMALL_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Debug)]
struct Failure {
    reason: &'static str,
    destination_created: bool,
}

impl Failure {
    const fn new(reason: &'static str) -> Self {
        Self {
            reason,
            destination_created: false,
        }
    }

    fn wire(self) -> ErrorBody {
        let code = if self.reason == "cancelled" {
            codes::CANCELLED
        } else {
            codes::SERVICE_ERROR
        };
        let mut body = ErrorBody::new(code, self.reason);
        body.details = Some(json!({
            "state": "incomplete",
            "reason": self.reason,
            "destination_created": self.destination_created,
        }));
        body
    }
}

type Result<T> = std::result::Result<T, Failure>;
type Inventory = BTreeMap<String, NodeKind>;

fn interrupted(cancelled: &dyn Fn() -> bool) -> Result<()> {
    if cancelled() {
        return Err(Failure::new("cancelled"));
    }
    Ok(())
}

fn relative(name: &str) -> Result<RelativePath> {
    RelativePath::new(name).map_err(|_| Failure::new("unsupported-entry"))
}

fn rooted(path: &Path) -> Result<RootedDir> {
    RootedDir::open(path).map_err(|_| Failure::new("directory-unavailable"))
}

fn regular(root: &RootedDir, name: &str) -> Result<ruviform_io_file::rooted::RootedFile> {
    root.open_regular(&relative(name)?, FollowMode::NoFollow)
        .map_err(|_| Failure::new("missing-or-nonregular-file"))
}

fn read_small(
    root: &RootedDir,
    name: &str,
    limit: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u8>> {
    interrupted(cancelled)?;
    let file = regular(root, name)?;
    let size = file
        .info()
        .byte_len
        .ok_or(Failure::new("unknown-file-size"))?;
    if size > limit {
        return Err(Failure::new("metadata-limit"));
    }
    let mut result = Vec::new();
    file.into_file()
        .take(limit + 1)
        .read_to_end(&mut result)
        .map_err(|_| Failure::new("read-failed"))?;
    if u64::try_from(result.len()).ok() != Some(size) {
        return Err(Failure::new("source-changed"));
    }
    interrupted(cancelled)?;
    Ok(result)
}

fn lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn import_key(value: &str) -> Option<ImportId> {
    let hex = value.strip_prefix("import-")?;
    if !lower_hex(hex, 32) {
        return None;
    }
    u128::from_str_radix(hex, 16).ok().map(ImportId::new)
}

/// Only this profile's actual persisted root inventory. Unknown roots and
/// nonregular entries are refusals, never dropped from a successful backup.
fn entry_kind(name: &str) -> Option<NodeKind> {
    let parts = name.split('/').collect::<Vec<_>>();
    match parts.as_slice() {
        [
            "HEAD"
            | "main.json"
            | "library-jobs.json"
            | "plugin-docks.json"
            | RECORDING_RETIREMENTS_SIDECAR,
        ] => Some(NodeKind::File),
        ["snapshots" | "media" | "staging" | "branch-content"]
        | ["media", "blobs"]
        | ["media", "blobs", "sha256"] => Some(NodeKind::Dir),
        ["snapshots", snapshot] if snapshot_revision(snapshot).is_some() => Some(NodeKind::File),
        ["branch-content", hex] if lower_hex(hex, 64) => Some(NodeKind::File),
        ["media", "blobs", "sha256", hex] if lower_hex(hex, 64) => Some(NodeKind::File),
        ["staging", job] if import_key(job).is_some() => Some(NodeKind::Dir),
        ["staging", job, "source.bin" | "import-manifest.json"] if import_key(job).is_some() => {
            Some(NodeKind::File)
        }
        _ => plugin_profile::entry_kind(name),
    }
}

fn inventory(root: &RootedDir, source: bool, cancelled: &dyn Fn() -> bool) -> Result<Inventory> {
    let mut entries = BTreeMap::new();
    let mut directories = vec![String::new()];
    while let Some(dir) = directories.pop() {
        interrupted(cancelled)?;
        let mut failure = None;
        root.read_dir_each(&relative(&dir)?, FollowMode::NoFollow, &mut |entry| {
            if cancelled() {
                failure = Some(Failure::new("cancelled"));
                return EntryFlow::Stop;
            }
            let Ok(leaf) = entry.name.into_string() else {
                failure = Some(Failure::new("unsupported-entry"));
                return EntryFlow::Stop;
            };
            let name = if dir.is_empty() {
                leaf
            } else {
                format!("{dir}/{leaf}")
            };
            // Permanent writer guard and external Git repository are
            // deliberately not part of the authored backup. HEAD.lock is
            // the cooperating Saved writer lease, not project content.
            if source
                && ((name == ".git" && matches!(entry.kind, NodeKind::File | NodeKind::Dir))
                    || (name == "HEAD.lock" && entry.kind == NodeKind::File)
                    || (name == "media/.synvelis-import-write.guard"
                        && entry.kind == NodeKind::File))
            {
                return EntryFlow::Continue;
            }
            if entry_kind(&name) != Some(entry.kind) || entries.len() >= MAX_ENTRIES {
                failure = Some(Failure::new("unsupported-entry-or-limit"));
                return EntryFlow::Stop;
            }
            if entry.kind == NodeKind::Dir {
                directories.push(name.clone());
            }
            entries.insert(name, entry.kind);
            EntryFlow::Continue
        })
        .map_err(|_| Failure::new("inventory-failed"))?;
        if let Some(error) = failure {
            return Err(error);
        }
    }
    Ok(entries)
}

/// The existing `SnapshotResolver` validates exact historical bytes (including
/// migration), over a bounded, no-follow read-only view instead of a mutable
/// controller or path-level, unbounded snapshot read.
struct ReadOnlyStore<'a> {
    root: &'a RootedDir,
    cancelled: &'a dyn Fn() -> bool,
}

impl ProjectStore for ReadOnlyStore<'_> {
    fn save(
        &mut self,
        _: &str,
        _: ProjectRevision,
        _: &[u8],
    ) -> std::result::Result<String, Error> {
        Err(Error::Store("read-only backup view".into()))
    }

    fn head(&self) -> std::result::Result<Option<String>, Error> {
        let bytes = read_small(self.root, "HEAD", 1024, self.cancelled)
            .map_err(|e| Error::Store(e.reason.into()))?;
        let head = String::from_utf8(bytes).map_err(|e| Error::Store(e.to_string()))?;
        Ok(Some(head.trim().to_owned()))
    }

    fn read_snapshot(&self, name: &str) -> std::result::Result<Vec<u8>, Error> {
        if snapshot_revision(name).is_none() {
            return Err(Error::Store("noncanonical snapshot name".into()));
        }
        read_small(
            self.root,
            &format!("snapshots/{name}"),
            SnapshotLimits::default().max_snapshot_bytes as u64,
            self.cancelled,
        )
        .map_err(|e| Error::Store(e.reason.into()))
    }
}

#[derive(Default)]
struct Roots {
    media: BTreeSet<String>,
    imports: BTreeMap<ImportId, AppliedImport>,
    recordings: recording_profile::Verifier,
}

impl Roots {
    fn add(&mut self, project: &Project, ledger: Option<&RecordingRetirementLedger>) -> Result<()> {
        self.add_for_profile(project, ledger, SavedProfile::Ordinary)
    }

    /// Structural pre-admission only. The worker independently verifies
    /// every referenced original before admitting an exclusive picture fork.
    fn add_for_save_as(&mut self, project: &Project) -> Result<()> {
        let profile = if project.picture.is_some() {
            if !project.smpte_smf_imports.is_empty() {
                return Err(Failure::new("unsupported-project-profile"));
            }
            SavedProfile::Picture
        } else {
            SavedProfile::Ordinary
        };
        self.add_for_profile(project, None, profile)
    }

    fn add_for_profile(
        &mut self,
        project: &Project,
        ledger: Option<&RecordingRetirementLedger>,
        profile: SavedProfile,
    ) -> Result<()> {
        // These profiles have additional domain-specific persisted roots.
        // Native SMF originals instead use the ordinary media CAS and are
        // checked against their saved/captured references by the planner.
        // Do not certify the ordinary media profile until their exact
        // dependency/owner policies are covered by the backup operation.
        if (profile != SavedProfile::Opaque && !project.routing.processors.is_empty())
            || (profile != SavedProfile::Branch && !project.variant_sets.is_empty())
            || (!matches!(profile, SavedProfile::Freeze | SavedProfile::PictureFreeze)
                && !project.frozen_tracks.is_empty())
            || (!matches!(
                profile,
                SavedProfile::Picture | SavedProfile::PictureFreeze | SavedProfile::Media
            ) && project.picture.is_some())
            || (!matches!(
                profile,
                SavedProfile::Recording | SavedProfile::RetiredClosed | SavedProfile::Media
            ) && project.recording != RecordingRegistry::default())
        {
            return Err(Failure::new("unsupported-project-profile"));
        }
        if let Some(ledger) = ledger {
            ledger
                .validate_project(project)
                .map_err(|_| Failure::new("invalid-retirement-ledger-project"))?;
        }
        for digest in project
            .assets
            .values()
            .map(|a| &a.digest)
            .chain(project.sources.values().map(|s| &s.content_digest))
            .chain(project.applied_imports.values().map(|a| &a.content_hash))
        {
            let digest = digest.to_ascii_lowercase();
            let Some(hex) = digest.strip_prefix("sha256:") else {
                return Err(Failure::new("unsupported-content-identity"));
            };
            if !lower_hex(hex, 64) {
                return Err(Failure::new("invalid-content-identity"));
            }
            self.media.insert(format!("media/blobs/sha256/{hex}"));
        }
        for (id, applied) in &project.applied_imports {
            if self
                .imports
                .insert(*id, applied.clone())
                .is_some_and(|old| old != *applied)
            {
                return Err(Failure::new("conflicting-import-history"));
            }
        }
        Ok(())
    }
}

/// A metrical SMF keeps the raw file and original chunk inventory inside
/// the snapshot. Authored edits may differ from the imported events.
fn verify_embedded_smf(project: &Project, cancelled: &dyn Fn() -> bool) -> Result<()> {
    for document in project.smf_documents.values() {
        interrupted(cancelled)?;
        let Some(original) = &document.provenance else {
            continue;
        };
        let parsed = synvelis_project::smf::parse_smf(&original.bytes)
            .map_err(|_| Failure::new("invalid-smf-original"))?;
        if parsed.provenance.as_ref() != Some(original) {
            return Err(Failure::new("invalid-smf-original"));
        }
    }
    Ok(())
}

/// Metrical originals live in the snapshot. Native SMPTE originals live
/// in the media CAS. Verify both before reserving the destination.
fn verify_smf_originals(
    root: &RootedDir,
    project: &Project,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    verify_embedded_smf(project, cancelled)?;
    for source in project.smpte_smf_imports.values() {
        interrupted(cancelled)?;
        let digest = source.original_digest().to_string();
        let hex = digest
            .strip_prefix("sha256:")
            .filter(|value| lower_hex(value, 64))
            .ok_or(Failure::new("invalid-smpte-original"))?;
        let name = format!("media/blobs/sha256/{hex}");
        let bytes = read_small(
            root,
            &name,
            synvelis_project::smf::native_import::MAX_NATIVE_SMF_IMPORT_BYTES as u64,
            cancelled,
        )?;
        source
            .verify_original(&bytes)
            .map_err(|_| Failure::new("invalid-smpte-original"))?;
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct FileProof {
    bytes: u64,
    sha256: String,
}

impl FileProof {
    fn of(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.len() as u64,
            sha256: format!("sha256:{:x}", Sha256::digest(bytes)),
        }
    }
}

/// Actual staged copy/readback, bounded to the opened file's first measured
/// length (+ one byte to reject growth), with cooperative cancellation.
fn file_proof(
    root: &RootedDir,
    name: &str,
    cancelled: &dyn Fn() -> bool,
    mut output: Option<&mut StagedFile>,
) -> Result<FileProof> {
    let file = regular(root, name)?;
    let expected = file
        .info()
        .byte_len
        .ok_or(Failure::new("unknown-file-size"))?;
    let mut file = file.into_file();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut count = 0u64;
    let mut digest = Sha256::new();
    loop {
        interrupted(cancelled)?;
        let remaining = expected.saturating_sub(count).saturating_add(1);
        let length = usize::try_from(remaining.min(buffer.len() as u64))
            .map_err(|_| Failure::new("size-overflow"))?;
        let read = file
            .read(&mut buffer[..length])
            .map_err(|_| Failure::new("read-failed"))?;
        if read == 0 {
            break;
        }
        count = count
            .checked_add(read as u64)
            .ok_or(Failure::new("size-overflow"))?;
        if count > expected {
            return Err(Failure::new("source-changed"));
        }
        digest.update(&buffer[..read]);
        if let Some(writer) = output.as_deref_mut() {
            writer
                .write_all(&buffer[..read])
                .map_err(|_| Failure::new("write-failed"))?;
        }
    }
    if count != expected {
        return Err(Failure::new("source-changed"));
    }
    Ok(FileProof {
        bytes: count,
        sha256: format!("sha256:{:x}", digest.finalize()),
    })
}

#[allow(clippy::too_many_arguments)] // fixed source basis and the two verification ledgers
fn check_sidecars(
    root: &RootedDir,
    entries: &Inventory,
    project_id: ProjectId,
    cancelled: &dyn Fn() -> bool,
    roots: &Roots,
    saved: &SavedState,
    proofs: &mut BTreeMap<String, FileProof>,
    lengths: &mut BTreeMap<String, u64>,
) -> Result<()> {
    let tagged = project_id.to_tagged();
    if entries.contains_key("library-jobs.json") {
        let bytes = read_small(root, "library-jobs.json", SMALL_LIMIT, cancelled)?;
        let ledger: LibraryJobsSidecar =
            serde_json::from_slice(&bytes).map_err(|_| Failure::new("invalid-library-ledger"))?;
        if ledger.format != crate::library_jobs::LIBRARY_JOBS_FORMAT
            || ledger.project_id != tagged
            || ledger.jobs.iter().any(|job| {
                job.state != LibraryJobState::Done
                    || job.pending_commit
                    || matches!(
                        job.terminal.as_ref(),
                        None | Some(
                            LibraryJobTerminal::Recoverable { .. }
                                | LibraryJobTerminal::Cancelled {
                                    resumable: true,
                                    ..
                                }
                        )
                    )
            })
        {
            return Err(Failure::new("unsupported-library-ledger"));
        }
        for job in &ledger.jobs {
            if let Some(LibraryJobTerminal::CommittedLive {
                import_id,
                asset_id,
                source_id,
                revision,
                content_digest,
                byte_len,
                ..
            }) = job.terminal.as_ref()
            {
                let id = ImportId::from_tagged(import_id)
                    .map_err(|_| Failure::new("invalid-library-ledger"))?;
                let recorded = roots
                    .imports
                    .get(&id)
                    .ok_or(Failure::new("unsupported-library-ledger"))?;
                if job.import_id.as_deref() != Some(import_id.as_str())
                    || recorded.asset_id.to_tagged() != *asset_id
                    || recorded.source_id.to_tagged() != *source_id
                    || *revision > saved.revision.0
                    || recorded.content_hash != format!("sha256:{content_digest}")
                {
                    return Err(Failure::new("unsupported-library-ledger"));
                }
                let cas = format!("media/blobs/sha256/{content_digest}");
                if !entries.contains_key(&cas)
                    || lengths
                        .insert(cas, *byte_len)
                        .is_some_and(|old| old != *byte_len)
                {
                    return Err(Failure::new("unsupported-library-ledger"));
                }
            }
        }
        proofs.insert("library-jobs.json".into(), FileProof::of(&bytes));
    }
    if entries.contains_key("plugin-docks.json") {
        let bytes = read_small(root, "plugin-docks.json", SMALL_LIMIT, cancelled)?;
        let docks: PluginDocksSidecar =
            serde_json::from_slice(&bytes).map_err(|_| Failure::new("invalid-plugin-docks"))?;
        if docks.format != PLUGIN_DOCKS_FORMAT
            || docks.project_id != tagged
            || !docks.panels.is_empty()
        {
            return Err(Failure::new("unsupported-plugin-docks"));
        }
        proofs.insert("plugin-docks.json".into(), FileProof::of(&bytes));
    }
    Ok(())
}

/// Expected manifest/CAS identities and small metadata observed before the
/// destination is reserved. Actual independent bytes are checked in the
/// streaming copy and again on source re-observation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SavedProfile {
    Ordinary,
    RetiredClosed,
    Opaque,
    OpaquePinned,
    Picture,
    Freeze,
    PictureFreeze,
    // Terminal label selected only after the complete Picture/Freeze proof.
    MatroskaFreeze,
    Recording,
    Media,
    Branch,
}

impl SavedProfile {
    fn include(&mut self, next: Self) -> Result<()> {
        *self = match (*self, next) {
            (Self::Ordinary, next) => next,
            (current, next) if current == next => current,
            (Self::Picture, Self::Freeze)
            | (Self::Freeze, Self::Picture)
            | (Self::PictureFreeze, Self::Picture | Self::Freeze) => Self::PictureFreeze,
            // Each root is independently proven across all Saved snapshots.
            // Keep the separate Picture/Freeze pairs exclusive.
            (
                Self::Picture | Self::Recording | Self::RetiredClosed | Self::Media,
                Self::Picture | Self::Recording,
            ) => Self::Media,
            _ => return Err(Failure::new("unsupported-project-profile")),
        };
        Ok(())
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Ordinary => "ordinary-saved-directory/1",
            Self::RetiredClosed => "retired-closed-directory/1",
            Self::Opaque => "opaque-saved-directory/1",
            Self::OpaquePinned => "opaque-pinned-saved-directory/1",
            Self::Picture => "picture-saved-directory/1",
            Self::Freeze => "freeze-saved-directory/1",
            Self::PictureFreeze => "picture-freeze-saved-directory/1",
            Self::MatroskaFreeze => "matroska-freeze-saved-directory/1",
            Self::Recording => "finalized-recording-directory/1",
            Self::Media => "media-saved-directory/1",
            Self::Branch => "branch-saved-directory/1",
        }
    }
}

struct Plan {
    profile: SavedProfile,
    picture_fork_kind: Option<picture_profile::ForkPictureKind>,
    entries: Inventory,
    metadata: BTreeMap<String, FileProof>,
    content: BTreeMap<String, String>,
    required_media: BTreeSet<String>,
    lengths: BTreeMap<String, u64>,
    retirement: Option<RecordingRetirementLedger>,
    plugin_state: Option<plugin_profile::PluginStateWitness>,
}

fn plan(
    root: &RootedDir,
    project_id: ProjectId,
    saved: &SavedState,
    extra_live: Option<&Project>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Plan> {
    plan_with_roots(
        root,
        project_id,
        saved,
        extra_live,
        Roots::default(),
        branch_profile::BranchProof::default(),
        cancelled,
    )
}

#[allow(clippy::too_many_lines)] // ordered validation of the single fixed inventory
fn plan_with_roots(
    root: &RootedDir,
    project_id: ProjectId,
    saved: &SavedState,
    extra_live: Option<&Project>,
    mut roots: Roots,
    mut branches: branch_profile::BranchProof,
    cancelled: &dyn Fn() -> bool,
) -> Result<Plan> {
    let entries = inventory(root, true, cancelled)?;
    let head = read_small(root, "HEAD", 1024, cancelled)?;
    if std::str::from_utf8(&head).ok().map(str::trim) != Some(saved.head.as_str())
        || snapshot_revision(&saved.head) != Some(saved.revision)
    {
        return Err(Failure::new("saved-basis-changed"));
    }
    let mut metadata = BTreeMap::from([("HEAD".to_owned(), FileProof::of(&head))]);
    let retirement = if entries.contains_key(RECORDING_RETIREMENTS_SIDECAR) {
        let bytes = read_small(
            root,
            RECORDING_RETIREMENTS_SIDECAR,
            MAX_LEDGER_BYTES as u64,
            cancelled,
        )?;
        let ledger = RecordingRetirementLedger::from_bytes(&bytes, project_id)
            .map_err(|_| Failure::new("invalid-retirement-ledger"))?;
        // This authority may change with an unchanged HEAD. Include it in
        // the exact source byte proof before validating any saved body.
        metadata.insert(RECORDING_RETIREMENTS_SIDECAR.into(), FileProof::of(&bytes));
        Some(ledger)
    } else {
        None
    };
    let mut plugin_state = if extra_live.is_none() {
        // This proof belongs to the Saved identity. Save As separately
        // correlates the fixed Live capture and reissues the selected manifest.
        if retirement.is_some() && plugin_profile::present(&entries) {
            return Err(Failure::new("unsupported-project-profile"));
        }
        plugin_profile::Profile::read(root, &entries, project_id, cancelled)?
    } else {
        if plugin_profile::present(&entries) {
            return Err(Failure::new("unsupported-project-profile"));
        }
        None
    };
    let mut profile = if plugin_state.is_some() {
        SavedProfile::Opaque
    } else if retirement.is_some() {
        SavedProfile::RetiredClosed
    } else {
        SavedProfile::Ordinary
    };
    let mut pictures = picture_profile::PictureProof::default();
    let mut has_smpte = false;
    let mut freezes = freeze_profile::FreezeProof::default();
    let has_branch_root = entries.contains_key("branch-content");
    if branches.has_payload {
        profile.include(SavedProfile::Branch)?;
    }
    let resolver = SnapshotResolver::new();
    let view = ReadOnlyStore { root, cancelled };
    let mut actual_head = None;
    for name in entries
        .keys()
        .filter_map(|name| name.strip_prefix("snapshots/"))
    {
        interrupted(cancelled)?;
        let revision = snapshot_revision(name).ok_or(Failure::new("invalid-snapshot-name"))?;
        if revision > saved.revision {
            return Err(Failure::new("unacknowledged-future-snapshot"));
        }
        let fixed = resolver
            .resolve_recovery(
                &view,
                &SnapshotLocator::Recovery {
                    project_id,
                    checkpoint: name.to_owned(),
                },
                &SnapshotCancel::new(),
                None,
            )
            .map_err(|_| Failure::new("invalid-snapshot"))?;
        if fixed.projection.source_revision() != Some(revision)
            || fixed.projection.project().project_id != project_id
        {
            return Err(Failure::new("foreign-snapshot"));
        }
        if fixed.projection.project().picture.is_some() {
            profile.include(SavedProfile::Picture)?;
            pictures.verify(root, fixed.projection.project(), cancelled)?;
        }
        if !fixed.projection.project().frozen_tracks.is_empty() {
            if extra_live.is_some() {
                return Err(Failure::new("unsupported-project-profile"));
            }
            profile.include(SavedProfile::Freeze)?;
            freezes.verify(root, fixed.projection.project(), cancelled)?;
        }
        let project = fixed.projection.project();
        if project.recording != RecordingRegistry::default() {
            if extra_live.is_some() {
                return Err(Failure::new("unsupported-project-profile"));
            }
            if !project.recording.applied_commits.is_empty() {
                profile.include(SavedProfile::Recording)?;
            }
            roots
                .recordings
                .verify_snapshot(root, project, retirement.as_ref(), cancelled)?;
        }
        if has_branch_root {
            branches.bind_snapshot(revision, &fixed.identity)?;
        }
        if !fixed.projection.project().variant_sets.is_empty() {
            if extra_live.is_some() {
                return Err(Failure::new("unsupported-branch-profile"));
            }
            profile.include(SavedProfile::Branch)?;
            branches.verify_snapshot(
                root,
                &entries,
                fixed.projection.project(),
                revision,
                &mut roots,
                cancelled,
            )?;
        }
        roots.add_for_profile(project, retirement.as_ref(), profile)?;
        verify_smf_originals(root, project, cancelled)?;
        has_smpte |= !project.smpte_smf_imports.is_empty();
        if let Some(profile) = &mut plugin_state {
            profile.add_snapshot(fixed.projection.project(), revision, name, cancelled)?;
        }
        let bytes = view
            .read_snapshot(name)
            .map_err(|_| Failure::new("invalid-snapshot"))?;
        let proof = FileProof::of(&bytes);
        if proof.sha256 != fixed.identity.digest.to_string() {
            return Err(Failure::new("snapshot-changed"));
        }
        if name == saved.head {
            actual_head = Some(proof.clone());
        }
        metadata.insert(format!("snapshots/{name}"), proof);
    }
    // The exact composition is based on the union of *all* Saved
    // snapshots, not merely today's picture or the currently frozen track.
    // Require one verified container kind; a valid AVI + native Matroska +
    // Freeze or an additional native SMF is still outside either pair.
    if profile == SavedProfile::PictureFreeze {
        if has_smpte {
            return Err(Failure::new("unsupported-project-profile"));
        }
        if pictures.native_matroska_only() {
            profile = SavedProfile::MatroskaFreeze;
        } else if !pictures.classic_avi_only() {
            return Err(Failure::new("unsupported-project-profile"));
        }
    }
    let mut picture_fork_kind = None;
    if let Some(live) = extra_live {
        if live.project_id != project_id {
            return Err(Failure::new("foreign-live-capture"));
        }
        // The historical and fixed Live readers are independent. A
        // historical-only original must be proven even when the new
        // bundle has no reference to it; Live cannot borrow a Saved
        // verifier's memoized selected-stream result.
        if profile == SavedProfile::Picture {
            picture_fork_kind = Some(
                pictures
                    .fork_kind()
                    .ok_or(Failure::new("unsupported-project-profile"))?,
            );
        }
        if live.picture.is_some() {
            profile.include(SavedProfile::Picture)?;
            let mut live_pictures = picture_profile::PictureProof::default();
            live_pictures.verify(root, live, cancelled)?;
            let kind = live_pictures
                .fork_kind()
                .ok_or(Failure::new("unsupported-project-profile"))?;
            if picture_fork_kind.is_some_and(|saved_kind| saved_kind != kind) {
                return Err(Failure::new("unsupported-project-profile"));
            }
            picture_fork_kind = Some(kind);
        }
        if profile == SavedProfile::Picture && (has_smpte || !live.smpte_smf_imports.is_empty()) {
            return Err(Failure::new("unsupported-project-profile"));
        }
        roots.add_for_save_as(live)?;
        verify_smf_originals(root, live, cancelled)?;
    }
    // An orphan-only root is not a verified Saved branch profile.
    if (profile == SavedProfile::Branch && !branches.has_payload)
        || (profile != SavedProfile::Branch && has_branch_root)
    {
        return Err(Failure::new("unsupported-branch-profile"));
    }
    let actual_head = actual_head.ok_or(Failure::new("missing-saved-snapshot"))?;
    if entries.contains_key("main.json") {
        let bytes = read_small(
            root,
            "main.json",
            SnapshotLimits::default().max_snapshot_bytes as u64,
            cancelled,
        )?;
        let proof = FileProof::of(&bytes);
        if proof != actual_head {
            return Err(Failure::new("project-file-not-saved-head"));
        }
        metadata.insert("main.json".into(), proof);
    }
    if roots.media.iter().any(|path| !entries.contains_key(path)) {
        return Err(Failure::new("missing-raw-content"));
    }
    let mut content = BTreeMap::new();
    let mut lengths = BTreeMap::new();
    let plugin_state = if let Some(opaque) = plugin_state {
        let (verified, witness) =
            opaque.finish(root, &mut metadata, &mut content, &mut lengths, cancelled)?;
        profile = verified;
        Some(witness)
    } else {
        None
    };
    check_sidecars(
        root,
        &entries,
        project_id,
        cancelled,
        &roots,
        saved,
        &mut metadata,
        &mut lengths,
    )?;
    for path in entries.keys() {
        if let Some(hex) = path.strip_prefix("branch-content/") {
            // Content-addressed orphans are not Saved references, but all
            // included bytes must still match their immutable object name.
            content.insert(path.clone(), format!("sha256:{hex}"));
        }
        if let Some(hex) = path.strip_prefix("media/blobs/sha256/") {
            content.insert(path.clone(), format!("sha256:{hex}"));
        }
        if let Some(job) = path.strip_prefix("staging/").and_then(import_key) {
            let manifest_name = format!("{path}/import-manifest.json");
            let bytes = read_small(root, &manifest_name, SMALL_LIMIT, cancelled)?;
            let recovered = decode_import_recovery(&bytes, job)
                .map_err(|_| Failure::new("invalid-import-manifest"))?;
            let manifest = recovered.manifest;
            let digest = manifest
                .content_digest
                .ok_or(Failure::new("uncommitted-import"))?;
            let applied = roots
                .imports
                .get(&job)
                .ok_or(Failure::new("uncommitted-import"))?;
            if manifest.stage != ImportStage::Committed
                || applied.asset_id != manifest.asset_id
                || applied.source_id != manifest.source_id
                || applied.content_hash != digest.to_string()
            {
                return Err(Failure::new("uncommitted-import"));
            }
            let cas = format!("media/blobs/sha256/{}", digest.hex());
            if !entries.contains_key(&cas) {
                return Err(Failure::new("missing-raw-content"));
            }
            if lengths
                .insert(cas, manifest.byte_len)
                .is_some_and(|old| old != manifest.byte_len)
            {
                return Err(Failure::new("conflicting-import-history"));
            }
            let staged = format!("{path}/source.bin");
            if entries.contains_key(&staged) {
                content.insert(staged.clone(), digest.to_string());
                lengths.insert(staged, manifest.byte_len);
            }
            metadata.insert(manifest_name, FileProof::of(&bytes));
        }
    }
    Ok(Plan {
        profile,
        picture_fork_kind,
        entries,
        metadata,
        content,
        required_media: roots.media,
        lengths,
        retirement,
        plugin_state,
    })
}

fn check_plugin_state_source(
    root: &RootedDir,
    plan: &Plan,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    if let Some(witness) = &plan.plugin_state {
        witness.check_namespace(root, true, &plan.metadata, cancelled)
    } else {
        plugin_profile::check_absent(root, cancelled)
    }
}

fn check_retirement_source(
    root: &RootedDir,
    plan: &Plan,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    interrupted(cancelled)?;
    if let Some(expected) = plan.metadata.get(RECORDING_RETIREMENTS_SIDECAR) {
        if file_proof(root, RECORDING_RETIREMENTS_SIDECAR, cancelled, None)? != *expected {
            return Err(Failure::new("retirement-ledger-changed"));
        }
    } else {
        match root.metadata(
            &relative(RECORDING_RETIREMENTS_SIDECAR)?,
            FollowMode::NoFollow,
        ) {
            Err(error) if error.kind() == FileErrorKind::NotFound => {}
            _ => return Err(Failure::new("retirement-ledger-changed")),
        }
    }
    Ok(())
}

fn publish(mut stage: StagedFile) -> Result<()> {
    // The source has already been read and hashed; publish only to the
    // Brand-new destination tree, using the existing atomic file primitive.
    stage.flush().map_err(|_| Failure::new("write-failed"))?;
    let mut receipt = stage
        .seal()
        .publish(PublishOptions::new(
            PublishMode::CreateNew,
            Durability::FileAndDirectorySync,
        ))
        .map_err(|_| Failure::new("publish-unconfirmed"))?;
    if let Some(handle) = receipt.take_recovery_handle() {
        handle
            .cleanup()
            .map_err(|_| Failure::new("publish-cleanup-failed"))?;
    }
    Ok(())
}

fn ensure_destination_parent(dest: &RootedDir, target: &Path, name: &str) -> Result<()> {
    if !same_directory(dest, target)? {
        return Err(Failure::new("destination-changed"));
    }
    if let Some((parent, _)) = name.rsplit_once('/')
        && dest
            .metadata(&relative(parent)?, FollowMode::NoFollow)
            .map_err(|_| Failure::new("destination-changed"))?
            .kind
            != NodeKind::Dir
    {
        return Err(Failure::new("destination-changed"));
    }
    Ok(())
}

fn copy_file(
    source: &RootedDir,
    dest: &RootedDir,
    target: &Path,
    name: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<FileProof> {
    ensure_destination_parent(dest, target, name)?;
    let mut stage =
        StagedFile::create(target.join(name)).map_err(|_| Failure::new("stage-failed"))?;
    let proof = file_proof(source, name, cancelled, Some(&mut stage))?;
    interrupted(cancelled)?;
    publish(stage)?;
    Ok(proof)
}

fn check_proof(plan: &Plan, name: &str, proof: &FileProof) -> Result<()> {
    if plan.metadata.get(name).is_some_and(|value| value != proof)
        || plan
            .content
            .get(name)
            .is_some_and(|digest| *digest != proof.sha256)
        || plan
            .lengths
            .get(name)
            .is_some_and(|length| *length != proof.bytes)
    {
        return Err(Failure::new("content-verification-failed"));
    }
    // Every file in this profile is tied to its actual metadata or
    // content identity. An accidentally new file type is not copied
    // with a fabricated verification claim.
    if !plan.metadata.contains_key(name) && !plan.content.contains_key(name) {
        return Err(Failure::new("unsupported-entry"));
    }
    Ok(())
}

fn same_directory(root: &RootedDir, path: &Path) -> Result<bool> {
    let current = rooted(path)?;
    let old = root
        .dir_identity()
        .map_err(|_| Failure::new("directory-unavailable"))?;
    let new = current
        .dir_identity()
        .map_err(|_| Failure::new("directory-unavailable"))?;
    Ok(old == new)
}

fn destination(source: &RootedDir, requested: &Path) -> Result<PathBuf> {
    // No implicit mkdir or replacement of an existing parent. Canonical
    // parent + pinned identity excludes same/nested/aliased source roots.
    let leaf = requested
        .file_name()
        .ok_or(Failure::new("invalid-destination"))?;
    let parent = requested
        .parent()
        .ok_or(Failure::new("invalid-destination"))?;
    if requested
        .components()
        .any(|component| component == std::path::Component::ParentDir)
        || parent.ancestors().any(|path| {
            !path
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir())
        })
    {
        return Err(Failure::new("invalid-destination-parent"));
    }
    let parent =
        fs::canonicalize(parent).map_err(|_| Failure::new("invalid-destination-parent"))?;
    let source_id = source
        .dir_identity()
        .map_err(|_| Failure::new("source-unavailable"))?;
    for ancestor in parent.ancestors() {
        let observed = rooted(ancestor)?;
        if observed
            .dir_identity()
            .map_err(|_| Failure::new("invalid-destination-parent"))?
            == source_id
        {
            return Err(Failure::new("destination-inside-source"));
        }
    }
    let target = parent.join(leaf);
    if target.symlink_metadata().is_ok() || source.canonical_root().starts_with(&target) {
        return Err(Failure::new("destination-exists"));
    }
    Ok(target)
}

fn open_backup_source(source_path: &Path) -> Result<RootedDir> {
    if !source_path
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.file_type().is_dir())
    {
        return Err(Failure::new("invalid-source"));
    }
    rooted(source_path)
}

#[cfg(test)]
fn backup(
    source_path: &Path,
    target_path: &Path,
    project_id: ProjectId,
    saved: &SavedState,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value> {
    interrupted(cancelled)?;
    backup_from_root(
        &open_backup_source(source_path)?,
        source_path,
        target_path,
        project_id,
        saved,
        None,
        cancelled,
    )
}

#[allow(clippy::too_many_lines)] // one ordered publication transaction; HEAD is deliberately last
fn backup_from_root(
    source: &RootedDir,
    source_path: &Path,
    target_path: &Path,
    project_id: ProjectId,
    saved: &SavedState,
    owner_retirements: Option<&RecordingRetirementLedger>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value> {
    interrupted(cancelled)?;
    if !same_directory(source, source_path)? {
        return Err(Failure::new("source-changed"));
    }
    let target = destination(source, target_path)?;
    let store = DirectoryBundleStore::open_existing(source.canonical_root())
        .map_err(|_| Failure::new("source-unavailable"))?;
    // Existing cooperating Saved writer fence, never a promise that external
    // filesystem writers cooperate; all files and inventory are rechecked.
    let lease = store
        .try_acquire_raw_asset_maintenance_lease()
        .map_err(|_| Failure::new("source-busy"))?
        .ok_or(Failure::new("source-busy"))?;
    let plan = plan(source, project_id, saved, None, cancelled)?;
    // A changed or missing ledger can leave the selected Saved HEAD intact.
    if let Some(owner) = owner_retirements
        && plan
            .retirement
            .as_ref()
            .map_or_else(|| !owner.entries().is_empty(), |disk| disk != owner)
    {
        return Err(Failure::new("retirement-ledger-changed"));
    }
    if !lease.still_ours() || !same_directory(source, source_path)? {
        return Err(Failure::new("source-changed"));
    }
    interrupted(cancelled)?;
    fs::create_dir(&target).map_err(|_| Failure::new("destination-reservation-failed"))?;

    let result = (|| {
        let dest = rooted(&target)?;
        let mut proofs = BTreeMap::new();
        for (name, kind) in &plan.entries {
            interrupted(cancelled)?;
            if *kind == NodeKind::Dir {
                ensure_destination_parent(&dest, &target, name)?;
                fs::create_dir(target.join(name))
                    .map_err(|_| Failure::new("destination-directory-failed"))?;
            } else if name != "HEAD" {
                let proof = copy_file(source, &dest, &target, name, cancelled)?;
                check_proof(&plan, name, &proof)?;
                proofs.insert(name.clone(), proof);
            }
        }
        // No claim based solely on successful writes, and no HEAD is
        // published while content, source or directory identity is unsettled.
        let mut expected_dest = plan.entries.clone();
        expected_dest.remove("HEAD");
        if inventory(&dest, false, cancelled)? != expected_dest
            || inventory(source, true, cancelled)? != plan.entries
        {
            return Err(Failure::new("inventory-changed"));
        }
        let check_readback = |name: &str, proof: &FileProof| -> Result<()> {
            if file_proof(source, name, cancelled, None)? != *proof
                || file_proof(&dest, name, cancelled, None)? != *proof
            {
                return Err(Failure::new("content-changed"));
            }
            Ok(())
        };
        for (name, proof) in &proofs {
            check_readback(name, proof)?;
        }
        if !lease.still_ours()
            || !same_directory(source, source_path)?
            || !same_directory(&dest, &target)?
            || store
                .head()
                .map_err(|_| Failure::new("saved-basis-changed"))?
                .as_deref()
                != Some(saved.head.as_str())
        {
            return Err(Failure::new("saved-basis-changed"));
        }
        check_retirement_source(source, &plan, cancelled)?;
        if let Some(witness) = &plan.plugin_state {
            witness.check_namespace(&dest, false, &plan.metadata, cancelled)?;
        }
        check_plugin_state_source(source, &plan, cancelled)?;
        let head_bytes = read_small(source, "HEAD", 1024, cancelled)?;
        let head = FileProof::of(&head_bytes);
        check_proof(&plan, "HEAD", &head)?;
        interrupted(cancelled)?;
        let mut stage =
            StagedFile::create(target.join("HEAD")).map_err(|_| Failure::new("stage-failed"))?;
        stage
            .write_all(&head_bytes)
            .map_err(|_| Failure::new("write-failed"))?;
        publish(stage)?;
        if file_proof(&dest, "HEAD", cancelled, None)? != head {
            return Err(Failure::new("destination-readback-mismatch"));
        }
        proofs.insert("HEAD".into(), head);
        // Independently reopen the real product store, without loading the
        // source controller or switching the active application project.
        let reopened = DirectoryBundleStore::open_existing(&target)
            .map_err(|_| Failure::new("reopen-failed"))?;
        let fixed = SnapshotResolver::new()
            .resolve_saved(
                &reopened,
                &SnapshotLocator::Saved {
                    project_id,
                    head_ref: Some(saved.head.clone()),
                },
                &SnapshotCancel::new(),
                None,
            )
            .map_err(|_| Failure::new("reopen-failed"))?;
        if fixed.projection.source_revision() != Some(saved.revision)
            || fixed.projection.project().project_id != project_id
            || proofs
                .get(&format!("snapshots/{}", saved.head))
                .map(|p| p.sha256.as_str())
                != Some(fixed.identity.digest.to_string().as_str())
            || inventory(&dest, false, cancelled)? != plan.entries
        {
            return Err(Failure::new("reopen-mismatch"));
        }
        if let Some(witness) = &plan.plugin_state {
            witness.reopen(&reopened)?;
            // A stable pointer and candidate list can hide a same-name
            // replacement between the pre-publication readback and reopen.
            for (name, proof) in &proofs {
                if witness.contains(name) {
                    check_readback(name, proof)?;
                }
            }
        }
        // The existing Controller load is the authority for reopening
        // retirement metadata and initializing the live allocator. It
        // cannot be replaced by mere successful byte serialization.
        let mut reopened_controller = synvelis_project::ProjectController::new(
            Project::new(project_id, "backup verification"),
            Box::new(synvelis_project::CounterIdGenerator::new(1)),
        );
        reopened_controller
            .load(&reopened)
            .map_err(|_| Failure::new("retirement-reopen-failed"))?;
        let reopened_ledger = RecordingRetirementLedger::read(&reopened, project_id)
            .map_err(|_| Failure::new("retirement-reopen-failed"))?;
        if reopened_controller.live_revision() != saved.revision {
            return Err(Failure::new("retirement-reopen-mismatch"));
        }
        let retirement_floor = if let Some(expected) = &plan.retirement {
            if &reopened_ledger != expected
                || reopened_controller.peek_raw_id() < expected.allocator_floor()
                || expected.entries().iter().any(|entry| {
                    !reopened_controller
                        .recording_reservation_retired(entry.session_id(), entry.content_hash())
                })
            {
                return Err(Failure::new("retirement-reopen-mismatch"));
            }
            Some(expected.allocator_floor().to_string())
        } else {
            if !reopened_ledger.entries().is_empty()
                || target.join(RECORDING_RETIREMENTS_SIDECAR).exists()
            {
                return Err(Failure::new("retirement-reopen-mismatch"));
            }
            None
        };
        check_retirement_source(source, &plan, cancelled)?;
        check_plugin_state_source(source, &plan, cancelled)?;
        let saved_media = matches!(
            plan.profile,
            SavedProfile::Ordinary
                | SavedProfile::Picture
                | SavedProfile::Freeze
                | SavedProfile::PictureFreeze
                | SavedProfile::MatroskaFreeze
                | SavedProfile::Recording
                | SavedProfile::RetiredClosed
                | SavedProfile::Media
        );
        if plan.profile == SavedProfile::Branch || saved_media {
            // Reopening HEAD alone cannot see replaced history or media,
            // or distinguish different encodings of the same valid ledger.
            for (name, proof) in &proofs {
                check_readback(name, proof)?;
            }
        }
        if saved_media
            && (inventory(source, true, cancelled)? != plan.entries
                || inventory(&dest, false, cancelled)? != plan.entries
                || !same_directory(source, source_path)?
                || !same_directory(&dest, &target)?)
        {
            return Err(Failure::new("inventory-changed"));
        }
        branch_profile::check_source(source, &plan.entries, cancelled)?;
        if !lease.still_ours() {
            return Err(Failure::new("saved-basis-changed"));
        }
        let bytes = proofs
            .values()
            .try_fold(0u64, |sum, proof| sum.checked_add(proof.bytes))
            .ok_or(Failure::new("size-overflow"))?;
        Ok(json!({
            "state": "verified",
            "profile": plan.profile.label(),
            "retirement_allocator_floor": retirement_floor,
            "project_id": project_id.to_tagged(),
            "saved_revision": saved.revision.0,
            "head": saved.head,
            "snapshot_sha256": fixed.identity.digest.to_string(),
            "files": proofs,
            "bytes": bytes,
            "switched": false,
        }))
    })();
    result.map_err(|mut error: Failure| {
        // No automatic removal, repair, or overwrite of even an incomplete
        // destination. A finished job without Verified is not a backup proof.
        error.destination_created = true;
        error
    })
}

impl SynvelisApp {
    /// Read the selected bundle's fixed Saved admission basis. The existing
    /// application owner epoch changes on New, Open and Reload, even if the
    /// saved identity and revision are numerically identical.
    pub(crate) fn directory_backup_scope(&self) -> std::result::Result<Value, ErrorBody> {
        let owner = self.frozen_save_status(&json!({}))?;
        let controller = self.workspace.session().controller();
        let saved = controller.saved();
        Ok(json!({
            "owner_epoch": owner["owner_epoch"],
            "project_id": controller.live().project_id.to_tagged(),
            "expected_head": saved.map(|state| &state.head),
            "expected_saved_revision": saved.map(|state| state.revision.0),
            "available": self.store.is_some() && saved.is_some(),
        }))
    }

    /// Capture the selected Saved basis and root on the service thread;
    /// copying and verification run on the asynchronous job boundary.
    pub(crate) fn directory_backup_call(
        &self,
        params: &Value,
    ) -> std::result::Result<CallOutcome, ErrorBody> {
        let scope = self.directory_backup_scope()?;
        if params.get("owner_epoch").and_then(Value::as_u64) != scope["owner_epoch"].as_u64() {
            return Err(Failure::new("source-owner-changed").wire());
        }
        self.ensure_project_import_idle()
            .map_err(super::AppError::into_body)?;
        if self.recorder.active() || self.workspace.session().control().recording().is_some() {
            return Err(Failure::new("uncommitted-recording").wire());
        }
        let controller = self.workspace.session().controller();
        let saved = controller
            .saved()
            .ok_or_else(|| Failure::new("no-saved-project").wire())?
            .clone();
        let project_id = controller.live().project_id;
        if params.get("project_id").and_then(Value::as_str) != Some(project_id.to_tagged().as_str())
            || params.get("expected_head").and_then(Value::as_str) != Some(saved.head.as_str())
            || params
                .get("expected_saved_revision")
                .and_then(Value::as_u64)
                != Some(saved.revision.0)
        {
            return Err(Failure::new("saved-basis-changed").wire());
        }
        let source = self
            .bundle_path
            .as_deref()
            .map(PathBuf::from)
            .ok_or_else(|| Failure::new("no-saved-project").wire())?;
        let target = params
            .get("destination")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| {
                ErrorBody::new(codes::INVALID_PARAMS, "absolute destination required")
            })?;
        let admitted_root = open_backup_source(&source).map_err(Failure::wire)?;
        let retirements = controller
            .resolved_recording_retirements()
            .map_err(|_| Failure::new("unconfirmed-retirement-ledger").wire())?
            .clone();
        Ok(CallOutcome::Job(JobSpec::new(
            "Directory backup",
            move |ctx: &JobContext| {
                backup_from_root(
                    &admitted_root,
                    &source,
                    &target,
                    project_id,
                    &saved,
                    Some(&retirements),
                    &|| ctx.is_cancelled(),
                )
                .map_err(Failure::wire)
            },
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::ErrorKind,
        sync::atomic::{AtomicU64, Ordering},
    };

    static SEQ: AtomicU64 = AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn directory_backup_pinned_root_refuses_path_replacement_before_copy() {
        let parent = fs::canonicalize(synvelis_test_support::test_tmp_dir()).unwrap();
        let root = Temp(loop {
            let nonce = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("syn1745-owner-{}-{nonce}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => panic!("claim root: {error}"),
            }
        });
        let path = root.0.join("source");
        let old_path = root.0.join("old-source");
        let dest = root.0.join("destination");
        let mut app = SynvelisApp::new(ruviform_ui::BackendReport::available(
            "backup-owner",
            "test".into(),
        ));
        app.project_new(path.to_str().unwrap(), Some("old"))
            .unwrap();
        let controller = app.workspace.session().controller();
        let saved = controller.saved().unwrap().clone();
        let id = controller.live().project_id;
        let admitted = open_backup_source(&path).unwrap();
        fs::rename(&path, &old_path).unwrap();
        let mut other = SynvelisApp::new(ruviform_ui::BackendReport::available(
            "backup-owner-other",
            "test".into(),
        ));
        other
            .project_new(path.to_str().unwrap(), Some("new"))
            .unwrap();
        let current = other.workspace.session().controller();
        assert_eq!(current.live().project_id, id);
        assert_eq!(current.saved().unwrap().head, saved.head);
        assert_eq!(current.saved().unwrap().revision, saved.revision);
        let error =
            backup_from_root(&admitted, &path, &dest, id, &saved, None, &|| false).unwrap_err();
        assert_eq!(error.reason, "source-changed");
        assert!(!error.destination_created);
        assert!(!dest.exists());
    }

    #[test]
    fn directory_backup_cancel_after_reservation_leaves_no_head_or_source_changes() {
        let parent = fs::canonicalize(synvelis_test_support::test_tmp_dir()).unwrap();
        let root = Temp(loop {
            let nonce = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("syn1708-cancel-{}-{nonce}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => panic!("claim root: {error}"),
            }
        });
        let source = root.0.join("source");
        let dest = root.0.join("destination");
        let mut app = SynvelisApp::new(ruviform_ui::BackendReport::available(
            "backup-cancel",
            "test".into(),
        ));
        app.project_new(source.to_str().unwrap(), Some("base"))
            .unwrap();
        let controller = app.workspace.session().controller();
        let saved = controller.saved().unwrap().clone();
        let id = controller.live().project_id;
        let before_head = fs::read(source.join("HEAD")).unwrap();
        let before_body = fs::read(source.join("snapshots").join(&saved.head)).unwrap();
        let error = backup(&source, &dest, id, &saved, &|| dest.exists()).unwrap_err();
        assert!(error.destination_created);
        assert_eq!(error.reason, "cancelled");
        assert!(dest.is_dir());
        assert!(!dest.join("HEAD").exists());
        assert_eq!(fs::read(source.join("HEAD")).unwrap(), before_head);
        assert_eq!(
            fs::read(source.join("snapshots").join(&saved.head)).unwrap(),
            before_body
        );
        assert!(!source.join("HEAD.lock").exists());
        assert_eq!(app.workspace.session().controller().saved(), Some(&saved));
    }
}

#[cfg(test)]
#[path = "directory_backup/retirement_fixture.rs"]
pub(crate) mod retirement_fixture;

#[cfg(test)]
mod retirement_profile {
    use super::retirement_fixture::{
        RetiredFixture, SESSION, Temp, assert_retired_replay_refused, selected_closed_project,
    };
    use super::*;
    use std::cell::Cell;
    use synvelis_project::{Command, CounterIdGenerator, ProjectController, ProjectOp};

    #[test]
    fn retirement_backup_exact_same_id_reopen_retires_old_ids() {
        let root = Temp::new();
        let f = RetiredFixture::new(&root.0, "source", ProjectId::new(1), 1);
        let destination = root.0.join("backup");
        let live = f.owner.live().clone();
        let revision = f.owner.live_revision();
        let history = f.owner.history_states().cloned().collect::<Vec<_>>();
        let receipt = backup(&f.source, &destination, f.id, &f.saved, &|| false).unwrap();
        assert_eq!(receipt["state"], "verified");
        assert_eq!(receipt["profile"], "retired-closed-directory/1");
        assert_eq!(receipt["project_id"], f.id.to_tagged());
        assert_eq!(receipt["retirement_allocator_floor"], f.floor.to_string());
        assert_eq!(
            fs::read(destination.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap(),
            f.ledger_bytes
        );
        assert_eq!(fs::read(destination.join("HEAD")).unwrap(), f.head_bytes);
        let store = DirectoryBundleStore::open_existing(&destination).unwrap();
        assert_eq!(
            store.read_snapshot(&f.saved.head).unwrap(),
            f.snapshot_bytes
        );
        let mut reopened = f.reopen(&destination);
        assert!(reopened.recording_reservation_retired(SESSION, f.retired.content_hash()));
        assert_retired_replay_refused(&mut reopened, f.retired.reserved_ids()[0], f.floor);
        let mut app = SynvelisApp::new(ruviform_ui::BackendReport::available(
            "retired-backup-reopen",
            "test".into(),
        ));
        app.project_open(destination.to_str().unwrap()).unwrap();
        let actual = app.workspace_mut().session_mut().controller_mut();
        assert_eq!(actual.live().project_id, f.id);
        assert_eq!(actual.live_revision(), f.saved.revision);
        assert!(actual.recording_reservation_retired(SESSION, f.retired.content_hash()));
        assert_retired_replay_refused(actual, f.retired.reserved_ids()[0], f.floor);
        assert_eq!(f.owner.live(), &live);
        assert_eq!(f.owner.live_revision(), revision);
        assert_eq!(
            f.owner.history_states().cloned().collect::<Vec<_>>(),
            history
        );
        f.assert_original_bytes();
    }

    #[test]
    fn retirement_backup_requires_exact_ledger_bytes_after_head_publication() {
        let root = Temp::new();
        let f = RetiredFixture::new(&root.0, "source", ProjectId::new(1), 1);
        let target = root.0.join("copy");
        let mut altered = f.ledger_bytes.clone();
        altered.push(b'\n');
        assert_eq!(
            RecordingRetirementLedger::from_bytes(&altered, f.id).unwrap(),
            RecordingRetirementLedger::from_bytes(&f.ledger_bytes, f.id).unwrap()
        );
        let injected = Cell::new(false);
        let result = backup(&f.source, &target, f.id, &f.saved, &|| {
            if target.join("HEAD").is_file() && !injected.replace(true) {
                fs::write(target.join(RECORDING_RETIREMENTS_SIDECAR), &altered).unwrap();
            }
            false
        });
        assert!(injected.get());
        let error = result.unwrap_err();
        assert!(error.destination_created);
        assert_eq!(error.reason, "content-changed");
        f.assert_original_bytes();
    }

    #[test]
    fn retirement_backup_rejects_mixed_ledger_with_unchanged_head_and_cancel_after_copy() {
        let root = Temp::new();
        let f = RetiredFixture::new(&root.0, "source", ProjectId::new(1), 1);
        let alternate = RetiredFixture::new(&root.0, "alternate", f.id, 2);
        assert_eq!(alternate.head_bytes, f.head_bytes);
        assert_eq!(alternate.snapshot_bytes, f.snapshot_bytes);
        assert_ne!(alternate.ledger_bytes, f.ledger_bytes);
        let target = root.0.join("mixed");
        let changed = Cell::new(false);
        let ledger_path = f.source.join(RECORDING_RETIREMENTS_SIDECAR);
        // A real, separately persisted valid ledger is introduced only after
        // the destination copied the old ledger. This controlled external
        // fixture writer intentionally does not acquire the cooperating lock.
        let error = backup(&f.source, &target, f.id, &f.saved, &|| {
            if target.join(RECORDING_RETIREMENTS_SIDECAR).is_file() && !changed.replace(true) {
                fs::write(&ledger_path, &alternate.ledger_bytes).unwrap();
            }
            false
        })
        .unwrap_err();
        assert!(changed.get());
        assert_eq!(error.reason, "content-changed");
        assert!(error.destination_created);
        assert!(!target.join("HEAD").exists());
        assert_eq!(fs::read(f.source.join("HEAD")).unwrap(), f.head_bytes);
        assert_eq!(fs::read(&ledger_path).unwrap(), alternate.ledger_bytes);
        fs::write(&ledger_path, &f.ledger_bytes).unwrap();
        f.assert_original_bytes();

        let cancelled = root.0.join("cancelled");
        let error = backup(&f.source, &cancelled, f.id, &f.saved, &|| {
            cancelled.join(RECORDING_RETIREMENTS_SIDECAR).is_file()
        })
        .unwrap_err();
        assert_eq!(error.reason, "cancelled");
        assert!(error.destination_created);
        assert!(!cancelled.join("HEAD").exists());
        f.assert_original_bytes();
    }

    #[test]
    fn retirement_backup_refuses_a_healthy_current_ledger_that_collides_with_saved_history() {
        let root = Temp::new();
        let id = ProjectId::new(1);
        let legitimate = RetiredFixture::new(&root.0, "ledger-owner", id, 0);
        let source = root.0.join("history");
        let mut store = DirectoryBundleStore::create(&source).unwrap();
        let mut owner = selected_closed_project(id);
        owner
            .apply(Command {
                expected_revision: owner.live_revision(),
                op: ProjectOp::AddTrack {
                    name: "historical only".into(),
                },
            })
            .unwrap();
        let track = *owner.live().tracks.keys().next_back().unwrap();
        assert!(legitimate.retired.reserved_ids().contains(&track.raw()));
        owner.save(&mut store).unwrap();
        owner
            .apply(Command {
                expected_revision: owner.live_revision(),
                op: ProjectOp::RemoveTrack { track_id: track },
            })
            .unwrap();
        let saved = owner.save(&mut store).unwrap();
        let ledger = RecordingRetirementLedger::from_bytes(&legitimate.ledger_bytes, id).unwrap();
        assert!(ledger.validate_project(owner.live()).is_ok());
        fs::write(
            source.join(RECORDING_RETIREMENTS_SIDECAR),
            &legitimate.ledger_bytes,
        )
        .unwrap();
        let head = fs::read(source.join("HEAD")).unwrap();
        let target = root.0.join("refused");
        let error = backup(&source, &target, id, &saved, &|| false).unwrap_err();
        assert_eq!(error.reason, "invalid-retirement-ledger-project");
        assert!(!target.exists());
        assert_eq!(fs::read(source.join("HEAD")).unwrap(), head);
        assert_eq!(
            fs::read(source.join(RECORDING_RETIREMENTS_SIDECAR)).unwrap(),
            legitimate.ledger_bytes
        );
    }

    #[test]
    fn retirement_backup_refuses_foreign_or_missing_claim_and_does_not_synthesize_ledger() {
        let root = Temp::new();
        let f = RetiredFixture::new(&root.0, "source", ProjectId::new(1), 1);
        let foreign = RetiredFixture::new(&root.0, "foreign", ProjectId::new(99), 3);
        let target = root.0.join("reject");
        let ledger_path = f.source.join(RECORDING_RETIREMENTS_SIDECAR);
        fs::write(&ledger_path, &foreign.ledger_bytes).unwrap();
        let error = backup(&f.source, &target, f.id, &f.saved, &|| false).unwrap_err();
        assert_eq!(error.reason, "invalid-retirement-ledger");
        assert!(!target.exists());
        assert_eq!(fs::read(&ledger_path).unwrap(), foreign.ledger_bytes);

        fs::write(&ledger_path, b"{malformed ledger").unwrap();
        let error = backup(&f.source, &target, f.id, &f.saved, &|| false).unwrap_err();
        assert_eq!(error.reason, "invalid-retirement-ledger");
        assert!(!target.exists());
        assert_eq!(fs::read(&ledger_path).unwrap(), b"{malformed ledger");

        fs::remove_file(&ledger_path).unwrap();
        let error = backup(&f.source, &target, f.id, &f.saved, &|| false).unwrap_err();
        assert_eq!(error.reason, "unsupported-project-profile");
        assert!(!target.exists());
        assert!(!ledger_path.exists());

        let ordinary = root.0.join("ordinary");
        let mut store = DirectoryBundleStore::create(&ordinary).unwrap();
        let id = f.id;
        let mut project = ProjectController::new(
            Project::new(id, "ordinary"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let saved = project.save(&mut store).unwrap();
        let target = root.0.join("ordinary-copy");
        let receipt = backup(&ordinary, &target, id, &saved, &|| false).unwrap();
        assert_eq!(receipt["state"], "verified");
        assert_eq!(receipt["profile"], "ordinary-saved-directory/1");
        assert!(!ordinary.join(RECORDING_RETIREMENTS_SIDECAR).exists());
        assert!(!target.join(RECORDING_RETIREMENTS_SIDECAR).exists());
    }
}

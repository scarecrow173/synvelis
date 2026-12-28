//! Durable retirement of the exact IDs from an explicitly abandoned recording
//! commit reservation. This is bundle metadata, not an undoable Project edit.
//! The recording owner must additionally witness the actual stopped stage,
//! manifest, unapplied receipt and any external/pinned roots before invoking
//! the local-bundle persistence boundary here.

use std::{collections::BTreeSet, io::Read, path::Path};

use ruviform_io_file::{
    Durability, FileErrorKind, PublishEffect, PublishMode,
    rooted::{EntryFlow, EnumerationOutcome, FollowMode, NodeKind, RelativePath, RootedDir},
};
use serde::{Deserialize, Serialize};

use crate::{
    Error, Project, ProjectController, ProjectId, ProjectRevision, RecordingSessionId,
    SCHEMA_VERSION, SnapshotEnvelope, is_issuable_raw,
    snapshot::{ContentDigest, SnapshotLimits},
    store::{
        DirectoryBundleStore, ProjectStore, PublishStepError, snapshot_name, snapshot_revision,
    },
};

/// The bundle metadata is copied only with the same Project identity.
/// Save As with a new Project identity must explicitly handle this floor.
pub const RECORDING_RETIREMENTS_SIDECAR: &str = "recording-reservation-retirements.json";

const LEDGER_VERSION: u32 = 1;
/// Maximum size of a persisted ledger, also used for bounded rooted reads.
pub const MAX_LEDGER_BYTES: usize = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 1024;
const MAX_IDS: usize = 65_536;
const MAX_SNAPSHOTS: usize = 4096;

fn refused(detail: impl std::fmt::Display) -> Error {
    Error::Validation(format!(
        "recording reservation retirement refused: {detail}"
    ))
}

fn io_error(detail: impl std::fmt::Display) -> Error {
    Error::Store(format!("recording reservation retirement: {detail}"))
}

/// Exact identity of an unapplied reservation and all IDs it allocated.
/// The manifest's existing content hash is accompanied by SHA-256 of
/// its actual bytes. No raw capture or Project data is carried or altered.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetiredRecordingReservation {
    session_id: RecordingSessionId,
    content_hash: String,
    manifest_digest: ContentDigest,
    reserved_ids: Vec<u128>,
}

impl RetiredRecordingReservation {
    /// Build the claim from the exact validated recording reservation.
    /// The caller still needs the actual stage/receipt/owner checks.
    ///
    /// # Errors
    /// Empty, repeated, non-issuable or exhausted IDs, or invalid hash.
    pub fn new(
        session_id: RecordingSessionId,
        content_hash: String,
        manifest_digest: ContentDigest,
        mut reserved_ids: Vec<u128>,
    ) -> Result<Self, Error> {
        reserved_ids.sort_unstable();
        let entry = Self {
            session_id,
            content_hash,
            manifest_digest,
            reserved_ids,
        };
        entry.validate()?;
        Ok(entry)
    }

    fn validate(&self) -> Result<(), Error> {
        if self.content_hash.len() != 16
            || !self
                .content_hash
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return Err(refused("invalid reservation content hash"));
        }
        if self.reserved_ids.is_empty()
            || self.reserved_ids.len() > MAX_IDS
            || self.reserved_ids.windows(2).any(|pair| pair[0] >= pair[1])
            || self.reserved_ids.iter().any(|&id| {
                !is_issuable_raw(id)
                    || id == self.session_id.raw()
                    || !id.checked_add(1).is_some_and(is_issuable_raw)
            })
        {
            return Err(refused("invalid, repeated or exhausted reservation IDs"));
        }
        Ok(())
    }

    /// Exact recording session of the abandoned reservation.
    #[must_use]
    pub const fn session_id(&self) -> RecordingSessionId {
        self.session_id
    }

    /// Stable existing commit-manifest content identity.
    #[must_use]
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    /// SHA-256 of the exact immutable reservation manifest bytes.
    #[must_use]
    pub const fn manifest_digest(&self) -> ContentDigest {
        self.manifest_digest
    }

    /// Strictly ordered exact reserved IDs, which may never be adopted again.
    #[must_use]
    pub fn reserved_ids(&self) -> &[u128] {
        &self.reserved_ids
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LedgerWire {
    schema_version: u32,
    project_id: ProjectId,
    retired: Vec<RetiredRecordingReservation>,
}

/// Validated retirement metadata of one selected bundle identity.
/// This is independent of Project schema/version or saved revision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordingRetirementLedger {
    project_id: ProjectId,
    entries: Vec<RetiredRecordingReservation>,
    ids: BTreeSet<u128>,
    floor: u128,
}

impl RecordingRetirementLedger {
    pub(crate) fn empty(project_id: ProjectId) -> Self {
        Self {
            project_id,
            entries: Vec::new(),
            ids: BTreeSet::new(),
            floor: 0,
        }
    }

    /// Validate a stored ledger without modifying it. A foreign or
    /// malformed ledger is never treated as an empty legacy bundle.
    ///
    /// # Errors
    /// Invalid schema, Project identity, reservation identity or ID set.
    pub fn from_bytes(bytes: &[u8], project_id: ProjectId) -> Result<Self, Error> {
        if bytes.len() > MAX_LEDGER_BYTES {
            return Err(refused("retirement ledger exceeds byte budget"));
        }
        let wire: LedgerWire = serde_json::from_slice(bytes)?;
        if wire.schema_version != LEDGER_VERSION || wire.project_id != project_id {
            return Err(refused("foreign or unsupported retirement ledger"));
        }
        Self::from_entries(project_id, wire.retired)
    }

    /// Read the existing sidecar. Only an actually absent file is the
    /// empty legacy case.
    ///
    /// # Errors
    /// Store read, budget, parse or validation failure.
    pub fn read(store: &dyn ProjectStore, project_id: ProjectId) -> Result<Self, Error> {
        match store.read_sidecar_bounded(RECORDING_RETIREMENTS_SIDECAR, MAX_LEDGER_BYTES)? {
            None => Ok(Self::empty(project_id)),
            Some(bytes) => Self::from_bytes(&bytes, project_id),
        }
    }

    fn from_entries(
        project_id: ProjectId,
        mut entries: Vec<RetiredRecordingReservation>,
    ) -> Result<Self, Error> {
        if entries.len() > MAX_ENTRIES {
            return Err(refused("retirement ledger exceeds entry budget"));
        }
        entries
            .sort_by(|a, b| (a.session_id, &a.content_hash).cmp(&(b.session_id, &b.content_hash)));
        if entries
            .windows(2)
            .any(|pair| pair[0].session_id == pair[1].session_id)
        {
            return Err(refused("duplicate retirement identity"));
        }
        let mut ids = BTreeSet::new();
        for entry in &entries {
            entry.validate()?;
            for &id in &entry.reserved_ids {
                if ids.len() >= MAX_IDS || !ids.insert(id) {
                    return Err(refused("duplicate or over-budget retired IDs"));
                }
            }
        }
        let floor = ids.last().map_or(0, |id| id + 1);
        Ok(Self {
            project_id,
            entries,
            ids,
            floor,
        })
    }

    fn with_entry(&self, entry: &RetiredRecordingReservation) -> Result<Self, Error> {
        entry.validate()?;
        if let Some(old) = self
            .entries
            .iter()
            .find(|old| old.session_id == entry.session_id)
        {
            return if old == entry {
                Ok(self.clone())
            } else {
                Err(refused(
                    "retirement identity already has different evidence",
                ))
            };
        }
        let mut entries = self.entries.clone();
        entries.push(entry.clone());
        Self::from_entries(self.project_id, entries)
    }

    fn bytes(&self) -> Result<Vec<u8>, Error> {
        let bytes = serde_json::to_vec_pretty(&LedgerWire {
            schema_version: LEDGER_VERSION,
            project_id: self.project_id,
            retired: self.entries.clone(),
        })?;
        if bytes.len() > MAX_LEDGER_BYTES {
            return Err(refused("retirement ledger exceeds byte budget"));
        }
        Ok(bytes)
    }

    /// The minimum next generator position derived from the exact ID set.
    #[must_use]
    pub const fn allocator_floor(&self) -> u128 {
        self.floor
    }

    /// Read-only entries for same-identity verified bundle backup.
    #[must_use]
    pub fn entries(&self) -> &[RetiredRecordingReservation] {
        &self.entries
    }

    /// Whether the old manifest identity was retired.
    #[must_use]
    pub fn contains(&self, session: RecordingSessionId, content_hash: &str) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.session_id == session && entry.content_hash == content_hash)
    }

    /// Whether the session's reservation has already been retired.
    #[must_use]
    pub fn contains_session(&self, session: RecordingSessionId) -> bool {
        self.entries.iter().any(|entry| entry.session_id == session)
    }

    /// Read-only consistency check against an exact Project projection, for
    /// callers preserving already-validated Saved history. This does not mint
    /// or transfer recording ownership or authorize deletion.
    ///
    /// # Errors
    /// A foreign Project, retired ID collision or already-applied retired session.
    pub fn validate_project(&self, project: &Project) -> Result<(), Error> {
        if project.project_id != self.project_id {
            return Err(refused("retirement ledger belongs to another Project"));
        }
        if self.ids.is_empty() {
            return Ok(());
        }
        let mut collision = false;
        project.for_each_issuable_raw(|raw| collision |= self.ids.contains(&raw));
        if collision
            || self.entries.iter().any(|entry| {
                project
                    .recording
                    .applied_commits
                    .contains_key(&entry.session_id)
            })
        {
            return Err(refused("Project contains a retired reservation or ID"));
        }
        Ok(())
    }
}

/// Returned only after the durable sidecar publication and exact readback.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordingRetirementReceipt {
    /// The exact retired manifest identity and IDs.
    pub reservation: RetiredRecordingReservation,
    /// Minimum next generator position.
    pub allocator_floor: u128,
    /// SHA-256 of the actual readback ledger bytes.
    pub ledger_digest: ContentDigest,
}

fn relative(name: &str) -> Result<RelativePath, Error> {
    RelativePath::new(name).map_err(io_error)
}

fn same_root(root: &RootedDir, path: &Path) -> Result<(), Error> {
    let current = RootedDir::open(path).map_err(io_error)?;
    if root.dir_identity().map_err(io_error)? != current.dir_identity().map_err(io_error)? {
        return Err(refused("selected directory object changed"));
    }
    Ok(())
}

pub(super) fn read_rooted_optional(
    root: &RootedDir,
    name: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>, Error> {
    let file = match root.open_regular(&relative(name)?, FollowMode::NoFollow) {
        Ok(file) => file,
        Err(error) if error.kind() == FileErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(error)),
    };
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() > limit {
        return Err(refused("bundle document exceeds read budget"));
    }
    Ok(Some(bytes))
}

fn check_snapshot_roots(
    root: &RootedDir,
    project_id: ProjectId,
    ledger: &RecordingRetirementLedger,
    cancelled_session: RecordingSessionId,
) -> Result<(), Error> {
    let rel = relative("snapshots")?;
    let snapshots = root
        .open_dir(&rel, FollowMode::NoFollow)
        .map_err(io_error)?;
    let mut names = Vec::new();
    let outcome = snapshots
        .read_dir_each(&relative("")?, FollowMode::NoFollow, &mut |entry| {
            let Ok(name) = entry.name.into_string() else {
                return EntryFlow::Stop;
            };
            if names.len() >= MAX_SNAPSHOTS
                || entry.kind != NodeKind::File
                || snapshot_revision(&name).is_none_or(|r| snapshot_name(r) != name)
            {
                return EntryFlow::Stop;
            }
            names.push(name);
            EntryFlow::Continue
        })
        .map_err(io_error)?;
    if outcome != EnumerationOutcome::Complete {
        return Err(refused(
            "incomplete or unsupported saved snapshot inventory",
        ));
    }
    names.sort_unstable();
    let per_snapshot = SnapshotLimits::default().max_snapshot_bytes;
    let mut remaining = per_snapshot.saturating_mul(4);
    for name in names {
        let bytes = read_rooted_optional(&snapshots, &name, per_snapshot.min(remaining))?
            .ok_or_else(|| refused("saved snapshot vanished"))?;
        remaining = remaining
            .checked_sub(bytes.len())
            .ok_or_else(|| refused("saved snapshot inventory budget exhausted"))?;
        let envelope: SnapshotEnvelope = serde_json::from_slice(&bytes)?;
        if envelope.project_id != project_id
            || envelope.project.project_id != project_id
            || snapshot_revision(&name) != Some(envelope.revision)
        {
            return Err(refused("saved snapshot identity mismatch"));
        }
        let project = if envelope.schema_version == SCHEMA_VERSION {
            envelope.project
        } else {
            crate::migration::migrate_to_current(envelope.schema_version, envelope.project)?
        };
        project.validate_references()?;
        project.check_id_watermark()?;
        require_unapplied_root(&project, ledger, cancelled_session)?;
    }
    Ok(())
}

fn require_unapplied_root(
    project: &Project,
    ledger: &RecordingRetirementLedger,
    session: RecordingSessionId,
) -> Result<(), Error> {
    if !project.variant_sets.is_empty() {
        return Err(refused(
            "external branch payload roots require a complete inventory",
        ));
    }
    if project.recording.applied_commits.contains_key(&session) {
        return Err(refused(
            "recording session is already applied in a Project root",
        ));
    }
    ledger.validate_project(project)
}

impl DirectoryBundleStore {
    /// Persist retirement metadata after the caller has independently
    /// validated the exact stopped stage/manifest and all its nonlocal
    /// pinned roots. This is the local-bundle witness, not a standalone
    /// authorization to cancel, and never authorizes media removal.
    ///
    /// The selected bundle's actual directory, expected project/revision,
    /// cooperating HEAD lease, all Live/Undo/Redo and saved snapshot roots
    /// are checked. Sidecar bytes are durably published and read back.
    ///
    /// # Errors
    /// Stale/incomplete/foreign roots or retirement evidence, contention,
    /// storage or readback failure. An ambiguous publish fences the
    /// attempted identities until a durable exact retry, not a success.
    pub fn persist_recording_retirement(
        &mut self,
        controller: &mut ProjectController,
        selected_bundle: &Path,
        expected_revision: ProjectRevision,
        entry: &RetiredRecordingReservation,
    ) -> Result<RecordingRetirementReceipt, Error> {
        let project_id = controller.live().project_id;
        if expected_revision != controller.live_revision()
            || !controller
                .live()
                .recording
                .sessions
                .contains_key(&entry.session_id)
        {
            return Err(refused("stale revision or foreign recording session"));
        }
        let root = RootedDir::open(selected_bundle).map_err(io_error)?;
        same_root(&root, &self.root)?;
        let lease = self
            .try_acquire_raw_asset_maintenance_lease()?
            .ok_or_else(|| refused("bundle maintenance is busy"))?;
        self.observe_project_raw_asset_roots(selected_bundle, project_id, controller)
            .map_err(io_error)?;
        let expected_head = controller.saved().map(|saved| saved.head.clone());
        let base = controller.recording_retirements().clone();
        let candidate = base.with_entry(entry)?;
        let pending = controller.pending_recording_retirements();
        if pending.is_some_and(|pending| pending != &candidate) {
            return Err(refused(
                "different retirement publication remains indeterminate",
            ));
        }
        let disk =
            match read_rooted_optional(&root, RECORDING_RETIREMENTS_SIDECAR, MAX_LEDGER_BYTES)? {
                None => RecordingRetirementLedger::empty(project_id),
                Some(bytes) => RecordingRetirementLedger::from_bytes(&bytes, project_id)?,
            };
        if disk != base && !(pending == Some(&candidate) && disk == candidate) {
            return Err(refused("retirement ledger changed since controller load"));
        }
        require_unapplied_root(controller.live(), &candidate, entry.session_id)?;
        for project in controller.history_states() {
            require_unapplied_root(project, &candidate, entry.session_id)?;
        }
        check_snapshot_roots(&root, project_id, &candidate, entry.session_id)?;
        let bytes = candidate.bytes()?;

        let check_scope = || -> Result<(), Error> {
            same_root(&root, selected_bundle)?;
            same_root(&root, &self.root)?;
            if !lease.still_ours() || self.head()? != expected_head {
                return Err(refused("bundle HEAD/maintenance authority changed"));
            }
            Ok(())
        };
        check_scope()?;
        let path = self.root.join(RECORDING_RETIREMENTS_SIDECAR);
        if let Err(error) = Self::publish_staged(
            &path,
            &bytes,
            PublishMode::Replace,
            Durability::FileAndDirectorySync,
        ) {
            if matches!(&error, PublishStepError::Publish(failure) if failure.effect() != PublishEffect::NotPublished)
            {
                controller.fence_pending_recording_retirements(candidate);
            }
            return Err(Self::publish_error(&path, error));
        }
        let readback = check_scope().and_then(|()| {
            read_rooted_optional(&root, RECORDING_RETIREMENTS_SIDECAR, MAX_LEDGER_BYTES)
        });
        if !matches!(&readback, Ok(Some(observed)) if observed == &bytes) {
            controller.fence_pending_recording_retirements(candidate);
            return Err(io_error(
                "retirement published but exact readback/authority indeterminate",
            ));
        }
        let allocator_floor = candidate.allocator_floor();
        controller.install_recording_retirements(candidate);
        Ok(RecordingRetirementReceipt {
            reservation: entry.clone(),
            allocator_floor,
            ledger_digest: ContentDigest::sha256(&bytes),
        })
    }
}

#[test]
fn unresolved_retirement_fences_ids_but_cannot_authorize_a_copy() {
    let id = ProjectId::new(1);
    let mut owner = ProjectController::new(
        Project::new(id, "pending"),
        Box::new(crate::CounterIdGenerator::new(10)),
    );
    let entry = RetiredRecordingReservation::new(
        RecordingSessionId::new(2),
        "0123456789abcdef".into(),
        ContentDigest::sha256(b"reservation"),
        vec![101, 102],
    )
    .unwrap();
    let pending = owner
        .resolved_recording_retirements()
        .unwrap()
        .with_entry(&entry)
        .unwrap();
    owner.fence_pending_recording_retirements(pending.clone());
    assert!(owner.peek_raw_id() >= pending.allocator_floor());
    assert!(owner.recording_session_has_retirement(entry.session_id()));
    assert!(owner.resolved_recording_retirements().is_err());

    owner.install_recording_retirements(pending.clone());
    assert_eq!(owner.resolved_recording_retirements().unwrap(), &pending);
}

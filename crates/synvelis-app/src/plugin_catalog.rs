//! Non-RT explicit plugin catalog admission. No module loads, process
//! startup, factory creation, or project/engine mutation happen here.
//! Only a trusted host integration can return scan observations.

pub mod scanner;
pub(crate) mod screen;
pub(crate) mod service;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ruviform_plugin_core::{ArtifactSha256, OwnedPluginDescriptor};
use ruviform_ui::ipc::{ErrorBody, codes};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::plugin_registry::{ExplicitPluginArtifact, PluginArtifactFormat};
use scanner::confirmation::ConfirmationReservation;

const MAX_ARTIFACTS: usize = 64;
const MAX_CLASSES: usize = 256;
const MAX_TEXT_BYTES: usize = 1024;
const MAX_ARTIFACT_METADATA_BYTES: usize = 64 * 1024;
const MAX_ARTIFACT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_WAIT: Duration = Duration::from_secs(60);

/// Available revisions from the trusted isolation boundary, not from a plugin
/// or a UI request. No revision means the capability is unavailable.
#[derive(Debug, Default)]
pub struct ScanAdapters {
    /// Isolated VST3 adapter revision.
    pub vst3: Option<String>,
    /// Isolated CLAP adapter revision.
    pub clap: Option<String>,
}

impl ScanAdapters {
    fn revision(&self, format: PluginArtifactFormat) -> Result<String, CatalogError> {
        let value = match format {
            PluginArtifactFormat::Vst3 => self.vst3.as_deref(),
            PluginArtifactFormat::Clap => self.clap.as_deref(),
        };
        value
            .filter(|s| !s.is_empty() && bounded_text(s))
            .map(str::to_owned)
            .ok_or(CatalogError::Unavailable)
    }
}

/// Immutable reservation for exactly one approved module, not authorization to load it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanTicket {
    generation: u64,
    format: PluginArtifactFormat,
    approved_path: PathBuf,
    digest: ArtifactSha256,
    adapter_rev: String,
}

impl ScanTicket {
    /// Monotonic selection generation.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// The selected ABI, never inferred by probing other artifacts.
    #[must_use]
    pub const fn format(&self) -> PluginArtifactFormat {
        self.format
    }

    /// The exact approved absolute file path.
    #[must_use]
    pub fn approved_path(&self) -> &Path {
        &self.approved_path
    }

    /// SHA-256 of the selected module at reservation.
    #[must_use]
    pub const fn digest(&self) -> &ArtifactSha256 {
        &self.digest
    }

    /// Expected isolated adapter revision.
    #[must_use]
    pub fn adapter_revision(&self) -> &str {
        &self.adapter_rev
    }
}

/// File failures and scanner rejections are distinct.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanRejection {
    /// The selected file no longer exists.
    MissingArtifact,
    /// The selected file is not a readable, bounded regular file.
    UnreadableArtifact,
    /// The trusted scan runner is unavailable for scanning or revalidation.
    AdapterUnavailable,
    /// The isolated worker rejected the binary or its ABI.
    AdapterRejected,
    /// Observed digest or adapter revision did not match the ticket.
    ProvenanceMismatch,
    /// The selected file's bytes changed.
    ArtifactChanged,
    /// Empty, duplicate, malformed or unbounded metadata from one artifact.
    InvalidDescriptors,
    /// At least one class ID is also declared by another selected artifact.
    DuplicatePluginId,
}

impl ScanRejection {
    const fn tag(self) -> &'static str {
        match self {
            Self::MissingArtifact => "missing-artifact",
            Self::UnreadableArtifact => "unreadable-artifact",
            Self::AdapterUnavailable => "adapter-unavailable",
            Self::AdapterRejected => "adapter-rejected",
            Self::ProvenanceMismatch => "provenance-mismatch",
            Self::ArtifactChanged => "artifact-changed",
            Self::InvalidDescriptors => "invalid-descriptors",
            Self::DuplicatePluginId => "duplicate-plugin-id",
        }
    }
}

/// Observation from a trusted isolation boundary, never accepted via IPC.
#[non_exhaustive]
#[derive(Debug)]
pub enum ScanObservation {
    /// Adapter-measured artifact identity and enumerated class metadata.
    Verified {
        /// Digest the adapter observed, not an echo of the requested input.
        digest: ArtifactSha256,
        /// Revision the isolated adapter reports.
        adapter_rev: String,
        /// Owned Ruviform descriptors, not fake statics.
        descriptors: Vec<OwnedPluginDescriptor>,
    },
    /// The isolation boundary rejected the scan.
    Rejected,
    /// The isolation boundary reached its deadline.
    TimedOut,
    /// The isolation boundary was cancelled.
    Cancelled,
}

/// Scan state for precisely one current ticket.
#[non_exhaustive]
#[derive(Debug, PartialEq, Eq)]
pub enum ScanStatus {
    /// Awaiting one observation.
    Pending,
    /// Verified metadata, still only a candidate.
    Verified(Vec<OwnedPluginDescriptor>),
    /// The reason for rejecting the candidate.
    Rejected(ScanRejection),
    /// No usable result by the deadline.
    TimedOut,
    /// User or adapter cancellation.
    Cancelled,
}

impl ScanStatus {
    // Observation is read-only. Retiring an active job belongs to its owner.
    fn at_deadline(&self, elapsed: bool) -> &Self {
        if elapsed && matches!(self, Self::Pending) {
            &Self::TimedOut
        } else {
            self
        }
    }

    fn projection(&self) -> Value {
        match self {
            Self::Pending => json!({"state":"pending"}),
            Self::Verified(rows) => json!({
                "state":"verified","classes":rows.iter().map(class_projection).collect::<Vec<_>>()
            }),
            Self::Rejected(reason) => json!({"state":"rejected","reason":reason.tag()}),
            Self::TimedOut => json!({"state":"timed-out"}),
            Self::Cancelled => json!({"state":"cancelled"}),
        }
    }
}

/// Confirmed metadata, without any factory, runner, or host handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogEntry {
    /// The confirmed selection and artifact/adapter provenance.
    pub ticket: ScanTicket,
    /// One class of the selected module.
    pub descriptor: OwnedPluginDescriptor,
}

/// Typed selection or confirmation failure; the last-good catalog is unchanged.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogError {
    /// Empty, too large, repeated, or not an absolute selection.
    InvalidSelection,
    /// No isolated adapter for one of the requested formats.
    Unavailable,
    /// Missing, unreadable, or changed selected artifact.
    Artifact(ScanRejection),
    /// The deadline is not in the bounded future.
    InvalidDeadline,
    /// Generation cannot be safely incremented.
    Exhausted,
    /// No matching current pending ticket or generation.
    Stale,
    /// Incomplete, rejected, or cancelled candidate.
    NotVerified,
    /// The ID would collide in the existing one-ID product registry.
    DuplicatePluginId,
}

#[derive(Debug)]
struct Batch {
    generation: u64,
    started: Instant,
    deadline: Instant,
    isolated_only: bool,
    cancelled: bool,
    isolation_reserved: BTreeMap<PathBuf, Arc<()>>,
    confirmation: Option<ConfirmationReservation>,
    results: Vec<(ScanTicket, ScanStatus)>,
}

/// Process-lifetime last-good catalog, separate from the candidate and live host.
#[derive(Debug, Default)]
pub struct PluginCatalog {
    sequence: u64,
    current: Option<Batch>,
    confirmed_generation: Option<u64>,
    entries: Vec<CatalogEntry>,
}

impl PluginCatalog {
    /// Reserve a generation only after validating every explicit selection.
    /// File hashing is non-RT. The eventual isolated adapter must honor the
    /// deadline supplied by the application.
    ///
    /// # Errors
    /// Invalid selection or deadline, exhausted generation, or unavailable
    /// adapter or selected file.
    pub fn begin(
        &mut self,
        selection: Vec<ExplicitPluginArtifact>,
        adapters: &ScanAdapters,
        now: Instant,
        deadline: Instant,
    ) -> Result<Vec<ScanTicket>, CatalogError> {
        validate_selection(&selection)?;
        let generation = self.next_generation(now, deadline)?;
        // Check every required capability before hashing any selected file.
        let revisions = selection
            .iter()
            .map(|p| adapters.revision(p.format))
            .collect::<Result<Vec<_>, _>>()?;
        let tickets = selection
            .into_iter()
            .zip(revisions)
            .map(|(p, adapter_rev)| {
                let digest = measure(&p.path).map_err(CatalogError::Artifact)?;
                Ok(ScanTicket {
                    generation,
                    format: p.format,
                    approved_path: p.path,
                    digest,
                    adapter_rev,
                })
            })
            .collect::<Result<Vec<_>, CatalogError>>()?;

        self.install_batch(generation, now, deadline, false, &tickets);
        Ok(tickets)
    }

    fn next_generation(&self, now: Instant, deadline: Instant) -> Result<u64, CatalogError> {
        if deadline <= now || deadline.duration_since(now) > MAX_WAIT {
            return Err(CatalogError::InvalidDeadline);
        }
        self.sequence.checked_add(1).ok_or(CatalogError::Exhausted)
    }

    fn install_batch(
        &mut self,
        generation: u64,
        now: Instant,
        deadline: Instant,
        isolated_only: bool,
        tickets: &[ScanTicket],
    ) {
        self.sequence = generation;
        self.current = Some(Batch {
            generation,
            started: now,
            deadline,
            isolated_only,
            cancelled: false,
            isolation_reserved: BTreeMap::new(),
            confirmation: None,
            results: tickets
                .iter()
                .cloned()
                .map(|t| (t, ScanStatus::Pending))
                .collect(),
        });
    }

    /// Attach one correlated result to a legacy (non-isolated-only) batch. Terminal, stale, and duplicate replies
    /// cannot overwrite a pending generation or a confirmed catalog.
    ///
    /// # Errors
    /// Stale, unknown, cancelled, or already resolved ticket; isolated-only
    /// batches require typed receipts through the explicit confirmation path.
    pub fn complete(
        &mut self,
        ticket: &ScanTicket,
        observation: ScanObservation,
        now: Instant,
    ) -> Result<(), CatalogError> {
        let batch = self.batch_mut(ticket.generation)?;
        if batch.isolated_only {
            return Err(CatalogError::NotVerified);
        }
        let (_, status) = batch
            .results
            .iter_mut()
            .find(|(t, _)| t == ticket)
            .ok_or(CatalogError::Stale)?;
        if batch.cancelled || now < batch.started || *status != ScanStatus::Pending {
            return Err(CatalogError::Stale);
        }
        *status = if now >= batch.deadline {
            ScanStatus::TimedOut
        } else {
            verify_observation(ticket, observation)
        };
        Ok(())
    }

    /// Expire pending replies. A fully verified candidate does not expire
    /// merely because the user spends time reviewing it.
    pub fn expire(&mut self, now: Instant) {
        if let Some(batch) = &mut self.current
            && now >= batch.deadline
        {
            for (_, state) in &mut batch.results {
                if *state == ScanStatus::Pending {
                    *state = ScanStatus::TimedOut;
                }
            }
        }
    }

    /// Invalidate a candidate, not the already confirmed catalog.
    /// Actual worker cancellation is the isolation boundary's responsibility.
    ///
    /// # Errors
    /// The supplied generation is no longer current.
    pub fn cancel(&mut self, generation: u64) -> Result<(), CatalogError> {
        let batch = self.batch_mut(generation)?;
        batch.cancelled = true;
        if let Some(reservation) = &batch.confirmation {
            reservation.cancel();
        }
        for (_, state) in &mut batch.results {
            if matches!(state, ScanStatus::Pending | ScanStatus::Verified(_)) {
                *state = ScanStatus::Cancelled;
            }
        }
        Ok(())
    }

    /// Explicit confirmation rechecks every artifact and atomically replaces
    /// only catalog metadata. It never loads a plugin or edits a project.
    ///
    /// # Errors
    /// Stale/incomplete/cancelled generation, changed/unreadable artifact,
    /// or duplicate plugin ID. There is no partial commit.
    pub fn confirm(&mut self, generation: u64) -> Result<(), CatalogError> {
        let batch = self.batch_mut(generation)?;
        if batch.cancelled || batch.isolated_only || batch.confirmation.is_some() {
            return Err(CatalogError::NotVerified);
        }
        let mut ids = BTreeSet::new();
        let mut next = Vec::new();
        for (ticket, state) in &mut batch.results {
            let ScanStatus::Verified(rows) = state else {
                return Err(CatalogError::NotVerified);
            };
            if let Err(reason) = unchanged(ticket) {
                *state = ScanStatus::Rejected(reason);
                return Err(CatalogError::Artifact(reason));
            }
            for descriptor in rows {
                if !ids.insert(descriptor.id.clone()) {
                    return Err(CatalogError::DuplicatePluginId);
                }
                next.push(CatalogEntry {
                    ticket: ticket.clone(),
                    descriptor: descriptor.clone(),
                });
            }
        }
        self.entries = next;
        self.confirmed_generation = Some(generation);
        self.current = None;
        Ok(())
    }

    /// The confirmed generation, never the candidate generation.
    #[must_use]
    pub const fn confirmed_generation(&self) -> Option<u64> {
        self.confirmed_generation
    }

    /// Last-good metadata in user selection / adapter report order.
    #[must_use]
    pub fn entries(&self) -> &[CatalogEntry] {
        &self.entries
    }

    /// Latest candidate status for an exact ticket.
    #[must_use]
    pub fn status(&self, ticket: &ScanTicket) -> Option<&ScanStatus> {
        self.current
            .as_ref()?
            .results
            .iter()
            .find_map(|(t, s)| (t == ticket).then_some(s))
    }

    fn batch_mut(&mut self, generation: u64) -> Result<&mut Batch, CatalogError> {
        self.current
            .as_mut()
            .filter(|b| b.generation == generation)
            .ok_or(CatalogError::Stale)
    }

    pub(crate) fn projection(&self) -> Value {
        self.projection_with_scanner(false)
    }

    pub(crate) fn projection_with_scanner(&self, scanner_available: bool) -> Value {
        let entries = self.entries.iter().map(|row| json!({
            "ticket":ticket_projection(&row.ticket), "class":class_projection(&row.descriptor)
        })).collect::<Vec<_>>();
        let candidate = self.current.as_ref().map(|batch| {
            let elapsed = Instant::now() >= batch.deadline;
            json!({
                "generation":batch.generation, "cancelled":batch.cancelled,
                "results":batch.results.iter().map(|(t,s)| json!({
                    "ticket":ticket_projection(t), "result":s.at_deadline(elapsed).projection()
                })).collect::<Vec<_>>(),
            })
        });
        json!({
            "scanner": if scanner_available { "available" } else { "unavailable" },
            "confirmed_generation":self.confirmed_generation,
            "entries":entries,"candidate":candidate
        })
    }
}

fn ticket_projection(t: &ScanTicket) -> Value {
    json!({
        "format":t.format().as_str(),"generation":t.generation(),
        "sha256":t.digest().as_str(),"adapter_rev":t.adapter_revision()
    })
}

fn class_projection(d: &OwnedPluginDescriptor) -> Value {
    json!({"id":d.id,"name":d.name,"version":d.version})
}

fn validate_selection(selection: &[ExplicitPluginArtifact]) -> Result<(), CatalogError> {
    let mut paths = BTreeSet::new();
    if selection.is_empty()
        || selection.len() > MAX_ARTIFACTS
        || selection
            .iter()
            .any(|p| !explicit_file_path(&p.path) || !paths.insert(&p.path))
    {
        return Err(CatalogError::InvalidSelection);
    }
    Ok(())
}

fn explicit_file_path(path: &Path) -> bool {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    // An explicit Windows volume path is not a UNC share or device namespace.
    match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        }
        _ => !cfg!(windows),
    }
}

fn bounded_text(s: &str) -> bool {
    s.len() <= MAX_TEXT_BYTES && !s.chars().any(char::is_control)
}

fn descriptors_valid(rows: &[OwnedPluginDescriptor]) -> bool {
    if rows.is_empty() || rows.len() > MAX_CLASSES {
        return false;
    }
    let mut ids = BTreeSet::new();
    let mut bytes = 0;
    for row in rows {
        if row.id.trim().is_empty() || !ids.insert(&row.id) || row.features.len() > MAX_CLASSES {
            return false;
        }
        for field in [&row.id, &row.name, &row.vendor, &row.version]
            .into_iter()
            .chain(&row.features)
        {
            if !bounded_text(field) {
                return false;
            }
            bytes += field.len();
            if bytes > MAX_ARTIFACT_METADATA_BYTES {
                return false;
            }
        }
    }
    true
}

fn verify_observation(ticket: &ScanTicket, observation: ScanObservation) -> ScanStatus {
    match observation {
        ScanObservation::Verified {
            digest,
            adapter_rev,
            descriptors,
        } => {
            if digest != ticket.digest || adapter_rev != ticket.adapter_rev {
                ScanStatus::Rejected(ScanRejection::ProvenanceMismatch)
            } else if let Err(reason) = unchanged(ticket) {
                ScanStatus::Rejected(reason)
            } else if !descriptors_valid(&descriptors) {
                ScanStatus::Rejected(ScanRejection::InvalidDescriptors)
            } else {
                ScanStatus::Verified(descriptors)
            }
        }
        ScanObservation::Rejected => ScanStatus::Rejected(ScanRejection::AdapterRejected),
        ScanObservation::TimedOut => ScanStatus::TimedOut,
        ScanObservation::Cancelled => ScanStatus::Cancelled,
    }
}

fn unchanged(ticket: &ScanTicket) -> Result<(), ScanRejection> {
    if measure(&ticket.approved_path)? != ticket.digest {
        return Err(ScanRejection::ArtifactChanged);
    }
    Ok(())
}

fn read_error(kind: std::io::ErrorKind) -> ScanRejection {
    if kind == std::io::ErrorKind::NotFound {
        ScanRejection::MissingArtifact
    } else {
        ScanRejection::UnreadableArtifact
    }
}

fn measure(path: &Path) -> Result<ArtifactSha256, ScanRejection> {
    // Reject directory bundles and observed symlinks; this is only a
    // fingerprint, not a filesystem lock or authority to load a module.
    let info = std::fs::symlink_metadata(path).map_err(|error| read_error(error.kind()))?;
    if !info.is_file() || info.len() > MAX_ARTIFACT_BYTES {
        return Err(ScanRejection::UnreadableArtifact);
    }
    let file = std::fs::File::open(path).map_err(|error| read_error(error.kind()))?;
    if !file
        .metadata()
        .map_err(|error| read_error(error.kind()))?
        .is_file()
    {
        return Err(ScanRejection::UnreadableArtifact);
    }
    let mut hash = Sha256::new();
    if std::io::copy(&mut file.take(MAX_ARTIFACT_BYTES + 1), &mut hash)
        .map_err(|error| read_error(error.kind()))?
        > MAX_ARTIFACT_BYTES
    {
        return Err(ScanRejection::UnreadableArtifact);
    }
    ArtifactSha256::new(format!("{:x}", hash.finalize()))
        .map_err(|_| ScanRejection::UnreadableArtifact)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    artifacts: Vec<Selection>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    format: String,
    path: PathBuf,
}

pub(crate) fn parse_scan_request(params: &Value) -> Result<Vec<ExplicitPluginArtifact>, ErrorBody> {
    let invalid = || {
        ErrorBody::new(
            codes::INVALID_PARAMS,
            "Select exact absolute VST3/CLAP module paths",
        )
    };
    let request: Request = serde_json::from_value(params.clone()).map_err(|_| invalid())?;
    let selection = request
        .artifacts
        .into_iter()
        .map(|choice| {
            let format = PluginArtifactFormat::parse(&choice.format).ok_or_else(invalid)?;
            Ok(ExplicitPluginArtifact {
                format,
                path: choice.path,
            })
        })
        .collect::<Result<Vec<_>, ErrorBody>>()?;
    validate_selection(&selection).map_err(|_| invalid())?;
    Ok(selection)
}

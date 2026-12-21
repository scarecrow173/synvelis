//! Explicit approval of isolated scan metadata, and separate off-UI revalidation.
//! This is a trusted Rust boundary, not an IPC operation or module-load permit.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use ruviform_plugin_core::scan_artifact::{measure_scan_bytes, open_scan_file};
use ruviform_plugin_core::{ArtifactSha256, OwnedPluginDescriptor};

use super::{ApprovedScanGrant, ScanCompletion, ScanWorkError};
use crate::plugin_catalog::{
    Batch, CatalogEntry, MAX_WAIT, PluginCatalog, ScanObservation, ScanRejection, ScanStatus,
    ScanTicket, descriptors_valid,
};

const APPROVAL_OPEN: u8 = 0;
const APPROVAL_CANCELLED: u8 = 1;
const APPROVAL_CLAIMED: u8 = 2;

/// Refusal of a metadata confirmation. No confirmed entry changes on error.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[non_exhaustive]
pub enum ConfirmationError {
    /// The exact generation, catalog owner, or approval snapshot changed.
    Stale,
    /// At least one required scan result was absent, mismatched or not verified.
    NotVerified,
    /// Different rows would collide in the existing one-ID catalog.
    DuplicatePluginId,
    /// The requested revalidation deadline is not in the bounded future.
    InvalidDeadline,
    /// This candidate already has a preview or a consumed confirmation.
    AlreadyReserved,
    /// The owner cancelled this candidate or its revalidation.
    Cancelled,
    /// The scan or explicit revalidation deadline elapsed.
    TimedOut,
    /// Open or read failed for the exact selected module.
    ArtifactRead(io::ErrorKind),
    /// The independently read module digest differed from the approved one.
    ArtifactChanged,
    /// Open or read failed for the exact trusted runner.
    RunnerRead(io::ErrorKind),
    /// The independently read runner digest differed from the approved one.
    RunnerChanged,
}

#[derive(Debug)]
pub(in crate::plugin_catalog) struct ConfirmationReservation {
    token: Arc<AtomicU8>,
    prepared: bool,
}

impl ConfirmationReservation {
    pub(in crate::plugin_catalog) fn cancel(&self) {
        let _ = cancel_token(&self.token);
    }
}

impl Drop for ConfirmationReservation {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct Capture {
    ticket: ScanTicket,
    grant: ApprovedScanGrant,
    descriptors: Vec<OwnedPluginDescriptor>,
}

/// A whole scanned batch to display before a separate owner confirmation.
///
/// Only the current catalog can create it from trusted worker packets. Its
/// configuration is not supplied by, or exposed through, raw IPC.
pub struct CatalogConfirmationPreview {
    generation: u64,
    token: Arc<AtomicU8>,
    artifacts: Vec<Capture>,
}

impl CatalogConfirmationPreview {
    /// Numeric generation for display. This alone is not an approval.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Display metadata only. Trusted runner details remain private.
    pub fn rows(&self) -> impl Iterator<Item = (&ScanTicket, &OwnedPluginDescriptor)> {
        self.artifacts
            .iter()
            .flat_map(|a| a.descriptors.iter().map(move |row| (&a.ticket, row)))
    }
}

/// An exact one-shot confirmation, ready for an off-UI worker.
pub struct PreparedCatalogConfirmation {
    preview: CatalogConfirmationPreview,
    deadline: Instant,
}

/// Cancellation handle for one confirmation. It grants no file access.
#[derive(Clone)]
pub struct ConfirmationCancellation(Arc<AtomicU8>);

impl ConfirmationCancellation {
    /// Retire the worker/receipt only if cancellation wins the approval race.
    #[must_use]
    pub fn cancel(&self) -> bool {
        cancel_token(&self.0)
    }
}

/// Typed revalidation result; not yet applied to any catalog.
pub struct CatalogConfirmationReceipt {
    preview: CatalogConfirmationPreview,
    deadline: Instant,
    checked: Result<(), RevalidationFailure>,
}

impl CatalogConfirmationReceipt {
    /// Worker result only; owner commit may still reject a stale receipt.
    ///
    /// # Errors
    /// Reports a worker-side file check, cancellation, or deadline failure.
    pub const fn outcome(&self) -> Result<(), ConfirmationError> {
        match self.checked {
            Ok(()) => Ok(()),
            Err(failure) => Err(failure.reason),
        }
    }
}

impl PluginCatalog {
    /// Stage the entire exact verified selection as a reviewable candidate.
    ///
    /// Requires typed completions for the current Pending scan tickets before
    /// their deadline. A complete, authenticated batch with a failed scan
    /// or conflicting class IDs exposes terminal candidate states but never
    /// yields a preview.
    /// This performs no I/O and does not change last-good.
    ///
    /// # Errors
    ///
    /// Stale, incomplete, invalid, duplicated, or expired scan selection.
    pub fn capture_isolated_confirmation(
        &mut self,
        completions: Vec<ScanCompletion>,
    ) -> Result<CatalogConfirmationPreview, ConfirmationError> {
        let batch = self.current.as_mut().ok_or(ConfirmationError::Stale)?;
        if batch.cancelled {
            return Err(ConfirmationError::Cancelled);
        }
        if batch.confirmation.is_some() {
            return Err(ConfirmationError::AlreadyReserved);
        }
        let now = Instant::now();
        if now < batch.started {
            return Err(ConfirmationError::Stale);
        }
        if now >= batch.deadline {
            return Err(ConfirmationError::TimedOut);
        }
        let (artifacts, states) = collect_captures(batch, completions)?;
        let all_verified = artifacts.len() == states.len();
        let duplicate = states.contains(&ScanStatus::Rejected(ScanRejection::DuplicatePluginId));
        if Instant::now() >= batch.deadline {
            return Err(ConfirmationError::TimedOut);
        }
        for ((_, status), terminal) in batch.results.iter_mut().zip(states) {
            *status = terminal;
        }
        if duplicate {
            return Err(ConfirmationError::DuplicatePluginId);
        }
        if !all_verified {
            return Err(ConfirmationError::NotVerified);
        }
        let token = Arc::new(AtomicU8::new(APPROVAL_OPEN));
        batch.confirmation = Some(ConfirmationReservation {
            token: Arc::clone(&token),
            prepared: false,
        });
        Ok(CatalogConfirmationPreview {
            generation: batch.generation,
            token,
            artifacts,
        })
    }

    /// Consume the shown snapshot after a separate authorized owner action.
    ///
    /// Only a trusted product caller may use this. An origin window, worker
    /// result, or passing data validation is not consent. Revalidation uses
    /// a fresh bounded deadline. This neither opens files nor starts a job.
    ///
    /// # Errors
    ///
    /// Stale/cancelled/reused approval or invalid revalidation deadline.
    pub fn prepare_isolated_confirmation(
        &mut self,
        shown: CatalogConfirmationPreview,
        deadline: Instant,
    ) -> Result<PreparedCatalogConfirmation, ConfirmationError> {
        let now = Instant::now();
        if deadline <= now || deadline.duration_since(now) > MAX_WAIT {
            return Err(ConfirmationError::InvalidDeadline);
        }
        let batch = self
            .batch_mut(shown.generation)
            .map_err(|_| ConfirmationError::Stale)?;
        validate_current(batch, &shown)?;
        let reservation = batch
            .confirmation
            .as_mut()
            .ok_or(ConfirmationError::Stale)?;
        if reservation.prepared {
            return Err(ConfirmationError::AlreadyReserved);
        }
        reservation.prepared = true;
        Ok(PreparedCatalogConfirmation {
            preview: shown,
            deadline,
        })
    }

    /// Atomically commit an exact independently revalidated receipt, or nothing.
    ///
    /// A current file-check failure rejects only affected candidate rows,
    /// leaving the last-good catalog intact.
    /// No I/O, factory creation, or project edits. Metadata describes measured
    /// bytes, not a lock on a live path or later permission to load a module.
    ///
    /// # Errors
    ///
    /// Stale/cancelled/late/reused approval or the worker's typed refusal.
    pub fn commit_isolated_confirmation(
        &mut self,
        receipt: CatalogConfirmationReceipt,
    ) -> Result<(), ConfirmationError> {
        let result = self.commit_confirmation(&receipt);
        // This public entry consumes its one-shot receipt on every outcome.
        drop(receipt);
        result
    }

    /// Product owner recovery for a checked timeout only. The expired attempt
    /// is never revived; a returned preview requires fresh explicit approval.
    pub(in crate::plugin_catalog) fn commit_confirmation_for_owner(
        &mut self,
        receipt: CatalogConfirmationReceipt,
    ) -> (
        Result<(), ConfirmationError>,
        Option<CatalogConfirmationPreview>,
    ) {
        match self.commit_confirmation(&receipt) {
            Ok(()) => (Ok(()), None),
            Err(ConfirmationError::TimedOut)
                if receipt.checked.is_ok()
                    || receipt.outcome() == Err(ConfirmationError::TimedOut) =>
            {
                let retry = self.reissue_timed_out_preview(receipt.preview);
                (Err(ConfirmationError::TimedOut), retry)
            }
            Err(error) => (Err(error), None),
        }
    }

    fn commit_confirmation(
        &mut self,
        receipt: &CatalogConfirmationReceipt,
    ) -> Result<(), ConfirmationError> {
        let preview = &receipt.preview;
        let batch = self
            .batch_mut(preview.generation)
            .map_err(|_| ConfirmationError::Stale)?;
        validate_current(batch, preview)?;
        if !batch.confirmation.as_ref().is_some_and(|p| p.prepared) {
            return Err(ConfirmationError::Stale);
        }
        check_live(receipt.deadline, &preview.token)?;
        if let Err(failure) = receipt.checked {
            return failure.reject_candidate(batch, preview, receipt.deadline);
        }
        let next = preview
            .artifacts
            .iter()
            .flat_map(|artifact| {
                artifact.descriptors.iter().map(|descriptor| CatalogEntry {
                    ticket: artifact.ticket.clone(),
                    descriptor: descriptor.clone(),
                })
            })
            .collect();
        // Claim after constructing the next state, as before: work that
        // crosses the deadline must not publish even if revalidation passed.
        claim_receipt(receipt.deadline, &preview.token)?;
        self.entries = next;
        self.confirmed_generation = Some(preview.generation);
        self.current = None;
        Ok(())
    }

    fn reissue_timed_out_preview(
        &mut self,
        mut preview: CatalogConfirmationPreview,
    ) -> Option<CatalogConfirmationPreview> {
        let batch = self.batch_mut(preview.generation).ok()?;
        validate_binding(batch, &preview).ok()?;
        validate_rows(batch, &preview).ok()?;
        if !batch.confirmation.as_ref()?.prepared {
            return None;
        }
        // A timeout can be detected after a claim crosses its deadline. That
        // claim published nothing; an OPEN token must instead be retired
        // atomically so a competing cancellation cannot become a retry.
        if !cancel_token(&preview.token)
            && preview.token.load(Ordering::Acquire) != APPROVAL_CLAIMED
        {
            return None;
        }
        let token = Arc::new(AtomicU8::new(APPROVAL_OPEN));
        batch.confirmation = Some(ConfirmationReservation {
            token: Arc::clone(&token),
            prepared: false,
        });
        preview.token = token;
        Some(preview)
    }
}

fn collect_captures(
    batch: &Batch,
    completions: Vec<ScanCompletion>,
) -> Result<(Vec<Capture>, Vec<ScanStatus>), ConfirmationError> {
    if completions.len() != batch.results.len() || completions.is_empty() {
        return Err(ConfirmationError::NotVerified);
    }
    let mut by_path = BTreeMap::new();
    for completion in completions {
        let path = completion.ticket.approved_path().to_owned();
        if by_path.insert(path, completion).is_some() {
            return Err(ConfirmationError::NotVerified);
        }
    }
    let mut first_by_id = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    let mut artifacts = Vec::with_capacity(batch.results.len());
    let mut states = Vec::with_capacity(batch.results.len());
    for (index, (ticket, status)) in batch.results.iter().enumerate() {
        let reserved = batch
            .isolation_reserved
            .get(ticket.approved_path())
            .ok_or(ConfirmationError::Stale)?;
        let completion = by_path
            .remove(ticket.approved_path())
            .ok_or(ConfirmationError::NotVerified)?;
        if *status != ScanStatus::Pending
            || completion.ticket != *ticket
            || !Arc::ptr_eq(reserved, &completion.reservation)
        {
            return Err(ConfirmationError::Stale);
        }
        let grant = &completion.grant;
        if grant.format != ticket.format()
            || grant.artifact.as_path() != ticket.approved_path()
            || &grant.artifact_sha256 != ticket.digest()
            || grant.adapter_revision() != ticket.adapter_revision()
        {
            return Err(ConfirmationError::NotVerified);
        }
        // Never write a row before checking all sibling tickets and leases.
        if let Err(error) = &completion.outcome {
            states.push(scan_failure(*error)?);
            continue;
        }
        let a = decode_capture(completion)?;
        for row in &a.descriptors {
            match first_by_id.entry(row.id.clone()) {
                Entry::Vacant(entry) => {
                    entry.insert(index);
                }
                Entry::Occupied(entry) => {
                    conflicts.insert(*entry.get());
                    conflicts.insert(index);
                }
            }
        }
        states.push(ScanStatus::Verified(a.descriptors.clone()));
        artifacts.push(a);
    }
    // Authenticate the entire batch before exposing any terminal row. Neither
    // selection order nor completion order chooses which duplicate wins.
    for index in conflicts {
        states[index] = ScanStatus::Rejected(ScanRejection::DuplicatePluginId);
    }
    Ok((artifacts, states))
}

fn scan_failure(error: ScanWorkError) -> Result<ScanStatus, ConfirmationError> {
    use ruviform_plugin_host::ArtifactScanError as Rf;
    let reason = match error {
        ScanWorkError::Scanner(Rf::Cancelled) => return Ok(ScanStatus::Cancelled),
        ScanWorkError::Scanner(Rf::TimedOut) => return Ok(ScanStatus::TimedOut),
        ScanWorkError::Scanner(Rf::Unavailable) => ScanRejection::AdapterUnavailable,
        // RF intentionally does not distinguish missing from unreadable here.
        ScanWorkError::Scanner(Rf::InvalidArtifact) => ScanRejection::UnreadableArtifact,
        ScanWorkError::Scanner(Rf::ArtifactMismatch) => ScanRejection::ArtifactChanged,
        ScanWorkError::Scanner(Rf::AdapterMismatch | Rf::RunnerMismatch)
        | ScanWorkError::ProvenanceMismatch => ScanRejection::ProvenanceMismatch,
        ScanWorkError::DescriptorMismatch => ScanRejection::InvalidDescriptors,
        ScanWorkError::Scanner(_) => ScanRejection::AdapterRejected,
        ScanWorkError::InvalidGrant
        | ScanWorkError::StaleTicket
        | ScanWorkError::AlreadyReserved => {
            return Err(ConfirmationError::Stale);
        }
    };
    Ok(ScanStatus::Rejected(reason))
}

fn decode_capture(completion: ScanCompletion) -> Result<Capture, ConfirmationError> {
    let ScanCompletion {
        ticket,
        grant,
        outcome,
        ..
    } = completion;
    let Ok(ScanObservation::Verified {
        digest,
        adapter_rev,
        descriptors,
    }) = outcome
    else {
        return Err(ConfirmationError::NotVerified);
    };
    if &digest != ticket.digest()
        || adapter_rev != ticket.adapter_revision()
        || !descriptors_valid(&descriptors)
    {
        return Err(ConfirmationError::NotVerified);
    }
    Ok(Capture {
        ticket,
        grant: *grant,
        descriptors,
    })
}

fn validate_current(
    batch: &Batch,
    preview: &CatalogConfirmationPreview,
) -> Result<(), ConfirmationError> {
    validate_binding(batch, preview)?;
    validate_open(&preview.token)?;
    validate_rows(batch, preview)
}

fn validate_binding(
    batch: &Batch,
    preview: &CatalogConfirmationPreview,
) -> Result<(), ConfirmationError> {
    if !batch
        .confirmation
        .as_ref()
        .is_some_and(|p| Arc::ptr_eq(&p.token, &preview.token))
    {
        return Err(ConfirmationError::Stale);
    }
    if batch.cancelled {
        return Err(ConfirmationError::Cancelled);
    }
    Ok(())
}

fn validate_rows(
    batch: &Batch,
    preview: &CatalogConfirmationPreview,
) -> Result<(), ConfirmationError> {
    if batch.results.len() != preview.artifacts.len()
        || !batch
            .results
            .iter()
            .zip(&preview.artifacts)
            .all(|((ticket, status), a)| {
                ticket == &a.ticket
                    && matches!(status, ScanStatus::Verified(rows) if rows == &a.descriptors)
            })
    {
        return Err(ConfirmationError::Stale);
    }
    Ok(())
}

impl PreparedCatalogConfirmation {
    /// Retire this exact worker or a later queued receipt.
    #[must_use]
    pub fn cancellation(&self) -> ConfirmationCancellation {
        ConfirmationCancellation(Arc::clone(&self.preview.token))
    }

    /// Independently hash the pinned files on a non-RT, non-UI worker.
    ///
    /// No lookup, module load, publication, or replacement approval.
    /// Kernel I/O cannot be preempted.
    #[must_use]
    pub fn revalidate(self) -> CatalogConfirmationReceipt {
        let checked = self.revalidate_files();
        CatalogConfirmationReceipt {
            preview: self.preview,
            deadline: self.deadline,
            checked,
        }
    }

    fn revalidate_files(&self) -> Result<(), RevalidationFailure> {
        let mut runners = BTreeMap::new();
        for (index, artifact) in self.preview.artifacts.iter().enumerate() {
            let at_file = |reason| RevalidationFailure {
                index: Some(index),
                reason,
            };
            let grant = &artifact.grant;
            let runner = grant.runner.as_path();
            if let Some(old) = runners.insert(runner, &grant.runner_sha256) {
                if old != &grant.runner_sha256 {
                    return Err(at_file(ConfirmationError::RunnerChanged));
                }
            } else {
                self.expect_file(
                    runner,
                    &grant.runner_sha256,
                    ConfirmationError::RunnerRead,
                    ConfirmationError::RunnerChanged,
                )
                .map_err(at_file)?;
            }
            self.expect_file(
                &grant.artifact,
                &grant.artifact_sha256,
                ConfirmationError::ArtifactRead,
                ConfirmationError::ArtifactChanged,
            )
            .map_err(at_file)?;
        }
        check_live(self.deadline, &self.preview.token).map_err(|reason| RevalidationFailure {
            index: None,
            reason,
        })
    }

    fn expect_file(
        &self,
        path: &Path,
        expected: &ArtifactSha256,
        read_error: impl Fn(io::ErrorKind) -> ConfirmationError,
        changed: ConfirmationError,
    ) -> Result<(), ConfirmationError> {
        let token = &self.preview.token;
        check_live(self.deadline, token)?;
        let result = open_scan_file(path).and_then(|file| {
            measure_scan_bytes(CheckedRead {
                file,
                deadline: self.deadline,
                cancelled: token,
            })
        });
        check_live(self.deadline, token)?;
        if &result.map_err(|err| read_error(err.kind()))? != expected {
            return Err(changed);
        }
        Ok(())
    }
}

// Private correlation into the immutable, validated preview. The owner
// never reopens a path or infers a failed module from a failed runner.
#[derive(Clone, Copy)]
struct RevalidationFailure {
    index: Option<usize>,
    reason: ConfirmationError,
}

impl RevalidationFailure {
    fn reject_candidate(
        self,
        batch: &mut Batch,
        shown: &CatalogConfirmationPreview,
        deadline: Instant,
    ) -> Result<(), ConfirmationError> {
        let Some(index) = self.index else {
            return Err(self.reason);
        };
        let (reason, shared_runner) = match self.reason {
            ConfirmationError::ArtifactRead(kind) => {
                (crate::plugin_catalog::read_error(kind), false)
            }
            ConfirmationError::ArtifactChanged => (ScanRejection::ArtifactChanged, false),
            ConfirmationError::RunnerRead(_) => (ScanRejection::AdapterUnavailable, true),
            ConfirmationError::RunnerChanged => (ScanRejection::ProvenanceMismatch, true),
            _ => return Err(self.reason),
        };
        let affected = shown.artifacts.get(index).ok_or(ConfirmationError::Stale)?;
        // A queued negative receipt competes with cancellation by exactly
        // the same one-shot claim as a positive one.
        claim_receipt(deadline, &shown.token)?;
        for (i, ((_, status), artifact)) in
            batch.results.iter_mut().zip(&shown.artifacts).enumerate()
        {
            if i == index || (shared_runner && artifact.grant.runner == affected.grant.runner) {
                *status = ScanStatus::Rejected(reason);
            }
        }
        Err(self.reason)
    }
}

fn cancel_token(token: &AtomicU8) -> bool {
    token
        .compare_exchange(
            APPROVAL_OPEN,
            APPROVAL_CANCELLED,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_ok()
}

fn validate_open(token: &AtomicU8) -> Result<(), ConfirmationError> {
    match token.load(Ordering::Acquire) {
        APPROVAL_OPEN => Ok(()),
        APPROVAL_CANCELLED => Err(ConfirmationError::Cancelled),
        _ => Err(ConfirmationError::Stale),
    }
}

fn check_live(deadline: Instant, token: &AtomicU8) -> Result<(), ConfirmationError> {
    validate_open(token)?;
    if Instant::now() >= deadline {
        return Err(ConfirmationError::TimedOut);
    }
    Ok(())
}

fn claim_receipt(deadline: Instant, token: &AtomicU8) -> Result<(), ConfirmationError> {
    check_live(deadline, token)?;
    token
        .compare_exchange(
            APPROVAL_OPEN,
            APPROVAL_CLAIMED,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .map_err(|phase| {
            if phase == APPROVAL_CANCELLED {
                ConfirmationError::Cancelled
            } else {
                ConfirmationError::Stale
            }
        })?;
    // A claim that itself crossed the deadline still cannot publish, and will
    // not become reusable. The owner has not mutated last-good yet.
    if Instant::now() >= deadline {
        return Err(ConfirmationError::TimedOut);
    }
    Ok(())
}

struct CheckedRead<'a> {
    file: std::fs::File,
    deadline: Instant,
    cancelled: &'a AtomicU8,
}

impl Read for CheckedRead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        check_live(self.deadline, self.cancelled)
            .map_err(|_| io::Error::from(io::ErrorKind::ConnectionAborted))?;
        self.file.read(buf)
    }
}

#[cfg(test)]
mod tests;

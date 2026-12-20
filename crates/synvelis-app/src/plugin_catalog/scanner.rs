//! Explicit, trusted non-UI worker port. The port is never registered as an
//! IPC op and returns metadata, not an instance or a catalog publication.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use ruviform_plugin_core::{
    AdapterIdentity, ArtifactSha256, L1ArtifactLaunch, OwnedPluginDescriptor,
};
use ruviform_plugin_host::{ArtifactScanError, ArtifactScanReport, scan_artifact_once};

use super::{
    CatalogError, MAX_ARTIFACTS, PluginCatalog, ScanObservation, ScanStatus, ScanTicket,
    descriptors_valid, explicit_file_path,
};
use crate::plugin_registry::PluginArtifactFormat;

/// An exact approved module and a runner pin from a **trusted product caller**.
///
/// Construct only after the caller authorizes the module and provisions a
/// trusted runner. This type and the file digests are not proof of human
/// approval or an OS permission boundary. Do not construct it from raw IPC.
#[derive(Debug)]
pub struct ApprovedScanGrant {
    format: PluginArtifactFormat,
    artifact: PathBuf,
    artifact_sha256: ArtifactSha256,
    runner: PathBuf,
    runner_sha256: ArtifactSha256,
}

impl ApprovedScanGrant {
    /// Bind a grant to already authorized paths and caller-provisioned digests.
    /// Checks only path shape; it does not open files or execute anything.
    ///
    /// # Errors
    ///
    /// Rejects nonlocal/nonabsolute paths or reusing the module path as runner.
    pub fn new(
        format: PluginArtifactFormat,
        artifact: PathBuf,
        artifact_sha256: ArtifactSha256,
        runner: PathBuf,
        runner_sha256: ArtifactSha256,
    ) -> Result<Self, ScanWorkError> {
        if !explicit_file_path(&artifact) || !explicit_file_path(&runner) || artifact == runner {
            return Err(ScanWorkError::InvalidGrant);
        }
        Ok(Self {
            format,
            artifact,
            artifact_sha256,
            runner,
            runner_sha256,
        })
    }

    /// The adapter revision to supply in the trusted catalog adapter map.
    #[must_use]
    pub fn adapter_revision(&self) -> String {
        revision(self.format, &self.runner_sha256)
    }
}

fn revision(format: PluginArtifactFormat, runner_sha256: &ArtifactSha256) -> String {
    format!(
        "rf-scan-v1/wire{}/{}/sha256:{}",
        ruviform_plugin_core::wire::WIRE_VERSION,
        format.as_str(),
        runner_sha256.as_str(),
    )
}

/// Failures of the explicit worker port; none conveys permission to load.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanWorkError {
    /// Path shape or the grant's exact expected ticket does not match.
    InvalidGrant,
    /// The candidate or the exact pending ticket is no longer live.
    StaleTicket,
    /// A worker plan was already reserved for this ticket's generation.
    AlreadyReserved,
    /// Returned digest, ABI or runner image does not match the grant.
    ProvenanceMismatch,
    /// Metadata was malformed or conflicted with the same confirmed content key.
    DescriptorMismatch,
    /// The trusted runner returned a typed terminal failure.
    Scanner(ArtifactScanError),
}

impl std::fmt::Display for ScanWorkError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "explicit plugin scan work: {self:?}")
    }
}

impl std::error::Error for ScanWorkError {}

/// Owned, one-shot work packet; no borrow of the catalog, UI, or live host.
#[derive(Debug)]
pub struct PreparedScan {
    ticket: ScanTicket,
    grant: Box<ApprovedScanGrant>,
    reservation: Arc<()>,
    deadline: Instant,
    prior_descriptors: Vec<OwnedPluginDescriptor>,
}

/// Exact ticket plus its unpublished result. This does not change the catalog.
#[derive(Debug)]
pub struct ScanCompletion {
    ticket: ScanTicket,
    grant: Box<ApprovedScanGrant>,
    reservation: Arc<()>,
    outcome: Result<ScanObservation, ScanWorkError>,
}

impl ScanCompletion {
    /// Correlation identity for the owner's later stale/cancellation check.
    #[must_use]
    pub const fn ticket(&self) -> &ScanTicket {
        &self.ticket
    }

    /// Candidate metadata or a typed failure, never an authorization.
    #[must_use]
    pub const fn outcome(&self) -> &Result<ScanObservation, ScanWorkError> {
        &self.outcome
    }

    /// Unpack without publishing; the catalog owner still applies its own
    /// stale, cancellation, and exact unchanged-file checks.
    pub fn into_parts(self) -> (ScanTicket, Result<ScanObservation, ScanWorkError>) {
        (self.ticket, self.outcome)
    }
}

impl PluginCatalog {
    /// Reserve one isolated-only generation from explicitly selected, pinned grants.
    ///
    /// A trusted product caller must obtain approval to examine each exact
    /// selected module and provision each exact runner/digest before calling.
    /// This checks the selection and its deadline but performs no I/O or work.
    /// Pinned digests are expected identities, not observations: the isolated
    /// worker still verifies bytes before starting and explicit confirmation
    /// must revalidate them again before any metadata is published.
    ///
    /// # Errors
    /// Empty, oversized or non-unique selection, inconsistent pins for a
    /// shared runner, a runner also selected as a module, invalid deadline,
    /// or exhausted generation. A rejected request preserves the prior
    /// candidate and last-good catalog.
    pub fn begin_isolated_scan(
        &mut self,
        grants: &[ApprovedScanGrant],
        now: Instant,
        deadline: Instant,
    ) -> Result<Vec<ScanTicket>, CatalogError> {
        if grants.is_empty() || grants.len() > MAX_ARTIFACTS {
            return Err(CatalogError::InvalidSelection);
        }
        let mut modules = BTreeSet::new();
        let mut runners = BTreeMap::new();
        for grant in grants {
            if !modules.insert(grant.artifact.as_path())
                || runners
                    .insert(grant.runner.as_path(), &grant.runner_sha256)
                    .is_some_and(|pin| pin != &grant.runner_sha256)
            {
                return Err(CatalogError::InvalidSelection);
            }
        }
        if runners.keys().any(|path| modules.contains(path)) {
            return Err(CatalogError::InvalidSelection);
        }
        let generation = self.next_generation(now, deadline)?;
        let tickets: Vec<_> = grants
            .iter()
            .map(|grant| ScanTicket {
                generation,
                format: grant.format,
                approved_path: grant.artifact.clone(),
                digest: grant.artifact_sha256.clone(),
                adapter_rev: grant.adapter_revision(),
            })
            .collect();
        self.install_batch(generation, now, deadline, true, &tickets);
        Ok(tickets)
    }

    /// Bind an existing pending ticket to an explicit trusted grant.
    /// Performs no file I/O; keeps the already reserved batch's absolute deadline.
    /// The reservation is one-shot; callers must share an explicit
    /// cancellation flag with their worker. This method does not start a job.
    ///
    /// # Errors
    ///
    /// Stale/nonpending ticket, expired batch, or grant mismatch.
    pub fn prepare_isolated_scan(
        &mut self,
        ticket: &ScanTicket,
        grant: ApprovedScanGrant,
    ) -> Result<PreparedScan, ScanWorkError> {
        let now = Instant::now();
        let batch = self
            .current
            .as_ref()
            .filter(|batch| batch.generation == ticket.generation)
            .ok_or(ScanWorkError::StaleTicket)?;
        if batch.cancelled
            || now < batch.started
            || self.status(ticket) != Some(&ScanStatus::Pending)
        {
            return Err(ScanWorkError::StaleTicket);
        }
        if now >= batch.deadline {
            return Err(ScanWorkError::Scanner(ArtifactScanError::TimedOut));
        }
        if ticket.format != grant.format
            || ticket.approved_path != grant.artifact
            || ticket.digest != grant.artifact_sha256
            || ticket.adapter_rev != grant.adapter_revision()
        {
            return Err(ScanWorkError::InvalidGrant);
        }
        let deadline = batch.deadline;
        let priors = self
            .entries
            .iter()
            .filter(|entry| {
                entry.ticket.format == ticket.format
                    && entry.ticket.digest == ticket.digest
                    && entry.ticket.adapter_rev == ticket.adapter_rev
            })
            .map(|entry| entry.descriptor.clone())
            .collect();
        let batch = self
            .batch_mut(ticket.generation)
            .map_err(|_| ScanWorkError::StaleTicket)?;
        if batch
            .isolation_reserved
            .contains_key(ticket.approved_path())
        {
            return Err(ScanWorkError::AlreadyReserved);
        }
        let reservation = Arc::new(());
        batch
            .isolation_reserved
            .insert(ticket.approved_path.clone(), Arc::clone(&reservation));
        Ok(PreparedScan {
            ticket: ticket.clone(),
            grant: Box::new(grant),
            reservation,
            deadline,
            prior_descriptors: priors,
        })
    }
}

impl PreparedScan {
    /// Run on a non-RT, non-UI worker only. Caller supplies the same cancel
    /// flag it will set with release ordering if this generation is retired.
    /// RF hashes the selected module and runner and reaps the direct child.
    /// A separate process is not a filesystem or network permission sandbox.
    #[must_use]
    pub fn run(self, cancelled: &AtomicBool) -> ScanCompletion {
        self.run_using(cancelled, scan_artifact_once)
    }

    fn run_using(
        self,
        cancelled: &AtomicBool,
        scan: impl FnOnce(
            &Path,
            &ArtifactSha256,
            &L1ArtifactLaunch,
            Instant,
            &AtomicBool,
        ) -> Result<ArtifactScanReport, ArtifactScanError>,
    ) -> ScanCompletion {
        let outcome = self.observe(cancelled, scan);
        ScanCompletion {
            ticket: self.ticket,
            grant: self.grant,
            reservation: self.reservation,
            outcome,
        }
    }

    fn observe(
        &self,
        cancelled: &AtomicBool,
        scan: impl FnOnce(
            &Path,
            &ArtifactSha256,
            &L1ArtifactLaunch,
            Instant,
            &AtomicBool,
        ) -> Result<ArtifactScanReport, ArtifactScanError>,
    ) -> Result<ScanObservation, ScanWorkError> {
        check_live(self.deadline, cancelled)?;
        let abi = AdapterIdentity::new(self.grant.format.as_str())
            .map_err(|_| ScanWorkError::InvalidGrant)?;
        let launch = L1ArtifactLaunch::new(
            self.grant.artifact.as_path(),
            self.grant.artifact_sha256.clone(),
            abi,
        );
        let report = scan(
            &self.grant.runner,
            &self.grant.runner_sha256,
            &launch,
            self.deadline,
            cancelled,
        );
        check_live(self.deadline, cancelled)?;
        let report = report.map_err(ScanWorkError::Scanner)?;
        if report.artifact_sha256 != self.grant.artifact_sha256
            || report.runner_sha256 != self.grant.runner_sha256
            || report.adapter_identity.as_str() != self.grant.format.as_str()
        {
            return Err(ScanWorkError::ProvenanceMismatch);
        }
        if !descriptors_valid(&report.descriptors)
            || !matches_confirmed_rows(&self.prior_descriptors, &report.descriptors)
        {
            return Err(ScanWorkError::DescriptorMismatch);
        }
        check_live(self.deadline, cancelled)?;
        Ok(ScanObservation::Verified {
            digest: report.artifact_sha256,
            adapter_rev: revision(self.grant.format, &report.runner_sha256),
            descriptors: report.descriptors,
        })
    }
}

fn check_live(deadline: Instant, cancelled: &AtomicBool) -> Result<(), ScanWorkError> {
    if cancelled.load(Ordering::Acquire) {
        Err(ScanWorkError::Scanner(ArtifactScanError::Cancelled))
    } else if Instant::now() >= deadline {
        Err(ScanWorkError::Scanner(ArtifactScanError::TimedOut))
    } else {
        Ok(())
    }
}

fn matches_confirmed_rows(
    prior: &[OwnedPluginDescriptor],
    found: &[OwnedPluginDescriptor],
) -> bool {
    if prior.is_empty() {
        return true;
    }
    if prior.len() != found.len() {
        return false;
    }
    let expected: BTreeMap<_, _> = prior.iter().map(|row| (row.id.as_str(), row)).collect();
    found.iter().all(|row| {
        expected
            .get(row.id.as_str())
            .is_some_and(|known| *known == row)
    })
}

pub mod confirmation;
pub mod jobs;

#[cfg(all(test, any(target_os = "linux", windows)))]
mod controlled_fixture;
#[cfg(test)]
mod tests;

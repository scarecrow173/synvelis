//! Product-owned explicit scan admission and confirmation jobs.
//!
//! The op carries the user's exact selection as an intent; admission never
//! browses directories, probes formats, or starts an unselected binary.  A
//! scan result remains candidate metadata until the separate confirmation op
//! revalidates the same bytes and commits it atomically.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use ruviform_plugin_core::ArtifactSha256;
use ruviform_ui::ipc::{ErrorBody, codes};
use ruviform_ui::{CallOutcome, JobSpec};
use serde_json::{Value, json};

use super::scanner::confirmation::{
    CatalogConfirmationPreview, CatalogConfirmationReceipt, ConfirmationCancellation,
    ConfirmationError,
};
use super::scanner::{ApprovedScanGrant, PreparedScan, ScanCompletion};
use super::{
    CatalogError, MAX_WAIT, PluginCatalog, ScanRejection, explicit_file_path, measure,
    parse_scan_request,
};
use crate::app::SynvelisApp;
use crate::plugin_registry::PluginArtifactFormat;

const RELAY_TICK: std::time::Duration = std::time::Duration::from_millis(5);

/// Failure to provision one trusted scan runner at the product boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScanRunnerProvisionError {
    /// The runner path is not an exact absolute local file path.
    InvalidPath,
    /// The runner is missing, unreadable, or not a bounded regular file.
    Unreadable,
    /// The runner bytes do not match the pinned SHA-256.
    DigestMismatch,
}

/// One exact scanner executable pinned by the product installation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedScanRunner {
    path: PathBuf,
    sha256: ArtifactSha256,
}

impl TrustedScanRunner {
    /// Verify and pin one runner. This is distribution/configuration trust,
    /// not consent to scan any module.
    ///
    /// # Errors
    /// Invalid path shape, unreadable file, or digest mismatch.
    pub fn provision(
        path: PathBuf,
        sha256: ArtifactSha256,
    ) -> Result<Self, ScanRunnerProvisionError> {
        if !explicit_file_path(&path) {
            return Err(ScanRunnerProvisionError::InvalidPath);
        }
        let observed = measure(&path).map_err(|_| ScanRunnerProvisionError::Unreadable)?;
        if observed != sha256 {
            return Err(ScanRunnerProvisionError::DigestMismatch);
        }
        Ok(Self { path, sha256 })
    }
}

/// Trusted runner inventory. Missing entries mean the capability is absent.
#[derive(Debug, Default)]
pub struct PluginScanRunners {
    vst3: Option<TrustedScanRunner>,
    clap: Option<TrustedScanRunner>,
}

impl PluginScanRunners {
    /// Verify and install one runner for `format`.
    ///
    /// # Errors
    /// Propagates runner path/read/digest provisioning failure.
    pub fn provision(
        &mut self,
        format: PluginArtifactFormat,
        path: PathBuf,
        sha256: ArtifactSha256,
    ) -> Result<(), ScanRunnerProvisionError> {
        let runner = TrustedScanRunner::provision(path, sha256)?;
        match format {
            PluginArtifactFormat::Vst3 => self.vst3 = Some(runner),
            PluginArtifactFormat::Clap => self.clap = Some(runner),
        }
        Ok(())
    }

    /// Whether at least one isolated scan ABI is configured.
    #[must_use]
    pub fn available(&self) -> bool {
        self.vst3.is_some() || self.clap.is_some()
    }

    fn runner(&self, format: PluginArtifactFormat) -> Option<&TrustedScanRunner> {
        match format {
            PluginArtifactFormat::Vst3 => self.vst3.as_ref(),
            PluginArtifactFormat::Clap => self.clap.as_ref(),
        }
    }
}

/// Runtime-owned asynchronous catalog work. Workers own only one-shot packets;
/// the app thread remains the sole catalog writer.
#[derive(Default)]
pub(crate) struct PluginScanRuntime {
    runners: PluginScanRunners,
    scan: Option<ActiveScanBatch>,
    preview: Option<CatalogConfirmationPreview>,
    confirmation: Option<ActiveConfirmation>,
}

struct ActiveScanBatch {
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    receiver: Receiver<ScanCompletion>,
    completions: Vec<ScanCompletion>,
    expected: usize,
}

struct ActiveConfirmation {
    generation: u64,
    receiver: Receiver<CatalogConfirmationReceipt>,
}

impl SynvelisApp {
    /// Install process-boundary trusted scan runners. Passing the default
    /// inventory disables the capability again.
    pub fn set_plugin_scan_runners(&mut self, runners: PluginScanRunners) {
        self.plugin_scan.runners = runners;
    }

    /// Whether the product has at least one pinned isolated scan runner.
    #[must_use]
    pub(crate) fn plugin_scanner_available(&self) -> bool {
        self.plugin_scan.runners.available()
    }

    /// Start one bounded scan of the exact explicit selection.
    ///
    /// # Errors
    /// Malformed selection, unavailable ABI capability, unreadable artifact,
    /// or internal admission failure.
    pub(crate) fn plugin_catalog_scan_call(
        &mut self,
        params: &Value,
    ) -> Result<CallOutcome, ErrorBody> {
        let selection = parse_scan_request(params)?;
        for artifact in &selection {
            if self.plugin_scan.runners.runner(artifact.format).is_none() {
                return Err(ErrorBody::new(
                    codes::UNAVAILABLE,
                    "Isolated plugin scanning is unavailable for the selected format",
                ));
            }
        }

        let mut grants = Vec::with_capacity(selection.len());
        for artifact in selection {
            let runner = self
                .plugin_scan
                .runners
                .runner(artifact.format)
                .expect("capability checked")
                .clone();
            let digest = measure(&artifact.path).map_err(|reason| {
                ErrorBody::new(
                    codes::INVALID_PARAMS,
                    format!("selected module is not readable: {}", rejection_tag(reason)),
                )
            })?;
            let grant = ApprovedScanGrant::new(
                artifact.format,
                artifact.path,
                digest,
                runner.path,
                runner.sha256,
            )
            .map_err(|_| ErrorBody::new(codes::INVALID_PARAMS, "invalid scan grant"))?;
            grants.push(grant);
        }

        let now = Instant::now();
        let deadline = now + MAX_WAIT;
        let tickets = match self
            .plugin_catalog_mut()
            .begin_isolated_scan(&grants, now, deadline)
        {
            Ok(tickets) => tickets,
            Err(error) => return Err(catalog_start_error(error)),
        };
        let mut plans = Vec::with_capacity(tickets.len());
        for (ticket, grant) in tickets.iter().cloned().zip(grants) {
            if let Ok(plan) = self
                .plugin_catalog_mut()
                .prepare_isolated_scan(&ticket, grant)
            {
                plans.push(plan);
            } else {
                let _ = self.plugin_catalog_mut().cancel(ticket.generation());
                return Err(ErrorBody::new(
                    codes::SERVICE_ERROR,
                    "failed to reserve isolated scan work",
                ));
            }
        }

        if let Some(active) = self.plugin_scan.scan.take() {
            active.cancelled.store(true, Ordering::Release);
        }
        self.plugin_scan.preview = None;
        let generation = tickets
            .first()
            .map(super::ScanTicket::generation)
            .ok_or_else(|| ErrorBody::new(codes::INVALID_PARAMS, "empty scan selection"))?;
        let expected = plans.len();
        let (send, receiver) = sync_channel(expected);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.plugin_scan.scan = Some(ActiveScanBatch {
            deadline,
            cancelled: Arc::clone(&cancelled),
            receiver,
            completions: Vec::with_capacity(expected),
            expected,
        });
        Ok(CallOutcome::Job(JobSpec::new(
            "explicit plugin catalog scan",
            move |ctx| run_scan_job(ctx, plans, &send, &cancelled, generation),
        )))
    }

    /// Start independent revalidation and publication of the currently shown
    /// verified scan candidate.
    ///
    /// # Errors
    /// No verified candidate, generation mismatch, already-running or stale
    /// confirmation.
    pub(crate) fn plugin_catalog_confirm_call(
        &mut self,
        params: &Value,
    ) -> Result<CallOutcome, ErrorBody> {
        if self.plugin_scan.confirmation.is_some() {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "plugin catalog confirmation is already running",
            ));
        }
        let requested = params.get("generation").and_then(Value::as_u64);
        let Some(preview) = self.plugin_scan.preview.as_ref() else {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "no verified plugin scan candidate is awaiting confirmation",
            ));
        };
        if requested.is_some_and(|generation| generation != preview.generation()) {
            return Err(ErrorBody::new(
                codes::INVALID_PARAMS,
                "plugin catalog confirmation generation does not match the candidate",
            ));
        }
        let generation = preview.generation();
        let preview = self.plugin_scan.preview.take().expect("preview checked");
        let deadline = Instant::now() + MAX_WAIT;
        let prepared = match self
            .plugin_catalog_mut()
            .prepare_isolated_confirmation(preview, deadline)
        {
            Ok(prepared) => prepared,
            Err(error) => return Err(confirmation_start_error(error)),
        };
        let cancellation = prepared.cancellation();
        let (send, receiver) = sync_channel(1);
        self.plugin_scan.confirmation = Some(ActiveConfirmation {
            generation,
            receiver,
        });
        Ok(CallOutcome::Job(JobSpec::new(
            "explicit plugin catalog confirmation",
            move |ctx| run_confirmation_job(ctx, prepared, &send, &cancellation, generation),
        )))
    }

    /// Reconcile nonblocking scan/confirmation worker packets on the UI pump.
    pub(crate) fn drain_plugin_catalog_work(&mut self) {
        let now = Instant::now();
        if self.plugin_catalog().has_expired_pending(now) {
            self.plugin_catalog_mut().expire(now);
        }

        let mut ready_scan = false;
        let mut expired_scan = false;
        if let Some(active) = self.plugin_scan.scan.as_mut() {
            while let Ok(completion) = active.receiver.try_recv() {
                active.completions.push(completion);
            }
            ready_scan = active.completions.len() == active.expected;
            expired_scan = !ready_scan && now >= active.deadline;
        }
        if ready_scan {
            let active = self.plugin_scan.scan.take().expect("ready scan");
            match self
                .plugin_catalog_mut()
                .capture_isolated_confirmation(active.completions)
            {
                Ok(preview) => self.plugin_scan.preview = Some(preview),
                Err(error) => {
                    tracing::warn!(error = ?error, "plugin scan candidate capture rejected");
                }
            }
        } else if expired_scan && let Some(active) = self.plugin_scan.scan.take() {
            active.cancelled.store(true, Ordering::Release);
            self.plugin_catalog_mut().expire(now);
        }

        let confirmation_done = match self.plugin_scan.confirmation.as_ref() {
            Some(active) => match active.receiver.try_recv() {
                Ok(receipt) => Some(Ok(receipt)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(active.generation)),
            },
            None => None,
        };
        match confirmation_done {
            Some(Ok(receipt)) => {
                self.plugin_scan.confirmation = None;
                if let Err(error) = self
                    .plugin_catalog_mut()
                    .commit_isolated_confirmation(receipt)
                {
                    tracing::warn!(error = ?error, "plugin catalog confirmation rejected");
                }
            }
            Some(Err(generation)) => {
                self.plugin_scan.confirmation = None;
                if self.plugin_catalog_mut().cancel(generation).is_ok() {
                    tracing::warn!("plugin catalog confirmation worker lost");
                }
            }
            None => {}
        }
    }
}

struct CancelRelay {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl CancelRelay {
    fn start(
        name: &str,
        runtime_cancelled: impl Fn() -> bool + Send + 'static,
        cancel: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                while !thread_stop.load(Ordering::Acquire) {
                    if runtime_cancelled() {
                        cancel();
                        break;
                    }
                    thread::park_timeout(RELAY_TICK);
                }
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for CancelRelay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

fn run_scan_job(
    ctx: &ruviform_ui::JobContext,
    plans: Vec<PreparedScan>,
    send: &mpsc::SyncSender<ScanCompletion>,
    cancelled: &Arc<AtomicBool>,
    generation: u64,
) -> Result<Value, ErrorBody> {
    let runtime = ctx.cancel_token();
    let relay_cancelled = Arc::clone(cancelled);
    let relay_runtime = runtime.clone();
    let relay = CancelRelay::start(
        "synvelis-plugin-scan-cancel",
        move || relay_runtime.is_cancelled(),
        move || relay_cancelled.store(true, Ordering::Release),
    )
    .map_err(|_| ErrorBody::new(codes::WORKER_FAILED, "scan cancellation relay unavailable"))?;

    let mut completed = 0usize;
    for plan in plans {
        let completion = plan.run(cancelled);
        if send.send(completion).is_err() {
            return Err(ErrorBody::new(
                codes::CANCELLED,
                "scan result owner no longer present",
            ));
        }
        completed += 1;
    }
    drop(relay);
    if cancelled.load(Ordering::Acquire) || runtime.is_cancelled() {
        Err(ErrorBody::new(codes::CANCELLED, "scan cancelled"))
    } else {
        Ok(json!({
            "generation": generation,
            "artifacts_completed": completed,
        }))
    }
}

fn run_confirmation_job(
    ctx: &ruviform_ui::JobContext,
    prepared: super::scanner::confirmation::PreparedCatalogConfirmation,
    send: &mpsc::SyncSender<CatalogConfirmationReceipt>,
    cancellation: &ConfirmationCancellation,
    generation: u64,
) -> Result<Value, ErrorBody> {
    let runtime = ctx.cancel_token();
    let relay_runtime = runtime.clone();
    let relay_cancel = cancellation.clone();
    let relay = CancelRelay::start(
        "synvelis-plugin-confirm-cancel",
        move || relay_runtime.is_cancelled(),
        move || {
            let _ = relay_cancel.cancel();
        },
    )
    .map_err(|_| {
        ErrorBody::new(
            codes::WORKER_FAILED,
            "confirmation cancellation relay unavailable",
        )
    })?;

    let receipt = prepared.revalidate();
    let cancelled =
        matches!(receipt.outcome(), Err(ConfirmationError::Cancelled)) || runtime.is_cancelled();
    if send.send(receipt).is_err() {
        return Err(ErrorBody::new(
            codes::CANCELLED,
            "confirmation result owner no longer present",
        ));
    }
    drop(relay);
    if cancelled {
        Err(ErrorBody::new(codes::CANCELLED, "confirmation cancelled"))
    } else {
        Ok(json!({ "generation": generation }))
    }
}

fn catalog_start_error(error: CatalogError) -> ErrorBody {
    let (code, message) = match error {
        CatalogError::InvalidSelection => (codes::INVALID_PARAMS, "invalid plugin scan selection"),
        CatalogError::Unavailable => (
            codes::UNAVAILABLE,
            "isolated plugin scanning is unavailable",
        ),
        CatalogError::InvalidDeadline | CatalogError::Exhausted => {
            (codes::SERVICE_ERROR, "invalid plugin scan deadline")
        }
        _ => (codes::SERVICE_ERROR, "plugin scan admission failed"),
    };
    ErrorBody::new(code, message)
}

fn confirmation_start_error(error: ConfirmationError) -> ErrorBody {
    let code = match error {
        ConfirmationError::NotVerified
        | ConfirmationError::Stale
        | ConfirmationError::AlreadyReserved => codes::UNAVAILABLE,
        ConfirmationError::Cancelled => codes::CANCELLED,
        _ => codes::SERVICE_ERROR,
    };
    ErrorBody::new(code, "plugin scan candidate cannot be confirmed")
}

fn rejection_tag(reason: ScanRejection) -> &'static str {
    match reason {
        ScanRejection::MissingArtifact => "missing",
        ScanRejection::UnreadableArtifact => "unreadable",
        _ => "invalid",
    }
}

impl PluginCatalog {
    pub(crate) fn has_expired_pending(&self, now: Instant) -> bool {
        self.current.as_ref().is_some_and(|batch| {
            batch.isolated_only
                && now >= batch.deadline
                && batch
                    .results
                    .iter()
                    .any(|(_, state)| matches!(state, super::ScanStatus::Pending))
        })
    }
}

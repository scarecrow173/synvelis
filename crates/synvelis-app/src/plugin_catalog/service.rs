//! Product-owned explicit scan admission and confirmation jobs.
//!
//! The op carries the user's exact selection as an intent; admission never
//! browses directories, probes formats, or starts an unselected binary.  A
//! scan result remains candidate metadata until the separate confirmation op
//! revalidates the same bytes and commits it atomically.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use ruviform_plugin_core::ArtifactSha256;
use ruviform_plugin_core::scan_artifact::{measure_scan_bytes, open_scan_file};
use ruviform_ui::ipc::{ErrorBody, codes};
use ruviform_ui::{CallOutcome, JobSpec};
use serde_json::{Value, json};

use super::scanner::confirmation::{
    CatalogConfirmationPreview, CatalogConfirmationReceipt, ConfirmationCancellation,
    ConfirmationError,
};
use super::scanner::jobs::{CancelRelay, RuntimePacket};
use super::scanner::{ApprovedScanGrant, PreparedScan, ScanCompletion};
use super::{
    MAX_WAIT, PluginCatalog, ScanRejection, explicit_file_path, measure, parse_scan_request,
    read_error,
};
use crate::app::SynvelisApp;
use crate::plugin_registry::{ExplicitPluginArtifact, PluginArtifactFormat};

const ADMISSION_TICK: Duration = Duration::from_millis(10);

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
    started: Instant,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    admission: Receiver<RuntimePacket<Result<Vec<ApprovedScanGrant>, ScanAdmissionFailure>>>,
    plans: Option<mpsc::SyncSender<(u64, Vec<PreparedScan>)>>,
    completions: Receiver<RuntimePacket<ScanCompletion>>,
    completion_packets: Vec<RuntimePacket<ScanCompletion>>,
    decision: Option<mpsc::SyncSender<CatalogWorkDecision>>,
    expected: usize,
    generation: Option<u64>,
}

impl Drop for ActiveScanBatch {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

struct ActiveConfirmation {
    generation: u64,
    cancellation: ConfirmationCancellation,
    receiver: Receiver<RuntimePacket<CatalogConfirmationReceipt>>,
    decision: Option<mpsc::SyncSender<CatalogWorkDecision>>,
}

struct ScanArtifactAdmission {
    artifact: ExplicitPluginArtifact,
    runner: TrustedScanRunner,
}

struct ScanJobIo {
    admission_send:
        mpsc::SyncSender<RuntimePacket<Result<Vec<ApprovedScanGrant>, ScanAdmissionFailure>>>,
    plans_receive: Receiver<(u64, Vec<PreparedScan>)>,
    completion_send: mpsc::SyncSender<RuntimePacket<ScanCompletion>>,
    decision_receive: Receiver<CatalogWorkDecision>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanAdmissionFailure {
    Cancelled,
    TimedOut,
    Artifact(ScanRejection),
    InvalidGrant,
}

/// The UI owner's terminal decision for worker output it alone may apply.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CatalogWorkDecision {
    Applied,
    Rejected(String),
    Cancelled,
    TimedOut,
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
    /// Artifact hashing runs inside the bounded job. Once measured, the job
    /// rendezvouses with the UI pump, which alone reserves tickets and returns
    /// the prepared isolated scan plans. No filesystem I/O or process startup
    /// happens on the UI thread.
    ///
    /// # Errors
    /// Malformed selection, unavailable ABI capability, or internal admission
    /// failure. File readability and scanner failures are terminal job errors.
    pub(crate) fn plugin_catalog_scan_call(
        &mut self,
        params: &Value,
    ) -> Result<CallOutcome, ErrorBody> {
        let selection = parse_scan_request(params)?;
        let mut admission = Vec::with_capacity(selection.len());
        for artifact in selection {
            let Some(runner) = self.plugin_scan.runners.runner(artifact.format) else {
                return Err(ErrorBody::new(
                    codes::UNAVAILABLE,
                    "Isolated plugin scanning is unavailable for the selected format",
                ));
            };
            admission.push(ScanArtifactAdmission {
                artifact,
                runner: runner.clone(),
            });
        }

        self.retire_inflight_scan();
        let started = Instant::now();
        let deadline = started + MAX_WAIT;
        let expected = admission.len();
        let (admission_send, admission_receive) = sync_channel(1);
        let (plans_send, plans_receive) = sync_channel(1);
        let (completion_send, completion_receive) = sync_channel(expected);
        let (decision_send, decision_receive) = sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_io = ScanJobIo {
            admission_send,
            plans_receive,
            completion_send,
            decision_receive,
        };
        self.plugin_scan.scan = Some(ActiveScanBatch {
            started,
            deadline,
            cancelled: Arc::clone(&cancelled),
            admission: admission_receive,
            plans: Some(plans_send),
            completions: completion_receive,
            completion_packets: Vec::with_capacity(expected),
            decision: Some(decision_send),
            expected,
            generation: None,
        });
        Ok(CallOutcome::Job(JobSpec::new(
            "explicit plugin catalog scan",
            move |ctx| run_scan_job(ctx, &admission, &worker_io, &cancelled, deadline),
        )))
    }

    /// Start independent revalidation and publication of the currently shown
    /// verified scan candidate.
    ///
    /// # Errors
    /// No verified candidate, missing or mismatched generation,
    /// already-running or stale confirmation.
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
        let Some(preview) = self.plugin_scan.preview.as_ref() else {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "no verified plugin scan candidate is awaiting confirmation",
            ));
        };
        let Some(requested) = params.get("generation").and_then(Value::as_u64) else {
            return Err(ErrorBody::new(
                codes::INVALID_PARAMS,
                "plugin catalog confirmation requires the candidate generation",
            ));
        };
        if requested != preview.generation() {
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
        let (decision_send, decision_receive) = sync_channel(1);
        self.plugin_scan.confirmation = Some(ActiveConfirmation {
            generation,
            cancellation: cancellation.clone(),
            receiver,
            decision: Some(decision_send),
        });
        Ok(CallOutcome::Job(JobSpec::new(
            "explicit plugin catalog confirmation",
            move |ctx| {
                run_confirmation_job(
                    ctx,
                    prepared,
                    &send,
                    &decision_receive,
                    &cancellation,
                    generation,
                    deadline,
                )
            },
        )))
    }

    /// Reconcile nonblocking scan/confirmation worker packets on the UI pump.
    pub(crate) fn drain_plugin_catalog_work(&mut self) {
        let now = Instant::now();
        if self.plugin_catalog().has_expired_pending(now) {
            self.plugin_catalog_mut().expire(now);
        }
        self.drain_scan_admission(now);
        self.drain_scan_completions(now);
        self.drain_confirmation_work();
    }

    fn retire_inflight_scan(&mut self) {
        let generation = self
            .plugin_scan
            .scan
            .take()
            .and_then(|active| active.generation);
        if let Some(generation) = generation {
            let _ = self.plugin_catalog_mut().cancel(generation);
        }
    }

    fn drain_scan_admission(&mut self, now: Instant) {
        enum AdmissionDrain {
            None,
            WorkerLost,
            Packet(RuntimePacket<Result<Vec<ApprovedScanGrant>, ScanAdmissionFailure>>),
        }

        let drained = match self.plugin_scan.scan.as_mut() {
            Some(active) if active.generation.is_none() => match active.admission.try_recv() {
                Ok(packet) => AdmissionDrain::Packet(packet),
                Err(TryRecvError::Empty) => AdmissionDrain::None,
                Err(TryRecvError::Disconnected) => AdmissionDrain::WorkerLost,
            },
            _ => AdmissionDrain::None,
        };
        match drained {
            AdmissionDrain::None => {}
            AdmissionDrain::WorkerLost => {
                self.plugin_scan.scan = None;
                tracing::warn!("plugin scan admission worker lost");
            }
            AdmissionDrain::Packet(packet) => self.admit_scan_packet(packet, now),
        }
    }

    fn admit_scan_packet(
        &mut self,
        packet: RuntimePacket<Result<Vec<ApprovedScanGrant>, ScanAdmissionFailure>>,
        now: Instant,
    ) {
        let Some((started, deadline, owner_cancelled)) =
            self.plugin_scan.scan.as_ref().map(|active| {
                (
                    active.started,
                    active.deadline,
                    active.cancelled.load(Ordering::Acquire),
                )
            })
        else {
            return;
        };
        let (measured, runtime_cancelled) = packet.into_parts();
        if runtime_cancelled || owner_cancelled || now >= deadline {
            self.plugin_scan.scan = None;
            return;
        }
        let grants = match measured {
            Ok(grants) => grants,
            Err(error) => {
                tracing::warn!(error = ?error, "plugin scan admission failed");
                self.plugin_scan.scan = None;
                return;
            }
        };

        let tickets = match self
            .plugin_catalog_mut()
            .begin_isolated_scan(&grants, started, deadline)
        {
            Ok(tickets) => tickets,
            Err(error) => {
                tracing::warn!(error = ?error, "plugin scan catalog admission rejected");
                self.plugin_scan.scan = None;
                return;
            }
        };
        let Some(generation) = tickets.first().map(super::ScanTicket::generation) else {
            self.plugin_scan.scan = None;
            return;
        };

        // The new batch is now current. Retire the owner-side handles for the
        // overwritten candidate; dropping the old batch has already cancelled
        // its approval token.
        self.plugin_scan.preview = None;
        if let Some(confirmation) = self.plugin_scan.confirmation.take() {
            let _ = confirmation.cancellation.cancel();
        }

        let mut plans = Vec::with_capacity(tickets.len());
        let mut preparation_failed = false;
        for (ticket, grant) in tickets.iter().cloned().zip(grants) {
            match self
                .plugin_catalog_mut()
                .prepare_isolated_scan(&ticket, grant)
            {
                Ok(plan) => plans.push(plan),
                Err(error) => {
                    tracing::warn!(error = ?error, "plugin scan reservation failed");
                    preparation_failed = true;
                    break;
                }
            }
        }
        if preparation_failed {
            let _ = self.plugin_catalog_mut().cancel(generation);
            self.plugin_scan.scan = None;
            return;
        }

        let sender = self
            .plugin_scan
            .scan
            .as_mut()
            .and_then(|active| active.plans.take());
        let sent = sender.is_some_and(|sender| sender.send((generation, plans)).is_ok());
        if !sent {
            let _ = self.plugin_catalog_mut().cancel(generation);
            self.plugin_scan.scan = None;
        } else if let Some(active) = self.plugin_scan.scan.as_mut() {
            active.generation = Some(generation);
        }
    }

    fn drain_scan_completions(&mut self, now: Instant) {
        enum ScanDrain {
            None,
            Ready,
            WorkerLost,
            Expired,
        }

        let drained = match self.plugin_scan.scan.as_mut() {
            None => ScanDrain::None,
            Some(active) => {
                let mut disconnected = false;
                loop {
                    match active.completions.try_recv() {
                        Ok(packet) => active.completion_packets.push(packet),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if active.generation.is_some() && active.completion_packets.len() == active.expected
                {
                    ScanDrain::Ready
                } else if active.generation.is_some() && disconnected {
                    ScanDrain::WorkerLost
                } else if now >= active.deadline {
                    ScanDrain::Expired
                } else {
                    ScanDrain::None
                }
            }
        };

        match drained {
            ScanDrain::None => {}
            ScanDrain::Ready => {
                let mut active = self.plugin_scan.scan.take().expect("ready scan");
                let generation = active.generation;
                let mut runtime_cancelled = active.cancelled.load(Ordering::Acquire);
                let packets = std::mem::take(&mut active.completion_packets);
                let mut completions = Vec::with_capacity(packets.len());
                for packet in packets {
                    let (completion, packet_cancelled) = packet.into_parts();
                    runtime_cancelled |= packet_cancelled;
                    completions.push(completion);
                }
                if runtime_cancelled {
                    if let Some(generation) = generation {
                        let _ = self.plugin_catalog_mut().cancel(generation);
                    }
                    send_owner_decision(&mut active.decision, CatalogWorkDecision::Cancelled);
                    return;
                }
                match self
                    .plugin_catalog_mut()
                    .capture_isolated_confirmation(completions)
                {
                    Ok(preview) => {
                        self.plugin_scan.preview = Some(preview);
                        send_owner_decision(&mut active.decision, CatalogWorkDecision::Applied);
                    }
                    Err(error) => {
                        tracing::warn!(error = ?error, "plugin scan candidate capture rejected");
                        send_owner_decision(
                            &mut active.decision,
                            CatalogWorkDecision::Rejected(format!(
                                "plugin scan candidate capture rejected: {error:?}"
                            )),
                        );
                    }
                }
            }
            ScanDrain::WorkerLost => {
                let generation = self
                    .plugin_scan
                    .scan
                    .take()
                    .and_then(|active| active.generation);
                if let Some(generation) = generation
                    && self.plugin_catalog_mut().cancel(generation).is_ok()
                {
                    tracing::warn!("plugin scan worker lost");
                }
            }
            ScanDrain::Expired => {
                if let Some(mut active) = self.plugin_scan.scan.take() {
                    send_owner_decision(&mut active.decision, CatalogWorkDecision::TimedOut);
                }
                self.plugin_catalog_mut().expire(now);
            }
        }
    }

    pub(in crate::plugin_catalog) fn commit_plugin_catalog_receipt(
        &mut self,
        receipt: CatalogConfirmationReceipt,
    ) -> Result<(), ConfirmationError> {
        let (result, retry_preview) = self
            .plugin_catalog_mut()
            .commit_confirmation_for_owner(receipt);
        self.plugin_scan.preview = retry_preview;
        result
    }

    fn drain_confirmation_work(&mut self) {
        enum ConfirmationDrain {
            None,
            Packet(RuntimePacket<CatalogConfirmationReceipt>),
            WorkerLost(u64),
        }

        let drained = match self.plugin_scan.confirmation.as_ref() {
            Some(active) => match active.receiver.try_recv() {
                Ok(packet) => ConfirmationDrain::Packet(packet),
                Err(TryRecvError::Empty) => ConfirmationDrain::None,
                Err(TryRecvError::Disconnected) => ConfirmationDrain::WorkerLost(active.generation),
            },
            None => ConfirmationDrain::None,
        };
        match drained {
            ConfirmationDrain::None => {}
            ConfirmationDrain::Packet(packet) => {
                let mut active = self
                    .plugin_scan
                    .confirmation
                    .take()
                    .expect("confirmation packet");
                let (receipt, runtime_cancelled) = packet.into_parts();
                if runtime_cancelled {
                    let _ = active.cancellation.cancel();
                    let _ = self.plugin_catalog_mut().cancel(active.generation);
                    send_owner_decision(&mut active.decision, CatalogWorkDecision::Cancelled);
                } else {
                    match self.commit_plugin_catalog_receipt(receipt) {
                        Ok(()) => {
                            send_owner_decision(&mut active.decision, CatalogWorkDecision::Applied);
                        }
                        Err(error) => {
                            tracing::warn!(error = ?error, "plugin catalog confirmation rejected");
                            send_owner_decision(
                                &mut active.decision,
                                CatalogWorkDecision::Rejected(format!(
                                    "plugin catalog confirmation rejected: {error:?}"
                                )),
                            );
                        }
                    }
                }
            }
            ConfirmationDrain::WorkerLost(generation) => {
                self.plugin_scan.confirmation = None;
                if self.plugin_catalog_mut().cancel(generation).is_ok() {
                    tracing::warn!("plugin catalog confirmation worker lost");
                }
            }
        }
    }
}

fn send_owner_decision(
    sender: &mut Option<mpsc::SyncSender<CatalogWorkDecision>>,
    decision: CatalogWorkDecision,
) {
    if let Some(sender) = sender.take() {
        let _ = sender.send(decision);
    }
}

fn admission_live(deadline: Instant, cancelled: &AtomicBool) -> Result<(), ScanAdmissionFailure> {
    if cancelled.load(Ordering::Acquire) {
        Err(ScanAdmissionFailure::Cancelled)
    } else if Instant::now() >= deadline {
        Err(ScanAdmissionFailure::TimedOut)
    } else {
        Ok(())
    }
}

fn measurement_io_check(deadline: Instant, cancelled: &AtomicBool) -> io::Result<()> {
    match admission_live(deadline, cancelled) {
        Ok(()) => Ok(()),
        Err(ScanAdmissionFailure::Cancelled) => Err(io::Error::new(
            io::ErrorKind::ConnectionAborted,
            "plugin scan admission cancelled",
        )),
        Err(ScanAdmissionFailure::TimedOut) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "plugin scan admission timed out",
        )),
        Err(_) => unreachable!(),
    }
}

struct CheckedMeasurement<'a> {
    file: std::fs::File,
    deadline: Instant,
    cancelled: &'a AtomicBool,
}

impl Read for CheckedMeasurement<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        measurement_io_check(self.deadline, self.cancelled)?;
        self.file.read(bytes)
    }
}

fn artifact_read_failure(error: &io::Error) -> ScanAdmissionFailure {
    ScanAdmissionFailure::Artifact(read_error(error.kind()))
}

fn measure_selected(
    path: &Path,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<ArtifactSha256, ScanAdmissionFailure> {
    admission_live(deadline, cancelled)?;
    let file = open_scan_file(path).map_err(|error| artifact_read_failure(&error))?;
    let measured = measure_scan_bytes(CheckedMeasurement {
        file,
        deadline,
        cancelled,
    })
    .map_err(|error| {
        admission_live(deadline, cancelled)
            .err()
            .unwrap_or_else(|| artifact_read_failure(&error))
    })?;
    admission_live(deadline, cancelled)?;
    Ok(measured)
}

fn measure_grants(
    selection: &[ScanArtifactAdmission],
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<Vec<ApprovedScanGrant>, ScanAdmissionFailure> {
    let mut grants = Vec::with_capacity(selection.len());
    for selected in selection {
        let digest = measure_selected(&selected.artifact.path, deadline, cancelled)?;
        grants.push(
            ApprovedScanGrant::new(
                selected.artifact.format,
                selected.artifact.path.clone(),
                digest,
                selected.runner.path.clone(),
                selected.runner.sha256.clone(),
            )
            .map_err(|_| ScanAdmissionFailure::InvalidGrant)?,
        );
    }
    Ok(grants)
}

fn wait_for_scan_plans(
    receiver: &Receiver<(u64, Vec<PreparedScan>)>,
    deadline: Instant,
    cancelled: &AtomicBool,
    runtime_cancelled: &impl Fn() -> bool,
) -> Result<(u64, Vec<PreparedScan>), ScanAdmissionFailure> {
    loop {
        admission_live(deadline, cancelled)?;
        if runtime_cancelled() {
            return Err(ScanAdmissionFailure::Cancelled);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(remaining.min(ADMISSION_TICK)) {
            Ok(plans) => return Ok(plans),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(ScanAdmissionFailure::Cancelled);
            }
        }
    }
}

fn wait_for_owner_decision(
    receiver: &Receiver<CatalogWorkDecision>,
    deadline: Instant,
    cancelled: impl Fn() -> bool,
) -> CatalogWorkDecision {
    loop {
        match receiver.try_recv() {
            Ok(decision) => return decision,
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return CatalogWorkDecision::Cancelled,
        }
        if cancelled() {
            return CatalogWorkDecision::Cancelled;
        }
        if Instant::now() >= deadline {
            return CatalogWorkDecision::TimedOut;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(remaining.min(ADMISSION_TICK)) {
            Ok(decision) => return decision,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return CatalogWorkDecision::Cancelled,
        }
    }
}

fn owner_decision_result(
    decision: CatalogWorkDecision,
    success: Value,
) -> Result<Value, ErrorBody> {
    match decision {
        CatalogWorkDecision::Applied => Ok(success),
        CatalogWorkDecision::Rejected(reason) => Err(ErrorBody::new(codes::SERVICE_ERROR, reason)),
        CatalogWorkDecision::Cancelled => {
            Err(ErrorBody::new(codes::CANCELLED, "catalog work cancelled"))
        }
        CatalogWorkDecision::TimedOut => Err(ErrorBody::new(
            codes::SERVICE_ERROR,
            "catalog work timed out before the UI owner decision",
        )),
    }
}

fn run_scan_job(
    ctx: &ruviform_ui::JobContext,
    selection: &[ScanArtifactAdmission],
    io: &ScanJobIo,
    cancelled: &Arc<AtomicBool>,
    deadline: Instant,
) -> Result<Value, ErrorBody> {
    let runtime = ctx.cancel_token();
    if runtime.is_cancelled() {
        cancelled.store(true, Ordering::Release);
    }
    let relay_runtime = runtime.clone();
    let relay_cancelled = Arc::clone(cancelled);
    let relay = CancelRelay::start(
        "synvelis-plugin-scan-cancel",
        move || relay_runtime.is_cancelled(),
        move || relay_cancelled.store(true, Ordering::Release),
    )
    .map_err(|_| ErrorBody::new(codes::WORKER_FAILED, "scan cancellation relay unavailable"))?;

    let measured = measure_grants(selection, deadline, cancelled);
    let failure = measured.as_ref().err().copied();
    let packet_runtime = runtime.clone();
    if io
        .admission_send
        .send(RuntimePacket::new(measured, move || {
            packet_runtime.is_cancelled()
        }))
        .is_err()
    {
        return Err(ErrorBody::new(
            codes::CANCELLED,
            "scan admission owner no longer present",
        ));
    }
    if let Some(failure) = failure {
        return Err(admission_error_body(failure));
    }

    let runtime_probe = || runtime.is_cancelled();
    let (generation, plans) =
        match wait_for_scan_plans(&io.plans_receive, deadline, cancelled, &runtime_probe) {
            Ok(plans) => plans,
            Err(failure) => return Err(admission_error_body(failure)),
        };

    let total = plans.len() as u64;
    let mut completed = 0usize;
    for plan in plans {
        let completion = plan.run(cancelled);
        let packet_runtime = runtime.clone();
        if io
            .completion_send
            .send(RuntimePacket::new(completion, move || {
                packet_runtime.is_cancelled()
            }))
            .is_err()
        {
            return Err(ErrorBody::new(
                codes::CANCELLED,
                "scan result owner no longer present",
            ));
        }
        completed += 1;
        ctx.progress(completed as u64, total);
    }
    ctx.progress_detail(completed as u64, total, "awaiting catalog capture");
    drop(relay);
    let decision = wait_for_owner_decision(&io.decision_receive, deadline, || {
        cancelled.load(Ordering::Acquire) || runtime.is_cancelled()
    });
    owner_decision_result(
        decision,
        json!({
            "generation": generation,
            "artifacts_completed": completed,
        }),
    )
}

fn run_confirmation_job(
    ctx: &ruviform_ui::JobContext,
    prepared: super::scanner::confirmation::PreparedCatalogConfirmation,
    send: &mpsc::SyncSender<RuntimePacket<CatalogConfirmationReceipt>>,
    decision_receive: &Receiver<CatalogWorkDecision>,
    cancellation: &ConfirmationCancellation,
    generation: u64,
    deadline: Instant,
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
    drop(relay);
    let packet_runtime = runtime.clone();
    if send
        .send(RuntimePacket::new(receipt, move || {
            packet_runtime.is_cancelled()
        }))
        .is_err()
    {
        return Err(ErrorBody::new(
            codes::CANCELLED,
            "confirmation result owner no longer present",
        ));
    }
    ctx.progress_detail(1, 1, "awaiting catalog commit");
    let decision = wait_for_owner_decision(decision_receive, deadline, || {
        cancelled || runtime.is_cancelled()
    });
    owner_decision_result(decision, json!({ "generation": generation }))
}

fn admission_error_body(error: ScanAdmissionFailure) -> ErrorBody {
    match error {
        ScanAdmissionFailure::Cancelled => ErrorBody::new(codes::CANCELLED, "scan cancelled"),
        ScanAdmissionFailure::TimedOut => {
            ErrorBody::new(codes::SERVICE_ERROR, "plugin scan admission timed out")
        }
        ScanAdmissionFailure::Artifact(reason) => ErrorBody::new(
            codes::INVALID_PARAMS,
            format!("selected module is not readable: {}", rejection_tag(reason)),
        ),
        ScanAdmissionFailure::InvalidGrant => {
            ErrorBody::new(codes::SERVICE_ERROR, "invalid plugin scan grant")
        }
    }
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

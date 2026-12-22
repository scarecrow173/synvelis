//! Trusted Rust job adapter for scan-only catalog work. No product or IPC
//! route is registered here; callers explicitly own their approval and worker.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ruviform_ui::ipc::{ErrorBody, codes};
use ruviform_ui::{JobContext, JobSpec};
use serde_json::{Value, json};

use super::{ApprovedScanGrant, PreparedScan, ScanCompletion, ScanWorkError};
use crate::plugin_catalog::{PluginCatalog, ScanStatus, ScanTicket};

const RELAY_TICK: Duration = Duration::from_millis(5);

/// Refusal before an explicitly authorized job is made available.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[non_exhaustive]
pub enum ScanJobStartError {
    /// The previous job has not released its single worker slot.
    InFlight,
    /// The catalog would not bind the exact approved grant and ticket.
    Preparation(ScanWorkError),
}

/// A retired job's metadata may not be used for catalog admission.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[non_exhaustive]
pub enum ScanJobEnd {
    /// Cancellation by the trusted owner or the runtime job token.
    Cancelled,
    /// The original catalog batch deadline has expired.
    TimedOut,
    /// The exact Pending ticket is no longer live.
    Stale,
    /// The one-shot sender went away without a terminal packet.
    WorkerLost,
}

/// Result of a nonblocking poll. Nothing here applies an observation.
#[derive(Debug)]
#[non_exhaustive]
pub enum ScanJobPoll {
    /// There is no outstanding worker.
    Idle,
    /// The worker is still running or releasing its owned child.
    Pending,
    /// One private completion, or a typed reason it was discarded.
    Terminal(Result<ScanCompletion, ScanJobEnd>),
}

/// Single bounded job slot for a trusted catalog owner.
///
/// One owner constructs grants from its existing explicit allowlist/approval
/// boundary; raw IPC values and an intent's origin are not approval. This
/// port holds neither the product catalog nor any live plugin host handle.
/// The product service owns a batch and a separate confirmation; both paths
/// share the worker cancellation relay and the live-only terminal receipt.
#[derive(Default)]
pub struct ScanJobs {
    active: Option<ActiveScan>,
}

struct ActiveScan {
    ticket: ScanTicket,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    terminal: Receiver<Packet>,
    retired: Option<ScanJobEnd>,
}

impl ActiveScan {
    fn retire(&mut self, reason: ScanJobEnd) {
        self.retired.get_or_insert(reason);
        self.cancelled.store(true, Ordering::Release);
    }

    fn observe_freshness(&mut self, catalog: &PluginCatalog, at: Instant) {
        if catalog.status(&self.ticket) != Some(&ScanStatus::Pending) {
            self.retire(ScanJobEnd::Stale);
        } else if at >= self.deadline {
            self.retire(ScanJobEnd::TimedOut);
        }
    }
}

impl Drop for ActiveScan {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

/// Terminal packet carrying a synchronous probe of the runtime cancellation
/// token. The owner evaluates the probe only when draining on the UI thread;
/// relay-thread timing cannot decide publication.
pub(in crate::plugin_catalog) struct RuntimePacket<T> {
    payload: T,
    runtime_cancelled: Box<dyn FnOnce() -> bool + Send>,
}

type Packet = RuntimePacket<ScanCompletion>;

impl<T> RuntimePacket<T> {
    pub(in crate::plugin_catalog) fn for_job(payload: T, ctx: &JobContext) -> Self {
        let runtime = ctx.cancel_token();
        Self {
            payload,
            runtime_cancelled: Box::new(move || runtime.is_cancelled()),
        }
    }

    /// Only a live job may expose data to admission, capture or commit.
    /// Sample at drain time, not at enqueue time.
    pub(in crate::plugin_catalog) fn into_live(self) -> Option<T> {
        if (self.runtime_cancelled)() {
            None
        } else {
            Some(self.payload)
        }
    }
}

impl ScanJobs {
    /// Reserve a one-shot runtime job for an already-authorized Pending ticket.
    ///
    /// Pure admission: this performs no file I/O and does not spawn a job.
    /// Explicitly hand the returned specification to the owner's job runtime.
    /// Its JSON terminal summary contains no descriptors, paths, or authority.
    ///
    /// # Errors
    ///
    /// Reports an occupied slot or failure to reserve the exact ticket.
    pub fn prepare(
        &mut self,
        catalog: &mut PluginCatalog,
        ticket: &ScanTicket,
        grant: ApprovedScanGrant,
    ) -> Result<JobSpec, ScanJobStartError> {
        self.prepare_using(catalog, ticket, grant, PreparedScan::run)
    }

    fn prepare_using(
        &mut self,
        catalog: &mut PluginCatalog,
        ticket: &ScanTicket,
        grant: ApprovedScanGrant,
        run: impl FnOnce(PreparedScan, &AtomicBool) -> ScanCompletion + Send + 'static,
    ) -> Result<JobSpec, ScanJobStartError> {
        if self.active.is_some() {
            return Err(ScanJobStartError::InFlight);
        }
        let plan = catalog
            .prepare_isolated_scan(ticket, grant)
            .map_err(ScanJobStartError::Preparation)?;
        let (send, receive) = sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.active = Some(ActiveScan {
            ticket: plan.ticket.clone(),
            deadline: plan.deadline,
            cancelled: Arc::clone(&cancelled),
            terminal: receive,
            retired: None,
        });
        Ok(JobSpec::new("explicit-plugin-catalog-scan", move |ctx| {
            run_runtime_job(ctx, plan, run, &send, &cancelled)
        }))
    }

    /// Cancel only the active generation. The slot remains occupied until
    /// the worker has returned or the one-shot channel has disconnected.
    /// The owner may separately update the catalog's candidate status.
    pub fn cancel(&mut self, generation: u64) -> bool {
        let Some(active) = self
            .active
            .as_mut()
            .filter(|active| active.ticket.generation() == generation && active.retired.is_none())
        else {
            return false;
        };
        active.retire(ScanJobEnd::Cancelled);
        true
    }

    /// Reconcile at most one terminal result without blocking or publishing.
    ///
    /// The caller must still validate freshness and separately confirm any
    /// resulting candidate before replacing the last-good catalog.
    pub fn poll(&mut self, catalog: &PluginCatalog) -> ScanJobPoll {
        self.poll_with(catalog, Instant::now)
    }

    fn poll_with(&mut self, catalog: &PluginCatalog, now: impl Fn() -> Instant) -> ScanJobPoll {
        let Some(active) = &mut self.active else {
            return ScanJobPoll::Idle;
        };
        active.observe_freshness(catalog, now());
        let packet = match active.terminal.try_recv() {
            Ok(packet) => Some(packet),
            Err(TryRecvError::Empty) => return ScanJobPoll::Pending,
            Err(TryRecvError::Disconnected) => None,
        };
        active.observe_freshness(catalog, now());
        let result = match (active.retired, packet) {
            (Some(reason), _) => Err(reason),
            (None, None) => Err(ScanJobEnd::WorkerLost),
            (None, Some(packet)) => match packet.into_live() {
                None => Err(ScanJobEnd::Cancelled),
                Some(completion) if completion.ticket() != &active.ticket => Err(ScanJobEnd::Stale),
                Some(completion) => Ok(completion),
            },
        };
        self.active = None;
        ScanJobPoll::Terminal(result)
    }
}

fn run_runtime_job(
    ctx: &JobContext,
    plan: PreparedScan,
    run: impl FnOnce(PreparedScan, &AtomicBool) -> ScanCompletion,
    terminal: &SyncSender<Packet>,
    cancelled: &Arc<AtomicBool>,
) -> Result<Value, ErrorBody> {
    let runtime = ctx.cancel_token();
    let probe = runtime.clone();
    let relay = scan_cancellation_relay(cancelled, move || probe.is_cancelled())?;
    let generation = plan.ticket.generation();
    let completion = run(plan, cancelled);
    drop(relay);
    let stopped = cancelled.load(Ordering::Acquire) || runtime.is_cancelled();
    terminal
        .try_send(RuntimePacket::for_job(completion, ctx))
        .map_err(|_| ErrorBody::new(codes::CANCELLED, "scan result owner no longer present"))?;
    if stopped {
        Err(ErrorBody::new(codes::CANCELLED, "scan cancelled"))
    } else {
        // This receipt means a typed packet is waiting, not scan success
        // or publication. An RF typed failure is in the private packet.
        Ok(json!({ "generation": generation, "terminal_ready": true }))
    }
}

/// Shared worker cancellation policy for the single-ticket Rust adapter
/// and product scan batches. Publication is checked again by the owner
/// from the runtime probe on each terminal packet.
pub(in crate::plugin_catalog) fn scan_cancellation_relay(
    cancelled: &Arc<AtomicBool>,
    runtime_cancelled: impl Fn() -> bool + Clone + Send + 'static,
) -> Result<Option<CancelRelay>, ErrorBody> {
    if runtime_cancelled() {
        cancelled.store(true, Ordering::Release);
    }
    if cancelled.load(Ordering::Acquire) {
        return Ok(None);
    }
    let relay_probe = runtime_cancelled.clone();
    let relay_cancelled = Arc::clone(cancelled);
    let relay = CancelRelay::start("synvelis-plugin-scan-cancel", relay_probe, move || {
        relay_cancelled.store(true, Ordering::Release);
    })
    .map_err(|_| ErrorBody::new(codes::WORKER_FAILED, "scan cancellation relay unavailable"))?;
    // Keep the worker's first cancellation observation synchronous also
    // when the runtime was cancelled during relay startup.
    if runtime_cancelled() {
        cancelled.store(true, Ordering::Release);
    }
    Ok(Some(relay))
}

pub(in crate::plugin_catalog) struct CancelRelay {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl CancelRelay {
    pub(in crate::plugin_catalog) fn start(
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

#[cfg(test)]
mod tests;

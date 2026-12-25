//! Library job ledger persistence/recovery (ALIB-05 residual,
//! synvelis#643).
//!
//! The app-owned [`synvelis_workspace::LibraryJobLedger`] is in-memory —
//! this module persists its wire projection (`jobs_snapshot`) as the
//! `library-jobs.json` bundle sidecar at `syn.project.save`/`new`, and
//! restores it at `syn.project.open` through the ledger's public API.
//! Workers cannot survive a process restart, so entries that were
//! in-flight land as *typed terminals* rather than fake in-flight
//! states: an import job whose durable manifest exists → `recoverable`
//! at the manifest's stage, a recorded user cancel → `cancelled`,
//! everything else → `failed` with reason `interrupted`. `done`
//! entries keep their recorded receipt verbatim.
//!
//! The one live reinsert is `commit-pending` (ALIB-05 residual,
//! synvelis#646): the durable manifest proves the commit is still
//! owed *and* carries the whole [`synvelis_library::ImportIntent`], so
//! the entry reinserts through
//! [`synvelis_workspace::LibraryJobLedger::restore_pending_commit`]
//! and the next `syn.library.*` reconcile replays it —
//! `CommittedLive`, or the typed terminal (`stale-revision` when the
//! live revision moved). A `commit-pending` entry whose manifest can
//! no longer prove the intent keeps the sv643 `recoverable` degrade.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use synvelis_library::{ImportIntent, ImportStage, read_import_recovery};
use synvelis_project::{ImportId, ProjectStore};
use synvelis_workspace::{
    LibraryJobBegin, LibraryJobKind, LibraryJobLedger, LibraryJobRestore, LibraryJobState,
    LibraryJobTerminal, LibraryJobWire,
};

use crate::app::{LibraryImportServices, SynvelisApp};
use crate::error::AppError;
use crate::host::ShellWindowHost;

/// The bundle sidecar file — flat under the bundle root, beside `HEAD`.
pub(crate) const LIBRARY_JOBS_SIDECAR: &str = "library-jobs.json";

/// Versioned format tag — a file written by a newer writer fails
/// loudly instead of silently degrading (the snapshot envelope's
/// `deny_unknown_fields` honesty, applied to the sidecar).
pub(crate) const LIBRARY_JOBS_FORMAT: &str = "synvelis-library-jobs/1";

/// The persisted payload — a `jobs_snapshot()` verbatim plus the
/// format tag and the owning project's tagged id (a foreign project's
/// sidecar is never restored).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LibraryJobsSidecar {
    pub(crate) format: String,
    pub(crate) project_id: String,
    pub(crate) jobs: Vec<LibraryJobWire>,
}

impl SynvelisApp {
    pub(crate) fn freeze_library_jobs(
        workspace: &synvelis_workspace::WorkspaceManager<ShellWindowHost>,
    ) -> LibraryJobsSidecar {
        LibraryJobsSidecar {
            format: LIBRARY_JOBS_FORMAT.to_string(),
            project_id: workspace.session().project().project_id.to_tagged(),
            jobs: workspace.library().jobs_snapshot(),
        }
    }

    /// Writes the ledger snapshot of `workspace` into `store` — called
    /// at every successful `syn.project.new`/`save` so the sidecar and
    /// HEAD describe the same point in time (project authority stays
    /// single-writer on the service thread).
    ///
    /// # Errors
    /// [`AppError::Store`] on serialization or publish failures.
    pub(crate) fn persist_library_jobs(
        workspace: &synvelis_workspace::WorkspaceManager<ShellWindowHost>,
        store: &mut dyn ProjectStore,
    ) -> Result<(), AppError> {
        let payload = Self::freeze_library_jobs(workspace);
        let bytes = serde_json::to_vec(&payload)
            .map_err(|e| AppError::store(format!("{LIBRARY_JOBS_SIDECAR}: {e}")))?;
        store
            .save_sidecar(LIBRARY_JOBS_SIDECAR, &bytes)
            .map_err(|e| AppError::store(e.to_string()))
    }

    /// Restores the persisted ledger onto the freshly-built workspace —
    /// `done` entries keep their receipts; every other state lands the
    /// typed restart terminal (see module docs). Reads the durable
    /// import manifests through the bound [`crate::app::LibraryImportServices`]
    /// so `recoverable`/`cancelled.resumable` answer the truth the
    /// store can prove, never an optimistic claim.
    ///
    /// # Errors
    /// [`AppError::Store`] on a corrupt or unknown-format sidecar — a
    /// foreign `project_id` degrades to "not restored" (never an
    /// error: a bundle dir may be reused).
    pub(crate) fn restore_library_jobs(
        workspace: &synvelis_workspace::WorkspaceManager<ShellWindowHost>,
        store: &dyn ProjectStore,
        services: Option<&LibraryImportServices>,
    ) -> Result<(), AppError> {
        let Some(bytes) = store
            .read_sidecar(LIBRARY_JOBS_SIDECAR)
            .map_err(|e| AppError::store(e.to_string()))?
        else {
            return Ok(());
        };
        let sidecar: LibraryJobsSidecar = serde_json::from_slice(&bytes)
            .map_err(|e| AppError::store(format!("{LIBRARY_JOBS_SIDECAR}: {e}")))?;
        if sidecar.format != LIBRARY_JOBS_FORMAT {
            return Err(AppError::store(format!(
                "{LIBRARY_JOBS_SIDECAR}: unsupported format {}",
                sidecar.format
            )));
        }
        let project = workspace.session().project();
        if sidecar.project_id != project.project_id.to_tagged() {
            tracing::warn!("library jobs sidecar names a different project — not restored");
            return Ok(());
        }
        // Resumability evidence: which imports left a strictly valid
        // durable recovery intent. `inspect_imports` deliberately keeps
        // unreadable manifests as rows so GC/reporting do not drop them;
        // row presence is therefore only an enumeration mechanism here.
        // Entries whose strict read fails degrade to `failed` rather
        // than claiming a resume the store cannot prove.
        let mut manifests: BTreeMap<u128, ImportStage> = BTreeMap::new();
        if let Some(services) = services {
            match synvelis_library::inspect_imports(&services.store, project) {
                Ok(rows) => {
                    for row in rows {
                        if let Ok(recovery) = read_import_recovery(&services.store, row.import_id) {
                            manifests.insert(row.import_id.raw(), recovery.manifest.stage);
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "inspect_imports failed during job restore");
                }
            }
        }
        // Replay intents for persisted `commit-pending` entries — the
        // durable manifest is the only place the intent survives (the
        // sidecar wire never carried it). Read before the ledger lock:
        // manifest I/O must not run under it (the ledger's lock
        // discipline is bookkeeping-only).
        let intents: BTreeMap<String, ImportIntent> = sidecar
            .jobs
            .iter()
            .filter(|w| w.pending_commit && w.state != LibraryJobState::Done)
            .filter_map(|w| pending_commit_intent(services, w).map(|i| (w.job_key.clone(), i)))
            .collect();
        let ledger = workspace.library().jobs();
        let Ok(mut ledger) = ledger.lock() else {
            return Ok(());
        };
        for wire in &sidecar.jobs {
            restore_job_entry(&mut ledger, wire, &manifests, intents.get(&wire.job_key));
        }
        Ok(())
    }
}

/// Reconstructs the replay intent for one persisted `commit-pending`
/// entry through the library's strict recovery read — the app does not
/// duplicate manifest filename/format validation. `None` (no services
/// bound, unparseable `import_id`, missing/unreadable/foreign-id/
/// unknown-format/corrupt manifest, or a manifest that never reached
/// `Published`) leaves the entry on the terminal restore path — only
/// import-lane entries can owe a commit.
fn pending_commit_intent(
    services: Option<&LibraryImportServices>,
    wire: &LibraryJobWire,
) -> Option<ImportIntent> {
    if !matches!(
        wire.kind,
        LibraryJobKind::ImportSubmit | LibraryJobKind::ImportRetry
    ) {
        return None;
    }
    let services = services?;
    let id = ImportId::from_tagged(wire.import_id.as_deref()?).ok()?;
    let recovery = read_import_recovery(&services.store, id).ok()?;
    if recovery.manifest.stage < ImportStage::Published {
        return None;
    }
    Some(recovery.intent())
}

/// Rebuilds one wire entry through the public ledger API — `begin`
/// mints a fresh token/epoch (both are process-local), `report` and
/// `request_cancel` replay the recorded flags, `finish` lands the
/// receipt. `runtime_job` and the cancel token itself cannot be
/// re-injected — `done` terminals record the receipt verbatim.
///
/// The exception is `commit-pending`: a `pending_commit` wire whose
/// durable manifest still proves the intent (`intent` = the
/// manifest-derived [`ImportIntent`]) reinserts *live* through
/// [`LibraryJobLedger::restore_pending_commit`] so the next reconcile
/// replays the owed commit — the state the live `park_commit` left
/// (`running`/`commit-pending`/`pending_commit`), never a fake
/// queued worker. A recorded cancel replays through `request_cancel`
/// — the flag marks it, and per `reconcile_jobs` semantics the owed
/// commit still lands, identical to a live parked commit.
fn restore_job_entry(
    ledger: &mut LibraryJobLedger,
    wire: &LibraryJobWire,
    manifests: &BTreeMap<u128, ImportStage>,
    intent: Option<&ImportIntent>,
) {
    let Some(view) = wire
        .view
        .strip_prefix('v')
        .and_then(|n| n.parse::<u64>().ok())
        .and_then(ruviform_ui::dock::ViewInstanceId::new)
    else {
        tracing::warn!(job_key = %wire.job_key, "skipping job with unrestorable view id");
        return;
    };
    if let Some(intent) = intent
        && intent.target.is_some()
    {
        // A published byte manifest cannot restore an in-memory decoder
        // receipt. Preserve the exact intent and let import.retry perform
        // the non-RT decode again against the freshly loaded owner.
        if let LibraryJobBegin::Spawn { .. } = ledger.begin(
            wire.job_key.clone(),
            wire.kind,
            view,
            wire.import_id.clone(),
            Some(intent.clone()),
        ) {
            if wire.cancel_requested {
                let _ = ledger.request_cancel(&wire.job_key);
            }
            let stage = manifests
                .get(&intent.import_id.raw())
                .copied()
                .map(recovery_stage_name)
                .map(str::to_string);
            let terminal = if wire.cancel_requested {
                LibraryJobTerminal::Cancelled {
                    resumable: stage.is_some(),
                    stage,
                }
            } else {
                LibraryJobTerminal::Recoverable {
                    reason: "decode-required".to_string(),
                    stage: stage.unwrap_or_else(|| "published".to_string()),
                    detail: "audio placement decoder receipt did not survive restart; retry import"
                        .to_string(),
                }
            };
            ledger.finish(&wire.job_key, terminal);
        }
        return;
    }
    if let Some(intent) = intent {
        match ledger.restore_pending_commit(
            wire.job_key.clone(),
            wire.kind,
            view,
            wire.import_id.clone(),
            intent.clone(),
            wire.progress.clone(),
        ) {
            LibraryJobRestore::Reinserted { .. } if wire.cancel_requested => {
                let _ = ledger.request_cancel(&wire.job_key);
            }
            _ => {}
        }
        return;
    }
    if let LibraryJobBegin::InFlight = ledger.begin(
        wire.job_key.clone(),
        wire.kind,
        view,
        wire.import_id.clone(),
        None,
    ) {
        return;
    }
    if let Some(progress) = &wire.progress {
        ledger.report(
            &wire.job_key,
            progress.done,
            progress.total,
            &progress.detail,
        );
    }
    if wire.cancel_requested {
        let _ = ledger.request_cancel(&wire.job_key);
    }
    let terminal = if wire.state == LibraryJobState::Done {
        wire.terminal
            .clone()
            .unwrap_or_else(|| LibraryJobTerminal::Failed {
                reason: "interrupted".to_string(),
                detail: format!(
                    "job {} recorded done without a terminal before restart",
                    wire.job_key
                ),
            })
    } else {
        recovery_terminal(wire, manifests)
    };
    ledger.finish(&wire.job_key, terminal);
}

/// The terminal an in-flight entry lands as — the worker did not
/// survive the restart, so the honest receipt is `cancelled` when a
/// user cancel was already recorded, `recoverable` while a durable
/// manifest exists for the import to converge through, `failed`
/// otherwise.
fn recovery_terminal(
    wire: &LibraryJobWire,
    manifests: &BTreeMap<u128, ImportStage>,
) -> LibraryJobTerminal {
    let detail = format!(
        "job {} was interrupted by a process restart before reaching a terminal",
        wire.job_key
    );
    // `pending_commit` in the sidecar is only a claim made at save
    // time. A strictly valid commit-pending manifest at `Published` or
    // later is reinserted before this terminal path. If a parked entry
    // reaches this path instead, even a strictly valid pre-`Published`
    // manifest contradicts the owed-commit claim and cannot be used as
    // resumability evidence.
    let manifest_stage = if wire.pending_commit {
        None
    } else {
        wire.import_id
            .as_deref()
            .and_then(|tagged| ImportId::from_tagged(tagged).ok())
            .and_then(|id| manifests.get(&id.raw()).copied())
    };
    if wire.cancel_requested {
        return LibraryJobTerminal::Cancelled {
            resumable: manifest_stage.is_some(),
            stage: manifest_stage.map(recovery_stage_name).map(str::to_string),
        };
    }
    match manifest_stage {
        Some(stage) => LibraryJobTerminal::Recoverable {
            reason: "interrupted".to_string(),
            stage: recovery_stage_name(stage).to_string(),
            detail,
        },
        None => LibraryJobTerminal::Failed {
            reason: "interrupted".to_string(),
            detail,
        },
    }
}

/// The `Recoverable.stage`/`Cancelled.stage` vocabulary — mirrors the
/// workspace's private `ux_stage` mapping verbatim; widening the public
/// workspace API only to reuse these four labels would leak presentation
/// wording for no recovery-semantics gain.
fn recovery_stage_name(stage: ImportStage) -> &'static str {
    match stage {
        ImportStage::Started => "fetching",
        ImportStage::Staged => "verifying",
        ImportStage::Verified => "materializing",
        ImportStage::Published | ImportStage::Committed => "commit-pending",
    }
}

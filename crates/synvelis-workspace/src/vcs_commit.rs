//! Production commit→render bridge (synvelis#953 — the VCS-W06
//! remaining lane of synvelis#760).
//!
//! [`run_commit_surface`] is the headless commit surface: it refreshes
//! the worktree project document from the durable store HEAD, stages
//! exactly that document through the real [`VcsWriteProvider`], runs
//! the provider commit, and projects the outcome into the typed
//! [`TriggerEvent::Commit`] vocabulary submitted to the same
//! [`JobScheduler`] the gateway's `synvelis.render.*` actions drive.
//!
//! Receipt separation is structural, matching the render contract:
//!
//! - `CommitOutcome::Committed` is the only lawful `OnCommit` pin —
//!   the job keys on the immutable commit locator plus the snapshot
//!   resolved from the committed bytes.
//! - Missing commit capability, provider failure, push failure and
//!   render-job failure stay on disjoint streams: typed
//!   `TriggerOutcome`/`ExternalReceipt` vs `JobReceipt`. A push
//!   failure never revokes the commit and never blocks its render
//!   attach; a render failure never rewrites the commit.
//! - No render backend is wired in this slice: jobs reach the
//!   fail-closed [`UnavailableExecutor`] and terminate `Failed` with
//!   `JobFailureReason::Unsupported`. The *pipeline* under test is
//!   production; the backend is honestly absent.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use synvelis_library::{GitVcsConfig, GitVcsProvider};
use synvelis_project::render_input::resolve_render_project;
use synvelis_project::vcs::write::{
    CommitIdentity, CommitIntent, CommitOutcome, StageApproval, StageHead, StageOutcome, StagePath,
    StagePathRole, StagePlanIntent, SyncOutcome, SyncRequest, VcsWriteProvider,
};
use synvelis_project::vcs::{
    ProjectPath, ProjectRelativePath, ProjectScope, VcsCancel, VcsError, VcsReadProvider,
    WorkspaceInfo,
};
use synvelis_project::{
    ContentDigest, CounterIdGenerator, DirectoryBundleStore, Project, ProjectController, ProjectId,
    ProjectStore, SnapshotCancel, SnapshotLocator, SnapshotResolver, head_revision,
};
use synvelis_render::artifact::store::InMemoryArtifactStore;
use synvelis_render::policy::{
    CommitEvent, CommitReceipt as RenderCommitReceipt, PolicyPatch, PolicyResolver, RenderPolicy,
    RenderSettingsRef, ScopeDemandResolver, TriggerEvent, TriggerOutcome,
};
use synvelis_render::recipe::{
    ClockDependency, DenormalMode, FrameInterval, PcmFormat, RenderBoundary, RenderPrecision,
    RendererProfile,
};
use synvelis_render::render_job::{
    EntrySurface, GatewayActionRef, JobPurpose, JobView, PinnedSnapshot, RenderDemand,
    RenderJobKey, RenderQualityInputs, RenderSettingsProbe, SchedulerPorts, TemporalQuality,
    UnavailableExecutor,
};

use crate::job_system::JobSystem;
use crate::render_ui::render_request_report;
use crate::session::ProjectSession;
use crate::viz_ui::project_length_seconds;

/// Job-key action identity for renders entering through the VCS
/// commit surface — distinct from `synvelis.render.request` so job
/// receipts show which surface produced the work.
pub const COMMIT_SURFACE_ACTION: &str = "synvelis.vcs.commit";

/// The tracked project document inside the bundle — same filename the
/// app refreshes (`VCS_PROJECT_FILE`).
const PROJECT_FILE: &str = "main.json";

/// Frame rate of the built-in default render profile; must match
/// [`DefaultRenderSettings`]. Also the media rate used to convert the
/// project's musical length into render frames.
const DEFAULT_RENDER_RATE_HZ: u32 = 48_000;

/// How long the surface waits for an accepted job to reach a terminal
/// state before reporting receipts as observed-so-far.
const JOB_WAIT: Duration = Duration::from_secs(10);

/// Shared slot the resolved committed project lands in — the policy
/// resolver reads it while the router evaluates the trigger report.
pub type ProjectSlot = Arc<Mutex<Option<Project>>>;

/// What the commit surface needs from its caller.
#[derive(Clone, Debug)]
pub struct CommitSurfaceRequest {
    /// Project bundle directory — must sit inside a git worktree.
    pub bundle: PathBuf,
    /// Exact commit message (UTF-8; the caller owns consent).
    pub message: String,
    /// Explicit author identity.
    pub author: CommitIdentity,
    /// Explicit committer identity.
    pub committer: CommitIdentity,
    /// Configured remote name to push after a successful commit;
    /// `None` performs no push.
    pub remote: Option<String>,
}

/// One submitted trigger report's routing outcome.
#[derive(Clone, Debug)]
pub struct TriggerObservation {
    /// Event kind submitted (`committed`, `push-failed`, …).
    pub event: &'static str,
    /// Router outcome, debug-formatted for the receipt stream.
    pub outcome: String,
    /// Accepted/coalesced job key, when the router produced one.
    pub job_key: Option<RenderJobKey>,
}

/// A render-scheduler follow-up step that failed after Git confirmed the commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CommitFollowupPhase {
    /// The scheduler did not acknowledge the commit event.
    OnCommitReport,
    /// The requested push failed and the scheduler could not record its failure.
    PushFailureReport,
    /// The accepted job's receipt stream could not be read.
    JobReceipts,
    /// The scheduler's external receipt stream could not be read.
    ExternalReceipts,
}

/// A downstream failure, not a Git commit failure or a fabricated job receipt.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CommitFollowupFailure {
    /// What failed after the commit.
    pub phase: CommitFollowupPhase,
    /// Sanitized detail derived from the typed scheduler/provider boundary.
    pub detail: String,
}

/// The surface's typed result — every field is an observation, never
/// a fabricated success.
#[derive(Clone, Debug, Default)]
pub struct CommitSurfaceOutcome {
    /// Provider commit outcome when a commit was attempted.
    pub commit_outcome: Option<CommitOutcome>,
    /// Published commit OID on `Committed`.
    pub commit_oid: Option<String>,
    /// Pre-commit failure detail (detection, store, stage, branch,
    /// snapshot) — sanitized provider/store text only.
    pub failure: Option<String>,
    /// Trigger reports submitted, in submission order.
    pub triggers: Vec<TriggerObservation>,
    /// Accepted job's terminal view, when one reached terminal.
    pub job: Option<JobView>,
    /// Job receipt stream for the accepted job (debug lines).
    pub job_receipts: Vec<String>,
    /// External receipt stream snapshot (debug lines).
    pub external_receipts: Vec<String>,
}

/// Separately reports the provider's outcome and downstream scheduler observations.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CommitSurfaceReport {
    /// The provider result and positively observed trigger/job receipts.
    pub outcome: CommitSurfaceOutcome,
    /// Failures reported after Git confirmed the commit; never synthetic receipts.
    pub followup_failures: Vec<CommitFollowupFailure>,
}

#[derive(Default)]
struct Followups {
    preserve_commit: bool,
    failures: Vec<CommitFollowupFailure>,
}

impl Followups {
    fn record(
        &mut self,
        outcome: &CommitSurfaceOutcome,
        phase: CommitFollowupPhase,
        error: CommitSurfaceError,
    ) -> Result<(), CommitSurfaceError> {
        if !self.preserve_commit
            || outcome.commit_outcome != Some(CommitOutcome::Committed)
            || outcome.commit_oid.is_none()
        {
            return Err(error);
        }
        self.failures.push(CommitFollowupFailure {
            phase,
            detail: error.to_string(),
        });
        Ok(())
    }
}

/// Bundle I/O, durable-store access, snapshot resolution, or scheduler
/// errors. The reporting surface keeps scheduler errors after a confirmed
/// commit separate.
#[derive(Debug)]
pub enum CommitSurfaceError {
    /// Filesystem or path access failed.
    Io(String),
    /// The durable project store could not be read.
    Store(String),
    /// The committed snapshot could not be resolved.
    Snapshot(String),
    /// The scheduler rejected a report or its worker is gone.
    Scheduler(String),
}

impl std::fmt::Display for CommitSurfaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(d) => write!(f, "io: {d}"),
            Self::Store(d) => write!(f, "store: {d}"),
            Self::Snapshot(d) => write!(f, "snapshot: {d}"),
            Self::Scheduler(d) => write!(f, "scheduler: {d}"),
        }
    }
}

impl std::error::Error for CommitSurfaceError {}

// ---------------------------------------------------------------------------
// production scheduler ports
// ---------------------------------------------------------------------------

/// Production [`PolicyResolver`]: the committed project's declared
/// `render_policy` document, deserialized as a [`PolicyPatch`]. No
/// declaration — or one that does not parse — defers to the built-in
/// default downstream; a policy is never fabricated. There is no
/// local override on this surface.
pub struct CommittedProjectPolicy {
    slot: ProjectSlot,
}

impl PolicyResolver for CommittedProjectPolicy {
    fn declared(&self, project_id: ProjectId) -> Option<PolicyPatch> {
        let project = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()?;
        if project.project_id != project_id {
            return None;
        }
        project
            .render_policy()
            .and_then(|value| serde_json::from_value::<PolicyPatch>(value.clone()).ok())
    }

    fn local_override(&self) -> Option<PolicyPatch> {
        None
    }
}

/// Production [`ScopeDemandResolver`]: a scoped purpose demands the
/// master output boundary over the project's full length at the
/// default profile rate. A project whose render input or master
/// boundary cannot be resolved yields no demands — the router records
/// `Inert` rather than inventing coverage.
pub struct ProjectScopeDemands;

impl ScopeDemandResolver for ProjectScopeDemands {
    fn demands(&self, project: &Project, purpose: &JobPurpose) -> Vec<RenderDemand> {
        if !matches!(purpose, JobPurpose::Scoped { .. }) {
            return Vec::new();
        }
        let Ok(resolved) = resolve_render_project(project, None) else {
            return Vec::new();
        };
        let Some(boundary) = RenderBoundary::master(&resolved.project) else {
            return Vec::new();
        };
        let frames = project_length_frames(&resolved.project);
        let Ok(interval) = FrameInterval::new(0, frames.max(1)) else {
            return Vec::new();
        };
        vec![RenderDemand { boundary, interval }]
    }
}

/// Project length in render frames at [`DEFAULT_RENDER_RATE_HZ`],
/// through the same tempo-map path the timeline surface uses.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // seconds clamped non-negative; frame counts stay far under u64::MAX
fn project_length_frames(project: &Project) -> u64 {
    let controller = ProjectController::new(project.clone(), Box::new(CounterIdGenerator::new(0)));
    let session = ProjectSession::new(controller);
    let seconds = project_length_seconds(&session, DEFAULT_RENDER_RATE_HZ);
    (seconds.max(0.0) * f64::from(DEFAULT_RENDER_RATE_HZ)).ceil() as u64
}

/// Production [`RenderSettingsProbe`] for the built-in default
/// quality profile — exactly the `RenderPolicy::default()`
/// `quality_profile` reference. Every other settings document is
/// unavailable: this slice ships no settings store, so resolution
/// fails closed rather than guessing quality inputs.
pub struct DefaultRenderSettings;

impl RenderSettingsProbe for DefaultRenderSettings {
    fn resolve(&self, reference: &RenderSettingsRef) -> Option<RenderQualityInputs> {
        if reference != &RenderPolicy::default().quality_profile {
            return None;
        }
        Some(RenderQualityInputs {
            sample_rate_hz: DEFAULT_RENDER_RATE_HZ,
            channels: 2,
            format: PcmFormat::F32,
            temporal: TemporalQuality {
                preroll_frames: 0,
                warmup_frames: 0,
                tail_frames: 0,
                lookahead_frames: 0,
                pdc_frames: 0,
                clock: ClockDependency::None,
                loop_region: None,
                seek_boundaries: Vec::new(),
            },
            renderer: RendererProfile {
                renderer_id: "synvelis-offline".to_owned(),
                renderer_version: "1".to_owned(),
                compatibility_profile: ContentDigest::sha256(b"synvelis-render/default-renderer"),
                precision: RenderPrecision::F32,
                backend: "offline-cpu".to_owned(),
                seed: 0,
                denormal_mode: DenormalMode::Preserve,
            },
        })
    }
}

/// Production [`SchedulerPorts`] for a project-bound commit surface.
/// The artifact store is in-memory and the executor is
/// [`UnavailableExecutor`] — no durable artifact backend or render
/// worker exists yet, so jobs terminate with typed receipts instead
/// of fabricated output. Plugin-state, external-asset, authorizer and
/// calibration probes stay absent; their absence fails closed
/// upstream.
#[must_use]
pub fn commit_scheduler_ports(slot: &ProjectSlot) -> SchedulerPorts {
    SchedulerPorts {
        store: Box::new(InMemoryArtifactStore::new()),
        executor: Box::new(UnavailableExecutor),
        settings: Box::new(DefaultRenderSettings),
        policies: Box::new(CommittedProjectPolicy { slot: slot.clone() }),
        demands: Box::new(ProjectScopeDemands),
        plugin_states: None,
        external_assets: None,
        authorizer: None,
        calibration: None,
    }
}

// ---------------------------------------------------------------------------
// commit surface
// ---------------------------------------------------------------------------

/// Runs one commit→render pass against `request`, submitting every
/// observed commit-side event through the production lowering and
/// collecting the resulting receipts.
///
/// # Errors
/// [`CommitSurfaceError`] on bundle/store/snapshot or scheduler failure.
/// This legacy entry point short-circuits on a scheduler error even
/// after the provider commits. Use [`run_commit_surface_report`] to
/// preserve the confirmed commit receipt in that case.
pub fn run_commit_surface(
    request: &CommitSurfaceRequest,
    jobs: &JobSystem,
    slot: &ProjectSlot,
) -> Result<CommitSurfaceOutcome, CommitSurfaceError> {
    run_commit_surface_inner(request, jobs, slot, Followups::default()).map(|report| report.outcome)
}

/// Runs the same commit surface while preserving a confirmed Git commit
/// and its OID when a subsequent scheduler operation fails. An explicit
/// push remains after the `OnCommit` attempt and requires a confirmed commit.
///
/// # Errors
/// [`CommitSurfaceError`] for bundle/store access, committed-snapshot
/// resolution or scheduler failure without a confirmed commit.
pub fn run_commit_surface_report(
    request: &CommitSurfaceRequest,
    jobs: &JobSystem,
    slot: &ProjectSlot,
) -> Result<CommitSurfaceReport, CommitSurfaceError> {
    run_commit_surface_inner(
        request,
        jobs,
        slot,
        Followups {
            preserve_commit: true,
            ..Followups::default()
        },
    )
}

#[allow(clippy::too_many_lines)] // model the commit→render ordering across both receipt surfaces
fn run_commit_surface_inner(
    request: &CommitSurfaceRequest,
    jobs: &JobSystem,
    slot: &ProjectSlot,
    mut followups: Followups,
) -> Result<CommitSurfaceReport, CommitSurfaceError> {
    let cancel = VcsCancel::new();
    let root = ProjectPath::new(request.bundle.to_string_lossy().into_owned())
        .map_err(|e| CommitSurfaceError::Io(format!("invalid project path: {e}")))?;

    // Capability gate first: no repository means typed Unsupported and
    // no mutation of any kind.
    let info = match GitVcsProvider::detect_workspace(&root) {
        Ok(info) => info,
        Err(VcsError::NotRepository { .. }) => {
            let observation = submit_event(
                jobs,
                CommitEvent::Unsupported {
                    reason: "no git repository contains the project bundle".to_owned(),
                },
                "unsupported",
            )?;
            return finish(
                jobs,
                CommitSurfaceOutcome {
                    triggers: vec![observation],
                    ..CommitSurfaceOutcome::default()
                },
                followups,
            );
        }
        Err(error) => {
            let observation = submit_event(jobs, provider_failed(&error), "provider-failed")?;
            return finish(
                jobs,
                CommitSurfaceOutcome {
                    triggers: vec![observation],
                    ..CommitSurfaceOutcome::default()
                },
                followups,
            );
        }
    };

    let provider = match GitVcsProvider::open(&GitVcsConfig::new(&request.bundle)) {
        Ok(provider) => provider,
        Err(error) => {
            let observation = submit_event(jobs, provider_failed(&error), "provider-failed")?;
            return finish(
                jobs,
                CommitSurfaceOutcome {
                    triggers: vec![observation],
                    ..CommitSurfaceOutcome::default()
                },
                followups,
            );
        }
    };

    // The durable store is authoritative: refresh the worktree project
    // document to the saved HEAD bytes before staging, mirroring the
    // app's derived-file contract.
    let store = DirectoryBundleStore::create(&request.bundle)
        .map_err(|e| CommitSurfaceError::Store(format!("cannot open project bundle: {e}")))?;
    let revision = head_revision(&store)
        .map_err(|e| CommitSurfaceError::Store(format!("cannot read project HEAD: {e}")))?
        .ok_or_else(|| {
            CommitSurfaceError::Store("project has no saved HEAD snapshot".to_owned())
        })?;
    let head_name = store
        .head()
        .map_err(|e| CommitSurfaceError::Store(format!("cannot read project HEAD: {e}")))?
        .ok_or_else(|| {
            CommitSurfaceError::Store("project has no saved HEAD snapshot".to_owned())
        })?;
    let head_bytes = store
        .read_snapshot(&head_name)
        .map_err(|e| CommitSurfaceError::Store(format!("cannot read HEAD snapshot: {e}")))?;
    write_project_file(&request.bundle, &head_bytes)?;

    let project_file = repo_project_file(&info.project_root);
    let status = provider
        .working_status(&ProjectScope::root(), &cancel)
        .map_err(|e| CommitSurfaceError::Io(format!("working status unavailable: {e}")))?;
    let head = match &status.head_commit {
        Some(oid) => StageHead::Commit(oid.clone()),
        None => StageHead::Unborn,
    };

    let stage = provider.apply_stage(
        &StagePlanIntent {
            scope: ProjectScope::new(info.project_root.clone())
                .map_err(|e| CommitSurfaceError::Io(format!("invalid project scope: {e}")))?,
            paths: vec![StagePath {
                path: ProjectRelativePath::new(project_file.clone()).map_err(|e| {
                    CommitSurfaceError::Io(format!("invalid project file path: {e}"))
                })?,
                role: StagePathRole::ProjectDocument,
            }],
            expected_index_generation: status.index_generation.clone(),
            expected_head: head.clone(),
            expected_project_revision: revision,
            approval: approval(),
        },
        revision,
        &cancel,
    );
    if stage.outcome != StageOutcome::Staged {
        let detail = format!(
            "stage {} violations={:?}",
            outcome_name(stage.outcome),
            stage.violations
        );
        let outcome = CommitSurfaceOutcome {
            failure: Some(detail.clone()),
            triggers: vec![submit_event(
                jobs,
                provider_failed_detail(&detail),
                "provider-failed",
            )?],
            ..CommitSurfaceOutcome::default()
        };
        return finish(jobs, outcome, followups);
    }

    let branch = match current_branch(&info) {
        Ok(branch) => branch,
        Err(detail) => {
            let outcome = CommitSurfaceOutcome {
                failure: Some(detail.clone()),
                triggers: vec![submit_event(
                    jobs,
                    CommitEvent::ProviderFailed { detail },
                    "provider-failed",
                )?],
                ..CommitSurfaceOutcome::default()
            };
            return finish(jobs, outcome, followups);
        }
    };

    let index_tree_oid = match provider.index_tree_oid(&cancel) {
        Ok(oid) => oid,
        Err(error) => {
            let detail = error.to_string();
            let outcome = CommitSurfaceOutcome {
                failure: Some(detail.clone()),
                triggers: vec![submit_event(
                    jobs,
                    CommitEvent::ProviderFailed { detail },
                    "provider-failed",
                )?],
                ..CommitSurfaceOutcome::default()
            };
            return finish(jobs, outcome, followups);
        }
    };
    let staged_generation = provider
        .resolve_staged_snapshot(&cancel)
        .map_err(|e| CommitSurfaceError::Snapshot(format!("staged snapshot unavailable: {e}")))?
        .index_generation;

    let receipt = provider.commit(
        &CommitIntent {
            repository_id: info.repository_id.clone(),
            branch: branch.clone(),
            index_tree_oid,
            expected_index_generation: staged_generation,
            parent: head.clone(),
            expected_head: head,
            author: request.author.clone(),
            committer: request.committer.clone(),
            message: request.message.clone(),
            approval: approval(),
        },
        &cancel,
    );

    let mut outcome = CommitSurfaceOutcome {
        commit_outcome: Some(receipt.outcome),
        commit_oid: receipt.commit_oid.clone(),
        ..CommitSurfaceOutcome::default()
    };

    match receipt.outcome {
        CommitOutcome::Committed => {}
        CommitOutcome::Unsupported => {
            outcome.triggers = vec![submit_event(
                jobs,
                CommitEvent::Unsupported {
                    reason: "provider reported no local commit capability".to_owned(),
                },
                "unsupported",
            )?];
            return finish(jobs, outcome, followups);
        }
        CommitOutcome::NothingToCommit => return finish(jobs, outcome, followups),
        other => {
            outcome.triggers = vec![submit_event(
                jobs,
                CommitEvent::ProviderFailed {
                    detail: format!("commit {}", outcome_name(other)),
                },
                "provider-failed",
            )?];
            return finish(jobs, outcome, followups);
        }
    }

    // Only `Committed` reaches here. Resolve the pinned snapshot from
    // the committed bytes — never from live state.
    let commit_oid = receipt
        .commit_oid
        .clone()
        .ok_or_else(|| CommitSurfaceError::Snapshot("commit receipt carried no OID".to_owned()))?;
    let snapshot = SnapshotResolver::new()
        .resolve_vcs(
            &provider,
            &SnapshotLocator::VcsCommitted {
                repository_id: info.repository_id.clone(),
                fixed_revision: commit_oid.clone(),
                project_path: project_file.clone(),
            },
            &SnapshotCancel::new(),
        )
        .map_err(|e| CommitSurfaceError::Snapshot(format!("committed snapshot unresolved: {e}")))?;
    let project = snapshot.projection.project().clone();
    *slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(project.clone());

    let render_receipt = RenderCommitReceipt {
        commit_locator: commit_oid.clone(),
        snapshot: PinnedSnapshot {
            identity: snapshot.identity.clone(),
            project,
        },
    };
    match submit_event(
        jobs,
        CommitEvent::Committed(Box::new(render_receipt)),
        "committed",
    ) {
        Ok(observation) => outcome.triggers.push(observation),
        Err(error) => followups.record(&outcome, CommitFollowupPhase::OnCommitReport, error)?,
    }

    if let Some(remote) = &request.remote
        && let Err(detail) = push_commit(&provider, remote, &branch, &commit_oid, &cancel)
    {
        match submit_event(
            jobs,
            CommitEvent::PushFailed {
                commit_locator: commit_oid,
                detail: detail.clone(),
            },
            "push-failed",
        ) {
            Ok(observation) => outcome.triggers.push(observation),
            Err(error) => followups.record(
                &outcome,
                CommitFollowupPhase::PushFailureReport,
                CommitSurfaceError::Scheduler(format!("{detail}; {error}")),
            )?,
        }
    }

    finish(jobs, outcome, followups)
}

// ---------------------------------------------------------------------------
// internals
// ---------------------------------------------------------------------------

/// Refreshes `<bundle>/main.json` to the durable store HEAD bytes —
/// the same derived-file contract the app maintains on bind/save.
fn write_project_file(bundle: &Path, bytes: &[u8]) -> Result<(), CommitSurfaceError> {
    let target = bundle.join(PROJECT_FILE);
    let tmp = bundle.join(format!("{PROJECT_FILE}.tmp"));
    fs::write(&tmp, bytes)
        .and_then(|()| fs::rename(&tmp, &target))
        .map_err(|e| CommitSurfaceError::Io(format!("cannot refresh {PROJECT_FILE}: {e}")))
}

/// Repository-relative project document path for stage/snapshot
/// locators (`""` project root → bare filename).
fn repo_project_file(project_root: &str) -> String {
    if project_root.is_empty() {
        PROJECT_FILE.to_owned()
    } else {
        format!("{project_root}/{PROJECT_FILE}")
    }
}

/// The checked-out branch ref, read from the worktree's git dir HEAD
/// — the same observation `git symbolic-ref HEAD` performs, without
/// a second provider capability.
fn current_branch(info: &WorkspaceInfo) -> Result<String, String> {
    let head = fs::read_to_string(Path::new(&info.git_dir).join("HEAD"))
        .map_err(|e| format!("cannot read HEAD: {e}"))?;
    let branch = head
        .trim()
        .strip_prefix("ref: ")
        .ok_or_else(|| "HEAD is detached; the commit surface requires a branch".to_owned())?;
    if branch.starts_with("refs/heads/") && branch.len() > "refs/heads/".len() {
        Ok(branch.to_owned())
    } else {
        Err(format!("HEAD does not name a local branch: {branch}"))
    }
}

/// One approval ticket per mutating step — the caller's consent is
/// the explicit command invocation itself.
fn approval() -> StageApproval {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    StageApproval {
        ticket: format!(
            "synvelis-cli-vcs-commit-{}-{}",
            nanos,
            NEXT.fetch_add(1, Ordering::Relaxed)
        ),
    }
}

fn provider_failed(error: &VcsError) -> CommitEvent {
    CommitEvent::ProviderFailed {
        detail: error.to_string(),
    }
}

fn provider_failed_detail(detail: &str) -> CommitEvent {
    CommitEvent::ProviderFailed {
        detail: detail.to_owned(),
    }
}

/// Safe diagnostic name for a commit/stage/sync outcome — typed
/// vocabulary only, never raw backend text.
fn outcome_name<T: std::fmt::Debug>(outcome: T) -> String {
    format!("{outcome:?}")
}

/// preview → approve → push; `Ok` only on `Pushed`/`UpToDate`, any
/// other typed outcome becomes the push-failure detail.
fn push_commit(
    provider: &GitVcsProvider,
    remote: &str,
    branch: &str,
    commit_oid: &str,
    cancel: &VcsCancel,
) -> Result<(), String> {
    let request = SyncRequest {
        remote: remote.to_owned(),
        branch: branch.to_owned(),
        local_oid: commit_oid.to_owned(),
    };
    let preview = provider
        .preview_sync(&request, cancel)
        .map_err(|outcome| format!("preview {}", outcome_name(outcome)))?;
    let intent = preview
        .approve(&approval())
        .map_err(|outcome| format!("approve {}", outcome_name(outcome)))?;
    let receipt = provider.push_sync(intent, cancel);
    match receipt.outcome {
        SyncOutcome::Pushed | SyncOutcome::UpToDate => Ok(()),
        other => Err(format!("push {}", outcome_name(other))),
    }
}

/// Lowers one commit-side event through the canonical
/// [`render_request_report`] and submits it to the scheduler.
fn submit_event(
    jobs: &JobSystem,
    event: CommitEvent,
    event_name: &'static str,
) -> Result<TriggerObservation, CommitSurfaceError> {
    let report = render_request_report(
        TriggerEvent::Commit(event),
        EntrySurface::HeadlessCli,
        GatewayActionRef(COMMIT_SURFACE_ACTION.to_owned()),
        None,
    )
    .map_err(|e| CommitSurfaceError::Scheduler(format!("report rejected: {e:?}")))?;
    let outcome = jobs
        .scheduler()
        .handle_report(report)
        .map_err(|e| CommitSurfaceError::Scheduler(format!("report not accepted: {e:?}")))?;
    let job_key = match &outcome {
        TriggerOutcome::Job { key, .. } => Some(key.clone()),
        _ => None,
    };
    Ok(TriggerObservation {
        event: event_name,
        outcome: format!("{outcome:?}"),
        job_key,
    })
}

/// Waits for the accepted job's terminal state, then snapshots both
/// receipt streams into the outcome.
fn finish(
    jobs: &JobSystem,
    mut outcome: CommitSurfaceOutcome,
    mut followups: Followups,
) -> Result<CommitSurfaceReport, CommitSurfaceError> {
    if let Some(key) = outcome.triggers.iter().find_map(|t| t.job_key.clone())
        && let Some(view) = jobs.scheduler().wait_terminal(&key, JOB_WAIT)
    {
        outcome.job = Some(view);
        match jobs.scheduler().job_receipts(&key) {
            Ok(receipts) => {
                outcome.job_receipts = receipts.iter().map(|r| format!("{r:?}")).collect();
            }
            Err(error) => followups.record(
                &outcome,
                CommitFollowupPhase::JobReceipts,
                CommitSurfaceError::Scheduler(format!("receipts unavailable: {error:?}")),
            )?,
        }
    }
    match jobs.scheduler().external_receipts() {
        Ok(receipts) => {
            outcome.external_receipts = receipts.iter().map(|r| format!("{r:?}")).collect();
        }
        Err(error) => followups.record(
            &outcome,
            CommitFollowupPhase::ExternalReceipts,
            CommitSurfaceError::Scheduler(format!("receipts unavailable: {error:?}")),
        )?,
    }
    Ok(CommitSurfaceReport {
        outcome,
        followup_failures: followups.failures,
    })
}

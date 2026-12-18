//! Command implementations — each produces a [`CliEnvelope`] plus the
//! deterministic exit code, or a [`CliError`].
//!
//! Every gateway-touching command flows through
//! [`crate::host::Booted::handle`] → `HeadlessSessionHost::handle_claim`
//! → `Gateway::handle`; the CLI never calls `Gateway` directly and
//! never mints a caller itself.

use std::fmt::Write as _;
use std::io::IsTerminal as _;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use synvelis_gateway::capability::{CapabilityDescriptor, CapabilityVersion, OperationDomain};
use synvelis_gateway::outcome::GatewayOutcome;
use synvelis_project::{
    CounterIdGenerator, DirectoryBundleStore, ProjectController, ProjectId, head_revision,
};

use crate::analyze;
use crate::args::{Args, Command, OperationFlags};
use crate::envelope::{CliEnvelope, EnvelopeStatus};
use crate::error::CliError;
use crate::exitcode;
use crate::host::{self, Booted};
use crate::script;

/// What a command produced: the envelope (machine modes), the exit
/// code, and optional human-readable stdout text.
pub struct CommandResult {
    /// The versioned envelope — always populated for machine output.
    pub envelope: CliEnvelope,
    /// Deterministic exit code.
    pub exit_code: u8,
    /// Human-readable stdout rendering (`--format human`).
    pub human: Option<String>,
}

static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn next_request_id() -> String {
    let n = REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_default(|d| d.as_nanos());
    format!("cli-{nanos:x}-{n}")
}

/// Runs `args.command` to completion.
///
/// # Errors
/// [`CliError`] — CLI-side rejection (usage, file classification,
/// project boot). Gateway failures are *not* errors here — they are
/// reported inside the returned envelope with their mapped exit code.
pub fn run(args: &Args) -> Result<CommandResult, CliError> {
    // `--session <id>` resolves through the OS credential vault into
    // the interactive claim's credential *before* dispatch — the
    // secret stays in-process and never touches argv/env/logs
    // (synvelis#515). Session provisioning verbs manage the store
    // directly and skip claim resolution.
    let resolved;
    let args = if args.session.is_some()
        && !matches!(
            args.command,
            Command::SessionIssue { .. } | Command::SessionList | Command::SessionRevoke { .. }
        ) {
        let credential = crate::session::resolve_credential(
            args.session_store.as_deref(),
            args.session.as_deref().unwrap_or_default(),
        )?;
        resolved = Args {
            session_credential: Some(credential),
            session: None,
            ..args.clone()
        };
        &resolved
    } else {
        args
    };
    match &args.command {
        Command::Help | Command::Version => Err(CliError::Internal(
            "help/version handled before dispatch".to_owned(),
        )),
        Command::ActionList => action_list(args),
        Command::ActionDescribe { capability } => action_describe(args, capability),
        Command::ActionPrepare { operation, flags } => action_prepare(args, operation, flags),
        Command::ActionInvoke { capability, flags } => action_invoke(args, capability, flags),
        Command::ActionRun { file } => run_file(args, file, None, None),
        Command::WorkflowRun {
            file,
            inputs,
            inputs_file,
        } => run_file(args, file, inputs.as_ref(), inputs_file.as_deref()),
        Command::ScriptAnalyze { file, cursor } => analyze::analyze_command(args, file, *cursor),
        Command::SessionIssue { ttl_ms, user } => session_issue(args, *ttl_ms, user.as_deref()),
        Command::SessionList => session_list(args),
        Command::SessionRevoke { session } => session_revoke(args, session),
        Command::ProjectInfo => project_info(args),
        Command::PreviewNativeSmf {
            selection,
            origin,
            sample_rate,
        } => {
            let input = std::io::stdin();
            if input.is_terminal() {
                return Err(CliError::Usage(
                    "redirect or pipe a binary SMF into stdin".into(),
                ));
            }
            let probe = load_saved_project(args)?;
            crate::native_smf::preview(&probe, *selection, *origin, *sample_rate, input.lock())
        }
        Command::PreviewSmfNote {
            source,
            onset,
            candidate,
        } => preview_smf_note(args, *source, *onset, *candidate),
        Command::Render { output } => render(args, output),
        Command::VcsCommit {
            message,
            author_name,
            author_email,
            committer_name,
            committer_email,
            remote,
        } => vcs_commit(
            args,
            message,
            author_name,
            author_email,
            committer_name.as_deref(),
            committer_email.as_deref(),
            remote.as_deref(),
        ),
    }
}

// ── discovery ────────────────────────────────────────────────────

fn action_list(args: &Args) -> Result<CommandResult, CliError> {
    reject_dry_run(args, "action list")?;
    let booted = host::boot_discovery(args.session_store.as_deref())?;
    let capabilities: Vec<Value> = booted
        .descriptors
        .iter()
        .map(|d| serde_json::to_value(d).unwrap_or(Value::Null))
        .collect();
    let mut envelope = CliEnvelope::bare(EnvelopeStatus::Completed);
    envelope.result = Some(json!({ "capabilities": capabilities }));
    let mut human = String::new();
    for d in &booted.descriptors {
        let _ = writeln!(
            human,
            "{}@{}  {}  {}  {}",
            d.id.as_str(),
            d.version,
            domain_name(d.domain),
            availability_name(&d.availability),
            execution_name(d.execution),
        );
    }
    Ok(result(envelope, 0, Some(human)))
}

fn action_describe(args: &Args, text: &str) -> Result<CommandResult, CliError> {
    reject_dry_run(args, "action describe")?;
    let (id, version) = parse_cap_ref(text)?;
    let booted = host::boot_discovery(args.session_store.as_deref())?;
    let matches: Vec<&synvelis_gateway::capability::CapabilityDescriptor> = booted
        .descriptors
        .iter()
        .filter(|d| d.id.as_str() == id)
        .filter(|d| version.is_none_or(|v| d.version == v))
        .collect();
    if matches.is_empty() {
        return Err(CliError::Unsupported(format!(
            "unknown capability '{text}' — run `action list` for the registered set"
        )));
    }
    let descriptors: Vec<Value> = matches
        .iter()
        .map(|d| serde_json::to_value(*d).unwrap_or(Value::Null))
        .collect();
    let mut envelope = CliEnvelope::bare(EnvelopeStatus::Completed);
    envelope.result = Some(json!({
        "capability": text,
        "matches": descriptors,
    }));
    let mut human = String::new();
    for d in &matches {
        human.push_str(&serde_json::to_string_pretty(d).unwrap_or_default());
        human.push('\n');
    }
    Ok(result(envelope, 0, Some(human)))
}

// ── gateway operations ───────────────────────────────────────────

fn action_prepare(
    args: &Args,
    operation: &str,
    flags: &OperationFlags,
) -> Result<CommandResult, CliError> {
    let (id, op_version) = parse_cap_ref(operation)?;
    let op_version = op_version.ok_or_else(|| {
        CliError::Usage(format!("--operation '{operation}' requires @major.minor"))
    })?;
    let booted = boot_for_operation(args)?;
    let prepare = find_descriptor(&booted, "synvelis.operation.prepare")?;
    let inner = operation_json(&id, op_version, flags)?;
    // `synvelis.operation.prepare` is TargetContract::None — the
    // target belongs inside `operation`, never at the wire top level.
    let request = build_request(
        &booted,
        prepare,
        &json!({ "operation": inner }),
        flags,
        None,
    )?;
    Ok(invoke_and_report(args, &booted, &request))
}

fn action_invoke(
    args: &Args,
    capability: &str,
    flags: &OperationFlags,
) -> Result<CommandResult, CliError> {
    let (id, version) = parse_cap_ref(capability)?;
    let version = version.ok_or_else(|| {
        CliError::Usage(format!("--capability '{capability}' requires @major.minor"))
    })?;
    let booted = boot_for_operation(args)?;
    let descriptor = find_versioned(&booted, &id, version)?;

    // --dry-run on a ProjectMutation lowers to the non-destructive
    // prepare path; query/proposal domains are already side-effect
    // free; async/runtime control has no preview → fail closed.
    if args.dry_run && descriptor.domain == OperationDomain::ProjectMutation {
        let prepare = find_descriptor(&booted, "synvelis.operation.prepare")?;
        let inner = operation_json(&id, version, flags)?;
        let request = build_request(
            &booted,
            prepare,
            &json!({ "operation": inner }),
            flags,
            None,
        )?;
        return Ok(invoke_and_report(args, &booted, &request));
    }
    if args.dry_run
        && matches!(
            descriptor.domain,
            OperationDomain::RuntimeControl | OperationDomain::AsyncOperation
        )
    {
        return Err(CliError::Unsupported(format!(
            "--dry-run cannot preview '{}' operations (domain {})",
            id,
            domain_name(descriptor.domain)
        )));
    }

    let request = build_request(
        &booted,
        descriptor,
        &resolve_args(flags)?,
        flags,
        flags.target.as_ref(),
    )?;
    Ok(invoke_and_report(args, &booted, &request))
}

// ── file commands ────────────────────────────────────────────────

fn run_file(
    args: &Args,
    file: &std::path::Path,
    inputs: Option<&Value>,
    inputs_file: Option<&std::path::Path>,
) -> Result<CommandResult, CliError> {
    script::run_file_command(args, file, inputs, inputs_file)
}

// ── session provisioning (synvelis#515) ─────────────────────────
//
// Operator verbs over the durable `FileCliSessionStore` + OS
// credential vault. Output carries record metadata only — the usable
// secret is returned to the vault exactly once at issue and is never
// printed, logged, or serialized.

fn session_issue(
    args: &Args,
    ttl_ms: Option<u64>,
    user: Option<&str>,
) -> Result<CommandResult, CliError> {
    reject_dry_run(args, "session issue")?;
    let issued = crate::session::issue(args.session_store.as_deref(), ttl_ms, user)?;
    let record = &issued.record;
    let mut envelope = CliEnvelope::bare(EnvelopeStatus::Completed);
    envelope.result = Some(json!({
        "session": record.session,
        "principal": serde_json::to_value(&record.principal).unwrap_or(Value::Null),
        "issued_at": record.issued_at.raw(),
        "expires_at": record.expires_at.map(synvelis_gateway::PolicyInstant::raw),
        "credential_store": if crate::session::vault_supported() {
            "os"
        } else {
            "unsupported"
        },
    }));
    let human = format!(
        "session: {}
principal: {}
issued_at: {}
expires_at: {}
\nUse with: synvelis-cli --session {} <command>
",
        record.session,
        serde_json::to_string(&record.principal).unwrap_or_else(|_| "?".to_owned()),
        record.issued_at.raw(),
        record
            .expires_at
            .map_or_else(|| "never".to_owned(), |e| e.raw().to_string()),
        record.session,
    );
    Ok(result(envelope, 0, Some(human)))
}

fn session_list(args: &Args) -> Result<CommandResult, CliError> {
    reject_dry_run(args, "session list")?;
    let records = crate::session::list(args.session_store.as_deref())?;
    let clock = synvelis_gateway::SystemClock;
    let now = synvelis_gateway::PolicyClock::now(&clock);
    let sessions: Vec<Value> = records
        .iter()
        .map(|r| {
            json!({
                "session": r.session,
                "principal": serde_json::to_value(&r.principal).unwrap_or(Value::Null),
                "issued_at": r.issued_at.raw(),
                "expires_at": r.expires_at.map(synvelis_gateway::PolicyInstant::raw),
                "revoked": r.revoked,
                "live": r.live(now),
            })
        })
        .collect();
    let mut envelope = CliEnvelope::bare(EnvelopeStatus::Completed);
    envelope.result = Some(json!({ "sessions": sessions }));
    let mut human = String::new();
    for r in &records {
        let _ = writeln!(
            human,
            "{}  {}  issued={} expires={} revoked={}",
            r.session,
            serde_json::to_string(&r.principal).unwrap_or_else(|_| "?".to_owned()),
            r.issued_at.raw(),
            r.expires_at
                .map_or_else(|| "never".to_owned(), |e| e.raw().to_string()),
            r.revoked,
        );
    }
    Ok(result(envelope, 0, Some(human)))
}

fn session_revoke(args: &Args, session_id: &str) -> Result<CommandResult, CliError> {
    reject_dry_run(args, "session revoke")?;
    let revoked = crate::session::revoke(args.session_store.as_deref(), session_id)?;
    if !revoked {
        return Err(CliError::InvalidInput(format!(
            "unknown session '{session_id}'"
        )));
    }
    let mut envelope = CliEnvelope::bare(EnvelopeStatus::Completed);
    envelope.result = Some(json!({ "session": session_id, "revoked": true }));
    Ok(result(
        envelope,
        0,
        Some(format!(
            "session {session_id} revoked
"
        )),
    ))
}

// ── project info ─────────────────────────────────────────────────

fn project_info(args: &Args) -> Result<CommandResult, CliError> {
    reject_dry_run(args, "project info")?;
    let probe = load_saved_project(args)?;
    let project = probe.live();
    let revision = probe.live_revision();
    let mut envelope = CliEnvelope::bare(EnvelopeStatus::Completed);
    envelope.project_revision = Some(revision.0);
    envelope.result = Some(json!({
        "project_id": project.project_id.to_tagged(),
        "name": project.name,
        "revision": revision.0,
    }));
    let human = format!(
        "project: {}\nname: {}\nrevision: {}\n",
        project.project_id.to_tagged(),
        project.name,
        revision.0
    );
    Ok(result(envelope, 0, Some(human)))
}

fn preview_smf_note(
    args: &Args,
    source: synvelis_project::SourceId,
    onset: synvelis_project::smf::SmfNoteOccurrence,
    candidate: Option<crate::args::SmfVelocityArgs>,
) -> Result<CommandResult, CliError> {
    use synvelis_project::smf::SmfNoteBindingError;

    reject_dry_run(args, "project preview-smf-note")?;
    let probe = load_saved_project(args)?;
    let saved = probe
        .saved()
        .ok_or_else(|| CliError::Setup("no saved bundle basis".into()))?;
    let project = probe.live();
    let binding = project
        .preview_smf_note_binding(source, onset)
        .map_err(|error| match error {
            SmfNoteBindingError::NoOriginal | SmfNoteBindingError::Ambiguous => {
                CliError::Unsupported(error.to_string())
            }
            _ => CliError::InvalidInput(error.to_string()),
        })?;
    let mut report = json!({
        "operation": "preview-smf-note",
        "project_id": project.project_id,
        "saved_head": saved.head,
        "saved_revision": saved.revision.0,
        "source_id": source,
        "note_id": binding.note,
        "original_digest": binding.original_digest.to_string(),
        "track": binding.onset.track,
        "note_on_ordinal": binding.onset.ordinal,
        "note_off_ordinal": binding.release_ordinal,
        "channel": binding.spec.channel,
        "key": binding.spec.key,
        "velocity": binding.spec.velocity,
        "native_start_tick": binding.spec.start.value(),
        "native_len_tick": binding.spec.len.value(),
    });
    if let Some(candidate) = candidate {
        report["velocity_preview"] = preview_smf_velocity(project, &binding, candidate)?;
    }
    let human = format!("Original SMF note preview (no edit or playback):\n{report:#}\n");
    let mut envelope = CliEnvelope::bare(EnvelopeStatus::Completed);
    envelope.project_revision = Some(saved.revision.0);
    envelope.result = Some(report);
    Ok(result(envelope, 0, Some(human)))
}

fn preview_smf_velocity(
    project: &synvelis_project::Project,
    binding: &synvelis_project::smf::SmfNoteBinding,
    candidate: crate::args::SmfVelocityArgs,
) -> Result<Value, CliError> {
    use synvelis_player::{EngineConfig, preview_smf_clip_velocity};

    let preview = preview_smf_clip_velocity(
        project,
        EngineConfig {
            sample_rate: candidate.sample_rate.get(),
            channels: 2,
            block_frames: 128,
        },
        candidate.clip,
        binding,
        candidate.velocity,
    )
    .map_err(|error| CliError::InvalidInput(error.to_string()))?;
    if preview.baseline_events.len() != preview.candidate_events.len() {
        return Err(CliError::Internal(
            "velocity preview changed the wire event count".into(),
        ));
    }
    let changed_count = preview
        .baseline_events
        .iter()
        .zip(&preview.candidate_events)
        .filter(|(original, changed)| original != changed)
        .count();
    if changed_count != usize::from(preview.binding.spec.velocity != candidate.velocity) {
        return Err(CliError::Internal(
            "velocity preview did not isolate the target wire event".into(),
        ));
    }
    Ok(json!({
        "clip_id": preview.clip,
        "sample_rate": preview.engine.sample_rate,
        "original_velocity": preview.binding.spec.velocity,
        "candidate_velocity": preview.candidate_velocity,
        "note_on_frame": preview.note_on_frame,
        "note_off_frame": preview.note_off_frame,
        "event_count": preview.baseline_events.len(),
        "changed_event_count": changed_count,
        "rendered_or_dispatched": false,
    }))
}

fn load_saved_project(args: &Args) -> Result<ProjectController, CliError> {
    let root = require_project_path(args)?;
    let canonical = root.canonicalize().map_err(|e| {
        CliError::InvalidInput(format!(
            "--project '{}' cannot be resolved: {e}",
            root.display()
        ))
    })?;
    host::require_saved_bundle(&canonical)?;
    let store = DirectoryBundleStore::open_existing(&canonical)
        .map_err(|e| CliError::Setup(format!("cannot open project bundle: {e}")))?;
    if head_revision(&store)
        .map_err(|e| CliError::Setup(format!("cannot read project HEAD: {e}")))?
        .is_none()
    {
        return Err(CliError::Setup(format!(
            "project '{}' has no saved state (no HEAD snapshot)",
            canonical.display()
        )));
    }
    let mut probe = ProjectController::new(
        synvelis_project::Project::new(ProjectId::new(0), ""),
        Box::new(CounterIdGenerator::new(0)),
    );
    probe
        .load(&store)
        .map_err(|e| CliError::Setup(format!("cannot load project snapshot: {e}")))?;
    Ok(probe)
}

// ── render ───────────────────────────────────────────────────────

fn render(args: &Args, _output: &std::path::PathBuf) -> Result<CommandResult, CliError> {
    reject_dry_run(args, "render")?;
    require_project_path(args)?;
    Err(CliError::Unsupported(
        "render execution requires a job provider (`synvelis.job.submit` → \
         provider 'render'), and no production JobPort/MediaPort is wired \
         in this build — the command surface is reserved and fails closed \
         (deferred to the media-render integration slice)"
            .to_owned(),
    ))
}

// ── vcs commit ───────────────────────────────────────────────────

/// `vcs commit` — the production commit surface (synvelis#953):
/// refreshes the worktree project document from the durable store
/// HEAD, stages and commits it through the real VCS write provider,
/// then projects the outcome into the render pipeline's typed
/// commit-trigger vocabulary on the same scheduler the gateway's
/// `synvelis.render.*` actions drive.
fn vcs_commit(
    args: &Args,
    message: &str,
    author_name: &str,
    author_email: &str,
    committer_name: Option<&str>,
    committer_email: Option<&str>,
    remote: Option<&str>,
) -> Result<CommandResult, CliError> {
    reject_dry_run(args, "vcs commit")?;
    let root = require_project_path(args)?;
    let canonical = root.canonicalize().map_err(|e| {
        CliError::InvalidInput(format!(
            "--project '{}' cannot be resolved: {e}",
            root.display()
        ))
    })?;
    if !canonical.is_dir() {
        return Err(CliError::InvalidInput(format!(
            "--project '{}' is not a directory",
            canonical.display()
        )));
    }

    let unix_seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let identity = |name: &str, email: &str| synvelis_project::vcs::write::CommitIdentity {
        name: name.to_owned(),
        email: email.to_owned(),
        unix_seconds,
        offset_minutes: 0,
    };
    let author = identity(author_name, author_email);
    let committer = match (committer_name, committer_email) {
        (Some(name), Some(email)) => identity(name, email),
        _ => author.clone(),
    };

    let slot: synvelis_workspace::vcs_commit::ProjectSlot =
        std::sync::Arc::new(std::sync::Mutex::new(None));
    let jobs = synvelis_workspace::job_system::JobSystem::for_commit_surface(&slot);
    let request = synvelis_workspace::vcs_commit::CommitSurfaceRequest {
        bundle: canonical.clone(),
        message: message.to_owned(),
        author,
        committer,
        remote: remote.map(str::to_owned),
    };
    let report = synvelis_workspace::vcs_commit::run_commit_surface_report(&request, &jobs, &slot)
        .map_err(|e| CliError::Setup(format!("vcs commit failed: {e}")))?;
    Ok(vcs_commit_result(
        &report.outcome,
        &report.followup_failures,
    ))
}

fn vcs_commit_result(
    outcome: &synvelis_workspace::vcs_commit::CommitSurfaceOutcome,
    followup_failures: &[synvelis_workspace::vcs_commit::CommitFollowupFailure],
) -> CommandResult {
    let triggers: Vec<Value> = outcome
        .triggers
        .iter()
        .map(|t| {
            json!({
                "event": t.event,
                "outcome": t.outcome,
                "job_key": t.job_key.as_ref().map(|k| format!("{k:?}")),
            })
        })
        .collect();
    let commit_landed = outcome.commit_oid.is_some()
        || outcome.commit_outcome
            == Some(synvelis_project::vcs::write::CommitOutcome::NothingToCommit);
    let status = if commit_landed {
        EnvelopeStatus::Completed
    } else {
        EnvelopeStatus::Failed
    };
    let mut envelope = CliEnvelope::bare(status);
    let mut payload = json!({
        "commit": {
            "state": if outcome.commit_oid.is_some() { "committed" }
                else if outcome.commit_outcome == Some(synvelis_project::vcs::write::CommitOutcome::NothingToCommit) { "nothing-to-commit" }
                else if outcome.commit_outcome == Some(synvelis_project::vcs::write::CommitOutcome::Unsupported) { "unsupported" }
                else if outcome.commit_outcome.is_some() { "rejected" }
                else { "not-committed" },
            "outcome": outcome.commit_outcome.map(|o| format!("{o:?}")),
            "oid": outcome.commit_oid,
            "detail": outcome.failure,
        },
        "triggers": triggers,
        "job": outcome.job,
        "job_receipts": outcome.job_receipts,
        "external_receipts": outcome.external_receipts,
    });
    if !followup_failures.is_empty() {
        payload["followup_failures"] = json!(followup_failures);
    }
    envelope.result = Some(payload);
    let mut human = format!(
        "vcs commit: {}\n{}",
        outcome.commit_oid.as_deref().map_or_else(
            || {
                outcome
                    .failure
                    .clone()
                    .unwrap_or_else(|| "no commit produced".to_owned())
            },
            |oid| format!("committed {oid}"),
        ),
        outcome
            .triggers
            .iter()
            .map(|t| format!("  {} → {}", t.event, t.outcome))
            .collect::<Vec<_>>()
            .join("\n")
    );
    for failure in followup_failures {
        let _ = write!(human, "\n  {:?} → {}", failure.phase, failure.detail);
    }
    result(envelope, u8::from(!commit_landed), Some(human))
}

// ── shared helpers ───────────────────────────────────────────────

pub(crate) fn result(envelope: CliEnvelope, exit_code: u8, human: Option<String>) -> CommandResult {
    CommandResult {
        envelope,
        exit_code,
        human,
    }
}

pub(crate) fn reject_dry_run(args: &Args, command: &str) -> Result<(), CliError> {
    if args.dry_run {
        Err(CliError::Usage(format!(
            "--dry-run is not meaningful for {command}"
        )))
    } else {
        Ok(())
    }
}

fn require_project_path(args: &Args) -> Result<&std::path::Path, CliError> {
    args.project.as_deref().ok_or_else(|| {
        CliError::Usage(format!(
            "this command requires --project <path> (got command {:?})",
            std::mem::discriminant(&args.command)
        ))
    })
}

/// Boots the project-bound host: durable (commit gate + file policy)
/// for real invocations, read-only in-memory seams for `--dry-run`.
fn boot_for_operation(args: &Args) -> Result<Booted, CliError> {
    let root = require_project_path(args)?;
    host::boot_project(root, !args.dry_run, args.session_store.as_deref())
}

fn parse_cap_ref(text: &str) -> Result<(String, Option<CapabilityVersion>), CliError> {
    let (id, version) = match text.split_once('@') {
        Some((i, v)) => (i, Some(parse_version(v, text)?)),
        None => (text, None),
    };
    if id.is_empty() {
        return Err(CliError::Usage(format!("empty capability id in '{text}'")));
    }
    Ok((id.to_owned(), version))
}

fn parse_version(text: &str, whole: &str) -> Result<CapabilityVersion, CliError> {
    let (major, minor) = text
        .split_once('.')
        .ok_or_else(|| CliError::Usage(format!("capability ref '{whole}' needs @major.minor")))?;
    let major: u32 = major
        .parse()
        .map_err(|_| CliError::Usage(format!("bad major version in '{whole}'")))?;
    let minor: u32 = minor
        .parse()
        .map_err(|_| CliError::Usage(format!("bad minor version in '{whole}'")))?;
    Ok(CapabilityVersion::new(major, minor))
}

fn find_descriptor<'a>(
    booted: &'a Booted,
    id: &str,
) -> Result<&'a synvelis_gateway::capability::CapabilityDescriptor, CliError> {
    booted
        .descriptors
        .iter()
        .find(|d| d.id.as_str() == id)
        .ok_or_else(|| CliError::Internal(format!("capability '{id}' not registered")))
}

fn find_versioned<'a>(
    booted: &'a Booted,
    id: &str,
    version: CapabilityVersion,
) -> Result<&'a synvelis_gateway::capability::CapabilityDescriptor, CliError> {
    booted
        .descriptors
        .iter()
        .find(|d| d.id.as_str() == id && d.version == version)
        .ok_or_else(|| {
            CliError::Unsupported(format!(
                "capability '{id}@{version}' is not registered (see `action list`)"
            ))
        })
}

/// The `operation` object `synvelis.operation.prepare` wraps — same
/// shape the GW test rig builds (`capability` + `args`, `target` only
/// when present).
fn operation_json(
    id: &str,
    version: CapabilityVersion,
    flags: &OperationFlags,
) -> Result<Value, CliError> {
    let mut op = json!({
        "capability": cap_ref_json(id, version),
        "args": resolve_args(flags)?,
    });
    if let Some(target) = &flags.target {
        op["target"] = target.clone();
    }
    Ok(op)
}

fn cap_ref_json(id: &str, version: CapabilityVersion) -> Value {
    json!({
        "id": id,
        "version": { "major": version.major, "minor": version.minor },
    })
}

fn resolve_args(flags: &OperationFlags) -> Result<Value, CliError> {
    if let Some(path) = &flags.args_file {
        let text = std::fs::read_to_string(path).map_err(|e| {
            CliError::InvalidInput(format!("cannot read --args-file '{}': {e}", path.display()))
        })?;
        return serde_json::from_str(&text)
            .map_err(|e| CliError::InvalidInput(format!("--args-file is not valid JSON: {e}")));
    }
    Ok(flags.args.clone().unwrap_or_else(|| json!({})))
}

fn default_consistency(domain: OperationDomain, revision: Option<u64>) -> Value {
    match domain {
        OperationDomain::Query => json!({ "kind": "latest" }),
        OperationDomain::Proposal | OperationDomain::ProjectMutation => {
            json!({ "kind": "expected-revision", "revision": revision.unwrap_or(0) })
        }
        OperationDomain::RuntimeControl | OperationDomain::AsyncOperation => {
            json!({ "kind": "unconditional" })
        }
    }
}

/// `wire_target` is the top-level request `target` — set only for
/// direct `action invoke` (the invoked capability's own target
/// contract). Prepare-routed requests pass `None`: their target lives
/// inside `operation`, and `synvelis.operation.prepare` declares
/// `TargetContract::None`.
fn build_request(
    booted: &Booted,
    descriptor: &CapabilityDescriptor,
    op_args: &Value,
    flags: &OperationFlags,
    wire_target: Option<&Value>,
) -> Result<Value, CliError> {
    let project = booted.project.as_ref().ok_or_else(|| {
        CliError::Internal("project-bound command without project binding".to_owned())
    })?;
    let consistency = match &flags.consistency {
        Some(c) => c.clone(),
        None => default_consistency(descriptor.domain, host::live_revision(booted).map(|r| r.0)),
    };
    let mut request = json!({
        "request_id": next_request_id(),
        "capability": serde_json::to_value(descriptor.capability_ref())
            .unwrap_or_else(|_| cap_ref_json(descriptor.id.as_str(), descriptor.version)),
        "schema": serde_json::to_value(&descriptor.input_schema).unwrap_or(Value::Null),
        "project": project.id.to_tagged(),
        "args": op_args,
        "consistency": consistency,
    });
    if let Some(t) = wire_target {
        request["target"] = t.clone();
    }
    if let Some(t) = &flags.task {
        request["task"] = json!(t);
    }
    if let Some(g) = &flags.grant {
        request["grant"] = json!(g);
    }
    if let Some(k) = &flags.idempotency_key {
        request["idempotency_key"] = json!(k);
    }
    Ok(request)
}

fn invoke_and_report(args: &Args, booted: &Booted, request: &Value) -> CommandResult {
    match host::handle(booted, args, request) {
        Ok(outcome) => outcome_result(booted, outcome),
        Err(err) => error_result(booted, &err),
    }
}

pub(crate) fn outcome_result(booted: &Booted, outcome: GatewayOutcome<Value>) -> CommandResult {
    let (status, exit) = exitcode::outcome_exit(&outcome);
    let mut envelope = CliEnvelope::bare(status);
    envelope.project_revision = host::live_revision(booted).map(|r| r.0);
    let mut human = String::new();
    match outcome {
        GatewayOutcome::Completed { result } => {
            envelope.result = Some(result.clone());
            let _ = writeln!(human, "status: {}", status.as_str());
            human.push_str(&serde_json::to_string_pretty(&result).unwrap_or_default());
            human.push('\n');
        }
        GatewayOutcome::ProposalReady { proposal } => {
            let reference = proposal.to_string();
            envelope.references = Some(json!({ "proposal": reference }));
            let _ = writeln!(
                human,
                "status: {}\nproposal: {}",
                status.as_str(),
                reference
            );
        }
        GatewayOutcome::ApprovalRequired { approval } => {
            let reference = approval.to_string();
            envelope.references = Some(json!({ "approval": reference }));
            let _ = writeln!(
                human,
                "status: {}\napproval: {}",
                status.as_str(),
                reference
            );
        }
        GatewayOutcome::Accepted { operation } => {
            let id = operation.to_string();
            envelope.operation_id = Some(id.clone());
            envelope.references = Some(json!({ "operation": id }));
            let _ = writeln!(human, "status: {}\noperation: {}", status.as_str(), id);
        }
    }
    result(envelope, exit, Some(human))
}

pub(crate) fn error_result(
    booted: &Booted,
    err: &synvelis_gateway::ErrorEnvelope,
) -> CommandResult {
    let exit = exitcode::envelope_exit(err);
    let mut envelope = CliEnvelope::bare(EnvelopeStatus::Failed);
    envelope.project_revision = host::live_revision(booted).map(|r| r.0);
    envelope.error = Some(serde_json::to_value(err.to_external()).unwrap_or(Value::Null));
    // No human stdout text — the emitter renders the error on stderr,
    // matching the `CliError` path (diagnostics never hit stdout).
    result(envelope, exit, None)
}

fn domain_name(domain: OperationDomain) -> &'static str {
    match domain {
        OperationDomain::Query => "query",
        OperationDomain::Proposal => "proposal",
        OperationDomain::ProjectMutation => "project-mutation",
        OperationDomain::RuntimeControl => "runtime-control",
        OperationDomain::AsyncOperation => "async-operation",
    }
}

fn execution_name(contract: synvelis_gateway::capability::ExecutionContract) -> &'static str {
    match contract {
        synvelis_gateway::capability::ExecutionContract::Sync => "sync",
        synvelis_gateway::capability::ExecutionContract::AsyncAccept => "async-accept",
    }
}

fn availability_name(availability: &synvelis_gateway::capability::Availability) -> String {
    serde_json::to_value(availability)
        .ok()
        .and_then(|v| v.get("state").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Converts a CLI-side error into the same result shape (envelope +
/// exit + human text) — used by `main` for uniform emission.
#[must_use]
pub fn cli_error_result(err: &CliError) -> CommandResult {
    let mut envelope = CliEnvelope::bare(EnvelopeStatus::Failed);
    envelope.error = Some(err.to_json());
    result(envelope, err.exit_code(), None)
}

#[cfg(test)]
mod vcs_commit_tests {
    use synvelis_project::vcs::write::CommitOutcome;
    use synvelis_workspace::vcs_commit::{
        CommitFollowupFailure, CommitFollowupPhase, CommitSurfaceOutcome,
    };

    use super::vcs_commit_result;

    #[test]
    fn confirmed_git_receipt_has_optional_scheduler_followup_diagnostics() {
        let outcome = CommitSurfaceOutcome {
            commit_outcome: Some(CommitOutcome::Committed),
            commit_oid: Some("1000000000000000000000000000000000000001".into()),
            ..CommitSurfaceOutcome::default()
        };
        let normal = vcs_commit_result(&outcome, &[]);
        let normal_payload = normal.envelope.result.unwrap();
        assert!(normal_payload.get("followup_failures").is_none());

        let failures = [CommitFollowupFailure {
            phase: CommitFollowupPhase::OnCommitReport,
            detail: "scheduler: unavailable".into(),
        }];
        let observed = vcs_commit_result(&outcome, &failures);
        assert_eq!(observed.exit_code, normal.exit_code);
        assert_eq!(observed.envelope.status, "completed");
        assert!(observed.envelope.error.is_none());
        let mut payload = observed.envelope.result.unwrap();
        let failure = payload.as_object_mut().unwrap().remove("followup_failures");
        assert_eq!(
            failure,
            Some(serde_json::json!([{
                "phase": "on-commit-report",
                "detail": "scheduler: unavailable"
            }]))
        );
        assert_eq!(payload, normal_payload);
        let human = observed.human.unwrap();
        assert!(human.contains(outcome.commit_oid.as_deref().unwrap()));
        assert!(human.contains("OnCommitReport → scheduler: unavailable"));
    }
}

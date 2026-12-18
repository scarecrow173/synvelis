//! synvelis#953 — the production commit surface end to end:
//! real git worktree + durable bundle → `vcs commit` → provider
//! commit → `OnCommit` trigger → render job → receipts observable
//! through the same scheduler the gateway drives.
//!
//! Coverage maps to the issue's acceptance criteria:
//! - committed project with `on-commit` declared → typed job whose
//!   terminal state/receipts are observable (render backend absent →
//!   `Failed`/`Unsupported`, honestly reported);
//! - non-repository bundle → typed `Unsupported`, no mutation, no job;
//! - push failure → distinct `CommitPushFailed` external receipt that
//!   never revokes the commit or its render attach;
//! - committed project *without* `on-commit` → `Inert(TriggerDisabled)`,
//!   proving the policy gate is real rather than incidental.

#[allow(dead_code)]
#[path = "../../synvelis-project/tests/fixtures/vcs-w06/mod.rs"]
mod fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use fixture::Temp;
use synvelis_project::vcs::write::CommitIdentity;
use synvelis_project::{
    CounterIdGenerator, DirectoryBundleStore, Project, ProjectController, ProjectId,
};
use synvelis_render::render_job::{JobFailureReason, RenderJobState};
use synvelis_workspace::job_system::JobSystem;
use synvelis_workspace::vcs_commit::{
    CommitFollowupPhase, CommitSurfaceError, CommitSurfaceRequest, ProjectSlot, run_commit_surface,
    run_commit_surface_report,
};

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn identity() -> CommitIdentity {
    CommitIdentity {
        name: "Commit Render Fixture".into(),
        email: "fixture@example.invalid".into(),
        unix_seconds: 1_740_000_001,
        offset_minutes: 0,
    }
}

/// A git worktree containing `bundle/` — a `DirectoryBundleStore`
/// project whose HEAD snapshot carries `render_policy` (or none).
/// Returns (temp guard, repo, bundle).
fn repo_with_bundle(render_policy: Option<serde_json::Value>) -> (Temp, PathBuf, PathBuf) {
    let temp = Temp::new();
    let repo = temp.0.join("repo");
    let bundle = repo.join("bundle");
    fs::create_dir_all(&bundle).unwrap();
    git(&repo, &["init", "--initial-branch=main"]);
    for (key, value) in [
        ("user.name", "Commit Render Fixture"),
        ("user.email", "fixture@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(&repo, &["config", key, value]);
    }

    let mut project = Project::new(ProjectId::new(0), "commit-render");
    project.render_policy = render_policy;
    let mut controller = ProjectController::new(project, Box::new(CounterIdGenerator::new(1)));
    let mut store = DirectoryBundleStore::create(&bundle).unwrap();
    controller.save(&mut store).expect("save bundle HEAD");

    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-m", "fixture endpoint"]);
    (temp, repo, bundle)
}

fn request(bundle: &Path, remote: Option<&str>) -> CommitSurfaceRequest {
    CommitSurfaceRequest {
        bundle: bundle.to_path_buf(),
        message: "publish project document\n".into(),
        author: identity(),
        committer: identity(),
        remote: remote.map(str::to_owned),
    }
}

fn surface(
    bundle: &Path,
    remote: Option<&str>,
) -> synvelis_workspace::vcs_commit::CommitSurfaceOutcome {
    let slot: ProjectSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let jobs = JobSystem::for_commit_surface(&slot);
    run_commit_surface(&request(bundle, remote), &jobs, &slot).expect("commit surface")
}

#[test]
fn commit_with_oncommit_produces_observable_render_job() {
    let (_temp, repo, bundle) = repo_with_bundle(Some(serde_json::json!({
        "triggers": ["on-commit"]
    })));

    let outcome = surface(&bundle, None);

    // Acceptance 1+2: real commit, success receipt, OnCommit attach.
    let oid = outcome.commit_oid.clone().expect("commit oid");
    assert_eq!(
        git(&repo, &["rev-parse", "HEAD"]),
        oid,
        "provider commit must move HEAD to the reported OID"
    );
    assert!(matches!(
        outcome.commit_outcome,
        Some(synvelis_project::vcs::write::CommitOutcome::Committed)
    ));
    assert_eq!(outcome.triggers.len(), 1);
    assert_eq!(outcome.triggers[0].event, "committed");
    assert!(
        outcome.triggers[0].outcome.contains("Job"),
        "OnCommit must route to a job, got {}",
        outcome.triggers[0].outcome
    );

    // Acceptance 2 (observation): the job reached a terminal state
    // through the product path. No render backend exists in this
    // slice — the honest terminal is Failed/Unsupported, and both
    // receipt streams are populated.
    let job = outcome.job.as_ref().expect("terminal job view");
    assert_eq!(job.state, RenderJobState::Failed);
    assert_eq!(
        job.failure_reason_typed,
        Some(JobFailureReason::Unsupported)
    );
    assert!(
        outcome
            .job_receipts
            .iter()
            .any(|r| r.contains("Unsupported") || r.contains("Failed")),
        "job receipt stream must record the terminal failure: {:?}",
        outcome.job_receipts
    );
    assert!(
        outcome.job_receipts.iter().any(|r| r.contains("OnCommit")),
        "job receipts must show the OnCommit trigger provenance: {:?}",
        outcome.job_receipts
    );
    // The committed bytes are what the job pinned — the original
    // commit SHA rides the OnCommit trigger provenance into the job
    // receipt stream.
    assert!(
        outcome.job_receipts.iter().any(|r| r.contains(&oid)),
        "job receipts must pin the original commit SHA {oid}: {:?}",
        outcome.job_receipts
    );
}

#[test]
fn committed_git_head_remains_observable_without_scheduler() {
    let (_temp, repo, bundle) = repo_with_bundle(Some(serde_json::json!({
        "triggers": ["on-commit"]
    })));
    let before = git(&repo, &["rev-parse", "HEAD"]);
    let slot: ProjectSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let jobs = JobSystem::for_commit_surface(&slot);
    jobs.scheduler().shutdown();
    assert!(
        jobs.scheduler().external_receipts().is_err(),
        "observe that the scheduler cannot collect receipts before invoking Git"
    );

    let result = run_commit_surface_report(&request(&bundle, None), &jobs, &slot);

    let after = git(&repo, &["rev-parse", "HEAD"]);
    assert_ne!(
        after, before,
        "the real provider committed before scheduler I/O"
    );
    assert_eq!(git(&repo, &["rev-parse", "HEAD^"]), before);
    assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]), "2");
    assert_eq!(
        git(&repo, &["show", "HEAD:bundle/main.json"]),
        fs::read_to_string(bundle.join("main.json")).unwrap().trim()
    );
    let report = result.expect("a confirmed commit must remain observable");
    let outcome = report.outcome;
    assert_eq!(
        outcome.commit_outcome,
        Some(synvelis_project::vcs::write::CommitOutcome::Committed)
    );
    assert_eq!(outcome.commit_oid.as_deref(), Some(after.as_str()));
    assert!(outcome.triggers.is_empty(), "no scheduler acknowledgement");
    assert!(outcome.job.is_none(), "no manufactured terminal job");
    assert_eq!(outcome.job_receipts, Vec::<String>::new());
    assert_eq!(outcome.external_receipts, Vec::<String>::new());
    assert_eq!(
        report
            .followup_failures
            .iter()
            .map(|f| f.phase)
            .collect::<Vec<_>>(),
        [
            CommitFollowupPhase::OnCommitReport,
            CommitFollowupPhase::ExternalReceipts
        ]
    );
}

fn add_local_bare_remote(temp: &Temp, repo: &Path, before: &str) -> PathBuf {
    let remote = temp.0.join("local-remote.git");
    let seed = temp.0.join("seed.bundle");
    let seed = seed.to_str().unwrap();
    fs::create_dir(&remote).unwrap();
    git(&remote, &["init", "--bare", "--initial-branch=main"]);
    // Seed using only local Git objects; no network transport in fixture setup.
    git(repo, &["bundle", "create", seed, "refs/heads/main"]);
    git(&remote, &["bundle", "unbundle", seed]);
    git(&remote, &["update-ref", "refs/heads/main", before]);
    git(repo, &["remote", "add", "origin", remote.to_str().unwrap()]);
    assert_eq!(git(&remote, &["rev-parse", "refs/heads/main"]), before);
    remote
}

#[test]
fn only_reporting_entry_keeps_receipt_and_attempts_requested_local_push_after_scheduler_error() {
    for preserve_commit in [false, true] {
        let (temp, repo, bundle) = repo_with_bundle(Some(serde_json::json!({
            "triggers": ["on-commit"]
        })));
        let before = git(&repo, &["rev-parse", "HEAD"]);
        let remote = add_local_bare_remote(&temp, &repo, &before);
        let slot: ProjectSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
        let jobs = JobSystem::for_commit_surface(&slot);
        jobs.scheduler().shutdown();
        assert!(jobs.scheduler().external_receipts().is_err());
        let request = request(&bundle, Some("origin"));
        let expected_remote = if preserve_commit {
            let report = run_commit_surface_report(&request, &jobs, &slot).unwrap();
            assert_eq!(
                report.followup_failures[0].phase,
                CommitFollowupPhase::OnCommitReport
            );
            assert!(
                !report
                    .followup_failures
                    .iter()
                    .any(|f| f.phase == CommitFollowupPhase::PushFailureReport)
            );
            assert_eq!(git(&remote, &["rev-parse", "refs/heads/main^"]), before);
            report.outcome.commit_oid.expect("confirmed local commit")
        } else {
            assert!(matches!(
                run_commit_surface(&request, &jobs, &slot),
                Err(CommitSurfaceError::Scheduler(_))
            ));
            before.clone()
        };
        let after = git(&repo, &["rev-parse", "HEAD"]);
        assert_ne!(after, before);
        assert_eq!(git(&repo, &["rev-parse", "HEAD^"]), before);
        if preserve_commit {
            assert_eq!(after, expected_remote);
        }
        assert_eq!(
            git(&remote, &["rev-parse", "refs/heads/main"]),
            expected_remote
        );
    }
}

#[test]
fn reporting_and_legacy_agree_when_scheduler_is_healthy() {
    for report_mode in [false, true] {
        let (_temp, repo, bundle) = repo_with_bundle(None);
        let slot: ProjectSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
        let jobs = JobSystem::for_commit_surface(&slot);
        let request = request(&bundle, None);
        let outcome = if report_mode {
            let report = run_commit_surface_report(&request, &jobs, &slot).unwrap();
            assert_eq!(
                report.followup_failures,
                Vec::<synvelis_workspace::vcs_commit::CommitFollowupFailure>::new()
            );
            report.outcome
        } else {
            run_commit_surface(&request, &jobs, &slot).unwrap()
        };
        let head = git(&repo, &["rev-parse", "HEAD"]);
        assert_eq!(outcome.commit_oid.as_deref(), Some(head.as_str()));
        assert_eq!(
            outcome.commit_outcome,
            Some(synvelis_project::vcs::write::CommitOutcome::Committed)
        );
        assert_eq!(outcome.triggers.len(), 1);
        assert_eq!(outcome.triggers[0].event, "committed");
        assert!(outcome.triggers[0].outcome.contains("Inert"));
        assert!(outcome.job.is_none());
        assert_eq!(outcome.job_receipts, Vec::<String>::new());
    }
}

#[test]
fn commit_without_oncommit_is_inert_no_job() {
    let (_temp, _repo, bundle) = repo_with_bundle(None);

    let outcome = surface(&bundle, None);

    assert!(outcome.commit_oid.is_some(), "commit itself still lands");
    assert_eq!(outcome.triggers.len(), 1);
    assert_eq!(outcome.triggers[0].event, "committed");
    assert!(
        outcome.triggers[0].outcome.contains("Inert"),
        "default policy must disable OnCommit, got {}",
        outcome.triggers[0].outcome
    );
    assert!(outcome.job.is_none(), "no job without the trigger");
    assert_eq!(outcome.job_receipts, Vec::<String>::new());
}

#[test]
fn non_repository_bundle_reports_typed_unsupported() {
    let temp = Temp::new();
    let bundle = temp.0.join("plain-bundle");
    fs::create_dir_all(&bundle).unwrap();
    let mut project = Project::new(ProjectId::new(0), "no-repo");
    project.render_policy = Some(serde_json::json!({ "triggers": ["on-commit"] }));
    let mut controller = ProjectController::new(project, Box::new(CounterIdGenerator::new(1)));
    let mut store = DirectoryBundleStore::create(&bundle).unwrap();
    controller.save(&mut store).expect("save bundle HEAD");

    let outcome = surface(&bundle, None);

    // Acceptance 3: missing commit capability → typed Unsupported,
    // no mutation, no job.
    assert!(outcome.commit_oid.is_none());
    assert!(outcome.commit_outcome.is_none());
    assert_eq!(outcome.triggers.len(), 1);
    assert_eq!(outcome.triggers[0].event, "unsupported");
    assert!(
        outcome.triggers[0].outcome.contains("Unsupported"),
        "got {}",
        outcome.triggers[0].outcome
    );
    assert!(outcome.job.is_none());
    assert!(
        outcome
            .external_receipts
            .iter()
            .any(|r| r.contains("CommitUnsupported")),
        "external stream must carry CommitUnsupported: {:?}",
        outcome.external_receipts
    );
    assert!(
        !bundle.join("main.json").exists(),
        "unsupported path must not mutate the worktree"
    );
}

#[test]
fn push_failure_is_distinct_from_render_failure() {
    let (_temp, repo, bundle) = repo_with_bundle(Some(serde_json::json!({
        "triggers": ["on-commit"]
    })));
    // A remote that cannot be reached — push must fail *after* the
    // commit already landed.
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "file:///nonexistent-synvelis-953-remote",
        ],
    );

    let outcome = surface(&bundle, Some("origin"));

    // The commit is unaffected by the push failure.
    let oid = outcome.commit_oid.clone().expect("commit oid");
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), oid);
    assert!(matches!(
        outcome.commit_outcome,
        Some(synvelis_project::vcs::write::CommitOutcome::Committed)
    ));

    // Acceptance 4: push failure and render failure are disjoint
    // receipts on the external stream; the render job still ran.
    assert_eq!(outcome.triggers.len(), 2);
    assert_eq!(outcome.triggers[0].event, "committed");
    assert_eq!(outcome.triggers[1].event, "push-failed");
    assert!(
        outcome.triggers[1].outcome.contains("Inert"),
        "push failure routes inert, got {}",
        outcome.triggers[1].outcome
    );
    assert!(
        outcome
            .external_receipts
            .iter()
            .any(|r| r.contains("CommitPushFailed") && r.contains(&oid)),
        "external stream must carry CommitPushFailed for {oid}: {:?}",
        outcome.external_receipts
    );
    let job = outcome.job.as_ref().expect("render job still attached");
    assert_eq!(job.state, RenderJobState::Failed);
    assert_eq!(
        job.failure_reason_typed,
        Some(JobFailureReason::Unsupported),
        "render failure reason stays the render-side one"
    );
}

//! Headless Git fixtures for the non-mutating stage plan surface.

mod common;

use std::fs;

use common::vcs_git_fixture::VcsGitFixture;
use serde_json::{Value, json};
use synvelis_library::GitVcsProvider;
use synvelis_project::ProjectRevision;
use synvelis_project::vcs::write::{
    StageApproval, StageBoundary, StageDeferredCheck, StageHead, StageOutcome, StagePath,
    StagePathOutcome, StagePathRole, StagePlanIntent, StageReceipt, StageRecovery, StageViolation,
    VcsWriteProvider,
};
use synvelis_project::vcs::{ProjectRelativePath, ProjectScope, VcsCancel, VcsReadProvider};

const TARGET: &str = "proj/main.json";
const REVISION: ProjectRevision = ProjectRevision(7);
const SYNTHETIC_TICKET: &str = "synthetic-ticket-secret-755";

fn fixture() -> VcsGitFixture {
    VcsGitFixture::new().expect("git required for VCS-W01 fixtures")
}

fn tracked_fixture() -> VcsGitFixture {
    let fx = fixture();
    fx.write(TARGET, b"base\n");
    fx.commit_all("base");
    fx.write(TARGET, b"changed\n");
    fx
}

fn intent(provider: &GitVcsProvider, paths: &[&str]) -> StagePlanIntent {
    let status = provider
        .working_status(&ProjectScope::root(), &VcsCancel::new())
        .unwrap();
    StagePlanIntent {
        scope: ProjectScope::new("proj").unwrap(),
        paths: paths
            .iter()
            .map(|p| StagePath {
                path: ProjectRelativePath::new(*p).unwrap(),
                role: StagePathRole::ProjectDocument,
            })
            .collect(),
        expected_index_generation: status.index_generation,
        expected_head: status
            .head_commit
            .map_or(StageHead::Unborn, StageHead::Commit),
        expected_project_revision: REVISION,
        approval: StageApproval {
            ticket: SYNTHETIC_TICKET.into(),
        },
    }
}

fn observation(fx: &VcsGitFixture, provider: &GitVcsProvider) -> Value {
    let head = fx.git_allow_fail(&["rev-parse", "--verify", "--quiet", "HEAD"]);
    let head = match head.status.code() {
        Some(0) => Some(String::from_utf8(head.stdout).unwrap().trim().to_owned()),
        Some(1) => None,
        _ => panic!("unable to observe fixture HEAD"),
    };
    let status = fx.git_allow_fail(&[
        "--no-optional-locks",
        "status",
        "--porcelain=v1",
        "--no-renames",
        "--untracked-files=all",
    ]);
    assert!(status.status.success());
    let status = String::from_utf8(status.stdout).unwrap();
    let generation = provider
        .resolve_staged_snapshot(&VcsCancel::new())
        .unwrap()
        .index_generation;
    json!({"head": head, "index_generation": generation.0, "status": status.lines().collect::<Vec<_>>()})
}

fn raw_index(fx: &VcsGitFixture) -> Option<Vec<u8>> {
    match fs::read(fx.git_common().join("index")) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => panic!("unable to read fixture index: {e}"),
    }
}

fn unchanged(
    case: &str,
    fx: &VcsGitFixture,
    provider: &GitVcsProvider,
    call: impl FnOnce() -> StageReceipt,
) -> StageReceipt {
    let before = observation(fx, provider);
    let index = raw_index(fx);
    let receipt = call();
    assert_eq!(raw_index(fx), index);
    let after = observation(fx, provider);
    assert_eq!(before, after, "{case}");
    assert_eq!(receipt.recovery, StageRecovery::NotPerformed);
    assert!(receipt.after_index_generation.is_none());
    let diagnostic = format!("{receipt:?}");
    assert!(!diagnostic.contains(SYNTHETIC_TICKET));
    eprintln!(
        "STAGE_OBS {}",
        json!({
            "case": case, "before": before, "after": after, "raw_index_unchanged": true,
            "outcome": format!("{:?}", receipt.outcome),
            "violations": format!("{:?}", receipt.violations),
            "path_outcomes": receipt.paths.iter().map(|p| format!("{:?}", p.outcome)).collect::<Vec<_>>(),
        })
    );
    receipt
}

#[test]
fn tracked_modification_can_be_planned_and_replayed_but_not_applied() {
    let fx = tracked_fixture();
    let provider = fx.provider();
    let intent = intent(&provider, &[TARGET]);
    let cancel = VcsCancel::new();
    let plan = || provider.plan_stage(&intent, REVISION, &cancel);
    let first = unchanged("TRACKED", &fx, &provider, plan);
    assert_eq!(first.outcome, StageOutcome::Planned);
    assert_eq!(first.paths[0].outcome, StagePathOutcome::Candidate);
    assert_eq!(
        first.before_index_generation.as_ref(),
        Some(&intent.expected_index_generation)
    );
    assert!(first.deferred_checks.contains(&StageDeferredCheck::Lfs));
    assert!(
        first
            .deferred_checks
            .contains(&StageDeferredCheck::ApplyTimeRevalidation)
    );
    assert_eq!(first, unchanged("REPLAY", &fx, &provider, plan));
    let unsupported = unchanged("APPLY-UNSUPPORTED", &fx, &provider, || {
        provider.apply_stage(&intent, REVISION, &cancel)
    });
    assert_eq!(unsupported.outcome, StageOutcome::Unsupported);
    assert!(unsupported.before_index_generation.is_none());
}

#[test]
fn approval_and_cancellation_stop_at_the_plan_boundary() {
    let fx = tracked_fixture();
    let provider = fx.provider();
    let mut request = intent(&provider, &[TARGET]);
    let cancel = VcsCancel::new();
    request.approval.ticket.clear();
    let rejected = unchanged("UNAPPROVED", &fx, &provider, || {
        provider.plan_stage(&request, REVISION, &cancel)
    });
    assert_eq!(rejected.outcome, StageOutcome::Rejected);
    assert_eq!(rejected.violations, [StageViolation::Unapproved]);
    assert!(rejected.before_index_generation.is_none());

    let approved = intent(&provider, &[TARGET]);
    cancel.cancel();
    let cancelled = unchanged("CANCEL", &fx, &provider, || {
        provider.plan_stage(&approved, REVISION, &cancel)
    });
    assert_eq!(
        cancelled.outcome,
        StageOutcome::Cancelled(StageBoundary::InitialStatus)
    );
    assert_eq!(cancelled.paths, Vec::new());
    assert!(cancelled.before_index_generation.is_none());
}

#[test]
fn missing_and_untracked_paths_are_rejected_without_exposing_inputs() {
    const SECRET_PATH: &str = "proj/synthetic-path-secret-755";
    let fx = fixture();
    fx.write(TARGET, b"base\n");
    fx.commit_all("base");
    fx.write("proj/untracked", b"untracked\n");
    let provider = fx.provider();
    let intent = intent(&provider, &[SECRET_PATH, "proj/untracked", TARGET]);
    let receipt = unchanged("MISSING-UNTRACKED-REDACTION", &fx, &provider, || {
        provider.plan_stage(&intent, REVISION, &VcsCancel::new())
    });
    assert_eq!(receipt.outcome, StageOutcome::Rejected);
    assert_eq!(receipt.paths[0].selection_index, 0);
    assert_eq!(
        receipt.paths[0].outcome,
        StagePathOutcome::Failed(StageViolation::MissingInput)
    );
    assert_eq!(
        receipt.paths[1].outcome,
        StagePathOutcome::Failed(StageViolation::Untracked)
    );
    assert_eq!(receipt.paths[2].outcome, StagePathOutcome::Skipped);
    assert!(!format!("{receipt:?}").contains(SECRET_PATH));
    assert!(!format!("{:?}", intent.approval).contains(SYNTHETIC_TICKET));
}

#[test]
fn unmerged_index_is_rejected_and_gitlink_mode_is_unsupported() {
    let fx = fixture();
    fx.write(TARGET, b"base\n");
    let base = fx.commit_all("base");
    fx.git(&["checkout", "-b", "side", &base]);
    fx.write(TARGET, b"side\n");
    fx.commit_all("side");
    fx.git(&["checkout", "main"]);
    fx.write(TARGET, b"main\n");
    fx.commit_all("main");
    assert!(!fx.git_allow_fail(&["merge", "side"]).status.success());
    let provider = fx.provider();
    let request = intent(&provider, &[TARGET]);
    let conflict = unchanged("CONFLICT", &fx, &provider, || {
        provider.plan_stage(&request, REVISION, &VcsCancel::new())
    });
    assert_eq!(conflict.outcome, StageOutcome::Rejected);
    assert_eq!(
        conflict.paths[0].outcome,
        StagePathOutcome::Failed(StageViolation::ConflictedInput)
    );

    let link_fx = fixture();
    link_fx.write(TARGET, b"base\n");
    let commit = link_fx.commit_all("base");
    link_fx.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{commit},proj/submodule"),
    ]);
    link_fx.git(&["commit", "-m", "record gitlink"]);
    let link_provider = link_fx.provider();
    let link = intent(&link_provider, &["proj/submodule"]);
    let unsupported = unchanged("GITLINK", &link_fx, &link_provider, || {
        link_provider.plan_stage(&link, REVISION, &VcsCancel::new())
    });
    assert_eq!(unsupported.outcome, StageOutcome::Unsupported);
    assert_eq!(
        unsupported.paths[0].outcome,
        StagePathOutcome::Unsupported(StageViolation::Gitlink)
    );
}

#[test]
fn stale_expectations_and_unselected_changes_are_not_planned() {
    let fx = tracked_fixture();
    let provider = fx.provider();
    let request = intent(&provider, &[TARGET]);
    let cancel = VcsCancel::new();
    fx.write("outside.txt", b"outside\n");
    let dirty = unchanged("DIRTY", &fx, &provider, || {
        provider.plan_stage(&request, REVISION, &cancel)
    });
    assert_eq!(dirty.outcome, StageOutcome::Rejected);
    assert_eq!(dirty.violations, [StageViolation::DirtyTree]);

    fx.stage(TARGET);
    let stale = unchanged("STALE-INDEX", &fx, &provider, || {
        provider.plan_stage(&request, REVISION, &cancel)
    });
    assert_eq!(stale.outcome, StageOutcome::Rejected);
    assert_eq!(stale.violations, [StageViolation::ExternalChange]);
    let before_commit = intent(&provider, &[TARGET]);
    fx.git(&[
        "commit",
        "-m",
        "advance HEAD without changing the index entries",
    ]);
    let stale_head = unchanged("STALE-HEAD", &fx, &provider, || {
        provider.plan_stage(&before_commit, REVISION, &cancel)
    });
    assert_eq!(stale_head.outcome, StageOutcome::Rejected);
    assert_eq!(stale_head.violations, [StageViolation::ExternalChange]);
    assert_eq!(
        stale_head.before_index_generation.as_ref(),
        Some(&before_commit.expected_index_generation)
    );
}

#[test]
fn absent_head_is_not_treated_as_a_verified_unborn_head() {
    let fx = fixture();
    let provider = fx.provider();
    let request = intent(&provider, &[TARGET]);
    assert_eq!(request.expected_head, StageHead::Unborn);
    let unsupported = unchanged("UNRESOLVED-HEAD", &fx, &provider, || {
        provider.plan_stage(&request, REVISION, &VcsCancel::new())
    });
    assert_eq!(unsupported.outcome, StageOutcome::Unsupported);
    assert_eq!(
        unsupported.violations,
        [StageViolation::IncompleteObservation]
    );
}

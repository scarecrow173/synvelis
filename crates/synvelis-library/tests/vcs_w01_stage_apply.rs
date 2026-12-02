//! VCSW-STAGE-01 through 06: real Git index fixtures for the write port.

mod common;

use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::vcs_git_fixture::VcsGitFixture;
use serde_json::json;
use synvelis_library::GitVcsProvider;
use synvelis_project::ProjectRevision;
use synvelis_project::vcs::write::{
    StageApproval, StageBoundary, StageHead, StageOutcome, StagePath, StagePathOutcome::*,
    StagePathRole, StagePlanIntent, StageReceipt, StageRecovery, StageViolation, VcsWriteProvider,
};
use synvelis_project::vcs::{ProjectRelativePath, ProjectScope, VcsCancel, VcsReadProvider};

const REV: ProjectRevision = ProjectRevision(7);
const TARGET: &str = "proj/target";
const TICKET: &str = "synthetic-stage-ticket-secret";

fn fixture() -> VcsGitFixture {
    let fx = VcsGitFixture::new().expect("git required for VCS-W01");
    fx.write(TARGET, b"base\n");
    fx.write("outside", b"outside\n");
    fx.commit_all("base");
    fx
}

fn intent(provider: &GitVcsProvider, paths: &[&str]) -> StagePlanIntent {
    let cancel = VcsCancel::new();
    let observed = provider
        .working_status(&ProjectScope::root(), &cancel)
        .unwrap();
    StagePlanIntent {
        scope: ProjectScope::new("proj").unwrap(),
        expected_head: StageHead::Commit(observed.head_commit.unwrap()),
        expected_index_generation: observed.index_generation,
        expected_project_revision: REV,
        approval: StageApproval {
            ticket: TICKET.into(),
        },
        paths: paths
            .iter()
            .map(|path| StagePath {
                path: ProjectRelativePath::new(*path).unwrap(),
                role: StagePathRole::ProjectAsset,
            })
            .collect(),
    }
}

#[derive(PartialEq, Eq, Debug)]
struct Observation {
    head: String,
    generation: String,
    status: String,
    listing: String,
    raw: Vec<u8>,
}

fn observe(fx: &VcsGitFixture, provider: &GitVcsProvider) -> Observation {
    Observation {
        head: fx.head(),
        generation: provider
            .resolve_staged_snapshot(&VcsCancel::new())
            .unwrap()
            .index_generation
            .0,
        status: fx.git(&[
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "--no-renames",
            "--untracked-files=all",
        ]),
        listing: fx.git(&["ls-files", "--stage"]),
        raw: fs::read(fx.git_common().join("index")).unwrap(),
    }
}

fn no_artifacts(fx: &VcsGitFixture) {
    assert!(!fx.git_common().join("index.lock").exists());
    assert!(!fs::read_dir(fx.git_common()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("synvelis-stage-")
    }));
}

fn while_locked(
    fx: &VcsGitFixture,
    run: impl FnOnce() -> StageReceipt + Send,
    action: impl FnOnce(),
) -> StageReceipt {
    let lock = fx.git_common().join("index.lock");
    std::thread::scope(|scope| {
        let apply = scope.spawn(run);
        let deadline = Instant::now() + Duration::from_secs(20);
        while !lock.exists() && !apply.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(lock.exists(), "apply did not reach the index lock");
        action();
        apply.join().unwrap()
    })
}

fn preparation_started(fx: &VcsGitFixture) -> bool {
    fs::read_dir(fx.git_common()).unwrap().any(|entry| {
        let entry = entry.unwrap();
        entry
            .file_name()
            .to_string_lossy()
            .starts_with("synvelis-stage-")
            && entry.path().join("index").exists()
    })
}

fn while_preparing(
    fx: &VcsGitFixture,
    run: impl FnOnce() -> StageReceipt + Send,
    action: impl FnOnce(),
) -> StageReceipt {
    std::thread::scope(|scope| {
        let apply = scope.spawn(run);
        let deadline = Instant::now() + Duration::from_secs(20);
        while !preparation_started(fx) && !apply.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            preparation_started(fx),
            "apply did not reach index preparation"
        );
        action();
        apply.join().unwrap()
    })
}

fn record(case: &str, before: &Observation, after: &Observation, receipt: &StageReceipt) {
    eprintln!(
        "STAGE_APPLY {}",
        json!({
            "case": case,
            "before": {"head": before.head, "index_generation": before.generation, "status": before.status},
            "after": {"head": after.head, "index_generation": after.generation, "status": after.status},
            "index_bytes_equal": before.raw == after.raw,
            "index_listing_equal": before.listing == after.listing,
            "outcome": format!("{:?}", receipt.outcome),
            "paths": receipt.paths.iter().map(|p| format!("{:?}", p.outcome)).collect::<Vec<_>>(),
            "violations": format!("{:?}", receipt.violations),
            "recovery": format!("{:?}", receipt.recovery),
        })
    );
}

#[test]
fn vcsw_stage_01_modify_delete_and_literal_untracked() {
    let fx = fixture();
    fx.write("proj/delete", b"remove\n");
    fx.write("proj/b", b"unchanged glob match\n");
    fx.commit_all("add tracked inputs");
    fx.remove("proj/delete");
    fx.write(TARGET, b"new\n");
    let literal = if cfg!(windows) {
        "proj/[b]"
    } else {
        "proj/[b]*?"
    };
    fx.write(literal, b"literal\n");
    let provider = fx.provider();
    let before = observe(&fx, &provider);
    let receipt = provider.apply_stage(
        &intent(&provider, &[TARGET, "proj/delete", literal]),
        REV,
        &VcsCancel::new(),
    );
    let after = observe(&fx, &provider);
    record("VCSW-STAGE-01", &before, &after, &receipt);
    assert_eq!(receipt.outcome, StageOutcome::Staged);
    assert_eq!(
        receipt.paths.iter().map(|p| p.outcome).collect::<Vec<_>>(),
        [Staged; 3]
    );
    assert_eq!(
        receipt.before_index_generation.unwrap().0,
        before.generation
    );
    assert_eq!(receipt.after_index_generation.unwrap().0, after.generation);
    assert_ne!(before.generation, after.generation);
    assert_eq!(before.head, after.head);
    assert_eq!(fx.git(&["show", ":proj/target"]), "new");
    assert_eq!(fx.git(&["show", &format!(":{literal}")]), "literal");
    assert_eq!(
        fx.git(&["diff", "--cached", "--name-only"]).lines().count(),
        3
    );
    assert!(!after.listing.contains("proj/delete"));
    assert_eq!(fs::read(fx.path().join(TARGET)).unwrap(), b"new\n");
    assert_eq!(fs::read(fx.path().join("outside")).unwrap(), b"outside\n");
    assert_eq!(fs::read(fx.path().join(literal)).unwrap(), b"literal\n");
    assert!(!fx.path().join("proj/delete").exists());
    no_artifacts(&fx);
}

#[test]
fn vcsw_stage_02_failed_path_discards_prepared_index() {
    let fx = fixture();
    fx.write(
        ".gitattributes",
        b"proj/invalid working-tree-encoding=UTF-16LE\n",
    );
    fx.commit_all("built-in encoding rule");
    fx.write(TARGET, b"new\n");
    fx.write("proj/invalid", b"a");
    let provider = fx.provider();
    let before = observe(&fx, &provider);
    let receipt = provider.apply_stage(
        &intent(&provider, &[TARGET, "proj/invalid"]),
        REV,
        &VcsCancel::new(),
    );
    let after = observe(&fx, &provider);
    record("VCSW-STAGE-02", &before, &after, &receipt);
    assert_eq!(before, after);
    assert_eq!(receipt.outcome, StageOutcome::PartiallyStaged);
    assert_eq!(receipt.recovery, StageRecovery::Restored);
    assert_eq!(
        receipt.after_index_generation,
        receipt.before_index_generation
    );
    assert_eq!(receipt.paths[0].outcome, Skipped);
    assert_eq!(
        receipt.paths[1].outcome,
        Failed(StageViolation::BackendFailure)
    );
    no_artifacts(&fx);
}

#[test]
fn vcsw_stage_03_preflight_refuses_unsafe_or_unapproved_intents() {
    const SECRET_PATH: &str = "proj/synthetic-stage-path-secret";
    const CREDENTIAL: &str = "synthetic-credential-secret";
    let fx = fixture();
    fx.write(".gitignore", b"proj/ignored\n");
    fx.write(".gitattributes", b"proj/lfs filter=lfs\n");
    fx.commit_all("ignore/attribute rules");
    fx.git(&["config", "filter.lfs.clean", CREDENTIAL]);
    fx.write("proj/ignored", b"ignored");
    let provider = fx.provider();
    let before = observe(&fx, &provider);
    let mut request = intent(&provider, &[TARGET]);
    request.approval.ticket.clear();
    let reject = |request: &StagePlanIntent| provider.apply_stage(request, REV, &VcsCancel::new());
    assert_eq!(reject(&request).violations, [StageViolation::Unapproved]);
    assert_eq!(
        provider
            .apply_stage(
                &intent(&provider, &[TARGET]),
                ProjectRevision(8),
                &VcsCancel::new()
            )
            .violations,
        [StageViolation::ProjectRevisionChanged],
    );
    request = intent(&provider, &[TARGET]);
    request.paths[0].path = serde_json::from_value(json!("proj/../outside")).unwrap();
    assert_eq!(reject(&request).violations, [StageViolation::UnsafePath]);
    assert_eq!(
        reject(&intent(&provider, &["outside"])).paths[0].outcome,
        Failed(StageViolation::OutOfScope)
    );
    assert_eq!(
        reject(&intent(&provider, &["proj/ignored"])).paths[0].outcome,
        Failed(StageViolation::Ignored)
    );
    assert_eq!(
        reject(&intent(&provider, &[SECRET_PATH])).paths[0].outcome,
        Failed(StageViolation::MissingInput)
    );
    let after = observe(&fx, &provider);
    assert_eq!(before, after);
    fx.write("proj/lfs", b"large file");
    let before = observe(&fx, &provider);
    let mut request = intent(&provider, &["proj/lfs", SECRET_PATH]);
    request.approval.ticket = TICKET.into();
    let receipt = reject(&request);
    assert_eq!(receipt.paths[0].outcome, Unsupported(StageViolation::Lfs));
    let diagnostics = format!("{receipt:?} {:?}", request.approval);
    for secret in [SECRET_PATH, TICKET, CREDENTIAL] {
        assert!(!diagnostics.contains(secret));
    }
    let after = observe(&fx, &provider);
    assert_eq!(before, after);
    record("VCSW-STAGE-03", &before, &after, &receipt);
    no_artifacts(&fx);
}

#[test]
fn vcsw_stage_03_blocks_readonly_index_and_gitlink() {
    let fx = fixture();
    let head = fx.head();
    fx.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "160000",
        &head,
        "proj/module",
    ]);
    fx.git(&["commit", "-m", "add gitlink"]);
    let provider = fx.provider();
    let request = intent(&provider, &["proj/module/inner"]);
    let before = observe(&fx, &provider);
    let receipt = provider.apply_stage(&request, REV, &VcsCancel::new());
    assert_eq!(
        receipt.paths[0].outcome,
        Unsupported(StageViolation::Gitlink)
    );
    assert_eq!(before, observe(&fx, &provider));

    let request = intent(&provider, &[TARGET]);
    let path = fx.git_common().join("index");
    let original = fs::metadata(&path).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();
    let receipt = provider.apply_stage(&request, REV, &VcsCancel::new());
    fs::set_permissions(&path, original).unwrap();
    assert_eq!(receipt.violations, [StageViolation::PermissionDenied]);
    assert_eq!(before, observe(&fx, &provider));
    no_artifacts(&fx);
}

#[test]
fn vcsw_stage_03_refuses_unmerged_index() {
    let fx = fixture();
    let blob = fx.git(&["rev-parse", "HEAD:proj/target"]);
    let zero = "0".repeat(blob.len());
    let mut command = Command::new("git")
        .current_dir(fx.path())
        .args(["update-index", "--index-info"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = command.stdin.take().unwrap();
    writeln!(
        input,
        "0 {zero}\t{TARGET}\n100644 {blob} 1\t{TARGET}\n100644 {blob} 2\t{TARGET}"
    )
    .unwrap();
    drop(input);
    assert!(command.wait().unwrap().success());

    let provider = fx.provider();
    let request = intent(&provider, &[TARGET]);
    let before = observe(&fx, &provider);
    let receipt = provider.apply_stage(&request, REV, &VcsCancel::new());
    let after = observe(&fx, &provider);
    assert_eq!(receipt.outcome, StageOutcome::Rejected);
    assert_eq!(receipt.violations, [StageViolation::ConflictedInput]);
    assert_eq!(before, after);
    record("VCSW-STAGE-03-UNMERGED", &before, &after, &receipt);
    no_artifacts(&fx);
}

#[cfg(unix)]
#[test]
fn vcsw_stage_03_does_not_follow_a_symlink() {
    let fx = fixture();
    fx.remove(TARGET);
    std::os::unix::fs::symlink(fx.path().join("outside"), fx.path().join(TARGET)).unwrap();
    let provider = fx.provider();
    let request = intent(&provider, &[TARGET]);
    let before = observe(&fx, &provider);
    let receipt = provider.apply_stage(&request, REV, &VcsCancel::new());
    assert_eq!(receipt.outcome, StageOutcome::Unsupported);
    assert_eq!(
        receipt.paths[0].outcome,
        Unsupported(StageViolation::UnsafePath)
    );
    assert_eq!(before, observe(&fx, &provider));
    no_artifacts(&fx);
}

#[test]
fn vcsw_stage_04_preserves_an_external_index_and_lock() {
    let fx = fixture();
    fx.write(TARGET, b"approved change\n");
    let provider = fx.provider();
    let request = intent(&provider, &[TARGET]);
    fx.write("outside", b"external change\n");
    fx.stage("outside");
    let before = observe(&fx, &provider);
    assert_eq!(before.generation, request.expected_index_generation.0);
    let receipt = provider.apply_stage(&request, REV, &VcsCancel::new());
    assert_eq!(receipt.outcome, StageOutcome::Rejected);
    assert!(receipt.violations.contains(&StageViolation::DirtyTree));
    assert_eq!(before, observe(&fx, &provider));
    fx.git(&["commit", "-m", "external commit"]);
    let request = intent(&provider, &[TARGET]);
    let lock = fx.git_common().join("index.lock");
    fs::write(&lock, b"external lock").unwrap();
    let before = observe(&fx, &provider);
    let receipt = provider.apply_stage(&request, REV, &VcsCancel::new());
    let after = observe(&fx, &provider);
    assert_eq!(before, after);
    assert_eq!(receipt.violations, [StageViolation::ExternalChange]);
    assert_eq!(fs::read(&lock).unwrap(), b"external lock");
    record("VCSW-STAGE-04", &before, &after, &receipt);
}

#[test]
fn vcsw_stage_04_detects_worktree_edit_during_preparation() {
    const HOLD: &str = "proj/preparation-hold";
    let fx = fixture();
    fx.write_sparse(HOLD, 4 * 1024 * 1024);
    fx.write(TARGET, b"approved change\n");
    fx.write("proj/new", b"new\n");
    let provider = fx.provider();
    let request = intent(&provider, &[HOLD, TARGET, "proj/new"]);
    let before = observe(&fx, &provider);
    let receipt = while_preparing(
        &fx,
        || provider.apply_stage(&request, REV, &VcsCancel::new()),
        || fx.write_atomic(TARGET, b"concurrent change\n"),
    );
    let after = observe(&fx, &provider);
    assert_eq!(before, after);
    assert_eq!(receipt.outcome, StageOutcome::Rejected);
    assert_eq!(receipt.violations, [StageViolation::ExternalChange]);
    assert_eq!(receipt.recovery, StageRecovery::Restored);
    assert_eq!(
        fs::read(fx.path().join(TARGET)).unwrap(),
        b"concurrent change\n"
    );
    record("VCSW-STAGE-04-WORKTREE", &before, &after, &receipt);
    no_artifacts(&fx);
}

#[test]
fn vcsw_stage_04_classifies_interrupted_backend_as_external_change() {
    const HOLD: &str = "proj/preparation-hold";
    let fx = fixture();
    fx.write(
        ".gitattributes",
        b"proj/invalid working-tree-encoding=UTF-16LE\n",
    );
    fx.commit_all("built-in encoding rule");
    fx.write_sparse(HOLD, 4 * 1024 * 1024);
    fx.write(TARGET, b"approved change\n");
    fx.write("proj/invalid", b"a");
    let provider = fx.provider();
    let request = intent(&provider, &[HOLD, "proj/invalid", TARGET]);
    let before = observe(&fx, &provider);
    let receipt = while_preparing(
        &fx,
        || provider.apply_stage(&request, REV, &VcsCancel::new()),
        || fx.write_atomic(TARGET, b"concurrent change\n"),
    );
    let after = observe(&fx, &provider);
    assert_eq!(before, after);
    assert_eq!(receipt.outcome, StageOutcome::Rejected);
    assert_eq!(receipt.violations, [StageViolation::ExternalChange]);
    assert_eq!(receipt.recovery, StageRecovery::Restored);
    assert_eq!(
        fs::read(fx.path().join(TARGET)).unwrap(),
        b"concurrent change\n"
    );
    record("VCSW-STAGE-04-INTERRUPTED", &before, &after, &receipt);
    no_artifacts(&fx);
}

#[test]
fn vcsw_stage_04_full_index_comparison_detects_unscoped_flags() {
    let fx = fixture();
    fx.write(TARGET, b"approved change\n");
    fx.write("proj/new", b"new\n");
    let provider = fx.provider();
    let request = intent(&provider, &[TARGET, "proj/new"]);
    let before = observe(&fx, &provider);
    let index = fx.git_common().join("index");
    let external = fx.git_common().join("fixture-external-index");
    fs::copy(&index, &external).unwrap();
    let output = Command::new("git")
        .current_dir(fx.path())
        .env("GIT_INDEX_FILE", common::git_fixture::plain_path(&external))
        .args(["update-index", "--assume-unchanged", "--", "outside"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let external_bytes = fs::read(&external).unwrap();
    assert_ne!(external_bytes, before.raw);

    let receipt = while_locked(
        &fx,
        || provider.apply_stage(&request, REV, &VcsCancel::new()),
        || fs::rename(&external, &index).unwrap(),
    );
    let after = observe(&fx, &provider);
    assert_eq!(after.head, before.head);
    assert_eq!(after.status, before.status);
    assert_eq!(after.generation, before.generation);
    assert_eq!(after.listing, before.listing);
    assert_eq!(after.raw, external_bytes);
    assert_eq!(receipt.outcome, StageOutcome::Rejected);
    assert_eq!(receipt.violations, [StageViolation::ExternalChange]);
    record("VCSW-STAGE-04-FULL-INDEX", &before, &after, &receipt);
    no_artifacts(&fx);
}

#[test]
fn vcsw_stage_05_cancel_after_index_lock_is_created() {
    let fx = fixture();
    let paths: Vec<_> = (0..16).map(|n| format!("proj/new-{n}")).collect();
    for path in &paths {
        fx.write(path, b"candidate\n");
    }
    let provider = fx.provider();
    let request = intent(
        &provider,
        &paths.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let before = observe(&fx, &provider);
    let cancel = VcsCancel::new();
    let receipt = while_locked(
        &fx,
        || provider.apply_stage(&request, REV, &cancel),
        || cancel.cancel(),
    );
    let after = observe(&fx, &provider);
    assert_eq!(before, after);
    assert!(matches!(
        receipt.outcome,
        StageOutcome::Cancelled(StageBoundary::PrepareIndex | StageBoundary::PublishIndex)
    ));
    assert_eq!(receipt.recovery, StageRecovery::Restored);
    record("VCSW-STAGE-05", &before, &after, &receipt);
    no_artifacts(&fx);
}

#[test]
fn vcsw_stage_06_retry_replays_after_lost_ack_without_restaging() {
    let fx = fixture();
    fx.write(TARGET, b"approved bytes\n");
    let provider = fx.provider();
    let request = intent(&provider, &[TARGET]);
    let first = provider.apply_stage(&request, REV, &VcsCancel::new());
    assert_eq!(first.outcome, StageOutcome::Staged);
    fx.write(TARGET, b"not part of the retry\n");
    let before = observe(&fx, &provider);
    let replay = provider.apply_stage(&request, REV, &VcsCancel::new());
    let after = observe(&fx, &provider);
    assert_eq!(first, replay);
    assert_eq!(before, after);
    assert_eq!(fx.git(&["show", ":proj/target"]), "approved bytes");
    assert_eq!(
        fs::read(fx.path().join(TARGET)).unwrap(),
        b"not part of the retry\n"
    );
    let reopened = fx.provider().apply_stage(&request, REV, &VcsCancel::new());
    assert_eq!(reopened.outcome, StageOutcome::Rejected);
    assert_eq!(reopened.violations, [StageViolation::ExternalChange]);
    assert_eq!(after, observe(&fx, &provider));
    record("VCSW-STAGE-06", &before, &after, &replay);
    no_artifacts(&fx);
}

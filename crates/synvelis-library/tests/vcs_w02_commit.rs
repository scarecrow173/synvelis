//! Real Git contract tests for the pre-staged local commit path.

mod common;

use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use common::vcs_git_fixture::VcsGitFixture;
use synvelis_library::GitVcsProvider;
use synvelis_project::vcs::write::{
    CommitHook, CommitIdentity, CommitIntent, CommitOutcome, CommitViolation, StageApproval,
    StageHead, VcsWriteProvider,
};
use synvelis_project::vcs::{VcsCancel, VcsReadProvider};

const TARGET: &str = "proj/main.json";
const TICKET: &str = "synthetic-756-ticket";
const MESSAGE: &str = "synthetic-756-message\n\nExact body.\n";
const HOOK_SECRET: &str = "synthetic-756-hook-output";

fn staged(fx: &VcsGitFixture) {
    fx.write(TARGET, b"base\n");
    fx.write("outside.txt", b"outside baseline\n");
    fx.commit_all("baseline");
    fx.write(TARGET, b"staged\n");
    fx.stage(TARGET);
    fx.write(TARGET, b"unstaged\n");
    fx.write("outside.txt", b"unstaged outside\n");
    fx.write("untracked.txt", b"untracked\n");
}

fn fixture() -> VcsGitFixture {
    VcsGitFixture::new().expect("Git required for VCS-W02")
}

fn intent(fx: &VcsGitFixture, provider: &GitVcsProvider, parent: StageHead) -> CommitIntent {
    let author = CommitIdentity {
        name: "Explicit Author".into(),
        email: "author@fixture.test".into(),
        unix_seconds: 1_700_000_000,
        offset_minutes: -90,
    };
    let committer = CommitIdentity {
        name: "Explicit Committer".into(),
        email: "committer@fixture.test".into(),
        unix_seconds: 1_700_000_001,
        offset_minutes: 120,
    };
    CommitIntent {
        repository_id: fx.repository_id(),
        branch: "refs/heads/main".into(),
        index_tree_oid: fx.git(&["write-tree"]),
        expected_index_generation: provider
            .resolve_staged_snapshot(&VcsCancel::new())
            .unwrap()
            .index_generation,
        expected_head: parent.clone(),
        parent,
        author,
        committer,
        message: MESSAGE.into(),
        approval: StageApproval {
            ticket: TICKET.into(),
        },
    }
}

fn commit_objects(fx: &VcsGitFixture) -> Vec<String> {
    fx.git(&[
        "cat-file",
        "--batch-all-objects",
        "--batch-check=%(objecttype) %(objectname)",
    ])
    .lines()
    .filter_map(|line| line.strip_prefix("commit ").map(str::to_owned))
    .collect()
}

#[derive(Debug, PartialEq, Eq)]
struct State {
    head: Option<String>,
    refs: String,
    index: Vec<u8>,
    worktree: Vec<(PathBuf, Vec<u8>)>,
}

fn worktree_files(dir: &std::path::Path, files: &mut Vec<(PathBuf, Vec<u8>)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() == ".git" {
            continue;
        }
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            worktree_files(&path, files);
        } else {
            files.push((path.clone(), fs::read(path).unwrap()));
        }
    }
}

fn observe(fx: &VcsGitFixture) -> State {
    let head = fx.git_allow_fail(&["rev-parse", "--verify", "--quiet", "HEAD"]);
    let head = head
        .status
        .success()
        .then(|| String::from_utf8(head.stdout).unwrap().trim().to_owned());
    let refs = fx.git(&["for-each-ref", "--format=%(refname) %(objectname)"]);
    let index = fs::read(fx.git_common().join("index")).unwrap();
    assert!(!fx.git_common().join("index.lock").exists());
    let mut worktree = Vec::new();
    worktree_files(fx.path(), &mut worktree);
    worktree.sort_unstable();
    State {
        head,
        refs,
        index,
        worktree,
    }
}

#[test]
fn vcsw_commit_01_publishes_exactly_one_single_parent_commit() {
    let fx = fixture();
    staged(&fx);
    let provider = fx.provider();
    let request = intent(&fx, &provider, StageHead::Commit(fx.head()));
    fx.hook(
        "pre-commit",
        r#"test "$(git show :proj/main.json)" = staged"#,
    );
    fx.hook("prepare-commit-msg", r#"test "$2" = message; test -f "$1""#);
    fx.hook("commit-msg", r#"grep -q '^Exact body\.$' "$1""#);
    fx.hook(
        "post-commit",
        r#"test "$(git show HEAD:proj/main.json)" = staged"#,
    );
    let before = observe(&fx);
    let objects = commit_objects(&fx);

    let result = provider.commit(&request, &VcsCancel::new());
    assert_eq!(result.outcome, CommitOutcome::Committed);
    let head = fx.head();
    assert_eq!(result.commit_oid.as_deref(), Some(head.as_str()));
    assert_eq!(result.before_head_oid, before.head);
    assert_eq!(result.after_head_oid.as_deref(), Some(head.as_str()));
    assert_eq!(
        result.tree_oid.as_deref(),
        Some(request.index_tree_oid.as_str())
    );
    assert_eq!(
        fx.git(&["rev-list", "--parents", "-n", "1", "HEAD"]),
        format!("{head} {}", before.head.unwrap())
    );
    assert_eq!(
        fx.git(&["rev-parse", "HEAD^{tree}"]),
        request.index_tree_oid
    );
    let raw = fx.git_allow_fail(&["cat-file", "commit", &head]);
    assert!(raw.status.success());
    let raw = String::from_utf8(raw.stdout).unwrap();
    assert!(raw.contains("\nauthor Explicit Author <author@fixture.test> 1700000000 -0130\n"));
    assert!(
        raw.contains("\ncommitter Explicit Committer <committer@fixture.test> 1700000001 +0200\n")
    );
    assert!(raw.ends_with(MESSAGE));
    assert_eq!(fx.git(&["show", "HEAD:proj/main.json"]), "staged");
    assert_eq!(fx.git(&["show", "HEAD:outside.txt"]), "outside baseline");
    assert!(
        !fx.git_allow_fail(&["show", "HEAD:untracked.txt"])
            .status
            .success()
    );
    assert_eq!(commit_objects(&fx).len(), objects.len() + 1);
    let after = observe(&fx);
    assert_eq!(after.index, before.index);
    assert_eq!(after.worktree, before.worktree);
}

#[test]
fn vcsw_commit_01_unborn_sha256_creates_root_commit() {
    let fx = VcsGitFixture::new_sha256().expect("Git SHA-256 support required");
    fx.write(TARGET, b"root\n");
    fx.stage(TARGET);
    let provider = fx.provider();
    let request = intent(&fx, &provider, StageHead::Unborn);
    let result = provider.commit(&request, &VcsCancel::new());
    assert_eq!(result.outcome, CommitOutcome::Committed);
    assert_eq!(result.before_head_oid, None);
    assert_eq!(result.commit_oid.as_deref(), Some(fx.head().as_str()));
    assert_eq!(fx.head().len(), 64);
    assert_eq!(fx.git(&["rev-list", "--count", "HEAD"]), "1");
}

#[test]
fn vcsw_commit_02_late_cas_preserves_concurrent_commit() {
    let fx = fixture();
    staged(&fx);
    let provider = fx.provider();
    let request = intent(&fx, &provider, StageHead::Commit(fx.head()));
    let competitor = fx.git(&[
        "commit-tree",
        "HEAD^{tree}",
        "-p",
        "HEAD",
        "-m",
        "concurrent writer",
    ]);
    let before = observe(&fx);
    fx.hook(
        "commit-msg",
        &format!("git update-ref refs/heads/main {competitor}"),
    );

    let result = provider.commit(&request, &VcsCancel::new());
    assert_eq!(result.outcome, CommitOutcome::HeadMoved);
    assert_eq!(result.before_head_oid, before.head);
    assert_eq!(result.after_head_oid.as_deref(), Some(competitor.as_str()));
    let after = observe(&fx);
    assert_eq!(after.head.as_deref(), Some(competitor.as_str()));
    assert_eq!(after.refs, format!("refs/heads/main {competitor}"));
    assert_eq!(after.index, before.index);
    assert_eq!(after.worktree, before.worktree);
}

#[test]
fn vcsw_commit_02_never_redirects_a_commit_to_a_different_branch_at_the_same_oid() {
    let fx = fixture();
    staged(&fx);
    let provider = fx.provider();
    let request = intent(&fx, &provider, StageHead::Commit(fx.head()));
    fx.git(&["branch", "other"]);
    fx.hook("commit-msg", "git symbolic-ref HEAD refs/heads/other");
    let before = observe(&fx);

    assert_eq!(
        provider.commit(&request, &VcsCancel::new()).outcome,
        CommitOutcome::HeadMoved
    );
    assert_eq!(fx.git(&["symbolic-ref", "HEAD"]), "refs/heads/other");
    assert_eq!(observe(&fx), before);
}

#[test]
fn vcsw_commit_03_rejected_hooks_do_not_publish_or_leak() {
    for (name, hook) in [
        ("pre-commit", CommitHook::PreCommit),
        ("prepare-commit-msg", CommitHook::PrepareCommitMsg),
        ("commit-msg", CommitHook::CommitMsg),
    ] {
        let fx = fixture();
        staged(&fx);
        let provider = fx.provider();
        let request = intent(&fx, &provider, StageHead::Commit(fx.head()));
        fx.hook(
            name,
            &format!(
                "echo ran > \"$GIT_DIR/hook-ran\"; printf '%s\\n' '{HOOK_SECRET}'; printf '%s\\n' '{HOOK_SECRET}' >&2; exit 1"
            ),
        );
        let before = observe(&fx);
        let objects = commit_objects(&fx);
        let result = provider.commit(&request, &VcsCancel::new());
        assert_eq!(result.outcome, CommitOutcome::HookFailed(hook));
        assert!(fx.git_common().join("hook-ran").exists());
        assert!(result.commit_oid.is_none());
        let diagnostic = format!("{request:?}{result:?}");
        for secret in [
            HOOK_SECRET,
            TICKET,
            "synthetic-756-message",
            "author@fixture.test",
        ] {
            assert!(!diagnostic.contains(secret));
        }
        assert_eq!(observe(&fx), before);
        assert_eq!(commit_objects(&fx), objects);
    }
}

#[test]
fn vcsw_commit_03_post_commit_failure_reports_published_ref_and_is_replayed() {
    let fx = fixture();
    staged(&fx);
    let provider = fx.provider();
    let request = intent(&fx, &provider, StageHead::Commit(fx.head()));
    fx.hook("post-commit", &format!("echo '{HOOK_SECRET}' >&2; exit 1"));
    let before = observe(&fx);
    let result = provider.commit(&request, &VcsCancel::new());
    assert_eq!(
        result.outcome,
        CommitOutcome::HookFailed(CommitHook::PostCommit)
    );
    assert_eq!(result.commit_oid.as_deref(), Some(fx.head().as_str()));
    assert_eq!(result.after_head_oid, result.commit_oid);
    assert!(!format!("{result:?}").contains(HOOK_SECRET));
    assert_eq!(provider.commit(&request, &VcsCancel::new()), result);
    let after = observe(&fx);
    assert_eq!(after.index, before.index);
    assert_eq!(after.worktree, before.worktree);
}

#[test]
fn vcsw_commit_04_replay_after_ack_gap_does_not_rerun_hooks() {
    let fx = fixture();
    staged(&fx);
    let provider = fx.provider();
    let request = intent(&fx, &provider, StageHead::Commit(fx.head()));
    fx.hook("post-commit", "echo ran >> \"$GIT_DIR/post-commit-count\"");
    let first = provider.commit(&request, &VcsCancel::new());
    assert_eq!(first.outcome, CommitOutcome::Committed);
    let before = observe(&fx);
    let objects = commit_objects(&fx);
    assert_eq!(provider.commit(&request, &VcsCancel::new()), first);
    assert_eq!(observe(&fx), before);
    assert_eq!(commit_objects(&fx), objects);
    assert_eq!(
        fs::read(fx.git_common().join("post-commit-count")).unwrap(),
        b"ran\n"
    );
}

#[test]
fn vcsw_commit_05_cancel_at_publication_and_reconcile_after_restart() {
    let fx = fixture();
    staged(&fx);
    let provider = fx.provider();
    let request = intent(&fx, &provider, StageHead::Commit(fx.head()));
    fx.hook(
        "reference-transaction",
        r#"
if test "$1" = prepared; then
    touch "$GIT_DIR/prepared"
    n=0
    while test "$n" -lt 300; do
        test ! -f "$GIT_DIR/release" || exit 0
        n=$((n+1))
        sleep 0.1
    done
    exit 1
fi
"#,
    );
    let cancel = VcsCancel::new();
    let result = thread::scope(|scope| {
        let worker = scope.spawn(|| provider.commit(&request, &cancel));
        let deadline = Instant::now() + Duration::from_secs(30);
        while !fx.git_common().join("prepared").exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        cancel.cancel();
        fs::write(fx.git_common().join("release"), b"").unwrap();
        assert!(
            fx.git_common().join("prepared").exists(),
            "did not reach ref transaction"
        );
        worker.join().unwrap()
    });
    assert_eq!(result.outcome, CommitOutcome::UnknownOutcome);
    assert_eq!(result.commit_oid.as_deref(), Some(fx.head().as_str()));
    let before = observe(&fx);
    let objects = commit_objects(&fx);
    let restarted = fx.provider().commit(&request, &VcsCancel::new());
    assert_eq!(restarted, result);
    assert_eq!(observe(&fx), before);
    assert_eq!(commit_objects(&fx), objects);
}

#[test]
fn vcsw_commit_06_clean_index_and_pre_cancel_are_non_mutating() {
    let fx = fixture();
    fx.write(TARGET, b"base\n");
    fx.commit_all("base");
    fx.write(TARGET, b"unstaged\n");
    fx.write("untracked.txt", b"untracked\n");
    let provider = fx.provider();
    let request = intent(&fx, &provider, StageHead::Commit(fx.head()));
    fx.hook("pre-commit", "exit 1");
    let before = observe(&fx);
    let objects = commit_objects(&fx);
    assert_eq!(
        provider.commit(&request, &VcsCancel::new()).outcome,
        CommitOutcome::NothingToCommit
    );
    let cancel = VcsCancel::new();
    cancel.cancel();
    assert_eq!(
        provider.commit(&request, &cancel).outcome,
        CommitOutcome::Cancelled
    );
    assert_eq!(observe(&fx), before);
    assert_eq!(commit_objects(&fx), objects);
}

#[test]
fn stale_whole_index_and_blank_approval_are_non_mutating() {
    let fx = fixture();
    staged(&fx);
    let provider = fx.provider();
    let mut request = intent(&fx, &provider, StageHead::Commit(fx.head()));
    fx.stage("outside.txt");
    // The scoped W01 fingerprint cannot see changes to paths outside the project.
    assert_eq!(
        provider
            .resolve_staged_snapshot(&VcsCancel::new())
            .unwrap()
            .index_generation,
        request.expected_index_generation
    );
    let before = observe(&fx);
    let objects = commit_objects(&fx);
    assert_eq!(
        provider.commit(&request, &VcsCancel::new()).outcome,
        CommitOutcome::Rejected(CommitViolation::InvalidIndex)
    );
    request.approval.ticket.clear();
    assert_eq!(
        provider.commit(&request, &VcsCancel::new()).outcome,
        CommitOutcome::Rejected(CommitViolation::Unapproved)
    );
    assert_eq!(observe(&fx), before);
    assert_eq!(commit_objects(&fx), objects);
}

#[test]
fn hooks_cannot_replace_approved_message_or_staged_contents() {
    let fx = fixture();
    staged(&fx);
    let provider = fx.provider();
    let request = intent(&fx, &provider, StageHead::Commit(fx.head()));
    let before = observe(&fx);
    let objects = commit_objects(&fx);
    fx.hook("commit-msg", r#"echo changed > "$1""#);
    assert_eq!(
        provider.commit(&request, &VcsCancel::new()).outcome,
        CommitOutcome::Rejected(CommitViolation::MessageChanged)
    );
    fx.hook("commit-msg", "git add -- proj/main.json");
    assert_eq!(
        provider.commit(&request, &VcsCancel::new()).outcome,
        CommitOutcome::Rejected(CommitViolation::InvalidIndex)
    );
    assert_eq!(observe(&fx), before);
    assert_eq!(commit_objects(&fx), objects);
}

//! Real-Git write integration. CLI mutations only construct inputs or inject faults.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::git_fixture::{git, plain_path};
use common::vcs_git_fixture::{VcsGitFixture, bare_hook};
use synvelis_library::GitVcsProvider;
use synvelis_project::vcs::write::{
    CommitHook, CommitIdentity, CommitIntent, CommitOutcome, CommitViolation, StageApproval,
    StageHead, StageOutcome, StagePath, StagePathRole, StagePlanIntent, SyncOutcome, SyncRelation,
    SyncRequest, VcsWriteProvider,
};
use synvelis_project::vcs::{
    HistoryQuery, ProjectPath, ProjectRelativePath, ProjectScope, VcsCancel, VcsReadProvider,
};
use synvelis_project::{ContentDigest, ProjectRevision};

const FILE: &str = "proj/session";
const MAIN: &str = "refs/heads/main";
const TRACKING: &str = "refs/remotes/origin/main";
const REV: ProjectRevision = ProjectRevision(12);
const TICKET: &str = "synthetic-w06-ticket-canary";
const URL_SECRET: &str = "synthetic-w06-url-canary";
const HOOK_SECRET: &str = "synthetic-w06-hook-canary";
const CHILD: &str = "SYNVELIS_W06_CHILD";
const GATE: &str = r#"
touch entered
n=0
while test "$n" -lt 250; do
    if test -f release; then touch exited; exit 0; fi
    n=$((n+1))
    sleep 0.1
done
exit 1
"#;

fn fixture(sha256: bool) -> VcsGitFixture {
    let fx = if sha256 {
        VcsGitFixture::new_sha256()
    } else {
        VcsGitFixture::new()
    }
    .expect("W06 requires Git with SHA-1 and SHA-256 support");
    fx.write(FILE, b"baseline\n");
    fx.write("outside", b"untouched\n");
    fx.commit_all("setup");
    fx
}

fn approval() -> StageApproval {
    StageApproval {
        ticket: TICKET.into(),
    }
}

fn stage_intent(provider: &GitVcsProvider) -> StagePlanIntent {
    let status = provider
        .working_status(&ProjectScope::root(), &VcsCancel::new())
        .unwrap();
    StagePlanIntent {
        scope: ProjectScope::new("proj").unwrap(),
        expected_head: StageHead::Commit(status.head_commit.unwrap()),
        expected_index_generation: status.index_generation,
        expected_project_revision: REV,
        approval: approval(),
        paths: vec![StagePath {
            path: ProjectRelativePath::new(FILE).unwrap(),
            role: StagePathRole::ProjectAsset,
        }],
    }
}

fn commit_intent(repo: &Path, provider: &GitVcsProvider) -> CommitIntent {
    let identity = CommitIdentity {
        name: "W06 Fixture".into(),
        email: "fixture@example.invalid".into(),
        unix_seconds: 1_740_000_000,
        offset_minutes: 0,
    };
    let parent = StageHead::Commit(git(repo, &["rev-parse", "HEAD"]));
    CommitIntent {
        repository_id: GitVcsProvider::detect_workspace(
            &ProjectPath::new(plain_path(repo).to_string_lossy().into_owned()).unwrap(),
        )
        .unwrap()
        .repository_id,
        branch: git(repo, &["symbolic-ref", "HEAD"]),
        index_tree_oid: git(repo, &["write-tree"]),
        expected_index_generation: provider
            .resolve_staged_snapshot(&VcsCancel::new())
            .unwrap()
            .index_generation,
        expected_head: parent.clone(),
        parent,
        author: identity.clone(),
        committer: identity,
        message: "W06 approved edit\n".into(),
        approval: approval(),
    }
}

fn stage(repo: &Path, provider: &GitVcsProvider, content: &str) {
    fs::write(repo.join(FILE), format!("{content}\n")).unwrap();
    let base = git(repo, &["rev-parse", "HEAD"]);
    assert_eq!(
        provider
            .apply_stage(&stage_intent(provider), REV, &VcsCancel::new())
            .outcome,
        StageOutcome::Staged
    );
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), base);
    assert_eq!(git(repo, &["diff", "--cached", "--name-only"]), FILE);
    assert_eq!(git(repo, &["show", &format!(":{FILE}")]), content);
    assert_eq!(git(repo, &["diff", "--name-only"]), "");
}

fn objects(repo: &Path) -> String {
    git(
        repo,
        &[
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname) %(objecttype)",
        ],
    )
}

fn commit_count(repo: &Path) -> usize {
    objects(repo)
        .lines()
        .filter(|line| line.ends_with(" commit"))
        .count()
}

fn git_dir(repo: &Path, arg: &str) -> PathBuf {
    fs::canonicalize(git(repo, &["rev-parse", "--path-format=absolute", arg])).unwrap()
}

#[derive(Debug, PartialEq, Eq)]
struct Worktree {
    head: String,
    index: Vec<u8>,
    status: String,
    file: Vec<u8>,
}

fn observe(repo: &Path) -> Worktree {
    Worktree {
        head: git(repo, &["rev-parse", "HEAD"]),
        index: fs::read(git_dir(repo, "--git-dir").join("index")).unwrap(),
        status: git(repo, &["--no-optional-locks", "status", "--porcelain=v1"]),
        file: fs::read(repo.join(FILE)).unwrap(),
    }
}

fn commit(repo: &Path, provider: &GitVcsProvider, content: &str) -> String {
    let request = commit_intent(repo, provider);
    let before = observe(repo);
    let count = commit_count(repo);
    let receipt = provider.commit(&request, &VcsCancel::new());
    let after = observe(repo);
    assert_eq!(receipt.outcome, CommitOutcome::Committed);
    let head = after.head;
    assert_eq!(receipt.commit_oid.as_deref(), Some(head.as_str()));
    assert_eq!(git(repo, &["cat-file", "-t", &head]), "commit");
    assert_eq!(git(repo, &["rev-parse", "HEAD^"]), before.head);
    assert_eq!(
        git(repo, &["rev-parse", "HEAD^{tree}"]),
        request.index_tree_oid
    );
    assert_eq!(git(repo, &["show", &format!("HEAD:{FILE}")]), content);
    assert_eq!(after.index, before.index);
    assert_eq!(after.file, before.file);
    assert_eq!(commit_count(repo), count + 1);
    head
}

fn sync_request(head: &str) -> SyncRequest {
    SyncRequest {
        remote: "origin".into(),
        branch: MAIN.into(),
        local_oid: head.into(),
    }
}

fn wait_for(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !path.is_file() {
        assert!(Instant::now() < deadline, "hook did not signal in time");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn vcsw_e2e_01_stage_commit_history() {
    let fx = fixture(false);
    let provider = fx.provider();
    let base = fx.head();
    let branch = fx.git(&["symbolic-ref", "HEAD"]);
    stage(fx.path(), &provider, "approved session");
    fx.write("outside", b"not staged\n");
    let head = commit(fx.path(), &provider, "approved session");
    assert_eq!(fx.git(&["rev-parse", &branch]), head);
    assert_eq!(fx.git(&["show", "HEAD:outside"]), "untouched");
    assert_eq!(observe(fx.path()).status, "M outside");
    let reader = fx.provider();
    let cancel = VcsCancel::new();
    let history = reader
        .list_history(&HistoryQuery::default(), &cancel)
        .unwrap();
    let node = &history.nodes[0];
    assert_eq!(node.revision.commit_oid, head);
    assert_eq!(node.parents.len(), 1);
    assert_eq!(node.parents[0].commit_oid, base);
    assert_eq!(
        reader
            .read_revision_file(
                &node.revision,
                &ProjectRelativePath::new(FILE).unwrap(),
                &cancel
            )
            .unwrap(),
        b"approved session\n"
    );
}

#[test]
fn vcsw_e2e_02_stage_commit_push() {
    let fx = fixture(false);
    let base = fx.head();
    let remote = fx.bare_remote("origin");
    let provider = fx.provider();
    let remote_objects = objects(&remote);
    stage(fx.path(), &provider, "published session");
    let head = commit(fx.path(), &provider, "published session");
    let state = observe(fx.path());
    let local_objects = objects(fx.path());
    let cancel = VcsCancel::new();
    let preview = provider
        .preview_sync(&sync_request(&head), &cancel)
        .unwrap();
    assert_eq!(preview.relation(), SyncRelation::Ahead);
    assert_eq!(preview.expected_remote_oid(), base);
    assert_eq!(
        provider
            .push_sync(preview.approve(&approval()).unwrap(), &cancel)
            .outcome,
        SyncOutcome::Pushed
    );
    assert_eq!(git(&remote, &["rev-parse", MAIN]), head);
    assert_eq!(objects(&remote), local_objects);
    assert_ne!(objects(&remote), remote_objects);
    assert_eq!(fx.git(&["rev-parse", TRACKING]), base);
    assert_eq!(observe(fx.path()), state);
}

#[test]
fn vcsw_e2e_03_linked_worktrees() {
    for sha256 in [false, true] {
        let fx = fixture(sha256);
        let linked = plain_path(&fx.tmp.join("linked worktree"));
        fx.git(&["worktree", "add", "-b", "linked", linked.to_str().unwrap()]);
        assert_ne!(
            git_dir(fx.path(), "--git-dir"),
            git_dir(&linked, "--git-dir")
        );
        assert_eq!(
            git_dir(fx.path(), "--git-common-dir"),
            git_dir(&linked, "--git-common-dir")
        );
        let main = fx.provider();
        let other = VcsGitFixture::open_at(&linked, "proj");
        let linked_before = observe(&linked);
        stage(fx.path(), &main, "primary edit");
        let primary = commit(fx.path(), &main, "primary edit");
        assert_eq!(observe(&linked), linked_before);
        let main_before = observe(fx.path());
        stage(&linked, &other, "linked edit");
        let secondary = commit(&linked, &other, "linked edit");
        assert_ne!(primary, secondary);
        assert_eq!(primary.len(), if sha256 { 64 } else { 40 });
        assert_eq!(fx.git(&["rev-parse", MAIN]), primary);
        assert_eq!(fx.git(&["rev-parse", "refs/heads/linked"]), secondary);
        assert_eq!(observe(fx.path()), main_before);
    }
}

#[test]
fn vcsw_e2e_05_stale_remote_preview() {
    let fx = fixture(false);
    let base = fx.head();
    let remote = fx.bare_remote("origin");
    let provider = fx.provider();
    stage(fx.path(), &provider, "approved local");
    let ours = commit(fx.path(), &provider, "approved local");
    fx.git(&["fetch", "origin"]);
    let cancel = VcsCancel::new();
    let request = sync_request(&ours);
    let preview = provider.preview_sync(&request, &cancel).unwrap();
    assert_eq!(preview.expected_remote_oid(), base);
    let stale = preview.approve(&approval()).unwrap();

    // An independent writer advances the remote after approval; fetch is setup.
    let writer = fixture(false);
    let url = fx.git(&["remote", "get-url", "origin"]);
    writer.git(&["fetch", &url, MAIN]);
    writer.git(&["switch", "--detach", "FETCH_HEAD"]);
    writer.write(FILE, b"concurrent remote\n");
    let theirs = writer.commit_all("concurrent");
    writer.git(&["push", "--no-verify", &url, &format!("HEAD:{MAIN}")]);
    fx.git(&["fetch", "origin"]);
    let remote_state = objects(&remote);
    let local_state = observe(fx.path());
    bare_hook(&remote, "pre-receive", "touch unexpected-write; exit 1");

    assert_eq!(
        provider.push_sync(stale, &cancel).outcome,
        SyncOutcome::RemoteChanged
    );
    let fresh = provider.preview_sync(&request, &cancel).unwrap();
    assert_eq!(fresh.expected_remote_oid(), theirs);
    assert_eq!(fresh.relation(), SyncRelation::Diverged);
    assert_eq!(
        fresh.approve(&approval()).unwrap_err(),
        SyncOutcome::RejectedNonFastForward
    );
    assert_eq!(git(&remote, &["rev-parse", MAIN]), theirs);
    assert_eq!(objects(&remote), remote_state);
    assert_eq!(fx.git(&["rev-parse", TRACKING]), theirs);
    assert_eq!(observe(fx.path()), local_state);
    assert!(!remote.join("unexpected-write").exists());
}

#[test]
fn vcsw_fault_01_rejected_commit_hook_is_atomic() {
    let fx = fixture(false);
    let provider = fx.provider();
    stage(fx.path(), &provider, "rejected edit");
    let request = commit_intent(fx.path(), &provider);
    let before = observe(fx.path());
    let inventory = objects(fx.path());
    fx.hook("pre-commit", "touch \"$GIT_DIR/hook-rejected\"; exit 23");
    let receipt = provider.commit(&request, &VcsCancel::new());
    assert!(fx.git_common().join("hook-rejected").is_file());
    assert_eq!(
        receipt.outcome,
        CommitOutcome::HookFailed(CommitHook::PreCommit)
    );
    assert!(receipt.commit_oid.is_none());
    assert_eq!(observe(fx.path()), before);
    assert_eq!(objects(fx.path()), inventory);
    assert!(!fx.git_common().join("index.lock").exists());
    assert_eq!(scratch_count(&fx.git_common()), 0);
}

#[test]
fn vcsw_fault_02_ack_gap_rechecks_without_double_push() {
    ack_gap(false);
}

#[test]
#[ignore = "本番の 60 秒 deadline を待つため、test-vcs-write-timeout で実行する"]
fn vcsw_fault_02_deadline_rechecks_without_double_push() {
    ack_gap(true);
}

fn ack_gap(deadline: bool) {
    let fx = fixture(false);
    let base = fx.head();
    let remote = fx.bare_remote("origin");
    let provider = fx.provider();
    stage(fx.path(), &provider, "published before acknowledgement");
    let head = commit(fx.path(), &provider, "published before acknowledgement");
    let request = sync_request(&head);
    let cancel = VcsCancel::new();
    let intent = provider
        .preview_sync(&request, &cancel)
        .unwrap()
        .approve(&approval())
        .unwrap();
    bare_hook(
        &remote,
        "post-receive",
        &format!(
            "printf 'once\\n' >> receives\n{}",
            GATE.replace("-lt 250", "-lt 1200")
        ),
    );
    let started = Instant::now();
    let unknown = thread::scope(|scope| {
        let work = scope.spawn(|| provider.push_sync(intent, &cancel));
        wait_for(&remote.join("entered"));
        let ref_during_stall = git(&remote, &["rev-parse", MAIN]);
        if !deadline {
            cancel.cancel();
        }
        let unknown = work.join().unwrap();
        fs::write(remote.join("release"), b"").unwrap();
        assert_eq!(ref_during_stall, head);
        unknown
    });
    assert!(!deadline || !cancel.is_cancelled());
    if deadline {
        assert!(started.elapsed() >= Duration::from_secs(50));
        assert!(started.elapsed() < Duration::from_secs(110));
    }
    assert_eq!(unknown.outcome, SyncOutcome::UnknownOutcome);
    let inventory = objects(&remote);
    let fresh = fx.provider();
    let live = VcsCancel::new();
    assert_eq!(
        fresh
            .reconcile_sync(unknown.recheck.as_ref().unwrap(), &live)
            .outcome,
        SyncOutcome::RemoteAtTarget
    );
    let retry = fresh
        .preview_sync(&request, &live)
        .unwrap()
        .approve(&approval())
        .unwrap();
    assert_eq!(fresh.push_sync(retry, &live).outcome, SyncOutcome::UpToDate);
    assert_eq!(git(&remote, &["rev-parse", MAIN]), head);
    assert_eq!(objects(&remote), inventory);
    assert_eq!(fx.git(&["rev-parse", TRACKING]), base);
    assert_eq!(fs::read(remote.join("receives")).unwrap(), b"once\n");
}

#[test]
fn vcsw_fault_02_cancel_before_publication_reconciles_expected() {
    let fx = fixture(false);
    let base = fx.head();
    let remote = fx.bare_remote("origin");
    let provider = fx.provider();
    stage(fx.path(), &provider, "publication withheld");
    let head = commit(fx.path(), &provider, "publication withheld");
    let cancel = VcsCancel::new();
    let request = sync_request(&head);
    let intent = provider
        .preview_sync(&request, &cancel)
        .unwrap()
        .approve(&approval())
        .unwrap();
    let before = observe(fx.path());
    let inventory = objects(&remote);
    bare_hook(
        &remote,
        "pre-receive",
        &format!("{}\nexit 23", GATE.replace("exit 0", "exit 23")),
    );
    let unknown = thread::scope(|scope| {
        let work = scope.spawn(|| provider.push_sync(intent, &cancel));
        wait_for(&remote.join("entered"));
        assert_eq!(git(&remote, &["rev-parse", MAIN]), base);
        cancel.cancel();
        let result = work.join().unwrap();
        fs::write(remote.join("release"), b"").unwrap();
        result
    });
    wait_for(&remote.join("exited"));
    assert_eq!(unknown.outcome, SyncOutcome::UnknownOutcome);
    let fresh = fx.provider();
    let live = VcsCancel::new();
    assert_eq!(
        fresh
            .reconcile_sync(unknown.recheck.as_ref().unwrap(), &live)
            .outcome,
        SyncOutcome::RemoteAtExpected
    );
    assert_eq!(git(&remote, &["rev-parse", MAIN]), base);
    assert_eq!(objects(&remote), inventory);
    assert_eq!(observe(fx.path()), before);
    assert_eq!(fx.git(&["rev-parse", TRACKING]), base);
}

#[test]
fn vcsw_fault_03_pre_dispatch_cancel_preserves_git() {
    let fx = fixture(false);
    let base = fx.head();
    let remote = fx.bare_remote("origin");
    let provider = fx.provider();
    let cancel = VcsCancel::new();
    cancel.cancel();
    fx.write(FILE, b"pending edit\n");
    let before = observe(fx.path());
    let local_objects = objects(fx.path());
    assert!(matches!(
        provider
            .apply_stage(&stage_intent(&provider), REV, &cancel)
            .outcome,
        StageOutcome::Cancelled(_)
    ));
    assert_eq!(observe(fx.path()), before);
    assert_eq!(objects(fx.path()), local_objects);
    stage(fx.path(), &provider, "pending edit");
    let request = commit_intent(fx.path(), &provider);
    let before = observe(fx.path());
    let local_objects = objects(fx.path());
    assert_eq!(
        provider.commit(&request, &cancel).outcome,
        CommitOutcome::Cancelled
    );
    assert_eq!(observe(fx.path()), before);
    assert_eq!(objects(fx.path()), local_objects);
    let head = commit(fx.path(), &provider, "pending edit");
    let intent = provider
        .preview_sync(&sync_request(&head), &VcsCancel::new())
        .unwrap()
        .approve(&approval())
        .unwrap();
    let inventory = objects(&remote);
    let local = observe(fx.path());
    assert_eq!(
        provider.push_sync(intent, &cancel).outcome,
        SyncOutcome::Cancelled
    );
    assert_eq!(git(&remote, &["rev-parse", MAIN]), base);
    assert_eq!(objects(&remote), inventory);
    assert_eq!(observe(fx.path()), local);
}

#[test]
fn vcsw_fault_03_cancel_during_prepublication_hooks() {
    for sha256 in [false, true] {
        for hook in ["pre-commit", "prepare-commit-msg", "commit-msg"] {
            let fx = fixture(sha256);
            let provider = fx.provider();
            stage(fx.path(), &provider, "cancelled before publication");
            let request = commit_intent(fx.path(), &provider);
            let before = observe(fx.path());
            let inventory = objects(fx.path());
            let dir = fx.git_common();
            fx.hook(hook, &format!("cd \"$GIT_DIR\"\n{GATE}"));
            fx.hook("post-commit", "echo once >> \"$GIT_DIR/published\"");
            let cancel = VcsCancel::new();
            let receipt = thread::scope(|scope| {
                let work = scope.spawn(|| provider.commit(&request, &cancel));
                wait_for(&dir.join("entered"));
                cancel.cancel();
                fs::write(dir.join("release"), b"").unwrap();
                work.join().unwrap()
            });
            assert_eq!(receipt.outcome, CommitOutcome::Cancelled);
            assert!(receipt.commit_oid.is_none());
            assert_eq!(
                receipt.before_head_oid.as_deref(),
                Some(before.head.as_str())
            );
            assert_eq!(receipt.after_head_oid, receipt.before_head_oid);
            assert!(dir.join("exited").is_file());
            assert!(!dir.join("published").exists());
            assert_eq!(observe(fx.path()), before);
            assert_eq!(objects(fx.path()), inventory);
            assert!(!dir.join("index.lock").exists());
            assert_eq!(scratch_count(&dir), 0);

            let reopened = fx.provider();
            let head = commit(fx.path(), &reopened, "cancelled before publication");
            let published = observe(fx.path());
            let published_objects = objects(fx.path());
            assert_eq!(
                reopened.commit(&request, &VcsCancel::new()).outcome,
                CommitOutcome::Committed
            );
            assert_eq!(observe(fx.path()), published);
            assert_eq!(objects(fx.path()), published_objects);
            assert_eq!(fs::read(dir.join("published")).unwrap(), b"once\n");
            println!(
                "VCSW-FAULT-03-pre sha256={sha256} hook={hook} outcome=Cancelled parent={} retry={head} publications=1",
                before.head
            );
        }
    }
}

#[test]
fn vcsw_fault_03_cancel_after_commit_publication() {
    for sha256 in [false, true] {
        let fx = fixture(sha256);
        let provider = fx.provider();
        stage(
            fx.path(),
            &provider,
            "published before commit acknowledgement",
        );
        let request = commit_intent(fx.path(), &provider);
        let before = observe(fx.path());
        let count = commit_count(fx.path());
        let dir = fx.git_common();
        fx.hook(
            "post-commit",
            &format!("echo once >> \"$GIT_DIR/published\"\ncd \"$GIT_DIR\"\n{GATE}"),
        );
        let cancel = VcsCancel::new();
        let receipt = thread::scope(|scope| {
            let work = scope.spawn(|| provider.commit(&request, &cancel));
            wait_for(&dir.join("entered"));
            let head = fx.head();
            cancel.cancel();
            fs::write(dir.join("release"), b"").unwrap();
            let receipt = work.join().unwrap();
            assert_ne!(head, before.head);
            assert_eq!(receipt.commit_oid.as_deref(), Some(head.as_str()));
            receipt
        });
        assert_eq!(receipt.outcome, CommitOutcome::UnknownOutcome);
        let after = observe(fx.path());
        assert_eq!(after.index, before.index);
        assert_eq!(after.file, before.file);
        assert_eq!(after.status, "");
        assert_eq!(git(fx.path(), &["rev-parse", "HEAD^"]), before.head);
        assert_eq!(
            git(fx.path(), &["rev-parse", "HEAD^{tree}"]),
            request.index_tree_oid
        );
        assert_eq!(
            git(fx.path(), &["show", &format!("HEAD:{FILE}")]),
            "published before commit acknowledgement"
        );
        assert_eq!(commit_count(fx.path()), count + 1);
        let inventory = objects(fx.path());
        assert!(!dir.join("index.lock").exists());
        assert_eq!(scratch_count(&dir), 0);
        let reopened = fx.provider();
        for (current, expected) in [
            (&provider, CommitOutcome::Committed),
            (&reopened, CommitOutcome::UnknownOutcome),
        ] {
            let retry = current.commit(&request, &VcsCancel::new());
            assert_eq!(retry.outcome, expected);
            assert_eq!(retry.commit_oid, receipt.commit_oid);
            assert_eq!(observe(fx.path()), after);
            assert_eq!(objects(fx.path()), inventory);
            assert_eq!(fs::read(dir.join("published")).unwrap(), b"once\n");
        }
        println!(
            "VCSW-FAULT-03-post sha256={sha256} outcome=UnknownOutcome parent={} commit={} publications=1",
            before.head, after.head
        );
    }
}

fn scratch_count(git_dir: &Path) -> usize {
    fs::read_dir(git_dir)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("synvelis-commit-")
        })
        .count()
}

#[test]
fn vcsw_fault_04_commit_process_interruption() {
    let Some(root) = std::env::var_os(CHILD) else {
        let fx = fixture(false);
        let provider = fx.provider();
        stage(fx.path(), &provider, "interrupted commit");
        // Prime the tree object before capture; this is intent construction, not publication.
        let request = commit_intent(fx.path(), &provider);
        let before = observe(fx.path());
        let inventory = objects(fx.path());
        fx.hook("pre-commit", &format!("cd \"$GIT_DIR\"\n{GATE}"));
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "vcsw_fault_04_commit_process_interruption"])
            .env(CHILD, fx.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let dir = fx.git_common();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !dir.join("entered").is_file() && Instant::now() < deadline {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let reached = dir.join("entered").is_file();
        let live_observation = reached.then(|| {
            let lock = fs::read(dir.join("index.lock")).unwrap();
            let scratch = scratch_count(&dir);
            let outcome = fx.provider().commit(&request, &VcsCancel::new()).outcome;
            (
                child.try_wait().unwrap().is_none(),
                outcome,
                fs::read(dir.join("index.lock")).unwrap() == lock,
                scratch,
                scratch_count(&dir),
            )
        });
        let _ = child.kill();
        assert!(!child.wait().unwrap().success());
        fs::write(dir.join("release"), b"").unwrap();
        assert!(
            reached,
            "commit subprocess did not reach the pre-commit gate"
        );
        wait_for(&dir.join("exited"));
        assert_eq!(
            live_observation,
            Some((
                true,
                CommitOutcome::Rejected(CommitViolation::IndexLocked),
                true,
                1,
                1
            ))
        );
        assert_eq!(observe(fx.path()), before);
        assert_eq!(objects(fx.path()), inventory);
        assert!(dir.join("index.lock").is_file());
        assert_eq!(scratch_count(&dir), 1);
        assert_recovered_once(&fx, &request, &before, &inventory);
        return;
    };
    let repo = PathBuf::from(root);
    let provider = VcsGitFixture::open_at(&repo, "proj");
    let _ = provider.commit(&commit_intent(&repo, &provider), &VcsCancel::new());
    panic!("commit subprocess returned before it was killed");
}

#[test]
fn vcsw_fault_04_post_publication_process_interruption() {
    if let Some(root) = std::env::var_os(CHILD) {
        let repo = PathBuf::from(root);
        let provider = VcsGitFixture::open_at(&repo, "proj");
        let _ = provider.commit(&commit_intent(&repo, &provider), &VcsCancel::new());
        panic!("post-publication commit subprocess returned before it was killed");
    }
    for sha256 in [false, true] {
        let fx = fixture(sha256);
        let repo = fx.path();
        let provider = fx.provider();
        stage(repo, &provider, "published before process exit");
        let request = commit_intent(repo, &provider);
        let before = observe(repo);
        let pre_objects = objects(repo);
        let pre_reflog = git(repo, &["reflog", "show", "--format=%H", MAIN]);
        let dir = fx.git_common();
        fx.hook(
            "post-commit",
            &format!("echo once >> \"$GIT_DIR/published\"\ncd \"$GIT_DIR\"\n{GATE}"),
        );
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "vcsw_fault_04_post_publication_process_interruption",
            ])
            .env(CHILD, repo)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !dir.join("entered").is_file() && Instant::now() < deadline {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let published = dir
            .join("entered")
            .is_file()
            .then(|| (child.try_wait().unwrap().is_none(), observe(repo)));
        let killed = child.kill().is_ok();
        let status = child.wait();
        // Release the still-running shell hook even if the fixture failed.
        fs::write(dir.join("release"), b"").unwrap();
        assert!(killed && !status.unwrap().success());
        let (was_live, published) = published.expect("post-commit gate not reached");
        assert!(was_live);
        wait_for(&dir.join("exited"));

        assert_ne!(published.head, before.head);
        assert_eq!(published.head.len(), if sha256 { 64 } else { 40 });
        assert_eq!(published.head, git(repo, &["rev-parse", MAIN]));
        assert_eq!(git(repo, &["rev-parse", "HEAD^"]), before.head);
        assert_eq!(
            git(repo, &["rev-parse", "HEAD^{tree}"]),
            request.index_tree_oid
        );
        assert_eq!(
            git(repo, &["show", &format!("HEAD:{FILE}")]),
            "published before process exit"
        );
        assert_eq!(published.index, before.index);
        assert_eq!(published.file, before.file);
        assert_eq!(published.status, "");
        assert_eq!(observe(repo), published);
        let mut expected: Vec<_> = pre_objects.lines().map(str::to_owned).collect();
        expected.push(format!("{} commit", published.head));
        expected.sort_unstable();
        let inventory = objects(repo);
        let mut actual: Vec<_> = inventory.lines().collect();
        actual.sort_unstable();
        assert_eq!(actual, expected);
        let reflog = git(repo, &["reflog", "show", "--format=%H", MAIN]);
        assert_eq!(reflog, format!("{}\n{pre_reflog}", published.head));
        assert_eq!(fs::read(dir.join("published")).unwrap(), b"once\n");
        assert!(dir.join("index.lock").is_file());
        assert_eq!(scratch_count(&dir), 1);

        // Each independent provider must reconcile the exact already-published
        // commit, without claiming that it observed post-commit completion.
        for _ in 0..2 {
            let reopened = fx.provider();
            let receipt = reopened.commit(&request, &VcsCancel::new());
            assert_eq!(receipt.outcome, CommitOutcome::UnknownOutcome);
            assert_eq!(
                receipt.before_head_oid.as_deref(),
                Some(before.head.as_str())
            );
            assert_eq!(
                receipt.after_head_oid.as_deref(),
                Some(published.head.as_str())
            );
            assert_eq!(receipt.commit_oid, receipt.after_head_oid);
            assert_eq!(
                receipt.tree_oid.as_deref(),
                Some(request.index_tree_oid.as_str())
            );
            assert_eq!(observe(repo), published);
            assert_eq!(objects(repo), inventory);
            assert_eq!(git(repo, &["reflog", "show", "--format=%H", MAIN]), reflog);
            assert_eq!(fs::read(dir.join("published")).unwrap(), b"once\n");
            assert!(!dir.join("index.lock").exists());
            assert_eq!(scratch_count(&dir), 0);
        }
        println!(
            "VCSW-FAULT-04-POST-PUBLICATION sha256={sha256} killed=true outcome=UnknownOutcome parent={} commit={} tree={} publications=1 hook=1 scratch=1->0 fresh_replays=2",
            before.head, published.head, request.index_tree_oid
        );
    }
}

fn assert_recovered_once(
    fx: &VcsGitFixture,
    request: &CommitIntent,
    before: &Worktree,
    inventory: &str,
) {
    let repo = fx.path();
    let dir = fx.git_common();
    assert_eq!(git(repo, &["rev-parse", MAIN]), before.head);
    let reopened = fx.provider();
    let retry = reopened.commit(request, &VcsCancel::new());
    assert_eq!(retry.outcome, CommitOutcome::Committed);
    let after = observe(repo);
    assert_eq!(after.head, git(repo, &["rev-parse", MAIN]));
    assert_eq!(after.index, before.index);
    assert_eq!(after.file, before.file);
    assert_eq!(after.status, "");
    assert_eq!(git(repo, &["rev-parse", "HEAD^"]), before.head);
    assert_eq!(
        git(repo, &["rev-parse", "HEAD^{tree}"]),
        request.index_tree_oid
    );
    assert_eq!(git(repo, &["cat-file", "-t", &after.head]), "commit");
    let mut expected: Vec<_> = inventory.lines().map(str::to_owned).collect();
    expected.push(format!("{} commit", after.head));
    expected.sort_unstable();
    let published = objects(repo);
    let mut actual: Vec<_> = published.lines().collect();
    actual.sort_unstable();
    assert_eq!(actual, expected);
    assert!(!dir.join("index.lock").exists());
    assert_eq!(scratch_count(&dir), 0);
    assert_eq!(
        reopened.commit(request, &VcsCancel::new()).outcome,
        CommitOutcome::Committed
    );
    assert_eq!(observe(repo), after);
    assert_eq!(objects(repo), published);
    println!(
        "VCSW-FAULT-04 live_child=true parent={} commit={} tree={} index={} objects={}->{} scratch=1->0",
        before.head,
        after.head,
        request.index_tree_oid,
        ContentDigest::sha256(&after.index),
        inventory.lines().count(),
        actual.len()
    );
}

#[test]
fn vcsw_fault_04_foreign_index_lock_is_not_recovered() {
    let fx = fixture(false);
    let provider = fx.provider();
    stage(fx.path(), &provider, "blocked by foreign index writer");
    let request = commit_intent(fx.path(), &provider);
    let before = observe(fx.path());
    let inventory = objects(fx.path());
    let lock = fx.git_common().join("index.lock");
    for contents in [b"".as_slice(), b"DIRC foreign index writer"] {
        fs::write(&lock, contents).unwrap();
        assert_eq!(
            provider.commit(&request, &VcsCancel::new()).outcome,
            CommitOutcome::Rejected(CommitViolation::IndexLocked)
        );
        assert_eq!(fs::read(&lock).unwrap(), contents);
        assert_eq!(observe(fx.path()), before);
        assert_eq!(objects(fx.path()), inventory);
        assert_eq!(scratch_count(&fx.git_common()), 0);
    }
}

#[test]
fn vcsw_fault_07_diagnostics_exclude_canaries() {
    if let Some(root) = std::env::var_os(CHILD) {
        let repo = PathBuf::from(root);
        let provider = VcsGitFixture::open_at(&repo, "proj");
        let cancel = VcsCancel::new();
        let stage_request = stage_intent(&provider);
        let staged = provider.apply_stage(&stage_request, REV, &cancel);
        assert_eq!(staged.outcome, StageOutcome::Staged);
        let request = commit_intent(&repo, &provider);
        let receipt = provider.commit(&request, &cancel);
        assert_eq!(
            receipt.outcome,
            CommitOutcome::HookFailed(CommitHook::PreCommit)
        );
        let sync = sync_request(&git(&repo, &["rev-parse", "HEAD"]));
        let preview = provider.preview_sync(&sync, &cancel).unwrap();
        let intent = preview.clone().approve(&approval()).unwrap();
        println!("{preview:?} {intent:?}");
        let push = provider.push_sync(intent, &cancel);
        assert_eq!(push.outcome, SyncOutcome::Rejected);
        git(
            &repo,
            &[
                "remote",
                "set-url",
                "origin",
                &format!("https://user:{URL_SECRET}@invalid.test/private.git"),
            ],
        );
        let url_error = provider.preview_sync(&sync, &cancel);
        assert_eq!(url_error, Err(SyncOutcome::Unsupported));
        println!("{stage_request:?} {staged:?} {request:?} {receipt:?} {push:?} {url_error:?}");
        return;
    }
    let fx = fixture(false);
    let base = fx.head();
    let remote = fx.bare_remote("origin");
    fx.write(FILE, b"push rejection fixture target\n");
    fx.commit_all("fixture endpoint for push");
    fx.write(FILE, b"redaction input\n");
    fx.hook(
        "pre-commit",
        &format!("printf '%s\\n' '{HOOK_SECRET}' >&2; exit 1"),
    );
    bare_hook(
        &remote,
        "pre-receive",
        &format!("printf '%s\\n' '{HOOK_SECRET}' >&2; exit 1"),
    );
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "vcsw_fault_07_diagnostics_exclude_canaries",
            "--nocapture",
        ])
        .env(CHILD, fx.path())
        .output()
        .unwrap();
    for secret in [TICKET, URL_SECRET, HOOK_SECRET] {
        for channel in [&child.stdout, &child.stderr] {
            assert!(
                !channel
                    .windows(secret.len())
                    .any(|bytes| bytes == secret.as_bytes()),
                "synthetic canary escaped into diagnostic output"
            );
        }
    }
    assert_eq!(git(&remote, &["rev-parse", MAIN]), base);
    assert!(
        child.status.success(),
        "redaction child failed ({})",
        child.status
    );
}

//! File transport is real Git. Except for intentional fixture faults, no second writer runs.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use common::git_fixture::{git, plain_path};
use common::vcs_git_fixture::{VcsGitFixture, bare_hook};
use synvelis_project::vcs::VcsCancel;
use synvelis_project::vcs::write::{
    StageApproval, SyncOutcome, SyncRelation, SyncRequest, SyncTracking, VcsWriteProvider,
};

const BRANCH: &str = "refs/heads/main";
const TRACKING: &str = "refs/remotes/origin/main";
const TICKET: &str = "synthetic-757-ticket";

fn fixture(local: &VcsGitFixture) -> (PathBuf, String) {
    local.write("project.json", b"base\n");
    let base = local.commit_all("base");
    (local.bare_remote("origin"), base)
}

fn local() -> VcsGitFixture {
    VcsGitFixture::new().expect("Git required for VCS-W03")
}

fn request(oid: &str) -> SyncRequest {
    SyncRequest {
        remote: "origin".into(),
        branch: BRANCH.into(),
        local_oid: oid.into(),
    }
}

fn ticket() -> StageApproval {
    StageApproval {
        ticket: TICKET.into(),
    }
}

fn commit(local: &VcsGitFixture, text: &str) -> String {
    local.write("project.json", text.as_bytes());
    local.commit_all(text)
}

fn remote_head(remote: &Path) -> String {
    git(remote, &["rev-parse", "--verify", BRANCH])
}

fn pack_inventory(remote: &Path) -> String {
    git(
        remote,
        &[
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname)",
        ],
    )
}

#[test]
fn vcsw_sync_01_up_to_date_does_not_call_receive_pack() {
    let local = local();
    let (remote, base) = fixture(&local);
    bare_hook(&remote, "pre-receive", "touch unexpected-receive; exit 1");
    let provider = local.provider();
    let cancel = VcsCancel::new();
    let before = pack_inventory(&remote);
    let read = provider.preview_sync(&request(&base), &cancel).unwrap();
    assert_eq!(read.relation(), SyncRelation::UpToDate);
    assert_eq!(read.expected_remote_oid(), base);
    let receipt = provider.push_sync(read.approve(&ticket()).unwrap(), &cancel);
    assert_eq!(receipt.outcome, SyncOutcome::UpToDate);
    assert_eq!(receipt.remote_oid.as_deref(), Some(base.as_str()));
    assert_eq!(receipt.tracking, SyncTracking::Present(base.clone()));
    assert_eq!(remote_head(&remote), base);
    assert_eq!(pack_inventory(&remote), before);
    assert!(!remote.join("unexpected-receive").exists());
}

#[test]
fn vcsw_sync_02_publishes_only_the_approved_commit_and_preserves_local_state() {
    for local in [
        local(),
        VcsGitFixture::new_sha256().expect("Git SHA-256 support required"),
    ] {
        let (remote, base) = fixture(&local);
        let target = commit(&local, "review me");
        let provider = local.provider();
        let cancel = VcsCancel::new();
        let read = provider.preview_sync(&request(&target), &cancel).unwrap();
        assert_eq!(read.relation(), SyncRelation::Ahead);
        let intent = read.approve(&ticket()).unwrap();
        let newer = commit(&local, "not approved");
        local.write("index-only", b"staged");
        local.stage("index-only");
        local.write("project.json", b"unstaged");
        let index = fs::read(local.git_common().join("index")).unwrap();
        let status = local.git(&["status", "--porcelain", "--untracked-files=all"]);
        let receipt = provider.push_sync(intent, &cancel);
        assert_eq!(receipt.outcome, SyncOutcome::Pushed);
        assert_eq!(receipt.remote_oid.as_deref(), Some(target.as_str()));
        assert_eq!(remote_head(&remote), target);
        assert_eq!(git(&remote, &["show", "main:project.json"]), "review me");
        assert_eq!(receipt.tracking, SyncTracking::Present(base.clone()));
        assert_eq!(local.git(&["rev-parse", TRACKING]), base);
        assert_eq!(local.head(), newer);
        assert_eq!(
            local.git(&["status", "--porcelain", "--untracked-files=all"]),
            status
        );
        assert_eq!(fs::read(local.git_common().join("index")).unwrap(), index);
    }
}

#[test]
fn blank_approval_neither_transfers_objects_nor_updates_refs() {
    let local = local();
    let (remote, base) = fixture(&local);
    let target = commit(&local, "unapproved");
    let provider = local.provider();
    let before = pack_inventory(&remote);
    let local_objects = pack_inventory(local.path());
    let read = provider
        .preview_sync(&request(&target), &VcsCancel::new())
        .unwrap();
    assert_eq!(
        read.approve(&StageApproval { ticket: " ".into() })
            .unwrap_err(),
        SyncOutcome::Unapproved
    );
    assert_eq!(remote_head(&remote), base);
    assert_eq!(pack_inventory(&remote), before);
    assert_eq!(pack_inventory(local.path()), local_objects);
    assert_eq!(local.git(&["rev-parse", TRACKING]), base);
    assert!(!local.git_common().join("FETCH_HEAD").exists());
}

#[test]
fn vcsw_sync_03_behind_and_diverged_fail_closed_even_with_forged_relation() {
    let local = local();
    let (remote, base) = fixture(&local);
    let theirs = commit(&local, "remote advance");
    local.git(&["push", "--no-verify", "origin", BRANCH]);
    local.git(&["switch", "-c", "local-only", &base]);
    let ours = commit(&local, "local divergence");
    let provider = local.provider();
    let cancel = VcsCancel::new();
    let before = pack_inventory(&remote);
    bare_hook(&remote, "pre-receive", "touch unexpected-receive; exit 1");
    for (oid, relation) in [
        (&base, SyncRelation::Behind),
        (&ours, SyncRelation::Diverged),
    ] {
        let read = provider.preview_sync(&request(oid), &cancel).unwrap();
        assert_eq!(read.relation(), relation);
        assert_eq!(
            read.clone().approve(&ticket()).unwrap_err(),
            SyncOutcome::RejectedNonFastForward
        );
        let manufactured = synvelis_project::vcs::write::SyncPreview::new(
            request(oid),
            read.expected_remote_oid().into(),
            SyncRelation::Ahead,
            read.tracking().clone(),
            read.binding().into(),
        );
        let receipt = provider.push_sync(manufactured.approve(&ticket()).unwrap(), &cancel);
        assert_eq!(receipt.outcome, SyncOutcome::RejectedNonFastForward);
    }
    assert_eq!(
        local.git(&["symbolic-ref", "HEAD"]),
        "refs/heads/local-only"
    );
    assert_eq!(local.head(), ours);
    assert_eq!(remote_head(&remote), theirs);
    assert_eq!(pack_inventory(&remote), before);
    assert!(!remote.join("unexpected-receive").exists());
}

#[test]
fn receiver_cas_rejects_even_a_still_fast_forward_race() {
    let local = local();
    let (remote, base) = fixture(&local);
    let mid = commit(&local, "concurrent tip");
    local.git(&[
        "push",
        "--no-verify",
        "origin",
        &format!("{mid}:refs/heads/side"),
    ]);
    let target = commit(&local, "approved tip");
    let provider = local.provider();
    let cancel = VcsCancel::new();
    let read = provider.preview_sync(&request(&target), &cancel).unwrap();
    assert_eq!(read.expected_remote_oid(), base);
    assert_eq!(read.relation(), SyncRelation::Ahead);
    bare_hook(
        &remote,
        "pre-receive",
        &format!(
            "(unset GIT_QUARANTINE_PATH GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES; git update-ref {BRANCH} {mid} {base})"
        ),
    );
    let receipt = provider.push_sync(read.approve(&ticket()).unwrap(), &cancel);
    assert_eq!(receipt.outcome, SyncOutcome::RemoteChanged);
    assert_eq!(receipt.remote_oid.as_deref(), Some(mid.as_str()));
    assert_eq!(remote_head(&remote), mid);
}

#[test]
fn changed_remote_binding_and_different_pushurl_do_not_write() {
    let local = local();
    let (remote, base) = fixture(&local);
    let other = local.bare_remote("other");
    let target = commit(&local, "target");
    let provider = local.provider();
    let cancel = VcsCancel::new();
    let read = provider.preview_sync(&request(&target), &cancel).unwrap();
    let other_url = local.git(&["remote", "get-url", "other"]);
    local.git(&["remote", "set-url", "--push", "origin", &other_url]);
    assert_eq!(
        provider.preview_sync(&request(&target), &cancel),
        Err(SyncOutcome::Unsupported)
    );
    local.git(&["remote", "set-url", "origin", &other_url]);
    let receipt = provider.push_sync(read.approve(&ticket()).unwrap(), &cancel);
    assert_eq!(receipt.outcome, SyncOutcome::RemoteChanged);
    assert_eq!(remote_head(&remote), base);
    assert_eq!(remote_head(&other), base);
}

#[test]
fn vcsw_sync_04_reconciles_lost_ack_with_a_new_provider_and_never_pushes_again() {
    let local = local();
    let (remote, base) = fixture(&local);
    let target = commit(&local, "published before ack");
    let provider = local.provider();
    let cancel = VcsCancel::new();
    let approval = provider
        .preview_sync(&request(&target), &cancel)
        .unwrap()
        .approve(&ticket())
        .unwrap();
    bare_hook(
        &remote,
        "post-receive",
        r#"
printf 'once\n' >> receive-count
touch published
n=0
while test "$n" -lt 300; do
    test ! -f release || exit 0
    n=$((n+1))
    sleep 0.1
done
"#,
    );
    let unknown = thread::scope(|scope| {
        let worker = scope.spawn(|| provider.push_sync(approval, &cancel));
        let deadline = Instant::now() + Duration::from_secs(25);
        while !remote.join("published").is_file() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        cancel.cancel();
        let result = worker.join().unwrap();
        fs::write(remote.join("release"), b"").unwrap();
        assert!(
            remote.join("published").is_file(),
            "receiver never reached post-receive"
        );
        result
    });
    assert_eq!(unknown.outcome, SyncOutcome::UnknownOutcome);
    assert!(!format!("{unknown:?}").contains(TICKET));
    let recheck = unknown.recheck.as_ref().unwrap();
    let fresh = local.provider();
    let live = VcsCancel::new();
    let result = fresh.reconcile_sync(recheck, &live);
    assert_eq!(result.outcome, SyncOutcome::RemoteAtTarget);
    assert_eq!(result.remote_oid.as_deref(), Some(target.as_str()));
    assert_eq!(result.tracking, SyncTracking::Present(base.clone()));
    let retry = fresh.preview_sync(&request(&target), &live).unwrap();
    assert_eq!(retry.relation(), SyncRelation::UpToDate);
    assert_eq!(
        fresh
            .push_sync(retry.approve(&ticket()).unwrap(), &live)
            .outcome,
        SyncOutcome::UpToDate
    );
    assert_eq!(
        fs::read_to_string(remote.join("receive-count")).unwrap(),
        "once\n"
    );
    git(&remote, &["update-ref", BRANCH, &base]);
    assert_eq!(
        fresh.reconcile_sync(recheck, &live).outcome,
        SyncOutcome::RemoteAtExpected
    );
    git(&remote, &["update-ref", "-d", BRANCH]);
    assert_eq!(
        fresh.reconcile_sync(recheck, &live).outcome,
        SyncOutcome::RemoteAtOther
    );
}

#[test]
fn vcsw_sync_05_file_remote_rejection_and_unsupported_credentials_never_leak() {
    let local = local();
    let (remote, base) = fixture(&local);
    let target = commit(&local, "rejected");
    let provider = local.provider();
    let cancel = VcsCancel::new();
    let read = provider.preview_sync(&request(&target), &cancel).unwrap();
    bare_hook(
        &remote,
        "pre-receive",
        "echo synthetic-757-hook-secret >&2; exit 1",
    );
    let receipt = provider.push_sync(read.approve(&ticket()).unwrap(), &cancel);
    assert_eq!(receipt.outcome, SyncOutcome::Rejected);
    assert!(!format!("{receipt:?}").contains("synthetic-757-"));
    assert_eq!(remote_head(&remote), base);
    local.git(&[
        "remote",
        "set-url",
        "origin",
        "https://user:synthetic-757-credential@invalid.test/secret.git",
    ]);
    let error = provider
        .preview_sync(&request(&target), &cancel)
        .unwrap_err();
    assert_eq!(error, SyncOutcome::Unsupported);
    assert!(!format!("{error:?}").contains("synthetic-757-credential"));
    let missing = plain_path(&local.tmp.join("missing.git"))
        .to_string_lossy()
        .into_owned();
    local.git(&["remote", "set-url", "origin", &missing]);
    assert_eq!(
        provider.preview_sync(&request(&target), &cancel),
        Err(SyncOutcome::Offline)
    );
}

#[test]
fn vcsw_sync_06_cancelled_before_dispatch_leaves_objects_and_ref_unchanged() {
    let local = local();
    let (remote, base) = fixture(&local);
    let target = commit(&local, "cancelled");
    let provider = local.provider();
    let cancel = VcsCancel::new();
    let approval = provider
        .preview_sync(&request(&target), &cancel)
        .unwrap()
        .approve(&ticket())
        .unwrap();
    let before = pack_inventory(&remote);
    cancel.cancel();
    assert_eq!(
        provider.preview_sync(&request(&target), &cancel),
        Err(SyncOutcome::Cancelled)
    );
    assert_eq!(
        provider.push_sync(approval, &cancel).outcome,
        SyncOutcome::Cancelled
    );
    assert_eq!(remote_head(&remote), base);
    assert_eq!(pack_inventory(&remote), before);
}

//! Local commit adapter. Only the final ref CAS publishes the commit.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use synvelis_project::vcs::VcsCancel;
use synvelis_project::vcs::write::{
    CommitHook, CommitIdentity, CommitIntent, CommitOutcome, CommitReceipt, CommitViolation,
    StageHead,
};

use super::GitVcsProvider;
use super::vcs::{LS_FILES_MAX_BYTES, index_generation_for_listing, is_hex_oid};

const BACKEND: CommitOutcome = CommitOutcome::Rejected(CommitViolation::BackendFailure);
const INDEX_CHANGED: CommitOutcome = CommitOutcome::Rejected(CommitViolation::InvalidIndex);

pub(super) struct CompletedCommit {
    branch: String,
    receipt: CommitReceipt,
}

pub(super) fn commit(
    provider: &GitVcsProvider,
    intent: &CommitIntent,
    cancel: &VcsCancel,
) -> CommitReceipt {
    let mut receipt = CommitReceipt::unsupported();
    receipt.outcome = match run(provider, intent, cancel, &mut receipt) {
        Ok(()) => CommitOutcome::Committed,
        Err(outcome) => outcome,
    };
    receipt
}

fn run(
    provider: &GitVcsProvider,
    intent: &CommitIntent,
    cancel: &VcsCancel,
    receipt: &mut CommitReceipt,
) -> Result<(), CommitOutcome> {
    boundary(cancel)?;
    intent
        .validate(provider.object_format)
        .map_err(CommitOutcome::Rejected)?;
    if intent.repository_id != provider.repository_id {
        return Err(CommitOutcome::Rejected(CommitViolation::ForeignRepository));
    }
    let git = CommitGit {
        provider,
        intent,
        index: None,
    };
    if !git
        .run(&["check-ref-format", &intent.branch], None)?
        .status
        .success()
    {
        return Err(CommitOutcome::Rejected(CommitViolation::InvalidBranch));
    }

    let tree = intent.index_tree_oid.to_ascii_lowercase();
    let parent = match &intent.parent {
        StageHead::Unborn => None,
        StageHead::Commit(oid) => Some(oid.to_ascii_lowercase()),
    };
    let contents = commit_contents(intent, &tree, parent.as_deref());
    let oid = git.oid(
        &["hash-object", "-t", "commit", "--stdin"],
        Some(contents.as_bytes()),
    )?;
    let before = git.head(&intent.branch)?;
    receipt.before_head_oid.clone_from(&before);
    receipt.after_head_oid.clone_from(&before);
    if before.as_deref() == Some(&oid) {
        return replay(provider, intent, parent, tree, oid, receipt);
    }
    if before != parent {
        return Err(CommitOutcome::HeadMoved);
    }

    let _lock = IndexLock::acquire(&provider.git_dir)?;
    require_ordinary_commit(&provider.git_dir)?;
    let scratch = Scratch::new(&provider.git_dir)?;
    let private_index = scratch.0.join("index");
    match fs::copy(provider.git_dir.join("index"), &private_index) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err(BACKEND),
    }
    let git = CommitGit {
        provider,
        intent,
        index: Some(&private_index),
    };
    verify_index(&git, intent, &tree)?;
    let parent_tree = if let Some(parent) = &parent {
        let kind = git.success(&["cat-file", "-t", parent], None)?;
        if kind != "commit" {
            return Err(BACKEND);
        }
        git.oid(
            &["rev-parse", "--verify", &format!("{parent}^{{tree}}")],
            None,
        )?
    } else {
        git.oid(&["hash-object", "-t", "tree", "--stdin"], Some(b""))?
    };
    if parent_tree == tree {
        return Err(CommitOutcome::NothingToCommit);
    }

    boundary(cancel)?;
    run_pre_hooks(&git, intent, &scratch, cancel)?;
    verify_index(&git, intent, &tree)?;
    require_ordinary_commit(&provider.git_dir)?;
    if git.oid(
        &["hash-object", "-t", "commit", "-w", "--stdin"],
        Some(contents.as_bytes()),
    )? != oid
    {
        return Err(BACKEND);
    }
    publish(&git, parent.as_deref(), &oid, &tree, cancel, receipt)?;

    let outcome = git
        .hook(CommitHook::PostCommit, &[])
        .err()
        .unwrap_or(CommitOutcome::Committed);
    receipt.outcome = outcome;
    if let Ok(mut cached) = provider.commit_receipt.lock() {
        *cached = Some(CompletedCommit {
            branch: intent.branch.clone(),
            receipt: receipt.clone(),
        });
    }
    if cancel.is_cancelled() {
        Err(CommitOutcome::UnknownOutcome)
    } else if outcome == CommitOutcome::Committed {
        Ok(())
    } else {
        Err(outcome)
    }
}

fn replay(
    provider: &GitVcsProvider,
    intent: &CommitIntent,
    parent: Option<String>,
    tree: String,
    oid: String,
    receipt: &mut CommitReceipt,
) -> Result<(), CommitOutcome> {
    if let Ok(cached) = provider.commit_receipt.lock()
        && let Some(cached) = cached.as_ref()
        && cached.branch == intent.branch
        && cached.receipt.commit_oid.as_deref() == Some(&oid)
    {
        receipt.clone_from(&cached.receipt);
        return if receipt.outcome == CommitOutcome::Committed {
            Ok(())
        } else {
            Err(receipt.outcome)
        };
    }
    receipt.before_head_oid = parent;
    receipt.commit_oid = Some(oid);
    receipt.tree_oid = Some(tree);
    // The object is present at HEAD, but Git cannot attest that post-commit ran.
    Err(CommitOutcome::UnknownOutcome)
}

fn publish(
    git: &CommitGit<'_>,
    parent: Option<&str>,
    oid: &str,
    tree: &str,
    cancel: &VcsCancel,
    receipt: &mut CommitReceipt,
) -> Result<(), CommitOutcome> {
    if let Err(outcome) = git.check_branch(&git.intent.branch) {
        receipt.after_head_oid = None;
        return Err(outcome);
    }
    let zero = "0".repeat(git.provider.object_format.oid_len());
    let old = parent.unwrap_or(&zero);
    boundary(cancel)?;
    receipt.commit_oid = Some(oid.to_owned());
    receipt.tree_oid = Some(tree.to_owned());
    // Pin the destination itself: an intervening checkout cannot redirect this write.
    let updated = git
        .command(&[
            "update-ref",
            "--no-deref",
            "-m",
            "synvelis: local commit",
            &git.intent.branch,
            oid,
            old,
        ])
        .stdout(Stdio::null())
        .status();
    if updated.is_ok_and(|status| status.success()) {
        receipt.after_head_oid = Some(oid.to_owned());
        return Ok(());
    }

    let outcome = match git.head(&git.intent.branch) {
        Ok(after) => {
            receipt.after_head_oid = after;
            if receipt.after_head_oid.as_deref() != Some(oid)
                && receipt.after_head_oid.as_deref() != parent
            {
                CommitOutcome::HeadMoved
            } else {
                CommitOutcome::UnknownOutcome
            }
        }
        Err(CommitOutcome::HeadMoved) => {
            receipt.after_head_oid = None;
            CommitOutcome::HeadMoved
        }
        Err(_) => {
            receipt.after_head_oid = None;
            CommitOutcome::UnknownOutcome
        }
    };
    if cancel.is_cancelled() {
        Err(CommitOutcome::UnknownOutcome)
    } else {
        Err(outcome)
    }
}

fn verify_index(
    git: &CommitGit<'_>,
    intent: &CommitIntent,
    tree: &str,
) -> Result<(), CommitOutcome> {
    let scopes = git.provider.index_scopes();
    let mut listing = vec!["ls-files", "--stage", "-z"];
    if !scopes.is_empty() {
        listing.push("--");
        listing.extend(scopes.iter().map(String::as_str));
    }
    let mut child = git
        .command(&listing)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| BACKEND)?;
    let mut bytes = Vec::new();
    let mut stdout = child.stdout.take().ok_or(BACKEND)?;
    let read = (&mut stdout)
        .take(LS_FILES_MAX_BYTES + 1)
        .read_to_end(&mut bytes);
    drop(stdout);
    let status = child.wait().map_err(|_| BACKEND)?;
    if read.is_err() || !status.success() || bytes.len() as u64 > LS_FILES_MAX_BYTES {
        return Err(BACKEND);
    }
    if index_generation_for_listing(&bytes) != intent.expected_index_generation
        || git.oid(&["write-tree"], None)? != tree
    {
        return Err(INDEX_CHANGED);
    }
    Ok(())
}

fn run_pre_hooks(
    git: &CommitGit<'_>,
    intent: &CommitIntent,
    scratch: &Scratch,
    cancel: &VcsCancel,
) -> Result<(), CommitOutcome> {
    let path = scratch.0.join("COMMIT_EDITMSG");
    let arg = git_path(&path);
    fs::write(&path, &intent.message).map_err(|_| BACKEND)?;
    git.hook(CommitHook::PreCommit, &[])?;
    boundary(cancel)?;
    git.hook(CommitHook::PrepareCommitMsg, &[&arg, "message"])?;
    boundary(cancel)?;
    git.hook(CommitHook::CommitMsg, &[&arg])?;
    boundary(cancel)?;
    let edited = fs::File::open(&path).map_err(|_| BACKEND)?;
    let mut bytes = Vec::new();
    edited
        .take(intent.message.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BACKEND)?;
    if bytes != intent.message.as_bytes() {
        return Err(CommitOutcome::Rejected(CommitViolation::MessageChanged));
    }
    Ok(())
}

fn require_ordinary_commit(git_dir: &Path) -> Result<(), CommitOutcome> {
    for marker in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
    ] {
        match fs::symlink_metadata(git_dir.join(marker)) {
            Ok(_) => return Err(CommitOutcome::Unsupported),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(BACKEND),
        }
    }
    Ok(())
}

fn boundary(cancel: &VcsCancel) -> Result<(), CommitOutcome> {
    if cancel.is_cancelled() {
        Err(CommitOutcome::Cancelled)
    } else {
        Ok(())
    }
}

fn identity_date(ident: &CommitIdentity) -> String {
    let offset = ident.offset_minutes.unsigned_abs();
    let sign = if ident.offset_minutes < 0 { '-' } else { '+' };
    format!(
        "{} {sign}{:02}{:02}",
        ident.unix_seconds,
        offset / 60,
        offset % 60
    )
}

fn identity(ident: &CommitIdentity) -> String {
    format!("{} <{}> {}", ident.name, ident.email, identity_date(ident))
}

fn commit_contents(intent: &CommitIntent, tree: &str, parent: Option<&str>) -> String {
    let parent = parent.map_or_else(String::new, |oid| format!("parent {oid}\n"));
    format!(
        "tree {tree}\n{parent}author {}\ncommitter {}\n\n{}",
        identity(&intent.author),
        identity(&intent.committer),
        intent.message
    )
}

struct CommitGit<'a> {
    provider: &'a GitVcsProvider,
    intent: &'a CommitIntent,
    index: Option<&'a Path>,
}

pub(super) fn git_path(path: &Path) -> std::borrow::Cow<'_, str> {
    let spelling = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(rest) = spelling.strip_prefix(r"\\?\UNC\") {
            return format!("//{}", rest.replace('\\', "/")).into();
        }
        spelling
            .strip_prefix(r"\\?\")
            .unwrap_or(&spelling)
            .replace('\\', "/")
            .into()
    }
    #[cfg(not(windows))]
    spelling
}

impl CommitGit<'_> {
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(self.provider.worktree_root())
            .env_remove("GIT_COMMON_DIR")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
            .env_remove("GIT_NAMESPACE")
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_DIR", git_path(&self.provider.git_dir).as_ref())
            .env(
                "GIT_WORK_TREE",
                git_path(self.provider.worktree_root()).as_ref(),
            )
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", ":")
            .env("GIT_AUTHOR_NAME", &self.intent.author.name)
            .env("GIT_AUTHOR_EMAIL", &self.intent.author.email)
            .env(
                "GIT_AUTHOR_DATE",
                format!("@{}", identity_date(&self.intent.author)),
            )
            .env("GIT_COMMITTER_NAME", &self.intent.committer.name)
            .env("GIT_COMMITTER_EMAIL", &self.intent.committer.email)
            .env(
                "GIT_COMMITTER_DATE",
                format!("@{}", identity_date(&self.intent.committer)),
            )
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        if let Some(index) = self.index {
            cmd.env("GIT_INDEX_FILE", git_path(index).as_ref());
        }
        cmd
    }

    fn run(&self, args: &[&str], input: Option<&[u8]>) -> Result<Output, CommitOutcome> {
        let mut cmd = self.command(args);
        if let Some(input) = input {
            let mut child = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|_| BACKEND)?;
            let wrote = child.stdin.take().ok_or(BACKEND)?.write_all(input);
            let output = child.wait_with_output().map_err(|_| BACKEND)?;
            wrote.map_err(|_| BACKEND)?;
            Ok(output)
        } else {
            cmd.output().map_err(|_| BACKEND)
        }
    }

    fn success(&self, args: &[&str], input: Option<&[u8]>) -> Result<String, CommitOutcome> {
        let output = self.run(args, input)?;
        if !output.status.success() {
            return Err(BACKEND);
        }
        String::from_utf8(output.stdout)
            .map(|x| x.trim_end().to_owned())
            .map_err(|_| BACKEND)
    }

    fn oid(&self, args: &[&str], input: Option<&[u8]>) -> Result<String, CommitOutcome> {
        let value = self.success(args, input)?;
        if is_hex_oid(&value, self.provider.object_format) {
            Ok(value)
        } else {
            Err(BACKEND)
        }
    }

    fn check_branch(&self, branch: &str) -> Result<(), CommitOutcome> {
        let symref = self.run(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"], None)?;
        match symref.status.code() {
            Some(0) if symref.stdout.strip_suffix(b"\n") == Some(branch.as_bytes()) => Ok(()),
            Some(0 | 1) => Err(CommitOutcome::HeadMoved),
            _ => Err(BACKEND),
        }
    }

    fn head(&self, branch: &str) -> Result<Option<String>, CommitOutcome> {
        self.check_branch(branch)?;
        match self
            .run(&["show-ref", "--exists", branch], None)?
            .status
            .code()
        {
            Some(0) => self
                .oid(&["show-ref", "--verify", "--hash", branch], None)
                .map(Some),
            Some(2) => Ok(None),
            _ => Err(BACKEND),
        }
    }

    fn hook(&self, hook: CommitHook, extra: &[&str]) -> Result<(), CommitOutcome> {
        let name = match hook {
            CommitHook::PreCommit => "pre-commit",
            CommitHook::PrepareCommitMsg => "prepare-commit-msg",
            CommitHook::CommitMsg => "commit-msg",
            CommitHook::PostCommit => "post-commit",
        };
        let mut args = vec!["hook", "run", "--ignore-missing", name];
        if !extra.is_empty() {
            args.push("--");
            args.extend(extra);
        }
        let status = self
            .command(&args)
            .stdout(Stdio::null())
            .status()
            .map_err(|_| BACKEND)?;
        if status.success() {
            Ok(())
        } else {
            Err(CommitOutcome::HookFailed(hook))
        }
    }
}

struct IndexLock(PathBuf);

impl IndexLock {
    fn acquire(git_dir: &Path) -> Result<Self, CommitOutcome> {
        let path = git_dir.join("index.lock");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| BACKEND)?;
        Ok(Self(path))
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(git_dir: &Path) -> Result<Self, CommitOutcome> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // Unpublished messages are private even in a shared repository.
        let dir = fs::DirBuilder::new();
        #[cfg(unix)]
        let dir = {
            use std::os::unix::fs::DirBuilderExt;
            let mut dir = dir;
            dir.mode(0o700);
            dir
        };
        for _ in 0..16 {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = git_dir.join(format!("synvelis-commit-{}-{id}", std::process::id()));
            match dir.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(BACKEND),
            }
        }
        Err(BACKEND)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

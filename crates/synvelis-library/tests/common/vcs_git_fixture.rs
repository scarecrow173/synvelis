//! Local-worktree git fixture for the VCS-03 read-provider tests.
//!
//! Builds a plain (non-bare) repository entirely through the `git`
//! CLI — no remote, no network, no git-lfs binary. LFS objects are
//! laid down manually under `<repo>/.git/lfs/objects/<fanout>/<oid>`,
//! the same layout `git lfs` produces, so the provider's local LFS
//! read path is exercised without the tool.
//!
//! The fixture *may* mutate the repo (commits, branch moves, staging)
//! — those are test setup. The provider under test must never mutate;
//! the read-only oracle in `vcs03_git_provider.rs` proves it.

use std::fs;
use std::path::{Path, PathBuf};

use synvelis_library::{GitRemoteUrl, GitVcsConfig, GitVcsProvider};
use synvelis_project::vcs::{ProjectPath, VcsReadProvider};

use super::TempTree;
use super::git_fixture::{git, git_allow_fail, git_available, plain_path};

/// A built local git worktree fixture.
pub struct VcsGitFixture {
    /// Owns every path below.
    pub tmp: TempTree,
    /// The worktree root (repository toplevel).
    pub repo: PathBuf,
}

impl VcsGitFixture {
    /// A SHA-1-object-format repo, or `None` without git.
    pub fn new() -> Option<Self> {
        Self::build(&["--object-format=sha1"])
    }

    /// A SHA-256-object-format repo (`git init --object-format=sha256`).
    pub fn new_sha256() -> Option<Self> {
        Self::build(&["--object-format=sha256"])
    }

    fn build(extra_init: &[&str]) -> Option<Self> {
        if !git_available() {
            return None;
        }
        let tmp = TempTree::new("vcsgit");
        let repo = tmp.join("repo");
        fs::create_dir_all(&repo).expect("repo dir");

        let mut init = vec!["init", "--initial-branch=main"];
        init.extend_from_slice(extra_init);
        git(&repo, &init);
        git(&repo, &["config", "user.email", "fixture@test"]);
        git(&repo, &["config", "user.name", "fixture"]);
        git(&repo, &["config", "commit.gpgsign", "false"]);
        git(&repo, &["config", "core.autocrlf", "false"]);
        // Neutralize ambient git-lfs exactly like the ALIB-04
        // fixture: pointer blobs must commit verbatim and no
        // git-lfs binary may be required.
        git(&repo, &["config", "filter.lfs.clean", "cat"]);
        git(&repo, &["config", "filter.lfs.smudge", "cat"]);
        git(&repo, &["config", "filter.lfs.process", ""]);
        git(&repo, &["config", "filter.lfs.required", "false"]);
        let no_hooks = tmp.join("no-hooks");
        fs::create_dir_all(&no_hooks).expect("no-hooks dir");
        let hooks_path = plain_path(&no_hooks).to_string_lossy().replace('\\', "/");
        git(&repo, &["config", "core.hooksPath", hooks_path.as_str()]);

        Some(Self { tmp, repo })
    }

    /// The worktree root.
    pub fn path(&self) -> &Path {
        &self.repo
    }

    /// Writes `rel` (with parent dirs) holding `bytes`.
    pub fn write(&self, rel: impl AsRef<Path>, bytes: &[u8]) {
        let path = self.repo.join(rel.as_ref());
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent dirs");
        }
        fs::write(&path, bytes).expect("fixture write");
    }

    /// Atomically replaces `rel` with `bytes` through a sibling temporary file.
    pub fn write_atomic(&self, rel: impl AsRef<Path>, bytes: &[u8]) {
        let path = self.repo.join(rel.as_ref());
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent dirs");
        }
        let name = path.file_name().expect("file name").to_string_lossy();
        let temporary = path.with_file_name(format!(".{name}.synvelis-write-tmp"));
        fs::write(&temporary, bytes).expect("fixture atomic write");
        fs::rename(&temporary, &path).expect("fixture atomic rename");
    }

    /// Creates `rel` as a logically zero-filled file of `len` bytes.
    pub fn write_sparse(&self, rel: impl AsRef<Path>, len: u64) {
        let path = self.repo.join(rel.as_ref());
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent dirs");
        }
        let file = fs::File::create(&path).expect("fixture sparse write");
        file.set_len(len).expect("fixture sparse length");
    }

    /// Removes `rel` from the worktree.
    pub fn remove(&self, rel: impl AsRef<Path>) {
        fs::remove_file(self.repo.join(rel.as_ref())).expect("fixture remove");
    }

    /// Runs `git <args>` in the worktree; panics on failure.
    pub fn git(&self, args: &[&str]) -> String {
        git(&self.repo, args)
    }

    /// Runs `git <args>` allowing failure.
    pub fn git_allow_fail(&self, args: &[&str]) -> std::process::Output {
        git_allow_fail(&self.repo, args)
    }

    /// `git rev-parse HEAD`.
    pub fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    /// Stages `rel` (`git add -- <rel>`).
    pub fn stage(&self, rel: &str) {
        self.git(&["add", "--", rel]);
    }

    /// `git add -A` + commit; returns the new HEAD sha.
    pub fn commit_all(&self, msg: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-m", msg]);
        self.head()
    }

    /// The repo's git common dir (`.git` for a normal worktree).
    pub fn git_common(&self) -> PathBuf {
        self.repo.join(".git")
    }

    /// Installs an executable shell hook in the fixture's isolated hook directory.
    pub fn hook(&self, name: &str, body: &str) {
        install_hook(&self.tmp.join("no-hooks").join(name), body);
    }

    /// Creates a sibling bare remote, using a real file URL and isolated hooks.
    pub fn bare_remote(&self, name: &str) -> PathBuf {
        let remote = self.tmp.join(name);
        fs::create_dir(&remote).expect("bare remote dir");
        let format = format!(
            "--object-format={}",
            self.git(&["rev-parse", "--show-object-format"])
        );
        git(
            &remote,
            &["init", "--bare", "--initial-branch=main", &format],
        );
        let hooks = plain_path(&remote.join("hooks"))
            .to_string_lossy()
            .replace('\\', "/");
        git(&remote, &["config", "core.hooksPath", &hooks]);
        let url = GitRemoteUrl::parse(remote.to_str().unwrap()).expect("file URL");
        self.git(&["remote", "add", name, url.as_str()]);
        self.git(&[
            "push",
            "--no-verify",
            name,
            "refs/heads/main:refs/heads/main",
        ]);
        remote
    }

    /// Lays down a local LFS object for `oid` (64-hex sha256) with
    /// `content` — `<git-common>/lfs/objects/<a>/<b>/<oid>`.
    pub fn write_lfs_object(&self, oid: &str, content: &[u8]) {
        assert_eq!(oid.len(), 64, "lfs oid must be sha256 hex");
        let dir = self
            .git_common()
            .join("lfs")
            .join("objects")
            .join(&oid[..2])
            .join(&oid[2..4]);
        fs::create_dir_all(&dir).expect("lfs dir");
        fs::write(dir.join(oid), content).expect("lfs object");
    }

    /// An LFS pointer text naming `oid`/`size`.
    pub fn lfs_pointer(oid: &str, size: usize) -> String {
        format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize {size}\n")
    }

    /// A provider bound to `project_root` (default `"proj"`).
    pub fn provider(&self) -> GitVcsProvider {
        self.provider_at("proj")
    }

    /// A provider bound to an explicit repository-relative
    /// `project_root`.
    pub fn provider_at(&self, project_root: &str) -> GitVcsProvider {
        Self::open_at(&self.repo, project_root)
    }

    /// Binds the same fixture provider to a linked worktree or reopened repository.
    pub fn open_at(root: &Path, project_root: &str) -> GitVcsProvider {
        GitVcsProvider::open(&GitVcsConfig {
            root: plain_path(root),
            project_root: Some(project_root.to_owned()),
            blob_root: None,
            max_blob_bytes: 64 * 1024 * 1024,
            max_history_page: 100,
        })
        .expect("fixture provider")
    }

    /// The `repository_id` a provider bound here reports.
    pub fn repository_id(&self) -> String {
        let info = <GitVcsProvider as VcsReadProvider>::detect_workspace(
            &ProjectPath::new(plain_path(&self.repo).to_string_lossy().into_owned()).expect("path"),
        )
        .expect("detect");
        info.repository_id
    }
}

/// Installs a receiver hook in a bare fixture.
pub fn bare_hook(remote: &Path, name: &str, body: &str) {
    install_hook(&remote.join("hooks").join(name), body);
}

fn install_hook(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\nset -eu\n{body}\n")).expect("write hook");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("make executable");
    }
}

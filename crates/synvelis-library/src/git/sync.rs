//! File-transport sync. Git's receive-pack transaction checks the exact old OID.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use synvelis_project::vcs::VcsCancel;
use synvelis_project::vcs::write::{
    SyncIntent, SyncOutcome, SyncPreview, SyncReceipt, SyncRecheck, SyncRelation, SyncRequest,
    SyncTracking,
};

use super::objects::{GitRunner, classify_failure};
use super::vcs::is_hex_oid;
use super::{GitRemoteScheme, GitRemoteUrl, GitVcsProvider};
use crate::context::ProviderContext;
use crate::error::ProviderErrorKind;

const TIME_LIMIT: Duration = Duration::from_secs(60);
const TEXT_LIMIT: usize = 8192;
const PACK_LIMIT: usize = 64 * 1024 * 1024;

struct SyncGit<'a> {
    provider: &'a GitVcsProvider,
    cx: ProviderContext,
}

struct Endpoint {
    path: PathBuf,
    binding: String,
}

impl<'a> SyncGit<'a> {
    fn new(provider: &'a GitVcsProvider, cancel: &VcsCancel) -> Self {
        let mut cx = provider.cx(Some(cancel));
        cx.limits.deadline = Some(Instant::now() + TIME_LIMIT);
        Self { provider, cx }
    }

    fn run(
        &self,
        remote: Option<&Path>,
        args: &[&str],
        input: Option<Vec<u8>>,
        limit: usize,
    ) -> Result<Output, SyncOutcome> {
        let mut command = vec!["--no-replace-objects", "--no-lazy-fetch"];
        if remote.is_some() {
            command.push("--git-dir=.");
        }
        command.extend_from_slice(args);
        self.runner()
            .run_sync(
                remote.unwrap_or_else(|| self.provider.worktree_root()),
                &command,
                input,
                limit,
                &self.cx,
            )
            .map_err(|e| match e.kind() {
                ProviderErrorKind::BudgetExceeded
                    if self
                        .cx
                        .limits
                        .deadline
                        .is_some_and(|limit| Instant::now() >= limit) =>
                {
                    SyncOutcome::Timeout
                }
                kind => map_kind(kind),
            })
    }

    fn runner(&self) -> &GitRunner {
        &self.provider.runner
    }

    fn text(&self, remote: Option<&Path>, args: &[&str]) -> Result<String, SyncOutcome> {
        let output = self.run(remote, args, None, TEXT_LIMIT)?;
        String::from_utf8(checked(output)?).map_err(|_| SyncOutcome::Unavailable)
    }

    fn endpoint(&self, request: &SyncRequest) -> Result<Endpoint, SyncOutcome> {
        request.validate(self.provider.object_format)?;
        let ref_check = self.run(
            None,
            &["check-ref-format", &request.branch],
            None,
            TEXT_LIMIT,
        )?;
        if !ref_check.status.success() {
            return Err(SyncOutcome::InvalidRequest);
        }
        let fetch = self.text(None, &["remote", "get-url", "--all", "--", &request.remote])?;
        let push = self.text(
            None,
            &[
                "remote",
                "get-url",
                "--push",
                "--all",
                "--",
                &request.remote,
            ],
        )?;
        let path = self.resolve_path(&fetch)?;
        if self.resolve_path(&push)? != path || path == self.provider.git_common {
            return Err(SyncOutcome::Unsupported);
        }
        let shape = self.text(
            Some(&path),
            &["rev-parse", "--is-bare-repository", "--show-object-format"],
        )?;
        if !shape.lines().eq(["true", self.object_format_name()]) {
            return Err(SyncOutcome::Unsupported);
        }
        let spelling = path.to_str().ok_or(SyncOutcome::Unsupported)?;
        let binding = format!(
            "{:x}",
            Sha256::new()
                .chain_update(&self.provider.repository_id)
                .chain_update([0])
                .chain_update(spelling)
                .finalize()
        );
        Ok(Endpoint { path, binding })
    }

    fn resolve_path(&self, output: &str) -> Result<PathBuf, SyncOutcome> {
        let text = output
            .lines()
            .next()
            .filter(|line| !line.is_empty() && line.trim() == *line && !line.contains('\0'))
            .ok_or(SyncOutcome::Unsupported)?;
        if output.lines().count() != 1 {
            return Err(SyncOutcome::Unsupported);
        }
        let raw = Path::new(text);
        let path = if raw.is_absolute() {
            raw.to_path_buf()
        } else if let Some(rest) = text.strip_prefix("file://") {
            // Local, absolute file URLs only; no credential, authority, query or fragment.
            if !rest.starts_with('/') || rest.contains(['?', '#', '@']) {
                return Err(SyncOutcome::Unsupported);
            }
            GitRemoteUrl::parse(text)
                .ok()
                .and_then(|url| url.local_path().map(Path::to_path_buf))
                .filter(|path| path.is_absolute())
                .ok_or(SyncOutcome::Unsupported)?
        } else if text.contains(':') {
            return Err(SyncOutcome::Unsupported);
        } else {
            self.provider.worktree_root().join(raw)
        };
        let path = path.canonicalize().map_err(|error| match error.kind() {
            ErrorKind::PermissionDenied => SyncOutcome::PermissionDenied,
            ErrorKind::NotFound => SyncOutcome::Offline,
            _ => SyncOutcome::Unavailable,
        })?;
        if !path.is_dir() {
            return Err(SyncOutcome::Unsupported);
        }
        Ok(path)
    }

    fn object_format_name(&self) -> &'static str {
        if self.provider.object_format.oid_len() == 64 {
            "sha256"
        } else {
            "sha1"
        }
    }

    fn observe_ref(
        &self,
        remote: Option<&Path>,
        branch: &str,
    ) -> Result<Option<String>, SyncOutcome> {
        let refs = self.text(
            remote,
            &[
                "for-each-ref",
                "--format=%(refname)%09%(objectname)%09%(symref)",
                "--",
                branch,
            ],
        )?;
        for line in refs.lines() {
            let Some((name, rest)) = line.split_once('\t') else {
                return Err(SyncOutcome::Unavailable);
            };
            if name != branch {
                continue;
            }
            let (oid, symref) = rest.split_once('\t').ok_or(SyncOutcome::Unavailable)?;
            if !symref.is_empty() || !is_hex_oid(oid, self.provider.object_format) {
                return Err(SyncOutcome::Unsupported);
            }
            return Ok(Some(oid.to_owned()));
        }
        Ok(None)
    }

    fn tracking(&self, request: &SyncRequest) -> SyncTracking {
        let branch = request
            .branch
            .strip_prefix("refs/heads/")
            .expect("validated branch");
        let tracking = format!("refs/remotes/{}/{branch}", request.remote);
        match self.observe_ref(None, &tracking) {
            Ok(Some(oid)) => SyncTracking::Present(oid),
            Ok(None) => SyncTracking::Absent,
            Err(_) => SyncTracking::Unavailable,
        }
    }

    fn require_complete(&self, endpoint: &Endpoint) -> Result<(), SyncOutcome> {
        for (repo, git_dir) in [
            (None, self.provider.git_common.as_path()),
            (Some(endpoint.path.as_path()), endpoint.path.as_path()),
        ] {
            if self
                .text(repo, &["rev-parse", "--is-shallow-repository"])?
                .trim()
                != "false"
            {
                return Err(SyncOutcome::Unsupported);
            }
            match fs::symlink_metadata(git_dir.join("info/grafts")) {
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                    return Err(SyncOutcome::PermissionDenied);
                }
                _ => return Err(SyncOutcome::Unsupported),
            }
        }
        Ok(())
    }

    fn has_commit(&self, remote: Option<&Path>, oid: &str) -> Result<bool, SyncOutcome> {
        let output = self.run(
            remote,
            &["cat-file", "--batch-check=%(objectname) %(objecttype)"],
            Some(format!("{oid}\n").into_bytes()),
            TEXT_LIMIT,
        )?;
        Ok(checked(output)? == format!("{oid} commit\n").as_bytes())
    }

    fn is_ancestor(
        &self,
        remote: Option<&Path>,
        ancestor: &str,
        tip: &str,
    ) -> Result<bool, SyncOutcome> {
        if !self.has_commit(remote, ancestor)? {
            return Ok(false);
        }
        let output = self.run(
            remote,
            &["merge-base", "--is-ancestor", ancestor, tip],
            None,
            TEXT_LIMIT,
        )?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(failure(&output, GitRemoteScheme::File)),
        }
    }

    fn compare(
        &self,
        endpoint: &Endpoint,
        remote_oid: &str,
        local_oid: &str,
    ) -> Result<SyncRelation, SyncOutcome> {
        self.require_complete(endpoint)?;
        let remote = Some(endpoint.path.as_path());
        if !self.has_commit(None, local_oid)? {
            return Err(SyncOutcome::InvalidRequest);
        }
        if !self.has_commit(remote, remote_oid)? {
            return Err(SyncOutcome::Unavailable);
        }
        // Each complete repository already has all ancestors of its own tip.
        // Check one direction in each object store, without fetching into either.
        if local_oid == remote_oid {
            Ok(SyncRelation::UpToDate)
        } else if self.is_ancestor(None, remote_oid, local_oid)? {
            Ok(SyncRelation::Ahead)
        } else if self.is_ancestor(remote, local_oid, remote_oid)? {
            Ok(SyncRelation::Behind)
        } else {
            Ok(SyncRelation::Diverged)
        }
    }
}

pub(super) fn preview(
    provider: &GitVcsProvider,
    request: &SyncRequest,
    cancel: &VcsCancel,
) -> Result<SyncPreview, SyncOutcome> {
    let git = SyncGit::new(provider, cancel);
    let endpoint = git.endpoint(request)?;
    let remote_oid = git
        .observe_ref(Some(&endpoint.path), &request.branch)?
        .ok_or(SyncOutcome::MissingRemoteBranch)?;
    let mut request = request.clone();
    request.local_oid.make_ascii_lowercase();
    let relation = git.compare(&endpoint, &remote_oid, &request.local_oid)?;
    let tracking = git.tracking(&request);
    Ok(SyncPreview::new(
        request,
        remote_oid,
        relation,
        tracking,
        endpoint.binding,
    ))
}

pub(super) fn push(
    provider: &GitVcsProvider,
    intent: SyncIntent,
    cancel: &VcsCancel,
) -> SyncReceipt {
    let git = SyncGit::new(provider, cancel);
    let result = push_once(&git, intent.preview());
    let mut receipt = result.unwrap_or_else(SyncReceipt::new);
    if receipt.outcome == SyncOutcome::UnknownOutcome {
        receipt.recheck = Some(intent.into_recheck());
    }
    receipt
}

fn push_once(git: &SyncGit<'_>, preview: &SyncPreview) -> Result<SyncReceipt, SyncOutcome> {
    let request = preview.request();
    let endpoint = bound_endpoint(git, preview)?;
    let remote = Some(endpoint.path.as_path());
    let observed = git.observe_ref(remote, &request.branch)?;
    let expected = preview.expected_remote_oid();
    let local = request.local_oid.to_ascii_lowercase();
    if observed.as_deref() != Some(expected) {
        return Ok(receipt(git, request, SyncOutcome::RemoteChanged, observed));
    }
    match git.compare(&endpoint, expected, &local)? {
        SyncRelation::Behind | SyncRelation::Diverged => {
            return Ok(receipt(
                git,
                request,
                SyncOutcome::RejectedNonFastForward,
                observed,
            ));
        }
        SyncRelation::UpToDate => {
            return Ok(receipt(git, request, SyncOutcome::UpToDate, observed));
        }
        SyncRelation::Ahead => {}
    }

    // A proc-receive hook replaces Git's ordinary ref transaction.
    let routing = git.run(
        remote,
        &["config", "--get-all", "receive.procReceiveRefs"],
        None,
        TEXT_LIMIT,
    )?;
    match routing.status.code() {
        Some(1) => {}
        Some(0) => return Err(SyncOutcome::Unsupported),
        _ => return Err(failure(&routing, GitRemoteScheme::File)),
    }

    // This is a single existing-branch update. Unlike porcelain push, the
    // wire command can pin the old OID independently of server advertisement.
    let command = format!(
        "{expected} {local} {}\0 report-status object-format={}\n",
        request.branch,
        git.object_format_name()
    );
    let mut input = format!("{:04x}{command}0000", command.len() + 4).into_bytes();
    let revisions = format!("{local}\n^{expected}\n").into_bytes();
    let pack = git.run(
        None,
        &["pack-objects", "--stdout", "--revs"],
        Some(revisions),
        PACK_LIMIT,
    )?;
    input.extend(checked(pack)?);
    git.cx.check_interrupts().map_err(|e| {
        if e.kind() == ProviderErrorKind::Cancelled {
            SyncOutcome::Cancelled
        } else {
            SyncOutcome::Timeout
        }
    })?;
    let result = git.run(
        remote,
        &[
            "-c",
            "receive.denyNonFastForwards=true",
            "receive-pack",
            "--stateless-rpc",
            ".",
        ],
        Some(input),
        TEXT_LIMIT,
    );
    let Ok(output) = result else {
        return Err(SyncOutcome::UnknownOutcome);
    };
    match receive_report(&output.stdout, &request.branch) {
        Some(true) if output.status.success() => {
            Ok(receipt(git, request, SyncOutcome::Pushed, Some(local)))
        }
        Some(false) => {
            let current = git.observe_ref(remote, &request.branch);
            let outcome = match &current {
                Ok(oid) if oid.as_deref() != Some(expected) => SyncOutcome::RemoteChanged,
                _ if failure(&output, GitRemoteScheme::File) == SyncOutcome::PermissionDenied => {
                    SyncOutcome::PermissionDenied
                }
                _ => SyncOutcome::Rejected,
            };
            Ok(receipt(git, request, outcome, current.ok().flatten()))
        }
        _ => Err(SyncOutcome::UnknownOutcome),
    }
}

pub(super) fn reconcile(
    provider: &GitVcsProvider,
    recheck: &SyncRecheck,
    cancel: &VcsCancel,
) -> SyncReceipt {
    let git = SyncGit::new(provider, cancel);
    let preview = recheck.preview();
    let request = preview.request();
    let result = bound_endpoint(&git, preview)
        .and_then(|endpoint| git.observe_ref(Some(&endpoint.path), &request.branch));
    match result {
        Ok(observed) => {
            let outcome = match observed.as_deref() {
                Some(oid) if oid.eq_ignore_ascii_case(&request.local_oid) => {
                    SyncOutcome::RemoteAtTarget
                }
                Some(oid) if oid == preview.expected_remote_oid() => SyncOutcome::RemoteAtExpected,
                _ => SyncOutcome::RemoteAtOther,
            };
            receipt(&git, request, outcome, observed)
        }
        Err(error) => SyncReceipt::new(error),
    }
}

fn bound_endpoint(git: &SyncGit<'_>, preview: &SyncPreview) -> Result<Endpoint, SyncOutcome> {
    let endpoint = git.endpoint(preview.request())?;
    if endpoint.binding != preview.binding() {
        return Err(SyncOutcome::RemoteChanged);
    }
    Ok(endpoint)
}

fn receipt(
    git: &SyncGit<'_>,
    request: &SyncRequest,
    outcome: SyncOutcome,
    remote_oid: Option<String>,
) -> SyncReceipt {
    SyncReceipt {
        outcome,
        remote_oid,
        tracking: git.tracking(request),
        recheck: None,
    }
}

fn checked(output: Output) -> Result<Vec<u8>, SyncOutcome> {
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(failure(&output, GitRemoteScheme::File))
    }
}

fn failure(output: &Output, transport: GitRemoteScheme) -> SyncOutcome {
    let stderr = String::from_utf8_lossy(&output.stderr);
    classify_sync_failure(&stderr, output.status.code(), transport)
}

fn classify_sync_failure(
    stderr: &str,
    code: Option<i32>,
    transport: GitRemoteScheme,
) -> SyncOutcome {
    let error = classify_failure(stderr, code, transport);
    if transport == GitRemoteScheme::File && error.kind() == ProviderErrorKind::AuthExpired {
        return SyncOutcome::PermissionDenied;
    }
    map_kind(error.kind())
}

fn map_kind(kind: ProviderErrorKind) -> SyncOutcome {
    match kind {
        ProviderErrorKind::AuthExpired => SyncOutcome::AuthFailed,
        ProviderErrorKind::PermissionDenied => SyncOutcome::PermissionDenied,
        ProviderErrorKind::Offline => SyncOutcome::Offline,
        ProviderErrorKind::BudgetExceeded => SyncOutcome::BudgetExceeded,
        ProviderErrorKind::Cancelled => SyncOutcome::Cancelled,
        ProviderErrorKind::UnsupportedCapability => SyncOutcome::Unsupported,
        _ => SyncOutcome::Unavailable,
    }
}

fn packet<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    let header = std::str::from_utf8(input.get(..4)?).ok()?;
    let len = usize::from_str_radix(header, 16).ok()?;
    if len < 4 {
        return None;
    }
    let payload = input.get(4..len)?;
    *input = input.get(len..)?;
    Some(payload.strip_suffix(b"\n").unwrap_or(payload))
}

fn receive_report(mut input: &[u8], branch: &str) -> Option<bool> {
    let unpack = packet(&mut input)?.strip_prefix(b"unpack ")?;
    let status = packet(&mut input)?;
    if input != b"0000" {
        return None;
    }
    if unpack == b"ok" && status.strip_prefix(b"ok ") == Some(branch.as_bytes()) {
        return Some(true);
    }
    let failed_branch = status.strip_prefix(b"ng ")?.split(|b| *b == b' ').next()?;
    (failed_branch == branch.as_bytes()).then_some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vcsw_sync_05_injected_transport_failures_are_typed_without_raw_detail() {
        for (stderr, transport, expected) in [
            (
                "fatal: Authentication failed for 'https://user:synthetic-757-secret@fixture'",
                GitRemoteScheme::Https,
                SyncOutcome::AuthFailed,
            ),
            (
                "fatal: synthetic-757-secret: Permission denied",
                GitRemoteScheme::File,
                SyncOutcome::PermissionDenied,
            ),
            (
                "fatal: Could not resolve host: synthetic-757-secret",
                GitRemoteScheme::Https,
                SyncOutcome::Offline,
            ),
        ] {
            let receipt = SyncReceipt::new(classify_sync_failure(stderr, Some(128), transport));
            assert_eq!(receipt.outcome, expected);
            assert!(!format!("{receipt:?}").contains("synthetic-757-secret"));
        }
    }
}

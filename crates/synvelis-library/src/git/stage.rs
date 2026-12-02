//! Explicit staging. The only real-index write is the final lock-file rename.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};
use synvelis_project::vcs::write::{
    StageBoundary, StageOutcome, StagePathOutcome, StagePathResult, StagePlanIntent, StageReceipt,
    StageRecovery, StageViolation,
};
use synvelis_project::vcs::{VcsCancel, WorkingStatusEntry};
use synvelis_project::{IndexGeneration, ProjectRevision};

use super::GitVcsProvider;
use super::commit::git_path;
use super::objects::GitRunner;
use super::vcs::{LS_FILES_MAX_BYTES, index_generation_for_listing, is_hex_oid, parse_status_z};
use super::write::{empty_receipt, head_matches, is_link, under_scope};

const LFS_MAGIC: &[u8] = b"version https://git-lfs.github.com/spec/v1";
const LEGACY_LFS_MAGIC: &[u8] = b"version https://hawser.github.com/spec/v1";
const INDEX_LIMIT: u64 = LS_FILES_MAX_BYTES;

pub(super) struct CompletedStage {
    intent: StagePlanIntent,
    index_digest: [u8; 32],
    receipt: StageReceipt,
}

#[derive(Clone, Copy)]
enum Stop {
    Cancelled(StageBoundary),
    Rejected(StageViolation),
    Unsupported(StageViolation),
    Failed(StageViolation),
}

impl Stop {
    fn record(self, receipt: &mut StageReceipt) {
        let (outcome, violation) = match self {
            Self::Cancelled(at) => (StageOutcome::Cancelled(at), None),
            Self::Rejected(v) => (StageOutcome::Rejected, Some(v)),
            Self::Unsupported(v) => (StageOutcome::Unsupported, Some(v)),
            Self::Failed(v) => (StageOutcome::Failed, Some(v)),
        };
        receipt.outcome = outcome;
        receipt.violations.extend(violation);
    }
}

const UNKNOWN: Stop = Stop::Unsupported(StageViolation::IncompleteObservation);
const EXTERNAL: Stop = Stop::Rejected(StageViolation::ExternalChange);
const BACKEND: Stop = Stop::Failed(StageViolation::BackendFailure);

pub(super) fn apply(
    provider: &GitVcsProvider,
    intent: &StagePlanIntent,
    revision: ProjectRevision,
    cancel: &VcsCancel,
) -> StageReceipt {
    let mut receipt = empty_receipt();
    if let Err(stop) = apply_inner(provider, intent, revision, cancel, &mut receipt) {
        stop.record(&mut receipt);
        discard_candidates(&mut receipt);
    }
    receipt
}

fn apply_inner(
    provider: &GitVcsProvider,
    intent: &StagePlanIntent,
    revision: ProjectRevision,
    cancel: &VcsCancel,
    receipt: &mut StageReceipt,
) -> Result<(), Stop> {
    let mut git = StageGit {
        provider,
        cancel,
        overrides: Vec::new(),
    };
    git.boundary(StageBoundary::InitialStatus)?;
    intent
        .validate(revision, provider.object_format)
        .map_err(Stop::Rejected)?;
    if intent.scope.as_str() != provider.project_root() {
        return Err(Stop::Rejected(StageViolation::OutOfScope));
    }
    let mut replay = provider.stage_receipt.lock().map_err(|_| BACKEND)?;
    git.boundary(StageBoundary::InitialStatus)?;
    let head = git.head(StageBoundary::InitialStatus)?;
    if !head_matches(&intent.expected_head, Some(&head)) {
        return Err(EXTERNAL);
    }
    let index_path = provider.git_dir.join("index");
    let original = read_index(&index_path)?;
    if let Some(done) = replay.as_ref()
        && done.intent == *intent
    {
        if done.index_digest != digest(&original) {
            return Err(EXTERNAL);
        }
        git.boundary(StageBoundary::InitialStatus)?;
        *receipt = done.receipt.clone();
        return Ok(());
    }

    let preflight = Preflight::read(&mut git, intent, receipt)?;
    if matches!(
        receipt.outcome,
        StageOutcome::Rejected | StageOutcome::Unsupported
    ) {
        return Ok(());
    }
    git.boundary(StageBoundary::PrepareIndex)?;
    let mut lock = IndexLock::acquire(&provider.git_dir)?;
    if read_index(&index_path)? != original {
        return Err(EXTERNAL);
    }
    let scratch = Scratch::new(&provider.git_dir)?;
    let staged_index = scratch.0.join("index");
    let result = prepare_and_publish(
        &git,
        intent,
        receipt,
        &preflight,
        &original,
        &staged_index,
        &mut lock,
    );
    if let Err(stop) = result {
        stop.record(receipt);
        if matches!(receipt.outcome, StageOutcome::Failed)
            && receipt
                .paths
                .iter()
                .any(|p| p.outcome == StagePathOutcome::Candidate)
            && receipt
                .paths
                .iter()
                .any(|p| matches!(p.outcome, StagePathOutcome::Failed(_)))
        {
            receipt.outcome = StageOutcome::PartiallyStaged;
        }
        discard_candidates(receipt);
        if read_index(&index_path).is_ok_and(|current| current == original) {
            receipt.recovery = StageRecovery::Restored;
            receipt.after_index_generation = receipt.before_index_generation.clone();
        } else if !receipt.violations.contains(&StageViolation::ExternalChange) {
            receipt.violations.push(StageViolation::ExternalChange);
        }
    }
    let cleanup = scratch.cleanup();
    let release = lock.release();
    if cleanup.is_err() || release.is_err() {
        receipt.recovery = StageRecovery::Required;
        receipt.violations.push(StageViolation::BackendFailure);
    }
    if let Ok(index_digest) = result {
        *replay = Some(CompletedStage {
            intent: intent.clone(),
            index_digest,
            receipt: receipt.clone(),
        });
    }
    Ok(())
}

fn discard_candidates(receipt: &mut StageReceipt) {
    for result in &mut receipt.paths {
        if result.outcome == StagePathOutcome::Candidate {
            result.outcome = StagePathOutcome::Skipped;
        }
    }
}

struct Preflight {
    status: Vec<u8>,
    listing: Vec<u8>,
    inputs: Vec<Option<Input>>,
}

impl Preflight {
    fn read(
        git: &mut StageGit<'_>,
        intent: &StagePlanIntent,
        receipt: &mut StageReceipt,
    ) -> Result<Self, Stop> {
        use StageBoundary::{InitialStatus, StagedSnapshot};
        let generation = git.generation(None, InitialStatus)?;
        receipt.before_index_generation = Some(generation.clone());
        if generation != intent.expected_index_generation {
            return Err(EXTERNAL);
        }
        if !git
            .success(&["rev-parse", "--shared-index-path"], None, StagedSnapshot)?
            .trim_ascii()
            .is_empty()
        {
            return Err(UNKNOWN);
        }
        let flags = git.success(&["ls-files", "-v", "-z"], None, StagedSnapshot)?;
        if records(&flags).any(|r| r[0] == b'S' || r[0].is_ascii_lowercase()) {
            return Err(UNKNOWN);
        }
        let listing = git.listing(None, StagedSnapshot)?;
        let entries = entries(&listing)?;
        if entries.values().any(|entry| !entry.ends_with(b" 0")) {
            return Err(Stop::Rejected(StageViolation::ConflictedInput));
        }
        git.disable_filters()?;
        let status = git.status(InitialStatus)?;
        let changes = parse_status_z(&status);
        if records(&status).count() != changes.len() {
            return Err(UNKNOWN);
        }
        let selected: BTreeSet<_> = intent.paths.iter().map(|p| p.path.as_str()).collect();
        if changes.iter().any(|c| c.conflicted) {
            return Err(Stop::Rejected(StageViolation::ConflictedInput));
        }
        if changes.iter().any(|c| {
            (!c.untracked && c.index_change.is_some()) || !selected.contains(c.path.as_str())
        }) {
            receipt.violations.push(StageViolation::DirtyTree);
        }
        let mut inputs = Vec::with_capacity(intent.paths.len());
        for (selection_index, selected) in intent.paths.iter().enumerate() {
            let path = selected.path.as_str();
            let change = changes
                .binary_search_by(|entry| entry.path.as_str().cmp(path))
                .ok()
                .map(|i| &changes[i]);
            let (outcome, input) = git.classify(path, &entries, change)?;
            inputs.push(input);
            receipt.paths.push(StagePathResult {
                selection_index,
                outcome,
            });
        }
        receipt.outcome = if !receipt.violations.is_empty()
            || receipt
                .paths
                .iter()
                .any(|p| matches!(p.outcome, StagePathOutcome::Failed(_)))
        {
            StageOutcome::Rejected
        } else if receipt
            .paths
            .iter()
            .any(|p| matches!(p.outcome, StagePathOutcome::Unsupported(_)))
        {
            StageOutcome::Unsupported
        } else {
            StageOutcome::Planned
        };
        if receipt.outcome != StageOutcome::Planned {
            discard_candidates(receipt);
        }
        Ok(Self {
            status,
            listing,
            inputs,
        })
    }
}

fn external_change_observed(
    git: &StageGit<'_>,
    intent: &StagePlanIntent,
    before: &Preflight,
    original: &[u8],
) -> bool {
    use StageBoundary::PrepareIndex;
    if git
        .status(PrepareIndex)
        .is_ok_and(|status| status != before.status)
    {
        return true;
    }
    if git
        .head(PrepareIndex)
        .is_ok_and(|head| !head_matches(&intent.expected_head, Some(&head)))
    {
        return true;
    }
    if git
        .generation(None, PrepareIndex)
        .is_ok_and(|generation| generation != intent.expected_index_generation)
    {
        return true;
    }
    let real_index = git.provider.git_dir.join("index");
    if read_index(&real_index).is_ok_and(|current| current != original) {
        return true;
    }
    for (selected, previous) in intent.paths.iter().zip(&before.inputs) {
        let path = selected.path.as_str();
        if git.filter(path, PrepareIndex).ok().flatten().is_some() {
            return true;
        }
        if worktree_input(git.provider.worktree_root(), path)
            .ok()
            .as_ref()
            != Some(previous)
        {
            return true;
        }
    }
    false
}

fn prepare_and_publish(
    git: &StageGit<'_>,
    intent: &StagePlanIntent,
    receipt: &mut StageReceipt,
    before: &Preflight,
    original: &[u8],
    scratch_index: &Path,
    lock: &mut IndexLock,
) -> Result<[u8; 32], Stop> {
    use StageBoundary::{PrepareIndex, PublishIndex};
    let provider = git.provider;
    fs::write(scratch_index, original).map_err(|e| write_error(&e))?;
    let old = entries(&before.listing)?;
    let mut prepared = BTreeSet::new();
    let mut failed = false;
    for (selected, path_result) in intent.paths.iter().zip(&mut receipt.paths) {
        if path_result.outcome != StagePathOutcome::Candidate {
            continue;
        }
        let path = selected.path.as_str();
        let args = ["update-index", "--add", "--remove", "--", path];
        let output = git.run(&args, Some(scratch_index), PrepareIndex)?;
        if output.status.success() {
            prepared.insert(path.as_bytes());
        } else {
            git.failure(&args, &output, PrepareIndex);
            path_result.outcome = StagePathOutcome::Failed(StageViolation::BackendFailure);
            failed = true;
        }
    }
    if failed {
        if external_change_observed(git, intent, before, original) {
            return Err(EXTERNAL);
        }
        return Err(BACKEND);
    }
    let listing = git.listing(Some(scratch_index), PrepareIndex)?;
    let new = entries(&listing)?;
    verify_selection(&old, &new, &prepared)?;
    let changed = old != new;
    let generation = git.generation(Some(scratch_index), PrepareIndex)?;
    let real_index = provider.git_dir.join("index");
    let publish_bytes = if changed {
        let bytes = read_index(scratch_index)?;
        let permissions = fs::metadata(&real_index)
            .map_err(|e| write_error(&e))?
            .permissions();
        lock.prepare(&bytes, permissions)?;
        Some(bytes)
    } else {
        None
    };

    git.boundary(PublishIndex)?;
    if git.status(PublishIndex)? != before.status
        || !head_matches(&intent.expected_head, Some(&git.head(PublishIndex)?))
        || git.generation(None, PublishIndex)? != intent.expected_index_generation
    {
        return Err(EXTERNAL);
    }
    for (selected, previous) in intent.paths.iter().zip(&before.inputs) {
        let path = selected.path.as_str();
        if git.filter(path, PublishIndex)?.is_some()
            || worktree_input(provider.worktree_root(), path).ok().as_ref() != Some(previous)
        {
            return Err(EXTERNAL);
        }
        if prepared.contains(path.as_bytes()) {
            let indexed = new.get(path.as_bytes());
            if previous.is_some() {
                let attribute_path = format!("--path={path}");
                let output = git.success(
                    &["hash-object", &attribute_path, "--", path],
                    None,
                    PublishIndex,
                )?;
                if indexed.and_then(|entry| entry_oid(entry)) != Some(output.trim_ascii()) {
                    return Err(EXTERNAL);
                }
            } else if indexed.is_some() {
                return Err(EXTERNAL);
            }
        }
    }
    if !head_matches(&intent.expected_head, Some(&git.head(PublishIndex)?))
        || read_index(&real_index)? != original
    {
        return Err(EXTERNAL);
    }
    git.boundary(PublishIndex)?;
    if publish_bytes.is_some() {
        lock.publish(&real_index)?;
    }

    // No cancellable observation after the commit point: these are the bytes we published.
    for (selected, path_result) in intent.paths.iter().zip(&mut receipt.paths) {
        let path = selected.path.as_str().as_bytes();
        path_result.outcome = if old.get(path) == new.get(path) {
            StagePathOutcome::Skipped
        } else {
            StagePathOutcome::Staged
        };
    }
    receipt.outcome = StageOutcome::Staged;
    receipt.after_index_generation = Some(generation);
    Ok(digest(publish_bytes.as_deref().unwrap_or(original)))
}

fn verify_selection(
    old: &IndexEntries<'_>,
    new: &IndexEntries<'_>,
    prepared: &BTreeSet<&[u8]>,
) -> Result<(), Stop> {
    if old
        .keys()
        .chain(new.keys())
        .any(|path| old.get(path) != new.get(path) && !prepared.contains(path))
        || prepared.iter().any(|path| {
            new.get(path)
                .is_some_and(|entry| !regular_entry(entry) || !entry.ends_with(b" 0"))
        })
    {
        return Err(EXTERNAL);
    }
    Ok(())
}

struct StageGit<'a> {
    provider: &'a GitVcsProvider,
    cancel: &'a VcsCancel,
    overrides: Vec<String>,
}

#[cfg(debug_assertions)]
fn push_path_redactions(redactions: &mut Vec<String>, path: &Path) {
    for value in [
        path.to_string_lossy().into_owned(),
        git_path(path).into_owned(),
    ] {
        if value.len() > 1 && !redactions.contains(&value) {
            redactions.push(value);
        }
    }
}

#[cfg(debug_assertions)]
fn sanitized_git_stderr(stderr: &[u8], args: &[&str], provider: &GitVcsProvider) -> String {
    let mut text = String::from_utf8_lossy(stderr).replace('\0', "\\0");
    let mut redactions = Vec::new();
    let mut positional = false;
    for arg in args {
        if *arg == "--" {
            positional = true;
            continue;
        }
        if positional && !arg.is_empty() {
            redactions.push((*arg).to_owned());
        }
        if let Some(path) = arg.strip_prefix("--path=") {
            redactions.push(path.to_owned());
        }
    }
    push_path_redactions(&mut redactions, provider.worktree_root());
    push_path_redactions(&mut redactions, &provider.git_dir);
    redactions.sort_unstable_by_key(|redaction| std::cmp::Reverse(redaction.len()));
    for redaction in redactions {
        if !redaction.is_empty() {
            text = text.replace(&redaction, "<redacted-path>");
        }
    }
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(4)
        .map(|line| line.chars().take(240).collect::<String>())
        .collect::<Vec<_>>()
        .join(" | ")
}

impl StageGit<'_> {
    fn failure(&self, args: &[&str], output: &Output, at: StageBoundary) {
        #[cfg(debug_assertions)]
        {
            #[cfg(unix)]
            let signal = {
                use std::os::unix::process::ExitStatusExt;
                output.status.signal()
            };
            #[cfg(not(unix))]
            let signal: Option<i32> = None;
            eprintln!(
                "STAGE_GIT_FAILURE {}",
                serde_json::json!({
                    "boundary": format!("{at:?}"),
                    "operation": args.first().copied().unwrap_or("unknown"),
                    "exit_code": output.status.code(),
                    "signal": signal,
                    "stderr": sanitized_git_stderr(&output.stderr, args, self.provider),
                })
            );
        }
        #[cfg(not(debug_assertions))]
        let _ = (args, output, at);
    }

    fn boundary(&self, at: StageBoundary) -> Result<(), Stop> {
        if self.cancel.is_cancelled() {
            Err(Stop::Cancelled(at))
        } else {
            Ok(())
        }
    }

    fn run(&self, args: &[&str], index: Option<&Path>, at: StageBoundary) -> Result<Output, Stop> {
        self.boundary(at)?;
        let mut cmd = Command::new("git");
        for (name, _) in std::env::vars_os() {
            if name
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(name);
            }
        }
        cmd.current_dir(self.provider.worktree_root())
            .env("GIT_DIR", git_path(&self.provider.git_dir).as_ref())
            .env(
                "GIT_WORK_TREE",
                git_path(self.provider.worktree_root()).as_ref(),
            )
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            .env("GIT_EDITOR", ":")
            .env("GIT_SEQUENCE_EDITOR", ":")
            .env("LC_ALL", "C")
            .args([
                "-c",
                "credential.helper=",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.untrackedCache=false",
                "-c",
                "core.splitIndex=false",
                "-c",
                "core.hooksPath=/dev/null",
            ]);
        for setting in &self.overrides {
            cmd.arg("-c").arg(setting);
        }
        if let Some(index) = index {
            cmd.env("GIT_INDEX_FILE", git_path(index).as_ref());
        }
        cmd.args(args);
        let output = GitRunner::capture_local(
            cmd,
            None,
            usize::try_from(INDEX_LIMIT).expect("fits usize"),
            &self.provider.cx(Some(self.cancel)),
        );
        self.boundary(at)?;
        output.map_err(|_| UNKNOWN)
    }

    fn success(
        &self,
        args: &[&str],
        index: Option<&Path>,
        at: StageBoundary,
    ) -> Result<Vec<u8>, Stop> {
        let output = self.run(args, index, at)?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            self.failure(args, &output, at);
            Err(UNKNOWN)
        }
    }

    fn disable_filters(&mut self) -> Result<(), Stop> {
        let args = [
            "config",
            "--null",
            "--name-only",
            "--get-regexp",
            r"^filter\.",
        ];
        let output = self.run(&args, None, StageBoundary::InitialStatus)?;
        if !matches!(output.status.code(), Some(0 | 1)) || !output.stderr.is_empty() {
            self.failure(&args, &output, StageBoundary::InitialStatus);
            return Err(UNKNOWN);
        }
        let mut drivers = BTreeSet::new();
        for key in records(&output.stdout) {
            let key = std::str::from_utf8(key).map_err(|_| UNKNOWN)?;
            let (driver, _) = key.rsplit_once('.').ok_or(UNKNOWN)?;
            if matches!(driver, "filter.unset" | "filter.unspecified")
                || driver.contains('=')
                || driver.chars().any(char::is_control)
            {
                return Err(UNKNOWN);
            }
            drivers.insert(driver);
        }
        for driver in drivers {
            self.overrides
                .extend(["clean", "process", "smudge", "required"].map(|name| {
                    let value = if name == "required" { "false" } else { "" };
                    format!("{driver}.{name}={value}")
                }));
        }
        Ok(())
    }

    fn head(&self, at: StageBoundary) -> Result<String, Stop> {
        let bytes = self.success(&["rev-parse", "--verify", "HEAD^{commit}"], None, at)?;
        let oid = std::str::from_utf8(bytes.trim_ascii()).map_err(|_| UNKNOWN)?;
        if !is_hex_oid(oid, self.provider.object_format) {
            return Err(UNKNOWN);
        }
        Ok(oid.to_owned())
    }

    fn status(&self, at: StageBoundary) -> Result<Vec<u8>, Stop> {
        let args = [
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
        ];
        let output = self.run(&args, None, at)?;
        if !output.status.success() || !output.stderr.is_empty() {
            self.failure(&args, &output, at);
            return Err(UNKNOWN);
        }
        Ok(output.stdout)
    }

    fn listing(&self, index: Option<&Path>, at: StageBoundary) -> Result<Vec<u8>, Stop> {
        self.success(&["ls-files", "--stage", "-z"], index, at)
    }

    fn generation(&self, index: Option<&Path>, at: StageBoundary) -> Result<IndexGeneration, Stop> {
        let scopes = self.provider.index_scopes();
        let mut args = vec!["ls-files", "--stage", "-z"];
        if !scopes.is_empty() {
            args.push("--");
            args.extend(scopes.iter().map(String::as_str));
        }
        Ok(index_generation_for_listing(
            &self.success(&args, index, at)?,
        ))
    }

    fn filter(&self, path: &str, at: StageBoundary) -> Result<Option<StageViolation>, Stop> {
        let out = self.success(&["check-attr", "-z", "filter", "--", path], None, at)?;
        let mut fields = out.split(|&b| b == 0);
        let (Some(name), Some(b"filter"), Some(value), Some(b""), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(UNKNOWN);
        };
        if name != path.as_bytes() {
            return Err(UNKNOWN);
        }
        Ok(match value {
            b"unspecified" | b"unset" => None,
            b"lfs" => Some(StageViolation::Lfs),
            _ => Some(StageViolation::ContentFilter),
        })
    }

    fn classify(
        &self,
        path: &str,
        entries: &IndexEntries<'_>,
        change: Option<&WorkingStatusEntry>,
    ) -> Result<(StagePathOutcome, Option<Input>), Stop> {
        use StageBoundary::Paths;
        use StagePathOutcome::{Candidate, Failed, Skipped, Unsupported};
        use StageViolation::{
            DirtyTree, Gitlink, Ignored, Lfs, MissingInput, OutOfScope, UnsafePath,
        };
        self.boundary(Paths)?;
        let provider = self.provider;
        if !under_scope(path, provider.project_root()) && !under_scope(path, provider.blob_root()) {
            return Ok((Failed(OutOfScope), None));
        }
        if path.split('/').any(reserved_component) {
            return Ok((Unsupported(UnsafePath), None));
        }
        let indexed = entries.get(path.as_bytes());
        if indexed.is_some_and(|entry| entry.starts_with(b"160000 "))
            || path.rmatch_indices('/').any(|(end, _)| {
                entries
                    .get(&path.as_bytes()[..end])
                    .is_some_and(|entry| entry.starts_with(b"160000 "))
            })
        {
            return Ok((Unsupported(Gitlink), None));
        }
        if indexed.is_some_and(|entry| !regular_entry(entry)) {
            return Ok((Unsupported(UnsafePath), None));
        }
        if change.is_some_and(|entry| !entry.untracked && entry.index_change.is_some()) {
            return Ok((Failed(DirtyTree), None));
        }
        let input = match worktree_input(provider.worktree_root(), path) {
            Ok(input) => input,
            Err(outcome) => return Ok((outcome, None)),
        };
        if indexed.is_none() {
            if input.is_none() {
                return Ok((Failed(MissingInput), None));
            }
            let args = ["check-ignore", "--no-index", "--quiet", "--", path];
            let ignore = self.run(&args, None, Paths)?;
            if !ignore.stderr.is_empty() {
                self.failure(&args, &ignore, Paths);
                return Err(UNKNOWN);
            }
            match ignore.status.code() {
                Some(0) => return Ok((Failed(Ignored), None)),
                Some(1) => {}
                _ => {
                    self.failure(&args, &ignore, Paths);
                    return Err(UNKNOWN);
                }
            }
            if !change.is_some_and(|entry| entry.untracked) {
                return Ok((Failed(MissingInput), None));
            }
        }
        if let Some(violation) = self.filter(path, Paths)? {
            return Ok((Unsupported(violation), None));
        }
        if input.as_ref().is_some_and(|file| file.lfs) {
            return Ok((Unsupported(Lfs), None));
        }
        if let Some(entry) = indexed
            && self.indexed_pointer(entry)?
        {
            return Ok((Unsupported(Lfs), None));
        }
        let outcome = if change.is_some() || input.is_none() {
            Candidate
        } else {
            Skipped
        };
        Ok((outcome, input))
    }

    fn indexed_pointer(&self, entry: &[u8]) -> Result<bool, Stop> {
        let oid = std::str::from_utf8(entry_oid(entry).ok_or(UNKNOWN)?).map_err(|_| UNKNOWN)?;
        if !is_hex_oid(oid, self.provider.object_format) {
            return Err(UNKNOWN);
        }
        let size = self.success(&["cat-file", "-s", oid], None, StageBoundary::Paths)?;
        let size: u64 = std::str::from_utf8(size.trim_ascii())
            .map_err(|_| UNKNOWN)?
            .parse()
            .map_err(|_| UNKNOWN)?;
        if super::objects::is_pointer_sized(size) {
            let blob = self.success(&["cat-file", "blob", oid], None, StageBoundary::Paths)?;
            return Ok(lfs_header(&blob));
        }
        Ok(false)
    }
}

fn records(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|&b| b == 0).filter(|r| !r.is_empty())
}

type IndexEntries<'a> = BTreeMap<&'a [u8], &'a [u8]>;

fn entries(bytes: &[u8]) -> Result<IndexEntries<'_>, Stop> {
    let mut result = BTreeMap::new();
    for record in records(bytes) {
        let separator = record.iter().position(|&b| b == b'\t').ok_or(UNKNOWN)?;
        let (entry, path) = record.split_at(separator);
        if result.insert(&path[1..], entry).is_some() {
            return Err(Stop::Rejected(StageViolation::ConflictedInput));
        }
    }
    Ok(result)
}

fn regular_entry(entry: &[u8]) -> bool {
    entry.starts_with(b"100644 ") || entry.starts_with(b"100755 ")
}

fn entry_oid(entry: &[u8]) -> Option<&[u8]> {
    entry.split(|&b| b == b' ').nth(1)
}

fn reserved_component(part: &str) -> bool {
    let trimmed = part.trim_end_matches([' ', '.']);
    if trimmed.eq_ignore_ascii_case(".git") || trimmed.eq_ignore_ascii_case("git~1") {
        return true;
    }
    if !cfg!(windows) {
        return false;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or(part)
        .trim_end()
        .to_ascii_uppercase();
    trimmed != part
        || part.contains(['<', '>', '"', '|', '?', '*'])
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2"
                        | "3"
                        | "4"
                        | "5"
                        | "6"
                        | "7"
                        | "8"
                        | "9"
                        | "\u{b9}"
                        | "\u{b2}"
                        | "\u{b3}"
                )
            })
        })
}

#[derive(PartialEq, Eq)]
struct Input {
    digest: [u8; 32],
    mode: u32,
    lfs: bool,
}

fn worktree_input(root: &Path, path: &str) -> Result<Option<Input>, StagePathOutcome> {
    use StagePathOutcome::{Failed, Unsupported};
    use StageViolation::{Gitlink, IncompleteObservation, PermissionDenied, UnsafePath};
    let read_error = |error: io::Error| match error.kind() {
        io::ErrorKind::PermissionDenied => Failed(PermissionDenied),
        _ => Unsupported(IncompleteObservation),
    };
    let mut current = root.to_owned();
    let mut components = path.split('/').peekable();
    while let Some(part) = components.next() {
        current.push(part);
        let meta = match fs::symlink_metadata(&current) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(read_error(e)),
        };
        if is_link(&meta) {
            return Err(Unsupported(UnsafePath));
        }
        if components.peek().is_some() {
            if !meta.is_dir() {
                return Err(Unsupported(UnsafePath));
            }
            match fs::symlink_metadata(current.join(".git")) {
                Ok(_) => return Err(Unsupported(Gitlink)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(read_error(e)),
            }
        } else {
            if !meta.is_file() {
                return Err(Unsupported(UnsafePath));
            }
            let mut file = File::open(&current).map_err(read_error)?;
            let mut prefix = Vec::new();
            (&mut file)
                .take(64)
                .read_to_end(&mut prefix)
                .map_err(read_error)?;
            let mut hasher = Sha256::new();
            hasher.update(&prefix);
            io::copy(&mut file, &mut hasher).map_err(read_error)?;
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode()
            };
            #[cfg(not(unix))]
            let mode = u32::from(meta.permissions().readonly());
            return Ok(Some(Input {
                digest: hasher.finalize().into(),
                mode,
                lfs: lfs_header(&prefix),
            }));
        }
    }
    Err(Unsupported(UnsafePath))
}

fn lfs_header(bytes: &[u8]) -> bool {
    bytes.starts_with(LFS_MAGIC) || bytes.starts_with(LEGACY_LFS_MAGIC)
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn read_index(path: &Path) -> Result<Vec<u8>, Stop> {
    let metadata = fs::symlink_metadata(path).map_err(|e| write_error(&e))?;
    if is_link(&metadata) || !metadata.is_file() || metadata.len() > INDEX_LIMIT {
        return Err(UNKNOWN);
    }
    if metadata.permissions().readonly() {
        return Err(Stop::Rejected(StageViolation::PermissionDenied));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(INDEX_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| write_error(&e))?;
    if bytes.len() as u64 > INDEX_LIMIT {
        return Err(UNKNOWN);
    }
    Ok(bytes)
}

fn write_error(error: &io::Error) -> Stop {
    match error.kind() {
        io::ErrorKind::PermissionDenied => Stop::Rejected(StageViolation::PermissionDenied),
        _ => BACKEND,
    }
}

struct IndexLock {
    path: Option<PathBuf>,
    file: Option<File>,
}

impl IndexLock {
    fn acquire(dir: &Path) -> Result<Self, Stop> {
        let path = dir.join("index.lock");
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    EXTERNAL
                } else {
                    write_error(&error)
                }
            })?;
        Ok(Self {
            path: Some(path),
            file: Some(file),
        })
    }

    fn prepare(&mut self, bytes: &[u8], permissions: fs::Permissions) -> Result<(), Stop> {
        let mut file = self.file.take().ok_or(BACKEND)?;
        file.set_permissions(permissions)
            .and_then(|()| file.write_all(bytes))
            .and_then(|()| file.sync_all())
            .map_err(|_| BACKEND)
    }

    fn publish(&mut self, index: &Path) -> Result<(), Stop> {
        fs::rename(self.path.as_ref().ok_or(BACKEND)?, index).map_err(|_| BACKEND)?;
        self.path = None;
        Ok(())
    }

    fn release(&mut self) -> io::Result<()> {
        drop(self.file.take());
        if let Some(path) = &self.path {
            fs::remove_file(path)?;
            self.path = None;
        }
        Ok(())
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(dir: &Path) -> Result<Self, Stop> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        for _ in 0..16 {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("synvelis-stage-{}-{serial}", std::process::id()));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(write_error(&e)),
            }
        }
        Err(BACKEND)
    }

    fn cleanup(self) -> io::Result<()> {
        fs::remove_dir_all(&self.0)
    }
}

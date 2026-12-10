//! Non-mutating planning on the Git read provider's scoped index observations.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};

use synvelis_project::ProjectRevision;
use synvelis_project::vcs::write::{
    CommitIntent, CommitReceipt, StageBoundary, StageDeferredCheck, StageHead, StageOutcome,
    StagePathOutcome, StagePathResult, StagePlanIntent, StageReceipt, StageRecovery,
    StageViolation, SyncIntent, SyncOutcome, SyncPreview, SyncReceipt, SyncRecheck, SyncRequest,
    VcsWriteProvider,
};
use synvelis_project::vcs::{
    IndexEntryMode, ProjectScope, StagedSnapshot, VcsCancel, VcsError, VcsReadProvider,
    WorkingChangeKind, WorkingStatus,
};

use super::GitVcsProvider;
use super::commit::git_path;
use super::vcs::is_hex_oid;

impl VcsWriteProvider for GitVcsProvider {
    fn plan_stage(
        &self,
        intent: &StagePlanIntent,
        actual_revision: ProjectRevision,
        cancel: &VcsCancel,
    ) -> StageReceipt {
        let mut receipt = empty_receipt();
        if let Err(stop) = plan(self, intent, actual_revision, cancel, &mut receipt) {
            match stop {
                PlanStop::Cancelled(boundary) => {
                    receipt.outcome = StageOutcome::Cancelled(boundary);
                }
                PlanStop::Rejected(violation) => {
                    receipt.outcome = StageOutcome::Rejected;
                    receipt.violations.push(violation);
                }
                PlanStop::Unknown => {
                    receipt
                        .violations
                        .push(StageViolation::IncompleteObservation);
                }
            }
        }
        receipt
    }

    fn apply_stage(
        &self,
        intent: &StagePlanIntent,
        actual_revision: ProjectRevision,
        cancel: &VcsCancel,
    ) -> StageReceipt {
        super::stage::apply(self, intent, actual_revision, cancel)
    }

    fn commit(&self, intent: &CommitIntent, cancel: &VcsCancel) -> CommitReceipt {
        super::commit::commit(self, intent, cancel)
    }

    fn index_tree_oid(&self, cancel: &VcsCancel) -> Result<String, VcsError> {
        if cancel.is_cancelled() {
            return Err(VcsError::Cancelled);
        }
        // `write-tree` on the real index is the same observation the
        // commit adapter performs internally; it writes tree objects
        // but never moves a ref or the index.
        let mut cmd = Command::new("git");
        cmd.current_dir(self.worktree_root())
            .env_remove("GIT_COMMON_DIR")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
            .env_remove("GIT_NAMESPACE")
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_DIR", git_path(&self.git_dir).as_ref())
            .env("GIT_WORK_TREE", git_path(self.worktree_root()).as_ref())
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["write-tree"])
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        let output = cmd
            .output()
            .map_err(|_| tree_unavailable("git write-tree could not start"))?;
        if !output.status.success() {
            return Err(tree_unavailable("git write-tree failed"));
        }
        let oid = String::from_utf8(output.stdout)
            .map_err(|_| tree_unavailable("git write-tree returned non-UTF-8"))?
            .trim_end()
            .to_owned();
        if is_hex_oid(&oid, self.object_format) {
            Ok(oid)
        } else {
            Err(tree_unavailable("git write-tree returned a non-OID"))
        }
    }

    fn preview_sync(
        &self,
        request: &SyncRequest,
        cancel: &VcsCancel,
    ) -> Result<SyncPreview, SyncOutcome> {
        super::sync::preview(self, request, cancel)
    }

    fn push_sync(&self, intent: SyncIntent, cancel: &VcsCancel) -> SyncReceipt {
        super::sync::push(self, intent, cancel)
    }

    fn reconcile_sync(&self, recheck: &SyncRecheck, cancel: &VcsCancel) -> SyncReceipt {
        super::sync::reconcile(self, recheck, cancel)
    }
}

fn tree_unavailable(detail: &str) -> VcsError {
    VcsError::Unavailable {
        detail: detail.to_owned(),
    }
}

pub(super) fn empty_receipt() -> StageReceipt {
    StageReceipt {
        outcome: StageOutcome::Unsupported,
        paths: Vec::new(),
        violations: Vec::new(),
        deferred_checks: Vec::new(),
        before_index_generation: None,
        after_index_generation: None,
        recovery: StageRecovery::NotPerformed,
    }
}

enum PlanStop {
    Cancelled(StageBoundary),
    Rejected(StageViolation),
    Unknown,
}

fn plan(
    provider: &GitVcsProvider,
    intent: &StagePlanIntent,
    actual_revision: ProjectRevision,
    cancel: &VcsCancel,
    receipt: &mut StageReceipt,
) -> Result<(), PlanStop> {
    boundary(cancel, StageBoundary::InitialStatus)?;
    let caps = provider.capabilities();
    let format = caps.object_formats.first().ok_or(PlanStop::Unknown)?;
    intent
        .validate(actual_revision, *format)
        .map_err(PlanStop::Rejected)?;
    if intent.scope.as_str() != provider.project_root() {
        return Err(PlanStop::Rejected(StageViolation::OutOfScope));
    }

    let scope = ProjectScope::root();
    let before = observe(cancel, StageBoundary::InitialStatus, || {
        provider.working_status(&scope, cancel)
    })?;
    receipt.before_index_generation = Some(before.index_generation.clone());
    if before.index_generation != intent.expected_index_generation
        || !head_matches(&intent.expected_head, before.head_commit.as_deref())
    {
        return Err(PlanStop::Rejected(StageViolation::ExternalChange));
    }
    // The read port cannot distinguish unborn HEAD from a broken HEAD.
    if before.head_commit.is_none() {
        return Err(PlanStop::Unknown);
    }
    let snapshot = observe(cancel, StageBoundary::StagedSnapshot, || {
        provider.resolve_staged_snapshot(cancel)
    })?;
    if snapshot.index_generation != before.index_generation {
        return Err(PlanStop::Rejected(StageViolation::ExternalChange));
    }

    let paths = classify_paths(provider, intent, &before, &snapshot, cancel)?;
    let after = observe(cancel, StageBoundary::FinalStatus, || {
        provider.working_status(&scope, cancel)
    })?;
    if before != after {
        return Err(PlanStop::Rejected(StageViolation::ExternalChange));
    }

    let selected: BTreeSet<_> = intent.paths.iter().map(|p| p.path.as_str()).collect();
    if !snapshot.conflicted_paths.is_empty() || before.entries.iter().any(|e| e.conflicted) {
        receipt.violations.push(StageViolation::ConflictedInput);
    } else if !snapshot.complete {
        receipt
            .violations
            .push(StageViolation::IncompleteObservation);
    }
    if before
        .entries
        .iter()
        .any(|e| (!e.untracked && e.index_change.is_some()) || !selected.contains(e.path.as_str()))
    {
        receipt.violations.push(StageViolation::DirtyTree);
    }
    receipt.outcome = if receipt
        .violations
        .iter()
        .any(|v| *v != StageViolation::IncompleteObservation)
        || paths
            .iter()
            .any(|p| matches!(p.outcome, StagePathOutcome::Failed(_)))
    {
        StageOutcome::Rejected
    } else if !receipt.violations.is_empty()
        || paths
            .iter()
            .any(|p| matches!(p.outcome, StagePathOutcome::Unsupported(_)))
    {
        StageOutcome::Unsupported
    } else {
        StageOutcome::Planned
    };
    receipt.paths = paths;
    receipt.deferred_checks = vec![
        StageDeferredCheck::WritePermission,
        StageDeferredCheck::IgnoreRules,
        StageDeferredCheck::Lfs,
        StageDeferredCheck::ApplyTimeRevalidation,
    ];
    boundary(cancel, StageBoundary::FinalStatus)
}

pub(super) fn head_matches(expected: &StageHead, actual: Option<&str>) -> bool {
    match (expected, actual) {
        (StageHead::Unborn, None) => true,
        (StageHead::Commit(expected), Some(actual)) => expected.eq_ignore_ascii_case(actual),
        _ => false,
    }
}

fn boundary(cancel: &VcsCancel, phase: StageBoundary) -> Result<(), PlanStop> {
    if cancel.is_cancelled() {
        Err(PlanStop::Cancelled(phase))
    } else {
        Ok(())
    }
}

fn observe<T>(
    cancel: &VcsCancel,
    phase: StageBoundary,
    read: impl FnOnce() -> Result<T, VcsError>,
) -> Result<T, PlanStop> {
    boundary(cancel, phase)?;
    let result = read();
    boundary(cancel, phase)?;
    result.map_err(|error| match error {
        VcsError::Cancelled => PlanStop::Cancelled(phase),
        VcsError::PermissionDenied { .. } => PlanStop::Rejected(StageViolation::PermissionDenied),
        VcsError::IndexChanged { .. } => PlanStop::Rejected(StageViolation::ExternalChange),
        _ => PlanStop::Unknown,
    })
}

fn classify_paths(
    provider: &GitVcsProvider,
    intent: &StagePlanIntent,
    status: &WorkingStatus,
    snapshot: &StagedSnapshot,
    cancel: &VcsCancel,
) -> Result<Vec<StagePathResult>, PlanStop> {
    intent
        .paths
        .iter()
        .enumerate()
        .map(|(selection_index, input)| {
            boundary(cancel, StageBoundary::Paths)?;
            let outcome = classify_path(provider, input.path.as_str(), status, snapshot);
            boundary(cancel, StageBoundary::Paths)?;
            Ok(StagePathResult {
                selection_index,
                outcome,
            })
        })
        .collect()
}

fn classify_path(
    provider: &GitVcsProvider,
    path: &str,
    status: &WorkingStatus,
    snapshot: &StagedSnapshot,
) -> StagePathOutcome {
    use StagePathOutcome::{Candidate, Failed, Skipped, Unsupported};
    use StageViolation::{
        ConflictedInput, DirtyTree, Gitlink, IncompleteObservation, MissingInput, OutOfScope,
        UnsafePath, Untracked,
    };

    if !under_scope(path, provider.project_root()) && !under_scope(path, provider.blob_root()) {
        return Failed(OutOfScope);
    }
    let change = status
        .entries
        .binary_search_by(|entry| entry.path.as_str().cmp(path))
        .ok()
        .map(|i| &status.entries[i]);
    if change.is_some_and(|entry| entry.conflicted)
        || snapshot
            .conflicted_paths
            .binary_search_by(|entry| entry.as_str().cmp(path))
            .is_ok()
    {
        return Failed(ConflictedInput);
    }
    if change.is_some_and(|entry| entry.untracked) {
        return Failed(Untracked);
    }
    let Ok(i) = snapshot
        .entries
        .binary_search_by(|entry| entry.path.as_str().cmp(path))
    else {
        return if snapshot.complete {
            Failed(MissingInput)
        } else {
            Unsupported(IncompleteObservation)
        };
    };
    match snapshot.entries[i].mode {
        IndexEntryMode::Symlink => return Unsupported(UnsafePath),
        IndexEntryMode::Gitlink => return Unsupported(Gitlink),
        IndexEntryMode::Regular | IndexEntryMode::Executable => {}
    }
    if change.is_some_and(|entry| entry.index_change.is_some()) {
        return Failed(DirtyTree);
    }
    if let Err(disposition) = regular_worktree_path(provider.worktree_root(), path) {
        return disposition;
    }
    match change.and_then(|entry| entry.worktree_change) {
        Some(WorkingChangeKind::Modified) => Candidate,
        Some(WorkingChangeKind::Deleted) => Failed(MissingInput),
        Some(_) => Unsupported(IncompleteObservation),
        None => Skipped,
    }
}

pub(super) fn under_scope(path: &str, scope: &str) -> bool {
    scope.is_empty()
        || path
            .strip_prefix(scope)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn regular_worktree_path(root: &Path, path: &str) -> Result<(), StagePathOutcome> {
    // Status conflates type changes and modifications. Check each component
    // without following the final component of each metadata lookup.
    let mut current = root.to_owned();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        current.push(part);
        let info = fs::symlink_metadata(&current).map_err(|e| match e.kind() {
            ErrorKind::NotFound => StagePathOutcome::Failed(StageViolation::MissingInput),
            ErrorKind::PermissionDenied => {
                StagePathOutcome::Failed(StageViolation::PermissionDenied)
            }
            _ => StagePathOutcome::Unsupported(StageViolation::IncompleteObservation),
        })?;
        if is_link(&info) {
            return Err(StagePathOutcome::Unsupported(StageViolation::UnsafePath));
        }
        let expected_type = if parts.peek().is_some() {
            info.is_dir()
        } else {
            info.is_file()
        };
        if !expected_type {
            return Err(StagePathOutcome::Unsupported(
                StageViolation::IncompleteObservation,
            ));
        }
    }
    Ok(())
}

pub(super) fn is_link(info: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        info.file_type().is_symlink()
    }
}

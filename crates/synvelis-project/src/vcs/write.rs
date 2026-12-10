//! Explicit stage, commit, and remote sync contracts, independent of the read port.

use std::collections::BTreeSet;
use std::fmt;

use super::{ProjectRelativePath, ProjectScope, VcsCancel, VcsError, VcsObjectFormat};
use crate::{IndexGeneration, ProjectRevision};

pub use super::commit::{
    CommitHook, CommitIdentity, CommitIntent, CommitOutcome, CommitReceipt, CommitViolation,
};
pub use super::sync::{
    SyncIntent, SyncOutcome, SyncPreview, SyncReceipt, SyncRecheck, SyncRelation, SyncRequest,
    SyncTracking,
};

/// Caller-supplied approval for the exact intent. The caller owns consent.
#[derive(Clone, PartialEq, Eq)]
pub struct StageApproval {
    /// Opaque ticket; do not copy it into diagnostics or receipts.
    pub ticket: String,
}

impl fmt::Debug for StageApproval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StageApproval([redacted])")
    }
}

/// The expected HEAD state, independent of project content digests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageHead {
    /// No commit has been made on the current branch.
    Unborn,
    /// Full hexadecimal commit object ID in the repository's format.
    Commit(String),
}

/// Planning classification, not a claim that asset bytes were verified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagePathRole {
    /// Saved project document.
    ProjectDocument,
    /// An asset associated with the project.
    ProjectAsset,
}

/// An explicit repository-relative stage target with its planning role.
#[derive(Clone, PartialEq, Eq)]
pub struct StagePath {
    /// Repository-relative file path.
    pub path: ProjectRelativePath,
    /// Caller classification of the target.
    pub role: StagePathRole,
}

/// Explicit selection and expectations for a stage plan.
#[derive(Clone, PartialEq, Eq)]
pub struct StagePlanIntent {
    /// Project directory bound to the provider.
    pub scope: ProjectScope,
    /// Ordered explicit targets; an empty list never means stage-all.
    pub paths: Vec<StagePath>,
    /// Opaque generation for the provider's staged observation scope.
    pub expected_index_generation: IndexGeneration,
    /// Expected resolved HEAD or explicit unborn state.
    pub expected_head: StageHead,
    /// Project revision the caller captured at approval.
    pub expected_project_revision: ProjectRevision,
    /// Approval for this exact selection and expectations.
    pub approval: StageApproval,
}

impl fmt::Debug for StagePlanIntent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StagePlanIntent")
            .field("selection_count", &self.paths.len())
            .finish_non_exhaustive()
    }
}

impl StagePlanIntent {
    /// Checks request shape and project revision without repository I/O.
    ///
    /// # Errors
    /// Returns a typed violation on the first failed check.
    pub fn validate(
        &self,
        actual_revision: ProjectRevision,
        object_format: VcsObjectFormat,
    ) -> Result<(), StageViolation> {
        if self.approval.ticket.trim().is_empty() {
            return Err(StageViolation::Unapproved);
        }
        if self.paths.is_empty() {
            return Err(StageViolation::EmptySelection);
        }
        if self.expected_project_revision != actual_revision {
            return Err(StageViolation::ProjectRevisionChanged);
        }
        let generation = &self.expected_index_generation.0;
        if generation.is_empty()
            || generation
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(StageViolation::MalformedIndexGeneration);
        }
        if let StageHead::Commit(oid) = &self.expected_head
            && (oid.len() != object_format.oid_len() || !oid.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(StageViolation::MalformedHead);
        }
        // The existing path types also support deserialization without their constructors.
        ProjectScope::new(self.scope.as_str()).map_err(|_| StageViolation::UnsafePath)?;
        let mut seen = BTreeSet::new();
        for path in &self.paths {
            let path = path.path.as_str();
            ProjectRelativePath::new(path).map_err(|_| StageViolation::UnsafePath)?;
            // Reject drive/stream syntax even on hosts where ':' is a valid filename character.
            if path.contains(':') {
                return Err(StageViolation::UnsafePath);
            }
            if !seen.insert(path) {
                return Err(StageViolation::DuplicatePath);
            }
        }
        Ok(())
    }
}

/// Safe diagnostic vocabulary; variants never carry raw backend text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageViolation {
    /// Approval is absent or blank.
    Unapproved,
    /// No explicit targets were selected.
    EmptySelection,
    /// The same path was selected more than once.
    DuplicatePath,
    /// Expected generation has invalid token syntax.
    MalformedIndexGeneration,
    /// Expected commit ID is not valid for this object format.
    MalformedHead,
    /// The caller's actual project revision differs from the intent.
    ProjectRevisionChanged,
    /// The backend or filesystem denied access.
    PermissionDenied,
    /// Traversal, invalid path syntax, or a symlink/reparse point.
    UnsafePath,
    /// The target is explicitly untracked.
    Untracked,
    /// The target is explicitly ignored.
    Ignored,
    /// The target is known to involve Git LFS.
    Lfs,
    /// The target is a submodule/gitlink.
    Gitlink,
    /// The index is already dirty or a reported change is outside the selection.
    DirtyTree,
    /// Selection scope/path does not belong to the bound project or blob root.
    OutOfScope,
    /// HEAD, index generation, or the reported state changed.
    ExternalChange,
    /// The target is absent from the required index or worktree observation.
    MissingInput,
    /// The target or staged set has unmerged entries.
    ConflictedInput,
    /// The read port cannot establish the relevant facts.
    IncompleteObservation,
    /// Git could not prepare or publish the index update.
    BackendFailure,
    /// A non-LFS content filter is not supported for staging.
    ContentFilter,
}

/// Checks not established for an eventual apply, even when planning succeeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageDeferredCheck {
    /// Effective permission to update the index.
    WritePermission,
    /// Effective Git ignore rules.
    IgnoreRules,
    /// LFS attributes, filter behavior, and object availability.
    Lfs,
    /// Commit, index, and worktree checks at a future write boundary.
    ApplyTimeRevalidation,
}

/// A single target's disposition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagePathOutcome {
    /// Eligible under observed checks only; not authorization to apply.
    Candidate,
    /// No change was needed, or this operation did not publish the prepared path.
    Skipped,
    /// A known violation prevented selection.
    Failed(StageViolation),
    /// A required observation was unavailable or the mode is unsupported.
    Unsupported(StageViolation),
    /// The path was published to the real index.
    Staged,
}

/// A result keyed by input position, without echoing path data in diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagePathResult {
    /// Zero-based position in the original intent.
    pub selection_index: usize,
    /// Result for this target.
    pub outcome: StagePathOutcome,
}

/// The operation boundary at which cancellation was observed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageBoundary {
    /// Before or during the first status observation.
    InitialStatus,
    /// Before or during the staged snapshot read.
    StagedSnapshot,
    /// While classifying the explicit selection.
    Paths,
    /// Before or during the closing status observation.
    FinalStatus,
    /// Before or during scratch index preparation.
    PrepareIndex,
    /// Before the atomic index replacement.
    PublishIndex,
}

/// Overall stage disposition. Planning outcomes do not imply mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageOutcome {
    /// Classification completed with no detected blocker; apply is not validated.
    Planned,
    /// A known violation prevented planning or applying.
    Rejected,
    /// The operation or a required observation is unsupported.
    Unsupported,
    /// Cancellation was observed without a write.
    Cancelled(StageBoundary),
    /// All applicable paths were staged, or the successful result was replayed.
    Staged,
    /// Preparation succeeded for some paths but failed for others; see the recovery state.
    PartiallyStaged,
    /// Apply failed without successfully preparing any applicable path, or publication failed.
    Failed,
}

/// Recovery disposition, separate from the outcome of the attempted operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageRecovery {
    /// No recovery was needed or performed.
    NotPerformed,
    /// Prepared changes were discarded, preserving the original index.
    Restored,
    /// Automatic recovery did not complete; see the typed violations.
    Required,
}

/// Typed result of planning or attempting to apply a stage intent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageReceipt {
    /// Overall disposition.
    pub outcome: StageOutcome,
    /// Path-level observations, possibly empty on an early exit.
    pub paths: Vec<StagePathResult>,
    /// Violations not attributable solely to a selected path.
    pub violations: Vec<StageViolation>,
    /// Checks still required before a write could be authorized.
    pub deferred_checks: Vec<StageDeferredCheck>,
    /// Observed input generation, if read.
    pub before_index_generation: Option<IndexGeneration>,
    /// Generation at apply publication or after verified recovery; absent when unknown or not attempted.
    pub after_index_generation: Option<IndexGeneration>,
    /// Whether recovery was needed and performed.
    pub recovery: StageRecovery,
}

/// Explicit write port, not a supertrait or extension of the read provider.
pub trait VcsWriteProvider {
    /// Observes and classifies a stage request without mutating repository state.
    fn plan_stage(
        &self,
        intent: &StagePlanIntent,
        actual_revision: ProjectRevision,
        cancel: &VcsCancel,
    ) -> StageReceipt;

    /// Attempts to apply a stage request. Unimplemented providers report
    /// [`StageOutcome::Unsupported`], never a successful write.
    fn apply_stage(
        &self,
        intent: &StagePlanIntent,
        actual_revision: ProjectRevision,
        cancel: &VcsCancel,
    ) -> StageReceipt;

    /// Commits the exact approved staged input, without implicitly staging files.
    fn commit(&self, _intent: &CommitIntent, _cancel: &VcsCancel) -> CommitReceipt {
        CommitReceipt::unsupported()
    }

    /// Reads the whole-index tree object ID a commit would publish,
    /// without staging or committing. The result binds
    /// [`CommitIntent::index_tree_oid`]; providers that cannot
    /// observe the index report [`VcsError::UnsupportedCapability`].
    ///
    /// # Errors
    /// [`VcsError::UnsupportedCapability`] when unimplemented,
    /// [`VcsError::Cancelled`], [`VcsError::Unavailable`].
    fn index_tree_oid(&self, _cancel: &VcsCancel) -> Result<String, VcsError> {
        Err(VcsError::UnsupportedCapability {
            detail: "whole-index tree observation".to_owned(),
        })
    }

    /// Reads the remote and compares fixed commits without a remote write.
    ///
    /// # Errors
    /// Returns a typed sync failure if the comparison cannot be established.
    fn preview_sync(
        &self,
        _request: &SyncRequest,
        _cancel: &VcsCancel,
    ) -> Result<SyncPreview, SyncOutcome> {
        Err(SyncOutcome::Unsupported)
    }

    /// Consumes approval for one conditional fast-forward attempt; never retries.
    fn push_sync(&self, _intent: SyncIntent, _cancel: &VcsCancel) -> SyncReceipt {
        SyncReceipt::new(SyncOutcome::Unsupported)
    }

    /// Reads the remote after an ambiguous attempt; never sends another push.
    fn reconcile_sync(&self, _recheck: &SyncRecheck, _cancel: &VcsCancel) -> SyncReceipt {
        SyncReceipt::new(SyncOutcome::Unsupported)
    }
}

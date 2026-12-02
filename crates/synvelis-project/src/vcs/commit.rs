//! Local commit intent and receipt types.

use std::fmt;

use super::VcsObjectFormat;
use super::write::{StageApproval, StageHead};
use crate::IndexGeneration;

/// Explicit Git author or committer. Dates are fixed across retries.
#[derive(Clone, PartialEq, Eq)]
pub struct CommitIdentity {
    /// Display name recorded in the commit.
    pub name: String,
    /// Email recorded in the commit.
    pub email: String,
    /// Nonnegative Unix timestamp in seconds.
    pub unix_seconds: u64,
    /// UTC offset in minutes, from -1439 to 1439.
    pub offset_minutes: i16,
}

impl CommitIdentity {
    fn valid(&self) -> bool {
        let valid_field = |s: &str| {
            !s.is_empty()
                && s.trim() == s
                && !s.chars().any(|c| c.is_control() || matches!(c, '<' | '>'))
        };
        valid_field(&self.name)
            && valid_field(&self.email)
            && !self.email.chars().any(char::is_whitespace)
            && self.offset_minutes.unsigned_abs() < 24 * 60
            && i64::try_from(self.unix_seconds).is_ok()
    }
}

impl fmt::Debug for CommitIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CommitIdentity([redacted])")
    }
}

/// One approved local commit, bound to a provider, branch and exact index.
#[derive(Clone, PartialEq, Eq)]
pub struct CommitIntent {
    /// Repository binding from workspace detection.
    pub repository_id: String,
    /// Full local branch ref, e.g. `refs/heads/main`.
    pub branch: String,
    /// Whole-index tree OID, including paths outside the project scope.
    pub index_tree_oid: String,
    /// Scoped generation from a successful stage receipt or staged observation.
    pub expected_index_generation: IndexGeneration,
    /// Parent commit, or explicit initial commit.
    pub parent: StageHead,
    /// Expected branch tip. A single-parent local commit must use this as its parent.
    pub expected_head: StageHead,
    /// Explicit author.
    pub author: CommitIdentity,
    /// Explicit committer.
    pub committer: CommitIdentity,
    /// Exact approved UTF-8 message, including any trailing newline.
    pub message: String,
    /// Approval for this exact intent. The caller owns consent.
    pub approval: StageApproval,
}

impl CommitIntent {
    /// Validates input shape without repository I/O.
    ///
    /// # Errors
    /// Returns the first typed violation.
    pub fn validate(&self, format: VcsObjectFormat) -> Result<(), CommitViolation> {
        if self.approval.ticket.trim().is_empty() {
            return Err(CommitViolation::Unapproved);
        }
        let oid_valid = |oid: &str| {
            oid.len() == format.oid_len()
                && oid.bytes().all(|b| b.is_ascii_hexdigit())
                && oid.bytes().any(|b| b != b'0')
        };
        if !oid_valid(&self.index_tree_oid)
            || self.expected_index_generation.0.is_empty()
            || self
                .expected_index_generation
                .0
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(CommitViolation::InvalidIndex);
        }
        if !matches!(
            (&self.parent, &self.expected_head),
            (StageHead::Unborn, StageHead::Unborn)
        ) && !matches!((&self.parent, &self.expected_head),
                (StageHead::Commit(parent), StageHead::Commit(head))
                    if oid_valid(head) && parent.eq_ignore_ascii_case(head))
        {
            return Err(CommitViolation::InvalidParent);
        }
        if self
            .branch
            .strip_prefix("refs/heads/")
            .is_none_or(str::is_empty)
            || self
                .branch
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(CommitViolation::InvalidBranch);
        }
        if !self.author.valid() || !self.committer.valid() {
            return Err(CommitViolation::InvalidIdentity);
        }
        if self.message.trim().is_empty()
            || self.message.contains('\0')
            || self.message.len() > 64 * 1024
        {
            return Err(CommitViolation::InvalidMessage);
        }
        Ok(())
    }
}

impl fmt::Debug for CommitIntent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CommitIntent([redacted])")
    }
}

/// Rejection reasons safe to put in user-visible diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitViolation {
    /// Missing or blank approval ticket.
    Unapproved,
    /// Workspace is not the intended repository.
    ForeignRepository,
    /// Invalid or changed index generation or tree.
    InvalidIndex,
    /// Another writer holds the index, or abandoned lock ownership could not be verified.
    IndexLocked,
    /// Expected HEAD and parent do not describe the same valid commit state.
    InvalidParent,
    /// Not a valid local branch ref.
    InvalidBranch,
    /// Invalid author or committer.
    InvalidIdentity,
    /// Blank, NUL-containing or oversized commit message.
    InvalidMessage,
    /// A hook edited the approved message.
    MessageChanged,
    /// Git or the filesystem refused a pre-publication operation.
    BackendFailure,
}

/// Safe hook summary: raw output is never captured in a receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitHook {
    /// `pre-commit`.
    PreCommit,
    /// `prepare-commit-msg`.
    PrepareCommitMsg,
    /// `commit-msg`.
    CommitMsg,
    /// `post-commit`, after the ref was published.
    PostCommit,
}

/// Outcome of a local commit request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitOutcome {
    /// The ref was published and all commit hooks completed.
    Committed,
    /// A precondition or backend operation rejected the commit.
    Rejected(CommitViolation),
    /// A commit hook failed; the receipt distinguishes pre- and post-publication.
    HookFailed(CommitHook),
    /// The intended checked-out branch or its tip changed.
    HeadMoved,
    /// The staged tree equals its parent's tree (or an unborn empty index).
    NothingToCommit,
    /// Ref publication or hook completion could not be established conclusively.
    UnknownOutcome,
    /// Cancelled before attempting to publish the ref.
    Cancelled,
    /// The provider or current repository operation does not support this commit.
    Unsupported,
}

/// Redacted commit result. Only `Committed` is a success receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitReceipt {
    /// Overall commit result.
    pub outcome: CommitOutcome,
    /// Candidate commit after an attempted ref publication, or one recovered from HEAD.
    pub commit_oid: Option<String>,
    /// Approved whole-index tree, when used to produce this commit.
    pub tree_oid: Option<String>,
    /// Observed branch tip before the attempt, or the parent of a recovered commit.
    pub before_head_oid: Option<String>,
    /// Most recent branch tip observed, or the OID published by this attempt.
    pub after_head_oid: Option<String>,
}

impl CommitReceipt {
    /// A result for providers without local commit support.
    #[must_use]
    pub const fn unsupported() -> Self {
        Self {
            outcome: CommitOutcome::Unsupported,
            commit_oid: None,
            tree_oid: None,
            before_head_oid: None,
            after_head_oid: None,
        }
    }
}

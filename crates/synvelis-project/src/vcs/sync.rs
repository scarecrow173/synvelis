use std::fmt;

use super::VcsObjectFormat;
use super::write::StageApproval;

/// Inputs to the read phase. Remote is a configured name, not a URL or credential.
#[derive(Clone, PartialEq, Eq)]
pub struct SyncRequest {
    /// Configured remote name (for example `origin`).
    pub remote: String,
    /// Full destination branch ref, under `refs/heads/`.
    pub branch: String,
    /// Full OID of the local commit to compare and, if approved, publish.
    pub local_oid: String,
}

impl SyncRequest {
    /// Checks request shape before any backend I/O. The backend also checks its ref grammar.
    ///
    /// # Errors
    /// Returns [`SyncOutcome::InvalidRequest`] for unsafe names or malformed OIDs.
    pub fn validate(&self, format: VcsObjectFormat) -> Result<(), SyncOutcome> {
        if self.remote.len() > 128
            || self.branch.len() > 1024
            || !self.remote.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !self
                .remote
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || self.remote.contains("..")
            || self
                .remote
                .rsplit_once('.')
                .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case("lock"))
            || self
                .branch
                .strip_prefix("refs/heads/")
                .is_none_or(str::is_empty)
            || !self.branch.bytes().all(|b| b.is_ascii_graphic())
            || self.local_oid.len() != format.oid_len()
            || !self.local_oid.bytes().all(|b| b.is_ascii_hexdigit())
            || self.local_oid.bytes().all(|b| b == b'0')
        {
            return Err(SyncOutcome::InvalidRequest);
        }
        Ok(())
    }
}

impl fmt::Debug for SyncRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SyncRequest([redacted])")
    }
}

/// Comparison of the two immutable commits, not of mutable branches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncRelation {
    /// Both commits are identical.
    UpToDate,
    /// The remote commit is an ancestor of the local commit.
    Ahead,
    /// The local commit is an ancestor of the remote commit.
    Behind,
    /// Neither commit is an ancestor of the other.
    Diverged,
}

/// Local tracking ref observation. This slice observes, but does not update it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncTracking {
    /// The conventional local tracking ref pointed here at observation time.
    Present(String),
    /// The conventional tracking ref did not exist.
    Absent,
    /// The tracking ref could not be observed.
    Unavailable,
}

/// Read-phase output to present before obtaining consent.
#[derive(Clone, PartialEq, Eq)]
pub struct SyncPreview {
    request: SyncRequest,
    expected_remote_oid: String,
    relation: SyncRelation,
    tracking: SyncTracking,
    binding: String,
}

impl SyncPreview {
    /// Constructs a provider observation with an opaque source/endpoint binding.
    ///
    /// Providers must independently verify the binding and fixed inputs before writing.
    #[must_use]
    pub fn new(
        request: SyncRequest,
        expected_remote_oid: String,
        relation: SyncRelation,
        tracking: SyncTracking,
        binding: String,
    ) -> Self {
        Self {
            request,
            expected_remote_oid,
            relation,
            tracking,
            binding,
        }
    }

    /// Exact user-facing comparison target.
    #[must_use]
    pub const fn request(&self) -> &SyncRequest {
        &self.request
    }

    /// Remote tip pinned by the read, used as the write precondition.
    #[must_use]
    pub fn expected_remote_oid(&self) -> &str {
        &self.expected_remote_oid
    }

    /// Relation to present to the user.
    #[must_use]
    pub const fn relation(&self) -> SyncRelation {
        self.relation
    }

    /// The conventional tracking ref observed during this read.
    #[must_use]
    pub const fn tracking(&self) -> &SyncTracking {
        &self.tracking
    }

    /// Provider-specific binding, not a credential.
    #[must_use]
    pub fn binding(&self) -> &str {
        &self.binding
    }

    /// Freezes this exact preview for one write attempt. The caller owns consent.
    /// The ticket is checked for presence and then discarded.
    ///
    /// # Errors
    /// Returns [`SyncOutcome::Unapproved`] for a blank ticket, or
    /// [`SyncOutcome::RejectedNonFastForward`] for a behind/diverged preview.
    pub fn approve(self, approval: &StageApproval) -> Result<SyncIntent, SyncOutcome> {
        if approval.ticket.trim().is_empty() {
            return Err(SyncOutcome::Unapproved);
        }
        if matches!(self.relation, SyncRelation::Behind | SyncRelation::Diverged) {
            return Err(SyncOutcome::RejectedNonFastForward);
        }
        Ok(SyncIntent { preview: self })
    }
}

impl fmt::Debug for SyncPreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SyncPreview([redacted])")
    }
}

/// Approved, single-attempt conditional push. There is no force or retry option.
///
/// ```compile_fail
/// use synvelis_project::vcs::{VcsCancel, write::{SyncPreview, VcsWriteProvider}};
/// fn cannot_push_preview(port: &dyn VcsWriteProvider, preview: SyncPreview) {
///     port.push_sync(preview, &VcsCancel::new());
/// }
/// ```
#[derive(Debug)]
pub struct SyncIntent {
    preview: SyncPreview,
}

impl SyncIntent {
    /// Immutable read snapshot underlying the approval.
    #[must_use]
    pub const fn preview(&self) -> &SyncPreview {
        &self.preview
    }

    /// Converts a spent approval into a read-only reconciliation query.
    #[must_use]
    pub fn into_recheck(self) -> SyncRecheck {
        SyncRecheck(self.preview)
    }
}

/// Read-only continuation after an unacknowledged push.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncRecheck(SyncPreview);

impl SyncRecheck {
    /// Original pinned inputs to compare with the remote's current ref.
    #[must_use]
    pub const fn preview(&self) -> &SyncPreview {
        &self.0
    }
}

/// Receipt status or read failure; never carries raw transport diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    /// The receiver acknowledged the exact approved update.
    Pushed,
    /// The approved local commit already matches the expected remote commit.
    UpToDate,
    /// Blank approval.
    Unapproved,
    /// Behind or diverged; no non-fast-forward update is allowed.
    RejectedNonFastForward,
    /// The approved remote binding or expected ref changed.
    RemoteChanged,
    /// The receiver expressly rejected the update.
    Rejected,
    /// Malformed input or local OID not a commit.
    InvalidRequest,
    /// No existing destination branch to compare.
    MissingRemoteBranch,
    /// Authentication expired or was rejected.
    AuthFailed,
    /// Access to the repository or operation was denied.
    PermissionDenied,
    /// The remote is unreachable.
    Offline,
    /// A deadline elapsed before dispatch.
    Timeout,
    /// An operation exceeded a local size limit before dispatch.
    BudgetExceeded,
    /// Cancelled before dispatch.
    Cancelled,
    /// Push may or may not have applied. Read the remote before considering another attempt.
    UnknownOutcome,
    /// Reconciliation: remote currently points at the approved local OID.
    RemoteAtTarget,
    /// Reconciliation: remote currently points at the original expected OID.
    RemoteAtExpected,
    /// Reconciliation: remote points elsewhere or the branch is absent.
    RemoteAtOther,
    /// The provider or transport does not implement this operation.
    Unsupported,
    /// Could not complete a pre-dispatch read or local preparation step.
    Unavailable,
}

/// Answer to a push or reconciliation. A submit adapter may consume a `Pushed`
/// receipt; this port does not create reviews or call a hosting API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncReceipt {
    /// Operation result.
    pub outcome: SyncOutcome,
    /// Ref OID acknowledged by the receiver or observed during this operation.
    pub remote_oid: Option<String>,
    /// Local tracking ref observation, independent of the remote result.
    pub tracking: SyncTracking,
    /// Present for an ambiguous push; unusable for writing.
    pub recheck: Option<SyncRecheck>,
}

impl SyncReceipt {
    /// Builds a receipt with no observations yet.
    #[must_use]
    pub const fn new(outcome: SyncOutcome) -> Self {
        Self {
            outcome,
            remote_oid: None,
            tracking: SyncTracking::Unavailable,
            recheck: None,
        }
    }
}

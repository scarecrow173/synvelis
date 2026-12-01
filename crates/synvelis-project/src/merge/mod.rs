//! VCS-W04: pure, non-RT, three-way semantic merge planning.
//!
//! The plan describes changes relative to Base; it is not an apply intent.
//! In particular, a value digest identifies the source entity, not a
//! synthesized replacement for a field-level merge.

mod budget;
mod engine;
mod resolve;

use std::fmt;

use serde::Serialize;

use crate::diff::{
    ChangeId, ChangeKind, ComparisonDomains, ComparisonIssue, SemanticObjectRef, SemanticValueRef,
};
use crate::id::{AssetId, ProcessorId};
use crate::snapshot::{ContentDigest, ImmutableSnapshot, SnapshotIdentity};

pub use engine::plan_merge;
pub use resolve::{
    ConflictFieldPreview, ConflictProjection, ConflictSelection, MergePlanSource, PinnedMergeInput,
    ResolutionCandidate, ResolveIntent, ResolveOutcome, ResolveReceipt, ResolveServices,
    ResolveUnsupported, ResolvedMerge, apply_resolution, resolve_merge,
};

/// Fixed endpoints in Base, Ours, Theirs order, and the requested domain scope.
pub struct MergeInput<'a> {
    /// Common ancestor; the caller establishes ancestry before planning.
    pub base: &'a ImmutableSnapshot,
    /// First descendant.
    pub ours: &'a ImmutableSnapshot,
    /// Second descendant.
    pub theirs: &'a ImmutableSnapshot,
    /// Explicit semantic scope. Empty scope does not imply a clean merge.
    pub domains: ComparisonDomains,
    /// Resource limits for the calculation.
    pub budget: MergeBudget,
}

impl fmt::Debug for MergeInput<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MergeInput([redacted])")
    }
}

/// Caller limits, capped at the defaults even if larger limits are requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MergeBudget {
    /// Compact JSON size of all three projected inputs and their metadata, in bytes.
    pub max_input_bytes: usize,
    /// Entity visits allowed per canonical comparison.
    pub max_entities: usize,
    /// Total rows in the result; also bounds intermediate comparison row counts.
    pub max_rows: usize,
    /// Compact canonical plan digest material, in bytes.
    pub max_plan_bytes: usize,
}

impl Default for MergeBudget {
    fn default() -> Self {
        Self {
            max_input_bytes: 8 * 1024 * 1024,
            max_entities: 100_000,
            max_rows: 10_000,
            max_plan_bytes: 4 * 1024 * 1024,
        }
    }
}

/// Descendant supplying a candidate change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MergeSide {
    /// Base to Ours.
    Ours,
    /// Base to Theirs.
    Theirs,
}

/// Provenance of a canonical comparison diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MergeComparison {
    /// `Before` means Base and `After` means Ours.
    BaseOurs,
    /// `Before` means Base and `After` means Theirs.
    BaseTheirs,
    /// Ours-to-Theirs identity checks, not a source of candidates.
    OursTheirs,
}

/// A canonical semantic change selected from one descendant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MergedChange {
    /// Supplying comparison (relative to Base).
    pub side: MergeSide,
    /// Canonical change reference in that comparison.
    pub id: ChangeId,
    /// Stable object identity.
    pub object: SemanticObjectRef,
    /// Canonical change kind, including move versus add/remove.
    pub kind: ChangeKind,
    /// Base entity digest, absent on addition.
    pub before: Option<SemanticValueRef>,
    /// Supplying descendant's entity digest, absent on deletion.
    pub after: Option<SemanticValueRef>,
    /// Canonical field paths, without raw before/after values.
    pub fields: Vec<String>,
}

/// A blocking merge conflict. No conflict carries a preferred resolution.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "kind", content = "subject", rename_all = "kebab-case")]
pub enum MergeConflict {
    /// Both descendants changed overlapping canonical fields of an object.
    BothModified(SemanticObjectRef),
    /// One descendant removed the object; the other edited it.
    DeleteVsModify(SemanticObjectRef),
    /// Projects differ, VCS-02 cannot match the identity, or both descendants
    /// introduced the same ID without evidence of common creation lineage.
    AmbiguousIdentity(SemanticObjectRef),
    /// The processor's opaque state is missing or unverifiable.
    OpaquePluginState(ProcessorId),
    /// The snapshot explicitly reports missing asset content.
    MissingAsset(AssetId),
    /// The input source schemas disagree.
    SchemaMismatch,
    /// Projection versions disagree, or the requested region is not fully comparable.
    UnsupportedProjection,
    /// Two edits cannot be compared at field granularity (digest-only evidence).
    UnknownChange(SemanticObjectRef),
}

/// A VCS-02 diagnostic retained with its endpoint mapping.
#[derive(Clone, PartialEq, Serialize)]
pub struct MergeIssue {
    /// Comparison that reported the issue.
    pub comparison: MergeComparison,
    /// Canonical diagnostic; inspect only in a trusted context.
    pub issue: ComparisonIssue,
}

impl fmt::Debug for MergeIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MergeIssue([redacted])")
    }
}

/// Tri-state plan result inside the requested scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MergeOverall {
    /// No conflicts or unresolved diagnostics.
    Clean,
    /// At least one blocking conflict, possibly with unresolved diagnostics too.
    Conflicted,
    /// No classified conflict, but unresolved evidence prevents a clean result.
    Unknown,
}

/// Deterministic, read-only merge result. Its debug representation is redacted.
#[derive(Clone, PartialEq)]
pub struct MergePlan {
    identities: [SnapshotIdentity; 3],
    domains: ComparisonDomains,
    changes: Vec<MergedChange>,
    conflicts: Vec<MergeConflict>,
    unresolved: Vec<MergeIssue>,
    overall: MergeOverall,
    digest: ContentDigest,
}

impl MergePlan {
    /// Full provenance pins (Base, Ours, Theirs). Not suitable for logs.
    #[must_use]
    pub const fn identities(&self) -> &[SnapshotIdentity; 3] {
        &self.identities
    }

    /// Domains requested by the caller.
    #[must_use]
    pub const fn domains(&self) -> &ComparisonDomains {
        &self.domains
    }

    /// Deterministic list of candidates, not authorization to apply them.
    #[must_use]
    pub fn changes(&self) -> &[MergedChange] {
        &self.changes
    }

    /// Blocking conflicts in deterministic order.
    #[must_use]
    pub fn conflicts(&self) -> &[MergeConflict] {
        &self.conflicts
    }

    /// Unresolved canonical diagnostics in deterministic order.
    #[must_use]
    pub fn unresolved(&self) -> &[MergeIssue] {
        &self.unresolved
    }

    /// Overall classification, scoped to the explicitly selected domains.
    #[must_use]
    pub const fn overall(&self) -> MergeOverall {
        self.overall
    }

    /// Digest of the plan content, bound to endpoint digests, versions, scope,
    /// and merge/diff policy. Not a substitute for the provenance pins.
    #[must_use]
    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }
}

impl fmt::Debug for MergePlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MergePlan([redacted])")
    }
}

/// Fatal planning failure; never includes a partial plan or raw diagnostic text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeError {
    /// A resource bound was exceeded.
    BudgetExceeded {
        /// Bound that stopped the calculation.
        limit: &'static str,
    },
    /// An immutable snapshot's identity disagreed with its projection metadata.
    InconsistentSnapshot,
    /// Canonical comparison or serialization failed.
    Internal,
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BudgetExceeded { limit } => write!(f, "merge budget exceeded: {limit}"),
            Self::InconsistentSnapshot => f.write_str("inconsistent merge snapshot"),
            Self::Internal => f.write_str("semantic merge calculation failed"),
        }
    }
}

impl std::error::Error for MergeError {}

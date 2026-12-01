//! Digest-bound conflict resolution and single-writer apply.

mod journal;
mod writes;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::apply::{ApplyEffects, ApplyJournal, ApplyUntouchedEffects, target_fingerprint};
use crate::diff::{SemanticChange, SemanticObjectRef, SemanticValueRef};
use crate::snapshot::{BlobProbe, ContentDigest, SnapshotCancel};
use crate::{Project, ProjectController, ProjectRevision};

use super::{MergeConflict, MergeInput, MergePlan, MergeSide, engine};

/// Trusted snapshot resolver for a previously presented plan digest.
///
/// Return the original fixed endpoints and scope from `SnapshotResolver`
/// output, not driver-supplied projections or plan JSON. The core recomputes
/// and verifies the plan before accepting any field evidence.
pub trait MergePlanSource {
    /// Loads the fixed inputs for `digest`, or `None` if unavailable.
    fn load(&self, digest: ContentDigest) -> Option<PinnedMergeInput<'_>>;
}

/// A retained W04 plan and its fixed endpoints.
#[derive(Debug)]
pub struct PinnedMergeInput<'a> {
    /// The original plan, including full provenance pins.
    pub plan: &'a MergePlan,
    /// Fixed snapshots and scope used to recompute the plan.
    pub input: MergeInput<'a>,
}

/// A side's evidence for a projected conflict, without raw field values.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResolutionCandidate {
    /// The entity exists with this canonical value reference.
    Present(SemanticValueRef),
    /// The endpoint lacks the entity.
    Absent,
    /// Comparison does not establish this endpoint's entity.
    Unknown,
}

/// A driver-neutral conflict row. No option is preselected.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct ConflictProjection {
    /// Zero-based row in this specific plan digest.
    pub index: usize,
    /// Canonical taxonomy and subject.
    pub conflict: MergeConflict,
    /// Endpoint evidence in Base, Ours, Theirs order.
    pub candidates: [ResolutionCandidate; 3],
    /// Editable canonical paths for a Manual decision.
    pub manual_fields: Vec<String>,
}

/// Private field triplet for a driver's read-only resolution preview.
#[derive(Clone, PartialEq, Eq)]
pub struct ConflictFieldPreview {
    /// Canonical editable field path.
    pub field: String,
    /// Base, Ours and Theirs values; `None` denotes a missing field.
    pub values: [Option<Value>; 3],
}

/// Explicit decision for a conflict row.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConflictSelection {
    /// Use Base's values on the conflicted paths.
    Base,
    /// Use Ours' values on the conflicted paths.
    Ours,
    /// Use Theirs' values on the conflicted paths.
    Theirs,
    /// Provide a schema value for every projected Manual path.
    Manual(BTreeMap<String, Value>),
}

/// Approved resolution against a specific Ours-based live target.
///
/// Serialization contains private input; log the receipt instead.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveIntent {
    /// Digest of the previewed W04 plan.
    pub plan_digest: ContentDigest,
    /// Decisions keyed by the conflict's digest-local row index.
    pub selections: BTreeMap<usize, ConflictSelection>,
    /// Expected live revision of the one writer.
    pub expected_project_revision: ProjectRevision,
    /// Fingerprint of the verified target set at preview time.
    pub expected_target_fingerprint: ContentDigest,
    /// Nonblank ticket attesting to review of this resolution.
    pub approval_ticket: String,
}

macro_rules! redacted_debug {
    ($($ty:ty),+ $(,)?) => {$(
        impl fmt::Debug for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($ty), "([redacted])"))
            }
        }
    )+};
}

redacted_debug!(
    ResolveIntent,
    ConflictSelection,
    ConflictProjection,
    ConflictFieldPreview,
    ResolutionCandidate
);

/// Why resolution cannot proceed inside this write surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResolveUnsupported {
    /// Actual deletion from Live is deferred; no subset is applied.
    Removal,
    /// Diagnostic or identity uncertainty prevents a verified write.
    Unverifiable,
    /// This change has no safe patch mapping in the current slice.
    WriteSurface,
}

/// Redacted result classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResolveOutcome {
    /// Committed by one CAS and recorded in the journal.
    Applied,
    /// The verified resolution already equals the Ours targets.
    NoChange,
    /// The revision no longer matches the intent.
    RevisionConflict,
    /// Live target or Ours fingerprint does not match the intent.
    FingerprintMismatch,
    /// At least one conflict still needs an explicit decision.
    Unresolved,
    /// Plan lookup or digest verification failed.
    PlanUnavailable,
    /// Selection shape, approval or input bounds are invalid.
    InvalidIntent,
    /// The attempted changes were discarded before the live swap.
    Failed {
        /// The pre-attempt live state is intact.
        rolled_back: bool,
    },
    /// Cancelled before the atomic command.
    Cancelled,
    /// Entire intent rejected at an explicit unsupported boundary.
    Unsupported(ResolveUnsupported),
    /// Could not load or arm the journal; no command ran.
    JournalUnavailable,
    /// The command committed but its terminal journal write failed.
    CommittedPending,
    /// Cannot determine a Pending journal record's effect; never reapply.
    JournalIndeterminate,
}

/// Redacted outcome suitable for diagnostics or evidence. Does not contain
/// plan input, raw paths, values, identities, or the approval ticket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ResolveReceipt {
    /// Namespaced journal key, if the intent could be hashed.
    pub journal_id: Option<String>,
    /// Observed live revision before the operation (original revision on replay).
    pub before_revision: ProjectRevision,
    /// Observed live revision after the operation (original revision on replay).
    pub after_revision: ProjectRevision,
    /// Decision for the entire intent.
    pub outcome: ResolveOutcome,
    /// Original operation effects; absent when recovery cannot determine them.
    pub effects: Option<ApplyEffects>,
    /// This resolution path never writes Git HEAD.
    pub git_head_untouched: bool,
}

/// Read-only dependencies for resolution and asset availability checks.
pub struct ResolveServices<'a> {
    /// Fixed snapshot lookups by plan digest.
    pub plans: &'a dyn MergePlanSource,
    /// Availability probe for newly introduced references.
    pub assets: Option<&'a dyn BlobProbe>,
}

/// Verified conflict projection and private canonical write evidence.
pub struct ResolvedMerge<'a> {
    plan: MergePlan,
    input: MergeInput<'a>,
    rows: BTreeMap<SemanticObjectRef, [Vec<SemanticChange>; 2]>,
    conflicts: Vec<ConflictProjection>,
}

redacted_debug!(ResolvedMerge<'_>);

impl ResolvedMerge<'_> {
    /// Canonical conflict order and endpoint references.
    #[must_use]
    pub fn conflicts(&self) -> &[ConflictProjection] {
        &self.conflicts
    }

    /// Values for editable conflict paths, for trusted presentation only.
    ///
    /// # Errors
    /// `InvalidIntent` for an unknown row, or `Unsupported` for a
    /// conflict without a verified field-level mapping.
    pub fn preview_fields(
        &self,
        index: usize,
    ) -> Result<Vec<ConflictFieldPreview>, ResolveOutcome> {
        let conflict = self
            .conflicts
            .get(index)
            .ok_or(ResolveOutcome::InvalidIntent)?;
        let object = subject(&conflict.conflict)
            .filter(|_| !conflict.manual_fields.is_empty())
            .ok_or(ResolveOutcome::Unsupported(
                ResolveUnsupported::WriteSurface,
            ))?;
        writes::preview(&self.input, object, &conflict.manual_fields)
    }

    /// Intent fingerprint pinned to the Ours side of this plan.
    ///
    /// # Errors
    /// Returns `Unsupported` if the target scope cannot be fingerprinted.
    pub fn expected_target_fingerprint(&self) -> Result<ContentDigest, ResolveOutcome> {
        self.fingerprint(self.input.ours.projection.project())
    }

    fn fingerprint(&self, project: &Project) -> Result<ContentDigest, ResolveOutcome> {
        let targets: BTreeSet<_> = self
            .plan
            .changes()
            .iter()
            .map(|row| row.object.clone())
            .chain(
                self.conflicts
                    .iter()
                    .filter_map(|row| subject(&row.conflict).cloned()),
            )
            .collect();
        target_fingerprint(project, &targets.into_iter().collect::<Vec<_>>())
            .map_err(|_| ResolveOutcome::Unsupported(ResolveUnsupported::WriteSurface))
    }

    fn verify_target(&self, live: &Project, expected: ContentDigest) -> Result<(), ResolveOutcome> {
        if live.project_id != self.input.ours.identity.project_id
            || self.expected_target_fingerprint()? != expected
            || self.fingerprint(live)? != expected
        {
            return Err(ResolveOutcome::FingerprintMismatch);
        }
        Ok(())
    }
}

/// Recomputes a digest-bound plan and projects conflicts without live or Git writes.
///
/// # Errors
/// `PlanUnavailable` if the source cannot verify the digest; `Cancelled` if requested.
pub fn resolve_merge<'a>(
    source: &'a dyn MergePlanSource,
    digest: ContentDigest,
    cancel: &SnapshotCancel,
) -> Result<ResolvedMerge<'a>, ResolveOutcome> {
    check_cancel(cancel)?;
    let PinnedMergeInput {
        plan: pinned,
        input,
    } = source.load(digest).ok_or(ResolveOutcome::PlanUnavailable)?;
    if pinned.digest() != digest
        || pinned.identities().iter().ne([
            &input.base.identity,
            &input.ours.identity,
            &input.theirs.identity,
        ])
    {
        return Err(ResolveOutcome::PlanUnavailable);
    }
    let (plan, changes) =
        engine::plan_with_changes(&input).map_err(|_| ResolveOutcome::PlanUnavailable)?;
    check_cancel(cancel)?;
    if *pinned != plan {
        return Err(ResolveOutcome::PlanUnavailable);
    }
    let mut rows = BTreeMap::<_, [Vec<_>; 2]>::new();
    for (side, changes) in changes.into_iter().enumerate() {
        for change in changes {
            rows.entry(change.object.clone()).or_default()[side].push(change);
        }
    }
    let conflicts = plan
        .conflicts()
        .iter()
        .enumerate()
        .map(|(index, conflict)| project_conflict(index, conflict, &rows))
        .collect();
    Ok(ResolvedMerge {
        plan,
        input,
        rows,
        conflicts,
    })
}

fn project_conflict(
    index: usize,
    conflict: &MergeConflict,
    rows: &BTreeMap<SemanticObjectRef, [Vec<SemanticChange>; 2]>,
) -> ConflictProjection {
    use ResolutionCandidate::{Absent, Present, Unknown};
    let mut candidates = [Unknown, Unknown, Unknown];
    let mut manual_fields = Vec::new();
    if let Some([ours, theirs]) = subject(conflict).and_then(|object| rows.get(object))
        && let (Some(ours_first), Some(theirs_first)) = (ours.first(), theirs.first())
    {
        candidates = [ours_first.before, ours_first.after, theirs_first.after]
            .map(|value| value.map_or(Absent, Present));
        if let MergeConflict::BothModified(object) = conflict
            && let Ok(fields) = writes::conflict_paths(object.kind, ours, theirs)
        {
            manual_fields = fields.into_iter().map(str::to_owned).collect();
        }
    }
    ConflictProjection {
        index,
        conflict: conflict.clone(),
        candidates,
        manual_fields,
    }
}

fn subject(conflict: &MergeConflict) -> Option<&SemanticObjectRef> {
    match conflict {
        MergeConflict::BothModified(object) | MergeConflict::DeleteVsModify(object) => Some(object),
        _ => None,
    }
}

fn side_index(side: MergeSide) -> usize {
    match side {
        MergeSide::Ours => 0,
        MergeSide::Theirs => 1,
    }
}

fn check_cancel(cancel: &SnapshotCancel) -> Result<(), ResolveOutcome> {
    if cancel.is_cancelled() {
        return Err(ResolveOutcome::Cancelled);
    }
    Ok(())
}

fn failed() -> ResolveOutcome {
    ResolveOutcome::Failed { rolled_back: true }
}

/// Applies the approved resolution through the live project's single writer.
///
/// Exactly one undo entry is created on `Applied`. A retry uses the original
/// receipt, not a new write. Use a journal scoped to this project and writer
/// lineage, outside the versioned working tree.
pub fn apply_resolution(
    controller: &mut ProjectController,
    intent: &ResolveIntent,
    services: &ResolveServices<'_>,
    journal: &mut dyn ApplyJournal,
    cancel: &SnapshotCancel,
) -> ResolveReceipt {
    journal::apply(controller, intent, services, journal, cancel)
}

fn effects(applied: bool) -> ApplyEffects {
    ApplyEffects {
        live_applied: applied,
        single_undo_step: applied,
        engine_applied: false,
        untouched: ApplyUntouchedEffects {
            saved_head_unchanged: true,
            vcs_index_untouched: true,
            git_worktree_untouched: true,
        },
    }
}

fn verify_choices(
    resolved: &ResolvedMerge<'_>,
    intent: &ResolveIntent,
) -> Result<(), ResolveOutcome> {
    let count = resolved.conflicts.len();
    if intent.selections.keys().any(|&index| index >= count) {
        return Err(ResolveOutcome::InvalidIntent);
    }
    if intent.selections.len() < count {
        return Err(ResolveOutcome::Unresolved);
    }
    if !resolved.plan.unresolved().is_empty()
        || resolved
            .conflicts
            .iter()
            .any(|row| subject(&row.conflict).is_none())
    {
        return Err(ResolveOutcome::Unsupported(
            ResolveUnsupported::Unverifiable,
        ));
    }
    Ok(())
}

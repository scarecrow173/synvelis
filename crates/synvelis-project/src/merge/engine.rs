use std::collections::{BTreeMap, BTreeSet};

use crate::diff::{
    AmbiguityReason, ChangeKind, ChangeSet, ComparisonBudget, ComparisonDomain, ComparisonIssue,
    ComparisonSpec, DIFF_POLICY_VERSION, DiffError, ObjectKind, SemanticChange, SemanticObjectRef,
    compare_snapshots,
};
use crate::snapshot::{ContentDigest, ImmutableSnapshot, SnapshotCancel};
use crate::store::SCHEMA_VERSION;

use super::budget::{plan_bytes, preflight};
use super::{
    MergeBudget, MergeComparison, MergeConflict, MergeError, MergeInput, MergeIssue, MergeOverall,
    MergePlan, MergeSide, MergedChange,
};

const MERGE_POLICY_VERSION: u32 = 1;

/// Plans a three-way merge of immutable snapshots within the requested domains.
///
/// Candidates are canonical changes relative to Base, not mutations or
/// resolved project state. This function reads no external state.
///
/// # Errors
/// Returns [`MergeError`] if a budget is exceeded, snapshot metadata is
/// inconsistent, or canonical comparison/serialization fails.
pub fn plan_merge(input: &MergeInput<'_>) -> Result<MergePlan, MergeError> {
    plan_with_changes(input).map(|(plan, _)| plan)
}

pub(super) fn plan_with_changes(
    input: &MergeInput<'_>,
) -> Result<(MergePlan, [Vec<SemanticChange>; 2]), MergeError> {
    let budget = input.budget.capped();
    preflight(input, budget)?;
    let mut rows = Rows::default();
    let mut changes = <[Vec<_>; 2]>::default();
    if rows.check_endpoints(input)? {
        let ours = compare(input.base, input.ours, input, budget)?;
        let theirs = compare(input.base, input.theirs, input, budget)?;
        rows.collect(MergeComparison::BaseOurs, ours.unresolved);
        rows.collect(MergeComparison::BaseTheirs, theirs.unresolved);

        // A raw ID newly claimed by two different kinds is not visible
        // in either base comparison. Ask VCS-02 for that identity check.
        let [base, ours_digest, theirs_digest] =
            [input.base, input.ours, input.theirs].map(|snap| snap.identity.digest);
        if base != ours_digest && base != theirs_digest && ours_digest != theirs_digest {
            let cross = compare(input.ours, input.theirs, input, budget)?;
            rows.collect(
                MergeComparison::OursTheirs,
                cross.unresolved.into_iter().filter(|issue| {
                    matches!(
                        issue,
                        ComparisonIssue::AmbiguousIdentity {
                            reason: AmbiguityReason::CrossKindId,
                            ..
                        }
                    )
                }),
            );
        }
        changes = [ours.changes, theirs.changes];
        rows.classify(&changes[0], &changes[1]);
        if !rows.unresolved.is_empty() {
            // VCS-02 does not supply a complete dependency graph for
            // unresolved regions; no candidate can be marked independent.
            rows.changes.clear();
        }
    }
    Ok((rows.finish(input, budget)?, changes))
}

fn compare(
    before: &ImmutableSnapshot,
    after: &ImmutableSnapshot,
    input: &MergeInput<'_>,
    budget: MergeBudget,
) -> Result<ChangeSet, MergeError> {
    let spec = ComparisonSpec {
        before: before.identity.clone(),
        after: after.identity.clone(),
        policy_version: DIFF_POLICY_VERSION,
        domains: input.domains.clone(),
        budget: ComparisonBudget {
            max_entities: budget.max_entities,
            max_changes: budget.max_rows,
            max_unresolved: budget.max_rows,
        },
    };
    compare_snapshots(before, after, &spec, &SnapshotCancel::new()).map_err(|error| match error {
        DiffError::BudgetExceeded { limit, .. } => MergeError::BudgetExceeded {
            limit: match limit {
                "max_changes" | "max_unresolved" => "max_rows",
                _ => limit,
            },
        },
        DiffError::Cancelled | DiffError::Internal(_) => MergeError::Internal,
    })
}

#[derive(Default)]
struct Rows {
    changes: Vec<MergedChange>,
    conflicts: BTreeSet<MergeConflict>,
    unresolved: Vec<MergeIssue>,
}

impl Rows {
    fn check_endpoints(&mut self, input: &MergeInput<'_>) -> Result<bool, MergeError> {
        let base = &input.base.identity;
        for (snap, comparison) in [
            (input.base, MergeComparison::BaseOurs),
            (input.ours, MergeComparison::BaseOurs),
            (input.theirs, MergeComparison::BaseTheirs),
        ] {
            let identity = &snap.identity;
            if identity.project_id != snap.projection.project().project_id
                || identity.schema_version != snap.projection.source_schema_version()
                || identity.source != snap.origin
            {
                return Err(MergeError::InconsistentSnapshot);
            }
            if identity.project_id != base.project_id {
                self.collect(
                    comparison,
                    [ComparisonIssue::AmbiguousIdentity {
                        object: SemanticObjectRef {
                            project_id: base.project_id,
                            kind: ObjectKind::Project,
                            stable_id: base.project_id.to_tagged(),
                            lineage: None,
                        },
                        reason: AmbiguityReason::CrossProject,
                    }],
                );
            }
            if identity.schema_version != base.schema_version
                || identity.schema_version > SCHEMA_VERSION
            {
                self.conflicts.insert(MergeConflict::SchemaMismatch);
            }
            if identity.projection_version != snap.projection.projection_version() {
                self.conflicts.insert(MergeConflict::UnsupportedProjection);
            }
        }
        if !self.conflicts.is_empty() {
            return Ok(false);
        }
        if input.domains.is_empty() {
            self.unresolved.push(MergeIssue {
                comparison: MergeComparison::BaseOurs,
                issue: ComparisonIssue::PartialProjection {
                    domain: ComparisonDomain::Project,
                    detail: "no-domains-included".into(),
                },
            });
            return Ok(false);
        }
        // VCS-02's Project adapter compares name, PPQN and tempo, not
        // Render Policy. A scoped change there must not disappear.
        if input.domains.contains(ComparisonDomain::Project) {
            for (comparison, head) in [
                (MergeComparison::BaseOurs, input.ours),
                (MergeComparison::BaseTheirs, input.theirs),
            ] {
                // The legacy singleton payload can only apply name.
                if input.base.projection.project().picture != head.projection.project().picture {
                    self.collect(
                        comparison,
                        [ComparisonIssue::PartialProjection {
                            domain: ComparisonDomain::Project,
                            detail: "picture-merge-needs-typed-field-application".into(),
                        }],
                    );
                }
                // Never return success while dropping a cue edit.
                if input.base.projection.project().cues != head.projection.project().cues {
                    self.collect(
                        comparison,
                        [ComparisonIssue::PartialProjection {
                            domain: ComparisonDomain::Project,
                            detail: "cue-merge-needs-typed-field-application".into(),
                        }],
                    );
                }
                if input.base.projection.project().render_policy
                    != head.projection.project().render_policy
                {
                    self.collect(
                        comparison,
                        [ComparisonIssue::PartialProjection {
                            domain: ComparisonDomain::Project,
                            detail: "render-policy-not-in-vcs02-projection".into(),
                        }],
                    );
                }
            }
        }
        Ok(true)
    }

    fn collect(
        &mut self,
        comparison: MergeComparison,
        issues: impl IntoIterator<Item = ComparisonIssue>,
    ) {
        for issue in issues {
            let conflict = match &issue {
                ComparisonIssue::AmbiguousIdentity { object, .. } => {
                    MergeConflict::AmbiguousIdentity(object.clone())
                }
                ComparisonIssue::MissingAsset { asset_id, .. } => {
                    MergeConflict::MissingAsset(*asset_id)
                }
                ComparisonIssue::MissingOpaqueState { processor_id, .. } => {
                    MergeConflict::OpaquePluginState(*processor_id)
                }
                ComparisonIssue::UnsupportedSchema { .. } => MergeConflict::SchemaMismatch,
                ComparisonIssue::PartialProjection { .. } => MergeConflict::UnsupportedProjection,
                ComparisonIssue::UnresolvedSource { .. }
                | ComparisonIssue::InvalidReference { .. } => {
                    self.unresolved.push(MergeIssue { comparison, issue });
                    continue;
                }
            };
            self.conflicts.insert(conflict);
            self.unresolved.push(MergeIssue { comparison, issue });
        }
    }

    fn classify(&mut self, ours: &[SemanticChange], theirs: &[SemanticChange]) {
        let mut objects = BTreeMap::<_, (Vec<_>, Vec<_>)>::new();
        for change in ours {
            objects
                .entry(change.object.clone())
                .or_default()
                .0
                .push(change);
        }
        for change in theirs {
            objects
                .entry(change.object.clone())
                .or_default()
                .1
                .push(change);
        }
        for (object, (ours, mut theirs)) in objects {
            if !ours.is_empty() && !theirs.is_empty() {
                if let Some(conflict) = competing_edits(&ours, &theirs, object) {
                    self.conflicts.insert(conflict);
                    continue;
                }
                if ours[0].kind == ChangeKind::Removed {
                    // Identical deletion of a Base object is one operation.
                    theirs.clear();
                }
            }
            self.changes.extend(
                ours.into_iter()
                    .map(|change| candidate(change, MergeSide::Ours))
                    .chain(
                        theirs
                            .into_iter()
                            .map(|change| candidate(change, MergeSide::Theirs)),
                    ),
            );
        }
    }

    fn finish(self, input: &MergeInput<'_>, budget: MergeBudget) -> Result<MergePlan, MergeError> {
        let conflicts: Vec<_> = self.conflicts.into_iter().collect();
        let overall = if !conflicts.is_empty() {
            MergeOverall::Conflicted
        } else if !self.unresolved.is_empty() {
            MergeOverall::Unknown
        } else {
            MergeOverall::Clean
        };
        let identities = [input.base, input.ours, input.theirs].map(|snap| &snap.identity);
        let pins = identities.map(|id| {
            (
                id.project_id,
                id.digest,
                id.schema_version,
                id.projection_version,
            )
        });
        let material = (
            MERGE_POLICY_VERSION,
            DIFF_POLICY_VERSION,
            pins,
            &input.domains,
            overall,
            &self.changes,
            &conflicts,
            &self.unresolved,
        );
        let bytes = plan_bytes(
            budget,
            &self.changes,
            &conflicts,
            &self.unresolved,
            &material,
        )?;
        Ok(MergePlan {
            identities: identities.map(Clone::clone),
            domains: input.domains.clone(),
            changes: self.changes,
            conflicts,
            unresolved: self.unresolved,
            overall,
            digest: ContentDigest::sha256(&bytes),
        })
    }
}

fn competing_edits(
    ours: &[&SemanticChange],
    theirs: &[&SemanticChange],
    object: SemanticObjectRef,
) -> Option<MergeConflict> {
    match (ours[0].kind, theirs[0].kind) {
        (ChangeKind::Added, _) | (_, ChangeKind::Added) => {
            Some(MergeConflict::AmbiguousIdentity(object))
        }
        (ChangeKind::Removed, ChangeKind::Removed) => None,
        (ChangeKind::Removed, _) | (_, ChangeKind::Removed) => {
            Some(MergeConflict::DeleteVsModify(object))
        }
        _ if ours
            .iter()
            .chain(theirs)
            .any(|row| row.evidence.fields.is_empty()) =>
        {
            Some(MergeConflict::UnknownChange(object))
        }
        _ if overlap(ours, theirs) => Some(MergeConflict::BothModified(object)),
        _ => None,
    }
}

fn overlap(ours: &[&SemanticChange], theirs: &[&SemanticChange]) -> bool {
    fn fields<'a>(rows: &[&'a SemanticChange]) -> BTreeSet<&'a str> {
        rows.iter()
            .flat_map(|change| &change.evidence.fields)
            .map(|field| field.field.as_str())
            .collect()
    }
    fn covered(fields: &BTreeSet<&str>, path: &str) -> bool {
        fields.contains(path)
            || path
                .match_indices('.')
                .any(|(end, _)| fields.contains(&path[..end]))
    }
    let ours = fields(ours);
    let theirs = fields(theirs);
    ours.iter().any(|path| covered(&theirs, path)) || theirs.iter().any(|path| covered(&ours, path))
}

fn candidate(change: &SemanticChange, side: MergeSide) -> MergedChange {
    MergedChange {
        side,
        id: change.id.clone(),
        object: change.object.clone(),
        kind: change.kind,
        before: change.before,
        after: change.after,
        fields: change
            .evidence
            .fields
            .iter()
            .map(|field| field.field.clone())
            .collect(),
    }
}

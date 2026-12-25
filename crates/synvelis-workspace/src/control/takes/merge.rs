//! Explicit selected-take merge on the non-RT project session.

use std::{collections::BTreeSet, sync::Arc};

use ruviform_media_core::ClockEpochId;
use synvelis_project::{
    AutomationLaneId, AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange,
    ConflictPolicy, Error, Interpolation, Operation, ParameterTargetId, Project, ProjectId,
    ProjectOp, ProjectRevision,
};

use super::{
    ControlSession, LoopPassId, PlaybackStatus, RecordingTransaction, RecordingTransactionId,
    RecordingTxnState, RetainedAutomationTakes, SealReason,
};

const MAX_IMPACTS: usize = 4096;

/// Why a selected take could not be prepared or confirmed.
#[derive(Clone, Debug, PartialEq)]
pub enum AutomationMergeError {
    /// No retained take is currently selected.
    NoSelection,
    /// The control transport must be stopped with no ordinary recording or queued delivery.
    Busy,
    /// No automatic rebase: inspect the retained take at its original revision.
    RevisionConflict {
        /// Revision captured by the take.
        captured: ProjectRevision,
        /// Current project revision.
        current: ProjectRevision,
    },
    /// The project, loop, clock epoch, target or lane no longer matches the take.
    ContextChanged,
    /// The selected points are not backed by supported complete spans on each written lane.
    UnsupportedCoverage,
    /// Disjoint comp requires distinct retained passes supplying complete
    /// intervals on the same lane and target, without overlap.
    InvalidComp,
    /// The preview cannot list every overlapping region within its resource bound.
    PreviewLimit,
    /// The approval is foreign, superseded, cancelled or already used.
    RetiredApproval,
    /// The existing project operation rejected this candidate.
    Rejected(Error),
}

/// One existing region affected by this potential replacement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutomationMergeImpact {
    /// Existing lane (possibly a sibling of the destination lane).
    pub lane: AutomationLaneId,
    /// Exact overlapping interval.
    pub overlap: BeatRange,
    /// Full old region whose intersection is shown above.
    pub existing_range: BeatRange,
    /// Existing points in that interval before applying the AUT-02 boundary rules.
    pub replaced_points: usize,
}

/// Exact candidate write and conflicts, in project musical beats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutomationMergeWrite {
    /// Immutable retained transaction that supplied this specific interval.
    pub take: RecordingTransactionId,
    /// Parameter whose logical series would change.
    pub target: ParameterTargetId,
    /// Lane receiving the recorded rows.
    pub lane: AutomationLaneId,
    /// Half-open write range.
    pub range: BeatRange,
    /// Number of recorded rows to write.
    pub point_count: usize,
    /// All pre-edit intersections across the target's lanes.
    pub impacts: Vec<AutomationMergeImpact>,
}

/// Read-only description shown before explicit confirmation.
#[derive(Debug)]
pub struct AutomationMergePreview {
    /// Project which would receive this edit.
    pub project: ProjectId,
    /// Exact required live revision.
    pub revision: ProjectRevision,
    /// Retained recording identity.
    pub take: RecordingTransactionId,
    /// Loop pass recorded by that take.
    pub pass: LoopPassId,
    /// Other retained take/pass, present only for an explicit disjoint comp.
    pub companion: Option<(RecordingTransactionId, LoopPassId)>,
    /// Clock epoch under which the take was recorded.
    pub epoch: ClockEpochId,
    /// Captured project loop, half-open.
    pub loop_range: BeatRange,
    /// Proposed writes and conflicts, in lane order (time order for a comp).
    pub writes: Vec<AutomationMergeWrite>,
}

/// Opaque approval identity for the exact candidate held by this session.
/// Inspecting or discarding this handle never edits the project.
#[derive(Debug)]
pub struct PreparedAutomationMerge {
    preview: AutomationMergePreview,
    approval: Arc<()>,
}

impl PreparedAutomationMerge {
    /// The effects this handle would authorize, with no mutable payload.
    #[must_use]
    pub fn preview(&self) -> &AutomationMergePreview {
        &self.preview
    }

    pub(crate) fn approval(&self) -> &Arc<()> {
        &self.approval
    }
}

/// Result of a successful single-writer selected-take merge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutomationMergeReceipt {
    /// The take whose points were applied.
    pub take: RecordingTransactionId,
    /// The retained loop pass.
    pub pass: LoopPassId,
    /// Other retained take/pass when this was a disjoint comp.
    pub companion: Option<(RecordingTransactionId, LoopPassId)>,
    /// New committed live revision.
    pub revision: ProjectRevision,
}

/// Read-only description of one explicitly selected multi-pass comp.
#[derive(Debug)]
pub struct AutomationCompPreview {
    /// Project which would receive this edit.
    pub project: ProjectId,
    /// Exact required live revision.
    pub revision: ProjectRevision,
    /// Selected take at preparation; must be explicitly included in `takes`.
    pub selected: RecordingTransactionId,
    /// All explicitly chosen take/pass identities, in capture pass order.
    pub takes: Vec<(RecordingTransactionId, LoopPassId)>,
    /// Clock epoch under which these takes were recorded.
    pub epoch: ClockEpochId,
    /// Captured project loop, half-open.
    pub loop_range: BeatRange,
    /// All complete disjoint writes and pre-edit intersections, in time order.
    pub writes: Vec<AutomationMergeWrite>,
}

/// Opaque, single-use approval for an exact multi-pass preview.
/// A legacy merge or another comp preview supersedes this handle.
#[derive(Debug)]
pub struct PreparedAutomationComp {
    preview: AutomationCompPreview,
    approval: Arc<()>,
}

impl PreparedAutomationComp {
    /// The exact candidate; no editable payload.
    #[must_use]
    pub fn preview(&self) -> &AutomationCompPreview {
        &self.preview
    }

    pub(crate) fn approval(&self) -> &Arc<()> {
        &self.approval
    }
}

/// Result of applying every selected pass as one project edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutomationCompReceipt {
    /// All explicitly chosen take/pass identities, in capture pass order.
    pub takes: Vec<(RecordingTransactionId, LoopPassId)>,
    /// New committed live revision.
    pub revision: ProjectRevision,
}

#[derive(Debug)]
pub(crate) struct PendingAutomationMerge {
    approval: Arc<()>,
    selected: (RecordingTransactionId, LoopPassId),
    op: ProjectOp,
}

impl PendingAutomationMerge {
    fn matches(&self, approval: &Arc<()>) -> bool {
        Arc::ptr_eq(&self.approval, approval)
    }
}

struct MergePlan {
    takes: Vec<(RecordingTransactionId, LoopPassId)>,
    ops: Vec<ProjectOp>,
    writes: Vec<AutomationMergeWrite>,
}

impl ControlSession {
    pub(crate) fn retire_automation_merge(&mut self) {
        if let Some(takes) = &mut self.retained_takes {
            takes.pending_merge = None;
        }
    }

    pub(crate) fn retire_automation_merge_basis(&mut self) {
        if let Some(takes) = &mut self.retained_takes {
            takes.pending_merge = None;
            takes.merge_basis_retired = true;
        }
    }

    pub(crate) fn prepare_automation_merge(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        companion: Option<RecordingTransactionId>,
    ) -> Result<PreparedAutomationMerge, AutomationMergeError> {
        self.retire_automation_merge();
        let (takes, tx) = self.merge_context(project, revision)?;
        let selected = (tx.id, tx.pass);
        let mut ids = vec![tx.id];
        ids.extend(companion);
        let plan = build_merge_plan(project, takes, &ids)?;
        let companion = companion
            .map(|id| {
                plan.takes
                    .iter()
                    .find(|item| item.0 == id)
                    .copied()
                    .ok_or(AutomationMergeError::InvalidComp)
            })
            .transpose()?;
        let preview = AutomationMergePreview {
            project: takes.pins.project,
            revision,
            take: tx.id,
            pass: tx.pass,
            companion,
            epoch: tx.epoch,
            loop_range: BeatRange::try_new(takes.pins.loop_range.0, takes.pins.loop_range.1)
                .map_err(|_| AutomationMergeError::ContextChanged)?,
            writes: plan.writes,
        };
        let approval = self.install_merge(selected, plan.ops)?;
        Ok(PreparedAutomationMerge { preview, approval })
    }

    pub(crate) fn prepare_automation_comp(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        ids: &[RecordingTransactionId],
    ) -> Result<PreparedAutomationComp, AutomationMergeError> {
        self.retire_automation_merge();
        let (takes, tx) = self.merge_context(project, revision)?;
        // Bound traversal/allocation before accepting caller-provided identities.
        if !(3..=takes.passes.len()).contains(&ids.len()) || !ids.contains(&tx.id) {
            return Err(AutomationMergeError::InvalidComp);
        }
        let selected = (tx.id, tx.pass);
        let plan = build_merge_plan(project, takes, ids)?;
        let preview = AutomationCompPreview {
            project: takes.pins.project,
            revision,
            selected: tx.id,
            takes: plan.takes,
            epoch: tx.epoch,
            loop_range: BeatRange::try_new(takes.pins.loop_range.0, takes.pins.loop_range.1)
                .map_err(|_| AutomationMergeError::ContextChanged)?,
            writes: plan.writes,
        };
        let approval = self.install_merge(selected, plan.ops)?;
        Ok(PreparedAutomationComp { preview, approval })
    }

    fn install_merge(
        &mut self,
        selected: (RecordingTransactionId, LoopPassId),
        ops: Vec<ProjectOp>,
    ) -> Result<Arc<()>, AutomationMergeError> {
        // One private authority slot for both API forms. Values that merely
        // happen to have equal preview data cannot authorize another session.
        let approval = Arc::new(());
        let takes = self
            .retained_takes
            .as_mut()
            .ok_or(AutomationMergeError::NoSelection)?;
        takes.pending_merge = Some(PendingAutomationMerge {
            approval: Arc::clone(&approval),
            selected,
            op: ProjectOp::Composite { ops },
        });
        Ok(approval)
    }

    pub(crate) fn cancel_automation_merge(&mut self, approval: &Arc<()>) -> bool {
        let Some(takes) = self.retained_takes.as_mut() else {
            return false;
        };
        if takes
            .pending_merge
            .as_ref()
            .is_some_and(|pending| pending.matches(approval))
        {
            takes.pending_merge = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn take_automation_merge(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        approval: &Arc<()>,
    ) -> Result<ProjectOp, AutomationMergeError> {
        let takes = self
            .retained_takes
            .as_mut()
            .ok_or(AutomationMergeError::RetiredApproval)?;
        if !takes
            .pending_merge
            .as_ref()
            .is_some_and(|pending| pending.matches(approval))
        {
            return Err(AutomationMergeError::RetiredApproval);
        }
        // Authoritative, one-shot. Even a failed apply requires a fresh preview.
        let pending = takes
            .pending_merge
            .take()
            .ok_or(AutomationMergeError::RetiredApproval)?;
        let (_, tx) = self.merge_context(project, revision)?;
        if (tx.id, tx.pass) != pending.selected {
            return Err(AutomationMergeError::RetiredApproval);
        }
        Ok(pending.op)
    }

    fn merge_context(
        &self,
        project: &Project,
        revision: ProjectRevision,
    ) -> Result<(&RetainedAutomationTakes, &RecordingTransaction), AutomationMergeError> {
        let takes = self
            .retained_takes
            .as_ref()
            .ok_or(AutomationMergeError::NoSelection)?;
        let tx = takes.selected().ok_or(AutomationMergeError::NoSelection)?;
        if self.playback.status != PlaybackStatus::Stopped
            || self.recording.is_some()
            || !self.record_consumer.is_empty()
        {
            return Err(AutomationMergeError::Busy);
        }
        if takes.merge_basis_retired
            || takes.pins.project != project.project_id
            || takes.pins.epoch != self.playback.epoch
            || tx.epoch != takes.pins.epoch
            || self.playback.loop_range != Some(takes.pins.loop_range)
        {
            return Err(AutomationMergeError::ContextChanged);
        }
        if revision != takes.pins.revision || revision != tx.fixed_revision {
            return Err(AutomationMergeError::RevisionConflict {
                captured: tx.fixed_revision,
                current: revision,
            });
        }
        Ok((takes, tx))
    }
}

// Share the same coverage checks, aggregate impact budget and operation/preview
// pairing for single, two-pass and explicitly selected multi-pass candidates.
fn build_merge_plan(
    project: &Project,
    takes: &RetainedAutomationTakes,
    ids: &[RecordingTransactionId],
) -> Result<MergePlan, AutomationMergeError> {
    let mut remaining = MAX_IMPACTS;
    let mut seen = BTreeSet::new();
    let mut plan = MergePlan {
        takes: Vec::with_capacity(ids.len()),
        ops: Vec::new(),
        writes: Vec::new(),
    };
    for &id in ids {
        if !seen.insert(id) {
            return Err(AutomationMergeError::InvalidComp);
        }
        let tx = takes
            .passes
            .get(&id)
            .ok_or(AutomationMergeError::InvalidComp)?;
        // Retention sealed immutable transactions against the same capture
        // pins. Never crop a gesture or infer a winner.
        let (ops, writes) = build_writes(project, tx, takes.pins.loop_range, &mut remaining)?;
        plan.takes.push((id, tx.pass));
        plan.ops.extend(ops);
        plan.writes.extend(writes);
    }
    if ids.len() > 1 {
        let (target, lane) = (plan.writes[0].target, plan.writes[0].lane);
        if plan
            .writes
            .iter()
            .any(|write| write.target != target || write.lane != lane)
        {
            return Err(AutomationMergeError::InvalidComp);
        }
        let mut ordered: Vec<_> = plan.ops.into_iter().zip(plan.writes).collect();
        ordered.sort_by_key(|(_, write)| write.range.start());
        if ordered
            .windows(2)
            .any(|pair| pair[0].1.range.end() > pair[1].1.range.start())
        {
            return Err(AutomationMergeError::InvalidComp);
        }
        (plan.ops, plan.writes) = ordered.into_iter().unzip();
    }
    plan.takes.sort_by_key(|(_, pass)| *pass);
    Ok(plan)
}

fn build_writes(
    project: &Project,
    tx: &RecordingTransaction,
    loop_range: (BeatPoint, BeatPoint),
    remaining_impacts: &mut usize,
) -> Result<(Vec<ProjectOp>, Vec<AutomationMergeWrite>), AutomationMergeError> {
    if tx.sealed != Some(SealReason::LoopWrap)
        || tx.state != RecordingTxnState::Pending
        || tx.record_dropped != 0
        || tx.record_gaps_merged != 0
        || tx.deliveries_dropped != 0
        || !tx.record_gaps.is_empty()
    {
        return Err(AutomationMergeError::UnsupportedCoverage);
    }
    let mut by_target = BTreeSet::new();
    let mut ops = Vec::new();
    let mut writes = Vec::new();
    for (&lane, points) in &tx.segments {
        if points.is_empty() {
            continue;
        }
        let target = fixed_target(project, tx, lane)?;
        if !by_target.insert(target) {
            return Err(AutomationMergeError::ContextChanged);
        }
        for (range, points) in covered_spans(tx, lane, points, loop_range)? {
            let impacts = preview_impacts(project, target, &range, remaining_impacts)?;
            let op = ProjectOp::WriteAutomationRegion {
                lane,
                region: AutomationRegion {
                    range,
                    interpolation: Interpolation::Linear,
                    points: points.to_vec(),
                },
                policy: ConflictPolicy::Replace,
            };
            op.validate(project)
                .map_err(AutomationMergeError::Rejected)?;
            ops.push(op);
            writes.push(AutomationMergeWrite {
                take: tx.id,
                target,
                lane,
                range,
                point_count: points.len(),
                impacts,
            });
        }
    }
    if ops.is_empty() {
        return Err(AutomationMergeError::UnsupportedCoverage);
    }
    Ok((ops, writes))
}

fn fixed_target(
    project: &Project,
    tx: &RecordingTransaction,
    lane: AutomationLaneId,
) -> Result<ParameterTargetId, AutomationMergeError> {
    let mut bindings = tx.fixed_lanes.iter().filter(|&(_, &bound)| bound == lane);
    let (&target, _) = bindings
        .next()
        .ok_or(AutomationMergeError::ContextChanged)?;
    if bindings.next().is_some()
        || project
            .control
            .lanes
            .get(&lane)
            .is_none_or(|l| l.target != target)
    {
        return Err(AutomationMergeError::ContextChanged);
    }
    let &(owner, scope) = tx
        .fixed_scopes
        .get(&target)
        .ok_or(AutomationMergeError::ContextChanged)?;
    if project
        .control
        .targets
        .get(&target)
        .is_none_or(|p| (p.owner, p.time_scope) != (owner, scope))
    {
        return Err(AutomationMergeError::ContextChanged);
    }
    if scope != AutomationTimeScope::ProjectMusical {
        return Err(AutomationMergeError::UnsupportedCoverage);
    }
    Ok(target)
}

// Keep delivery boundaries rather than interpolating through a release and
// re-touch. Each certified span stays an independent write in the comp.
fn covered_spans<'a>(
    tx: &RecordingTransaction,
    lane: AutomationLaneId,
    mut points: &'a [AutomationPoint],
    (loop_start, loop_end): (BeatPoint, BeatPoint),
) -> Result<Vec<(BeatRange, &'a [AutomationPoint])>, AutomationMergeError> {
    let refused = AutomationMergeError::UnsupportedCoverage;
    let deliveries = tx
        .deliveries
        .get(&lane)
        .ok_or(AutomationMergeError::UnsupportedCoverage)?;
    // Capture bounds the delivery ledger; a dropped delivery rejects the whole
    // transaction in build_writes. Its count is not a proxy for ambiguity.
    if deliveries.is_empty() || tx.coverage_end.contains_key(&lane) {
        return Err(refused);
    }
    let mut spans = Vec::with_capacity(deliveries.len());
    let mut previous_end = None;
    for &(first, last) in deliveries {
        // Point-only batches among multiple deliveries do not certify gestures. Touching,
        // overlapping or out-of-order deliveries share ambiguous point ownership.
        if first < loop_start
            || last >= loop_end
            || first > last
            || (deliveries.len() > 1 && first == last)
            || previous_end.is_some_and(|end| first < end)
        {
            return Err(refused);
        }
        let end = BeatPoint::new(1, u32::MAX)
            .and_then(|epsilon| last.checked_add(epsilon))
            .map_err(|_| AutomationMergeError::UnsupportedCoverage)?;
        if end > loop_end {
            return Err(refused);
        }
        let (rows, rest) = points.split_at(points.partition_point(|point| point.pos <= last));
        if rows.first().map(|point| point.pos) != Some(first)
            || rows.last().map(|point| point.pos) != Some(last)
        {
            return Err(refused);
        }
        let range = BeatRange::try_new(first, end)
            .map_err(|_| AutomationMergeError::UnsupportedCoverage)?;
        spans.push((range, rows));
        previous_end = Some(end);
        points = rest;
    }
    if !points.is_empty() {
        return Err(refused);
    }
    Ok(spans)
}

fn preview_impacts(
    project: &Project,
    target: ParameterTargetId,
    range: &BeatRange,
    remaining: &mut usize,
) -> Result<Vec<AutomationMergeImpact>, AutomationMergeError> {
    let mut out = Vec::new();
    for (lane, series) in project
        .control
        .lanes
        .iter()
        .filter(|(_, l)| l.target == target)
    {
        for region in &series.regions {
            let Some(overlap) = region.range.intersection(range) else {
                continue;
            };
            *remaining = remaining
                .checked_sub(1)
                .ok_or(AutomationMergeError::PreviewLimit)?;
            out.push(AutomationMergeImpact {
                lane: *lane,
                overlap,
                existing_range: region.range,
                replaced_points: region
                    .points
                    .iter()
                    .filter(|p| overlap.contains(p.pos))
                    .count(),
            });
        }
    }
    Ok(out)
}

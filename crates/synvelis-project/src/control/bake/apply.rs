//! Explicit, non-destructive bake admission for one target and assignment.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    fmt,
    num::NonZeroU32,
};

use ruviform_media_core::{MediaTime, TimeBase};
use serde::{Deserialize, Serialize};

use super::{BakePreview, BakePreviewError, BakePreviewIntent, MAX_BAKE_PREVIEW_POINTS};
use crate::{
    AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, BeatRange, Command, Error,
    Interpolation, ModulationAssignmentId, ParameterTargetId, Project, ProjectController,
    ProjectOp, ProjectRevision, SessionRange, ValueKind, controller::ProjectRevisionLease,
};

/// Separately authored result. Points live in project musical time, using
/// Step hold inside the half-open range only. The sample grid is capture
/// provenance, not a claim about unsampled times or another tempo/rate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BakedAutomationRegion {
    assignment: ModulationAssignmentId,
    frames: SessionRange,
    sample_rate: NonZeroU32,
    region: AutomationRegion,
}

impl BakedAutomationRegion {
    /// Original assignment shadowed within the result.
    #[must_use]
    pub const fn assignment(&self) -> ModulationAssignmentId {
        self.assignment
    }

    /// Exact captured project-frame grid.
    #[must_use]
    pub const fn frames(&self) -> SessionRange {
        self.frames
    }

    /// Original preview's sample grid rate.
    #[must_use]
    pub const fn sample_rate(&self) -> NonZeroU32 {
        self.sample_rate
    }

    /// Captured normalized host values, without modifying any raw lane.
    #[must_use]
    pub const fn region(&self) -> &AutomationRegion {
        &self.region
    }

    /// No chase outside this interval; no allocation on lookup.
    #[must_use]
    pub fn value_at(&self, pos: BeatPoint) -> Option<f64> {
        if !self.region.range.contains(pos) {
            return None;
        }
        let points = &self.region.points;
        points
            .partition_point(|point| point.pos <= pos)
            .checked_sub(1)
            .map(|index| points[index].value)
    }

    fn validate(&self, project: &Project, target: ParameterTargetId) -> Result<(), Error> {
        self.region.validate()?;
        let count = usize::try_from(self.frames.end().frames_since(self.frames.start())?)
            .map_err(|_| Error::Overflow)?;
        if self.frames.start().value() < 0
            || !(1..=MAX_BAKE_PREVIEW_POINTS).contains(&count)
            || self.region.points.len() != count
            || self.region.interpolation != Interpolation::Step
            || self.region.points[0].pos != self.region.range.start()
        {
            return Err(Error::Validation("invalid baked automation grid".into()));
        }
        let parameter = project
            .control
            .targets
            .get(&target)
            .ok_or_else(|| Error::NotFound(format!("baked automation target {target}")))?;
        if parameter.kind != ValueKind::Continuous
            || parameter.capability.is_some()
            || parameter.time_scope != AutomationTimeScope::ProjectMusical
            || project
                .control
                .assignments
                .get(&self.assignment)
                .is_none_or(|assignment| {
                    assignment.target != target || assignment.id != self.assignment
                })
        {
            return Err(Error::Validation(
                "invalid baked automation target or source assignment".into(),
            ));
        }
        Ok(())
    }
}

// The authored result map is an authority, not a last-wins list.
pub(crate) fn deserialize_baked_automation<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<ParameterTargetId, BakedAutomationRegion>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct UniqueTargets;
    impl<'de> serde::de::Visitor<'de> for UniqueTargets {
        type Value = BTreeMap<ParameterTargetId, BakedAutomationRegion>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("unique baked automation target identities")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut access: A,
        ) -> Result<Self::Value, A::Error> {
            let mut regions = BTreeMap::new();
            while let Some((target, region)) = access.next_entry()? {
                match regions.entry(target) {
                    Entry::Vacant(entry) => {
                        entry.insert(region);
                    }
                    Entry::Occupied(_) => {
                        return Err(serde::de::Error::custom(
                            "duplicate baked automation target",
                        ));
                    }
                }
            }
            Ok(regions)
        }
    }
    deserializer.deserialize_map(UniqueTargets)
}

/// Validates persisted results on load and graph compilation. Subsequent
/// authored source edits can coexist until explicit removal of the result.
///
/// # Errors
/// Malformed grid/points, unsupported or dangling identities.
pub fn validate_baked_automation(project: &Project) -> Result<(), Error> {
    for (&target, region) in &project.baked_automation {
        region.validate(project, target)?;
    }
    Ok(())
}

/// Admission check for a newly installed result; never overwrite silently.
///
/// # Errors
/// Invalid region, occupied target, or a disabled/non-sole assignment.
pub fn validate_install_baked_automation(
    project: &Project,
    target: ParameterTargetId,
    region: &BakedAutomationRegion,
) -> Result<(), Error> {
    region.validate(project, target)?;
    if project.baked_automation.contains_key(&target) {
        return Err(Error::Validation(
            "remove existing baked automation before installing another result".into(),
        ));
    }
    let mut active = project
        .control
        .assignments
        .values()
        .filter(|assignment| assignment.target == target && assignment.enabled);
    if active.next().map(|assignment| assignment.id) != Some(region.assignment)
        || active.next().is_some()
    {
        return Err(Error::Validation(
            "bake requires its sole enabled source assignment".into(),
        ));
    }
    // A direct explicit ProjectOp cannot install forged samples or a grid
    // different from the canonical preview at admission.
    let intent = BakePreviewIntent {
        project: project.project_id,
        revision: ProjectRevision(0), // pure project validation has no controller epoch
        target,
        assignment: region.assignment,
        frames: region.frames,
        sample_rate: region.sample_rate.get(),
        max_points: region.region.points.len(),
    };
    let samples = intent
        .collect_project(project, None, &mut || false)
        .map_err(|error| Error::Validation(format!("baked source grid: {error}")))?;
    if region.region.range.end()
        != end_beat(project, intent)
            .map_err(|error| Error::Validation(format!("baked end-grid coordinate: {error:?}")))?
        || samples
            .iter()
            .zip(&region.region.points)
            .any(|(sample, point)| {
                sample.beat != point.pos
                    || sample.host_normalized.to_bits() != point.value.to_bits()
            })
    {
        return Err(Error::Validation(
            "baked points differ from the canonical preview".into(),
        ));
    }
    Ok(())
}

/// Typed refusal of the non-destructive apply path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BakeApplyError {
    /// No complete, supported preview.
    Preview(BakePreviewError),
    /// V1 authoring is project-musical only.
    UnsupportedScope,
    /// This target already has a result.
    AlreadyBaked,
    /// Foreign, stale or replaced controller approval.
    RetiredApproval,
    /// A pending recording must be resolved before the project edit.
    Busy,
    /// Project operation or structural validation failed.
    Project(Error),
}

impl fmt::Display for BakeApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preview(error) => fmt::Display::fmt(error, f),
            Self::UnsupportedScope => f.write_str("bake apply requires project-musical scope"),
            Self::AlreadyBaked => f.write_str("target already has a baked result"),
            Self::RetiredApproval => f.write_str("bake approval is foreign or stale"),
            Self::Busy => f.write_str("pending recording must be resolved before bake apply"),
            Self::Project(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for BakeApplyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Preview(error) => Some(error),
            Self::Project(error) => Some(error),
            _ => None,
        }
    }
}

/// Exact candidate and live controller lease. Not cloneable; explicit
/// confirmation consumes the handle, dismissal simply drops it.
pub struct PreparedBake {
    preview: BakePreview,
    baked: BakedAutomationRegion,
    lease: ProjectRevisionLease,
}

impl fmt::Debug for PreparedBake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedBake")
            .field("preview", &self.preview)
            .field("baked", &self.baked)
            .finish_non_exhaustive()
    }
}

impl PreparedBake {
    /// The canonical preview (never a second evaluator).
    #[must_use]
    pub const fn preview(&self) -> &BakePreview {
        &self.preview
    }

    /// Separate region that would be installed.
    #[must_use]
    pub const fn baked(&self) -> &BakedAutomationRegion {
        &self.baked
    }

    /// Consumes explicit approval and yields its exact revision-bound
    /// command for the ordinary project/session writer.
    ///
    /// # Errors
    /// Foreign/edited/undone/reloaded controller, or invalid candidate.
    pub fn into_command(
        self,
        controller: &ProjectController,
    ) -> Result<Command<ProjectOp>, BakeApplyError> {
        let intent = self.preview.intent();
        if !controller.owns_revision_lease(&self.lease)
            || controller.live_revision() != intent.revision
            || controller.live().project_id != intent.project
        {
            return Err(BakeApplyError::RetiredApproval);
        }
        Ok(Command {
            expected_revision: intent.revision,
            op: ProjectOp::InstallBakedAutomation {
                target: intent.target,
                region: self.baked,
            },
        })
    }
}

/// Explicit apply receipt. Precision is confined to captured samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BakeApplyReceipt {
    /// New live revision.
    pub revision: ProjectRevision,
    /// Named target.
    pub target: ParameterTargetId,
    /// Preserved original assignment.
    pub assignment: ModulationAssignmentId,
    /// Authored musical range.
    pub range: BeatRange,
    /// Captured frame grid.
    pub frames: SessionRange,
    /// Captured sample rate.
    pub sample_rate: NonZeroU32,
    /// Number of normalized values, one per captured frame.
    pub point_count: usize,
}

fn end_beat(project: &Project, intent: BakePreviewIntent) -> Result<BeatPoint, BakeApplyError> {
    let tempo = project
        .tempo_map
        .compile()
        .map_err(BakeApplyError::Project)?;
    let base = TimeBase::new(1, intent.sample_rate)
        .map_err(|_| BakeApplyError::Project(Error::Overflow))?;
    tempo
        .media_to_beat(MediaTime::new(intent.frames.end().value(), base))
        .map(BeatPoint::from_beat)
        .map_err(|_| BakeApplyError::Project(Error::Overflow))
}

/// Prepare one non-destructive bake from the canonical preview law.
///
/// # Errors
/// Unsupported scope/occupied target, preview/cancellation or invalid grid.
pub fn prepare_bake(
    intent: BakePreviewIntent,
    controller: &ProjectController,
    mut cancelled: impl FnMut() -> bool,
) -> Result<PreparedBake, BakeApplyError> {
    let project = controller.live();
    // Keep the existing revision/project checks in the preview path. The
    // active baked result must never be quietly sampled again and replaced.
    if project.project_id == intent.project
        && controller.live_revision() == intent.revision
        && project.baked_automation.contains_key(&intent.target)
    {
        return Err(BakeApplyError::AlreadyBaked);
    }
    let preview = intent
        .preview(controller, &mut cancelled)
        .map_err(BakeApplyError::Preview)?;
    if project.control.targets[&intent.target].time_scope != AutomationTimeScope::ProjectMusical {
        return Err(BakeApplyError::UnsupportedScope);
    }
    let sample_rate = NonZeroU32::new(intent.sample_rate)
        .ok_or(BakeApplyError::Preview(BakePreviewError::UnsupportedTarget))?;
    let end = end_beat(project, intent)?;
    let mut points = Vec::new();
    points
        .try_reserve_exact(preview.samples().len())
        .map_err(|_| BakeApplyError::Preview(BakePreviewError::Allocation))?;
    for sample in preview.samples() {
        if cancelled() {
            return Err(BakeApplyError::Preview(BakePreviewError::Cancelled));
        }
        points.push(AutomationPoint {
            pos: sample.beat,
            value: sample.host_normalized,
        });
    }
    let start = points
        .first()
        .ok_or(BakeApplyError::Preview(BakePreviewError::EmptyRange))?
        .pos;
    let range = BeatRange::try_new(start, end).map_err(BakeApplyError::Project)?;
    let baked = BakedAutomationRegion {
        assignment: intent.assignment,
        frames: intent.frames,
        sample_rate,
        region: AutomationRegion {
            range,
            interpolation: Interpolation::Step,
            points,
        },
    };
    baked
        .validate(project, intent.target)
        .map_err(BakeApplyError::Project)?;
    if cancelled() {
        return Err(BakeApplyError::Preview(BakePreviewError::Cancelled));
    }
    Ok(PreparedBake {
        preview,
        baked,
        lease: controller.revision_lease(),
    })
}

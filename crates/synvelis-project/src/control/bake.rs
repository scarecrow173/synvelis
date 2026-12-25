//! Sample-grid modulation preview and explicit non-destructive bake admission.

mod apply;
pub(crate) use apply::deserialize_baked_automation;
pub use apply::{
    BakeApplyError, BakeApplyReceipt, BakedAutomationRegion, PreparedBake, prepare_bake,
    validate_baked_automation, validate_install_baked_automation,
};

use std::{collections::BTreeSet, fmt, num::NonZeroU64};

use ruviform_dsp::{HoldCoordinate, HoldStream, UniformHoldV1};

use ruviform_media_core::{MediaTime, TimeBase};

use super::{
    AutomationTimeScope, BeatPoint, ControlGraph, ControlOwner, ControlPosition, EvalPlan,
    EvalScratch, LfoShape, MusicalControlTarget, ParameterRole, SourceKind, ValueKind, eval_inner,
};
use crate::{
    Error, ModulationAssignment, ModulationAssignmentId, ParameterTargetId, Project,
    ProjectController, ProjectId, ProjectRevision, SessionFrame, SessionRange,
};

/// Maximum frames (and therefore samples) in a single preview.
pub const MAX_BAKE_PREVIEW_POINTS: usize = 65_536;

/// One preview of a macro, step sequence, square LFO or authored `RandomHoldV1` assignment.
/// Internal strip Fader/Pan additionally admit a direct smooth sine/triangle
/// on the verified same capture grid, with no interpolation/other-rate claim.
///
/// Frames are relative to the project's media-time zero at the requested rate.
/// Authored preview supports internal, continuous project-musical,
/// clip-local and note-local targets. A local window must be wholly inside
/// the owner's musical domain; all returned frame and beat coordinates
/// remain project-relative. Beat-based sources use the owner's local beat,
/// while absolute-time sources retain their authored project-time grid.
/// The named assignment must be the only enabled assignment on the target; its current
/// Reference (base or automation) is read as-is, with no live gesture override.
/// Authored previews may also use a project-owned depth driver with no
/// automation and only direct project Macro inputs. Internal musical strip
/// Fader/Pan can additionally capture a qualified one-level Project Generic
/// dynamic driver. Its actual resolved normalized value scales the assignment;
/// this does not enable depth-driven random audition or nested/foreign scopes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BakePreviewIntent {
    /// The project to read.
    pub project: ProjectId,
    /// Expected revision in the owning live controller.
    pub revision: ProjectRevision,
    /// Target to evaluate in the normalized value domain.
    pub target: ParameterTargetId,
    /// Exact enabled assignment the preview is allowed to resolve.
    pub assignment: ModulationAssignmentId,
    /// Nonempty half-open window; exactly one sample per frame.
    pub frames: SessionRange,
    /// Frames per second for this preview (must be nonzero).
    pub sample_rate: u32,
    /// Maximum accepted samples for this request; excess is rejected, not reduced.
    pub max_points: usize,
}

/// One frame's result, not an Automation point or a live parameter write.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakePreviewSample {
    /// Project timeline frame on the requested sample grid.
    pub frame: SessionFrame,
    /// Exact project beat from the pinned tempo map, without PPQN quantization.
    pub beat: BeatPoint,
    /// Pre-modulation reference used by the existing control evaluator.
    pub reference: f64,
    /// The evaluator's clamped normalized value with the assignment applied.
    pub host_normalized: f64,
}

/// Complete ordered samples from the named project, revision and frame grid.
///
/// No compression, interpolation, or error bound between sampled frames is
/// implied. It is not safe to write these values back while still applying the
/// original assignment to the same target (double modulation).
#[derive(Clone, Debug, PartialEq)]
pub struct BakePreview {
    intent: BakePreviewIntent,
    samples: Vec<BakePreviewSample>,
}

impl BakePreview {
    /// The exact request that produced these samples.
    #[must_use]
    pub const fn intent(&self) -> &BakePreviewIntent {
        &self.intent
    }

    /// Every frame in the request window in ascending order.
    #[must_use]
    pub fn samples(&self) -> &[BakePreviewSample] {
        &self.samples
    }
}

/// A proposed (not authored) uniform sample-and-hold source. V1 emits raw
/// values in [0, 1), in half-open cells counted from project frame zero
/// on the request's sample grid. It always uses the shared stream and
/// epoch zero: seeking or partitioning a preview does not reset the law.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UniformHoldPresetV1 {
    /// Deterministic seed; zero is valid.
    pub seed: u64,
    /// Number of project frames in each hold cell.
    pub hold_frames: NonZeroU64,
}

/// Hypothetical replacement of the named assignment's source signal only.
/// Not a preview of the authored source, an edit, or an RT observation.
#[derive(Clone, Debug, PartialEq)]
pub struct UniformHoldAudition {
    /// Candidate recipe used for this audition.
    preset: UniformHoldPresetV1,
    /// Project, revision, assignment and frame grid that were evaluated.
    intent: BakePreviewIntent,
    samples: Vec<BakePreviewSample>,
}

impl UniformHoldAudition {
    /// Candidate recipe used for this audition.
    #[must_use]
    pub const fn preset(&self) -> UniformHoldPresetV1 {
        self.preset
    }

    /// Exact request, including the preview's sample rate.
    #[must_use]
    pub const fn intent(&self) -> &BakePreviewIntent {
        &self.intent
    }

    /// Exactly one sample per requested frame, in ascending order.
    #[must_use]
    pub fn samples(&self) -> &[BakePreviewSample] {
        &self.samples
    }
}

/// Preview denial never yields a partial series or alters project/history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BakePreviewError {
    /// The active controller's project identity did not match the intent.
    WrongProject,
    /// An empty range cannot produce a meaningful preview.
    EmptyRange,
    /// The number of frames exceeds the caller budget or the hard ceiling.
    PointBudget {
        /// Required samples, one per frame.
        required: u64,
        /// The smaller of the caller's budget and the hard ceiling.
        limit: usize,
    },
    /// Cancellation was observed before the complete preview was returned.
    Cancelled,
    /// The target has an unsupported scope, value kind or external capability.
    UnsupportedTarget,
    /// Not the sole enabled assignment, or its depth driver is unsupported.
    UnsupportedAssignment,
    /// This source kind is not yet supported.
    UnsupportedSource,
    /// The evaluator's lossy source position changed a step-sequence or square-LFO level.
    StepPrecision {
        /// First sample whose step value could not be certified.
        frame: SessionFrame,
    },
    /// The bounded output allocation failed.
    Allocation,
    /// A project revision, entity, tempo conversion, or evaluation error.
    Project(Error),
}

impl fmt::Display for BakePreviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongProject => f.write_str("bake preview names another project"),
            Self::EmptyRange => f.write_str("bake preview range is empty"),
            Self::PointBudget { required, limit } => {
                write!(
                    f,
                    "bake preview requires {required} points, limit is {limit}"
                )
            }
            Self::Cancelled => f.write_str("bake preview cancelled"),
            Self::UnsupportedTarget => f.write_str("unsupported bake preview target"),
            Self::UnsupportedAssignment => f.write_str("unsupported bake preview assignment"),
            Self::UnsupportedSource => f.write_str("unsupported bake preview source"),
            Self::StepPrecision { frame } => {
                write!(
                    f,
                    "bake step precision unavailable at frame {}",
                    frame.value()
                )
            }
            Self::Allocation => f.write_str("bake preview output could not be allocated"),
            Self::Project(e) => fmt::Display::fmt(e, f),
        }
    }
}

impl std::error::Error for BakePreviewError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Project(error) => Some(error),
            _ => None,
        }
    }
}

impl From<Error> for BakePreviewError {
    fn from(err: Error) -> Self {
        Self::Project(err)
    }
}

impl BakePreviewIntent {
    /// Evaluates the complete preview off the RT thread, on a read-only
    /// borrow of the live controller. Cancellation is polled before
    /// evaluation, between frames and before returning a complete result.
    ///
    /// # Errors
    /// Revision, support, range/budget, cancellation and evaluation failures
    /// return a typed denial; no partial series is returned.
    pub fn preview(
        self,
        controller: &ProjectController,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<BakePreview, BakePreviewError> {
        let samples = self.collect(controller, None, &mut cancelled)?;
        Ok(BakePreview {
            intent: self,
            samples,
        })
    }

    /// Auditions a proposed fixed random signal *instead of* the existing
    /// project-musical Macro/StepSeq signal, using the authored assignment transform, depth,
    /// reference and clamp. Uses absolute project frames, never rounded beats.
    /// Does not install a generator, write automation or change history.
    ///
    /// # Errors
    /// Same support, revision, budget and cancellation checks as [`Self::preview`].
    pub fn audition_uniform_hold_v1(
        self,
        controller: &ProjectController,
        preset: UniformHoldPresetV1,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<UniformHoldAudition, BakePreviewError> {
        let law = UniformHoldV1::new(preset.seed, preset.hold_frames);
        let samples = self.collect(controller, Some(law), &mut cancelled)?;
        Ok(UniformHoldAudition {
            intent: self,
            preset,
            samples,
        })
    }

    fn collect(
        self,
        controller: &ProjectController,
        law: Option<UniformHoldV1>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Vec<BakePreviewSample>, BakePreviewError> {
        let project = controller.live();
        if project.project_id != self.project {
            return Err(BakePreviewError::WrongProject);
        }
        let actual = controller.live_revision();
        if self.revision != actual {
            return Err(Error::StaleRevision {
                expected: self.revision.0,
                actual: actual.0,
            }
            .into());
        }
        self.collect_project(project, law, cancelled)
    }

    // Canonical per-frame law shared by read-only preview and fresh result
    // admission. The latter validates an explicit ProjectOp payload; persisted
    // results are not re-evaluated after later edits to their original source.
    fn collect_project(
        self,
        project: &Project,
        law: Option<UniformHoldV1>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Vec<BakePreviewSample>, BakePreviewError> {
        let count = self.point_count()?;
        check_cancelled(cancelled)?;
        let source = self.source(project, law.is_some())?;
        let mut smooth_proof = SmoothGridProof::prepare(project, self.target, source)?;
        let dynamic_depth = project
            .control
            .assignments
            .get(&self.assignment)
            .and_then(|assignment| assignment.depth_source)
            .filter(|&id| !fixed_project_depth(project, id));
        let base = TimeBase::new(1, self.sample_rate)
            .map_err(|_| Error::Validation("bake preview requires a nonzero sample rate".into()))?;
        let tempo = project.tempo_map.compile()?;
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(count)
            .map_err(|_| BakePreviewError::Allocation)?;
        let mut visiting = BTreeSet::new();
        for value in self.frames.start().value()..self.frames.end().value() {
            check_cancelled(cancelled)?;
            let frame = SessionFrame::new(value)?;
            let time = MediaTime::new(value, base);
            let beat = tempo
                .media_to_beat(time)
                .map(BeatPoint::from_beat)
                .map_err(|_| Error::Overflow)?;
            let audition = law.map(|law| {
                (
                    self.assignment,
                    law.sample_at(
                        HoldCoordinate {
                            tick: frame.value(),
                            epoch: 0,
                        },
                        HoldStream::Shared,
                    ),
                )
            });
            let position = ControlPosition::at(beat, time);
            let evaluation = eval_inner(
                project,
                self.target,
                position,
                None,
                audition,
                &mut visiting,
            )?;
            if law.is_none()
                && !exact_stepped_sample_matches(
                    source,
                    BeatPoint::from_beat(evaluation.position),
                    evaluation
                        .contributions
                        .first()
                        .map(|contribution| contribution.raw),
                )
            {
                return Err(BakePreviewError::StepPrecision { frame });
            }
            // A correct target-source discontinuity does not certify the
            // depth driver's raw sample. Verify its actual contributions on
            // their own exact grid; a previously baked value has no invented
            // contribution from the original, shadowed source.
            if let Some(driver) = dynamic_depth {
                certify_dynamic_depth_grid(project, driver, position, frame, &mut visiting)?;
            }
            if let Some(proof) = smooth_proof.as_mut() {
                proof.verify(position, frame, evaluation.host_normalized)?;
            }
            if !evaluation.reference.is_finite() || !evaluation.raw_total.is_finite() {
                return Err(
                    Error::Validation("bake preview encountered a nonfinite value".into()).into(),
                );
            }
            samples.push(BakePreviewSample {
                frame,
                beat,
                reference: evaluation.reference,
                host_normalized: evaluation.host_normalized,
            });
        }
        check_cancelled(cancelled)?;
        Ok(samples)
    }

    fn point_count(self) -> Result<usize, BakePreviewError> {
        let required = u64::try_from(self.frames.end().frames_since(self.frames.start())?)
            .map_err(|_| Error::Overflow)?;
        if required == 0 {
            return Err(BakePreviewError::EmptyRange);
        }
        let limit = self.max_points.min(MAX_BAKE_PREVIEW_POINTS);
        usize::try_from(required)
            .ok()
            .filter(|&count| count <= limit)
            .ok_or(BakePreviewError::PointBudget { required, limit })
    }

    fn source(self, project: &Project, audition: bool) -> Result<&SourceKind, BakePreviewError> {
        if project.baked_automation.contains_key(&self.target) {
            // Do not report a result already shadowing its source as an
            // independent original-assignment preview.
            return Err(BakePreviewError::UnsupportedAssignment);
        }
        let model = &project.control;
        let target = model
            .targets
            .get(&self.target)
            .ok_or_else(|| Error::NotFound(format!("param {}", self.target)))?;
        if target.kind != ValueKind::Continuous
            || target.capability.is_some()
            || target.time_scope == AutomationTimeScope::ProjectAbsolute
            || (audition && target.time_scope != AutomationTimeScope::ProjectMusical)
        {
            return Err(BakePreviewError::UnsupportedTarget);
        }
        let mut active = model
            .assignments
            .values()
            .filter(|assignment| assignment.target == self.target && assignment.enabled);
        let assignment = active
            .next()
            .ok_or(BakePreviewError::UnsupportedAssignment)?;
        if assignment.id != self.assignment
            || assignment.depth_source.is_some_and(|id| {
                audition
                    || (!fixed_project_depth(project, id)
                        && !qualified_musical_strip_depth(project, self.target, assignment, id))
            })
            || active.next().is_some()
        {
            return Err(BakePreviewError::UnsupportedAssignment);
        }
        let authored = model
            .sources
            .get(&assignment.source)
            .ok_or_else(|| Error::NotFound(format!("mod source {}", assignment.source)))?;
        let source = &authored.kind;
        let direct_smooth_strip = !audition
            && is_smooth_lfo(source)
            && assignment.depth_source.is_none()
            && authored.owner == ControlOwner::Project
            && is_internal_musical_strip(project, self.target);
        if !direct_smooth_strip
            && !matches!(
                source,
                SourceKind::Macro { .. } | SourceKind::StepSeq { .. }
            )
            && (audition
                || !matches!(
                    source,
                    SourceKind::RandomHoldV1 { .. }
                        | SourceKind::Lfo {
                            shape: LfoShape::Square,
                            ..
                        }
                ))
        {
            return Err(BakePreviewError::UnsupportedSource);
        }
        source.validate()?;
        Ok(source)
    }
}

// Decide eligibility once per pinned preview. eval_inner remains the only
// evaluator: a directly mapped project Macro is constant in this revision,
// but a nested depth driver or a time-varying source is not certified here.
// In particular a discrete driver's resolved value, not its raw
// base, determines the effective depth. Never treat automation as constant
// merely because this preview window does not intersect a written region.
fn fixed_project_depth(project: &Project, id: ParameterTargetId) -> bool {
    let control = &project.control;
    control.targets.get(&id).is_some_and(|driver| {
        driver.owner == ControlOwner::Project
            && driver.time_scope == AutomationTimeScope::ProjectMusical
            && driver.capability.is_none()
            && !project.baked_automation.contains_key(&id)
            && control
                .assignments
                .values()
                .filter(|a| a.target == id && a.enabled)
                .all(|a| {
                    a.depth_source.is_none()
                        && control.sources.get(&a.source).is_some_and(|s| {
                            s.owner == ControlOwner::Project
                                && matches!(s.kind, SourceKind::Macro { .. })
                        })
                })
            && !control
                .lanes
                .values()
                .any(|lane| lane.target == id && !lane.regions.is_empty())
    })
}

fn is_smooth_lfo(source: &SourceKind) -> bool {
    matches!(
        source,
        SourceKind::Lfo {
            shape: LfoShape::Sine | LfoShape::Triangle,
            ..
        }
    )
}

// For the newly admitted smooth source, the captured value must be exactly
// the existing prepared musical-control value at this frame. This is not an
// ideal continuous-wave or between-grid error claim. The one plan and scratch
// are made off RT and reused for every bounded preview/admission sample.
struct SmoothGridProof {
    plan: EvalPlan,
    binding: MusicalControlTarget,
    scratch: EvalScratch,
}

impl SmoothGridProof {
    fn prepare(
        project: &Project,
        target: ParameterTargetId,
        source: &SourceKind,
    ) -> Result<Option<Self>, BakePreviewError> {
        if !is_smooth_lfo(source) {
            return Ok(None);
        }
        let plan = ControlGraph::compile(project)?;
        let binding = plan.bind_project_musical(target)?;
        let scratch = plan.scratch();
        Ok(Some(Self {
            plan,
            binding,
            scratch,
        }))
    }

    fn verify(
        &mut self,
        position: ControlPosition,
        frame: SessionFrame,
        preview_value: f64,
    ) -> Result<(), BakePreviewError> {
        let prepared =
            self.plan
                .eval_bound_musical_rt_at(self.binding, position, &mut self.scratch)?;
        if !prepared.is_finite() || prepared.to_bits() != preview_value.to_bits() {
            return Err(Error::Validation(format!(
                "smooth bake preview differs from the prepared control value at frame {}",
                frame.value()
            ))
            .into());
        }
        Ok(())
    }
}

fn is_internal_musical_strip(project: &Project, id: ParameterTargetId) -> bool {
    project.control.targets.get(&id).is_some_and(|target| {
        matches!(target.owner, ControlOwner::Strip(strip) if project.routing.strips.contains_key(&strip))
            && matches!(target.role, ParameterRole::Fader | ParameterRole::Pan)
            && target.time_scope == AutomationTimeScope::ProjectMusical
            && target.kind == ValueKind::Continuous
            && target.capability.is_none()
    })
}

fn known_musical_depth_source(project: &Project, assignment: &ModulationAssignment) -> bool {
    project
        .control
        .sources
        .get(&assignment.source)
        .is_some_and(|source| {
            source.owner == ControlOwner::Project
                && matches!(
                    source.kind,
                    SourceKind::Macro { .. }
                        | SourceKind::StepSeq { .. }
                        | SourceKind::Lfo {
                            shape: LfoShape::Square,
                            ..
                        }
                )
                && source.kind.validate().is_ok()
        })
}

// The new capture authority is narrower than the existing internal runtime:
// one direct, exact depth contribution (or its retained baked result), no
// nested drivers/active raw driver lanes. This keeps the structured preview
// and prepared RT arithmetic in the same summation/order domain. It never
// changes the earlier fixed-project-depth or audition admission.
fn qualified_musical_strip_depth(
    project: &Project,
    receiver: ParameterTargetId,
    assignment: &ModulationAssignment,
    driver_id: ParameterTargetId,
) -> bool {
    if !is_internal_musical_strip(project, receiver)
        || !known_musical_depth_source(project, assignment)
    {
        return false;
    }
    let control = &project.control;
    let Some(driver) = control.targets.get(&driver_id) else {
        return false;
    };
    if driver.owner != ControlOwner::Project
        || driver.role != ParameterRole::Generic
        || driver.time_scope != AutomationTimeScope::ProjectMusical
        || driver.kind != ValueKind::Continuous
        || driver.capability.is_some()
        || control
            .lanes
            .values()
            .any(|lane| lane.target == driver_id && !lane.regions.is_empty())
    {
        return false;
    }
    let direct_input = |link: &ModulationAssignment| {
        link.target == driver_id
            && link.depth_source.is_none()
            && known_musical_depth_source(project, link)
    };
    let mut active = control
        .assignments
        .values()
        .filter(|link| link.enabled && link.target == driver_id);
    if active.next().is_some_and(|link| !direct_input(link)) || active.next().is_some() {
        return false;
    }
    if let Some(region) = project.baked_automation.get(&driver_id)
        && !control
            .assignments
            .get(&region.assignment())
            .is_some_and(direct_input)
    {
        return false;
    }
    control
        .assignments
        .values()
        .filter(|link| link.enabled && link.depth_source == Some(driver_id))
        .all(|link| {
            is_internal_musical_strip(project, link.target)
                && known_musical_depth_source(project, link)
        })
}

fn certify_dynamic_depth_grid(
    project: &Project,
    driver: ParameterTargetId,
    position: ControlPosition,
    frame: SessionFrame,
    visiting: &mut BTreeSet<ParameterTargetId>,
) -> Result<(), BakePreviewError> {
    let evaluated = eval_inner(project, driver, position, None, None, visiting)?;
    for contribution in &evaluated.contributions {
        let source = project
            .control
            .sources
            .get(&contribution.source)
            .ok_or_else(|| Error::NotFound(format!("depth source {}", contribution.source)))?;
        if !exact_stepped_sample_matches(
            &source.kind,
            BeatPoint::from_beat(evaluated.position),
            Some(contribution.raw),
        ) {
            return Err(BakePreviewError::StepPrecision { frame });
        }
    }
    if !evaluated.reference.is_finite()
        || !evaluated.raw_total.is_finite()
        || !evaluated.host_normalized.is_finite()
    {
        return Err(Error::Validation("bake depth encountered a nonfinite value".into()).into());
    }
    Ok(())
}

fn check_cancelled(cancelled: &mut impl FnMut() -> bool) -> Result<(), BakePreviewError> {
    if cancelled() {
        Err(BakePreviewError::Cancelled)
    } else {
        Ok(())
    }
}

// Verify discontinuous signals against the exact scope-resolved beat without
// substituting new values into the control evaluator or inventing interpolation.
fn exact_stepped_sample_matches(source: &SourceKind, beat: BeatPoint, actual: Option<f64>) -> bool {
    let expected = match source {
        SourceKind::StepSeq { values, step } => exact_step_value(beat, *step, values),
        SourceKind::Lfo {
            rate,
            shape: LfoShape::Square,
            bipolar,
        } => {
            // The period was validated in source(). All factors are i64 × u32,
            // including the doubled remainder, well within i128.
            let position = i128::from(beat.num()) * i128::from(rate.den());
            let period = i128::from(rate.num()) * i128::from(beat.den());
            if period <= 0 {
                return false;
            }
            let high = position.rem_euclid(period) * 2 < period;
            Some(if high {
                1.0
            } else if *bipolar {
                -1.0
            } else {
                0.0
            })
        }
        _ => return true,
    };
    actual
        .zip(expected)
        .is_some_and(|(evaluated, exact)| evaluated.to_bits() == exact.to_bits())
}

// Only certifies the StepSeq discontinuity against the rational beat grid.
// Overall values always come from evaluate_control; this is not a second mixer.
fn exact_step_value(beat: BeatPoint, step: BeatPoint, values: &[f64]) -> Option<f64> {
    let cell = exact_grid_cell(beat, step)?;
    let length = i64::try_from(values.len()).ok()?;
    let index = usize::try_from(cell.checked_rem_euclid(length)?).ok()?;
    values.get(index).copied()
}

// Use the authored beat width directly, not PPQN rounding. Both cross
// products fit in i128; a positive width makes Euclidean division floor
// toward negative infinity. A coordinate outside i64 is unavailable.
fn exact_grid_cell(beat: BeatPoint, width: BeatPoint) -> Option<i64> {
    if width.num() <= 0 {
        return None;
    }
    let position = i128::from(beat.num()) * i128::from(width.den());
    let period = i128::from(width.num()) * i128::from(beat.den());
    i64::try_from(position.div_euclid(period)).ok()
}

#[cfg(test)]
mod tests {
    use ruviform_media_core::{Ppqn, Tick, TickPosition};

    use super::{BeatPoint, MediaTime, TimeBase, exact_grid_cell, exact_step_value};
    use crate::control::{AutomationTimeScope, ControlOwner, resolve_scope_pos};
    use crate::{Project, ProjectId};

    fn beat(num: i64, den: u32) -> BeatPoint {
        BeatPoint::new(num, den).unwrap()
    }

    #[test]
    fn signed_grid_cells_do_not_round_through_f64_or_saturate() {
        for (position, width, expected) in [
            (beat(-7, 9), beat(2, 3), -2),
            (beat(-2, 3), beat(2, 3), -1),
            (beat(-1, 3), beat(2, 3), -1),
            (BeatPoint::ZERO, beat(2, 3), 0),
            (beat(1, 3), beat(2, 3), 0),
            (beat(2, 3), beat(2, 3), 1),
            (
                beat(9_007_199_254_740_993, 1),
                beat(3, 1),
                3_002_399_751_580_331,
            ),
            (beat(i64::MIN, 1), beat(1, 1), i64::MIN),
            (beat(i64::MAX, 1), beat(1, 1), i64::MAX),
        ] {
            assert_eq!(exact_grid_cell(position, width), Some(expected));
        }
    }

    #[test]
    fn invalid_or_unrepresentable_grid_does_not_mint_a_zero_cell() {
        let position = beat(1, 1);
        for invalid in [BeatPoint::ZERO, beat(-1, 3)] {
            assert_eq!(exact_grid_cell(position, invalid), None);
        }
        for extreme in [i64::MIN, i64::MAX] {
            assert_eq!(exact_grid_cell(beat(extreme, 1), beat(1, u32::MAX)), None);
        }
        assert!(exact_step_value(position, beat(1, 1), &[]).is_none());
    }

    #[test]
    fn equivalent_ppqn_spellings_select_identical_cells() {
        let q480 = Ppqn::new(480).unwrap();
        let q960 = Ppqn::new(960).unwrap();
        let width = beat(2, 3);
        for (ticks_480, ticks_960, expected) in [
            (-481, -962, -2),
            (-320, -640, -1),
            (-319, -638, -1),
            (319, 638, 0),
            (320, 640, 1),
        ] {
            let a = BeatPoint::from_beat(TickPosition::new(Tick::new(ticks_480), q480).to_beat());
            let b = BeatPoint::from_beat(TickPosition::new(Tick::new(ticks_960), q960).to_beat());
            assert_eq!(a, b);
            assert_eq!(exact_grid_cell(a, width), Some(expected));
            assert_eq!(exact_grid_cell(b, beat(4, 6)), Some(expected));
        }
    }

    #[test]
    fn tempo_and_project_musical_scope_keep_signed_preroll_boundaries() {
        let project = Project::new(ProjectId::new(136), "grid oracle");
        let tempo = project.tempo_map.compile().unwrap();
        let base = TimeBase::new(1, 48_000).unwrap();
        let width = beat(2, 3);
        let values = [0.25, 0.5, 0.75];
        // Default 120 BPM: frames +/-16,000 are exactly +/-2/3 beat.
        // Use signed media time, not the recording SessionFrame type.
        for (frame, expected, value) in [
            (-16_001, -2, 0.5_f64),
            (-16_000, -1, 0.75),
            (-15_999, -1, 0.75),
            (-1, -1, 0.75),
            (0, 0, 0.25),
            (15_999, 0, 0.25),
            (16_000, 1, 0.5),
        ] {
            let beat =
                BeatPoint::from_beat(tempo.media_to_beat(MediaTime::new(frame, base)).unwrap());
            let position = resolve_scope_pos(
                &project,
                ControlOwner::Project,
                AutomationTimeScope::ProjectMusical,
                beat,
            )
            .unwrap();
            assert_eq!(exact_grid_cell(position, width), Some(expected));
            assert_eq!(
                exact_step_value(position, width, &values).map(f64::to_bits),
                Some(value.to_bits())
            );
        }
    }
}

#[cfg(test)]
mod smooth_proof_tests {
    use super::*;
    use crate::MASTER_FADER_RAW;

    #[test]
    fn smooth_proof_refuses_any_nonidentical_prepared_value() {
        let project = Project::new(ProjectId::new(19), "smooth proof");
        let target = ParameterTargetId::new(MASTER_FADER_RAW);
        let source = SourceKind::Lfo {
            rate: BeatPoint::new(2, 375).unwrap(),
            shape: LfoShape::Sine,
            bipolar: false,
        };
        let mut proof = SmoothGridProof::prepare(&project, target, &source)
            .unwrap()
            .unwrap();
        let frame = SessionFrame::ZERO;
        let pos = ControlPosition::at(
            BeatPoint::ZERO,
            MediaTime::new(0, TimeBase::new(1, 48_000).unwrap()),
        );
        proof.verify(pos, frame, 1.0).unwrap();
        assert!(matches!(
            proof.verify(pos, frame, 0.9999),
            Err(BakePreviewError::Project(Error::Validation(_)))
        ));
    }
}

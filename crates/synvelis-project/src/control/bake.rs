//! Read-only, sample-grid modulation preview. This is not an Automation write API.

use std::fmt;

use ruviform_media_core::{MediaTime, TimeBase};

use super::{AutomationTimeScope, BeatPoint, SourceKind, ValueKind, evaluate_control};
use crate::{
    Error, ModulationAssignmentId, ParameterTargetId, Project, ProjectController, ProjectId,
    ProjectRevision, SessionFrame, SessionRange,
};

/// Maximum frames (and therefore samples) in a single preview.
pub const MAX_BAKE_PREVIEW_POINTS: usize = 65_536;

/// One preview of one explicit Macro/StepSeq assignment on a validated project.
///
/// Frames are relative to the project's media-time zero at the requested rate.
/// The scope is internal, continuous, project-musical targets. The named
/// assignment must be the only enabled assignment on the target; its current
/// Reference (base or automation) is read as-is, with no live gesture override.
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
    /// The target is not a continuous project-musical internal parameter.
    UnsupportedTarget,
    /// The named assignment is not the sole enabled assignment, or has a depth driver.
    UnsupportedAssignment,
    /// This source kind is not yet supported.
    UnsupportedSource,
    /// The evaluator's lossy source position changed a step value.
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
        let count = self.point_count()?;
        check_cancelled(&mut cancelled)?;
        let source = self.source(project)?;
        let base = TimeBase::new(1, self.sample_rate)
            .map_err(|_| Error::Validation("bake preview requires a nonzero sample rate".into()))?;
        let tempo = project.tempo_map.compile()?;
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(count)
            .map_err(|_| BakePreviewError::Allocation)?;
        for value in self.frames.start().value()..self.frames.end().value() {
            check_cancelled(&mut cancelled)?;
            let frame = SessionFrame::new(value)?;
            let beat = tempo
                .media_to_beat(MediaTime::new(value, base))
                .map(BeatPoint::from_beat)
                .map_err(|_| Error::Overflow)?;
            let evaluation = evaluate_control(project, self.target, beat, None)?;
            if let SourceKind::StepSeq { values, step } = source {
                let exact = exact_step_value(beat, *step, values);
                if evaluation
                    .contributions
                    .first()
                    .is_none_or(|actual| Some(actual.raw.to_bits()) != exact.map(f64::to_bits))
                {
                    return Err(BakePreviewError::StepPrecision { frame });
                }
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
        check_cancelled(&mut cancelled)?;
        Ok(BakePreview {
            intent: self,
            samples,
        })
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

    fn source(self, project: &Project) -> Result<&SourceKind, BakePreviewError> {
        let model = &project.control;
        let target = model
            .targets
            .get(&self.target)
            .ok_or_else(|| Error::NotFound(format!("param {}", self.target)))?;
        if target.kind != ValueKind::Continuous
            || target.time_scope != AutomationTimeScope::ProjectMusical
            || target.capability.is_some()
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
            || assignment.depth_source.is_some()
            || active.next().is_some()
        {
            return Err(BakePreviewError::UnsupportedAssignment);
        }
        let source = &model
            .sources
            .get(&assignment.source)
            .ok_or_else(|| Error::NotFound(format!("mod source {}", assignment.source)))?
            .kind;
        if !matches!(
            source,
            SourceKind::Macro { .. } | SourceKind::StepSeq { .. }
        ) {
            return Err(BakePreviewError::UnsupportedSource);
        }
        source.validate()?;
        Ok(source)
    }
}

fn check_cancelled(cancelled: &mut impl FnMut() -> bool) -> Result<(), BakePreviewError> {
    if cancelled() {
        Err(BakePreviewError::Cancelled)
    } else {
        Ok(())
    }
}

// Only certifies the StepSeq discontinuity against the rational beat grid.
// Overall values always come from evaluate_control; this is not a second mixer.
fn exact_step_value(beat: BeatPoint, step: BeatPoint, values: &[f64]) -> Option<f64> {
    let num = i128::from(beat.num()) * i128::from(step.den());
    let den = i128::from(step.num()) * i128::from(beat.den());
    let exact_index = i64::try_from(num.div_euclid(den)).ok()?;
    let length = i64::try_from(values.len()).ok()?;
    let index = usize::try_from(exact_index.rem_euclid(length)).ok()?;
    values.get(index).copied()
}

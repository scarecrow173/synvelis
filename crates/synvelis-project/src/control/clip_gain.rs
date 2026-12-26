//! Finite direct musical audio `ClipGain` contract.
//! Ownership is a placement identity, never the shared decoded `SourceId`.

use ruviform_media_core::{MediaTime, TimeBase};

use super::{
    AutomationTimeScope, BeatPoint, BeatRange, ControlOwner, LfoShape, ParameterRole, SourceKind,
};
use crate::{
    ClipExtent, ClipId, Error, MusicalTick, ParameterTargetId, PlaybackMapping, Project,
    SessionFrame, SessionRange, TickTimeMapping, TimeAnchor,
};

fn invalid(detail: &str) -> Error {
    Error::ScopeUnavailable {
        detail: detail.into(),
    }
}

/// The explicit direct normalized amplitude target, if one was authored.
/// Legacy clips without this role keep unity gain.
#[must_use]
pub fn target_of(project: &Project, clip: ClipId) -> Option<ParameterTargetId> {
    project
        .control
        .targets
        .values()
        .find(|target| {
            target.owner == ControlOwner::Clip(clip) && target.role == ParameterRole::ClipGain
        })
        .map(|target| target.id)
}

pub(crate) fn validate_owner(project: &Project, owner: ControlOwner) -> Result<ClipId, Error> {
    let ControlOwner::Clip(id) = owner else {
        return Err(invalid("ClipGain requires a Clip owner"));
    };
    let clip = project
        .clips
        .get(&id)
        .ok_or_else(|| Error::NotFound(format!("clip {id}")))?;
    if !project.sources.contains_key(&clip.source_id)
        || !matches!(clip.placement.anchor, TimeAnchor::Musical(start) if start.value() >= 0)
        || !matches!(clip.placement.extent, ClipExtent::Musical(extent) if extent.value() > 0)
        || clip.playback.mapping != PlaybackMapping::Natural
    {
        return Err(invalid(
            "ClipGain requires direct nonnegative musical Natural audio",
        ));
    }
    Ok(id)
}

/// Checks the finite direct recipe; never reinterpret another owner's
/// parameter, absolute or independent-loop signal as a clip gain.
///
/// # Errors
/// Unknown/foreign target, unsupported owner, indirect/foreign/ambiguous
/// modulation, or a raw lane outside the clip's musical extent.
pub fn validate_inputs(project: &Project, target: ParameterTargetId) -> Result<ClipId, Error> {
    let parameter = project
        .control
        .targets
        .get(&target)
        .ok_or_else(|| Error::NotFound(format!("param {target}")))?;
    if parameter.role != ParameterRole::ClipGain
        || parameter.time_scope != AutomationTimeScope::ClipLocal
        || !super::canonical_internal_spec_deviations(parameter).is_empty()
    {
        return Err(invalid("invalid ClipGain target"));
    }
    let clip = validate_owner(project, parameter.owner)?;
    let absolute = super::clip_musical_range(project, clip)?;
    let extent = absolute.end().checked_sub(absolute.start())?;
    if project
        .control
        .lanes
        .values()
        .filter(|lane| lane.target == target)
        .flat_map(|lane| &lane.regions)
        .any(|region| region.range.start() < BeatPoint::ZERO || region.range.end() > extent)
    {
        return Err(invalid("ClipGain raw lane exceeds the owning placement"));
    }
    let mut enabled = 0;
    for assignment in project.control.assignments.values() {
        if assignment.depth_source == Some(target) {
            return Err(invalid("ClipGain is not a depth driver"));
        }
        if assignment.target != target {
            continue;
        }
        let supported = assignment.depth_source.is_none()
            && project
                .control
                .sources
                .get(&assignment.source)
                .is_some_and(|source| {
                    (matches!(source.owner, ControlOwner::Project)
                        || source.owner == ControlOwner::Clip(clip))
                        && matches!(
                            source.kind,
                            SourceKind::Macro { .. }
                                | SourceKind::StepSeq { .. }
                                | SourceKind::Lfo {
                                    shape: LfoShape::Square,
                                    ..
                                }
                        )
                });
        if !supported {
            return Err(invalid("unsupported ClipGain source or depth scope"));
        }
        if assignment.enabled {
            enabled += 1;
            if enabled > 1 {
                return Err(invalid("ClipGain admits one enabled direct assignment"));
            }
        }
    }
    if project
        .control
        .controller_mappings
        .values()
        .any(|row| row.target == target)
    {
        return Err(invalid("ClipGain controller routing is not yet supported"));
    }
    Ok(clip)
}

pub(crate) fn validate_all(project: &Project) -> Result<(), Error> {
    for target in project
        .control
        .targets
        .values()
        .filter(|t| t.role == ParameterRole::ClipGain)
    {
        validate_inputs(project, target.id)?;
    }
    Ok(())
}

/// Exact qualified clip coordinate at one sample rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipGainGrid {
    /// Whole placement in project musical beats.
    pub beats: BeatRange,
    /// Whole placement in project frames, on that exact grid.
    pub frames: SessionRange,
}

/// Initial finite constant-tempo, frame-aligned placement.
/// A rounded/partially mapped clip does not claim exact capture.
///
/// # Errors
/// Unsupported clip, rate, tempo map or non-representable/unaligned boundary.
pub fn exact_grid(project: &Project, clip: ClipId, rate: u32) -> Result<ClipGainGrid, Error> {
    validate_owner(project, ControlOwner::Clip(clip))?;
    let TimeAnchor::Musical(anchor) = project.clips[&clip].placement.anchor else {
        return Err(invalid("ClipGain placement lost its musical anchor"));
    };
    grid_at(project, clip, anchor, rate)
}

pub(crate) fn grid_at(
    project: &Project,
    clip: ClipId,
    anchor: MusicalTick,
    rate: u32,
) -> Result<ClipGainGrid, Error> {
    let [tempo] = project.tempo_map.tempo_events.as_slice() else {
        return Err(invalid("ClipGain first grid requires a constant tempo"));
    };
    if tempo.tick != 0 || anchor.value() < 0 {
        return Err(invalid(
            "ClipGain requires a nonnegative constant grid from zero",
        ));
    }
    let owner = project
        .clips
        .get(&clip)
        .ok_or_else(|| Error::NotFound(format!("clip {clip}")))?;
    let ClipExtent::Musical(extent) = owner.placement.extent else {
        return Err(invalid("ClipGain lost its musical extent"));
    };
    let end = anchor.checked_add(extent.value())?;
    let beats = super::musical_range_at(project, anchor, end)?;
    let mapping = TickTimeMapping::new(&project.tempo_map)?;
    let tempo_map = project.tempo_map.compile()?;
    let base = TimeBase::new(1, rate).map_err(|_| Error::Overflow)?;
    let frame = |tick, beat| {
        let value = mapping.tick_to_media(tick, 1, rate)?.value();
        if tempo_map
            .media_to_beat(MediaTime::new(value, base))
            .map(BeatPoint::from_beat)
            .ok()
            != Some(beat)
        {
            return Err(invalid(
                "ClipGain requires exact frame-aligned placement boundaries",
            ));
        }
        SessionFrame::new(value)
    };
    let frames = SessionRange::try_new(frame(anchor, beats.start())?, frame(end, beats.end())?)?;
    Ok(ClipGainGrid { beats, frames })
}

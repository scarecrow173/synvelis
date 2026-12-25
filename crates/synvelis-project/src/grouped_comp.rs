//! Explicit cross-track adoption of already existing recorded-Take comps.
//! Correspondence is the recorded Session/Pass and actual session-frame
//! projection, never geometric coincidence or a claimed hardware phase lock.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    ClockEpochId, CompCandidateRef, CompId, CompOp, CompProvenance, Error, FadeShape, IdGenerator,
    Operation, PlaybackMapping, Project, ProjectRange, ProjectTime, RecordingPassId,
    RecordingSessionId, SessionRange, SessionState, SourceBinding, SourceFrame, SourceId,
    SourceState, TakeGroupId, TakeId, TakeState, project::AssetDigest, project_comp,
};

fn invalid(reason: &str) -> Error {
    Error::Validation(format!("grouped comp: {reason}"))
}

/// One explicitly chosen existing lane-side take group and alternative comp.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupedCompMember {
    /// Stable existing take group.
    pub take_group_id: TakeGroupId,
    /// Explicit existing alternative; no inferred "next take".
    pub comp_id: CompId,
}

/// Activate all selected corresponding recorded comps as one Project edit.
/// This is a transient command, not a new persisted track-link registry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivateGroupedComp {
    /// At least two distinct tracks/lane-side groups.
    pub members: Vec<GroupedCompMember>,
}

/// Required actual canonical media facts for the storage-aware Product entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupedCompMedia {
    /// Stable recorded Source, independently verified in selected bundle.
    pub source_id: SourceId,
    /// Actual media must decode at this common source rate.
    pub sample_rate: u32,
    /// Exclusive end of the longest required projected source window.
    pub required_end: SourceFrame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReadCoordinate {
    session: RecordingSessionId,
    pass: RecordingPassId,
    epoch: ClockEpochId,
    range: SessionRange,
}

#[derive(Clone, Debug, PartialEq)]
struct SegmentCoordinate {
    project_range: ProjectRange,
    read: Option<ReadCoordinate>,
}

#[derive(Clone, Debug, PartialEq)]
struct TransitionCoordinate {
    boundary: ProjectTime,
    overlap: ProjectRange,
    fade_out: FadeShape,
    fade_in: FadeShape,
    left: Option<ReadCoordinate>,
    right: Option<ReadCoordinate>,
}

#[derive(Clone, Debug)]
struct Correspondence {
    target: ProjectRange,
    source_rate: u32,
    segments: Vec<SegmentCoordinate>,
    transitions: Vec<TransitionCoordinate>,
}

impl Correspondence {
    fn matches(&self, other: &Self) -> bool {
        self.target == other.target
            && self.source_rate == other.source_rate
            && self.segments == other.segments
            && self.transitions.len() == other.transitions.len()
            // Transition registry insertion order is not musical ordering.
            && self.transitions.iter().all(|t| other.transitions.contains(t))
    }
}

fn committed_take(
    project: &Project,
    take_id: TakeId,
) -> Result<(&crate::Take, &crate::CaptureStream), Error> {
    let take = project
        .recording
        .takes
        .get(&take_id)
        .ok_or_else(|| invalid("take missing"))?;
    let stream = project
        .recording
        .streams
        .get(&take.stream_id)
        .ok_or_else(|| invalid("capture stream missing"))?;
    let source = project
        .sources
        .get(&take.source_id)
        .ok_or_else(|| invalid("recorded source missing"))?;
    let applied = project
        .recording
        .applied_commits
        .get(&take.session_id)
        .ok_or_else(|| invalid("recording commit evidence missing"))?;
    if take.state != TakeState::Verified
        || source.state < SourceState::Committed
        || project
            .recording
            .sessions
            .get(&take.session_id)
            .is_none_or(|s| s.state != SessionState::Finalized)
        || project
            .assets
            .get(&source.asset_id)
            .is_none_or(|a| a.digest != source.content_digest)
        || !AssetDigest::parse(&source.content_digest).is_content_addressed()
        || !applied.take_ids.contains(&take_id)
        || !applied.source_ids.contains(&take.source_id)
        || project
            .recording
            .passes
            .get(&take.pass_id)
            .is_none_or(|pass| pass.session_id != take.session_id)
        || !project.clock_epochs.contains_key(&stream.clock_epoch_id)
        || stream.session_id != take.session_id
        || stream.lane_id != take.lane_id
    {
        return Err(invalid(
            "actual verified recording/commit or source identity differs",
        ));
    }
    Ok((take, stream))
}

// The source window may span several contiguous captured fragments. Every
// consumed portion must map one-to-one to contiguous *actual* session frames.
// Coincident Project ranges alone cannot establish this correspondence.
fn session_coordinates(
    project: &Project,
    take_id: TakeId,
    window: crate::SourceRange,
) -> Result<ReadCoordinate, Error> {
    if window.is_empty() {
        return Err(invalid("empty source coverage"));
    }
    let (take, stream) = committed_take(project, take_id)?;
    let mut segments = take
        .segment_ids
        .iter()
        .map(|id| {
            project
                .recording
                .segments
                .get(id)
                .ok_or_else(|| invalid("capture segment missing"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    segments.sort_by_key(|s| s.source_range.start());
    let mut source_cursor = window.start();
    let mut first_session = None;
    let mut session_cursor = None;
    for segment in segments {
        let Some(part) = segment.source_range.intersection(&window) else {
            continue;
        };
        if part.start() != source_cursor
            || segment.stream_id != take.stream_id
            || segment.pass_id != take.pass_id
            || segment.source_id != take.source_id
            || segment
                .session_range
                .end()
                .frames_since(segment.session_range.start())?
                != segment
                    .source_range
                    .end()
                    .frames_since(segment.source_range.start())?
        {
            return Err(invalid(
                "ambiguous, missing or non-one-to-one capture coverage",
            ));
        }
        let start = segment
            .session_range
            .start()
            .checked_add(part.start().frames_since(segment.source_range.start())?)?;
        let end = start.checked_add(part.end().frames_since(part.start())?)?;
        if session_cursor.is_some_and(|previous| previous != start) {
            return Err(invalid("capture session window is not contiguous"));
        }
        first_session.get_or_insert(start);
        session_cursor = Some(end);
        source_cursor = part.end();
    }
    if source_cursor != window.end() {
        return Err(invalid("source window lacks complete recorded coverage"));
    }
    Ok(ReadCoordinate {
        session: take.session_id,
        pass: take.pass_id,
        epoch: stream.clock_epoch_id,
        range: SessionRange::try_new(
            first_session.ok_or_else(|| invalid("empty capture coverage"))?,
            session_cursor.ok_or_else(|| invalid("empty capture coverage"))?,
        )?,
    })
}

fn binding_coordinate(
    project: &Project,
    take: Option<TakeId>,
    binding: Option<&SourceBinding>,
    media: &mut BTreeMap<SourceId, SourceFrame>,
) -> Result<Option<ReadCoordinate>, Error> {
    match (take, binding) {
        (None, None) => Ok(None),
        (Some(take_id), Some(binding)) if binding.mapping == PlaybackMapping::Natural => {
            if project
                .recording
                .takes
                .get(&take_id)
                .is_none_or(|take| take.source_id != binding.source_id)
            {
                return Err(invalid(
                    "the projected binding is not the recorded Take Source",
                ));
            }
            let coordinate = session_coordinates(project, take_id, binding.window)?;
            media
                .entry(binding.source_id)
                .and_modify(|end| *end = (*end).max(binding.window.end()))
                .or_insert(binding.window.end());
            Ok(Some(coordinate))
        }
        _ => Err(invalid(
            "grouped activation requires recorded Natural Take windows or explicit Silence",
        )),
    }
}

fn candidate_take(candidate: &CompCandidateRef) -> Result<Option<TakeId>, Error> {
    match candidate {
        CompCandidateRef::Take { take_id, .. } => Ok(Some(*take_id)),
        CompCandidateRef::Silence => Ok(None),
        CompCandidateRef::ExistingSource { .. } => Err(invalid(
            "an arbitrary ExistingSource is not a corresponding recorded Pass",
        )),
    }
}

fn correspondence(
    project: &Project,
    member: GroupedCompMember,
    media: &mut BTreeMap<SourceId, SourceFrame>,
) -> Result<Correspondence, Error> {
    CompOp::SetActiveComp {
        take_group_id: member.take_group_id,
        comp_id: Some(member.comp_id),
    }
    .validate(project)?;
    let group = project
        .comp
        .take_groups
        .get(&member.take_group_id)
        .ok_or_else(|| invalid("take group missing"))?;
    let effective = project_comp(project, member.comp_id)?;
    let mut segments = Vec::with_capacity(effective.segments.len());
    for segment in effective.segments {
        let take = match segment.provenance {
            CompProvenance::Take(id) => Some(id),
            CompProvenance::Silence => None,
            CompProvenance::ExistingSource(_) => {
                return Err(invalid(
                    "arbitrary ExistingSource has no corresponding recorded Pass",
                ));
            }
        };
        let read = binding_coordinate(project, take, segment.binding.as_ref(), media)?;
        segments.push(SegmentCoordinate {
            project_range: segment.project_range,
            read,
        });
    }
    if segments.iter().all(|r| r.read.is_none()) {
        return Err(invalid("no corresponding recorded Take selected"));
    }
    let mut transitions = Vec::with_capacity(effective.transitions.len());
    for transition in effective.transitions {
        let original = project
            .comp
            .transitions
            .get(&transition.transition_id)
            .ok_or_else(|| invalid("transition missing"))?;
        let left = project
            .comp
            .regions
            .get(&original.left_region_id)
            .ok_or_else(|| invalid("transition region missing"))?;
        let right = project
            .comp
            .regions
            .get(&original.right_region_id)
            .ok_or_else(|| invalid("transition region missing"))?;
        let l = binding_coordinate(
            project,
            candidate_take(&left.candidate)?,
            transition.left.as_ref(),
            media,
        )?;
        let r = binding_coordinate(
            project,
            candidate_take(&right.candidate)?,
            transition.right.as_ref(),
            media,
        )?;
        transitions.push(TransitionCoordinate {
            boundary: transition.boundary,
            overlap: transition.overlap_range,
            fade_out: transition.fade_out,
            fade_in: transition.fade_in,
            left: l,
            right: r,
        });
    }
    Ok(Correspondence {
        target: group.target_range,
        source_rate: group.source_rate,
        segments,
        transitions,
    })
}

impl ActivateGroupedComp {
    /// Validate all explicit selected Track/Comp, source/session/Pass/clock
    /// and transition coordinates, and return the canonical media required
    /// for the storage-aware product caller to check before commit.
    /// # Errors
    /// Missing/duplicate/ambiguous selection, differing recorded provenance
    /// or ranges, frozen track, unsupported mapping or incomplete evidence.
    pub fn required_media(&self, project: &Project) -> Result<Vec<GroupedCompMedia>, Error> {
        if self.members.len() < 2 {
            return Err(invalid("select at least two distinct tracks"));
        }
        let mut group_ids = BTreeSet::new();
        let mut track_ids = BTreeSet::new();
        let mut media = BTreeMap::new();
        let mut reference: Option<Correspondence> = None;
        for &member in &self.members {
            let group = project
                .comp
                .take_groups
                .get(&member.take_group_id)
                .ok_or_else(|| invalid("take group missing"))?;
            let lane = project
                .lanes
                .get(&group.owner_lane_id)
                .ok_or_else(|| invalid("take group lane missing"))?;
            if !group_ids.insert(member.take_group_id)
                || !track_ids.insert(lane.track_id)
                || project.frozen_tracks.contains_key(&lane.track_id)
            {
                return Err(invalid("duplicate track/group or frozen track"));
            }
            let candidate = correspondence(project, member, &mut media)?;
            if reference
                .as_ref()
                .is_some_and(|basis| !basis.matches(&candidate))
            {
                return Err(invalid(
                    "corresponding Project/Pass/Clock/session windows differ",
                ));
            }
            if reference.is_none() {
                reference = Some(candidate);
            }
        }
        let rate = reference
            .ok_or_else(|| invalid("no reference group"))?
            .source_rate;
        Ok(media
            .into_iter()
            .map(|(source_id, required_end)| GroupedCompMedia {
                source_id,
                sample_rate: rate,
                required_end,
            })
            .collect())
    }
}

impl Operation for ActivateGroupedComp {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        self.required_media(project)?;
        Ok(())
    }

    fn apply(&self, project: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error> {
        // The existing ProjectController executes this only after whole
        // selection validation and on one scratch Project. Neither an
        // earlier member nor a failed later switch can become visible.
        for member in &self.members {
            CompOp::SetActiveComp {
                take_group_id: member.take_group_id,
                comp_id: Some(member.comp_id),
            }
            .apply(project, ids)?;
        }
        Ok(())
    }
}

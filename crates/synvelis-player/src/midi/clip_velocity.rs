//! Compare one original PPQN SMF note's velocity in a single playable clip.

use std::fmt;

use ruviform_media_core::{MidiEvent, TimeBase};
use synvelis_project::smf::{SmfNoteBinding, SmfNoteBindingError};
use synvelis_project::{
    ClipId, Error, MidiCompSelection, MidiControllerLane, MidiControllerLanes, MidiPlanAction,
    Project, TickTimeMapping, compile_midi_comp,
};

use super::{
    MidiCompileError, NoteWireOverride, compile_midi_events_with_override, verified_clip_overrides,
};
use crate::lowering::{EngineConfig, plan_midi_clips};

/// A non-RT pair of MIDI wire streams; neither is installed or rendered.
/// Both use the original verified channel for the edited note (on and off).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmfClipVelocityPreview {
    /// Exact clip used for both arms, never all clips sharing its source.
    pub clip: ClipId,
    /// Original note and its verified source provenance.
    pub binding: SmfNoteBinding,
    /// Requested Note On velocity for the candidate stream.
    pub candidate_velocity: u8,
    /// Sample rate and stereo/block context used by the existing clip planner.
    pub engine: EngineConfig,
    /// Frame-resolved Note On.
    pub note_on_frame: i64,
    /// Planned Note Off (may be clipped to the end of the phrase).
    pub note_off_frame: i64,
    /// Same clip, immutable original velocity, source channel verified.
    pub baseline_events: Vec<(i64, MidiEvent)>,
    /// Same stream with only the bound occurrence's velocity changed.
    pub candidate_events: Vec<(i64, MidiEvent)>,
}

/// Reasons why a clip-scoped candidate cannot be prepared.
#[derive(Debug)]
#[non_exhaustive]
pub enum SmfClipVelocityPreviewError {
    /// Velocity 0 is a Note Off; values above 127 are outside MIDI 1.
    Velocity,
    /// The requested original occurrence no longer binds unambiguously.
    Binding(SmfNoteBindingError),
    /// The expected source/original/note no longer matches this clip.
    StaleBinding,
    /// Existing lowering cannot play this clip or its phrase excludes the note.
    UnplayableClip,
    /// The existing musical plan cannot be compiled.
    Plan(Error),
    /// The existing wire compiler refused the result.
    Wire(MidiCompileError),
}

impl fmt::Display for SmfClipVelocityPreviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Velocity => f.write_str("candidate Note On velocity must be 1 through 127"),
            Self::Binding(error) => fmt::Display::fmt(error, f),
            Self::StaleBinding => {
                f.write_str("original note binding changed or belongs to another clip source")
            }
            Self::UnplayableClip => {
                f.write_str("clip or selected onset is not in the playable MIDI plan")
            }
            Self::Plan(error) => fmt::Display::fmt(error, f),
            Self::Wire(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for SmfClipVelocityPreviewError {}

/// Prepare a bounded in-memory audition candidate. The request does not
/// mutate any source, project, clip, snapshot, pending transport, or asset.
/// The expected proof must still match the whole original fingerprint and
/// stable identity. Ambiguous imported notes are refused rather than guessed.
///
/// # Errors
/// Invalid proposed velocity, stale/ambiguous provenance, excluded clip/note,
/// or a failure in the existing musical or wire compiler.
pub fn preview_smf_clip_velocity(
    project: &Project,
    engine: EngineConfig,
    clip: ClipId,
    expected: &SmfNoteBinding,
    velocity: u8,
) -> Result<SmfClipVelocityPreview, SmfClipVelocityPreviewError> {
    use SmfClipVelocityPreviewError as PreviewError;

    if !(1..=127).contains(&velocity) {
        return Err(PreviewError::Velocity);
    }
    if project
        .clips
        .get(&clip)
        .is_none_or(|candidate| candidate.source_id != expected.source)
    {
        return Err(PreviewError::StaleBinding);
    }
    let binding = project
        .preview_smf_note_binding(expected.source, expected.onset)
        .map_err(PreviewError::Binding)?;
    if binding != *expected {
        return Err(PreviewError::StaleBinding);
    }

    let (clips, _) = plan_midi_clips(project, &engine);
    let selection = MidiCompSelection {
        regions: vec![
            clips
                .into_iter()
                .find(|plan| plan.clip_id == clip)
                .ok_or(PreviewError::UnplayableClip)?
                .region,
        ],
    };
    let lanes = MidiControllerLanes {
        lanes: vec![MidiControllerLane {
            source_id: binding.source,
            events: project.smf_documents[&binding.source].controller_events(),
        }],
    };
    let plan = compile_midi_comp(project, &selection, &lanes).map_err(PreviewError::Plan)?;
    let mapping = TickTimeMapping::new(&project.tempo_map).map_err(PreviewError::Plan)?;
    let frame_base =
        TimeBase::sample_rate(engine.sample_rate).map_err(|_| PreviewError::UnplayableClip)?;
    let note = (binding.source, binding.note);
    let mut on = None;
    let mut off = None;
    for event in plan.events.iter().filter(|event| event.note == Some(note)) {
        match event.action {
            MidiPlanAction::NoteOn { .. } if on.is_none() => on = Some(event.at),
            MidiPlanAction::NoteOff { .. } if off.is_none() => off = Some(event.at),
            _ => return Err(PreviewError::UnplayableClip),
        }
    }
    let to_frame = |tick| {
        mapping
            .tick_to_media(tick, frame_base.numerator(), frame_base.denominator())
            .map(|time| time.value())
            .map_err(PreviewError::Plan)
    };
    let note_on_frame = to_frame(on.ok_or(PreviewError::UnplayableClip)?)?;
    let note_off_frame = to_frame(off.ok_or(PreviewError::UnplayableClip)?)?;
    let mut overrides =
        verified_clip_overrides(project, clip, binding.source).map_err(PreviewError::Wire)?;
    let mut compile = |velocity| {
        overrides.insert(
            note,
            NoteWireOverride {
                channel: binding.spec.channel,
                velocity,
            },
        );
        compile_midi_events_with_override(project, &plan, &mapping, frame_base, 0, Some(&overrides))
            .map_err(PreviewError::Wire)
    };
    let baseline_events = compile(binding.spec.velocity)?;
    let candidate_events = compile(velocity)?;
    Ok(SmfClipVelocityPreview {
        clip,
        binding,
        candidate_velocity: velocity,
        engine,
        note_on_frame,
        note_off_frame,
        baseline_events,
        candidate_events,
    })
}

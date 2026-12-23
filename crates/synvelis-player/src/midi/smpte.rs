//! Non-RT staging for a single absolute-time arrangement clip on a selected
//! instrument. Transport scheduling, seek/chase and stop remain with the
//! existing node. This is not automatic whole-project/multi-clip rendering.

use std::{collections::BTreeMap, fmt, num::NonZeroU32};

use ruviform_media_core::{MidiEvent, MidiKind, MidiValue};
use synvelis_project::{
    ClipId, Project,
    smf::{
        native_import::{SmpteSmfClip, SmpteSmfSourceError},
        native_preview::{EventKind, NativeSmfError},
    },
};

use super::{MidiCompileError, note_key, voice_event};
mod control;

use crate::{DispatchError, ParamDispatch};

/// The continuous controllers that do not change note lifetime: volume and pan.
/// Sustain (CC64) is checked separately because it can outlive a key release.
pub const SMPTE_TRANSPORT_CONTROL_CHANGES: [u8; 2] = [7, 10];

/// A source record the selected finite transport cannot faithfully execute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteRefusal {
    /// Disallowed channel messages, routing meta, `SysEx` or unknown records.
    UnsupportedMessage,
    /// A second onset precedes key release or the end of a pedal-held voice.
    OverlappingOn,
    /// No matching active channel/key.
    UnmatchedOff,
    /// The selected note or sustain pedal has no release before EOT.
    Unreleased,
    /// The selected output grid erases the entire note.
    CollapsedDuration,
}

/// No staged content is changed on a compile/refusal error.
#[derive(Debug)]
#[non_exhaustive]
pub enum SmptePlaybackError {
    /// The selected clip, original, asset or owning arrangement lane is missing/inconsistent.
    Binding,
    /// Original bytes, format, metadata or digest did not verify.
    Original(SmpteSmfSourceError),
    /// Absolute origin plus native elapsed time cannot be represented.
    Frame(NativeSmfError),
    /// An original record is not representable by this transport slice.
    Record {
        /// Original zero-based track.
        track: usize,
        /// Original zero-based ordinal, including meta records.
        ordinal: usize,
        /// Reason nothing was installed.
        reason: NoteRefusal,
    },
    /// No note events to play; never interpreted as authority to clear MIDI.
    NoNotes,
    /// The node already owns staged MIDI or a pending replacement plan.
    Occupied,
    /// The dispatch grid is not an integral sample rate.
    Grid,
    /// A MIDI wire-domain check failed.
    Wire(MidiCompileError),
    /// Existing bounded dispatch refused the installation.
    Dispatch(DispatchError),
}

impl fmt::Display for SmptePlaybackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SMPTE clip playback: {self:?}")
    }
}
impl std::error::Error for SmptePlaybackError {}

#[derive(Clone, Copy)]
enum EventScope {
    Notes,
    Transport,
}

/// Compile one real arrangement clip's note stream at the supplied sample
/// rate. Authenticate the asset, original bytes and native metadata before
/// using the *clip* origin. Final-frame floor is performed only after exact
/// addition; (tick, track, ordinal) breaks all ties. Velocity-zero on is off.
/// Non-routing meta is inert file provenance rather than a MIDI event.
///
/// # Errors
/// Returns a typed refusal; no partial stream is returned.
pub fn compile_smpte_note_clip(
    project: &Project,
    id: ClipId,
    read_back: &[u8],
    rate: NonZeroU32,
) -> Result<Vec<(i64, MidiEvent)>, SmptePlaybackError> {
    compile_smpte_clip(project, id, read_back, rate, EventScope::Notes)
}

/// Compile an authenticated absolute clip's ordered MIDI 1.0 channel voice events.
/// Notes, volume/pan, sustain (64), bend, channel/key pressure and standalone
/// Program Change use the existing instrument transport. Bank Select and other
/// unsupported controls reject the entire clip, without rewriting its source.
/// A same-key attack during pedal-held release cannot identify a unique voice;
/// an unclosed pedal cannot establish a safe clip boundary. Both are refused.
/// No history implies no manufactured program, pressure, controller, or pitch.
/// A complete, correctly paired note is still required.
///
/// # Errors
/// Returns a typed refusal; no partial stream is returned.
pub fn compile_smpte_transport_clip(
    project: &Project,
    id: ClipId,
    read_back: &[u8],
    rate: NonZeroU32,
) -> Result<Vec<(i64, MidiEvent)>, SmptePlaybackError> {
    compile_smpte_clip(project, id, read_back, rate, EventScope::Transport)
}

fn bound_clip(project: &Project, id: ClipId) -> Result<&SmpteSmfClip, SmptePlaybackError> {
    use SmptePlaybackError as E;
    let clip = project.smpte_smf_clips.get(&id).ok_or(E::Binding)?;
    let lane = project.lanes.get(&clip.lane_id).ok_or(E::Binding)?;
    let track = project.tracks.get(&lane.track_id).ok_or(E::Binding)?;
    if clip.id != id
        || project.clips.contains_key(&id)
        || lane.id != clip.lane_id
        || track.id != lane.track_id
        || track.lane_ids.iter().filter(|l| **l == lane.id).count() != 1
        || lane.clip_ids.iter().filter(|c| **c == id).count() != 1
    {
        return Err(E::Binding);
    }
    Ok(clip)
}

fn compile_smpte_clip(
    project: &Project,
    id: ClipId,
    read_back: &[u8],
    rate: NonZeroU32,
    scope: EventScope,
) -> Result<Vec<(i64, MidiEvent)>, SmptePlaybackError> {
    use SmptePlaybackError as E;
    let clip = bound_clip(project, id)?;
    let original = project
        .smpte_smf_imports
        .get(&clip.import_id)
        .ok_or(E::Binding)?;
    original
        .verify_asset(project.assets.get(&original.asset_id()).ok_or(E::Binding)?)
        .map_err(E::Original)?;
    let plan = original
        .verified_event_plan_at(read_back, clip.absolute_origin)
        .map_err(E::Original)?;
    let frames = plan.frame_events(rate).map_err(E::Frame)?;
    let mut sounding = BTreeMap::new();
    let mut events = Vec::new();
    let mut pedals = control::Pedals::default();
    let mut has_note = false;
    for event in frames {
        let record = event.native;
        let refuse = |reason| E::Record {
            track: record.track,
            ordinal: record.ordinal,
            reason,
        };
        let (status, key, velocity) = match record.kind {
            EventKind::Meta { tag, .. } if !matches!(tag, 0x20 | 0x21) => continue,
            EventKind::Channel {
                status: s @ 0x80..=0x9f,
                data: [key, velocity],
            } => (s, *key, *velocity),
            EventKind::Channel { status, data } if matches!(scope, EventScope::Transport) => {
                let channel = status & 15;
                let kind = control::lower(status, data)
                    .map_err(E::Wire)?
                    .ok_or_else(|| refuse(NoteRefusal::UnsupportedMessage))?;
                pedals.controller(channel, kind, (record.track, record.ordinal));
                events.push((
                    event.position.frame,
                    voice_event(channel, kind).map_err(E::Wire)?,
                ));
                continue;
            }
            _ => return Err(refuse(NoteRefusal::UnsupportedMessage)),
        };
        let channel = status & 15;
        let note = note_key(key).map_err(E::Wire)?;
        let wire_velocity = MidiValue::from_u7(velocity);
        let frame = event.position.frame;
        let kind = if status >= 0x90 && velocity != 0 {
            has_note = true;
            if pedals.retains(channel, key) {
                return Err(refuse(NoteRefusal::OverlappingOn));
            }
            if sounding
                .insert((channel, key), (frame, record.track, record.ordinal))
                .is_some()
            {
                return Err(refuse(NoteRefusal::OverlappingOn));
            }
            MidiKind::NoteOn {
                key: note,
                velocity: wire_velocity,
            }
        } else {
            let (start, _, _) = sounding
                .remove(&(channel, key))
                .ok_or_else(|| refuse(NoteRefusal::UnmatchedOff))?;
            pedals.key_up(channel, key);
            if start == frame {
                return Err(refuse(NoteRefusal::CollapsedDuration));
            }
            MidiKind::NoteOff {
                key: note,
                velocity: wire_velocity,
            }
        };
        events.push((frame, voice_event(channel, kind).map_err(E::Wire)?));
    }
    if let Some((_, track, ordinal)) = sounding.values().next().copied() {
        return Err(E::Record {
            track,
            ordinal,
            reason: NoteRefusal::Unreleased,
        });
    }
    if let Some((track, ordinal)) = pedals.unclosed() {
        return Err(E::Record {
            track,
            ordinal,
            reason: NoteRefusal::Unreleased,
        });
    }
    if !has_note {
        return Err(E::NoNotes);
    }
    Ok(events)
}

/// Stage a single authenticated clip on an explicitly selected empty MIDI
/// slot. Preserves non-MIDI plan events. Does not issue Play, seek or clear:
/// those controls belong to the owning driver. Returns the authored number of
/// note messages accepted for staging, not a claim of endpoint delivery.
///
/// # Errors
/// Compile errors, incompatible/occupied dispatch or rejected installation.
pub fn stage_smpte_note_clip(
    dispatch: &mut ParamDispatch,
    project: &Project,
    id: ClipId,
    read_back: &[u8],
) -> Result<usize, SmptePlaybackError> {
    if !dispatch.staged_midi().is_empty() || dispatch.has_pending_composition() {
        return Err(SmptePlaybackError::Occupied);
    }
    let base = dispatch.frame_base();
    let rate = NonZeroU32::new(base.denominator())
        .filter(|_| base.numerator() == 1)
        .ok_or(SmptePlaybackError::Grid)?;
    let events = compile_smpte_note_clip(project, id, read_back, rate)?;
    dispatch
        .dispatch_midi(&events)
        .map_err(SmptePlaybackError::Dispatch)?;
    Ok(events.len())
}

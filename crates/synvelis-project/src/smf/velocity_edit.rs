//! Clip-scoped authored velocity overrides for immutable imported SMF.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{SmfNoteBinding, SmfNoteOccurrence, note_binding::SmfNoteBindingIndex};
use crate::{ClipId, ContentDigest, Error, NoteId, Project, SourceId};

/// Stale fence for one original imported note. A stable project note ID is
/// not sufficient without the original file identity and event occurrence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmfClipNoteVelocityTarget {
    /// The actual source this clip originally read.
    pub source: SourceId,
    /// Exact file identity, never a digest of re-serialized event data.
    pub original_digest: ContentDigest,
    /// A track-local original Note On record.
    pub onset: SmfNoteOccurrence,
    /// Stable projected note identity on the checked source.
    pub note: NoteId,
}

impl From<&SmfNoteBinding> for SmfClipNoteVelocityTarget {
    fn from(binding: &SmfNoteBinding) -> Self {
        Self {
            source: binding.source,
            original_digest: binding.original_digest,
            onset: binding.onset,
            note: binding.note,
        }
    }
}

/// The persisted edit; raw bytes and original projected note remain immutable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmfClipNoteVelocity {
    /// Source and original occurrence bound at edit time.
    pub target: SmfClipNoteVelocityTarget,
    /// Positive MIDI 1 Note On velocity.
    pub velocity: u8,
}

/// Verified playback override for one projected note, not a raw MIDI event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreparedSmfClipVelocity {
    /// Original MIDI channel used for both Note On and Note Off.
    pub channel: u8,
    /// Authored Note On velocity; the Note Off is not modified.
    pub velocity: u8,
}

impl Project {
    pub(crate) fn validate_smf_clip_velocity_edit(
        &self,
        clip_id: ClipId,
        target: SmfClipNoteVelocityTarget,
        velocity: u8,
    ) -> Result<(), Error> {
        verify_velocity(velocity)?;
        let clip = self
            .clips
            .get(&clip_id)
            .ok_or_else(|| Error::NotFound(format!("clip {clip_id}")))?;
        if clip.source_id != target.source {
            return Err(Error::WrongOwner(format!(
                "SMF edit target does not belong to clip {clip_id}"
            )));
        }
        let binding = self
            .preview_smf_note_binding(target.source, target.onset)
            .map_err(|e| Error::Validation(format!("SMF edit on {clip_id}: {e}")))?;
        if SmfClipNoteVelocityTarget::from(&binding) != target {
            return Err(Error::Validation(format!(
                "stale SMF edit target on {clip_id}"
            )));
        }
        let prior = self
            .smf_clip_note_velocities
            .get(&clip_id)
            .and_then(|notes| notes.get(&target.note))
            .map_or(binding.spec.velocity, |note| note.velocity);
        if prior == velocity {
            return Err(Error::Validation(format!(
                "SMF note already has velocity {velocity} on {clip_id}"
            )));
        }
        Ok(())
    }

    pub(crate) fn apply_smf_clip_velocity_edit(
        &mut self,
        clip: ClipId,
        target: SmfClipNoteVelocityTarget,
        velocity: u8,
    ) -> Result<(), Error> {
        // Called on the Controller's scratch state after validation. The
        // stored Note retains its original velocity, independent of edits.
        let original = self
            .midi_sources
            .get(&target.source)
            .and_then(|source| source.notes.get(&target.note))
            .ok_or_else(|| Error::NotFound(format!("original SMF note {}", target.note)))?;
        if velocity == original.velocity {
            if let Some(notes) = self.smf_clip_note_velocities.get_mut(&clip) {
                notes.remove(&target.note);
                if notes.is_empty() {
                    self.smf_clip_note_velocities.remove(&clip);
                }
            }
        } else {
            self.smf_clip_note_velocities
                .entry(clip)
                .or_default()
                .insert(target.note, SmfClipNoteVelocity { target, velocity });
        }
        Ok(())
    }

    /// Read verified effective velocity overrides for one clip. A source
    /// imported with equivalent notes on different original channels is
    /// deliberately not resolved by sorting its projected IDs.
    ///
    /// # Errors
    /// An edited clip, source, original identity or note occurrence no longer
    /// matches the stored proof, or the overlay is not canonical.
    pub fn prepare_smf_clip_velocities(
        &self,
        clip: ClipId,
    ) -> Result<BTreeMap<NoteId, PreparedSmfClipVelocity>, Error> {
        let Some(notes) = self.smf_clip_note_velocities.get(&clip) else {
            return Ok(BTreeMap::new());
        };
        let source = self.smf_edit_clip_source(clip, notes)?;
        let index = self
            .smf_note_binding_index(source)
            .map_err(|e| Error::Validation(format!("SMF edits on {clip}: {e}")))?;
        notes
            .iter()
            .map(|(&note, edit)| Ok((note, resolve_edit(&index, clip, note, edit)?)))
            .collect()
    }

    pub(crate) fn validate_smf_clip_note_velocities(&self) -> Result<(), Error> {
        // Many clips can share the same raw document. Decode/project each
        // source once, even if it has many edited notes in several clips.
        let mut groups = BTreeMap::<SourceId, Vec<_>>::new();
        for (&clip, notes) in &self.smf_clip_note_velocities {
            let source = self.smf_edit_clip_source(clip, notes)?;
            groups.entry(source).or_default().push((clip, notes));
        }
        for (source, clips) in groups {
            let index = self
                .smf_note_binding_index(source)
                .map_err(|e| Error::Validation(format!("SMF edits on {source}: {e}")))?;
            for (clip, notes) in clips {
                for (&note, edit) in notes {
                    resolve_edit(&index, clip, note, edit)?;
                }
            }
        }
        Ok(())
    }

    fn smf_edit_clip_source(
        &self,
        clip: ClipId,
        notes: &BTreeMap<NoteId, SmfClipNoteVelocity>,
    ) -> Result<SourceId, Error> {
        let source = self
            .clips
            .get(&clip)
            .ok_or_else(|| Error::NotFound(format!("clip {clip}")))?
            .source_id;
        if notes.is_empty() {
            return Err(Error::Validation(format!(
                "empty SMF velocity edit set on {clip}"
            )));
        }
        if notes.values().any(|edit| edit.target.source != source) {
            return Err(Error::WrongOwner(format!(
                "SMF note edits do not belong to clip {clip}"
            )));
        }
        Ok(source)
    }
}

fn verify_velocity(velocity: u8) -> Result<(), Error> {
    if !(1..=127).contains(&velocity) {
        return Err(Error::Validation(
            "SMF Note On velocity must be 1 through 127".into(),
        ));
    }
    Ok(())
}

fn resolve_edit(
    index: &SmfNoteBindingIndex,
    clip: ClipId,
    note: NoteId,
    edit: &SmfClipNoteVelocity,
) -> Result<PreparedSmfClipVelocity, Error> {
    verify_velocity(edit.velocity)?;
    let binding = index
        .lookup(edit.target.onset)
        .map_err(|e| Error::Validation(format!("SMF edits on {clip}: {e}")))?;
    if SmfClipNoteVelocityTarget::from(&binding) != edit.target || note != binding.note {
        return Err(Error::Validation(format!(
            "stale persisted SMF edit on {clip}"
        )));
    }
    if edit.velocity == binding.spec.velocity {
        return Err(Error::Validation(format!(
            "redundant persisted SMF edit on {clip}"
        )));
    }
    Ok(PreparedSmfClipVelocity {
        channel: binding.spec.channel,
        velocity: edit.velocity,
    })
}

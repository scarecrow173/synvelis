//! Read-only provenance lookup for a projected note in an original SMF.

use std::{collections::BTreeMap, fmt};

use ruviform_io_smf::{ChunkData, EventKind, SmfLimits, parse_smf};

use super::{SmfDocument, SmfEventKind, SmfFormat, SmfNoteSpec};
use crate::{ContentDigest, MidiTick, NoteId, Project, SourceId};

const PREVIEW_LIMITS: SmfLimits = SmfLimits {
    input_bytes: super::native_import::MAX_NATIVE_SMF_IMPORT_BYTES,
    chunks: 1_024,
    tracks: 256,
    events: 65_536,
    payload_bytes: super::native_import::MAX_NATIVE_SMF_IMPORT_BYTES,
    output_bytes: 0,
};

/// A positive-velocity Note On address in one original Format 0/1 SMF.
/// Ordinals count all decoded track records, including metadata and `SysEx`.
/// The address is meaningful only with the source and its original bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmfNoteOccurrence {
    /// Zero-based `MTrk` index; opaque chunks are not tracks.
    pub track: usize,
    /// Zero-based ordinal within that track, not a note index.
    pub ordinal: usize,
}

/// Proof of one unambiguous original note binding in the inspected project.
/// This is a read-only preview, not a token authorizing mutation or playback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmfNoteBinding {
    /// Source inspected in this project.
    pub source: SourceId,
    /// Stable note used by the source playback plan.
    pub note: NoteId,
    /// SHA-256 of the complete original file.
    pub original_digest: ContentDigest,
    /// Positive-velocity Note On occurrence.
    pub onset: SmfNoteOccurrence,
    /// Paired Note Off ordinal on the same track, including wire Note On 0.
    pub release_ordinal: usize,
    /// Original channel, key, velocity, native start and duration.
    pub spec: SmfNoteSpec,
}

/// Why the preview could not uniquely identify a projected note.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SmfNoteBindingError {
    /// This source has no retained PPQN SMF original bytes.
    NoOriginal,
    /// The strict Ruviform reader rejected the original or a preview budget.
    Codec(ruviform_io_smf::SmfError),
    /// Raw and persisted native note records do not describe the same origin.
    OriginalMismatch,
    /// The imported source's note set or division disagrees with its provenance.
    ProjectionMismatch,
    /// The supplied ordinal does not start a positive-duration projected note.
    NotProjected,
    /// More than one native occurrence has identical fields in the stored note model.
    Ambiguous,
}

impl fmt::Display for SmfNoteBindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoOriginal => f.write_str("source has no retained PPQN SMF original"),
            Self::Codec(e) => write!(
                f,
                "SMF {:?} at byte {} (track {:?})",
                e.kind, e.offset, e.track
            ),
            Self::OriginalMismatch => {
                f.write_str("raw SMF and persisted native note records disagree")
            }
            Self::ProjectionMismatch => f.write_str("stored notes and SMF projection disagree"),
            Self::NotProjected => f.write_str("address is not a projected SMF Note On"),
            Self::Ambiguous => f.write_str("native occurrences share the same stored note fields"),
        }
    }
}

impl std::error::Error for SmfNoteBindingError {}

impl Project {
    /// Preview the original SMF occurrence bound to exactly one playable note.
    ///
    /// Non-RT: strictly decodes the preserved original (at most 1 MiB,
    /// 256 tracks, 65,536 records, and 1,024 chunks),
    /// checks all note record ordinals against the persisted document, and
    /// uses the existing per-track FIFO pairing. Does not rely on the numeric
    /// or insertion order of `NoteId`s. Two occurrences with the same key,
    /// velocity, start and length are ambiguous even if they have different
    /// channels or tracks, because the stored notes omit those fields.
    ///
    /// # Errors
    /// No original, strict parsing/budget failure, inconsistent source
    /// projection, absent occurrence, or non-unique identity.
    pub fn preview_smf_note_binding(
        &self,
        source_id: SourceId,
        onset: SmfNoteOccurrence,
    ) -> Result<SmfNoteBinding, SmfNoteBindingError> {
        let document = self
            .smf_documents
            .get(&source_id)
            .ok_or(SmfNoteBindingError::NoOriginal)?;
        let original = document
            .provenance
            .as_ref()
            .ok_or(SmfNoteBindingError::NoOriginal)?;
        verify_note_records(document, &original.bytes)?;
        let source = self
            .midi_sources
            .get(&source_id)
            .filter(|s| s.id == source_id && s.division.ticks_per_quarter() == document.division)
            .ok_or(SmfNoteBindingError::ProjectionMismatch)?;

        let mut projected = BTreeMap::<_, usize>::new();
        let mut target = None;
        document
            .visit_paired_notes(|spec, occurrence, release_ordinal| {
                *projected
                    .entry(note_fields(spec.key, spec.velocity, spec.start, spec.len))
                    .or_default() += 1;
                if occurrence == onset {
                    target = Some((spec, release_ordinal));
                }
            })
            .map_err(|_| SmfNoteBindingError::ProjectionMismatch)?;
        let (spec, release_ordinal) = target.ok_or(SmfNoteBindingError::NotProjected)?;
        let fields = note_fields(spec.key, spec.velocity, spec.start, spec.len);
        let ambiguous = projected[&fields] != 1;
        let mut bound = None;
        for (&note_id, note) in &source.notes {
            let actual = note_fields(note.key, note.velocity, note.start, note.len);
            let count = projected
                .get_mut(&actual)
                .filter(|value| **value != 0 && note_id == note.id)
                .ok_or(SmfNoteBindingError::ProjectionMismatch)?;
            *count -= 1;
            if actual == fields && !ambiguous {
                bound = Some(note_id);
            }
        }
        if projected.values().any(|&count| count != 0) {
            return Err(SmfNoteBindingError::ProjectionMismatch);
        }
        if ambiguous {
            return Err(SmfNoteBindingError::Ambiguous);
        }
        Ok(SmfNoteBinding {
            source: source_id,
            note: bound.ok_or(SmfNoteBindingError::ProjectionMismatch)?,
            original_digest: ContentDigest::sha256(&original.bytes),
            onset,
            release_ordinal,
            spec,
        })
    }
}

fn note_fields(
    key: u8,
    velocity: u8,
    start: MidiTick,
    len: MidiTick,
) -> (u8, u8, MidiTick, MidiTick) {
    (key, velocity, start, len)
}

/// Cross-check the full note stream before claiming an original occurrence.
/// Per-record ticks/counts also ensure metadata does not shift a note ordinal.
fn verify_note_records(
    persisted: &SmfDocument,
    original: &[u8],
) -> Result<(), SmfNoteBindingError> {
    let raw = parse_smf(original, PREVIEW_LIMITS).map_err(SmfNoteBindingError::Codec)?;
    let score = raw.score();
    let expected_format = match persisted.format {
        SmfFormat::Format0 => 0,
        SmfFormat::Format1 => 1,
    };
    if score.format != expected_format
        || score
            .division
            .ppqn()
            .map(|p| u32::from(p.ticks_per_quarter()))
            != Some(persisted.division)
    {
        return Err(SmfNoteBindingError::OriginalMismatch);
    }
    let mut raw_tracks = score.chunks.iter().filter_map(|chunk| match &chunk.data {
        ChunkData::Track(events) => Some(events),
        _ => None,
    });
    for (track, expected) in persisted.tracks.iter().enumerate() {
        let records = raw_tracks
            .next()
            .filter(|records| records.len() == expected.events.len())
            .ok_or(SmfNoteBindingError::OriginalMismatch)?;
        for (ordinal, (raw, expected)) in records.iter().zip(&expected.events).enumerate() {
            if raw.track != track
                || raw.ordinal != ordinal
                || raw.absolute_tick != expected.tick.value()
                || raw_note(raw.kind) != persisted_note(&expected.kind)
            {
                return Err(SmfNoteBindingError::OriginalMismatch);
            }
        }
    }
    if raw_tracks.next().is_some() {
        return Err(SmfNoteBindingError::OriginalMismatch);
    }
    Ok(())
}

// Separate the channel from the status so an out-of-domain persisted
// channel can never match by accidentally setting status bits.
type NoteRecord = (u8, u8, u8, u8);

fn raw_note(kind: EventKind<'_>) -> Option<NoteRecord> {
    match kind {
        EventKind::Channel {
            status,
            data: [key, velocity],
        } if (0x80..=0x9F).contains(&status) => {
            let message = if *velocity == 0 { 0x80 } else { status & 0xF0 };
            Some((message, status & 0x0F, *key, *velocity))
        }
        _ => None,
    }
}

fn persisted_note(kind: &SmfEventKind) -> Option<NoteRecord> {
    match *kind {
        SmfEventKind::NoteOn {
            channel,
            key,
            velocity,
        } => Some((0x90, channel, key, velocity)),
        SmfEventKind::NoteOff {
            channel,
            key,
            velocity,
        } => Some((0x80, channel, key, velocity)),
        _ => None,
    }
}

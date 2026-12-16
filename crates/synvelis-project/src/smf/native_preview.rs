//! Provenance and placement preflight for non-legacy SMF import (#129).
//! No project edit, source creation, event playback, or legacy parser replacement.

use std::fmt;

use ruviform_io_smf::{ChunkData, Event, Mode, SmfDocument, SmfLimits, encode_smf, parse_smf};
use ruviform_media_core::{SmfDivision, SmfTimeError};

use crate::{ClipExtent, ClipPlacement, MediaDuration, MediaTimeValue, MidiTick, TimeAnchor};

/// Which native sequences take part in one proposed placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeSmfSelection {
    /// One timeline containing all synchronous tracks (Format 0 or 1).
    Synchronous,
    /// One independent Format 2 track, numbered from zero among `MTrk` chunks.
    Independent(usize),
}

/// A proposed absolute anchor and exact duration in the declared SMPTE grid.
/// This does not claim that all events land on an engine sample boundary or
/// that the Source can be played or written into a Project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeSmfPlacement {
    /// The selected source sequence(s).
    pub selection: NativeSmfSelection,
    /// End-of-track tick, or the latest such tick for synchronous tracks.
    pub native_end: MidiTick,
    /// User-supplied absolute anchor plus native EOT duration.
    pub placement: ClipPlacement,
}

/// Why a non-legacy SMF could not be inspected, placed, or re-exported.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NativeSmfError {
    /// Strict bounded Ruviform SMF file decoding/encoding failed.
    Codec(ruviform_io_smf::SmfError),
    /// Metrical Format 0/1 belongs to the existing TIM-02 import/export path.
    LegacyMetrical,
    /// Format 2 requires selection of exactly one independent track.
    IndependentSelectionRequired,
    /// Independent-track selection is only valid for Format 2.
    SynchronousSelectionRequired,
    /// The selected track is absent.
    TrackNotFound(usize),
    /// A PPQN sequence does not establish an absolute clock.
    MetricalPlacementUnsupported,
    /// A zero-duration sequence can be preserved, but cannot form a placement.
    EmptyPlacement,
    /// Native time conversion failed without rounding.
    Clock(SmfTimeError),
    /// A checked project value could not represent the proposed placement.
    Project(crate::Error),
}

impl fmt::Display for NativeSmfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Codec(e) => write!(
                f,
                "SMF {:?} at byte {} (track {:?})",
                e.kind, e.offset, e.track
            ),
            Self::LegacyMetrical => f.write_str("metrical Format 0/1 uses the legacy import path"),
            Self::IndependentSelectionRequired => {
                f.write_str("select one independent Format 2 track")
            }
            Self::SynchronousSelectionRequired => {
                f.write_str("this file uses one synchronous timeline")
            }
            Self::TrackNotFound(track) => write!(f, "native SMF track {track} not found"),
            Self::MetricalPlacementUnsupported => f.write_str("metrical SMF has no absolute clock"),
            Self::EmptyPlacement => f.write_str("zero-duration SMF cannot form a placement"),
            Self::Clock(e) => write!(f, "unrepresentable native SMPTE time: {e:?}"),
            Self::Project(e) => fmt::Display::fmt(e, f),
        }
    }
}
impl std::error::Error for NativeSmfError {}

/// An immutable bounded import preflight, preserving the entire original file.
///
/// Format 2 may carry either division type. Only SMPTE sequences have an
/// absolute placement preflight. No parser option loosens the legacy path or
/// treats relative source ticks as a Project, transport, or SMPTE label epoch.
#[derive(Debug)]
pub struct NativeSmfPreview<'a> {
    document: SmfDocument<'a>,
}

impl<'a> NativeSmfPreview<'a> {
    /// Inspect Format 2 or a SMPTE-division SMF using the shared strict codec.
    ///
    /// # Errors
    /// A strict decoder/limit failure or a metrical Format 0/1 document.
    pub fn parse(bytes: &'a [u8], limits: SmfLimits) -> Result<Self, NativeSmfError> {
        let document = parse_smf(bytes, limits).map_err(NativeSmfError::Codec)?;
        if document.score().format != 2 && document.score().division.smpte().is_none() {
            return Err(NativeSmfError::LegacyMetrical);
        }
        Ok(Self { document })
    }

    /// The file's unchanged SMF format word.
    #[must_use]
    pub fn format(&self) -> u16 {
        self.document.score().format
    }

    /// The file's original typed division, with its raw word still recoverable.
    #[must_use]
    pub fn division(&self) -> SmfDivision {
        self.document.score().division
    }

    /// Count of `MTrk` chunks, excluding opaque chunks.
    #[must_use]
    pub fn track_count(&self) -> usize {
        self.tracks().count()
    }

    /// Calculate an unrounded absolute placement for the selected sequence.
    ///
    /// The caller supplies the Project's absolute anchor. Tempo and SMPTE
    /// Offset meta events remain file provenance; neither changes the native
    /// tick grid nor chooses an anchor. For Format 2 the extent comes from
    /// the selected track, never from adding or merging track lengths.
    ///
    /// # Errors
    /// Selection, clock, or representability failure, including metrical
    /// division or an empty selected sequence.
    pub fn absolute_placement(
        &self,
        selection: NativeSmfSelection,
        anchor: MediaTimeValue,
    ) -> Result<NativeSmfPlacement, NativeSmfError> {
        let tick = match (self.format(), selection) {
            (2, NativeSmfSelection::Independent(track)) => self
                .tracks()
                .nth(track)
                .ok_or(NativeSmfError::TrackNotFound(track))?
                .last()
                .map(|e| e.absolute_tick),
            (2, NativeSmfSelection::Synchronous) => {
                return Err(NativeSmfError::IndependentSelectionRequired);
            }
            (_, NativeSmfSelection::Independent(_)) => {
                return Err(NativeSmfError::SynchronousSelectionRequired);
            }
            (_, NativeSmfSelection::Synchronous) => self
                .tracks()
                .filter_map(|t| t.last())
                .map(|e| e.absolute_tick)
                .max(),
        };
        let smpte = self
            .division()
            .smpte()
            .ok_or(NativeSmfError::MetricalPlacementUnsupported)?;
        let native_end = MidiTick::new(tick.ok_or(NativeSmfError::EmptyPlacement)?)
            .map_err(NativeSmfError::Project)?;
        if native_end.value() == 0 {
            return Err(NativeSmfError::EmptyPlacement);
        }
        let exact = smpte
            .to_media(native_end.value().unsigned_abs())
            .map_err(NativeSmfError::Clock)?;
        let duration = MediaDuration::new(
            exact.value(),
            exact.base().numerator(),
            exact.base().denominator(),
        )
        .map_err(NativeSmfError::Project)?;
        Ok(NativeSmfPlacement {
            selection,
            native_end,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(anchor),
                extent: ClipExtent::Absolute(duration),
            },
        })
    }

    /// Re-export the whole original file (not the subset selected for placement).
    ///
    /// # Errors
    /// The upstream codec rejects an output limit or allocation failure.
    pub fn export_original(&self, limits: SmfLimits) -> Result<Vec<u8>, NativeSmfError> {
        encode_smf(&self.document, Mode::Original, limits).map_err(NativeSmfError::Codec)
    }

    fn tracks(&self) -> impl Iterator<Item = &[Event<'a>]> {
        self.document.score().chunks.iter().filter_map(|chunk| {
            if let ChunkData::Track(events) = &chunk.data {
                Some(events.as_slice())
            } else {
                None
            }
        })
    }
}

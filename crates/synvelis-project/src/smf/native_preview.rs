//! Provenance and placement preflight for non-legacy SMF import (#129).
//! No project edit, source creation, event playback, or legacy parser replacement.

use std::{cmp::Ordering, fmt, num::NonZeroU32};

/// Original native SMF record kind, including non-playable provenance.
pub use ruviform_io_smf::EventKind;
use ruviform_io_smf::{ChunkData, Event, Mode, SmfDocument, SmfLimits, encode_smf, parse_smf};
use ruviform_media_core::{
    ExactTimeDelta, MediaTime, SmfDivision, SmfTimeError, SmpteDivision, TimeBase,
};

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

/// Exact signed position on a caller-supplied sample grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeSmfFramePosition {
    /// Floor of the absolute frame coordinate, including signed preroll.
    pub frame: i64,
    /// Nonnegative fractional part, expressed in frames.
    pub fraction_numerator: u64,
    /// A positive denominator greater than the numerator; not necessarily reduced.
    pub fraction_denominator: u64,
}

/// The exact projected start and selected end-of-track, not a playback interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeSmfFrameSpan {
    /// User-supplied absolute origin on the sample grid.
    pub start: NativeSmfFramePosition,
    /// Absolute origin plus the selected native EOT duration.
    pub end: NativeSmfFramePosition,
}

impl NativeSmfPlacement {
    /// Project to a sample grid without discarding native or subframe timing.
    ///
    /// # Errors
    /// A non-absolute placement or an out-of-range signed frame.
    pub fn frame_span(self, rate: NonZeroU32) -> Result<NativeSmfFrameSpan, NativeSmfError> {
        let (anchor, elapsed) = self.absolute_parts()?;
        Ok(NativeSmfFrameSpan {
            start: frame_position(anchor.delta_since(MediaTime::ZERO), rate)?,
            end: project_elapsed(anchor, elapsed, rate)?,
        })
    }

    fn absolute_parts(self) -> Result<(MediaTime, MediaDuration), NativeSmfError> {
        let (TimeAnchor::Absolute(anchor), ClipExtent::Absolute(elapsed)) =
            (self.placement.anchor, self.placement.extent)
        else {
            return Err(NativeSmfError::MetricalPlacementUnsupported);
        };
        let base = TimeBase::new(anchor.numerator(), anchor.denominator())
            .map_err(|_| NativeSmfError::FrameOutOfRange)?;
        Ok((MediaTime::new(anchor.value(), base), elapsed))
    }
}

/// One native SMF record on the selected, source-relative SMPTE grid.
///
/// This is file provenance, not a MIDI message scheduled for a player:
/// metadata, `SysEx`, channel records, and EOT are retained as-is. Absolute
/// position is the plan's Project anchor plus this exact elapsed duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeSmfTimedEvent<'a> {
    /// Zero-based `MTrk` index in the original file, even for Format 2.
    pub track: usize,
    /// Zero-based record index within that track, including meta records.
    pub ordinal: usize,
    /// Unchanged native tick on the file's declared SMPTE grid.
    pub native_tick: MidiTick,
    /// Exact source-relative duration; the Project anchor has not been added.
    pub elapsed: MediaDuration,
    /// Parsed kind and payload, borrowing the original file.
    pub kind: EventKind<'a>,
}

/// A projected SMF record, retaining the original kind, tick, track and ordinal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeSmfFrameEvent<'a> {
    /// The original bounded timing record; not an executable MIDI message.
    pub native: NativeSmfTimedEvent<'a>,
    /// Its exact absolute position on the caller's sample grid.
    pub position: NativeSmfFramePosition,
}

/// Immutable timing proposal with no sample-frame rounding or dispatch policy.
#[derive(Debug, PartialEq, Eq)]
pub struct NativeSmfEventPlan<'a> {
    placement: NativeSmfPlacement,
    events: Vec<NativeSmfTimedEvent<'a>>,
}

impl<'a> NativeSmfEventPlan<'a> {
    /// User-supplied origin, selected sequence(s) and native EOT extent.
    #[must_use]
    pub const fn placement(&self) -> NativeSmfPlacement {
        self.placement
    }

    /// Chronological records in (native tick, track, ordinal) order.
    /// This tie order is for inspection, not note-off/chase/playback scheduling.
    #[must_use]
    pub fn events(&self) -> &[NativeSmfTimedEvent<'a>] {
        &self.events
    }

    /// Project the selected records and keep their native order even when
    /// multiple records land in the same frame. The input plan's event
    /// budget still bounds the output; nothing is dispatched.
    ///
    /// # Errors
    /// An out-of-range signed frame (including EOT) or failed allocation.
    /// No partial event list is returned.
    pub fn frame_events(
        &self,
        rate: NonZeroU32,
    ) -> Result<Vec<NativeSmfFrameEvent<'a>>, NativeSmfError> {
        let (anchor, end) = self.placement.absolute_parts()?;
        frame_position(anchor.delta_since(MediaTime::ZERO), rate)?;
        project_elapsed(anchor, end, rate)?;
        let mut output = Vec::new();
        output
            .try_reserve_exact(self.events.len())
            .map_err(|_| NativeSmfError::EventAllocation)?;
        for &native in &self.events {
            output.push(NativeSmfFrameEvent {
                native,
                position: project_elapsed(anchor, native.elapsed, rate)?,
            });
        }
        Ok(output)
    }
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
    /// Plan would exceed the caller's output-record limit; nothing returned.
    EventBudget {
        /// Requested maximum number of records in the plan.
        limit: usize,
        /// Number of records actually needed for this selection.
        required: usize,
    },
    /// Allocation failed while reserving the bounded output plan.
    EventAllocation,
    /// Native time conversion failed without rounding.
    Clock(SmfTimeError),
    /// The floored signed sample frame cannot be represented by i64.
    FrameOutOfRange,
    /// A checked project value could not represent the proposed placement.
    Project(crate::Error),
}

impl NativeSmfError {
    /// Whether the input is outside this preview's format or event
    /// capabilities, rather than malformed or an invalid placement.
    #[must_use]
    pub const fn is_unsupported_input(&self) -> bool {
        matches!(
            self,
            Self::LegacyMetrical
                | Self::Codec(ruviform_io_smf::SmfError {
                    kind: ruviform_io_smf::ErrorKind::Unsupported,
                    ..
                })
        )
    }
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
            Self::EventBudget { limit, required } => {
                write!(
                    f,
                    "SMF timing plan needs {required} records, limit is {limit}"
                )
            }
            Self::EventAllocation => f.write_str("could not allocate SMF timing plan"),
            Self::Clock(e) => write!(f, "unrepresentable native SMPTE time: {e:?}"),
            Self::FrameOutOfRange => f.write_str("native SMF frame coordinate out of range"),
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
        let tick = self.selected_end_tick(selection)?;
        let smpte = self
            .division()
            .smpte()
            .ok_or(NativeSmfError::MetricalPlacementUnsupported)?;
        let native_end = MidiTick::new(tick.ok_or(NativeSmfError::EmptyPlacement)?)
            .map_err(NativeSmfError::Project)?;
        exact_smpte_placement(smpte, selection, native_end, anchor)
    }

    /// Build an exact, read-only event timing plan for the chosen SMPTE sequence(s).
    ///
    /// The explicit Project origin stays separate from each source-relative
    /// duration, including when their time bases differ. This method neither
    /// adds them in a rounded base nor treats Tempo/SMPTE Offset as an origin.
    /// All records count toward `event_limit`, including EOT. Original
    /// bytes, including unselected tracks, remain available via export.
    ///
    /// # Errors
    /// The placement preflight fails, the selected output exceeds
    /// `event_limit`, allocation fails, or a time value cannot be represented.
    /// No partial event plan is returned.
    pub fn absolute_event_plan(
        &self,
        selection: NativeSmfSelection,
        anchor: MediaTimeValue,
        event_limit: usize,
    ) -> Result<NativeSmfEventPlan<'a>, NativeSmfError> {
        let placement = self.absolute_placement(selection, anchor)?;
        let smpte = self
            .division()
            .smpte()
            .ok_or(NativeSmfError::MetricalPlacementUnsupported)?;
        let (skip, take) = match selection {
            NativeSmfSelection::Synchronous => (0, usize::MAX),
            NativeSmfSelection::Independent(track) => (track, 1),
        };
        let selected_tracks = || self.tracks().skip(skip).take(take);
        // The strict decoder already checked the global parsed record sum
        // (SmfLimits::events), so a subset's count cannot overflow.
        let required = selected_tracks().map(<[Event<'a>]>::len).sum();
        if required > event_limit {
            return Err(NativeSmfError::EventBudget {
                limit: event_limit,
                required,
            });
        }
        let mut events = Vec::new();
        events
            .try_reserve_exact(required)
            .map_err(|_| NativeSmfError::EventAllocation)?;
        for event in selected_tracks().flatten() {
            let native_tick =
                MidiTick::new(event.absolute_tick).map_err(NativeSmfError::Project)?;
            events.push(NativeSmfTimedEvent {
                track: event.track,
                ordinal: event.ordinal,
                native_tick,
                elapsed: smpte_elapsed(smpte, native_tick)?,
                kind: event.kind,
            });
        }
        events.sort_unstable_by_key(|e| (e.native_tick, e.track, e.ordinal));
        Ok(NativeSmfEventPlan { placement, events })
    }

    /// Re-export the whole original file (not the subset selected for placement).
    ///
    /// # Errors
    /// The upstream codec rejects an output limit or allocation failure.
    pub fn export_original(&self, limits: SmfLimits) -> Result<Vec<u8>, NativeSmfError> {
        encode_smf(&self.document, Mode::Original, limits).map_err(NativeSmfError::Codec)
    }

    pub(super) fn selected_end_tick(
        &self,
        selection: NativeSmfSelection,
    ) -> Result<Option<i64>, NativeSmfError> {
        Ok(match (self.format(), selection) {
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
        })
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

pub(super) fn exact_smpte_placement(
    division: SmpteDivision,
    selection: NativeSmfSelection,
    native_end: MidiTick,
    anchor: MediaTimeValue,
) -> Result<NativeSmfPlacement, NativeSmfError> {
    if native_end == MidiTick::ZERO {
        return Err(NativeSmfError::EmptyPlacement);
    }
    Ok(NativeSmfPlacement {
        selection,
        native_end,
        placement: ClipPlacement {
            anchor: TimeAnchor::Absolute(anchor),
            extent: ClipExtent::Absolute(smpte_elapsed(division, native_end)?),
        },
    })
}

fn smpte_elapsed(smpte: SmpteDivision, tick: MidiTick) -> Result<MediaDuration, NativeSmfError> {
    let exact = smpte
        .to_media(tick.value().unsigned_abs())
        .map_err(NativeSmfError::Clock)?;
    MediaDuration::new(
        exact.value(),
        exact.base().numerator(),
        exact.base().denominator(),
    )
    .map_err(NativeSmfError::Project)
}

fn project_elapsed(
    anchor: MediaTime,
    elapsed: MediaDuration,
    rate: NonZeroU32,
) -> Result<NativeSmfFramePosition, NativeSmfError> {
    let base = TimeBase::new(elapsed.numerator(), elapsed.denominator())
        .map_err(|_| NativeSmfError::FrameOutOfRange)?;
    // The duration is nonnegative; negating its value is always representable.
    // RF adds the exact rationals through anchor - (-elapsed), so neither
    // operand is independently rounded or converted to the other's grid.
    let opposite = MediaTime::new(-elapsed.value(), base);
    frame_position(anchor.delta_since(opposite), rate)
}

fn frame_position(
    seconds: ExactTimeDelta,
    rate: NonZeroU32,
) -> Result<NativeSmfFramePosition, NativeSmfError> {
    let rate = u128::from(rate.get());
    let den = u128::from(seconds.denominator());
    let num = seconds.numerator();
    // Divide first: a full numerator times rate need not fit u128.
    // The remainder times rate is bounded by u64 * u32.
    let scaled = (num % den) * rate;
    let whole = (num / den)
        .checked_mul(rate)
        .and_then(|value| value.checked_add(scaled / den))
        .ok_or(NativeSmfError::FrameOutOfRange)?;
    let fraction = scaled % den;
    let (frame, remainder) = match (seconds.sign(), fraction) {
        (Ordering::Less, 0) => (negative_frame(whole)?, 0),
        (Ordering::Less, _) => (
            negative_frame(
                whole
                    .checked_add(1)
                    .ok_or(NativeSmfError::FrameOutOfRange)?,
            )?,
            den - fraction,
        ),
        _ => (
            i64::try_from(whole).map_err(|_| NativeSmfError::FrameOutOfRange)?,
            fraction,
        ),
    };
    Ok(NativeSmfFramePosition {
        frame,
        fraction_numerator: u64::try_from(remainder)
            .map_err(|_| NativeSmfError::FrameOutOfRange)?,
        fraction_denominator: seconds.denominator(),
    })
}

fn negative_frame(magnitude: u128) -> Result<i64, NativeSmfError> {
    if magnitude == 1_u128 << 63 {
        return Ok(i64::MIN);
    }
    i64::try_from(magnitude)
        .map(|value| -value)
        .map_err(|_| NativeSmfError::FrameOutOfRange)
}

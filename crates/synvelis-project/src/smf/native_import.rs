//! Bounded native-SMF preparation and registration of synchronous SMPTE originals.
//!
//! Preparation is read-only and retains exact bytes and clock provenance.
//! The Project writer can register or reposition a verified SMPTE original;
//! bundle I/O stays with the owning session. Nothing here creates a playable clip.

use std::fmt;

use ruviform_io_smf::SmfLimits;
use ruviform_media_core::SmfDivision;

use super::native_preview::{
    NativeSmfError, NativeSmfPlacement, NativeSmfPreview, NativeSmfSelection,
};
use crate::{ContentDigest, MediaTimeValue, MidiTick, MusicalTick, ProjectPpqn, ppqn_in_range};

mod plan;
mod smpte_clip;
mod smpte_commit;
mod smpte_placement;
mod smpte_source;

pub use plan::{
    NativeSmfProjectIntent, NativeSmfProjectOrigin, NativeSmfProjectPlan, NativeSmfProjectPlanError,
};

pub(crate) use smpte_clip::validate_smpte_smf_clips;
pub use smpte_clip::{SmpteSmfClip, SmpteSmfClipIntent, SmpteSmfClipReceipt, place_smpte_smf_clip};
pub use smpte_commit::{SmpteSmfCommit, SmpteSmfCommitError, commit_smpte_smf};
pub use smpte_placement::{
    SmpteSmfPlacementBasis, SmpteSmfPlacementError, SmpteSmfPlacementReceipt, relocate_smpte_smf,
};
pub use smpte_source::{SmpteSmfSourceError, SmpteSmfSourceRef};

/// Hard maximum input size for one opt-in preparation. A file reader should
/// enforce it before reading a file into memory.
pub const MAX_NATIVE_SMF_IMPORT_BYTES: usize = 1_048_576;

const PROJECT_NATIVE_SMF_LIMITS: SmfLimits = SmfLimits {
    input_bytes: MAX_NATIVE_SMF_IMPORT_BYTES,
    chunks: 1_024,
    tracks: 256,
    events: 65_536,
    payload_bytes: MAX_NATIVE_SMF_IMPORT_BYTES,
    output_bytes: MAX_NATIVE_SMF_IMPORT_BYTES,
};

/// The explicitly chosen Project clock for a native SMF import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeSmfImportOrigin {
    /// Place an SMPTE source relative to this signed media instant.
    Absolute(MediaTimeValue),
    /// Place a metrical Format 2 selection on this specific Project tick grid.
    Musical {
        /// Signed Project-native tick, not source-native ticks.
        anchor: MusicalTick,
        /// The Project's PPQN witnessed by the caller, never inferred.
        project_ppqn: ProjectPpqn,
    },
}

/// A checked placement with native timing still intact.
///
/// This is preparation for a Project writer, not a clip. For a metrical file,
/// source tick / source PPQN is an exact beat offset from the stated Project
/// tick origin; neither timeline rescaling nor engine rounding is performed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeSmfPreparedPlacement {
    /// Absolute Project origin and EOT duration in the original SMPTE grid.
    Absolute(NativeSmfPlacement),
    /// Metrical Format 2 uses its original PPQN and an explicit Project clock.
    Musical {
        /// Signed Project-native tick.
        anchor: MusicalTick,
        /// The witnessed Project PPQN.
        project_ppqn: ProjectPpqn,
        /// Unchanged ticks per quarter of the selected source sequence.
        source_ppqn: u16,
        /// Selected sequence's original end-of-track tick (non-zero).
        native_end: MidiTick,
    },
}

/// Why preparation could not transfer an input into a checked proposal.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NativeSmfPrepareError {
    /// Strict bounded decoding or explicit selection/placement failed.
    Preview(NativeSmfError),
    /// A metrical Format 2 source needs an explicitly musical origin.
    MusicalOriginRequired,
    /// An SMPTE-divided source needs an explicitly absolute origin.
    AbsoluteOriginRequired,
    /// The provided Project tick grid is outside the supported PPQN range.
    InvalidProjectPpqn(u32),
}

impl fmt::Display for NativeSmfPrepareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preview(error) => fmt::Display::fmt(error, f),
            Self::MusicalOriginRequired => f.write_str("metrical Format 2 needs a musical origin"),
            Self::AbsoluteOriginRequired => f.write_str("SMPTE needs an absolute origin"),
            Self::InvalidProjectPpqn(value) => write!(f, "invalid Project PPQN {value}"),
        }
    }
}

impl std::error::Error for NativeSmfPrepareError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Preview(error) => Some(error),
            _ => None,
        }
    }
}

impl From<NativeSmfError> for NativeSmfPrepareError {
    fn from(error: NativeSmfError) -> Self {
        Self::Preview(error)
    }
}

/// A one-file, immutable proposal. Owns the unmodified input, including all
/// independent tracks and opaque chunks. It carries no authority to write.
pub struct PreparedNativeSmfImport {
    original: Vec<u8>,
    digest: ContentDigest,
    format: u16,
    division: SmfDivision,
    selection: NativeSmfSelection,
    placement: NativeSmfPreparedPlacement,
}

impl fmt::Debug for PreparedNativeSmfImport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedNativeSmfImport")
            .field("bytes", &self.original.len())
            .field("digest", &self.digest)
            .field("format", &self.format)
            .field("division", &self.division)
            .field("selection", &self.selection)
            .field("placement", &self.placement)
            .finish()
    }
}

impl PreparedNativeSmfImport {
    /// Take ownership of the complete source and validate the opt-in contract.
    ///
    /// SMPTE has an absolute origin; metrical Format 2 has one explicitly
    /// selected independent track and a musical origin. Legacy PPQN
    /// Format 0/1 is never transferred to this path.
    ///
    /// # Errors
    /// A strict decode/limit failure, legacy metrical input, incompatible
    /// origin, missing/empty sequence, or unsupported Project time base.
    pub fn prepare(
        original: Vec<u8>,
        selection: NativeSmfSelection,
        origin: NativeSmfImportOrigin,
    ) -> Result<Self, NativeSmfPrepareError> {
        let preview = NativeSmfPreview::parse(&original, PROJECT_NATIVE_SMF_LIMITS)?;
        let format = preview.format();
        let division = preview.division();
        let placement = match (division.ppqn(), origin) {
            (None, NativeSmfImportOrigin::Absolute(anchor)) => {
                NativeSmfPreparedPlacement::Absolute(preview.absolute_placement(selection, anchor)?)
            }
            (None, NativeSmfImportOrigin::Musical { .. }) => {
                return Err(NativeSmfPrepareError::AbsoluteOriginRequired);
            }
            (Some(_), NativeSmfImportOrigin::Absolute(_)) => {
                return Err(NativeSmfPrepareError::MusicalOriginRequired);
            }
            (
                Some(source_ppqn),
                NativeSmfImportOrigin::Musical {
                    anchor,
                    project_ppqn,
                },
            ) => {
                if !ppqn_in_range(project_ppqn.0) {
                    return Err(NativeSmfPrepareError::InvalidProjectPpqn(project_ppqn.0));
                }
                let end = preview.selected_end_tick(selection)?;
                let native_end = MidiTick::new(end.ok_or(NativeSmfError::EmptyPlacement)?)
                    .map_err(NativeSmfError::Project)?;
                if native_end == MidiTick::ZERO {
                    return Err(NativeSmfError::EmptyPlacement.into());
                }
                NativeSmfPreparedPlacement::Musical {
                    anchor,
                    project_ppqn,
                    source_ppqn: source_ppqn.ticks_per_quarter(),
                    native_end,
                }
            }
        };
        let digest = ContentDigest::sha256(&original);
        Ok(Self {
            original,
            digest,
            format,
            division,
            selection,
            placement,
        })
    }

    /// SHA-256 of the complete original file, independent of placement.
    #[must_use]
    pub const fn original_digest(&self) -> ContentDigest {
        self.digest
    }

    /// Byte-exact original file, not an edited export or selected-track subset.
    #[must_use]
    pub fn original_bytes(&self) -> &[u8] {
        &self.original
    }

    /// The original SMF format number.
    #[must_use]
    pub const fn format(&self) -> u16 {
        self.format
    }

    /// The original checked division word.
    #[must_use]
    pub const fn division(&self) -> SmfDivision {
        self.division
    }

    /// The sequence(s) explicitly selected for this proposal.
    #[must_use]
    pub const fn selection(&self) -> NativeSmfSelection {
        self.selection
    }

    /// The validated origin and end-of-track in their original clock domains.
    #[must_use]
    pub const fn placement(&self) -> NativeSmfPreparedPlacement {
        self.placement
    }
}

//! Structurally checked, asset-backed metadata for a DAW SMPTE SMF source.
//! This reference is not a playable clip or an apply token.

use std::fmt;

use ruviform_media_core::SmfDivision;
use serde::{Deserialize, Serialize};

use crate::{Asset, AssetId, ContentDigest, MediaTimeValue, MidiTick, TimeAnchor};

use super::super::{
    SmfFormat,
    native_preview::{
        NativeSmfError, NativeSmfEventPlan, NativeSmfPlacement, NativeSmfPreview,
        NativeSmfSelection, exact_smpte_placement,
    },
};
use super::{
    MAX_NATIVE_SMF_IMPORT_BYTES, NativeSmfPreparedPlacement, PROJECT_NATIVE_SMF_LIMITS,
    PreparedNativeSmfImport,
};

/// The original asset and absolute origin of a synchronous Format 0/1 SMPTE file.
///
/// The containing Project owns its durable identity. This value cannot
/// create a normal media source, a MIDI clip, or a playback plan. Deserializing
/// checks the wire fields only; verify the live asset and original bytes
/// before a writer or restore accepts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SourceWire", into = "SourceWire")]
pub struct SmpteSmfSourceRef {
    asset_id: AssetId,
    original_digest: ContentDigest,
    format: SmfFormat,
    division: SmfDivision,
    native_end: MidiTick,
    absolute_origin: MediaTimeValue,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceWire {
    asset_id: AssetId,
    original_digest: ContentDigest,
    format: SmfFormat,
    division_raw: u16,
    native_end: MidiTick,
    absolute_origin: MediaTimeValue,
}

impl TryFrom<SourceWire> for SmpteSmfSourceRef {
    type Error = SmpteSmfSourceError;

    fn try_from(wire: SourceWire) -> Result<Self, Self::Error> {
        let division = SmfDivision::from_raw(wire.division_raw)
            .ok()
            .filter(|division| division.smpte().is_some())
            .ok_or(SmpteSmfSourceError::InvalidSmpteDivision(wire.division_raw))?;
        if wire.native_end == MidiTick::ZERO {
            return Err(SmpteSmfSourceError::Empty);
        }
        Ok(Self {
            asset_id: wire.asset_id,
            original_digest: wire.original_digest,
            format: wire.format,
            division,
            native_end: wire.native_end,
            absolute_origin: wire.absolute_origin,
        })
    }
}

impl From<SmpteSmfSourceRef> for SourceWire {
    fn from(source: SmpteSmfSourceRef) -> Self {
        Self {
            asset_id: source.asset_id,
            original_digest: source.original_digest,
            format: source.format,
            division_raw: source.division.to_raw(),
            native_end: source.native_end,
            absolute_origin: source.absolute_origin,
        }
    }
}

/// Why an original SMPTE SMF cannot be referenced or verified.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SmpteSmfSourceError {
    /// DAW authoring accepts only SMF Format 0 and 1.
    UnsupportedFormat(u16),
    /// The raw division was malformed or metrical.
    InvalidSmpteDivision(u16),
    /// Preparation did not give a synchronous absolute SMPTE placement.
    IncompatiblePlacement,
    /// A zero-length original cannot form a source extent.
    Empty,
    /// The asset ID or canonical SHA-256 disagrees with the reference.
    AssetMismatch,
    /// Verification will not hash or decode an input beyond the existing limit.
    OriginalTooLarge,
    /// The read-back bytes did not match the original SHA-256.
    DigestMismatch,
    /// Strict read-back decoding or timing failed.
    Preview(NativeSmfError),
    /// A structurally valid saved reference did not describe the original.
    MetadataMismatch,
}

impl fmt::Display for SmpteSmfSourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat(format) => {
                write!(f, "SMF format {format} is unsupported for DAW SMPTE import")
            }
            Self::InvalidSmpteDivision(division) => {
                write!(f, "invalid SMPTE division {division:#06x}")
            }
            Self::IncompatiblePlacement => {
                f.write_str("a synchronous absolute SMPTE placement is required")
            }
            Self::Empty => f.write_str("zero-duration SMPTE SMF cannot form a source"),
            Self::AssetMismatch => f.write_str("SMPTE SMF asset identity or digest disagrees"),
            Self::OriginalTooLarge => f.write_str("original SMPTE SMF exceeds the input bound"),
            Self::DigestMismatch => f.write_str("original SMPTE SMF digest mismatch"),
            Self::Preview(error) => fmt::Display::fmt(error, f),
            Self::MetadataMismatch => {
                f.write_str("SMPTE SMF native metadata disagrees with the original")
            }
        }
    }
}

impl std::error::Error for SmpteSmfSourceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Preview(error) => Some(error),
            _ => None,
        }
    }
}

impl SmpteSmfSourceRef {
    /// Form a reference candidate from a bounded, read-only preparation.
    ///
    /// No project or storage is touched; an asset ID by itself carries no write
    /// authority and does not prove that the corresponding blob is present.
    ///
    /// # Errors
    /// Non-Format 0/1, a metrical or otherwise incompatible placement, or
    /// invalid SMPTE metadata is rejected.
    pub fn from_prepared(
        asset_id: AssetId,
        prepared: &PreparedNativeSmfImport,
    ) -> Result<Self, SmpteSmfSourceError> {
        let format = daw_format(prepared.format())?;
        let NativeSmfPreparedPlacement::Absolute(placement) = prepared.placement() else {
            return Err(SmpteSmfSourceError::IncompatiblePlacement);
        };
        let (NativeSmfSelection::Synchronous, TimeAnchor::Absolute(origin)) =
            (placement.selection, placement.placement.anchor)
        else {
            return Err(SmpteSmfSourceError::IncompatiblePlacement);
        };
        Self::try_from(SourceWire {
            asset_id,
            original_digest: prepared.original_digest(),
            format,
            division_raw: prepared.division().to_raw(),
            native_end: placement.native_end,
            absolute_origin: origin,
        })
    }

    /// Asset containing the unchanged entire source file.
    #[must_use]
    pub const fn asset_id(self) -> AssetId {
        self.asset_id
    }

    /// Canonical digest, independent of the absolute origin.
    #[must_use]
    pub const fn original_digest(self) -> ContentDigest {
        self.original_digest
    }

    /// Synchronous SMF format, never Format 2.
    #[must_use]
    pub const fn format(self) -> SmfFormat {
        self.format
    }

    /// Original checked division; `to_raw()` yields the exact source word.
    #[must_use]
    pub const fn division(self) -> SmfDivision {
        self.division
    }

    /// Latest original EOT across the synchronous tracks.
    #[must_use]
    pub const fn native_end(self) -> MidiTick {
        self.native_end
    }

    /// Explicit authored origin, not the source's SMPTE Offset or tempo.
    #[must_use]
    pub const fn absolute_origin(self) -> MediaTimeValue {
        self.absolute_origin
    }

    /// Check that the live asset matches the typed reference. This check
    /// does not open a file or replace read-back verification.
    ///
    /// # Errors
    /// Mismatched identity, an invalid/noncanonical digest, or a different
    /// canonical digest.
    pub fn verify_asset(&self, asset: &Asset) -> Result<(), SmpteSmfSourceError> {
        if asset.id != self.asset_id
            || asset.digest.parse::<ContentDigest>().ok() != Some(self.original_digest)
        {
            return Err(SmpteSmfSourceError::AssetMismatch);
        }
        Ok(())
    }

    /// Verify bytes obtained from the blob port before applying or re-exporting.
    /// A digest match alone cannot authenticate the native metadata in a saved
    /// reference, so re-check it using the same bounded Ruviform parser.
    ///
    /// # Errors
    /// Over-limit or changed bytes, strict decoder/placement failures,
    /// unsupported formats, or a discrepancy in the saved native metadata.
    pub fn verify_original(&self, bytes: &[u8]) -> Result<(), SmpteSmfSourceError> {
        self.verified_placement(bytes).map(|_| ())
    }

    /// Re-read the original and derive its exact authored absolute placement.
    ///
    /// No tempo map, sample rate, or playback policy is needed.
    ///
    /// # Errors
    /// See [`Self::verify_original`].
    pub fn verified_placement(
        &self,
        bytes: &[u8],
    ) -> Result<NativeSmfPlacement, SmpteSmfSourceError> {
        self.verified_preview(bytes).map(|(_, placement)| placement)
    }

    /// Read the exact original once and project its native records from the
    /// selected clip's anchor, not the original import's proposed origin.
    ///
    /// # Errors
    /// Any original-byte or native metadata mismatch, or unrepresentable plan.
    pub fn verified_event_plan_at<'a>(
        &self,
        bytes: &'a [u8],
        origin: MediaTimeValue,
    ) -> Result<NativeSmfEventPlan<'a>, SmpteSmfSourceError> {
        self.verified_preview(bytes)?
            .0
            .absolute_event_plan(
                NativeSmfSelection::Synchronous,
                origin,
                PROJECT_NATIVE_SMF_LIMITS.events,
            )
            .map_err(SmpteSmfSourceError::Preview)
    }

    fn verified_preview<'a>(
        &self,
        bytes: &'a [u8],
    ) -> Result<(NativeSmfPreview<'a>, NativeSmfPlacement), SmpteSmfSourceError> {
        if bytes.len() > MAX_NATIVE_SMF_IMPORT_BYTES {
            return Err(SmpteSmfSourceError::OriginalTooLarge);
        }
        if ContentDigest::sha256(bytes) != self.original_digest {
            return Err(SmpteSmfSourceError::DigestMismatch);
        }
        let source = NativeSmfPreview::parse(bytes, PROJECT_NATIVE_SMF_LIMITS)
            .map_err(SmpteSmfSourceError::Preview)?;
        let format = daw_format(source.format())?;
        let placement = source
            .absolute_placement(NativeSmfSelection::Synchronous, self.absolute_origin)
            .map_err(SmpteSmfSourceError::Preview)?;
        if format != self.format
            || source.division() != self.division
            || placement.native_end != self.native_end
        {
            return Err(SmpteSmfSourceError::MetadataMismatch);
        }
        Ok((source, placement))
    }

    pub(super) fn placement_at(
        self,
        origin: MediaTimeValue,
    ) -> Result<NativeSmfPlacement, NativeSmfError> {
        let division = self
            .division
            .smpte()
            .ok_or(NativeSmfError::MetricalPlacementUnsupported)?;
        exact_smpte_placement(
            division,
            NativeSmfSelection::Synchronous,
            self.native_end,
            origin,
        )
    }

    pub(super) const fn with_absolute_origin(mut self, absolute_origin: MediaTimeValue) -> Self {
        self.absolute_origin = absolute_origin;
        self
    }
}

fn daw_format(format: u16) -> Result<SmfFormat, SmpteSmfSourceError> {
    match format {
        0 => Ok(SmfFormat::Format0),
        1 => Ok(SmfFormat::Format1),
        _ => Err(SmpteSmfSourceError::UnsupportedFormat(format)),
    }
}

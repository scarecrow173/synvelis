//! Explicit final-wire delivery. A delivery recipe is a processing input;
//! only a verified, published output has delivery evidence.
use crate::{ExportOutcome, ExportRequest, PreflightError, RecipeKey};
use ruviform_audio_core::{ChannelLayout, SampleFormat, SampleRate};
use ruviform_io_wav::{
    BextMetadata, BextTimeReference, WavOutputSpec, WavSizePlan, WavWriteOptions, plan_wav,
};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::sync::{Arc, Mutex};
use synvelis_project::snapshot::ContentDigest;

mod encoder;
mod qc;
pub use qc::{DeliveryMeasurement, DeliveryQc, GainAdvice, QcMode, QcState};
mod verify;
pub(crate) use encoder::WireEncoder;

/// Explicit WAV dialect selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Container {
    /// Never implicitly promoted.
    #[default]
    Classic,
    /// Always use RF64 even for small files.
    Rf64,
}

/// Caller-approved non-time broadcast metadata. Every field is explicit;
/// Synvelis never infers personal information, dates, file names or machine
/// identity. Values are validated by Ruviform's fail-closed `BextMetadata`
/// boundary before any output is staged.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApprovedFields {
    /// BWF description, at most 256 printable ASCII bytes.
    pub description: Option<String>,
    /// BWF originator, at most 32 printable ASCII bytes.
    pub originator: Option<String>,
    /// BWF originator reference, at most 32 printable ASCII bytes.
    pub originator_reference: Option<String>,
    /// BWF origination date in `YYYY-MM-DD` form.
    pub origination_date: Option<String>,
    /// BWF origination time in `HH:MM:SS` form.
    pub origination_time: Option<String>,
    /// Complete opaque 64-byte UMID.
    pub umid: Option<Vec<u8>>,
    /// Printable ASCII coding history; CR, LF and tab are the only controls.
    pub coding_history: Option<String>,
}

fn metadata_field(
    result: Result<BextMetadata, ruviform_media_io::Error>,
    field: &str,
) -> Result<BextMetadata, PreflightError> {
    result.map_err(|e| PreflightError::InvalidBroadcastMetadata {
        detail: format!("{field} is not embeddable BWF metadata: {e}"),
    })
}

impl ApprovedFields {
    fn apply_to(&self, mut metadata: BextMetadata) -> Result<BextMetadata, PreflightError> {
        if let Some(value) = &self.description {
            metadata = metadata_field(metadata.with_description(value), "description")?;
        }
        if let Some(value) = &self.originator {
            metadata = metadata_field(metadata.with_originator(value), "originator")?;
        }
        if let Some(value) = &self.originator_reference {
            metadata = metadata_field(
                metadata.with_originator_reference(value),
                "originator_reference",
            )?;
        }
        if let Some(value) = &self.origination_date {
            metadata = metadata_field(metadata.with_origination_date(value), "origination_date")?;
        }
        if let Some(value) = &self.origination_time {
            metadata = metadata_field(metadata.with_origination_time(value), "origination_time")?;
        }
        if let Some(value) = &self.umid {
            let umid: [u8; 64] = value.as_slice().try_into().map_err(|_| {
                PreflightError::InvalidBroadcastMetadata {
                    detail: format!("umid is {} bytes, not 64", value.len()),
                }
            })?;
            metadata = metadata.with_umid(umid);
        }
        if let Some(value) = &self.coding_history {
            metadata = metadata_field(metadata.with_coding_history(value), "coding_history")?;
        }
        Ok(metadata)
    }
}

/// Explicit broadcast timing and approved metadata. No unapproved metadata,
/// file names or machine identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BroadcastOptions {
    /// Requested dialect.
    pub container: Container,
    /// First output sample's offset from the origin in sample frames. The wire
    /// field is unsigned 64-bit; it is neither a byte position nor seconds.
    pub time_reference: Option<u64>,
    /// Approved non-time BWF fields. Because bext always carries a time
    /// reference, supplying fields without `time_reference` is rejected rather
    /// than inventing zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<ApprovedFields>,
}

impl BroadcastOptions {
    fn bext_metadata(&self) -> Result<Option<BextMetadata>, PreflightError> {
        let Some(reference) = self.time_reference else {
            return if self.metadata.is_some() {
                Err(PreflightError::InvalidBroadcastMetadata {
                    detail: "approved metadata requires an explicit time_reference".into(),
                })
            } else {
                Ok(None)
            };
        };
        let metadata = BextMetadata::new(BextTimeReference {
            samples_since_midnight: reference,
        });
        match &self.metadata {
            None => Ok(Some(metadata)),
            Some(fields) => fields.apply_to(metadata).map(Some),
        }
    }

    pub(crate) fn options(&self) -> Result<WavWriteOptions, PreflightError> {
        let options = match self.container {
            Container::Classic => WavWriteOptions::classic(),
            Container::Rf64 => WavWriteOptions::rf64(),
        };
        match self.bext_metadata()? {
            None => Ok(options),
            Some(metadata) => Ok(options.with_bext_metadata(metadata)),
        }
    }
}

/// Only the final S16 boundary may dither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum DeliveryQuantization {
    /// Existing WAV encoder conversion, no added noise.
    #[default]
    None,
    /// Deterministic triangular noise and nearest-even conversion.
    TpdfV1 {
        /// Caller-selected seed. Zero is meaningful.
        seed: u64,
    },
}

/// Companion to an existing `ExportRequest`, not a change to its literal shape.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryRecipe {
    /// Container selection.
    pub broadcast: BroadcastOptions,
    /// Final integer conversion selection.
    pub quantization: DeliveryQuantization,
}

impl DeliveryRecipe {
    /// Domain-separated delivery key given an existing resolved processing key.
    /// Explicit integer encoding never depends on serde's map ordering.
    #[must_use]
    pub fn key(&self, processing: RecipeKey) -> RecipeKey {
        let mut bytes = b"synvelis/delivery/v1\0".to_vec();
        bytes.extend_from_slice(processing.digest().as_bytes());
        bytes.push(u8::from(self.broadcast.container == Container::Rf64));
        bytes.push(u8::from(self.broadcast.time_reference.is_some()));
        bytes.extend_from_slice(
            &self
                .broadcast
                .time_reference
                .unwrap_or_default()
                .to_le_bytes(),
        );
        match self.quantization {
            DeliveryQuantization::None => bytes.push(0),
            DeliveryQuantization::TpdfV1 { seed } => {
                bytes.push(1);
                bytes.extend_from_slice(&seed.to_le_bytes());
            }
        }
        if let Some(metadata) = &self.broadcast.metadata {
            fn text(bytes: &mut Vec<u8>, value: Option<&str>) {
                bytes.push(u8::from(value.is_some()));
                if let Some(value) = value {
                    bytes.extend_from_slice(&(value.len() as u64).to_le_bytes());
                    bytes.extend_from_slice(value.as_bytes());
                }
            }
            bytes.extend_from_slice(b"metadata/v1\0");
            text(&mut bytes, metadata.description.as_deref());
            text(&mut bytes, metadata.originator.as_deref());
            text(&mut bytes, metadata.originator_reference.as_deref());
            text(&mut bytes, metadata.origination_date.as_deref());
            text(&mut bytes, metadata.origination_time.as_deref());
            bytes.push(u8::from(metadata.umid.is_some()));
            if let Some(umid) = &metadata.umid {
                bytes.extend_from_slice(&(umid.len() as u64).to_le_bytes());
                bytes.extend_from_slice(umid);
            }
            text(&mut bytes, metadata.coding_history.as_deref());
        }
        RecipeKey(ContentDigest::sha256(&bytes))
    }

    /// Exact RF layout including header, pad and any explicit tail.
    ///
    /// # Errors
    /// Unknown tail, empty/inverted range, invalid profile, overflow, or
    /// insufficient container capacity. No staging or destination mutation.
    pub fn plan(&self, request: &ExportRequest) -> Result<WavSizePlan, PreflightError> {
        let fail = |detail: &str| PreflightError::InsufficientCapability {
            detail: detail.to_owned(),
        };
        if self.quantization != DeliveryQuantization::None
            && request.wire_format != SampleFormat::S16
        {
            return Err(fail("TPDF v1 requires final S16 output"));
        }
        let tail = request.tail.ok_or(PreflightError::UnknownTail)?.frames();
        let frames = request
            .range_end
            .checked_sub(request.range_start)
            .filter(|&n| n > 0)
            .and_then(|n| n.checked_add(tail))
            .ok_or_else(|| PreflightError::InvalidRange {
                detail: "invalid range or tail overflow".into(),
            })?;
        let stream = WavOutputSpec {
            sample_rate: SampleRate::new(request.engine.sample_rate)
                .map_err(|_| fail("invalid output rate"))?,
            layout: match request.engine.channels {
                1 => ChannelLayout::Mono,
                2 => ChannelLayout::Stereo,
                _ => return Err(fail("delivery requires a mono/stereo master")),
            },
            sample_format: request.wire_format,
        }
        .stream_info();
        plan_wav(&stream, frames, &self.broadcast.options()?)
            .map_err(|e| fail(&format!("WAV delivery profile or RIFF size rejected: {e}")))
    }
}

/// Measurements from a successful encoder → sealed readback → publish.
#[derive(Clone, Debug)]
pub struct DeliveryEvidence {
    /// Actual processing input.
    pub recipe: DeliveryRecipe,
    /// Exact verified file and PCM extents.
    pub layout: WavSizePlan,
    /// Digest of interleaved output bytes (excluding headers and pad).
    pub pcm_sha256: [u8; 32],
    /// Counts per sample when TPDF was used. None means not observed.
    pub quantized: Option<ruviform_dsp::QuantizeCounts>,
}

/// The underlying job outcome and optional successful-delivery evidence.
#[derive(Debug)]
pub struct DeliveryResult {
    /// Completed, Failed or Cancelled as for regular export.
    pub outcome: ExportOutcome,
    /// Set only on verified publication.
    pub evidence: Option<DeliveryEvidence>,
    /// Sealed-file diagnostic, available even when strict QC rejects publication.
    pub measurement: Option<DeliveryMeasurement>,
}

#[derive(Default)]
struct Progress {
    measurement: Option<DeliveryMeasurement>,
    hash: Sha256,
    counts: ruviform_dsp::QuantizeCounts,
    evidence: Option<DeliveryEvidence>,
}

#[derive(Clone)]
pub(crate) struct Delivery {
    pub(crate) recipe: DeliveryRecipe,
    pub(crate) plan: WavSizePlan,
    format: SampleFormat,
    pub(crate) qc: Option<DeliveryQc>,
    state: Arc<Mutex<Progress>>,
}

impl Delivery {
    pub(crate) fn new(
        recipe: DeliveryRecipe,
        request: &ExportRequest,
    ) -> Result<Self, PreflightError> {
        let plan = recipe.plan(request)?;
        Ok(Self {
            recipe,
            plan,
            qc: None,
            format: request.wire_format,
            state: Arc::default(),
        })
    }

    pub(crate) fn measurement(&self) -> Option<DeliveryMeasurement> {
        self.state.lock().ok()?.measurement.clone()
    }

    pub(crate) fn evidence(&self) -> Option<DeliveryEvidence> {
        self.state.lock().ok()?.evidence.clone()
    }
}

#[cfg(test)]
mod tests;

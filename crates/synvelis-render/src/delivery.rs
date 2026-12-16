//! Explicit final-wire delivery. A delivery recipe is a processing input;
//! only a verified, published output has delivery evidence.
use crate::{ExportOutcome, ExportRequest, PreflightError, RecipeKey};
use ruviform_audio_core::{ChannelLayout, SampleFormat, SampleRate};
use ruviform_io_wav::{BextTimeReference, WavOutputSpec, WavSizePlan, WavWriteOptions, plan_wav};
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

/// Time-only v0 bext. No unapproved metadata, file names or machine identity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BroadcastOptions {
    /// Requested dialect.
    pub container: Container,
    /// First sample since midnight, strictly less than one day at output rate.
    pub time_reference: Option<u64>,
}

impl BroadcastOptions {
    pub(crate) fn options(self) -> WavWriteOptions {
        let options = match self.container {
            Container::Classic => WavWriteOptions::classic(),
            Container::Rf64 => WavWriteOptions::rf64(),
        };
        self.time_reference.map_or(options, |n| {
            options.with_bext_time_reference(BextTimeReference {
                samples_since_midnight: n,
            })
        })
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    pub fn key(self, processing: RecipeKey) -> RecipeKey {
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
        RecipeKey(ContentDigest::sha256(&bytes))
    }

    /// Exact RF layout including header, pad and any explicit tail.
    ///
    /// # Errors
    /// Unknown tail, empty/inverted range, invalid profile, overflow, or
    /// insufficient container capacity. No staging or destination mutation.
    pub fn plan(self, request: &ExportRequest) -> Result<WavSizePlan, PreflightError> {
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
        plan_wav(&stream, frames, &self.broadcast.options())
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
        Ok(Self {
            recipe,
            plan: recipe.plan(request)?,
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

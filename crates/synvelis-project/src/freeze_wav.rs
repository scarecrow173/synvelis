//! Wire-neutral facts for a bounded, versioned track-freeze WAV.
//!
//! These facts describe exact bytes and decoded PCM. Constructing them does not
//! grant authority to adopt an artifact, change a Project or replace a track.

use serde::{Deserialize, Serialize};

/// Maximum frames in the currently supported first-party freeze output.
pub const FREEZE_WAV_MAX_FRAMES: u64 = 262_144;
/// Maximum encoded bytes, including a bounded WAV container overhead.
pub const FREEZE_WAV_MAX_BYTES: u64 = FREEZE_WAV_MAX_FRAMES * 8 + 4096;

/// Complete immutable output identity for a version-one freeze WAV.
///
/// The PCM digest is domain-separated: rate as little-endian u32, channel
/// count as little-endian u32, frame count as little-endian u64 and frame-major
/// little-endian f32 sample bits, following the `synvelis/track-freeze/pcm/v1\0`
/// domain label. A claimed digest here is not a verification result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FreezeWavFacts {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Stored channels (one or two).
    pub channels: u16,
    /// Exact decoded frame count per channel from engine frame zero.
    pub frames: u64,
    /// Exact length of the WAV byte representation.
    pub byte_len: u64,
    /// SHA-256 over the complete encoded WAV.
    pub wav_sha256: [u8; 32],
    /// SHA-256 over the versioned decoded PCM representation.
    pub pcm_sha256: [u8; 32],
}

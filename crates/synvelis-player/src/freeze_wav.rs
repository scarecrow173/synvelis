//! Non-RT, bounded validation of the same immutable freeze WAV bytes that will
//! be opened for playback. This proves output identity, not an original-track
//! lease or permission to activate a graph.

use std::io::Cursor;
use std::sync::Arc;

use ruviform_audio_core::SampleFormat;
use ruviform_exec::CancellationToken;
use ruviform_media_io::{CodecFormat, CodecId, ContainerFormat, DecodeMode, Demuxer};
use ruviform_media_reader::SourceReader;
use sha2::{Digest, Sha256};
use synvelis_project::freeze_wav::{FREEZE_WAV_MAX_BYTES, FREEZE_WAV_MAX_FRAMES, FreezeWavFacts};

use crate::error::ResolveError;

const CHUNK: usize = 4096;

/// Private bytes whose complete container and decoded PCM identity were
/// independently verified. No mutable path is reopened on playback.
pub struct VerifiedFreezeWavBytes {
    bytes: Arc<[u8]>,
    facts: FreezeWavFacts,
}

impl VerifiedFreezeWavBytes {
    /// The facts established for the exact owned bytes.
    #[must_use]
    pub const fn facts(&self) -> FreezeWavFacts {
        self.facts
    }

    /// Open the same immutable bytes at frame zero, for the regular canonical
    /// source-reader/prefetch path.
    ///
    /// # Errors
    /// Returns a typed decoder error; never substitutes another source.
    pub fn into_reader(self) -> Result<SourceReader<'static>, ResolveError> {
        guarded(|| reader(self.bytes, self.facts))
    }
}

fn corrupt(detail: impl std::fmt::Display) -> ResolveError {
    ResolveError::Corrupt {
        detail: detail.to_string(),
    }
}

// The external demux/decoder may unwind. Contain that failure at the
// non-RT verification boundary, not in a renderer or callback.
fn guarded<T>(f: impl FnOnce() -> Result<T, ResolveError>) -> Result<T, ResolveError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .map_err(|_| corrupt("freeze WAV decoder panicked"))?
}

fn checkpoint(cancel: &CancellationToken) -> Result<(), ResolveError> {
    if cancel.is_cancelled() {
        Err(ResolveError::Cancelled)
    } else {
        Ok(())
    }
}

fn reader(bytes: Arc<[u8]>, facts: FreezeWavFacts) -> Result<SourceReader<'static>, ResolveError> {
    let demuxer = ruviform_io_symphonia::open_demuxer(Cursor::new(bytes)).map_err(corrupt)?;
    let [stream] = demuxer.streams() else {
        return Err(corrupt("expected one freeze WAV stream"));
    };
    let Some(CodecFormat::Audio(native)) = stream.codec.native_format.get() else {
        return Err(corrupt("missing freeze WAV native format"));
    };
    if demuxer.container().format != ContainerFormat::Wav
        || stream.codec.codec != CodecId::Pcm
        || native.sample_format != SampleFormat::F32
        || native.sample_rate.get() != facts.sample_rate
        || native.layout.channels() != u32::from(facts.channels)
    {
        return Err(corrupt("unexpected freeze WAV wire format"));
    }
    let stream_id = stream.stream.id;
    let reader = SourceReader::open(Box::new(demuxer), stream_id, DecodeMode::Canonical)
        .map_err(corrupt)?;
    let canonical = reader.metadata().canonical;
    if canonical.sample_rate.get() != facts.sample_rate
        || canonical.layout.channels() != u32::from(facts.channels)
    {
        return Err(corrupt("freeze WAV canonical geometry mismatch"));
    }
    Ok(reader)
}

/// Validate the complete bounded WAV and decoded PCM before admitting it to
/// media preparation. The optional producer planes are compared sample for
/// sample by bit pattern in addition to the independently measured digest.
/// Neither the producer planes nor the original media are needed to re-open
/// an already verified artifact: the persisted output identity is sufficient.
///
/// # Errors
/// Cancellation, bounds violations, byte length/hash, container/wire format,
/// decoded geometry, non-finite PCM, exact sample comparison or PCM hash
/// failure are returned before any verified reader is granted.
pub fn verify_freeze_wav(
    bytes: Vec<u8>,
    facts: FreezeWavFacts,
    producer_planes: Option<&[Vec<f32>]>,
    cancel: &CancellationToken,
) -> Result<VerifiedFreezeWavBytes, ResolveError> {
    checkpoint(cancel)?;
    if facts.frames == 0
        || facts.frames > FREEZE_WAV_MAX_FRAMES
        || facts.byte_len > FREEZE_WAV_MAX_BYTES
        || facts.sample_rate == 0
        || !matches!(facts.channels, 1 | 2)
    {
        return Err(corrupt("freeze WAV receipt exceeds supported geometry"));
    }
    let byte_len = u64::try_from(bytes.len()).map_err(corrupt)?;
    if byte_len != facts.byte_len {
        return Err(corrupt("freeze WAV byte length mismatch"));
    }
    let wav_sha256: [u8; 32] = Sha256::digest(&bytes).into();
    if wav_sha256 != facts.wav_sha256 {
        return Err(corrupt("freeze WAV digest mismatch"));
    }
    let channels = usize::from(facts.channels);
    let frames = usize::try_from(facts.frames).map_err(corrupt)?;
    if producer_planes.is_some_and(|planes| {
        planes.len() != channels || planes.iter().any(|plane| plane.len() != frames)
    }) {
        return Err(corrupt("freeze producer PCM geometry mismatch"));
    }

    let bytes: Arc<[u8]> = bytes.into();
    guarded(|| {
        let mut reader = reader(Arc::clone(&bytes), facts)?;
        let mut pcm = Sha256::new();
        pcm.update(b"synvelis/track-freeze/pcm/v1\0");
        pcm.update(facts.sample_rate.to_le_bytes());
        pcm.update(u32::from(facts.channels).to_le_bytes());
        pcm.update(facts.frames.to_le_bytes());
        let mut scratch = vec![vec![0.0f32; CHUNK]; channels];
        let mut decoded = 0usize;
        loop {
            checkpoint(cancel)?;
            let mut views: Vec<&mut [f32]> = scratch.iter_mut().map(Vec::as_mut_slice).collect();
            let outcome = reader.read_planar(&mut views, CHUNK).map_err(corrupt)?;
            let end = decoded
                .checked_add(outcome.frames)
                .filter(|end| *end <= frames)
                .ok_or_else(|| corrupt("freeze WAV decoded frame count mismatch"))?;
            for frame in decoded..end {
                for (channel, plane) in scratch.iter().enumerate() {
                    let sample = plane[frame - decoded];
                    if !sample.is_finite()
                        || producer_planes.is_some_and(|expected| {
                            sample.to_bits() != expected[channel][frame].to_bits()
                        })
                    {
                        return Err(corrupt("freeze WAV decoded sample mismatch"));
                    }
                    pcm.update(sample.to_bits().to_le_bytes());
                }
            }
            decoded = end;
            if outcome.eof {
                break;
            }
            if outcome.frames == 0 {
                return Err(corrupt("freeze WAV decoder made no progress"));
            }
        }
        let digest: [u8; 32] = pcm.finalize().into();
        if decoded != frames || digest != facts.pcm_sha256 {
            return Err(corrupt("freeze WAV PCM length or digest mismatch"));
        }
        checkpoint(cancel)
    })?;
    Ok(VerifiedFreezeWavBytes { bytes, facts })
}

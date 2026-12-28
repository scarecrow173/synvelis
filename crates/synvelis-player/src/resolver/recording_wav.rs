//! Non-RT verification of the selected, already-open recording WAV.
//! The backup caller owns the rooted descriptor, never a provider/stage path.

use std::fs::File;
use std::io::{Read, Seek};

use ruviform_audio_core::{ChannelLayout, SampleFormat};
use ruviform_media_core::Fact;
use ruviform_media_io::{
    CodecFormat, CodecId, ContainerFormat, ContainerObservation, DecodeMode, Demuxer,
};
use ruviform_media_reader::SourceReader;
use sha2::{Digest, Sha256};

use crate::error::ResolveError;

fn corrupt(detail: impl std::fmt::Display) -> ResolveError {
    ResolveError::Corrupt {
        detail: detail.to_string(),
    }
}

fn checkpoint(cancelled: &dyn Fn() -> bool) -> Result<(), ResolveError> {
    if cancelled() {
        Err(ResolveError::Cancelled)
    } else {
        Ok(())
    }
}

/// Establish the complete decoded frame count of the canonical lossless
/// mono/stereo f32 WAV produced by the ordinary recording publisher. The
/// already-open regular file is hashed, rewound and handed to the existing
/// decoder; the fixed Saved backup later independently rechecks copied bytes.
/// This does not prove the lifetime or contents of a separate recovery stage.
///
/// # Errors
/// Cancellation, changed byte length or SHA-256, unsupported container/PCM
/// geometry, decoder failure, or incomplete frame data.
pub fn verify_finalized_recording_wav(
    file: File,
    byte_len: u64,
    digest: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<u64, ResolveError> {
    inspect_finalized_recording_wav(file, byte_len, digest, cancelled).map(|wav| wav.frames)
}

/// Measured facts of the complete canonical recording, independent of
/// any one Saved source, stream, or clip window.
#[derive(Debug)]
pub struct FinalizedRecordingWav {
    /// Actual decoded frames per channel.
    pub frames: u64,
    /// Native sample rate of the stored stream.
    pub sample_rate: u32,
    /// Number of selected channels in the published PCM.
    pub channels: u32,
    /// SHA-256 of all interleaved F32LE samples in source order.
    pub raw_sha256: String,
}

/// Verify a canonical recording and recover the PCM identity retained by
/// explicit Punch and `NativeOnly` receipts, without reading a staging path.
///
/// # Errors
/// Same failure conditions as [`verify_finalized_recording_wav`].
pub fn inspect_finalized_recording_wav(
    file: File,
    byte_len: u64,
    digest: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<FinalizedRecordingWav, ResolveError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        verify(file, byte_len, digest, cancelled)
    }))
    .map_err(|_| corrupt("recording WAV decoder panicked"))?
}

fn verify(
    mut file: File,
    byte_len: u64,
    digest: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<FinalizedRecordingWav, ResolveError> {
    file.rewind().map_err(corrupt)?;
    let mut sha = Sha256::new();
    let mut count = 0u64;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        checkpoint(cancelled)?;
        let width = usize::try_from(
            byte_len
                .saturating_sub(count)
                .saturating_add(1)
                .min(buffer.len() as u64),
        )
        .map_err(corrupt)?;
        let read = file.read(&mut buffer[..width]).map_err(corrupt)?;
        if read == 0 {
            break;
        }
        count = count
            .checked_add(read as u64)
            .ok_or_else(|| corrupt("recording byte count overflow"))?;
        if count > byte_len {
            return Err(corrupt("recording WAV grew"));
        }
        sha.update(&buffer[..read]);
    }
    let actual = format!("sha256:{:x}", sha.finalize());
    if count != byte_len || actual != digest {
        return Err(ResolveError::HashMismatch {
            expected: digest.to_owned(),
            actual,
        });
    }
    checkpoint(cancelled)?;
    file.rewind().map_err(corrupt)?;

    verify_geometry(file, byte_len, cancelled)
}

fn verify_geometry(
    file: File,
    byte_len: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<FinalizedRecordingWav, ResolveError> {
    let demuxer =
        ruviform_io_symphonia::open_demuxer_with_wav_observation(file).map_err(corrupt)?;
    let Fact::Known(ContainerObservation::Wav(observation)) = demuxer.container_observation()
    else {
        return Err(corrupt("missing exact classic RIFF observation"));
    };
    let wire = observation.format;
    // The ordinary publisher writes Mono/Stereo as classical 16-byte
    // WAVEFORMATEX IEEE float (tag 3), with no declared speaker mask.
    // Do not reinterpret an explicitly masked extensible WAV as that profile.
    if wire.tag != 3
        || wire.bits_per_sample != 32
        || !wire.pcm_geometry_valid()
        || !matches!(wire.channels, 1 | 2)
        || observation.extensible != Fact::NotDeclared
        || !observation
            .chunks
            .iter()
            .any(|chunk| &chunk.id == b"fmt " && chunk.size == 16)
    {
        return Err(corrupt("not a classic ordinary recording WAV"));
    }
    let Fact::Known(wire_frames) = observation.frame_count else {
        return Err(corrupt("invalid recording RIFF data extent"));
    };
    let channels = u32::from(wire.channels);
    // No speaker role is declared by a classic one-channel WAV. The
    // actual decoder may name the sole plane FrontLeft or Mono; verify
    // its exact one-channel geometry and PCM, not a fabricated mask.
    // Stereo still must have the existing ordered stereo layout.
    let layout_ok = |layout: ChannelLayout| {
        layout.channels() == channels
            && (channels == 1 || layout.speaker_mask() == ChannelLayout::Stereo.speaker_mask())
    };
    let [stream] = demuxer.streams() else {
        return Err(corrupt("expected exactly one recording WAV stream"));
    };
    let Some(CodecFormat::Audio(native)) = stream.codec.native_format.get() else {
        return Err(corrupt("missing recording native format"));
    };
    if demuxer.container().format != ContainerFormat::Wav
        || stream.codec.codec != CodecId::Pcm
        || native.sample_format != SampleFormat::F32
        || native.sample_rate.get() != wire.sample_rate
        || !layout_ok(native.layout)
    {
        return Err(corrupt("not an ordinary canonical recording WAV"));
    }
    let stream_id = stream.stream.id;
    let mut reader =
        SourceReader::open(Box::new(demuxer), stream_id, DecodeMode::Canonical).map_err(corrupt)?;
    let known = reader.metadata().canonical;
    if known.sample_rate.get() != wire.sample_rate
        || !layout_ok(known.layout)
        || known.sample_format != SampleFormat::F32
    {
        return Err(corrupt("canonical recording decode geometry mismatch"));
    }
    let Fact::Known(declared) = reader.metadata().frame_count else {
        return Err(corrupt("unknown recording frame extent"));
    };
    if declared == 0 || declared != wire_frames || declared > byte_len / (4 * u64::from(channels)) {
        return Err(corrupt("invalid recording frame extent"));
    }
    let raw_sha256 = decode_extent(&mut reader, channels, declared, cancelled)?;
    Ok(FinalizedRecordingWav {
        frames: declared,
        sample_rate: wire.sample_rate,
        channels,
        raw_sha256,
    })
}

fn decode_extent(
    reader: &mut SourceReader<'_>,
    channels: u32,
    declared: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, ResolveError> {
    const CHUNK: usize = 4096;
    let mut scratch = vec![vec![0.0_f32; CHUNK]; usize::try_from(channels).map_err(corrupt)?];
    let mut pcm = Vec::with_capacity(CHUNK * scratch.len() * 4);
    let mut sha = Sha256::new();
    let mut count = 0_u64;
    loop {
        checkpoint(cancelled)?;
        let mut views: Vec<&mut [f32]> = scratch.iter_mut().map(Vec::as_mut_slice).collect();
        let outcome = reader.read_planar(&mut views, CHUNK).map_err(corrupt)?;
        count = count
            .checked_add(outcome.frames as u64)
            .filter(|n| *n <= declared)
            .ok_or_else(|| corrupt("recording WAV decoded extent exceeds declaration"))?;
        pcm.clear();
        for frame in 0..outcome.frames {
            for plane in &scratch {
                pcm.extend_from_slice(&plane[frame].to_le_bytes());
            }
        }
        sha.update(&pcm);
        if outcome.eof {
            break;
        }
        if outcome.frames == 0 {
            return Err(corrupt("recording WAV decoder made no progress"));
        }
    }
    if count != declared {
        return Err(corrupt("recording WAV ended before declared frame extent"));
    }
    checkpoint(cancelled)?;
    Ok(format!("sha256:{:x}", sha.finalize()))
}

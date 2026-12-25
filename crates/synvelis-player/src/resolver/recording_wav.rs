//! Non-RT verification of the selected, already-open ordinary recording WAV.
//! The backup caller owns the rooted descriptor, never a provider/stage path.

use std::fs::File;
use std::io::{Read, Seek};

use ruviform_audio_core::{ChannelLayout, SampleFormat};
use ruviform_media_core::Fact;
use ruviform_media_io::{CodecFormat, CodecId, ContainerFormat, DecodeMode, Demuxer};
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
) -> Result<u64, ResolveError> {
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

    let demuxer = ruviform_io_symphonia::open_demuxer(file).map_err(corrupt)?;
    let [stream] = demuxer.streams() else {
        return Err(corrupt("expected exactly one recording WAV stream"));
    };
    let Some(CodecFormat::Audio(native)) = stream.codec.native_format.get() else {
        return Err(corrupt("missing recording native format"));
    };
    let channels = native.layout.channels();
    let expected_layout = match channels {
        1 => ChannelLayout::Mono,
        2 => ChannelLayout::Stereo,
        _ => return Err(corrupt("unsupported ordinary recording channel geometry")),
    };
    if demuxer.container().format != ContainerFormat::Wav
        || stream.codec.codec != CodecId::Pcm
        || native.sample_format != SampleFormat::F32
        || native.layout.speaker_mask() != expected_layout.speaker_mask()
    {
        return Err(corrupt("not an ordinary canonical recording WAV"));
    }
    let rate = native.sample_rate;
    let stream_id = stream.stream.id;
    let mut reader =
        SourceReader::open(Box::new(demuxer), stream_id, DecodeMode::Canonical).map_err(corrupt)?;
    let known = reader.metadata().canonical;
    if known.sample_rate != rate
        || known.layout.speaker_mask() != expected_layout.speaker_mask()
        || known.sample_format != SampleFormat::F32
    {
        return Err(corrupt("canonical recording decode geometry mismatch"));
    }
    let Fact::Known(declared) = reader.metadata().frame_count else {
        return Err(corrupt("unknown recording frame extent"));
    };
    if declared == 0 || declared > byte_len / (4 * u64::from(channels)) {
        return Err(corrupt("invalid recording frame extent"));
    }
    decode_extent(&mut reader, channels, declared, cancelled)
}

fn decode_extent(
    reader: &mut SourceReader<'_>,
    channels: u32,
    declared: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<u64, ResolveError> {
    const CHUNK: usize = 4096;
    let mut scratch = vec![vec![0.0_f32; CHUNK]; usize::try_from(channels).map_err(corrupt)?];
    let mut count = 0_u64;
    loop {
        checkpoint(cancelled)?;
        let mut views: Vec<&mut [f32]> = scratch.iter_mut().map(Vec::as_mut_slice).collect();
        let outcome = reader.read_planar(&mut views, CHUNK).map_err(corrupt)?;
        count = count
            .checked_add(outcome.frames as u64)
            .filter(|n| *n <= declared)
            .ok_or_else(|| corrupt("recording WAV decoded extent exceeds declaration"))?;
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
    Ok(count)
}

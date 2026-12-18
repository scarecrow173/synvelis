//! Readback verification: the sealed staged WAV is read through
//! `SealedFile::open_readback` — a read-only view of the sealed temp,
//! independent of the muxer's write path — then demuxed through an
//! independent reader (symphonia demux + [`SourceReader`] canonical
//! decode) before publish. The hook asserts stream shape, canonical
//! rate/channel geometry and decoded frame count against
//! [`OutputFacts`]; with `expect_pcm` it also compares every decoded
//! sample. Any failure lands as `RenderError::Verify` — the temp is
//! discarded, never published.

use std::io;

use ruviform_audio::render::OutputFacts;
use ruviform_audio_core::SampleRate;
use ruviform_io_file::SealedFile;
use ruviform_media_io::{DecodeMode, Demuxer, Error as MediaError, ErrorKind};
use ruviform_media_reader::SourceReader;

/// What the verify stage actually established — recorded on the
/// receipt so `Completed` always carries verified output evidence.
#[derive(Clone, Debug, PartialEq)]
pub struct VerifiedOutput {
    /// Decoded frames read back.
    pub frames: u64,
    /// Decoded channel count.
    pub channels: usize,
    /// Declared sample rate.
    pub sample_rate: u32,
    /// The staged file was reopened through an independent reader —
    /// `false` when a caller-supplied verify hook replaced the
    /// built-in one (facts-derived evidence, honesty preserved).
    pub reopened: bool,
    /// Whether caller PCM comparison ran and passed.
    pub pcm_checked: bool,
}

/// Decode scratch width — frames decoded per `read_planar` call.
const CHUNK: usize = 8192;

fn invalid(detail: &'static str) -> MediaError {
    MediaError::with_source(
        ErrorKind::InvalidData,
        io::Error::new(io::ErrorKind::InvalidData, detail),
    )
}

/// A bridge-worker panic mapped to the same typed verify failure the
/// pipeline already classifies — the staged temp is discarded, never
/// published.
fn worker_panic(payload: &(dyn std::any::Any + Send)) -> MediaError {
    let detail = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic");
    MediaError::with_source(
        ErrorKind::Io,
        io::Error::other(format!("verify worker panicked: {detail}")),
    )
}

// The borrowed demuxer bridge resumes an unwinding worker on this
// thread. Keep that failure inside the typed verification pipeline.
fn guarded_decode<T>(read: impl FnOnce() -> Result<T, MediaError>) -> Result<T, MediaError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
        .map_err(|payload| worker_panic(&*payload))?
}

/// Decoded output returned by the bridge worker — canonical facts plus
/// the planes the caller still needs for `expect_pcm`. `Send` by
/// construction so it can leave the worker-thread callback.
struct DecodedPlanes {
    rate: u32,
    channels: usize,
    frames: u64,
    planes: Option<Vec<Vec<f32>>>,
}

/// Demux + canonical decode through the borrowed demuxer — runs on the
/// bridge's worker thread; returns what the caller needs to finish
/// evidence and PCM comparison on the calling thread.
fn decode_borrowed(
    demuxer: &mut dyn Demuxer,
    facts_rate: SampleRate,
    facts_channels: u32,
    facts_frames: u64,
    collect_pcm: bool,
) -> Result<DecodedPlanes, MediaError> {
    let stream = {
        let streams = demuxer.streams();
        if streams.len() != 1 {
            return Err(invalid("expected exactly one stream"));
        }
        streams[0].clone()
    };
    // The reader holds a `Box<dyn Demuxer + '_>` built from the
    // callback's `&mut dyn` reborrow (`impl Demuxer for &mut D`) — the
    // borrow stays inside this scope and never reaches the return.
    let mut reader =
        SourceReader::open(Box::new(demuxer), stream.stream.id, DecodeMode::Canonical)?;
    let canonical = reader.metadata().canonical;
    // Layout *variants* may differ across the independent reopen (an
    // unpositioned WAV decodes as `Custom`, not `Mono`/`Stereo`) — the
    // contract being verified is rate + channel count + frames.
    if canonical.sample_rate != facts_rate || canonical.layout.channels() != facts_channels {
        return Err(invalid("rate or channel count mismatch"));
    }
    let channels = canonical.layout.channels() as usize;
    // Without a comparison hook the worker only needs the current chunk.
    let mut planes = collect_pcm.then(|| vec![Vec::new(); channels]);
    let mut scratch = vec![vec![0.0f32; CHUNK]; channels];
    let mut frames = 0u64;
    loop {
        let mut views: Vec<&mut [f32]> = scratch.iter_mut().map(Vec::as_mut_slice).collect();
        let outcome = reader.read_planar(&mut views, CHUNK)?;
        frames = frames
            .checked_add(outcome.frames as u64)
            .filter(|n| *n <= facts_frames)
            .ok_or_else(|| invalid("decoded frame count mismatch"))?;
        if let Some(planes) = &mut planes {
            for (plane, src) in planes.iter_mut().zip(&scratch) {
                plane.extend_from_slice(&src[..outcome.frames]);
            }
        }
        if outcome.eof {
            break;
        }
        if outcome.frames == 0 {
            return Err(invalid("decoder made no progress"));
        }
    }
    if frames != facts_frames {
        return Err(invalid("decoded frame count mismatch"));
    }
    Ok(DecodedPlanes {
        rate: canonical.sample_rate.get(),
        channels,
        frames,
        planes,
    })
}

/// Reads `sealed` back through its read-only readback surface and
/// decodes it through the independent reader path.
///
/// The demuxer owns its source (`MediaSource: 'static`) while the
/// readback is a borrowed, `!Send` `Read + Seek` — so the decode runs
/// through [`ruviform_io_symphonia::with_borrowed_demuxer`]: this
/// thread serves the borrowed readback while the bridge's worker owns
/// the demuxer. In-flight encoded bytes stay bounded by the bridge's
/// per-chunk cap rather than the staged size — the same bounded
/// profile as the pre-staging `File` source. The bridge keeps the
/// no-path-reopen guarantee — the decode reads the sealed object
/// itself, not a swapped stand-in.
///
/// # Errors
/// [`MediaError`] — readback, decode or comparison failure.
pub fn reopen_check(
    sealed: &mut SealedFile,
    facts: &OutputFacts,
    expect_pcm: crate::spec::PcmExpectRef<'_>,
) -> Result<VerifiedOutput, MediaError> {
    let mut readback = sealed
        .open_readback()
        .map_err(|e| MediaError::with_source(ErrorKind::Io, e))?;
    let facts_rate = facts.sample_rate;
    let facts_channels = facts.layout.channels();
    let facts_frames = facts.frames_emitted;
    let collect_pcm = expect_pcm.is_some();
    let decoded = guarded_decode(move || {
        ruviform_io_symphonia::with_borrowed_demuxer(&mut readback, move |demuxer| {
            decode_borrowed(
                demuxer,
                facts_rate,
                facts_channels,
                facts_frames,
                collect_pcm,
            )
        })
    })?;
    let pcm_checked = if let Some(expect) = expect_pcm {
        let planes = decoded
            .planes
            .as_deref()
            .ok_or_else(|| invalid("missing PCM comparison data"))?;
        if !expect(planes) {
            return Err(invalid("PCM expectation refused"));
        }
        true
    } else {
        false
    };
    Ok(VerifiedOutput {
        frames: decoded.frames,
        channels: decoded.channels,
        sample_rate: decoded.rate,
        reopened: true,
        pcm_checked,
    })
}

/// Check the caller's exact owned staged-byte copy. The caller can hash
/// these very bytes before transferring them here; no file is reopened
/// during verification. Bound decoded output by the expected frame count
/// and reject alternate codec/container/wire representations before decode.
pub(crate) fn check_freeze_snapshot(
    bytes: Vec<u8>,
    facts: &OutputFacts,
    expected: &[Vec<f32>],
) -> Result<(), MediaError> {
    check_f32_wav(bytes, facts, expected)
}

pub(crate) fn check_f32_wav(
    bytes: impl AsRef<[u8]> + Send + Sync + 'static,
    facts: &OutputFacts,
    expected: &[Vec<f32>],
) -> Result<(), MediaError> {
    use ruviform_audio_core::SampleFormat;
    use ruviform_media_io::{CodecFormat, CodecId, ContainerFormat};

    let decoded = guarded_decode(move || {
        let mut demuxer = ruviform_io_symphonia::open_demuxer(std::io::Cursor::new(bytes))?;
        let [stream] = demuxer.streams() else {
            return Err(invalid("expected one staged WAV stream"));
        };
        let Some(CodecFormat::Audio(native)) = stream.codec.native_format.get() else {
            return Err(invalid("missing staged WAV native format"));
        };
        if demuxer.container().format != ContainerFormat::Wav
            || stream.codec.codec != CodecId::Pcm
            || native.sample_format != SampleFormat::F32
            || native.sample_rate != facts.sample_rate
            || native.layout.channels() != facts.layout.channels()
        {
            return Err(invalid("unexpected staged WAV wire format"));
        }
        decode_borrowed(
            &mut demuxer,
            facts.sample_rate,
            facts.layout.channels(),
            facts.frames_emitted,
            true,
        )
    })?;
    let actual = decoded
        .planes
        .as_deref()
        .ok_or_else(|| invalid("missing decoded staged PCM"))?;
    if actual.len() != expected.len()
        || !actual.iter().zip(expected).all(|(a, b)| {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
        })
    {
        return Err(invalid("staged PCM bit comparison failed"));
    }
    Ok(())
}

/// Synthesizes verify evidence from [`OutputFacts`] when a
/// caller-supplied hook replaced the built-in reopen — the receipt
/// stays honest: `reopened`/`pcm_checked` are `false`.
#[must_use]
pub fn facts_evidence(facts_channels: usize, facts_rate: u32, facts_frames: u64) -> VerifiedOutput {
    VerifiedOutput {
        frames: facts_frames,
        channels: facts_channels,
        sample_rate: facts_rate,
        reopened: false,
        pcm_checked: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synvelis_player::fixture::wav_pcm16;

    #[test]
    fn bridge_panic_becomes_a_verification_failure() {
        let mut source = io::Cursor::new(wav_pcm16(2, 48_000, 8));
        let result: Result<(), MediaError> = guarded_decode(|| {
            ruviform_io_symphonia::with_borrowed_demuxer(&mut source, |_| {
                panic!("intentional readback failure")
            })
        });
        assert!(result.is_err());
    }

    #[test]
    fn structural_readback_retains_no_sample_planes() {
        for frames in [CHUNK - 1, CHUNK, CHUNK + 1, CHUNK * 8 + 1] {
            let mut source = io::Cursor::new(wav_pcm16(2, 48_000, frames));
            let count = u64::try_from(frames).unwrap();
            let result = ruviform_io_symphonia::with_borrowed_demuxer(&mut source, |demuxer| {
                decode_borrowed(demuxer, SampleRate::new(48_000).unwrap(), 2, count, false)
            })
            .unwrap();
            assert_eq!(result.frames, count);
            assert_eq!(result.channels, 2);
            assert!(result.planes.is_none());
        }
    }
}

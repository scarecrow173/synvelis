//! Verified resolver: stable `SourceId` → applied asset → verified
//! blob → `SourceReader` + bounded `Prefetch`. Everything here is
//! non-RT preparation; the returned consumer is the only RT endpoint.
//!
//! Failures are typed: corrupt bytes, hash mismatch, unsupported
//! codec, unresolved source and missing media are distinct variants —
//! a pre-import path or an unverified source can never resolve.

use ruviform_io_symphonia::{FlacCheckedReader, FlacFacts};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;

use synvelis_project::{AssetId, Project, SourceId, SourceState};

use ruviform_audio_core::AudioFormat;
use ruviform_media_core::{Fact, StreamKind};
use ruviform_media_io::{CodecId, DecodeMode, Demuxer};
use ruviform_media_reader::{
    Prefetch, PrefetchConfig, PrefetchConsumer, PrefetchHandle, PrefetchProducer, SourceReader,
};

use crate::blob::open_blob_verified;
use crate::error::ResolveError;
use crate::freeze_wav::{FrozenPlaybackReady, prepare_frozen_playback};

#[path = "resolver/recording_wav.rs"]
mod recording_wav;
pub use recording_wav::{
    FinalizedRecordingWav, inspect_finalized_recording_wav, verify_finalized_recording_wav,
};

/// A fully prepared clip playback path: reader inside the producer,
/// consumer ready for the RT side, canonical format recorded.
pub struct PreparedClip {
    /// Non-RT control surface (seek/reopen/telemetry).
    pub handle: PrefetchHandle,
    /// Non-RT decode worker — the driver pumps it deterministically.
    pub producer: PrefetchProducer,
    /// RT fill endpoint — installed inside the clip processor.
    pub consumer: PrefetchConsumer,
    /// Canonical `f32` planar format of this source.
    pub canonical: AudioFormat,
    /// Container-declared frame count (`Fact`-classified).
    pub declared_frames: Fact<u64>,
    /// Verified content digest backing this resolution.
    pub digest: String,
}

/// Runs the full verified-open chain for `source_id` — state gate,
/// asset check, blob read + digest verify, demuxer open, audio-stream
/// and PCM / native FLAC profile checks, and `SourceReader` open in canonical decode
/// mode — returning the reader plus its canonical format, declared
/// frame count, and verified digest. Shared by [`prepare`] and
/// [`canonical_format`] so both observe identical verification.
///
/// # Errors
/// Missing project references, blob or codec mismatch and all read errors
/// are surfaced before the reader is returned. Non-RT control jobs only.
pub fn open_verified(
    project: &Project,
    source_id: SourceId,
    media_root: &Path,
) -> Result<(SourceReader<'static>, AudioFormat, Fact<u64>, String), ResolveError> {
    if let Some(binding) = project
        .frozen_tracks
        .values()
        .find(|binding| binding.artifact_source == source_id)
    {
        let cancel = ruviform_exec::CancellationToken::new();
        let ready = prepare_frozen_playback(project, binding, media_root, &cancel)?;
        let digest = ready.digest().to_string();
        let reader = ready.into_reader()?;
        let canonical = reader.metadata().canonical;
        let declared = reader.metadata().frame_count;
        return Ok((reader, canonical, declared, digest));
    }
    let source = project
        .sources
        .get(&source_id)
        .ok_or(ResolveError::UnresolvedSource { source_id })?;
    if source.state < SourceState::Verified {
        return Err(ResolveError::UnverifiedSource {
            source_id,
            state: format!("{:?}", source.state),
        });
    }
    let asset_id: AssetId = source.asset_id;
    if !project.assets.contains_key(&asset_id) {
        return Err(ResolveError::MissingAsset { asset_id });
    }
    let digest = source.content_digest.clone();
    let blob = open_blob_verified(media_root, &digest)?;
    let mut file = blob.file;
    let facts = checked_flac(&mut file, source_id)?.map(|r| *r.facts());
    let reader = playback_reader(file, source_id, facts.as_ref())?;
    let declared = facts.map_or(reader.metadata().frame_count, |f| f.total);
    let canonical = reader.metadata().canonical;
    Ok((reader, canonical, declared, digest))
}

fn corrupt(error: impl std::fmt::Display) -> ResolveError {
    ResolveError::Corrupt {
        detail: error.to_string(),
    }
}

// Both import and resolution inspect the same immutable, verified handle.
// A FLAC stream embedded in another container is not a native FLAC file.
pub(crate) fn checked_flac(
    file: &mut File,
    source_id: SourceId,
) -> Result<Option<FlacCheckedReader>, ResolveError> {
    let mut magic = [0; 4];
    file.read_exact(&mut magic).map_err(corrupt)?;
    file.rewind().map_err(corrupt)?;
    if &magic != b"fLaC" {
        return Ok(None);
    }
    // STREAMINFO's largest possible block is finite. Canonical reads below
    // slice it separately; ordinary encoders can emit packets >4096 frames.
    let reader = FlacCheckedReader::open(
        file.try_clone().map_err(corrupt)?,
        true,
        usize::from(u16::MAX),
    )
    .map_err(|e| {
        if e.kind() == ruviform_media_io::ErrorKind::Unsupported {
            ResolveError::UnsupportedCodec {
                source_id,
                detail: e.to_string(),
            }
        } else {
            corrupt(e)
        }
    })?;
    if reader.facts().original_bits != 16 || !matches!(reader.facts().channels, 1 | 2) {
        return Err(ResolveError::UnsupportedCodec {
            source_id,
            detail: "expected mono/stereo 16-bit FLAC".into(),
        });
    }
    Ok(Some(reader))
}

pub(crate) fn playback_reader(
    mut file: File,
    source_id: SourceId,
    flac: Option<&FlacFacts>,
) -> Result<SourceReader<'static>, ResolveError> {
    // try_clone shares an offset; checked_flac has finished and been dropped.
    file.rewind().map_err(corrupt)?;
    let demuxer = ruviform_io_symphonia::open_demuxer(file).map_err(corrupt)?;
    let stream = demuxer
        .streams()
        .iter()
        .find(|s| s.stream.kind == StreamKind::Audio)
        .ok_or_else(|| ResolveError::UnsupportedCodec {
            source_id,
            detail: "no audio stream".into(),
        })?
        .clone();
    let expected = if flac.is_some() {
        CodecId::Flac
    } else {
        CodecId::Pcm
    };
    if stream.codec.codec != expected {
        return Err(ResolveError::UnsupportedCodec {
            source_id,
            detail: format!("codec {:?}, expected {expected:?}", stream.codec.codec),
        });
    }
    let reader = SourceReader::open(Box::new(demuxer), stream.stream.id, DecodeMode::Canonical)
        .map_err(|e| ResolveError::Corrupt {
            detail: e.to_string(),
        })?;
    let canonical = reader.metadata().canonical;
    if let Some(facts) = flac
        && (facts.rate != canonical.sample_rate.get()
            || u32::from(facts.channels) != canonical.layout.channels())
    {
        return Err(corrupt("native/canonical FLAC format mismatch"));
    }
    Ok(reader)
}

/// Probes the canonical `f32` planar [`AudioFormat`] of a registered
/// source through the same verified-open chain as [`prepare`] —
/// without acquiring prefetch resources. Used by session-layer
/// routing adapters to supply `canonical_of` to playback planning.
///
/// # Errors
/// [`ResolveError`] — identical failure classes to [`prepare`].
pub fn canonical_format(
    project: &Project,
    source_id: SourceId,
    media_root: &Path,
) -> Result<AudioFormat, ResolveError> {
    let (_, canonical, _, _) = open_verified(project, source_id, media_root)?;
    Ok(canonical)
}

/// Resolves a registered source into a prepared reader+prefetch.
///
/// Enforces the state gate: a source below
/// [`SourceState::Verified`] (e.g. a bare `RegisterSource` at
/// `Imported`) is [`ResolveError::UnverifiedSource`] — never playable.
///
/// # Errors
/// [`ResolveError`] — typed per failure class.
pub fn prepare(
    project: &Project,
    source_id: SourceId,
    media_root: &Path,
    config: &PrefetchConfig,
) -> Result<PreparedClip, ResolveError> {
    let (reader, canonical, declared, digest) = open_verified(project, source_id, media_root)?;
    prepare_opened(reader, canonical, declared, digest, config)
}

/// Consume already independently verified frozen output, opening exactly those
/// immutable bytes without re-reading or substituting the original source.
///
/// # Errors
/// Canonical decoder or prefetch preparation failure.
pub fn prepare_frozen_clip(
    ready: FrozenPlaybackReady,
    config: &PrefetchConfig,
) -> Result<PreparedClip, ResolveError> {
    let digest = ready.digest().to_string();
    let reader = ready.into_reader()?;
    let canonical = reader.metadata().canonical;
    let declared = reader.metadata().frame_count;
    prepare_opened(reader, canonical, declared, digest, config)
}

fn prepare_opened(
    reader: SourceReader<'static>,
    canonical: AudioFormat,
    declared: Fact<u64>,
    digest: String,
    config: &PrefetchConfig,
) -> Result<PreparedClip, ResolveError> {
    let (handle, producer, consumer) =
        Prefetch::manual(reader, *config).map_err(|e| ResolveError::Io {
            detail: e.to_string(),
        })?;
    Ok(PreparedClip {
        handle,
        producer,
        consumer,
        canonical,
        declared_frames: declared,
        digest,
    })
}

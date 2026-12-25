//! Non-RT derived audio. Publication produces a verified, immutable SHA-256
//! blob, not permission to edit a Project or replace a running plan.
use ruviform_audio_core::{ChannelLayout, SampleFormat, SampleRate, SpeakerMask};
use ruviform_io_wav::{WavOutputSpec, open_muxer};
use ruviform_media_io::{Muxer, Packet, PacketFlags};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use synvelis_library::{
    BlobPublisher, BlobWriteLease, ContentDigest, PrincipalId, ProviderContext, PublishDurability,
    StagedBlobPublisher,
};
use synvelis_project::{
    Asset, AssetId, ClipId, ClipPlayback, PlaybackMapping, Project, Source, SourceId, SourceRange,
    SourceState,
};

use crate::{
    blob::{open_blob_verified, sha256_stream},
    resolver::{open_verified, playback_reader},
};

mod rate;
mod stretch;
pub use rate::{RateConversionIntent, RateConversionReceipt, convert_rate};
pub use stretch::{
    DerivedStretchKey, PreparedStretchPlayback, StretchIntent, StretchPlaybackError,
    StretchPlaybackPrepare, StretchReceipt, render_stretch,
};

const BLOCK: usize = 4096;
// Maximum aggregate decoded f32 bytes per side of a bounded offline job.
const MAX_SAMPLES: usize = (128 * 1024 * 1024) / size_of::<f32>();

/// A proxy job never mutates the live project on failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProxyError {
    /// Cooperative cancellation.
    Cancelled,
    /// Invalid geometry, algorithm or revision.
    Invalid,
    /// Missing source, asset or clip.
    Missing,
    /// Offline PCM budget exceeded.
    Budget,
    /// Storage failure.
    Io(String),
    /// Codec or DSP failure.
    Media(String),
}

fn media(e: impl std::fmt::Display) -> ProxyError {
    ProxyError::Media(e.to_string())
}
fn io(e: impl std::fmt::Display) -> ProxyError {
    ProxyError::Io(e.to_string())
}
fn check(cancelled: &dyn Fn() -> bool) -> Result<(), ProxyError> {
    if cancelled() {
        Err(ProxyError::Cancelled)
    } else {
        Ok(())
    }
}

fn validate_write_lease(media_root: &Path, lease: &BlobWriteLease) -> Result<(), ProxyError> {
    if lease.covers_media_root(media_root) {
        Ok(())
    } else {
        Err(ProxyError::Io(format!(
            "blob write lease {} does not cover {}",
            lease.media_root().display(),
            media_root.display()
        )))
    }
}

/// Facts from readback, usable as a cache entry even if adoption goes stale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyBlob {
    /// Content address of the derived, verified F32 WAV.
    pub digest: String,
    /// Complete frames.
    pub frames: u64,
    /// Output sample rate.
    pub rate: u32,
    /// 1 or 2.
    pub channels: u16,
    /// Existing blob matched.
    pub reused: bool,
}

impl ProxyBlob {
    pub(crate) fn bind(
        &self,
        current: &Project,
        clip_id: ClipId,
        region: SourceRange,
        media_root: &Path,
    ) -> Result<Project, ProxyError> {
        if region.start() >= region.end()
            || u64::try_from(region.end().value()).map_err(|_| ProxyError::Invalid)? > self.frames
        {
            return Err(ProxyError::Invalid);
        }
        open_blob_verified(media_root, &self.digest).map_err(media)?;
        // IDs are local to the ephemeral projection, never drawn from or
        // written into a controller and never replacing a sibling's source.
        let raw = (0..=u128::MAX)
            .rev()
            .find(|id| {
                !current.contains_source(&SourceId::new(*id))
                    && !current.assets.contains_key(&AssetId::new(*id))
            })
            .ok_or(ProxyError::Invalid)?;
        let (asset_id, source_id) = (AssetId::new(raw), SourceId::new(raw));
        let mut copy = current.clone();
        let clip = copy.clips.get_mut(&clip_id).ok_or(ProxyError::Missing)?;
        clip.source_id = source_id;
        clip.playback = ClipPlayback {
            source_region: region,
            mapping: PlaybackMapping::Natural,
        };
        copy.assets.insert(
            asset_id,
            Asset {
                id: asset_id,
                digest: self.digest.clone(),
            },
        );
        copy.sources.insert(
            source_id,
            Source {
                id: source_id,
                asset_id,
                content_digest: self.digest.clone(),
                state: SourceState::Verified,
            },
        );
        copy.validate_references().map_err(media)?;
        Ok(copy)
    }
}

pub(crate) fn read_f32(
    project: &Project,
    source_id: SourceId,
    media_root: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<(u32, Vec<Vec<f32>>), ProxyError> {
    check(cancelled)?;
    let (mut reader, format, _, _) =
        open_verified(project, source_id, media_root).map_err(media)?;
    let channels = format.layout.channels() as usize;
    if !(1..=2).contains(&channels) {
        return Err(ProxyError::Invalid);
    }
    let mut samples = vec![Vec::new(); channels];
    let mut scratch = vec![vec![0.; BLOCK]; channels];
    loop {
        check(cancelled)?;
        let mut views: Vec<_> = scratch.iter_mut().map(Vec::as_mut_slice).collect();
        let out = reader.read_planar(&mut views, BLOCK).map_err(media)?;
        if samples[0].len() + out.frames > MAX_SAMPLES / channels {
            return Err(ProxyError::Budget);
        }
        for (plane, chunk) in samples.iter_mut().zip(&scratch) {
            let data = &chunk[..out.frames];
            if data.iter().any(|v| !v.is_finite()) {
                return Err(ProxyError::Invalid);
            }
            plane
                .try_reserve(out.frames)
                .map_err(|_| ProxyError::Budget)?;
            plane.extend_from_slice(data);
        }
        if out.eof {
            break;
        }
        if out.frames == 0 {
            return Err(ProxyError::Invalid);
        }
    }
    if samples[0].is_empty() {
        return Err(ProxyError::Invalid);
    }
    Ok((format.sample_rate.get(), samples))
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn write_proxy(
    file: File,
    rate: u32,
    layout: ChannelLayout,
    planes: &[Vec<f32>],
    cancelled: &dyn Fn() -> bool,
) -> Result<File, ProxyError> {
    let stream = WavOutputSpec {
        sample_rate: SampleRate::new(rate).map_err(media)?,
        layout,
        sample_format: SampleFormat::F32,
    }
    .stream_info();
    let mut mux = open_muxer(file, std::slice::from_ref(&stream)).map_err(media)?;
    let len = planes[0].len();
    for (index, start) in (0..len).step_by(BLOCK).enumerate() {
        check(cancelled)?;
        let end = len.min(start + BLOCK);
        let mut data = Vec::with_capacity((end - start) * planes.len() * 4);
        for frame in start..end {
            for plane in planes {
                data.extend_from_slice(&plane[frame].to_le_bytes());
            }
        }
        mux.write_packet(Packet {
            stream: stream.stream.id,
            index: index as u64,
            pts: None,
            dts: None,
            duration: Some((end - start) as u64),
            trim_start: 0,
            trim_end: 0,
            flags: PacketFlags::KEYFRAME,
            data,
        })
        .map_err(media)?;
    }
    if mux.finalize().map_err(media)?.total_frames != len as u64 {
        return Err(ProxyError::Invalid);
    }
    let file = mux.into_sink();
    file.sync_all().map_err(io)?;
    Ok(file)
}

fn verify_pcm(
    file: File,
    rate: u32,
    expected_mask: Option<SpeakerMask>,
    planes: &[Vec<f32>],
    cancelled: &dyn Fn() -> bool,
) -> Result<(), ProxyError> {
    let mut reader = playback_reader(file, SourceId::new(0), None).map_err(media)?;
    let format = reader.metadata().canonical;
    if format.sample_rate.get() != rate
        || format.layout.channels() as usize != planes.len()
        || expected_mask.is_some_and(|mask| format.layout.speaker_mask() != mask)
    {
        return Err(ProxyError::Invalid);
    }
    let mut scratch = vec![vec![0.; BLOCK]; planes.len()];
    let mut offset = 0;
    loop {
        check(cancelled)?;
        let mut views: Vec<_> = scratch.iter_mut().map(Vec::as_mut_slice).collect();
        let out = reader.read_planar(&mut views, BLOCK).map_err(media)?;
        let end = offset + out.frames;
        for (plane, chunk) in planes.iter().zip(&scratch) {
            if end > plane.len()
                || !plane[offset..end]
                    .iter()
                    .zip(chunk)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
            {
                return Err(ProxyError::Invalid);
            }
        }
        offset = end;
        if out.eof {
            break;
        }
        if out.frames == 0 {
            return Err(ProxyError::Invalid);
        }
    }
    if offset != planes[0].len() {
        return Err(ProxyError::Invalid);
    }
    Ok(())
}

pub(crate) fn publish_f32(
    media_root: &Path,
    rate: u32,
    planes: &[Vec<f32>],
    cancelled: &dyn Fn() -> bool,
) -> Result<ProxyBlob, ProxyError> {
    publish_f32_mode(media_root, rate, planes, None, cancelled)
}

/// Native derivation retains the actually observed speaker mapping. Use
/// the RF extensible WAV declaration (even for one/two channels) so an
/// unmasked Mono WAV cannot be decoded as a different physical speaker.
pub(crate) fn publish_f32_with_speaker_mask(
    media_root: &Path,
    rate: u32,
    planes: &[Vec<f32>],
    speaker_mask: SpeakerMask,
    cancelled: &dyn Fn() -> bool,
) -> Result<ProxyBlob, ProxyError> {
    publish_f32_mode(media_root, rate, planes, Some(speaker_mask), cancelled)
}

fn publish_f32_mode(
    media_root: &Path,
    rate: u32,
    planes: &[Vec<f32>],
    speaker_mask: Option<SpeakerMask>,
    cancelled: &dyn Fn() -> bool,
) -> Result<ProxyBlob, ProxyError> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    check(cancelled)?;
    if !(1..=2).contains(&planes.len())
        || planes[0].is_empty()
        || planes
            .iter()
            .any(|p| p.len() != planes[0].len() || p.iter().any(|v| !v.is_finite()))
    {
        return Err(ProxyError::Invalid);
    }
    if planes[0].len() > MAX_SAMPLES / planes.len() {
        return Err(ProxyError::Budget);
    }
    let layout = if let Some(mask) = speaker_mask {
        let layout = ChannelLayout::custom(mask).map_err(media)?;
        if usize::try_from(layout.channels()).ok() != Some(planes.len()) {
            return Err(ProxyError::Invalid);
        }
        layout
    } else if planes.len() == 1 {
        ChannelLayout::Mono
    } else {
        ChannelLayout::Stereo
    };
    let root = media_root.join("blobs/sha256");
    fs::create_dir_all(&root).map_err(io)?;
    let path = root.join(format!(
        ".proxy-{}-{}.part",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(io)?;
    let staged = Temp(path);
    let mut file = write_proxy(file, rate, layout, planes, cancelled)?;
    let len = file.metadata().map_err(io)?.len();
    let hex = sha256_stream(&mut file).map_err(io)?;
    verify_pcm(file, rate, speaker_mask, planes, cancelled)?;
    let digest = format!("sha256:{hex}");
    let dest = root.join(hex);
    let reused = dest.try_exists().map_err(io)?;
    if !reused {
        check(cancelled)?;
        let expected = ContentDigest::parse(&digest).map_err(media)?;
        let cx = ProviderContext::new(PrincipalId::new("derived-audio").map_err(media)?);
        StagedBlobPublisher
            .publish(
                &staged.0,
                &expected,
                len,
                &dest,
                PublishDurability::FileSync,
                &cx,
            )
            .map_err(|e| io(format!("{e:?}")))?;
    }
    open_blob_verified(media_root, &digest).map_err(media)?;
    check(cancelled)?;
    Ok(ProxyBlob {
        digest,
        frames: planes[0].len() as u64,
        rate,
        channels: u16::try_from(planes.len()).map_err(|_| ProxyError::Invalid)?,
        reused,
    })
}

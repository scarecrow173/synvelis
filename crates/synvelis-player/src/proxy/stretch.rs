//! Explicit linked-channel offline stretch. Keep authored mappings and
//! the verified original intact; adopt a derived copy only when current.
use super::{
    MAX_SAMPLES, ProxyBlob, ProxyError, check, io, media, open_blob_verified, publish_f32,
    read_f32, sha256_stream,
};
use crate::resolver::canonical_format;
use ruviform_dsp::stretch::{StretchLimits, WsolaPlan, WsolaSpec};
use std::path::Path;
use synvelis_project::{
    ClipId, PlaybackMapping, Project, ProjectController, ProjectId, ProjectRevision, SourceFrame,
    SourceId, SourceRange, StretchRatio, TickTimeMapping,
};

const METHOD: &str = "rf-wsola-linked-v1/half=256/search=32/truncate-last-hop";

/// Exact reusable transform identity. Revision and `ClipId` constrain
/// adoption, not content-addressed cache reuse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DerivedStretchKey {
    /// Verified original SHA-256, including for legacy CRC imports.
    pub original: String,
    /// Source permission window. The algorithm consumes its leading
    /// `source_frames`, never padding from outside the window.
    pub region: SourceRange,
    /// Consumed input frames, using the project ratio's exact floor.
    pub source_frames: u64,
    /// Required output length before clamping a negative timeline anchor.
    pub media_frames: u64,
    /// Source frames consumed per timeline frame.
    pub ratio: StretchRatio,
    /// Native and output rate (no implicit conversion).
    pub rate: u32,
    /// Layout: mono or linked stereo.
    pub channels: u16,
    /// Includes version and all window and endpoint decisions.
    pub algorithm_id: &'static str,
}

/// A request pinned to one validated project revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StretchIntent {
    /// Project owning the clip.
    pub project: ProjectId,
    /// Exact revision to compare before adoption.
    pub revision: ProjectRevision,
    /// Authored audio clip.
    pub clip: ClipId,
    /// Original immutable media identity.
    pub source: SourceId,
    /// Transform and verified original.
    pub key: DerivedStretchKey,
}

impl StretchIntent {
    /// Capture the persisted ratio and reference geometry without editing.
    ///
    /// # Errors
    /// Missing input, non-stretch mapping, malformed duration, unsupported
    /// layout or speed, or unverified original.
    pub fn capture(
        current: &ProjectController,
        clip_id: ClipId,
        media_root: &Path,
    ) -> Result<Self, ProxyError> {
        let project = current.live();
        let clip = project.clips.get(&clip_id).ok_or(ProxyError::Missing)?;
        let PlaybackMapping::SimpleStretch(ratio) = clip.playback.mapping else {
            return Err(ProxyError::Invalid);
        };
        let source = project
            .sources
            .get(&clip.source_id)
            .ok_or(ProxyError::Missing)?;
        let format = canonical_format(project, clip.source_id, media_root).map_err(media)?;
        let rate = format.sample_rate.get();
        let channels = u16::try_from(format.layout.channels()).map_err(|_| ProxyError::Invalid)?;
        if !(1..=2).contains(&channels) {
            return Err(ProxyError::Invalid);
        }
        let map = TickTimeMapping::new(&project.tempo_map).map_err(media)?;
        let resolved = clip
            .placement
            .resolve(&clip.playback, Some(&map), rate)
            .map_err(media)?;
        let span = resolved.media_span;
        let media_frames = span
            .end()
            .value()
            .checked_sub(span.start().value())
            .and_then(|n| u64::try_from(n).ok())
            .ok_or(ProxyError::Invalid)?;
        let mut file = open_blob_verified(media_root, &source.content_digest)
            .map_err(media)?
            .file;
        let original = format!("sha256:{}", sha256_stream(&mut file).map_err(io)?);
        let key = DerivedStretchKey {
            original,
            region: clip.playback.source_region,
            source_frames: resolved.source_len,
            media_frames,
            ratio,
            rate,
            channels,
            algorithm_id: METHOD,
        };
        key.plan()?;
        Ok(Self {
            project: project.project_id,
            revision: current.live_revision(),
            clip: clip_id,
            source: clip.source_id,
            key,
        })
    }

    fn validate(&self, current: &ProjectController, media_root: &Path) -> Result<(), ProxyError> {
        if self.revision != current.live_revision()
            || self.project != current.live().project_id
            || *self != Self::capture(current, self.clip, media_root)?
        {
            return Err(ProxyError::Invalid);
        }
        Ok(())
    }
}

impl DerivedStretchKey {
    fn plan(&self) -> Result<WsolaPlan, ProxyError> {
        let channels = usize::from(self.channels);
        let input_frames = usize::try_from(self.source_frames).map_err(|_| ProxyError::Budget)?;
        // RF already takes input / output, just like StretchRatio. An
        // independent reciprocal (or additional rounding) is incorrect.
        let plan = WsolaPlan::prepare(
            WsolaSpec {
                channels,
                input_frames,
                speed_num: u64::from(self.ratio.numerator()),
                speed_den: u64::from(self.ratio.denominator()),
                half_window: 256,
                radius: 32,
            },
            StretchLimits {
                input_frames: MAX_SAMPLES / channels,
                output_frames: MAX_SAMPLES / channels,
                scratch_bytes: 64 * 1024,
                sample_comparisons: 512_000_000,
            },
        )
        .map_err(|error| match error {
            ruviform_dsp::stretch::StretchError::Budget => ProxyError::Budget,
            _ => ProxyError::Invalid,
        })?;
        if plan.output_frames() as u64 != self.media_frames {
            return Err(ProxyError::Invalid);
        }
        Ok(plan)
    }
}

/// A prepared effect remains a cache entry until the caller requests
/// a revision-checked projection for playback or export.
#[derive(Clone, Debug)]
pub struct StretchReceipt {
    intent: StretchIntent,
    blob: ProxyBlob,
}
impl StretchReceipt {
    /// Canonical transform and media identity.
    #[must_use]
    pub fn key(&self) -> &DerivedStretchKey {
        &self.intent.key
    }

    /// Reopened immutable audio, never the source registration.
    #[must_use]
    pub fn blob(&self) -> &ProxyBlob {
        &self.blob
    }

    /// Produce an isolated projection for the normal prepare/publish
    /// boundary. The caller's controller and Undo stack are not mutated.
    ///
    /// # Errors
    /// Stale intent, missing/mutated source or damaged derived blob.
    pub fn adopt(
        &self,
        current: &ProjectController,
        media_root: &Path,
    ) -> Result<Project, ProxyError> {
        self.intent.validate(current, media_root)?;
        let end = i64::try_from(self.blob.frames).map_err(|_| ProxyError::Invalid)?;
        let region = SourceRange::try_new(
            SourceFrame::new(0).map_err(media)?,
            SourceFrame::new(end).map_err(media)?,
        )
        .map_err(media)?;
        self.blob
            .bind(current.live(), self.intent.clip, region, media_root)
    }
}

/// Render a verified F32 proxy off the callback thread. Chunk size controls
/// staging only; channel linking and WSOLA hop positions never reset.
///
/// # Errors
/// Invalid or stale request, out-of-source region, unsupported geometry,
/// resource limits, cancellation, failed decode or failed PCM readback.
pub fn render_stretch(
    current: &ProjectController,
    intent: &StretchIntent,
    media_root: &Path,
    block_frames: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<StretchReceipt, ProxyError> {
    check(cancelled)?;
    if block_frames == 0 {
        return Err(ProxyError::Invalid);
    }
    intent.validate(current, media_root)?;
    let key = &intent.key;
    let mut plan = key.plan()?;
    let (rate, input) = read_f32(current.live(), intent.source, media_root, cancelled)?;
    if rate != key.rate || input.len() != usize::from(key.channels) {
        return Err(ProxyError::Invalid);
    }
    let start = usize::try_from(key.region.start().value()).map_err(|_| ProxyError::Invalid)?;
    let frames = usize::try_from(key.source_frames).map_err(|_| ProxyError::Budget)?;
    let end = start.checked_add(frames).ok_or(ProxyError::Budget)?;
    let outer = usize::try_from(key.region.end().value()).map_err(|_| ProxyError::Invalid)?;
    if end > outer || input.iter().any(|plane| outer > plane.len()) {
        return Err(ProxyError::Invalid);
    }
    let channels = input.len();
    let mut src = Vec::with_capacity(frames * channels);
    for plane in input {
        for chunk in plane[start..end].chunks(block_frames) {
            check(cancelled)?;
            src.extend_from_slice(chunk);
        }
    }
    let length = plan.output_frames();
    let mut dst = vec![0.0; length * channels];
    check(cancelled)?;
    plan.render_into(&src, &mut dst)
        .map_err(|error| ProxyError::Media(format!("{error:?}")))?;
    drop(src);
    check(cancelled)?;
    let planes: Vec<_> = dst.chunks_exact(length).map(<[f32]>::to_vec).collect();
    drop(dst);
    let blob = publish_f32(media_root, rate, &planes, cancelled)?;
    check(cancelled)?;
    if blob.frames != key.media_frames || blob.rate != rate || blob.channels != key.channels {
        return Err(ProxyError::Invalid);
    }
    Ok(StretchReceipt {
        intent: intent.clone(),
        blob,
    })
}

//! Verified source → explicit fixed-ratio conversion → private playback
//! projection. Source frame positions are never timeline positions.
use super::{
    MAX_SAMPLES, ProxyBlob, ProxyError, check, io, media, open_blob_verified, publish_f32,
    read_f32, sha256_stream, validate_write_lease,
};
use crate::resolver::canonical_format;
use ruviform_numeric::resample::{ResampleParams, ResamplePlan};
use std::path::Path;
use std::sync::Arc;
use synvelis_library::BlobWriteLease;
use synvelis_project::{
    ClipId, PlaybackMapping, Project, ProjectController, ProjectId, ProjectRevision, SourceFrame,
    SourceId, SourceRange, TickTimeMapping,
};

/// Caller-approved, content-pinned conversion inputs. No implicit SRC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateConversionIntent {
    /// Owner of the immutable source snapshot.
    pub project: ProjectId,
    /// Original, never overwritten by adoption.
    pub source: SourceId,
    /// SHA-256 measured over verified input bytes (also for legacy CRC sources).
    pub source_version: String,
    /// Expected original rate.
    pub native_hz: u32,
    /// Requested engine rate.
    pub target_hz: u32,
    /// Canonical channels in wire order; v1 supports mono/stereo only.
    pub channels: u16,
    /// Exact versioned RF design, including ratio and filter parameters.
    pub algorithm_id: String,
    /// Authority for adoption, not part of the content key.
    pub revision: ProjectRevision,
}

impl RateConversionIntent {
    /// Capture an explicit conversion on the non-RT caller.
    ///
    /// # Errors
    /// Missing/unverified source, invalid rate or unsupported geometry.
    pub fn capture(
        current: &ProjectController,
        source: SourceId,
        media_root: &Path,
        target_hz: u32,
    ) -> Result<Self, ProxyError> {
        let project = current.live();
        let original = project.sources.get(&source).ok_or(ProxyError::Missing)?;
        let format = canonical_format(project, source, media_root).map_err(media)?;
        let native_hz = format.sample_rate.get();
        let channels = u16::try_from(format.layout.channels()).map_err(|_| ProxyError::Invalid)?;
        if !(1..=2).contains(&channels) {
            return Err(ProxyError::Invalid);
        }
        let params = ResampleParams::new(native_hz, target_hz).map_err(media)?;
        let mut file = open_blob_verified(media_root, &original.content_digest)
            .map_err(media)?
            .file;
        let source_version = format!("sha256:{}", sha256_stream(&mut file).map_err(io)?);
        Ok(Self {
            project: project.project_id,
            source,
            source_version,
            native_hz,
            target_hz,
            channels,
            algorithm_id: params.stable_id(),
            revision: current.live_revision(),
        })
    }

    fn validate(&self, current: &ProjectController, media_root: &Path) -> Result<(), ProxyError> {
        if self.revision != current.live_revision()
            || self.project != current.live().project_id
            || *self != Self::capture(current, self.source, media_root, self.target_hz)?
        {
            return Err(ProxyError::Invalid);
        }
        Ok(())
    }

    fn map(&self, frame: SourceFrame) -> Result<SourceFrame, ProxyError> {
        let n = u128::try_from(frame.value()).map_err(|_| ProxyError::Invalid)?
            * u128::from(self.target_hz);
        let mapped =
            i64::try_from(n / u128::from(self.native_hz)).map_err(|_| ProxyError::Invalid)?;
        SourceFrame::new(mapped).map_err(media)
    }
}

/// Completed cache entry. Adoption is a separate, checked operation.
#[derive(Clone, Debug)]
pub struct RateConversionReceipt {
    intent: RateConversionIntent,
    blob: ProxyBlob,
    write_lease: Arc<BlobWriteLease>,
    /// Whole source consumed, before mapping a clip's endpoints.
    pub input_frames: u64,
    /// Fractional end in units of `1/native_hz` output frames.
    pub remainder: u64,
    /// RF look-ahead in source frames. First output is already aligned.
    pub lookahead_frames: usize,
    /// Output frames emitted by the single end-of-input flush.
    pub flush_frames: usize,
    /// Extra RF ceil frame trimmed to the requested half-open end.
    pub trimmed_frames: usize,
}

impl RateConversionReceipt {
    /// Requested rate, layout, version and original revision.
    #[must_use]
    pub const fn intent(&self) -> &RateConversionIntent {
        &self.intent
    }
    /// Reopened PCM facts and content address of the derived asset.
    #[must_use]
    pub const fn blob(&self) -> &ProxyBlob {
        &self.blob
    }

    /// Build a private project for normal lowering and offline playback.
    /// Live state, undo, original source and sibling clips are unchanged.
    ///
    /// # Errors
    /// A stale job, missing/corrupt bytes, wrong clip, unsupported mapping
    /// or a source window too short for the requested playback duration.
    pub fn adopt(
        &self,
        current: &ProjectController,
        clip_id: ClipId,
        media_root: &Path,
    ) -> Result<Project, ProxyError> {
        validate_write_lease(media_root, &self.write_lease)?;
        self.intent.validate(current, media_root)?;
        let clip = current
            .live()
            .clips
            .get(&clip_id)
            .ok_or(ProxyError::Missing)?;
        let region = clip.playback.source_region;
        if clip.source_id != self.intent.source
            || clip.playback.mapping != PlaybackMapping::Natural
            || u64::try_from(region.end().value()).map_err(|_| ProxyError::Invalid)?
                > self.input_frames
        {
            return Err(ProxyError::Invalid);
        }
        let mapped = SourceRange::try_new(
            self.intent.map(region.start())?,
            self.intent.map(region.end())?,
        )
        .map_err(media)?;
        let project = self
            .blob
            .bind(current.live(), clip_id, mapped, media_root)?;
        let adopted = &project.clips[&clip_id];
        let map = TickTimeMapping::new(&project.tempo_map).map_err(media)?;
        adopted
            .placement
            .resolve(&adopted.playback, Some(&map), self.intent.target_hz)
            .map_err(media)?;
        Ok(project)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "RF computes in f64, the verified playback proxy is explicitly F32; non-finite conversions are rejected"
)]
fn plane(
    plan: &ResamplePlan,
    input: &[f32],
    block: usize,
    target: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<f32>, usize), ProxyError> {
    let mut stream = plan.streaming(block).map_err(media)?;
    let mut out = Vec::new();
    out.try_reserve_exact(target + 1)
        .map_err(|_| ProxyError::Budget)?;
    let mut chunk = Vec::with_capacity(block);
    let mut scratch = Vec::new();
    for samples in input.chunks(block) {
        check(cancelled)?;
        chunk.clear();
        chunk.extend(samples.iter().copied().map(f64::from));
        let cap = stream.push_capacity(chunk.len());
        scratch.resize(cap, 0.);
        let n = stream.push(&chunk, &mut scratch).map_err(media)?;
        out.extend(scratch[..n].iter().map(|v| *v as f32));
    }
    let count = stream.pending_output_len().map_err(media)?;
    scratch.resize(count, 0.);
    let flushed = stream.finish(&mut scratch).map_err(media)?;
    out.extend(scratch[..flushed].iter().map(|v| *v as f32));
    if stream.input_len() != input.len()
        || out.len() != plan.output_len(input.len()).map_err(media)?
        || out.len() < target
        || out.iter().any(|v| !v.is_finite())
    {
        return Err(ProxyError::Invalid);
    }
    out.truncate(target);
    Ok((out, flushed))
}

/// Convert the complete source once, with bounded work chunks and an explicit
/// 128 MiB decoded PCM budget per side. Returns None for a verified native-rate
/// source. No Project or Undo mutation, including on error/cancellation.
///
/// # Errors
/// Stale intent, unknown algorithm, invalid block/geometry, cancellation,
/// resource limit, decode, write or independent PCM readback failure.
pub fn convert_rate(
    current: &ProjectController,
    intent: &RateConversionIntent,
    media_root: &Path,
    write_lease: BlobWriteLease,
    block_frames: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<RateConversionReceipt>, ProxyError> {
    check(cancelled)?;
    validate_write_lease(media_root, &write_lease)?;
    intent.validate(current, media_root)?;
    if block_frames == 0 {
        return Err(ProxyError::Invalid);
    }
    let (rate, input) = read_f32(current.live(), intent.source, media_root, cancelled)?;
    if rate != intent.native_hz || input.len() != usize::from(intent.channels) {
        return Err(ProxyError::Invalid);
    }
    if rate == intent.target_hz {
        return Ok(None);
    }
    let params = ResampleParams::new(rate, intent.target_hz).map_err(media)?;
    // Guard the phase table *before* constructing it for extreme rational rates.
    if u128::from(params.up()) * params.taps() as u128 > 4_194_304 {
        return Err(ProxyError::Budget);
    }
    let frames = input[0].len();
    let n = frames as u128 * u128::from(intent.target_hz);
    let target = usize::try_from(n / u128::from(rate)).map_err(|_| ProxyError::Budget)?;
    let remainder = u64::try_from(n % u128::from(rate)).map_err(|_| ProxyError::Invalid)?;
    if target == 0 {
        return Err(ProxyError::Invalid);
    }
    if target > MAX_SAMPLES / input.len() {
        return Err(ProxyError::Budget);
    }
    let plan = ResamplePlan::from_params(params);
    let block = block_frames.min(frames).min(65536);
    let mut output = Vec::new();
    let mut flush_frames = 0;
    for samples in &input {
        let (converted, n) = plane(&plan, samples, block, target, cancelled)?;
        flush_frames = n;
        output.push(converted);
    }
    drop(input);
    let trimmed_frames = plan.output_len(frames).map_err(media)? - target;
    let blob = publish_f32(media_root, intent.target_hz, &output, cancelled)?;
    Ok(Some(RateConversionReceipt {
        intent: intent.clone(),
        blob,
        write_lease: Arc::new(write_lease),
        input_frames: frames as u64,
        remainder,
        lookahead_frames: plan.radius(),
        flush_frames,
        trimmed_frames,
    }))
}

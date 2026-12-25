//! Control-side reference picture only. The audio path never calls a
//! decoder, waits on display I/O or receives a reference audio packet.
use ruviform_io_avi::AviDemuxer;
use ruviform_media_core::{MediaDuration, MediaTime, StreamId, StreamKind, TimeBase};
use ruviform_media_io::{Demuxer, Error, ErrorKind};
use ruviform_video::{
    ExactSyncThresholds, FramePipeline, FrameScheduler, RoutedVideoSession, SyncDecision,
    VideoStep,
};
use ruviform_video_core::VideoFrame;
use std::{collections::VecDeque, io::Cursor};
use synvelis_project::{
    ProjectController, ProjectId, ProjectRevision,
    controller::ProjectBaselineIdentity,
    picture::{PictureEditV1, PictureTarget},
    snapshot::ContentDigest,
};

/// Decode diagnostics cannot be confused with an empty edit interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureError {
    /// No selected stream or image.
    NoVideo,
    /// Unsupported stream encoding.
    UnsupportedCodec,
    /// Selected image did not have a usable PTS.
    MissingPts,
    /// Bad media, pin mismatch, or invalid output.
    Corrupt,
    /// Previous seek or project edition.
    Stale,
    /// Arithmetic failure or invalid selection.
    Clock,
    /// Caller cancelled or exhausted their per-request packet budget.
    Interrupted,
}

fn epoch() -> Result<u64, PictureError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .map_err(|_| PictureError::Clock)
}
fn decode_error(e: &Error) -> PictureError {
    if e.kind() == ErrorKind::Unsupported {
        PictureError::UnsupportedCodec
    } else {
        PictureError::Corrupt
    }
}
fn pts(t: PictureTarget, value: i64) -> Result<MediaTime, PictureError> {
    let base = TimeBase::new(t.clock.num, t.clock.den).map_err(|_| PictureError::Clock)?;
    Ok(MediaTime::new(value, base))
}

/// Why the opt-in indexed worker could not be prepared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexedAviPrepareError {
    /// The caller's byte budget or the worker's hard bound was exceeded.
    InputTooLarge,
    /// No supported, fully validated classic AVI seek index.
    IndexUnavailable,
    /// The ordinary picture error underlying the refusal.
    Picture(PictureError),
}

impl From<PictureError> for IndexedAviPrepareError {
    fn from(error: PictureError) -> Self {
        Self::Picture(error)
    }
}

/// Hard input bound for the opt-in in-memory indexed AVI worker.
pub const MAX_INDEXED_AVI_BYTES: usize = 64 * 1024 * 1024;

/// Validate a bounded, stored classic CFR AVI reference without opening
/// a window or playing any audio. This is the exact selected stream's
/// declared metadata **and measured** complete decode sequence; header
/// counts and timestamps alone are not a source-end proof.
///
/// Only the existing normalized 1/rate CFR grid is qualified here.
/// Other containers, VFR, unsupported codecs and unknown/contradictory
/// declarations are deliberately not certified by this Backup helper.
///
/// # Errors
/// Missing or unsupported selected stream, changed bytes, contradictory
/// metadata or decoded PTS, cancellation or exhausted input/work bounds.
pub fn verify_saved_cfr_avi_reference(
    reference: &synvelis_project::picture::PictureRef,
    bytes: Vec<u8>,
    max_steps: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), PictureError> {
    if cancelled() || max_steps == 0 || bytes.len() > MAX_INDEXED_AVI_BYTES {
        return Err(PictureError::Interrupted);
    }
    if reference.vfr.is_some()
        || reference.source_time_base.num != 1
        || reference.source_end <= 0
    {
        return Err(PictureError::UnsupportedCodec);
    }
    if ContentDigest::sha256(&bytes) != reference.asset_digest {
        return Err(PictureError::Corrupt);
    }
    let base = TimeBase::new(
        reference.source_time_base.num,
        reference.source_time_base.den,
    )
    .map_err(|_| PictureError::Clock)?;
    let id = StreamId(reference.stream_id);
    let demux =
        ruviform_io_avi::open_demuxer(Cursor::new(bytes)).map_err(|e| decode_error(&e))?;
    let info = demux
        .streams()
        .iter()
        .find(|s| s.stream.id == id && s.stream.kind == StreamKind::Video)
        .ok_or(PictureError::NoVideo)?;
    if info.stream.time_base.get() != Some(&base)
        || info.stream.duration != Some(MediaDuration::new(reference.source_end, base))
        || info.facts.start.get() != Some(&0)
        || info.facts.declared_units.get().copied() != u64::try_from(reference.source_end).ok()
    {
        return Err(PictureError::Corrupt);
    }
    let mut video = open_avi_video(demux, id)?;
    let generation = video.generation();
    let mut decoded = 0_i64;
    for _ in 0..max_steps {
        if cancelled() {
            return Err(PictureError::Interrupted);
        }
        match video.step().map_err(|e| decode_error(&e))? {
            VideoStep::Frame {
                generation: frame_generation,
                frame,
                ..
            } => {
                if frame_generation != generation {
                    return Err(PictureError::Stale);
                }
                if decoded >= reference.source_end
                    || frame.pts() != MediaTime::new(decoded, base)
                {
                    return Err(PictureError::Corrupt);
                }
                decoded = decoded.checked_add(1).ok_or(PictureError::Clock)?;
            }
            VideoStep::End => {
                return if decoded == reference.source_end {
                    Ok(())
                } else {
                    Err(PictureError::MissingPts)
                };
            }
            _ => {}
        }
    }
    Err(PictureError::Interrupted)
}

/// Pinned dispatch key for a single frame. Created only by [`PictureFollower`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureRequest {
    project: ProjectId,
    revision: ProjectRevision,
    edition: ContentDigest,
    epoch: u64,
    target: PictureTarget,
}
impl PictureRequest {
    /// Exact item and source selection (never an untrusted locator).
    #[must_use]
    pub const fn target(self) -> PictureTarget {
        self.target
    }
    /// Finish a caller's real decoder request. An absent PTS is not zero.
    ///
    /// # Errors
    /// The resolved stream, content pin or presentation timestamp differs.
    pub fn complete(
        self,
        digest: ContentDigest,
        stream: u32,
        frame: Option<VideoFrame>,
    ) -> Result<PictureResult, PictureError> {
        if self.target.digest != digest || self.target.stream_id != stream {
            return Err(PictureError::Corrupt);
        }
        let frame = frame.ok_or(PictureError::MissingPts)?;
        if frame.pts() != pts(self.target, self.target.interval.start)? {
            return Err(PictureError::MissingPts);
        }
        Ok(PictureResult {
            request: self,
            frame,
        })
    }
    /// Prepare a reusable worker over the exact selected classic AVI bytes.
    ///
    /// Opt-in and non-RT: the RF classic index is verified once under RF's
    /// own metadata cap and this API's explicit byte cap before use. It
    /// does not verify authored VFR timestamps or replace the ordinary
    /// lazy path. No fallback is attempted when the index is unverified.
    /// Cancellation is checked around preparation, not inside RF's
    /// synchronous index-validation pass.
    ///
    /// # Errors
    /// Cancellation, byte budget exhaustion, pin mismatch, missing stream,
    /// unsupported index, corrupt file, or unavailable canonical decoder.
    pub fn prepare_indexed_avi(
        self,
        bytes: Vec<u8>,
        max_bytes: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<IndexedAviPicture, IndexedAviPrepareError> {
        if cancelled() {
            return Err(PictureError::Interrupted.into());
        }
        if bytes.len() > max_bytes.min(MAX_INDEXED_AVI_BYTES) {
            return Err(IndexedAviPrepareError::InputTooLarge);
        }
        let digest = ContentDigest::sha256(&bytes);
        if digest != self.target.digest {
            return Err(PictureError::Corrupt.into());
        }
        let id = StreamId(self.target.stream_id);
        let demux =
            ruviform_io_avi::open_video_indexed(Cursor::new(bytes), id).map_err(|error| {
                match error.kind() {
                    ErrorKind::Unsupported => IndexedAviPrepareError::IndexUnavailable,
                    ErrorKind::InvalidValue => PictureError::NoVideo.into(),
                    _ => decode_error(&error).into(),
                }
            })?;
        if cancelled() {
            return Err(PictureError::Interrupted.into());
        }
        let video = open_avi_video(demux, id)?;
        Ok(IndexedAviPicture { digest, id, video })
    }

    /// Decode from caller-approved, already acquired AVI bytes on a worker.
    /// Uses RF's selected-stream session. Other packets, including audio,
    /// are discarded here. No media scan, I/O or decoding is run on audio.
    ///
    /// # Errors
    /// Pin drift, unavailable video, malformed data, unsupported codec,
    /// missing timestamp, cancellation or per-call work budget exhausted.
    pub fn decode_avi(
        self,
        bytes: Vec<u8>,
        max_steps: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PictureResult, PictureError> {
        if cancelled() || max_steps == 0 {
            return Err(PictureError::Interrupted);
        }
        let digest = ContentDigest::sha256(&bytes);
        if digest != self.target.digest {
            return Err(PictureError::Corrupt);
        }
        let demux =
            ruviform_io_avi::open_demuxer(Cursor::new(bytes)).map_err(|e| decode_error(&e))?;
        let id = StreamId(self.target.stream_id);
        if !demux
            .streams()
            .iter()
            .any(|s| s.stream.id == id && s.stream.kind == StreamKind::Video)
        {
            return Err(PictureError::NoVideo);
        }
        let mut video = open_avi_video(demux, id)?;
        self.decode_current(&mut video, digest, id, max_steps, cancelled)
    }

    fn decode_current(
        self,
        video: &mut RoutedVideoSession<AviDemuxer>,
        digest: ContentDigest,
        id: StreamId,
        max_steps: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PictureResult, PictureError> {
        let required = pts(self.target, self.target.interval.start)?;
        let seek_generation = video.generation();
        for _ in 0..max_steps {
            if cancelled() {
                return Err(PictureError::Interrupted);
            }
            match video.step().map_err(|e| decode_error(&e))? {
                VideoStep::Frame { generation, .. } if generation != seek_generation => {
                    return Err(PictureError::Stale);
                }
                VideoStep::Frame { frame, .. } if frame.pts() >= required => {
                    return self.complete(digest, id.0, Some(frame));
                }
                VideoStep::End => return Err(PictureError::MissingPts),
                _ => {}
            }
        }
        Err(PictureError::Interrupted)
    }
}

fn open_avi_video(
    demux: AviDemuxer,
    id: StreamId,
) -> Result<RoutedVideoSession<AviDemuxer>, PictureError> {
    RoutedVideoSession::open(
        demux,
        id,
        FramePipeline::new(),
        FrameScheduler::new(ruviform_video::SyncThresholds::default()),
    )
    .map_err(|e| decode_error(&e))
}

/// Non-RT worker bound to one fully validated classic AVI index and input.
/// Created by [`PictureRequest::prepare_indexed_avi`]; never paints or
/// adopts a frame. The follower still checks the returned request epoch.
pub struct IndexedAviPicture {
    digest: ContentDigest,
    id: StreamId,
    video: RoutedVideoSession<AviDemuxer>,
}

impl IndexedAviPicture {
    /// Seek the verified index (including a repeated or backward request)
    /// and decode the exact target within the caller's polling budget.
    ///
    /// The index supplies the codec's derived DIB grid, not evidence of
    /// file-authored timestamps. It cannot substitute a nearest frame if
    /// the display target disagrees with that grid.
    ///
    /// # Errors
    /// Cancelled/over budget, different asset/stream, absent exact PTS,
    /// or an invalid seek/decode. A worker fault is not retried as lazy.
    pub fn decode(
        &mut self,
        request: PictureRequest,
        max_steps: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PictureResult, PictureError> {
        if cancelled() || max_steps == 0 {
            return Err(PictureError::Interrupted);
        }
        if request.target.digest != self.digest || request.target.stream_id != self.id.0 {
            return Err(PictureError::Corrupt);
        }
        let required = pts(request.target, request.target.interval.start)?;
        self.video
            .seek(required)
            .map_err(|error| match error.kind() {
                ErrorKind::InvalidValue => PictureError::MissingPts,
                ErrorKind::TimeOverflow => PictureError::Clock,
                _ => decode_error(&error),
            })?;
        request.decode_current(&mut self.video, self.digest, self.id, max_steps, cancelled)
    }
}

/// A verified worker response. Only adopted on the control side.
pub struct PictureResult {
    request: PictureRequest,
    frame: VideoFrame,
}

/// Read-side control model tied to the current controller baseline and
/// edition. Bind again on replacement or reload, and signal every
/// discontinuity (including same-position seeks).
pub struct PictureFollower {
    baseline: ProjectBaselineIdentity,
    project: ProjectId,
    revision: ProjectRevision,
    edition: ContentDigest,
    edit: PictureEditV1,
    epoch: u64,
    frames: VecDeque<PictureResult>,
}
impl PictureFollower {
    /// Bind the current reference lane, without touching a player or audio graph.
    ///
    /// # Errors
    /// No reference lane or invalid edition.
    pub fn bind(c: &ProjectController) -> Result<Self, PictureError> {
        let edit = c.live().picture.clone().ok_or(PictureError::NoVideo)?;
        Ok(Self {
            baseline: c.baseline_identity(),
            project: c.live().project_id,
            revision: c.live_revision(),
            edition: edit.identity().map_err(|_| PictureError::Corrupt)?,
            edit,
            epoch: epoch()?,
            frames: VecDeque::with_capacity(3),
        })
    }
    /// Reject all pending requests and drop the previous view on every seek.
    ///
    /// # Errors
    /// On epoch exhaustion, re-bind the player instead of reusing the epoch.
    pub fn seek(&mut self) -> Result<(), PictureError> {
        self.epoch = epoch()?;
        self.frames.clear();
        Ok(())
    }
    fn check(&self, c: &ProjectController) -> Result<(), PictureError> {
        if !self.baseline.matches(c)
            || c.live().project_id != self.project
            || c.live_revision() != self.revision
            || c.live().picture.as_ref() != Some(&self.edit)
        {
            return Err(PictureError::Stale);
        }
        Ok(())
    }
    /// Resolve a current/neighboring sample in the current epoch.
    ///
    /// # Errors
    /// Stale owner or unrepresentable clock.
    pub fn request(
        &self,
        c: &ProjectController,
        master_sample: i64,
        rate: u32,
    ) -> Result<Option<PictureRequest>, PictureError> {
        self.check(c)?;
        let target = self
            .edit
            .target(master_sample, rate)
            .map_err(|_| PictureError::Clock)?;
        Ok(target.map(|target| PictureRequest {
            project: self.project,
            edition: self.edition,
            revision: self.revision,
            epoch: self.epoch,
            target,
        }))
    }
    /// Hold at most three distinct presentations, rejecting old completions.
    ///
    /// # Errors
    /// Replaced project/edition or previous seek.
    pub fn receive(
        &mut self,
        c: &ProjectController,
        r: PictureResult,
    ) -> Result<(), PictureError> {
        self.check(c)?;
        let key = r.request;
        if key.project != self.project
            || key.revision != self.revision
            || key.edition != self.edition
            || key.epoch != self.epoch
        {
            return Err(PictureError::Stale);
        }
        self.frames.retain(|old| {
            old.request.target.item != key.target.item
                || old.request.target.interval != key.target.interval
        });
        if self.frames.len() == 3 {
            self.frames.pop_front();
        }
        self.frames.push_back(r);
        Ok(())
    }
    /// Retained frame count, including the currently presented frame.
    #[must_use]
    pub fn buffered(&self) -> usize {
        self.frames.len()
    }
    /// Return only a current, due frame. None means clear (including
    /// a timeline gap or an overdue frame not yet available).
    ///
    /// # Errors
    /// Replaced owner or invalid clock. Never retain the old image on error.
    pub fn present(
        &self,
        c: &ProjectController,
        sample: i64,
        rate: u32,
    ) -> Result<Option<&VideoFrame>, PictureError> {
        let Some(now) = self.request(c, sample, rate)? else {
            return Ok(None);
        };
        let t = now.target;
        let at = pts(t, t.source_tick)?;
        let zero = MediaDuration::new(0, at.base());
        let bound = MediaDuration::new(t.interval.end - t.interval.start - 1, at.base());
        let limits = ExactSyncThresholds::new(zero, bound).map_err(|_| PictureError::Clock)?;
        let scheduler = FrameScheduler::new(ruviform_video::SyncThresholds::default());
        Ok(self
            .frames
            .iter()
            .find(|r| {
                r.request.target.item == t.item
                    && r.request.target.interval == t.interval
                    && scheduler.decide_exact(r.frame.pts(), at, limits)
                        == SyncDecision::Present
            })
            .map(|r| &r.frame))
    }
}

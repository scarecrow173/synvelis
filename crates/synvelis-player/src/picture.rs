//! Control-side reference picture only. The audio path never calls a
//! decoder, waits on display I/O or receives a reference audio packet.
use ruviform_media_core::{MediaDuration, MediaTime, StreamId, StreamKind, TimeBase};
use ruviform_media_io::{Demuxer, Error, ErrorKind};
use ruviform_video::{
    ExactSyncThresholds, FramePipeline, FrameScheduler, RoutedVideoSession, SyncDecision, VideoStep,
};
use ruviform_video_core::VideoFrame;
use std::{collections::VecDeque, io::Cursor};
use synvelis_project::{
    ProjectController, ProjectId, ProjectRevision,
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
        let mut video = RoutedVideoSession::open(
            demux,
            id,
            FramePipeline::new(),
            FrameScheduler::new(ruviform_video::SyncThresholds::default()),
        )
        .map_err(|e| decode_error(&e))?;
        let required = pts(self.target, self.target.interval.start)?;
        for _ in 0..max_steps {
            if cancelled() {
                return Err(PictureError::Interrupted);
            }
            match video.step().map_err(|e| decode_error(&e))? {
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

/// A verified worker response. Only adopted on the control side.
pub struct PictureResult {
    request: PictureRequest,
    frame: VideoFrame,
}

/// Read-side control model. Owner must bind a fresh edition on project
/// change and signal every discontinuity (including same-position seeks).
pub struct PictureFollower {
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
        if c.live().project_id != self.project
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
    pub fn receive(&mut self, c: &ProjectController, r: PictureResult) -> Result<(), PictureError> {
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
                    && scheduler.decide_exact(r.frame.pts(), at, limits) == SyncDecision::Present
            })
            .map(|r| &r.frame))
    }
}

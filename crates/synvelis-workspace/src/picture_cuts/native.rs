//! Detached native analysis. The project writer never opens media or waits
//! for the decoder; only completed, still-current results may be displayed.
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use synvelis_player::matroska_picture::{
    MatroskaCfrError, MatroskaCfrStep, MatroskaPictureError, VerifiedMatroskaPicture,
};
use synvelis_project::{ProjectController, SourceId};

use super::{CutError, CutReview, CutThreshold};

/// Failure of a finite native scan. Refusal and interruption are not EOF.
#[derive(Debug)]
pub enum NativeCutError {
    /// Analysis was cancelled; no partial review is returned.
    Cancelled,
    /// Immutable input or track inventory could not be verified.
    Input(MatroskaPictureError),
    /// Selected native picture stream could not be decoded on the exact CFR grid.
    Decode(MatroskaCfrError),
    /// EOF did not cover the complete half-open trim.
    Incomplete,
    /// The app worker could not be started or disconnected without a result.
    WorkerUnavailable,
    /// Invalid project basis, obsolete result or unsupported measurement.
    Review(CutError),
}

/// Immutable review basis captured on the owner thread before media I/O.
/// Move this to a non-RT worker; it owns no controller or engine lock.
pub struct NativeCutRequest {
    review: CutReview,
    cancel: Arc<AtomicBool>,
}

/// One-way cancellation capability. A cancelled analysis cannot be revived.
#[derive(Clone)]
pub struct NativeCutCancellation(Arc<AtomicBool>);

impl NativeCutCancellation {
    /// Permanently interrupt this analysis and retire any completed review.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Completed worker result, not yet admitted against the current owner.
pub struct NativeCutResult {
    review: CutReview,
}

impl NativeCutRequest {
    /// Capture the current source, edition, baseline, revision and epoch.
    ///
    /// # Errors
    /// Same admission conditions as the existing single-CFR review.
    pub fn prepare(
        controller: &ProjectController,
        source: SourceId,
        epoch: u64,
        rate: u32,
        threshold: CutThreshold,
    ) -> Result<Self, CutError> {
        let mut review = CutReview::begin(controller, source, epoch, rate, threshold)?;
        let cancel = Arc::new(AtomicBool::new(false));
        review.cancelled = Some(Arc::clone(&cancel));
        Ok(Self { review, cancel })
    }

    /// Cancellation handle retained by the owner for seek, replacement or
    /// explicit interruption. Cancellation also retires a completed review.
    #[must_use]
    pub fn cancellation(&self) -> NativeCutCancellation {
        NativeCutCancellation(Arc::clone(&self.cancel))
    }

    fn check_cancelled(&self) -> Result<(), NativeCutError> {
        if self.cancel.load(Ordering::Acquire) {
            Err(NativeCutError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn input_error(&self, error: MatroskaPictureError) -> NativeCutError {
        if self.cancel.load(Ordering::Acquire) {
            NativeCutError::Cancelled
        } else {
            NativeCutError::Input(error)
        }
    }

    fn decode_error(&self, error: MatroskaCfrError) -> NativeCutError {
        if self.cancel.load(Ordering::Acquire) {
            NativeCutError::Cancelled
        } else {
            NativeCutError::Decode(error)
        }
    }

    /// Read the approved blob once, resolve the actual video ordinal and scan
    /// the selected I420 stream to EOF, with exact trim coverage. Never invoke
    /// this on the audio thread; only the detached request crosses the worker.
    ///
    /// # Errors
    /// Cancellation, unverified input, native refusal, timing, incomplete
    /// coverage or unsupported measurement. No partial candidate is returned.
    pub fn run(mut self, media_root: &Path) -> Result<NativeCutResult, NativeCutError> {
        self.check_cancelled()?;
        let digest = self.review.clip.asset_digest;
        let epoch = self.review.epoch;
        let start = self.review.clip.source_in;
        let end = start
            .checked_add(self.review.clip.duration)
            .ok_or(NativeCutError::Review(CutError::Unknown))?;
        let picture = VerifiedMatroskaPicture::read(media_root, digest, &self.cancel)
            .map_err(|error| self.input_error(error))?;
        let pin = picture
            .resolve_video_ordinal(self.review.clip.stream_id, &self.cancel)
            .map_err(|error| self.input_error(error))?;
        let mut reader = picture
            .open_cfr(pin, self.review.frame_base, &self.cancel)
            .map_err(|error| self.decode_error(error))?;
        let mut next = start;
        loop {
            self.check_cancelled()?;
            match reader.step().map_err(|error| self.decode_error(error))? {
                MatroskaCfrStep::Progress => {}
                MatroskaCfrStep::Frame(frame) => {
                    let index = frame.frame_index;
                    if index < start || index >= end {
                        continue;
                    }
                    if index != next {
                        return Err(NativeCutError::Incomplete);
                    }
                    self.review
                        .push_exact(digest, epoch, Some((frame.source, index)))
                        .map_err(NativeCutError::Review)?;
                    next = next.checked_add(1).ok_or(NativeCutError::Incomplete)?;
                }
                MatroskaCfrStep::End => break,
            }
        }
        self.check_cancelled()?;
        if next != end {
            return Err(NativeCutError::Incomplete);
        }
        self.review.prev = None;
        Ok(NativeCutResult {
            review: self.review,
        })
    }
}

impl NativeCutResult {
    /// Admit the completed result only on the owner thread against the live
    /// project and current seek epoch. No cues are written here.
    ///
    /// # Errors
    /// The owner, edition, revision, seek epoch or cancellation state changed.
    pub fn finish(self, controller: &ProjectController, epoch: u64) -> Result<CutReview, CutError> {
        self.review.check_current(controller, epoch)?;
        Ok(self.review)
    }
}

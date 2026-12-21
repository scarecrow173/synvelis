//! Lossless CFR grid mapping of selected native pictures.

use std::sync::atomic::AtomicBool;

use ruviform_io_symphonia::{MatroskaI420, MatroskaI420Step};
use ruviform_media_core::{MediaDuration, MediaTime, TimeBase};
use ruviform_video_core::VideoFrame;

use super::{MatroskaPictureError, MatroskaTrackPin, VerifiedMatroskaPicture};

/// One native frame plus its independently validated Project CFR coordinate.
pub struct MatroskaCfrFrame {
    /// RF's original frame, including exact source PTS and metadata.
    pub source: VideoFrame,
    /// Frame index in the caller's declared CFR grid; never rounded.
    pub frame_index: i64,
}

/// Progress in one validated contiguous selected stream.
pub enum MatroskaCfrStep {
    /// Decoder progress did not produce a picture on the selected track.
    Progress,
    /// The next picture and its exact grid position.
    Frame(MatroskaCfrFrame),
    /// The finite selected-stream decoder reached EOF.
    End,
}

/// Failure of native read or explicit CFR admission.
#[derive(Debug)]
pub enum MatroskaCfrError {
    /// The native reader rejected the selected input.
    Native(MatroskaPictureError),
    /// Timing evidence is absent, off-grid, duplicated, reversed or discontinuous.
    Timing,
}

/// Non-RT reader with one accepted CFR position, no decoded image queue.
pub struct MatroskaCfrReader<'a> {
    native: MatroskaI420<'a>,
    grid: TimeBase,
    previous: Option<i64>,
    timing_failed: bool,
}

impl VerifiedMatroskaPicture {
    /// Require declared one-tick frame duration and validate actual source
    /// timestamps incrementally. The first admitted PTS need not be zero.
    ///
    /// This does not prove a Project ordinal or coverage of an edit's trim.
    ///
    /// # Errors
    /// Native refusal or missing/inexact declaration for the supplied grid.
    pub fn open_cfr<'a>(
        &'a self,
        pin: MatroskaTrackPin,
        grid: TimeBase,
        cancel: &'a AtomicBool,
    ) -> Result<MatroskaCfrReader<'a>, MatroskaCfrError> {
        let native = self.open(pin, cancel).map_err(MatroskaCfrError::Native)?;
        let nanos = TimeBase::new(1, 1_000_000_000).map_err(|_| MatroskaCfrError::Timing)?;
        let one_tick = native
            .track()
            .default_duration_ns
            .and_then(|ns| i64::try_from(ns).ok())
            .and_then(|ns| MediaDuration::new(ns, nanos).convert_exact(grid))
            .is_some_and(|duration| duration.value() == 1);
        if !one_tick {
            return Err(MatroskaCfrError::Timing);
        }
        Ok(MatroskaCfrReader {
            native,
            grid,
            previous: None,
            timing_failed: false,
        })
    }
}

impl MatroskaCfrReader<'_> {
    /// Preserve original PTS. Return a separate exact ordinal; never turn a
    /// fractional, duplicate or gapped position into a candidate pair.
    ///
    /// # Errors
    /// Native refusal, invalid timestamps or a prior timing refusal.
    pub fn step(&mut self) -> Result<MatroskaCfrStep, MatroskaCfrError> {
        if self.timing_failed {
            return Err(MatroskaCfrError::Timing);
        }
        match self
            .native
            .step()
            .map_err(|error| MatroskaCfrError::Native(MatroskaPictureError::Decode(error)))?
        {
            MatroskaI420Step::Progress => Ok(MatroskaCfrStep::Progress),
            MatroskaI420Step::End => Ok(MatroskaCfrStep::End),
            MatroskaI420Step::Frame(source) => {
                let exact = source.pts().convert_exact(self.grid).map(MediaTime::value);
                let Some(frame_index) = exact.filter(|&current| {
                    self.previous
                        .is_none_or(|previous| previous.checked_add(1) == Some(current))
                }) else {
                    self.timing_failed = true;
                    return Err(MatroskaCfrError::Timing);
                };
                self.previous = Some(frame_index);
                Ok(MatroskaCfrStep::Frame(MatroskaCfrFrame {
                    source,
                    frame_index,
                }))
            }
            _ => {
                self.timing_failed = true;
                Err(MatroskaCfrError::Timing)
            }
        }
    }
}

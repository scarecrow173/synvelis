//! Bounded non-RT ingress for verified uncompressed Matroska picture bytes.
//! A resolver must bind an actual container track; a project ordinal is not
//! evidence of a Matroska `TrackNumber` or `TrackUID`.

use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use ruviform_io_symphonia::{
    MatroskaI420, MatroskaI420Error, MatroskaI420Limits, matroska_i420_video_tracks,
    open_matroska_i420,
};
use synvelis_project::snapshot::ContentDigest;

use crate::blob::{BlobSnapshotError, read_blob_snapshot};

mod cfr;
pub use cfr::{MatroskaCfrError, MatroskaCfrFrame, MatroskaCfrReader, MatroskaCfrStep};

/// Explicit container identity, not the Project's stream ordinal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatroskaTrackPin {
    /// Matroska's one-based `TrackNumber`.
    pub number: u32,
    /// The persistent Matroska `TrackUID` expected on that exact track.
    pub uid: u64,
}

/// Failure before a selected native picture reader becomes available.
#[derive(Debug)]
pub enum MatroskaPictureError {
    /// Bounded detached read, digest verification or read-time cancellation failed.
    Blob(BlobSnapshotError),
    /// The reader rejected the selected input or was cancelled.
    Decode(MatroskaI420Error),
    /// The selected track did not prove the requested identity.
    TrackMismatch,
    /// The detached bytes could not be bound to the requested canonical digest.
    DigestMismatch,
}

/// Immutable bytes whose canonical SHA-256 was checked before decoding.
pub struct VerifiedMatroskaPicture {
    bytes: Vec<u8>,
}

impl VerifiedMatroskaPicture {
    /// Verify a snapshot from the authorized Project media root. The
    /// returned bytes do not change if the source path/object is edited.
    ///
    /// # Errors
    /// Missing/mutated source, cancellation, or the fixed byte cap.
    pub fn read(
        media_root: &Path,
        digest: ContentDigest,
        cancel: &AtomicBool,
    ) -> Result<Self, MatroskaPictureError> {
        let (bytes, actual) = read_blob_snapshot(
            media_root,
            &digest.to_string(),
            MatroskaI420Limits::default().max_input_bytes,
            &|| cancel.load(Ordering::Acquire),
        )
        .map_err(MatroskaPictureError::Blob)?;
        if actual != digest {
            return Err(MatroskaPictureError::DigestMismatch);
        }
        Ok(Self { bytes })
    }

    /// Resolve the zero-based Project video ordinal against this exact
    /// verified snapshot. Unsupported video codecs remain in the inventory;
    /// a selected unsupported track is refused by the actual decoder.
    ///
    /// # Errors
    /// Native inventory refusal, cancellation or missing ordinal.
    pub fn resolve_video_ordinal(
        &self,
        ordinal: u32,
        cancel: &AtomicBool,
    ) -> Result<MatroskaTrackPin, MatroskaPictureError> {
        let tracks = matroska_i420_video_tracks(&self.bytes, MatroskaI420Limits::default(), cancel)
            .map_err(MatroskaPictureError::Decode)?;
        let index = usize::try_from(ordinal).map_err(|_| MatroskaPictureError::TrackMismatch)?;
        let track = tracks
            .get(index)
            .ok_or(MatroskaPictureError::TrackMismatch)?;
        Ok(MatroskaTrackPin {
            number: track.track_number,
            uid: track.track_uid,
        })
    }

    /// Open exactly the declared container track, with RF's native
    /// I420, source PTS, progress, EOF and failure semantics unchanged.
    ///
    /// # Errors
    /// Unsupported/malformed media, missing track, mismatched UID,
    /// cancellation, or decoder budget exhaustion.
    pub fn open<'a>(
        &'a self,
        pin: MatroskaTrackPin,
        cancel: &'a AtomicBool,
    ) -> Result<MatroskaI420<'a>, MatroskaPictureError> {
        let reader = open_matroska_i420(
            &self.bytes,
            pin.number,
            MatroskaI420Limits::default(),
            cancel,
        )
        .map_err(MatroskaPictureError::Decode)?;
        if reader.track().track_number != pin.number || reader.track().track_uid != pin.uid {
            return Err(MatroskaPictureError::TrackMismatch);
        }
        Ok(reader)
    }
}

/// Verify one bounded stored native CFR I420 Matroska reference on the
/// existing exact selected-track decoder, without opening a UI or
/// certifying playback. The declared default duration must match the
/// authored grid and every actual selected PTS must be contiguous.
/// The actual complete selected stream, not a segment duration guess,
/// supplies the exclusive end. Non-zero first source PTS is preserved.
///
/// Cancellation is checked before/after bounded native calls and
/// between steps. Native limits remain in force; this does not make
/// the existing preview support Matroska, VFR or other codecs.
///
/// # Errors
/// Unknown/inexact metadata, unsupported or corrupt input, missing
/// selection, incomplete/contradictory extent, cancellation or budget.
pub fn verify_saved_cfr_matroska_reference(
    reference: &synvelis_project::picture::PictureRef,
    bytes: Vec<u8>,
    max_steps: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), MatroskaCfrError> {
    let cancel = AtomicBool::new(false);
    let native_error = |error| MatroskaCfrError::Native(MatroskaPictureError::Decode(error));
    let check = || {
        if cancelled() {
            cancel.store(true, Ordering::Release);
            Err(native_error(MatroskaI420Error::Cancelled))
        } else {
            Ok(())
        }
    };
    check()?;
    if max_steps == 0 || bytes.len() > MatroskaI420Limits::default().max_input_bytes {
        return Err(native_error(MatroskaI420Error::Limit("backup input/work")));
    }
    if reference.vfr.is_some()
        || reference.source_in < 0
        || reference.duration <= 0
        || reference
            .source_in
            .checked_add(reference.duration)
            .is_none_or(|end| end > reference.source_end)
    {
        return Err(MatroskaCfrError::Timing);
    }
    if ContentDigest::sha256(&bytes) != reference.asset_digest {
        return Err(MatroskaCfrError::Native(
            MatroskaPictureError::DigestMismatch,
        ));
    }

    let grid = ruviform_media_core::TimeBase::new(
        reference.source_time_base.num,
        reference.source_time_base.den,
    )
    .map_err(|_| MatroskaCfrError::Timing)?;
    // Bind only the already content-verified immutable input. Reuse
    // the existing native inventory and UID-correlated reader.
    let picture = VerifiedMatroskaPicture { bytes };
    let pin = picture
        .resolve_video_ordinal(reference.stream_id, &cancel)
        .map_err(MatroskaCfrError::Native)?;
    check()?;
    let mut reader = picture.open_cfr(pin, grid, &cancel)?;
    let mut first = None;
    let mut last = None;
    for _ in 0..max_steps {
        check()?;
        match reader.step()? {
            MatroskaCfrStep::Progress => {}
            MatroskaCfrStep::Frame(frame) => {
                let current = frame.frame_index;
                if current < 0 || current >= reference.source_end {
                    return Err(MatroskaCfrError::Timing);
                }
                first.get_or_insert(current);
                last = Some(current);
            }
            MatroskaCfrStep::End => {
                check()?;
                if first.is_some_and(|start| start <= reference.source_in)
                    && last.and_then(|end| end.checked_add(1)) == Some(reference.source_end)
                {
                    return Ok(());
                }
                return Err(MatroskaCfrError::Timing);
            }
        }
    }
    Err(native_error(MatroskaI420Error::Limit("backup steps")))
}

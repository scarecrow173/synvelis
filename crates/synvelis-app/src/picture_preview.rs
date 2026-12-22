//! Product-owned UI bridge. The audio callback never owns a decoder, image or queue.
use std::{
    cell::RefCell,
    io::Read,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError, sync_channel},
    },
};

use ruviform_ui::image::{CpuImage, ImagePixelFormat};
use ruviform_ui_gpui::{GpuiDriver, MountedImagePort, ViewMountPin};
use ruviform_video_core::{PixelFormat, VideoFrame};
use synvelis_library::{ContentDigest, DigestAlgorithm, ImportStore, ProjectBlobStore};
use synvelis_player::picture::{
    MAX_INDEXED_AVI_BYTES, PictureError, PictureFollower, PictureRequest, PictureResult,
};
use synvelis_project::{ProjectController, controller::ProjectBaselineIdentity};

use crate::SynvelisApp;
use crate::app::LibraryImportServices;

pub(crate) const KEY: &str = "picture.preview";

/// The composition root installs this binding on the actual product window.
/// No input paths, timestamp estimates, OS handles, or drawable objects cross the binding.
#[derive(Clone, Default)]
pub struct ProductPictureOutput(Rc<RefCell<Option<MountedImagePort>>>);

impl ProductPictureOutput {
    /// Attach to the exact live main window; the driver rechecks the pin at application.
    pub fn bind(&self, driver: &GpuiDriver, pin: ViewMountPin) {
        let slot = Rc::clone(&self.0);
        driver.bind_image_slot(pin, KEY.into(), move |r| match r {
            Ok(port) => *slot.borrow_mut() = Some(port),
            Err(reason) => tracing::warn!(?reason, "picture preview not mounted"),
        });
    }

    fn present(&self, image: Option<CpuImage>) -> bool {
        let mut binding = self.0.borrow_mut();
        let Some(port) = binding.as_ref() else {
            return false;
        };
        if port.present(image).is_ok() {
            true
        } else {
            // The pin has retired. Do not repeatedly schedule decode work
            // for a closed window; only a fresh Ready binding may restart.
            *binding = None;
            false
        }
    }
}

struct Work {
    request: PictureRequest,
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<PictureResult, PictureError>>,
}

impl Drop for Work {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Work {
    fn start(
        req: PictureRequest,
        store: ImportStore,
        blobs: Arc<dyn ProjectBlobStore>,
    ) -> Result<Self, PictureError> {
        let (tx, result) = sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("picture-preview".into())
            .spawn(move || {
                let cancelled = || stop.load(Ordering::Acquire);
                let decoded = (|| {
                    if cancelled() {
                        return Err(PictureError::Interrupted);
                    }
                    let digest =
                        ContentDigest::new(DigestAlgorithm::Sha256, req.target().digest.as_bytes());
                    let blob = blobs
                        .open(&store.blob_identity(&digest))
                        .map_err(|_| PictureError::NoVideo)?;
                    let len = usize::try_from(blob.byte_len)
                        .ok()
                        .filter(|v| *v <= MAX_INDEXED_AVI_BYTES)
                        .ok_or(PictureError::Interrupted)?;
                    let mut bytes = Vec::with_capacity(len);
                    blob.reader
                        .take(blob.byte_len + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|_| PictureError::Corrupt)?;
                    if bytes.len() != len {
                        return Err(PictureError::Corrupt);
                    }
                    req.decode_avi(bytes, 65_536, &cancelled)
                })();
                let _ = tx.send(decoded);
            })
            .map_err(|_| PictureError::Interrupted)?;
        Ok(Self {
            request: req,
            cancel,
            result,
        })
    }
}

#[derive(Default)]
pub(crate) struct Preview {
    output: ProductPictureOutput,
    follower: Option<(
        ProjectBaselineIdentity,
        synvelis_project::ProjectRevision,
        PictureFollower,
    )>,
    current: Option<PictureRequest>,
    displayed: bool,
    work: Option<Work>,
    refused: bool,
    transport: Option<(
        u64,
        ruviform_media_core::ClockEpochId,
        synvelis_workspace::LoopPassId,
        synvelis_workspace::PlaybackStatus,
    )>,
}

fn rgba(frame: &VideoFrame) -> Result<CpuImage, PictureError> {
    if frame.format() != PixelFormat::Rgba8 {
        return Err(PictureError::UnsupportedCodec);
    }
    let p = frame.plane(0).ok_or(PictureError::Corrupt)?;
    if !(1..=8192).contains(&frame.width()) || !(1..=8192).contains(&frame.height()) {
        return Err(PictureError::Interrupted);
    }
    let stride = frame.width() as usize * 4;
    let n = stride
        .checked_mul(frame.height() as usize)
        .filter(|n| *n <= 64 * 1024 * 1024)
        .ok_or(PictureError::Interrupted)?;
    let mut bytes = Vec::with_capacity(n);
    for y in 0..frame.height() {
        let row = p.row(y).ok_or(PictureError::Corrupt)?;
        if row.len() != stride {
            return Err(PictureError::Corrupt);
        }
        bytes.extend_from_slice(row);
    }
    CpuImage::new(
        frame.width(),
        frame.height(),
        stride,
        ImagePixelFormat::StraightSrgbRgba8,
        bytes,
    )
    .map_err(|_| PictureError::Corrupt)
}

fn same_frame(a: PictureRequest, b: PictureRequest) -> bool {
    let mut at = a.target();
    at.source_tick = b.target().source_tick;
    at == b.target()
}

impl Preview {
    fn clear(&mut self) {
        if self.displayed {
            self.output.present(None);
            self.displayed = false;
        }
        self.current = None;
        self.refused = false;
        if let Some(w) = &self.work {
            w.cancel.store(true, Ordering::Release);
        }
    }

    fn tick(
        &mut self,
        c: &ProjectController,
        time: Option<(i64, u32)>,
        ports: Option<&LibraryImportServices>,
    ) {
        let result = self.work.as_ref().and_then(|w| match w.result.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Disconnected) => Some(Err(PictureError::Interrupted)),
            Err(TryRecvError::Empty) => None,
        });
        let finished = result.and_then(|r| self.work.take().map(|w| (w.request, r)));
        if self.output.0.borrow().is_none() {
            return;
        }
        let (Some((sample, rate)), Some(ports), Some(_)) = (time, ports, c.live().picture.as_ref())
        else {
            self.clear();
            self.follower = None;
            return;
        };
        if !self
            .follower
            .as_ref()
            .is_some_and(|(owner, rev, _)| owner.matches(c) && *rev == c.live_revision())
        {
            self.clear();
            self.follower = PictureFollower::bind(c)
                .ok()
                .map(|f| (c.baseline_identity(), c.live_revision(), f));
        }
        let Some((_, _, f)) = &self.follower else {
            return;
        };
        let Ok(Some(mut req)) = f.request(c, sample, rate) else {
            self.clear();
            return;
        };
        if self.current.is_none_or(|old| !same_frame(old, req)) {
            self.clear();
            let Some((_, _, f)) = &mut self.follower else {
                return;
            };
            if f.seek().is_err() {
                return;
            }
            let Ok(Some(fresh)) = f.request(c, sample, rate) else {
                return;
            };
            req = fresh;
            self.current = Some(req);
        } else {
            // Preserve the actual request identity (including the epoch and
            // requested source tick) while the playhead remains inside its interval.
            req = self.current.unwrap_or(req);
        }
        if let Some((key, r)) = finished
            && key == req
        {
            let Some((_, _, f)) = &mut self.follower else {
                return;
            };
            let ready = r
                .and_then(|r| f.receive(c, r))
                .and_then(|()| f.present(c, sample, rate))
                .and_then(|v| v.ok_or(PictureError::MissingPts))
                .and_then(rgba);
            match ready {
                Ok(image) => self.displayed = self.output.present(Some(image)),
                Err(reason) => {
                    tracing::debug!(?reason, "picture preview not shown");
                    self.refused = true;
                }
            }
        }
        if !self.displayed && !self.refused && self.work.is_none() {
            match Work::start(req, ports.store.clone(), Arc::clone(&ports.blobs)) {
                Ok(w) => self.work = Some(w),
                Err(reason) => {
                    tracing::debug!(?reason, "picture preview worker unavailable");
                    self.refused = true;
                }
            }
        }
    }
}

impl SynvelisApp {
    /// Composition handle for the production image slot; no fresh presentation authority.
    #[must_use]
    pub fn picture_output(&self) -> ProductPictureOutput {
        self.picture_preview.output.clone()
    }

    pub(crate) fn pump_picture_preview(&mut self) {
        let session = self.workspace.session();
        if session.project().picture.is_none() && self.picture_preview.follower.is_none() {
            return;
        }
        let playback = session.control().playback();
        let Some(generation) = session.control().transport_generation() else {
            self.picture_preview.clear();
            return;
        };
        let scope = (generation, playback.epoch, playback.pass, playback.status);
        if self.picture_preview.transport.replace(scope) != Some(scope) {
            self.picture_preview.clear();
        }
        // The session's own frame grid is also used for gesture timestamps.
        // For non-unit-numerator clocks use exact tick multiplication; never
        // substitute elapsed UI/wall time for the authored transport.
        let base = session.control().clock_now().base();
        let time = (|| {
            let time = session
                .project()
                .tempo_map
                .compile()
                .ok()?
                .beat_to_media(playback.position.to_beat(), base)
                .ok()?;
            Some((
                time.value().checked_mul(i64::from(base.numerator()))?,
                base.denominator(),
            ))
        })();
        self.picture_preview
            .tick(session.controller(), time, self.library_import.services());
    }
}

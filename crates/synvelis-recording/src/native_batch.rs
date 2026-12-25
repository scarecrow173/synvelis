//! Explicit selection and lifecycle for a group of independent native workers.
//! The immutable selection records every stream before any device starts.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use ruviform_audio_core::device::{Device, InputStreamConfig};
use serde::{Deserialize, Serialize};
use synvelis_project::{
    CaptureStreamId, ClockEpochId, LaneId, ProjectController, ProjectId, RecordingSessionId,
    WELL_KNOWN_BASE,
};

use crate::{
    BufferBudget, ChannelMap, StagingArea,
    native::{NativeCapture, NativeCaptureError, NativeCaptureReceipt, NativeCaptureSpec},
    staging::{NativeStageClock, publish_atomic_create_new},
};

/// One user-selected input. Opening this selection does not authorize capture.
pub struct NativeInputSelection<'a> {
    /// Selected input device (not discovered implicitly).
    pub device: &'a dyn Device,
    /// Intended destination lane, without auto-placement.
    pub lane_id: LaneId,
    /// Native callback format chosen for this device.
    pub config: InputStreamConfig,
    /// Ordered input channel mapping.
    pub channel_map: ChannelMap,
    /// Maximum authorized retained frames for this source.
    pub max_frames: u64,
    /// Bounded callback and writer allocations.
    pub budget: BufferBudget,
    /// Maximum callback frame count.
    pub max_block_frames: u32,
    /// Maximum queued callback blocks.
    pub callback_queue: usize,
}

/// Immutable selection of a single opened native stream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeBatchStream {
    /// Selection order.
    pub stream_index: u16,
    /// Capture stream identity.
    pub stream_id: CaptureStreamId,
    /// Intended lane.
    pub lane_id: LaneId,
    /// Actual native clock and frame bound.
    pub clock: NativeStageClock,
    /// Actual native sample rate.
    pub sample_rate: u32,
    /// Number of retained source channels.
    pub channels: u32,
}

/// Authoritative selection, written once before starting any native input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeBatchManifest {
    /// Schema version of this stage selection.
    pub schema_version: u32,
    /// Originating Project.
    pub project_id: ProjectId,
    /// Common batch identity; not an alignment clock.
    pub session_id: RecordingSessionId,
    /// All selected streams, in order.
    pub streams: Vec<NativeBatchStream>,
}

impl NativeBatchManifest {
    fn root(root: &Path, session_id: RecordingSessionId) -> PathBuf {
        root.join("native-recordings").join(session_id.to_tagged())
    }

    fn stream_root(root: &Path, index: u16) -> PathBuf {
        root.join(format!("stream-{index:04}"))
    }

    /// Reopen the expected complete selection, never scan unrelated stages.
    /// # Errors
    /// Invalid identity, schema or unavailable selection file.
    pub fn load(root: &Path, session_id: RecordingSessionId) -> Result<Self, NativeCaptureError> {
        let bytes = fs::read(Self::root(root, session_id).join("batch.json"))
            .map_err(NativeCaptureError::Io)?;
        let manifest: Self = serde_json::from_slice(&bytes).map_err(NativeCaptureError::Receipt)?;
        if manifest.schema_version != 1
            || manifest.session_id != session_id
            || manifest.streams.is_empty()
        {
            return Err(NativeCaptureError::Invalid(
                "native batch selection mismatch",
            ));
        }
        let mut identities = BTreeSet::from([session_id.raw()]);
        for (index, stream) in manifest.streams.iter().enumerate() {
            if usize::from(stream.stream_index) != index
                || stream.clock.project_id != manifest.project_id
                || !identities.insert(stream.stream_id.raw())
                || !identities.insert(stream.clock.epoch.raw())
            {
                return Err(NativeCaptureError::Invalid(
                    "native batch stream selection mismatch",
                ));
            }
        }
        Ok(manifest)
    }

    /// Re-read each stage and compare its actual manifest with the selected
    /// batch identity before adoption. No inferred or substituted stream.
    /// # Errors
    /// Different or unavailable staging identity.
    pub fn areas(&self, root: &Path) -> Result<Vec<StagingArea>, NativeCaptureError> {
        let on_disk = Self::load(root, self.session_id)?;
        if &on_disk != self {
            return Err(NativeCaptureError::Invalid(
                "native batch selection changed",
            ));
        }
        let batch_root = Self::root(root, self.session_id);
        self.streams
            .iter()
            .map(|selected| {
                let area = StagingArea::open(
                    &Self::stream_root(&batch_root, selected.stream_index),
                    self.session_id,
                )
                .map_err(NativeCaptureError::Stage)?;
                let entry = area
                    .manifest
                    .streams
                    .first()
                    .ok_or(NativeCaptureError::Invalid("native stage empty"))?;
                if area.manifest.streams.len() != 1
                    || area.manifest.native_clock.as_ref() != Some(&selected.clock)
                    || area.manifest.sample_rate != selected.sample_rate
                    || entry.stream_index != selected.stream_index
                    || entry.capture_stream_id != selected.stream_id.to_tagged()
                    || entry.lane_id != selected.lane_id.to_tagged()
                    || entry.channels != selected.channels
                {
                    return Err(NativeCaptureError::Invalid("native batch stage mismatch"));
                }
                Ok(area)
            })
            .collect()
    }
}

/// Control-side owner of an explicit group of independent `NativeOnly` captures.
pub struct NativeCaptureBatch {
    manifest: NativeBatchManifest,
    workers: Vec<NativeCapture>,
    start_attempted: bool,
}

impl NativeCaptureBatch {
    /// Reserve stable capture identities and open all selected devices. No raw
    /// media is recorded until explicit start. Invalid selection acquires no
    /// stream, and a partially opened batch cannot be started by this API.
    /// # Errors
    /// Unknown lanes, capacity/identity bounds, device open or stage publish.
    pub fn open(
        controller: &mut ProjectController,
        root: &Path,
        inputs: &[NativeInputSelection<'_>],
    ) -> Result<Self, NativeCaptureError> {
        if inputs.is_empty()
            || inputs.len() > usize::from(u16::MAX) + 1
            || inputs
                .iter()
                .any(|input| !controller.live().lanes.contains_key(&input.lane_id))
            || controller
                .peek_raw_id()
                .checked_add(1 + 2 * u128::try_from(inputs.len()).unwrap_or(u128::MAX / 3))
                .is_none_or(|end| end >= WELL_KNOWN_BASE)
        {
            return Err(NativeCaptureError::Invalid(
                "invalid native batch selection or ID capacity",
            ));
        }
        let project_id = controller.live().project_id;
        let session_id = RecordingSessionId::new(controller.draw_raw_id());
        let batch_root = NativeBatchManifest::root(root, session_id);
        // Fresh batch root: an earlier unadopted stage stays recoverable and
        // isn't opened for append by a newly allocated recording request.
        fs::create_dir_all(root.join("native-recordings")).map_err(NativeCaptureError::Io)?;
        fs::create_dir(&batch_root).map_err(NativeCaptureError::Io)?;
        let mut workers = Vec::with_capacity(inputs.len());
        let mut streams = Vec::with_capacity(inputs.len());
        for (index, input) in inputs.iter().enumerate() {
            let stream_index = u16::try_from(index)
                .map_err(|_| NativeCaptureError::Invalid("native stream index overflow"))?;
            let stream_id = CaptureStreamId::new(controller.draw_raw_id());
            let clock_epoch = ClockEpochId::new(controller.draw_raw_id());
            let request = NativeCaptureSpec {
                project_id,
                session_id,
                stream_id,
                lane_id: input.lane_id,
                clock_epoch,
                stream_index,
                config: input.config,
                channel_map: input.channel_map.clone(),
                max_frames: input.max_frames,
                budget: input.budget,
                max_block_frames: input.max_block_frames,
                callback_queue: input.callback_queue,
            };
            let worker = NativeCapture::open(
                &NativeBatchManifest::stream_root(&batch_root, stream_index),
                input.device,
                &request,
            )?;
            let stage = &worker.area().manifest;
            let clock = stage
                .native_clock
                .clone()
                .ok_or(NativeCaptureError::Invalid("native clock evidence missing"))?;
            streams.push(NativeBatchStream {
                stream_index,
                stream_id,
                lane_id: input.lane_id,
                clock,
                sample_rate: stage.sample_rate,
                channels: stage.streams[0].channels,
            });
            workers.push(worker);
        }
        let manifest = NativeBatchManifest {
            schema_version: 1,
            project_id,
            session_id,
            streams,
        };
        let bytes = serde_json::to_vec(&manifest).map_err(NativeCaptureError::Receipt)?;
        publish_atomic_create_new(&batch_root.join("batch.json"), &bytes)
            .map_err(NativeCaptureError::Io)?;
        Ok(Self {
            manifest,
            workers,
            start_attempted: false,
        })
    }

    /// Explicit one-shot start. A failure in one input is reported separately;
    /// the explicitly selected other inputs still start independently.
    /// # Errors
    /// Repeated start; per-input failures are returned in selection order.
    pub fn start(&mut self) -> Result<Vec<Result<(), NativeCaptureError>>, NativeCaptureError> {
        if self.start_attempted {
            return Err(NativeCaptureError::Invalid("native batch already started"));
        }
        self.start_attempted = true;
        Ok(self.workers.iter_mut().map(NativeCapture::start).collect())
    }

    /// Drain all independent streams on the non-RT worker.
    pub fn pump(&mut self) {
        for stream in &mut self.workers {
            stream.pump();
        }
    }

    /// Current per-stream fail-stop bits in immutable selection order.
    /// This observation does not acknowledge or clear any stream fault.
    pub fn fault_bits(&self) -> impl Iterator<Item = u32> + '_ {
        self.workers.iter().map(NativeCapture::fault_bits)
    }

    /// Checkpoint each selected stream, preserving individual failure results.
    pub fn checkpoint(&mut self) -> Vec<Result<(), NativeCaptureError>> {
        self.workers
            .iter_mut()
            .map(NativeCapture::checkpoint)
            .collect()
    }

    /// Stable identity to reopen after a stop or process failure.
    #[must_use]
    pub const fn manifest(&self) -> &NativeBatchManifest {
        &self.manifest
    }

    /// Disable and stop all selected workers. Results correspond exactly to the
    /// selection, and incomplete or unavailable stages are not substituted.
    /// # Errors
    /// Batch was not explicitly started; per-stream failures remain available.
    pub fn stop(
        mut self,
    ) -> Result<Vec<Result<NativeCaptureReceipt, NativeCaptureError>>, NativeCaptureError> {
        if !self.start_attempted {
            return Err(NativeCaptureError::Invalid("native batch not started"));
        }
        for worker in &self.workers {
            worker.request_stop();
        }
        Ok(self.workers.drain(..).map(NativeCapture::stop).collect())
    }
}

impl Drop for NativeCaptureBatch {
    fn drop(&mut self) {
        for worker in &self.workers {
            worker.request_stop();
        }
    }
}

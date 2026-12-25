//! Explicit `NativeOnly` recording in the existing App recorder owner.
//! The selection is independent from the aligned mode and from monitor mix.

use std::path::{Path, PathBuf};

use ruviform_audio_core::{
    SampleFormat,
    device::{BufferSize, InputStreamConfig},
};
use serde::Deserialize;
use serde_json::{Value, json};
use synvelis_player::native_recording::{
    NativeBatchCommit, NativeBatchError, adopt_native_batch_with_root_check,
};
use synvelis_project::LaneId;
use synvelis_recording::{
    ChannelMap,
    native::{NativeCaptureError, NativeCaptureReceipt, NativeCaptureStatus},
    native_batch::{NativeBatchManifest, NativeCaptureBatch, NativeInputSelection},
};
use synvelis_workspace::ProjectSession;

use super::{
    CALLBACK_QUEUE, DEFAULT_BUDGET, DEFAULT_MAX_BLOCK_FRAMES, MAX_TARGET_CHANNELS, RecorderError,
    RecorderOwner, RecorderStopOutcome, RecordingBundleAuthority,
};
use crate::{SynvelisApp, app::LibraryImportBinding};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeRequest {
    staging_root: PathBuf,
    max_pcm_bytes: u64,
    inputs: Vec<InputRequest>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InputRequest {
    device: usize,
    lane: LaneId,
    sample_rate: u32,
    channels: u32,
    channel_map: Vec<u32>,
    max_frames: u64,
    max_block_frames: Option<u32>,
}

fn native_error(error: NativeCaptureError) -> RecorderError {
    match error {
        NativeCaptureError::Invalid(reason) => RecorderError::Spec(reason.to_owned()),
        NativeCaptureError::Input(error) => RecorderError::Bind(error),
        NativeCaptureError::Device(error) => RecorderError::Device(error),
        NativeCaptureError::Stage(error) => RecorderError::Staging(error),
        NativeCaptureError::Writer(error) => RecorderError::Writer(error),
        other => RecorderError::Io(other.to_string()),
    }
}

fn native_batch_error(error: NativeBatchError) -> RecorderError {
    match error {
        NativeBatchError::Capture(error) => native_error(error),
        NativeBatchError::Project(error) => RecorderError::Project(error.to_string()),
        other => RecorderError::Io(other.to_string()),
    }
}

// Non-RT wire selection caps total callback/writer resources as well as raw
// PCM retention. The actual device format remains the authority for the
// native layout (no layout reconstructed solely from its channel count).
fn selection<'a>(
    owner: &'a RecorderOwner,
    request: &NativeRequest,
) -> Result<Vec<NativeInputSelection<'a>>, RecorderError> {
    if request.inputs.is_empty() || request.inputs.len() > 32 {
        return Err(RecorderError::Spec(
            "native inputs must contain 1..=32 selections".into(),
        ));
    }
    let mut max_bytes = 0u64;
    let mut total_channels = 0u32;
    let mut selections = Vec::with_capacity(request.inputs.len());
    for (stream, input) in request.inputs.iter().enumerate() {
        let device = owner
            .devices
            .get(input.device)
            .ok_or(RecorderError::DeviceIndex {
                stream,
                device: input.device,
            })?;
        // The caller explicitly selects a native format and a device; this
        // finite entry uses the matching actual native F32 default only.
        // No silent rate coercion, guessed layout or bit-depth conversion.
        let format = device
            .default_input_format()
            .map_err(RecorderError::Device)?;
        if format.sample_format != SampleFormat::F32
            || format.sample_rate.get() != input.sample_rate
            || format.layout.channels() != input.channels
        {
            return Err(RecorderError::Bind(
                synvelis_recording::InputBindError::FormatMismatch,
            ));
        }
        let channels = u32::try_from(input.channel_map.len())
            .map_err(|_| RecorderError::Spec("native channel count overflow".into()))?;
        total_channels = total_channels
            .checked_add(channels)
            .filter(|total| *total <= MAX_TARGET_CHANNELS)
            .ok_or_else(|| {
                RecorderError::Spec("native callback aggregate channel budget exceeded".into())
            })?;
        let raw_bytes = input
            .max_frames
            .checked_mul(u64::from(channels) * 4)
            .ok_or_else(|| RecorderError::Spec("native PCM frame bound overflow".into()))?;
        max_bytes = max_bytes
            .checked_add(raw_bytes)
            .filter(|bytes| *bytes <= request.max_pcm_bytes)
            .ok_or_else(|| {
                RecorderError::Spec("native PCM aggregate retention bound exceeded".into())
            })?;
        selections.push(NativeInputSelection {
            device: device.as_ref(),
            lane_id: input.lane,
            config: InputStreamConfig {
                format,
                buffer_size: BufferSize::Default,
            },
            channel_map: ChannelMap::new(input.channel_map.clone()).map_err(RecorderError::Bind)?,
            max_frames: input.max_frames,
            budget: DEFAULT_BUDGET,
            max_block_frames: input.max_block_frames.unwrap_or(DEFAULT_MAX_BLOCK_FRAMES),
            callback_queue: CALLBACK_QUEUE,
        });
    }
    Ok(selections)
}

/// App lifetime only. The native selection remains immutable after device
/// opening. Stopped stages survive commit refusal or explicit discard.
pub(super) struct NativeActive {
    stage: PathBuf,
    selected: NativeBatchManifest,
    batch: Option<NativeCaptureBatch>,
    starts: Vec<Option<String>>,
    stopped: Vec<Result<NativeCaptureReceipt, NativeCaptureError>>,
}

impl NativeActive {
    pub(super) fn phase(&self) -> &'static str {
        if self.batch.is_some() {
            "recording"
        } else {
            "stopped"
        }
    }

    pub(super) fn pump(&mut self) -> Result<bool, RecorderError> {
        let batch = self.batch.as_mut().ok_or(RecorderError::Phase(
            "native pump requires a recording session",
        ))?;
        batch.pump();
        Ok(batch.fault_bits().any(|bits| bits != 0))
    }

    pub(super) fn stop(&mut self) -> Result<RecorderStopOutcome, RecorderError> {
        let batch = self.batch.take().ok_or(RecorderError::Phase(
            "native stop requires a recording session",
        ))?;
        self.stopped = batch.stop().map_err(native_error)?;
        Ok(RecorderStopOutcome {
            streams: self.selected.streams.len(),
            finalized: self.stopped.iter().filter(|r| r.is_ok()).count(),
        })
    }

    pub(super) fn status_json(&self, devices: usize) -> Value {
        let active_faults = self
            .batch
            .as_ref()
            .map(|batch| batch.fault_bits().collect::<Vec<_>>());
        let streams = self.selected.streams.iter().enumerate().map(|(index, selected)| {
            let outcome = self.stopped.get(index);
            let receipt = outcome.and_then(|r| r.as_ref().ok());
            let error = outcome.and_then(|r| r.as_ref().err()).map(ToString::to_string);
            let fault_bits = active_faults.as_ref().and_then(|bits| bits.get(index).copied())
                .or_else(|| receipt.and_then(|receipt| receipt.fault_bits));
            let completion = receipt.map(|receipt| match receipt.status {
                NativeCaptureStatus::Complete => "complete",
                NativeCaptureStatus::RecoverablePrefix => "recoverable_prefix",
                NativeCaptureStatus::Empty => "empty",
            });
            json!({
                "stream_index": selected.stream_index,
                "stream_id": selected.stream_id.to_tagged(),
                "lane": selected.lane_id.to_tagged(),
                "clock_domain": selected.clock.domain,
                "capture_epoch": selected.clock.epoch.to_tagged(),
                "input_speaker_mask": selected.clock.input_speaker_mask,
                "sample_rate": selected.sample_rate,
                "channels": selected.channels,
                "channel_map": selected.clock.channel_map,
                "start_error": self.starts[index],
                "fault_bits": fault_bits,
                "completion": completion,
                "frames": receipt.map(|receipt| receipt.finalized.source_frames),
                "raw_sha256": receipt.and_then(|receipt| receipt.finalized.verified_sha256.as_deref()),
                "stop_error": error,
            })
        }).collect::<Vec<_>>();
        json!({
            "state": self.phase(), "active": true, "mode": "native_only",
            "session_id": self.selected.session_id.to_tagged(),
            "name": "Native input recording",
            "sample_rate": Value::Null, // no common native frame rate
            "staging_root": self.stage.to_string_lossy(),
            "devices": devices, "fault_bits": Value::Null, // no shared fault latch
            "streams": streams,
        })
    }
}

impl RecorderOwner {
    fn start_native(
        &mut self,
        session: &mut ProjectSession,
        request: &NativeRequest,
    ) -> Result<Value, RecorderError> {
        if self.active() {
            return Err(RecorderError::Busy);
        }
        if self.devices.is_empty() {
            return Err(RecorderError::NoDevice);
        }
        let selected = selection(self, request)?;
        let mut batch =
            NativeCaptureBatch::open(session.controller_mut(), &request.staging_root, &selected)
                .map_err(native_error)?;
        let manifest = batch.manifest().clone();
        let start = batch.start().map_err(native_error)?;
        let starts = start
            .iter()
            .map(|result| result.as_ref().err().map(ToString::to_string))
            .collect::<Vec<_>>();
        let mut native = NativeActive {
            stage: request.staging_root.clone(),
            selected: manifest,
            batch: Some(batch),
            starts,
            stopped: Vec::new(),
        };
        if start.iter().all(Result::is_err) {
            // No live stream: still classify the selected empty/faulted
            // stages and keep them available for explicit review.
            native.stop()?;
        }
        let status = native.status_json(self.devices.len());
        self.native = Some(native);
        Ok(status)
    }

    pub(super) fn commit_native_local_bundle(
        &mut self,
        session: &mut ProjectSession,
        selected_bundle: &Path,
        media_root: &Path,
    ) -> Result<NativeBatchCommit, RecorderError> {
        let active = self.native.as_ref().ok_or(RecorderError::NoSession)?;
        if active.batch.is_some() {
            return Err(RecorderError::Phase(
                "native commit requires a stopped recording",
            ));
        }
        let mut authority = RecordingBundleAuthority::open(selected_bundle, media_root)?;
        let before = session.revision();
        let result = adopt_native_batch_with_root_check(
            session.controller_mut(),
            &active.stage,
            &active.selected,
            media_root,
            |lease, requires_sha| {
                authority
                    .confirm(selected_bundle, media_root, lease, requires_sha)
                    .map_err(|error| {
                        NativeBatchError::Capture(NativeCaptureError::Io(std::io::Error::other(
                            error,
                        )))
                    })
            },
        );
        if session.revision() != before {
            session.notify_committed_change();
        }
        let report = result.map_err(native_batch_error)?;
        self.native = None;
        Ok(report)
    }
}

impl SynvelisApp {
    /// Explicit `NativeOnly` recording entry; never changes the default aligned
    /// recorder, assumes a common clock or automatically places a clip.
    /// # Errors
    /// Invalid selection/format/PCM budget, active recording, or device open.
    pub fn op_recorder_native_start(
        &mut self,
        params: &Value,
    ) -> Result<Value, ruviform_ui::ipc::ErrorBody> {
        let request: NativeRequest = serde_json::from_value(params.clone())
            .map_err(|error| RecorderError::Spec(error.to_string()).into_body())?;
        let mut status = self
            .recorder
            .start_native(self.workspace.session_mut(), &request)
            .map_err(RecorderError::into_body)?;
        status["action"] = json!("start");
        status["phase"] = status["state"].clone();
        Ok(status)
    }

    pub(crate) fn recorder_native_commit(&mut self) -> Result<Value, ruviform_ui::ipc::ErrorBody> {
        let LibraryImportBinding::LocalBundle(Some(ports)) = &self.library_import else {
            return Err(RecorderError::Io(
                "Native recording commit requires an explicitly selected local Project bundle"
                    .into(),
            )
            .into_body());
        };
        let selected = self.bundle_path.as_deref().ok_or_else(|| {
            RecorderError::Io("selected local recording bundle is unavailable".into()).into_body()
        })?;
        let report = self
            .recorder
            .commit_native_local_bundle(
                self.workspace.session_mut(),
                Path::new(selected),
                ports.store.media_root(),
            )
            .map_err(RecorderError::into_body)?;
        let count = report
            .recording
            .streams
            .iter()
            .filter(|stream| stream.source_id.is_some())
            .count();
        Ok(json!({
            "action":"commit", "mode":"native_only", "session_id":report.recording.session_id.to_tagged(),
            "outcome": if report.already_applied { "already_applied" } else { "applied" },
            "sources_committed": count, "takes_committed":0, "clips_committed":0,
            "recoverable": report.recording.streams.len() - count,
            "recording": report.recording,
        }))
    }
}

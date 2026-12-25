//! Explicit non-RT Native derivative command. The measured backend epochs
//! and correspondences are external input; this owner cannot acquire or
//! invent them from the local Native capture lifetime.
use std::path::{Path, PathBuf};

use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_media_core::{
    ClockDomainId, ClockEpochId as BackendEpoch, ClockSyncRequest, RelationFloor,
    SyncDegradationPolicy, SyncResourceBudget,
};
use serde::Deserialize;
use serde_json::{Value, json};
use synvelis_player::{
    native_clock_sync::{
        MeasuredClockPair, NativeClockSource, OfflineClockError, OfflineClockRequest,
        StreamDirection, StreamRef,
    },
    native_derivation::{
        NativeDerivationError, NativeDerivationPrepare, commit_native_derivation_with_root_check,
        prepare_native_derivation,
    },
};
use synvelis_project::{CaptureStreamId, LaneId, Project, RecordingSessionId, SourceId};

use super::{RecorderError, RecordingBundleAuthority};
use crate::{SynvelisApp, app::LibraryImportBinding};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectedNative {
    session_id: RecordingSessionId,
    stream_id: CaptureStreamId,
    source_id: SourceId,
    expected_raw_sha256: String,
    backend_epoch: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    source_frame: u64,
    target_frame: u64,
    source_backend_epoch: u64,
    target_backend_epoch: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Budget {
    max_drift_ppm: u32,
    max_latency_frames: u64,
    max_buffer_frames: u64,
    max_relation_error_frames: u64,
    required_error_frames: u64,
    max_fit_error_frames: u32,
    max_grid_error_frames: u64,
    max_source_frames: u64,
    max_output_frames: u64,
    chunk_frames: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeriveRequest {
    staging_root: PathBuf,
    source: SelectedNative,
    reference: SelectedNative,
    source_start: u64,
    source_end: u64,
    pairs: Vec<Observation>,
    gap_observed: bool,
    reported_latency_frames: u64,
    consent: bool,
    budget: Budget,
    destination_lane: LaneId,
    project_anchor_frame: i64,
}

fn spec(reason: &str) -> RecorderError {
    RecorderError::Spec(reason.to_owned())
}

fn derive_error(error: NativeDerivationError) -> RecorderError {
    match error {
        NativeDerivationError::ConsentOrPolicy | NativeDerivationError::Identity => {
            RecorderError::Spec(error.to_string())
        }
        NativeDerivationError::Conversion(
            OfflineClockError::Media(_) | OfflineClockError::Numeric(_),
        )
        | NativeDerivationError::Stage(_)
        | NativeDerivationError::Media(_) => RecorderError::Io(error.to_string()),
        NativeDerivationError::Conversion(_) => RecorderError::Plan(error.to_string()),
        NativeDerivationError::Project(reason) => RecorderError::Project(reason),
        NativeDerivationError::Cancelled => RecorderError::Phase("native derivation cancelled"),
    }
}

fn selected(
    project: &Project,
    request: &SelectedNative,
) -> Result<NativeClockSource, RecorderError> {
    let row = project
        .recording
        .native_recordings
        .get(&request.session_id)
        .and_then(|batch| {
            batch
                .streams
                .iter()
                .find(|r| r.observation.stream_id == request.stream_id)
        })
        .ok_or_else(|| spec("selected Native capture stream missing"))?;
    let actual = &row.observation;
    if row.source_id != Some(request.source_id) || actual.raw_sha256 != request.expected_raw_sha256
    {
        return Err(spec("selected Native Source identity differs"));
    }
    let layout = match actual.input_channels {
        1 => ChannelLayout::Mono,
        2 => ChannelLayout::Stereo,
        _ => return Err(spec("Native derivation requires canonical Mono/Stereo")),
    };
    if actual.input_speaker_mask != Some(layout.speaker_mask().bits()) {
        return Err(spec("Native layout evidence unavailable or unsupported"));
    }
    let first = actual
        .first_input_frame
        .ok_or_else(|| spec("Native frame origin unknown"))?;
    let end = actual
        .end_input_frame
        .ok_or_else(|| spec("Native frame endpoint unknown"))?;
    Ok(NativeClockSource {
        stream_id: request.stream_id,
        capture_epoch: actual.clock_epoch,
        reported: StreamRef {
            device: None, // recording did not persist a backend device ID
            direction: StreamDirection::Input,
            format: AudioFormat {
                sample_rate: SampleRate::new(actual.sample_rate)
                    .map_err(|e| RecorderError::Spec(e.to_string()))?,
                layout,
                sample_format: SampleFormat::F32,
            },
            domain: ClockDomainId::new(actual.domain),
            // Explicit external observation epoch, never the product ID above.
            epoch: Some(BackendEpoch::new(request.backend_epoch)),
        },
        frames: first..end,
    })
}

impl DeriveRequest {
    fn pairs(
        &self,
        source: &NativeClockSource,
        target: &NativeClockSource,
    ) -> Vec<MeasuredClockPair> {
        self.pairs
            .iter()
            .map(|p| MeasuredClockPair {
                source_epoch: source.capture_epoch,
                target_epoch: target.capture_epoch,
                source_backend_epoch: BackendEpoch::new(p.source_backend_epoch),
                target_backend_epoch: BackendEpoch::new(p.target_backend_epoch),
                source_frame: p.source_frame,
                target_frame: p.target_frame,
            })
            .collect()
    }

    fn conversion<'a>(
        &'a self,
        source: &'a NativeClockSource,
        target: &'a NativeClockSource,
        pairs: &'a [MeasuredClockPair],
    ) -> OfflineClockRequest<'a> {
        let b = &self.budget;
        OfflineClockRequest {
            source,
            target,
            interval: self.source_start..self.source_end,
            pairs,
            measurement_epoch: BackendEpoch::new(self.source.backend_epoch),
            // Explicit gap=true is rejected at the command entry.
            gap: None,
            latency_frames: Some(self.reported_latency_frames),
            consent: self.consent,
            sync: ClockSyncRequest {
                required_relation: RelationFloor::EstimatedWithin {
                    max_error_frames: b.required_error_frames,
                },
                budget: SyncResourceBudget {
                    max_drift_ppm: b.max_drift_ppm,
                    max_latency_frames: b.max_latency_frames,
                    max_buffer_frames: b.max_buffer_frames,
                    max_error_frames: b.max_relation_error_frames,
                },
                on_degrade: SyncDegradationPolicy::FailStop,
            },
            fit_error_frames: b.max_fit_error_frames,
            max_placement_error_frames: b.max_grid_error_frames,
            max_source_frames: b.max_source_frames,
            max_output_frames: b.max_output_frames,
            chunk_frames: b.chunk_frames,
            expected_raw_sha256: &self.source.expected_raw_sha256,
        }
    }
}

impl SynvelisApp {
    /// Explicit measured Native derivative adoption, not an acquisition mode.
    /// Requires external measured correspondences, selected local bundle and
    /// explicit Project placement. An active recorder never enters this path.
    /// # Errors
    /// Invalid request, absent consent/evidence, invalid root, or conversion
    /// and Project errors. Original Native Sources remain untouched.
    pub fn op_recorder_native_derive(
        &mut self,
        params: &Value,
    ) -> Result<Value, ruviform_ui::ipc::ErrorBody> {
        self.derive_native(params).map_err(RecorderError::into_body)
    }

    fn derive_native(&mut self, params: &Value) -> Result<Value, RecorderError> {
        let request: DeriveRequest = serde_json::from_value(params.clone())
            .map_err(|e| RecorderError::Spec(e.to_string()))?;
        if !request.consent || request.gap_observed {
            return Err(spec(
                "explicit measurement consent and continuous evidence required",
            ));
        }
        if self.recorder.active() {
            return Err(RecorderError::Phase(
                "stop and commit/discard the active recording first",
            ));
        }
        let LibraryImportBinding::LocalBundle(Some(ports)) = &self.library_import else {
            return Err(RecorderError::Io(
                "Native derivation requires an explicitly selected local Project bundle".into(),
            ));
        };
        let bundle = Path::new(self.bundle_path.as_deref().ok_or_else(|| {
            RecorderError::Io("selected local recording bundle is unavailable".into())
        })?);
        let media = ports.store.media_root();
        let session = self.workspace.session_mut();
        let source = selected(session.project(), &request.source)?;
        let target = selected(session.project(), &request.reference)?;
        let pairs = request.pairs(&source, &target);
        let conversion = request.conversion(&source, &target, &pairs);
        let mut authority = RecordingBundleAuthority::open(bundle, media)?;
        let prepared = prepare_native_derivation(
            session.controller(),
            &NativeDerivationPrepare {
                staging_root: &request.staging_root,
                source_session: request.source.session_id,
                reference_session: request.reference.session_id,
                media_root: media,
                conversion: &conversion,
                destination_lane: request.destination_lane,
                project_anchor_frame: request.project_anchor_frame,
            },
            &|| false,
        )
        .map_err(derive_error)?;
        let before = session.revision();
        let committed = commit_native_derivation_with_root_check(
            session.controller_mut(),
            media,
            &prepared,
            |publication| {
                authority
                    .confirm(bundle, media, publication, true)
                    .map_err(|e| NativeDerivationError::Media(e.to_string()))
            },
        )
        .map_err(derive_error)?;
        if session.revision() != before {
            session.notify_committed_change();
        }
        Ok(json!({
            "action": "derive",
            "mode": "native_measured_derived",
            "outcome": if committed.already_applied { "already_applied" } else { "applied" },
            "revision": committed.revision.0,
            "recording": committed.recording,
        }))
    }
}

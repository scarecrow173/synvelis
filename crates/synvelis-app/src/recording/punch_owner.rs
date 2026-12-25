//! Explicit Punch Handle lifetime in the existing App recorder. All media
//! is written by the ordinary bounded capture engine only during Record.
use std::path::Path;

use serde_json::{Value, json};
use synvelis_project::RecordingSessionId;
use synvelis_recording::{
    CommitOutcome, CommitReport, RecordingOp, StagingArea, StagingSessionConfig,
    commit::commit_punch_session_with_publication,
    punch_capture::{
        HandleCaptureError, HandleCaptureStatus, HandleInput, HandleStreamReceipt,
        PreparedPunchCapture, PunchCaptureSession,
    },
    punch_handles::{CaptureRole, HandleRequest},
};
use synvelis_workspace::ProjectSession;

use super::{
    BundleRecordingPublication, RecorderError, RecorderOwner, RecorderStartOutcome,
    RecorderStartParams, RecorderStopOutcome, apply_recording, close_recording_for_commit,
    confirmed_recording_publication, newest_key, prepare_aligned, register_open_streams,
    staging_configs, validate_stream_params,
};

fn capture_error(error: HandleCaptureError) -> RecorderError {
    match error {
        HandleCaptureError::Invalid(reason) => RecorderError::Spec(reason.to_owned()),
        HandleCaptureError::Gate(error) => RecorderError::Plan(error.to_string()),
        HandleCaptureError::Bind(error) => RecorderError::Bind(error),
        HandleCaptureError::Stage(error) => RecorderError::Staging(error),
        HandleCaptureError::Writer(error) => RecorderError::Writer(error),
        HandleCaptureError::Device(error) => RecorderError::Device(error),
        other => RecorderError::Io(other.to_string()),
    }
}

/// App lifetime only. Successful Stop and cancellation use the actual
/// worker's evidence; mere owner existence cannot authorize a callback.
pub(super) struct PunchActive {
    session_id: RecordingSessionId,
    name: String,
    area: StagingArea,
    worker: Option<PunchCaptureSession>,
    receipts: Vec<HandleStreamReceipt>,
    stop_error: Option<String>,
    publication: Option<BundleRecordingPublication>,
}

impl PunchActive {
    pub(super) const fn session_id(&self) -> RecordingSessionId {
        self.session_id
    }

    pub(super) const fn phase(&self) -> &'static str {
        if self.worker.is_some() {
            "recording"
        } else {
            "stopped"
        }
    }

    pub(super) fn pump(&mut self) -> Result<bool, RecorderError> {
        let worker = self
            .worker
            .as_mut()
            .ok_or(RecorderError::Phase("punch pump requires recording"))?;
        worker.pump();
        Ok(worker.fault_bits() != 0)
    }

    fn terminate(&mut self, cancelled: bool) -> Result<(), RecorderError> {
        let worker = self
            .worker
            .take()
            .ok_or(RecorderError::Phase("punch stop requires recording"))?;
        match if cancelled {
            worker.cancel()
        } else {
            worker.finish()
        } {
            Ok(receipts) => {
                self.receipts = receipts;
                self.stop_error = None;
                Ok(())
            }
            Err(error) => {
                // Worker has revoked all input before returning. Retain the
                // stage/owner for explicit review, not a fabricated success.
                self.stop_error = Some(error.to_string());
                Err(capture_error(error))
            }
        }
    }

    pub(super) fn stop(&mut self) -> Result<RecorderStopOutcome, RecorderError> {
        self.terminate(false)?;
        Ok(RecorderStopOutcome {
            streams: self.area.manifest.streams.len(),
            finalized: self.receipts.len(),
        })
    }

    pub(super) fn cancel(&mut self) -> Result<(), RecorderError> {
        if self.worker.is_some() {
            self.terminate(true)?;
        }
        Ok(())
    }

    pub(super) fn status_json(&self, devices: usize) -> Value {
        let streams = self.receipts.iter().map(|receipt| {
            let spans = receipt.spans.iter().map(|span| {
                json!({
                    "role": match span.role {
                        CaptureRole::Pre => "pre", CaptureRole::Body => "body", CaptureRole::Post => "post",
                    },
                    "session": span.session,
                    "source": {"start":span.source.start, "end":span.source.end},
                    "body_ticks": span.body_ticks,
                })
            }).collect::<Vec<_>>();
            json!({
                "stream_index":receipt.finalized.stream_index,
                "stream_id":receipt.finalized.capture_stream_id,
                "frames":receipt.finalized.source_frames,
                "raw_sha256":receipt.finalized.verified_sha256,
                "completion":match receipt.status {
                    HandleCaptureStatus::BodyComplete => "body_complete",
                    HandleCaptureStatus::RecoverablePrefix => "recoverable_prefix",
                    HandleCaptureStatus::Empty => "empty",
                },
                "spans":spans,
            })
        }).collect::<Vec<_>>();
        json!({
            "mode":"punch_handles", "state":self.phase(), "active":true,
            "session_id":self.session_id.to_tagged(), "name":self.name,
            "sample_rate":self.area.manifest.sample_rate,
            "staging_root":self.area.root.to_string_lossy(), "devices":devices,
            "fault_bits":self.worker.as_ref().map(|worker| format!("{:#06x}", worker.fault_bits())),
            "capture":self.area.manifest.punch_handles,
            "streams":streams, "stop_error":self.stop_error,
        })
    }
}

impl RecorderOwner {
    pub(crate) fn start_punch_handles(
        &mut self,
        session: &mut ProjectSession,
        params: RecorderStartParams,
        handles: HandleRequest,
    ) -> Result<RecorderStartOutcome, RecorderError> {
        if self.active() {
            return Err(RecorderError::Busy);
        }
        if self.devices.is_empty() {
            return Err(RecorderError::NoDevice);
        }
        validate_stream_params(&params, self.devices.len())?;
        let (plan, specs, clock_epoch) = prepare_aligned(session.project(), &params)?;
        if params
            .targets
            .iter()
            .any(|target| !matches!(target.channels, 1 | 2))
        {
            return Err(RecorderError::Spec(
                "explicit Punch Handle adoption requires mono or stereo targets".into(),
            ));
        }
        let selected = specs
            .iter()
            .zip(&params.streams)
            .map(|(spec, stream)| HandleInput {
                device: self.devices[stream.device].as_ref(),
                spec,
            })
            .collect::<Vec<_>>();
        // Same physical-open-before-Project boundary as ordinary recording,
        // but with a closed shared gate. No PCM before explicit start.
        let prepared =
            PreparedPunchCapture::prepare(&plan, handles, &selected).map_err(capture_error)?;
        let name = params
            .name
            .clone()
            .unwrap_or_else(|| "punch handles".to_owned());
        apply_recording(session, RecordingOp::CreateSession { name: name.clone() })?;
        let session_id = newest_key(&session.project().recording.sessions)
            .ok_or_else(|| RecorderError::Project("no session after create".to_owned()))?;
        let rig = (|| {
            let stream_ids = register_open_streams(session, &plan, clock_epoch, session_id)?;
            let cfg = StagingSessionConfig {
                session_id,
                sample_rate: params.sample_rate,
                streams: staging_configs(&plan, &specs, &stream_ids)?,
            };
            let mut worker = prepared
                .bind_stage(session.project().project_id, &params.staging_root, &cfg)
                .map_err(capture_error)?;
            if let Err(error) = worker.start() {
                // A device failure after authorization cannot continue
                // retaining input. Preserve only the consented raw prefix.
                let _ = worker.cancel();
                return Err(capture_error(error));
            }
            let area = worker.area().clone();
            Ok(PunchActive {
                session_id,
                name,
                area,
                worker: Some(worker),
                receipts: Vec::new(),
                stop_error: None,
                publication: None,
            })
        })();
        match rig {
            Ok(active) => {
                self.punch = Some(active);
                Ok(RecorderStartOutcome { session_id })
            }
            Err(error) => {
                let _ = close_recording_for_commit(session, session_id);
                Err(error)
            }
        }
    }

    pub(crate) fn commit_punch_local_bundle(
        &mut self,
        session: &mut ProjectSession,
        selected_bundle: &Path,
        media_root: &Path,
    ) -> Result<CommitReport, RecorderError> {
        let active = self.punch.as_mut().ok_or(RecorderError::NoSession)?;
        if active.worker.is_some() {
            return Err(RecorderError::Phase(
                "punch commit requires stopped recording",
            ));
        }
        let session_id = active.session_id;
        let result = (|| {
            if active.publication.is_none() {
                active.publication = Some(BundleRecordingPublication::prepare_punch(
                    &active.area,
                    selected_bundle,
                    media_root,
                )?);
            }
            confirmed_recording_publication(&mut active.publication, selected_bundle, media_root)?;
            close_recording_for_commit(session, session_id)?;
            // Opening/closing Project session can dispatch host notifications.
            // Recheck the previously selected root before adopting its media.
            let publication = confirmed_recording_publication(
                &mut active.publication,
                selected_bundle,
                media_root,
            )?;
            let revision_before = session.revision();
            let result = commit_punch_session_with_publication(
                session.controller_mut(),
                &active.area,
                publication,
                media_root,
            );
            if session.revision() != revision_before {
                session.notify_committed_change();
            }
            result.map_err(RecorderError::Commit)
        })();
        if !session
            .project()
            .recording
            .applied_commits
            .contains_key(&session_id)
        {
            active.publication = None;
        }
        if result.as_ref().is_ok_and(|report| {
            matches!(
                report.outcome,
                CommitOutcome::Applied { .. } | CommitOutcome::AlreadyApplied
            )
        }) {
            self.punch = None;
        }
        result
    }
}

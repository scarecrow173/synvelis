//! `NativeOnly` batch publication and one atomic Project adoption. The exact
//! selected staging set is checked before publishing its complete sources.

use std::{fmt, path::Path};

use synvelis_library::CanonicalPublication;
use synvelis_project::{
    Command, Error, ProjectController, ProjectRevision, RecordingSessionId,
    native_recording_data::{
        NativeRecording, NativeRecordingObservation, NativeRecordingStatus, RegisterNativeRecording,
    },
};
use synvelis_recording::{
    StagingArea,
    native::{NativeCaptureError, NativeCaptureReceipt, NativeCaptureStatus, inspect_native},
    native_batch::{NativeBatchManifest, NativeBatchStream},
};

use crate::{
    blob::open_blob_verified,
    error::ResolveError,
    publish::{PublishError, publish_recorded},
};

/// Failure preserves all original raw media and leaves Project state unchanged.
#[derive(Debug)]
pub enum NativeBatchError {
    /// Staging and journal verification failure.
    Capture(NativeCaptureError),
    /// Canonical publication or reuse failed.
    Publish(PublishError),
    /// Project refused the atomic registration.
    Project(Error),
    /// Existing blob could not be verified on retry.
    Resolve(ResolveError),
    /// Selected identities, stage or publication do not agree.
    Conflict(&'static str),
}

impl fmt::Display for NativeBatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Capture(e) => write!(f, "{e}"),
            Self::Publish(e) => write!(f, "{e}"),
            Self::Project(e) => write!(f, "{e}"),
            Self::Resolve(e) => write!(f, "{e}"),
            Self::Conflict(e) => f.write_str(e),
        }
    }
}
impl std::error::Error for NativeBatchError {}

/// Atomic native batch commit result, including stable source/receipt IDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeBatchCommit {
    /// Actual current project revision after this call.
    pub revision: ProjectRevision,
    /// A previously adopted selection was observed; no new revision or IDs.
    pub already_applied: bool,
    /// Persisted native stream and source identities.
    pub recording: NativeRecording,
}

fn selection_matches(stream: &NativeBatchStream, observation: &NativeRecordingObservation) -> bool {
    stream.stream_index == observation.stream_index
        && stream.stream_id == observation.stream_id
        && stream.lane_id == observation.lane_id
        && stream.clock.epoch == observation.clock_epoch
        && stream.clock.domain == observation.domain
        && stream.sample_rate == observation.sample_rate
        && stream.clock.input_channels == observation.input_channels
        && stream.clock.input_speaker_mask == observation.input_speaker_mask
        && stream.clock.channel_map == observation.channel_map
        && stream.clock.max_frames == observation.max_frames
}

fn observation(
    stream: &NativeBatchStream,
    receipt: &NativeCaptureReceipt,
    digest: Option<String>,
) -> Result<NativeRecordingObservation, NativeBatchError> {
    let status = match receipt.status {
        NativeCaptureStatus::Complete if receipt.finalized.channels > 2 => {
            NativeRecordingStatus::UnsupportedCanonicalFormat
        }
        NativeCaptureStatus::Complete => NativeRecordingStatus::Complete,
        NativeCaptureStatus::RecoverablePrefix => NativeRecordingStatus::RecoverablePrefix,
        NativeCaptureStatus::Empty => NativeRecordingStatus::Empty,
    };
    Ok(NativeRecordingObservation {
        stream_index: stream.stream_index,
        stream_id: stream.stream_id,
        lane_id: stream.lane_id,
        clock_epoch: receipt.clock.epoch,
        domain: receipt.clock.domain,
        sample_rate: receipt.finalized.sample_rate,
        input_channels: receipt.clock.input_channels,
        input_speaker_mask: receipt.clock.input_speaker_mask,
        channel_map: receipt.clock.channel_map.clone(),
        max_frames: receipt.clock.max_frames,
        frames: receipt.finalized.source_frames,
        first_input_frame: receipt.first_input_frame,
        end_input_frame: receipt.end_input_frame,
        raw_sha256: receipt
            .finalized
            .verified_sha256
            .clone()
            .ok_or(NativeBatchError::Conflict("native raw digest missing"))?,
        fault_bits: receipt.fault_bits,
        status,
        canonical_sha256: digest,
    })
}

fn publish_one(
    area: &StagingArea,
    receipt: &NativeCaptureReceipt,
    session: RecordingSessionId,
    media_root: &Path,
) -> Result<(CanonicalPublication, String), NativeBatchError> {
    let (publication, report) =
        publish_recorded(area, media_root).map_err(NativeBatchError::Publish)?;
    let mut completed = report.published.iter().chain(&report.reused);
    let stream = completed.next().ok_or(NativeBatchError::Conflict(
        "native canonical stream not published",
    ))?;
    if completed.next().is_some()
        || !report.skipped.is_empty()
        || stream.stream_index != receipt.finalized.stream_index
        || stream.source_frames != receipt.finalized.source_frames
        || stream.raw_digest != receipt.finalized.digest
        || !publication.covers_media_root(media_root)
        || !publication.covers_recorded_media(
            session,
            &area.session_dir,
            [(
                stream.stream_index,
                stream.digest.as_str(),
                Some(stream.raw_digest.as_str()),
            )],
        )
        || inspect_native(area).map_err(NativeBatchError::Capture)? != *receipt
    {
        return Err(NativeBatchError::Conflict(
            "native publication does not cover selected verified media",
        ));
    }
    Ok((publication, stream.digest.clone()))
}

fn verify_replayed_batch(
    manifest: &NativeBatchManifest,
    areas: &[StagingArea],
    recording: &NativeRecording,
    media_root: &Path,
) -> Result<(), NativeBatchError> {
    if recording.streams.len() != manifest.streams.len()
        || !manifest
            .streams
            .iter()
            .zip(&recording.streams)
            .all(|(selected, stream)| selection_matches(selected, &stream.observation))
    {
        return Err(NativeBatchError::Conflict(
            "native batch retry selection mismatch",
        ));
    }
    // The Project registry is authoritative for an applied transaction,
    // including a lost finalized sidecar; verify the actual canonical media
    // in the selected root and do not reserve new identities.
    for ((selected, area), stream) in manifest.streams.iter().zip(areas).zip(&recording.streams) {
        // If the finalized observation still exists, require exact raw
        // and selection agreement. Only the ordinary lost-sidecar case
        // relies on the already-applied Project receipt.
        match std::fs::metadata(area.finalized_path(selected.stream_index)) {
            Ok(_) => {
                let receipt = inspect_native(area).map_err(NativeBatchError::Capture)?;
                if observation(
                    selected,
                    &receipt,
                    stream.observation.canonical_sha256.clone(),
                )? != stream.observation
                {
                    return Err(NativeBatchError::Conflict(
                        "native replay observation differs from applied commit",
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(NativeBatchError::Capture(NativeCaptureError::Io(error))),
        }
        if let Some(digest) = &stream.observation.canonical_sha256 {
            open_blob_verified(media_root, digest).map_err(NativeBatchError::Resolve)?;
        }
    }
    Ok(())
}

/// Adopt a quiesced native batch into the explicitly selected media root.
/// Each independently verified complete Mono/Stereo stream is published under
/// a live writer lease. Unavailable/partial streams remain unplaced receipts,
/// never silently replaced. The caller must use the selected Project's root;
/// this library operation does not claim knowledge of an external App's bundle.
/// # Errors
/// Foreign/incomplete selection, unavailable finalization, inconsistent raw or
/// canonical media, or Project transaction rejection. Raw bytes are preserved.
pub fn adopt_native_batch(
    controller: &mut ProjectController,
    staging_root: &Path,
    session: RecordingSessionId,
    media_root: &Path,
) -> Result<NativeBatchCommit, NativeBatchError> {
    let manifest =
        NativeBatchManifest::load(staging_root, session).map_err(NativeBatchError::Capture)?;
    adopt_native_batch_with_root_check(controller, staging_root, &manifest, media_root, |_, _| {
        Ok(())
    })
}

/// Native adoption with the caller's independently selected immutable batch
/// and bundle authority. Do not replace a retained selection with a fresh
/// stage lookup by session name.
/// The callback receives the root lease (acquired before any publication)
/// and whether a canonical SHA-256 namespace is required. It is invoked
/// before Project mutation and for an already-applied retry. Every actual
/// publication lease remains live through the callback and transaction.
/// # Errors
/// The usual native adoption refusals, or root authority refusal.
pub fn adopt_native_batch_with_root_check(
    controller: &mut ProjectController,
    staging_root: &Path,
    manifest: &NativeBatchManifest,
    media_root: &Path,
    mut confirm_root: impl FnMut(&CanonicalPublication, bool) -> Result<(), NativeBatchError>,
) -> Result<NativeBatchCommit, NativeBatchError> {
    let session = manifest.session_id;
    if manifest.project_id != controller.live().project_id {
        return Err(NativeBatchError::Conflict(
            "native batch belongs to another project",
        ));
    }
    let areas = manifest
        .areas(staging_root)
        .map_err(NativeBatchError::Capture)?;
    let root_lease = CanonicalPublication::acquire(media_root)
        .map_err(|error| NativeBatchError::Capture(NativeCaptureError::Io(error)))?;
    if let Some(recording) = controller.live().recording.native_recordings.get(&session) {
        verify_replayed_batch(manifest, &areas, recording, media_root)?;
        if !root_lease.covers_media_root(media_root) {
            return Err(NativeBatchError::Conflict(
                "native retry media root changed",
            ));
        }
        let requires_sha = recording
            .streams
            .iter()
            .any(|stream| stream.observation.canonical_sha256.is_some());
        confirm_root(&root_lease, requires_sha)?;
        return Ok(NativeBatchCommit {
            revision: controller.live_revision(),
            already_applied: true,
            recording: recording.clone(),
        });
    }
    let receipts = areas
        .iter()
        .map(inspect_native)
        .collect::<Result<Vec<_>, _>>()
        .map_err(NativeBatchError::Capture)?;
    let mut publications = Vec::new();
    let mut observations = Vec::with_capacity(receipts.len());
    for ((selected, area), receipt) in manifest.streams.iter().zip(&areas).zip(&receipts) {
        let digest =
            if receipt.status == NativeCaptureStatus::Complete && receipt.finalized.channels <= 2 {
                let (publication, digest) = publish_one(area, receipt, session, media_root)?;
                publications.push(publication);
                Some(digest)
            } else {
                None
            };
        let observed = observation(selected, receipt, digest)?;
        if !selection_matches(selected, &observed) {
            return Err(NativeBatchError::Conflict(
                "native recorded stream selection changed",
            ));
        }
        observations.push(observed);
    }
    // Hold all publication leases until the one atomic Project mutation is
    // accepted. Raw/partial/unsupported input is represented independently.
    if !root_lease.covers_media_root(media_root) {
        return Err(NativeBatchError::Conflict(
            "native adoption media root changed",
        ));
    }
    confirm_root(&root_lease, !publications.is_empty())?;
    let revision = controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op: RegisterNativeRecording {
                project_id: manifest.project_id,
                session_id: session,
                observations,
            },
        })
        .map_err(NativeBatchError::Project)?;
    let recording = controller
        .live()
        .recording
        .native_recordings
        .get(&session)
        .ok_or(NativeBatchError::Conflict(
            "native transaction receipt missing",
        ))?
        .clone();
    drop(publications);
    Ok(NativeBatchCommit {
        revision,
        already_applied: false,
        recording,
    })
}

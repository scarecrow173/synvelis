//! Explicit offline conversion of two independently adopted Native sources,
//! through the same writer lease, verified derived-WAV publisher, and
//! Project transaction used by the product. No implicit clock alignment.
use std::path::Path;

use ruviform_audio::clock_sync::FitMethod;
use ruviform_media_core::{
    ClockEvidence, ClockRateModel, ClockRelation, RelationFloor, SyncDegradationPolicy,
};
use ruviform_media_io::DerivedTransform;
use sha2::{Digest as _, Sha256};
use synvelis_library::CanonicalPublication;
use synvelis_project::{
    Command, LaneId, Project, ProjectController, ProjectId, ProjectRevision, RecordingSessionId,
    native_derivation_data::{
        ClockFrameInterval, NativeClockDerivation, NativeDerivationBudget, NativeDerivedRecording,
        NativeFitMethod, NativeMeasuredFit, NativeMeasurementPair, NativeMeasurementSource,
        RegisterNativeClockDerivation,
    },
};
use synvelis_recording::{StagingArea, native::inspect_native, native_batch::NativeBatchManifest};

use crate::{
    native_clock_sync::{
        NativeClockSource, OfflineClockDerived, OfflineClockError, OfflineClockRequest,
        derive_native_stages,
    },
    open_blob_verified,
    proxy::publish_f32_with_speaker_mask,
};

/// The explicit finite selection. Backend measurement epochs and paired
/// observations must be supplied, never inferred from a Native capture ID.
pub struct NativeDerivationPrepare<'a> {
    /// Root holding the selected actual native stages.
    pub staging_root: &'a Path,
    /// Exact selected original native batch.
    pub source_session: RecordingSessionId,
    /// Exact selected native reference batch (may be the same batch).
    pub reference_session: RecordingSessionId,
    /// Independently selected bundle media root.
    pub media_root: &'a Path,
    /// Native identities, explicit consent, measured pairs and limits.
    pub conversion: &'a OfflineClockRequest<'a>,
    /// Explicit destination audio lane.
    pub destination_lane: LaneId,
    /// Explicit Project frame anchor at the reference rate, not device time.
    pub project_anchor_frame: i64,
}

/// A prepared verified derivative with the same non-cloneable lease held
/// continuously from before publication through the Project commit.
pub struct PreparedNativeDerivation {
    project_id: ProjectId,
    expected_revision: ProjectRevision,
    receipt: NativeClockDerivation,
    publication: CanonicalPublication,
}

impl PreparedNativeDerivation {
    /// Immutable measured conversion receipt and separate output identity.
    #[must_use]
    pub fn receipt(&self) -> &NativeClockDerivation {
        &self.receipt
    }
}

/// Outcome of the one explicit Project transaction (or exact retry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeDerivationCommit {
    /// Actual Project revision after the operation.
    pub revision: ProjectRevision,
    /// Persisted original/derived provenance and distinct new identity.
    pub recording: NativeDerivedRecording,
    /// True only when the same complete receipt was already adopted.
    pub already_applied: bool,
}

/// Refusal never changes the live Project or replaces a Native original.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeDerivationError {
    /// No explicit consent, or the caller did not supply an admitted
    /// estimated fail-stop measurement policy.
    ConsentOrPolicy,
    /// Selected original stage, Project, measurement, fit or root disagree.
    Identity,
    /// Cooperative cancellation.
    Cancelled,
    /// Measured alignment failed, preserving the actual conversion verdict.
    Conversion(OfflineClockError),
    /// Retained native stage/selection could not be opened.
    Stage(String),
    /// Separate canonical media could not be published or re-verified.
    Media(String),
    /// The product transaction was refused or stale.
    Project(String),
}

impl std::fmt::Display for NativeDerivationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "native measured derivation: {self:?}")
    }
}
impl std::error::Error for NativeDerivationError {}

fn project_error(e: impl std::fmt::Display) -> NativeDerivationError {
    NativeDerivationError::Project(e.to_string())
}
fn media_error(e: impl std::fmt::Display) -> NativeDerivationError {
    NativeDerivationError::Media(e.to_string())
}
fn stage_error(e: impl std::fmt::Display) -> NativeDerivationError {
    NativeDerivationError::Stage(e.to_string())
}
fn check(cancel: &dyn Fn() -> bool) -> Result<(), NativeDerivationError> {
    if cancel() {
        Err(NativeDerivationError::Cancelled)
    } else {
        Ok(())
    }
}
fn frame_interval(range: &std::ops::Range<u64>) -> ClockFrameInterval {
    ClockFrameInterval {
        start: range.start,
        end: range.end,
    }
}

fn selected(
    project: &Project,
    staging: &Path,
    session: RecordingSessionId,
    identity: &NativeClockSource,
) -> Result<(NativeMeasurementSource, StagingArea), NativeDerivationError> {
    let row = project
        .recording
        .native_recordings
        .get(&session)
        .and_then(|batch| {
            batch
                .streams
                .iter()
                .find(|s| s.observation.stream_id == identity.stream_id)
        })
        .ok_or(NativeDerivationError::Identity)?;
    let observed = &row.observation;
    let source = NativeMeasurementSource {
        session_id: session,
        stream_id: identity.stream_id,
        source_id: row.source_id.ok_or(NativeDerivationError::Identity)?,
        capture_epoch: identity.capture_epoch,
        backend_epoch: identity
            .reported
            .epoch
            .ok_or(NativeDerivationError::Identity)?
            .get(),
        domain: identity.reported.domain.get(),
        sample_rate: identity.reported.format.sample_rate.get(),
        speaker_mask: identity.reported.format.layout.speaker_mask().bits(),
        raw_sha256: observed.raw_sha256.clone(),
        canonical_sha256: observed
            .canonical_sha256
            .clone()
            .ok_or(NativeDerivationError::Identity)?,
        frames: frame_interval(&identity.frames),
    };
    source
        .validate_native_source(project)
        .map_err(project_error)?;
    let manifest = NativeBatchManifest::load(staging, session).map_err(stage_error)?;
    if manifest.project_id != project.project_id {
        return Err(NativeDerivationError::Identity);
    }
    let area = manifest
        .areas(staging)
        .map_err(stage_error)?
        .into_iter()
        .nth(usize::from(observed.stream_index))
        .ok_or(NativeDerivationError::Identity)?;
    let actual = inspect_native(&area).map_err(stage_error)?;
    if actual.clock.project_id != project.project_id
        || actual.finalized.session_id != session.to_tagged()
        || actual.finalized.capture_stream_id != identity.stream_id.to_tagged()
        || actual.clock.input_speaker_mask != Some(source.speaker_mask)
        || actual.finalized.verified_sha256.as_ref() != Some(&source.raw_sha256)
    {
        return Err(NativeDerivationError::Identity);
    }
    Ok((source, area))
}

fn measured_fit(result: &OfflineClockDerived) -> Result<NativeMeasuredFit, NativeDerivationError> {
    let ClockRelation::Estimated {
        model:
            ClockRateModel::Tracked {
                offset_ticks,
                ratio_num,
                ratio_den,
                drift_ppm_num,
                drift_ppm_den,
                valid_from,
                valid_until,
            },
        error_budget,
        evidence:
            ClockEvidence::Measurement {
                observations,
                span_ticks,
            },
        ..
    } = result.calibration.relation
    else {
        return Err(NativeDerivationError::Identity);
    };
    let method = match result.calibration.method {
        FitMethod::Cumulative => NativeFitMethod::Cumulative,
        FitMethod::Batch => NativeFitMethod::Batch,
        FitMethod::Forget512 => NativeFitMethod::Forget512,
        FitMethod::Forget2048 => NativeFitMethod::Forget2048,
        _ => return Err(NativeDerivationError::Identity),
    };
    Ok(NativeMeasuredFit {
        offset_ticks: i64::try_from(offset_ticks).map_err(|_| NativeDerivationError::Identity)?,
        ratio_num,
        ratio_den,
        drift_ppm_num,
        drift_ppm_den,
        valid: ClockFrameInterval {
            start: valid_from,
            end: valid_until,
        },
        observations,
        observation_span: span_ticks,
        residual_bits: result.calibration.max_error_frames.to_bits(),
        error_frames: error_budget,
        method,
    })
}

fn verified_recipe(result: &OfflineClockDerived) -> Result<String, NativeDerivationError> {
    let provenance = &result.rf_provenance;
    let [DerivedTransform::RateConvert { params_id }] = provenance.transforms.as_slice() else {
        return Err(NativeDerivationError::Identity);
    };
    if !result.degradations.is_empty()
        || provenance.clock_relation != result.calibration.relation
        || provenance.error_budget != measured_fit(result)?.error_frames
        || provenance.sources.as_slice() != std::slice::from_ref(&result.source.reported)
        || *params_id
            != format!(
                "clock-v1:{}..{}:target={}:step={}/{}:sv-native-offline-clock/1:sinc64:phase=0:nearest-even-anchor:f32",
                result.source_interval.start,
                result.source_interval.end,
                result.target_interval.start,
                result.input_step.0,
                result.input_step.1,
            )
    {
        return Err(NativeDerivationError::Identity);
    }
    Ok(params_id.clone())
}

fn pcm_digest(result: &OfflineClockDerived) -> String {
    let mut sha = Sha256::new();
    for i in 0..result.pcm[0].len() {
        for plane in &result.pcm {
            sha.update(plane[i].to_le_bytes());
        }
    }
    format!("sha256:{:x}", sha.finalize())
}

fn verify_media(
    root: &Path,
    source: &NativeMeasurementSource,
) -> Result<(), NativeDerivationError> {
    open_blob_verified(root, &source.canonical_sha256).map_err(media_error)?;
    Ok(())
}

fn receipt_for(
    request: &NativeDerivationPrepare<'_>,
    source: NativeMeasurementSource,
    reference: NativeMeasurementSource,
    result: &OfflineClockDerived,
    fit: NativeMeasuredFit,
    recipe: String,
    canonical_digest: String,
) -> Result<NativeClockDerivation, NativeDerivationError> {
    let conversion = request.conversion;
    let RelationFloor::EstimatedWithin { max_error_frames } = conversion.sync.required_relation
    else {
        return Err(NativeDerivationError::ConsentOrPolicy);
    };
    Ok(NativeClockDerivation {
        source,
        reference,
        pairs: result
            .pairs
            .iter()
            .map(|pair| NativeMeasurementPair {
                source_frame: pair.source_frame,
                target_frame: pair.target_frame,
                source_backend_epoch: pair.source_backend_epoch.get(),
                target_backend_epoch: pair.target_backend_epoch.get(),
            })
            .collect(),
        fit,
        input: frame_interval(&result.source_interval),
        output: frame_interval(&result.target_interval),
        input_step: result.input_step,
        grid_error_frames: result.placement_error_frames,
        budget: NativeDerivationBudget {
            required_error_frames: max_error_frames,
            max_drift_ppm: conversion.sync.budget.max_drift_ppm,
            max_latency_frames: conversion.sync.budget.max_latency_frames,
            max_buffer_frames: conversion.sync.budget.max_buffer_frames,
            max_relation_error_frames: conversion.sync.budget.max_error_frames,
            max_fit_error_frames: conversion.fit_error_frames,
            max_grid_error_frames: conversion.max_placement_error_frames,
            max_source_frames: conversion.max_source_frames,
            max_output_frames: conversion.max_output_frames,
            chunk_frames: u64::try_from(conversion.chunk_frames)
                .map_err(|_| NativeDerivationError::Identity)?,
            reported_latency_frames: result.reported_latency_frames,
            reserved_target_frames: result.reserved_target_frames,
        },
        recipe,
        derived_pcm_sha256: pcm_digest(result),
        derived_canonical_sha256: canonical_digest,
        destination_lane: request.destination_lane,
        project_anchor_frame: request.project_anchor_frame,
    })
}

/// Prepare explicit measured, bounded offline PCM and publish it separately.
/// The reference clock does not imply any Project origin. Invalid raw media,
/// missing reference evidence or absent consent cannot generate a derivative.
/// # Errors
/// Refused original selection/evidence/consent/resources, capture/codec or
/// storage failure. A separately published immutable blob can remain
/// unreferenced if a subsequent commit is refused; normal GC rules apply.
pub fn prepare_native_derivation(
    controller: &ProjectController,
    request: &NativeDerivationPrepare<'_>,
    cancel: &dyn Fn() -> bool,
) -> Result<PreparedNativeDerivation, NativeDerivationError> {
    let conversion = request.conversion;
    if !matches!(
        conversion.sync.required_relation,
        RelationFloor::EstimatedWithin { .. }
    ) || !conversion.consent
        || conversion.sync.on_degrade != SyncDegradationPolicy::FailStop
    {
        return Err(NativeDerivationError::ConsentOrPolicy);
    }
    check(cancel)?;
    let project = controller.live();
    let lane = project
        .lanes
        .get(&request.destination_lane)
        .ok_or(NativeDerivationError::Identity)?;
    if !project
        .tracks
        .get(&lane.track_id)
        .is_some_and(|t| t.lane_ids.contains(&request.destination_lane))
        || project.frozen_tracks.contains_key(&lane.track_id)
    {
        return Err(NativeDerivationError::Identity);
    }
    let (source, source_stage) = selected(
        project,
        request.staging_root,
        request.source_session,
        conversion.source,
    )?;
    let (reference, reference_stage) = selected(
        project,
        request.staging_root,
        request.reference_session,
        conversion.target,
    )?;
    if source.raw_sha256 != conversion.expected_raw_sha256 {
        return Err(NativeDerivationError::Identity);
    }
    let publication = CanonicalPublication::acquire(request.media_root).map_err(media_error)?;
    verify_media(publication.media_root(), &source)?;
    verify_media(publication.media_root(), &reference)?;
    let result = derive_native_stages(&source_stage, &reference_stage, conversion)
        .map_err(NativeDerivationError::Conversion)?;
    check(cancel)?;
    if result.raw_sha256 != source.raw_sha256
        || result.target_raw_sha256.as_ref() != Some(&reference.raw_sha256)
    {
        return Err(NativeDerivationError::Identity);
    }
    let fit = measured_fit(&result)?;
    let recipe = verified_recipe(&result)?;
    let output = frame_interval(&result.target_interval);
    let frame_count = output.end - output.start;
    let frames = i64::try_from(frame_count).map_err(|_| NativeDerivationError::Identity)?;
    let _ = request
        .project_anchor_frame
        .checked_add(frames)
        .ok_or(NativeDerivationError::Identity)?;
    let _ = synvelis_project::MediaTimeValue::new(
        request.project_anchor_frame,
        1,
        reference.sample_rate,
    )
    .map_err(project_error)?;
    let _ = synvelis_project::MediaDuration::new(frames, 1, reference.sample_rate)
        .map_err(project_error)?;
    // Reuse the actual bounded, decode-readback verified F32 WAV publisher
    // shared with offline rate/stretch. Raw stages are never its destination.
    let blob = publish_f32_with_speaker_mask(
        publication.media_root(),
        reference.sample_rate,
        &result.pcm,
        result.source.reported.format.layout.speaker_mask(),
        cancel,
    )
    .map_err(|e| NativeDerivationError::Media(format!("{e:?}")))?;
    if blob.frames != frame_count
        || blob.rate != reference.sample_rate
        || u32::from(blob.channels) != source.speaker_mask.count_ones()
    {
        return Err(NativeDerivationError::Identity);
    }
    let receipt = receipt_for(
        request,
        source,
        reference,
        &result,
        fit,
        recipe,
        blob.digest,
    )?;
    receipt.validate(project).map_err(project_error)?;
    check(cancel)?;
    Ok(PreparedNativeDerivation {
        project_id: project.project_id,
        expected_revision: controller.live_revision(),
        receipt,
        publication,
    })
}

/// Adopt the independently selected prepared conversion as a new Source and
/// one absolute Clip, in a single expected-revision Project transaction.
/// Retrying the same exact receipt verifies media again without a new edit.
/// # Errors
/// Different selected root/Project/revision/original media, missing derived
/// artifact, or a Project invariant rejected the operation.
pub fn commit_native_derivation(
    controller: &mut ProjectController,
    expected_media_root: &Path,
    prepared: &PreparedNativeDerivation,
) -> Result<NativeDerivationCommit, NativeDerivationError> {
    commit_native_derivation_with_root_check(controller, expected_media_root, prepared, |_| Ok(()))
}

/// The product App may additionally prove its independently selected bundle
/// and media directory identities immediately before the actual adoption.
/// The callback borrows the same publish-time lease and cannot consume it.
/// # Errors
/// Same as [`commit_native_derivation`] or the selected root authority's
/// refusal. The Project is unchanged if the callback refuses.
pub fn commit_native_derivation_with_root_check(
    controller: &mut ProjectController,
    expected_media_root: &Path,
    prepared: &PreparedNativeDerivation,
    check_root: impl FnOnce(&CanonicalPublication) -> Result<(), NativeDerivationError>,
) -> Result<NativeDerivationCommit, NativeDerivationError> {
    if !prepared.publication.covers_media_root(expected_media_root)
        || prepared.project_id != controller.live().project_id
    {
        return Err(NativeDerivationError::Identity);
    }
    let root = prepared.publication.media_root();
    let receipt = &prepared.receipt;
    // Original canonical media and separate derivative must all still exist.
    verify_media(root, &receipt.source)?;
    verify_media(root, &receipt.reference)?;
    open_blob_verified(root, &receipt.derived_canonical_sha256).map_err(media_error)?;
    check_root(&prepared.publication)?;
    let digest = receipt.provenance_digest().map_err(project_error)?;
    if let Some(row) = controller
        .live()
        .recording
        .native_derivations
        .values()
        .find(|row| row.provenance_sha256 == digest)
    {
        receipt
            .source
            .validate_native_source(controller.live())
            .map_err(project_error)?;
        receipt
            .reference
            .validate_native_source(controller.live())
            .map_err(project_error)?;
        return Ok(NativeDerivationCommit {
            revision: controller.live_revision(),
            recording: row.clone(),
            already_applied: true,
        });
    }
    let revision = controller
        .apply(Command {
            expected_revision: prepared.expected_revision,
            op: RegisterNativeClockDerivation {
                derivation: receipt.clone(),
            },
        })
        .map_err(project_error)?;
    let recording = controller
        .live()
        .recording
        .native_derivations
        .values()
        .find(|row| row.provenance_sha256 == digest)
        .ok_or(NativeDerivationError::Identity)?
        .clone();
    Ok(NativeDerivationCommit {
        revision,
        recording,
        already_applied: false,
    })
}

//! Non-RT, explicitly admitted measured native-clock conversion. A local
//! capture lifetime is not a backend-reported epoch. Native sample buffers
//! are borrowed read-only; no alignment is inferred from nominal rates.

use ruviform_audio::clock_sync::{
    Admission, BlockObservation, ClockCalibration, ClockPair, SyncGate, SyncStop, calibrate,
};
use ruviform_audio_core::SampleFormat;
use ruviform_media_core::{
    ClockDomainId, ClockEpochId as MeasurementEpoch, ClockGap, ClockRateModel, ClockRelation,
    ClockSyncRequest, DegradationKind,
};
use ruviform_media_io::DerivedStreamProvenance;
/// RF-reported stream identity types used by the native-clock request.
pub use ruviform_media_io::{StreamDirection, StreamRef};
use ruviform_numeric::resample::{RatioSpan, VariableResampler};
use sha2::{Digest as _, Sha256};
use std::{fmt, fs::File, io::Read, ops::Range};
use synvelis_project::{CaptureStreamId, ClockEpochId};
use synvelis_recording::{
    StagingArea,
    native::{NativeCaptureReceipt, NativeCaptureStatus, inspect_native},
};

/// A native stream's verified identity and local frame extent. Backend epoch
/// stays optional in the RF value; local capture identity is separate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeClockSource {
    /// Stable capture stream identity.
    pub stream_id: CaptureStreamId,
    /// Product-assigned capture lifetime (not an RF backend epoch).
    pub capture_epoch: ClockEpochId,
    /// Actual backend-reported device/format/domain/optional epoch facts.
    pub reported: StreamRef,
    /// Exact device-frame extent for the retained stream.
    pub frames: Range<u64>,
}

/// One independently observed correspondence. Both capture lifetimes are
/// recorded so a mixed or restarted source/target cannot be fitted.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MeasuredClockPair {
    /// Source capture-lifetime identity.
    pub source_epoch: ClockEpochId,
    /// Target capture-lifetime identity.
    pub target_epoch: ClockEpochId,
    /// Reported source backend epoch at the observation.
    pub source_backend_epoch: MeasurementEpoch,
    /// Reported target backend epoch at the observation.
    pub target_backend_epoch: MeasurementEpoch,
    /// Actually corresponding source position.
    pub source_frame: u64,
    /// Actually corresponding target position.
    pub target_frame: u64,
}

/// Explicit finite conversion request, with caller-supplied measurement
/// evidence. A request is not itself evidence that a backend can measure it.
pub struct OfflineClockRequest<'a> {
    /// Verified original source and primary reference clock.
    pub source: &'a NativeClockSource,
    /// Explicit target stream; its format supplies the target rate.
    pub target: &'a NativeClockSource,
    /// Requested measured source subinterval (half open).
    pub interval: Range<u64>,
    /// Independently established corresponding frame pairs in one interval.
    pub pairs: &'a [MeasuredClockPair],
    /// Source backend epoch of the independently measured interval. The
    /// finite engine requires actual reported source/target epochs; local
    /// capture identities must never be substituted here.
    pub measurement_epoch: MeasurementEpoch,
    /// External discontinuity evidence; any gap prevents conversion.
    pub gap: Option<ClockGap>,
    /// Measured/reported capture path latency, in target frame units.
    pub latency_frames: Option<u64>,
    /// Explicit selection to derive separate media. Default false rejects.
    pub consent: bool,
    /// Explicit RF quality/resource/consent policy for the relation.
    pub sync: ClockSyncRequest,
    /// Maximum fit residual used to admit the independently measured pairs.
    pub fit_error_frames: u32,
    /// Maximum output-grid error (includes initial anchor quantization).
    pub max_placement_error_frames: u64,
    /// Explicit maximum native input read/allocation per channel.
    pub max_source_frames: u64,
    /// Explicit maximum output allocation per channel.
    pub max_output_frames: u64,
    /// Bounded converter input chunk in native frames (not an RT callback).
    pub chunk_frames: usize,
    /// Strong raw hash of the entire verified original interleaved F32LE PCM.
    pub expected_raw_sha256: &'a str,
}

/// Refusal preserves the original PCM and never returns an admitted suffix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OfflineClockError {
    /// Explicit opt-in was not provided.
    NoConsent,
    /// Unknown/mismatched domain, epoch, format, span or observation.
    Identity,
    /// A discontinuity was observed.
    Gap,
    /// Native bytes differ from the verified original.
    RawDigest,
    /// RF calibration did not establish a relation within the requested fit.
    Calibration,
    /// Gate refused or only admitted a partial interval.
    Gate(SyncStop),
    /// Coverage expired or did not admit the entire requested interval.
    Coverage,
    /// No valid derived relation/ratio; integer representation rejected.
    Ratio,
    /// Output geometry or memory/resource bound rejected.
    Budget,
    /// The actual grid/anchor errors exceed the separate caller bound.
    PlacementError,
    /// Existing numeric converter rejected the plan/PCM/output.
    Numeric(String),
    /// Native stage or raw file verification/read failed.
    Media(String),
}

impl fmt::Display for OfflineClockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "offline native clock conversion: {self:?}")
    }
}
impl std::error::Error for OfflineClockError {}

/// Separate derived PCM and complete finite conversion evidence.
pub struct OfflineClockDerived {
    /// Converted planar F32 PCM with the original channel order.
    pub pcm: Vec<Vec<f32>>,
    /// Original verified raw identity; native source is not mutated.
    pub raw_sha256: String,
    /// The actual reference stage's raw hash if both media stages were opened.
    pub target_raw_sha256: Option<String>,
    /// Measured source and target capture identities and coordinates.
    pub source: NativeClockSource,
    /// Selected primary reference stream.
    pub target: NativeClockSource,
    /// Requested and wholly admitted source interval.
    pub source_interval: Range<u64>,
    /// Exact output target grid interval (nearest-even initial RF anchor).
    pub target_interval: Range<u64>,
    /// Exact input step numerator/denominator from RF gate.
    pub input_step: (u64, u64),
    /// RF fit and original observed residual bound.
    pub calibration: ClockCalibration,
    /// Measurement points supplied by caller (not synthesized by the processor).
    pub pairs: Vec<MeasuredClockPair>,
    /// Observed worst grid residual across pairs in the admitted interval.
    pub placement_error_frames: u64,
    /// RF gate budget and measured latency/degradation decision.
    pub sync: ClockSyncRequest,
    /// Explicit observed latency in target frames; RF gate includes a
    /// conservative additional 64 target-frame resampler lookahead reserve.
    pub reported_latency_frames: u64,
    /// Reserved target frame capacity for admission.
    pub reserved_target_frames: u64,
    /// Explicitly admitted below-floor quality deviations, if any.
    pub degradations: Vec<DegradationKind>,
    /// RF provenance from the actual reported source backend epoch. Product
    /// capture identity above remains distinct.
    pub rf_provenance: DerivedStreamProvenance,
}

fn raw_sha256(pcm: &[Vec<f32>]) -> String {
    let mut sha = Sha256::new();
    for i in 0..pcm[0].len() {
        for channel in pcm {
            sha.update(channel[i].to_le_bytes());
        }
    }
    format!("sha256:{:x}", sha.finalize())
}

fn validate_request(
    request: &OfflineClockRequest<'_>,
    pcm: &[Vec<f32>],
) -> Result<Vec<ClockPair>, OfflineClockError> {
    if !request.consent {
        return Err(OfflineClockError::NoConsent);
    }
    if request.gap.is_some() {
        return Err(OfflineClockError::Gap);
    }
    let source = request.source;
    let target = request.target;
    if source.reported.domain == ClockDomainId::UNKNOWN
        || target.reported.domain == ClockDomainId::UNKNOWN
        || source.reported.domain == target.reported.domain
        || source.reported.epoch != Some(request.measurement_epoch)
        || target.reported.epoch.is_none()
        || source.stream_id == target.stream_id
        || source.capture_epoch == target.capture_epoch
        || source.reported.direction != StreamDirection::Input
        || target.reported.direction != StreamDirection::Input
        || source.reported.format.sample_format != SampleFormat::F32
        || target.reported.format.sample_format != SampleFormat::F32
        || source.frames.is_empty()
        || target.frames.is_empty()
        || request.interval.is_empty()
        || request.interval.start < source.frames.start
        || request.interval.end > source.frames.end
        || pcm.is_empty()
        || pcm.len() > 2
        || pcm.len() != usize::try_from(source.reported.format.layout.channels()).unwrap_or(0)
        || pcm.iter().any(|channel| {
            u64::try_from(channel.len()).ok() != Some(source.frames.end - source.frames.start)
        })
    {
        return Err(OfflineClockError::Identity);
    }
    if source.frames.end - source.frames.start > request.max_source_frames
        || request.chunk_frames == 0
        || request.chunk_frames > 1 << 20
        || request.max_output_frames == 0
        || request.pairs.len() < 4
    {
        return Err(OfflineClockError::Budget);
    }
    if request.pairs.iter().any(|pair| {
        pair.source_epoch != source.capture_epoch
            || pair.target_epoch != target.capture_epoch
            || Some(pair.source_backend_epoch) != source.reported.epoch
            || Some(pair.target_backend_epoch) != target.reported.epoch
            || !source.frames.contains(&pair.source_frame)
            || !target.frames.contains(&pair.target_frame)
    }) {
        return Err(OfflineClockError::Identity);
    }
    if request
        .pairs
        .first()
        .is_none_or(|p| p.source_frame > request.interval.start)
        || request
            .pairs
            .last()
            .is_none_or(|p| p.source_frame < request.interval.end - 1)
    {
        return Err(OfflineClockError::Coverage);
    }
    if raw_sha256(pcm) != request.expected_raw_sha256 {
        return Err(OfflineClockError::RawDigest);
    }
    Ok(request
        .pairs
        .iter()
        .map(|pair| ClockPair {
            source: pair.source_frame,
            target: pair.target_frame,
            epoch: request.measurement_epoch,
        })
        .collect())
}

#[derive(Clone, Copy)]
struct DerivedPlan {
    start: u64,
    frames: u64,
    step: (u64, u64),
}

struct AdmittedClock {
    plan: DerivedPlan,
    reserve: u64,
    degradations: Vec<DegradationKind>,
    provenance: DerivedStreamProvenance,
}

fn admit(
    request: &OfflineClockRequest<'_>,
    calibration: ClockCalibration,
) -> Result<AdmittedClock, OfflineClockError> {
    let ClockRelation::Estimated {
        model: model @ ClockRateModel::Tracked { .. },
        ..
    } = calibration.relation
    else {
        return Err(OfflineClockError::Ratio);
    };
    let first = u64::try_from(
        model
            .map_ticks(request.interval.start)
            .ok_or(OfflineClockError::Coverage)?,
    )
    .map_err(|_| OfflineClockError::Coverage)?;
    let last = u64::try_from(
        model
            .map_ticks(request.interval.end - 1)
            .ok_or(OfflineClockError::Coverage)?,
    )
    .map_err(|_| OfflineClockError::Coverage)?;
    // Reserve a conservative endpoint-inclusive target count. Rounding at
    // each endpoint can differ by one; supported converter steps [1/2,2]
    // require at most three additional target positions after the rounded delta.
    let reserve = last
        .checked_sub(first)
        .and_then(|n| n.checked_add(3))
        .ok_or(OfflineClockError::Budget)?;
    // RF converter's documented 32 native-frame right window: reserve 64
    // target frames across its admitted ratio range, without claiming a
    // measured physical device latency or exact observed algorithm delay.
    let latency = request
        .latency_frames
        .map(|n| n.checked_add(64).ok_or(OfflineClockError::Budget))
        .transpose()?;
    let mut gate = SyncGate::new(
        request.source.reported.domain,
        request.measurement_epoch,
        calibration.relation,
        request.sync.clone(),
        (),
    );
    let observation = BlockObservation {
        domain: request.source.reported.domain,
        epoch: request.measurement_epoch,
        ticks: request.interval.clone(),
        gap: request.gap,
        latency_frames: latency,
        buffered_frames: reserve,
    };
    let Admission::Derived(block) = gate.admit(&observation).map_err(OfflineClockError::Gate)?
    else {
        return Err(OfflineClockError::Ratio);
    };
    if block.ticks != request.interval {
        return Err(OfflineClockError::Coverage);
    }
    let (num, den) = block.input_step().ok_or(OfflineClockError::Ratio)?;
    let step = (
        u64::try_from(num).map_err(|_| OfflineClockError::Ratio)?,
        u64::try_from(den).map_err(|_| OfflineClockError::Ratio)?,
    );
    if num == 0
        || den == 0
        || num.checked_mul(2).is_none_or(|n| n < den)
        || den.checked_mul(2).is_none_or(|d| num > d)
    {
        return Err(OfflineClockError::Ratio);
    }
    let frames = u64::try_from(
        u128::from(request.interval.end - request.interval.start)
            .checked_mul(den)
            .ok_or(OfflineClockError::Budget)?
            .div_ceil(num),
    )
    .map_err(|_| OfflineClockError::Budget)?;
    let end = block
        .target_start
        .checked_add(frames)
        .ok_or(OfflineClockError::Budget)?;
    if frames == 0
        || frames > request.max_output_frames
        || frames > request.sync.budget.max_buffer_frames
        || frames > reserve
        || block.target_start < request.target.frames.start
        || end > request.target.frames.end
    {
        return Err(OfflineClockError::Budget);
    }
    let provenance = block
        .provenance(
            request.source.reported.clone(),
            "sv-native-offline-clock/1:sinc64:phase=0:nearest-even-anchor:f32",
        )
        .ok_or(OfflineClockError::Identity)?;
    Ok(AdmittedClock {
        plan: DerivedPlan {
            start: block.target_start,
            frames,
            step,
        },
        reserve,
        degradations: block.degradations.clone(),
        provenance,
    })
}

// The numeric converter's exact input step is the authority. Verify the
// resulting *anchored output grid* against the independently supplied pairs,
// not by comparing one RF prediction against itself.
fn placement_error(
    request: &OfflineClockRequest<'_>,
    plan: DerivedPlan,
) -> Result<u64, OfflineClockError> {
    let (num, den) = (u128::from(plan.step.0), u128::from(plan.step.1));
    let mut worst = 0u64;
    let mut observations = 0usize;
    for pair in request
        .pairs
        .iter()
        .filter(|pair| request.interval.contains(&pair.source_frame))
    {
        observations += 1;
        let scaled = u128::from(pair.source_frame - request.interval.start)
            .checked_mul(den)
            .ok_or(OfflineClockError::Budget)?;
        let q = scaled / num;
        let r = scaled % num;
        let rounded = q + u128::from(r > num - r || (r == num - r && q % 2 == 1));
        let actual = plan
            .start
            .checked_add(u64::try_from(rounded).map_err(|_| OfflineClockError::Budget)?)
            .ok_or(OfflineClockError::Budget)?;
        worst = worst.max(actual.abs_diff(pair.target_frame));
    }
    if observations < 2 {
        return Err(OfflineClockError::Coverage);
    }
    if worst > request.max_placement_error_frames {
        return Err(OfflineClockError::PlacementError);
    }
    Ok(worst)
}

fn convert(
    request: &OfflineClockRequest<'_>,
    plan: DerivedPlan,
    pcm: &[Vec<f32>],
) -> Result<Vec<Vec<f32>>, OfflineClockError> {
    let from = usize::try_from(request.interval.start - request.source.frames.start)
        .map_err(|_| OfflineClockError::Budget)?;
    let to = usize::try_from(request.interval.end - request.source.frames.start)
        .map_err(|_| OfflineClockError::Budget)?;
    let count = usize::try_from(plan.frames).map_err(|_| OfflineClockError::Budget)?;
    let mut resampler = VariableResampler::new(
        (0, 1),
        &[RatioSpan {
            output_end: plan.frames,
            input_num: plan.step.0,
            input_den: plan.step.1,
        }],
        request.chunk_frames,
        request.chunk_frames,
    )
    .map_err(|error| OfflineClockError::Numeric(error.to_string()))?;
    let mut input = Vec::new();
    input
        .try_reserve_exact(request.chunk_frames)
        .map_err(|_| OfflineClockError::Budget)?;
    let capacity = resampler.output_capacity();
    let mut scratch = Vec::new();
    scratch
        .try_reserve_exact(capacity)
        .map_err(|_| OfflineClockError::Budget)?;
    scratch.resize(capacity, 0.0);
    let mut derived = Vec::with_capacity(pcm.len());
    for channel in pcm {
        resampler.reset();
        let mut output = Vec::new();
        output
            .try_reserve_exact(count)
            .map_err(|_| OfflineClockError::Budget)?;
        for chunk in channel[from..to].chunks(request.chunk_frames) {
            input.clear();
            input.extend(chunk.iter().map(|&v| f64::from(v)));
            let n = resampler
                .push(&input, &mut scratch)
                .map_err(|error| OfflineClockError::Numeric(error.to_string()))?;
            append_f32(&mut output, &scratch[..n], count)?;
        }
        let n = resampler
            .finish(&mut scratch)
            .map_err(|error| OfflineClockError::Numeric(error.to_string()))?;
        append_f32(&mut output, &scratch[..n], count)?;
        if output.len() != count || resampler.output_len() != plan.frames {
            return Err(OfflineClockError::Ratio);
        }
        derived.push(output);
    }
    Ok(derived)
}

fn append_f32(
    output: &mut Vec<f32>,
    values: &[f64],
    count: usize,
) -> Result<(), OfflineClockError> {
    if output
        .len()
        .checked_add(values.len())
        .is_none_or(|n| n > count)
    {
        return Err(OfflineClockError::Budget);
    }
    for &value in values {
        if !value.is_finite() || value.abs() > f64::from(f32::MAX) {
            return Err(OfflineClockError::Numeric(
                "derived sample not representable as f32".into(),
            ));
        }
        // Derived output is explicitly F32, unlike the internal f64 RF math;
        // this conversion is finite/range checked and does not touch native PCM.
        #[allow(clippy::cast_possible_truncation)]
        let value = value as f32;
        output.push(value);
    }
    Ok(())
}

/// Convert only the wholly admitted, explicitly measured native interval.
/// Product callers must bind both source/target receipts and correspondence
/// evidence to actual selected capture lifetimes before calling this engine.
/// # Errors
/// Any missing consent/evidence, identity/coverage/gap/refused budget, raw
/// digest mismatch, unrepresentable phase or numeric failure. Native bytes
/// are read-only and no partial derived buffer is returned.
pub fn derive_offline_clock(
    request: &OfflineClockRequest<'_>,
    native_pcm: &[Vec<f32>],
) -> Result<OfflineClockDerived, OfflineClockError> {
    let points = validate_request(request, native_pcm)?;
    let calibration = calibrate(
        &points,
        request.source.reported.format.sample_rate.get(),
        request.target.reported.format.sample_rate.get(),
        request.fit_error_frames,
    )
    .ok_or(OfflineClockError::Calibration)?;
    let AdmittedClock {
        plan,
        reserve: reserved_target_frames,
        degradations,
        provenance: rf_provenance,
    } = admit(request, calibration)?;
    let placement_error_frames = placement_error(request, plan)?;
    let pcm = convert(request, plan, native_pcm)?;
    let reported_latency_frames = request
        .latency_frames
        .ok_or(OfflineClockError::Gate(SyncStop::UnknownLatency))?;
    Ok(OfflineClockDerived {
        pcm,
        raw_sha256: request.expected_raw_sha256.to_owned(),
        target_raw_sha256: None,
        source: request.source.clone(),
        target: request.target.clone(),
        source_interval: request.interval.clone(),
        target_interval: plan.start..plan.start + plan.frames,
        input_step: plan.step,
        calibration,
        pairs: request.pairs.to_vec(),
        placement_error_frames,
        sync: request.sync.clone(),
        reported_latency_frames,
        reserved_target_frames,
        degradations,
        rf_provenance,
    })
}

fn verify_stage(
    area: &StagingArea,
    identity: &NativeClockSource,
) -> Result<NativeCaptureReceipt, OfflineClockError> {
    let receipt = inspect_native(area).map_err(|e| OfflineClockError::Media(e.to_string()))?;
    // First finite slice preserves the reported native Mono/Stereo layout.
    // A selection/reordering is a separate provenance transform and cannot
    // be relabeled as the actual backend's unaltered stream format.
    let channels = receipt.finalized.channels;
    if receipt.status != NativeCaptureStatus::Complete
        || receipt.clock.epoch != identity.capture_epoch
        || receipt.finalized.capture_stream_id != identity.stream_id.to_tagged()
        || receipt.clock.domain != identity.reported.domain.get()
        || receipt.finalized.sample_rate != identity.reported.format.sample_rate.get()
        || channels != identity.reported.format.layout.channels()
        || receipt.clock.input_channels != channels
        || receipt.clock.input_speaker_mask
            != Some(identity.reported.format.layout.speaker_mask().bits())
        || !receipt.clock.channel_map.iter().copied().eq(0..channels)
        || receipt.first_input_frame != Some(identity.frames.start)
        || receipt.end_input_frame != Some(identity.frames.end)
    {
        return Err(OfflineClockError::Identity);
    }
    Ok(receipt)
}

fn load_native_pcm(
    area: &StagingArea,
    receipt: &NativeCaptureReceipt,
    max_frames: u64,
) -> Result<Vec<Vec<f32>>, OfflineClockError> {
    let frames = receipt.finalized.source_frames;
    if frames > max_frames || receipt.finalized.channels == 0 || receipt.finalized.channels > 2 {
        return Err(OfflineClockError::Budget);
    }
    let n = usize::try_from(frames).map_err(|_| OfflineClockError::Budget)?;
    let channels =
        usize::try_from(receipt.finalized.channels).map_err(|_| OfflineClockError::Budget)?;
    let mut pcm = Vec::with_capacity(channels);
    for _ in 0..channels {
        let mut plane = Vec::new();
        plane
            .try_reserve_exact(n)
            .map_err(|_| OfflineClockError::Budget)?;
        pcm.push(plane);
    }
    let file = File::open(area.media_path(receipt.finalized.stream_index))
        .map_err(|e| OfflineClockError::Media(e.to_string()))?;
    if file
        .metadata()
        .map_err(|e| OfflineClockError::Media(e.to_string()))?
        .len()
        != receipt.finalized.media_byte_len
    {
        return Err(OfflineClockError::RawDigest);
    }
    let mut reader = std::io::BufReader::new(file);
    let mut sample = [0_u8; 4];
    for _ in 0..n {
        for channel in &mut pcm {
            reader
                .read_exact(&mut sample)
                .map_err(|e| OfflineClockError::Media(e.to_string()))?;
            channel.push(f32::from_le_bytes(sample));
        }
    }
    if reader
        .read(&mut sample)
        .map_err(|e| OfflineClockError::Media(e.to_string()))?
        != 0
    {
        return Err(OfflineClockError::RawDigest);
    }
    Ok(pcm)
}

/// Read and verify two complete `NativeOnly` stages, bind the externally
/// measured correspondence to both actual capture lifetimes, and produce
/// separate derived PCM. The stage has no backend-epoch measurement field;
/// such actual evidence must come from the caller, never from the local ID.
/// # Errors
/// Stage identity, raw digest, unsupported channel selection, missing actual
/// backend epochs/measurement/consent, or conversion bounds. No stage is edited.
pub fn derive_native_stages(
    source: &StagingArea,
    target: &StagingArea,
    request: &OfflineClockRequest<'_>,
) -> Result<OfflineClockDerived, OfflineClockError> {
    if !request.consent {
        return Err(OfflineClockError::NoConsent);
    }
    let source_receipt = verify_stage(source, request.source)?;
    let target_receipt = verify_stage(target, request.target)?;
    if source_receipt.finalized.verified_sha256.as_deref() != Some(request.expected_raw_sha256) {
        return Err(OfflineClockError::RawDigest);
    }
    let pcm = load_native_pcm(source, &source_receipt, request.max_source_frames)?;
    let mut derived = derive_offline_clock(request, &pcm)?;
    derived.target_raw_sha256 = target_receipt.finalized.verified_sha256;
    Ok(derived)
}

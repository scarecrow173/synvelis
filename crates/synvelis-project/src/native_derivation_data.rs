//! Explicit measured native-clock derivation. Both original native Sources
//! remain untouched; only a separate canonical derived Source is placed.
use std::collections::{BTreeMap, BTreeSet};

use ruviform_audio_core::ChannelLayout;
use ruviform_media_core::{ClockDomainId, ClockRateModel};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error as _, MapAccess, Visitor},
};

use crate::{
    Asset, AssetId, CaptureStreamId, Clip, ClipExtent, ClipId, ClipPlacement, ClipPlayback,
    ClockEpochId, Error, IdGenerator, LaneId, MediaDuration, MediaTimeValue, Operation,
    PlaybackMapping, Project, RecordingSessionId, Source, SourceFrame, SourceId, SourceRange,
    SourceState, TimeAnchor, is_issuable_raw,
    native_recording_data::{NativeRecordingObservation, NativeRecordingStatus},
    project::AssetDigest,
};

fn invalid(reason: &str) -> Error {
    Error::Validation(format!("native clock derivation: {reason}"))
}

/// Half-open device-frame interval, distinct from a Project position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockFrameInterval {
    /// Inclusive observed device frame.
    pub start: u64,
    /// Exclusive observed device frame.
    pub end: u64,
}

impl ClockFrameInterval {
    fn len(self) -> Result<u64, Error> {
        self.end
            .checked_sub(self.start)
            .filter(|n| *n > 0)
            .ok_or_else(|| invalid("empty/inverted device frame interval"))
    }

    fn contains(self, frame: u64) -> bool {
        self.start <= frame && frame < self.end
    }

    fn contains_interval(self, nested: Self) -> bool {
        self.start <= nested.start && nested.start < nested.end && nested.end <= self.end
    }
}

/// Immutable selected adopted Native stream and actual external measurement
/// epoch. The local capture lifetime is never used as the backend epoch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeMeasurementSource {
    /// Original native batch session.
    pub session_id: RecordingSessionId,
    /// Original adopted native capture stream.
    pub stream_id: CaptureStreamId,
    /// Original distinct committed native Source.
    pub source_id: SourceId,
    /// Product capture lifetime identity.
    pub capture_epoch: ClockEpochId,
    /// Caller-supplied measured backend epoch (not locally synthesized).
    pub backend_epoch: u64,
    /// Actual opened device clock domain.
    pub domain: u64,
    /// Actual opened sample rate.
    pub sample_rate: u32,
    /// Actual opened Mono/Stereo speaker mask.
    pub speaker_mask: u32,
    /// Exact retained raw PCM digest.
    pub raw_sha256: String,
    /// Exact native canonical media digest.
    pub canonical_sha256: String,
    /// Whole retained observed frame extent.
    pub frames: ClockFrameInterval,
}

/// One externally obtained frame correspondence and the actual epochs to
/// which it belongs. A nominal-rate prediction is not a measured pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeMeasurementPair {
    /// Source device frame.
    pub source_frame: u64,
    /// Target device frame.
    pub target_frame: u64,
    /// Source backend measurement epoch.
    pub source_backend_epoch: u64,
    /// Target backend measurement epoch.
    pub target_backend_epoch: u64,
}

/// Actual RF calibration method, persisted as a stable typed tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeFitMethod {
    /// Cumulative fit.
    Cumulative,
    /// Batch fit.
    Batch,
    /// Forgetting horizon 512.
    Forget512,
    /// Forgetting horizon 2048.
    Forget2048,
}

/// Finite tracked estimated relation, never an exact same-clock claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeMeasuredFit {
    /// Tracked offset in target ticks; bounded to signed 64-bit in this
    /// first persisted recipe (larger values fail rather than truncate).
    pub offset_ticks: i64,
    /// Nominal target/source ratio numerator.
    pub ratio_num: u64,
    /// Nominal target/source ratio denominator.
    pub ratio_den: u64,
    /// Actual drift correction numerator in PPM.
    pub drift_ppm_num: i64,
    /// Drift correction denominator.
    pub drift_ppm_den: u64,
    /// Exact measured validity interval in source frames.
    pub valid: ClockFrameInterval,
    /// Number of calibration observations.
    pub observations: u64,
    /// Source tick span of calibration observations.
    pub observation_span: u64,
    /// Calibration's worst residual (bit-preserved f64).
    pub residual_bits: u64,
    /// Maximum estimated relation error in target frames.
    pub error_frames: u64,
    /// Actual calibration method.
    pub method: NativeFitMethod,
}

/// Explicit fail-stop estimated-relation/resource/measurement bounds for
/// the actual finite derivation. No below-floor fallback is persisted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeDerivationBudget {
    /// Maximum accepted relation error under the requested floor.
    pub required_error_frames: u64,
    /// Maximum calibrated relation drift in ppm.
    pub max_drift_ppm: u32,
    /// Maximum total target path latency, including converter reserve.
    pub max_latency_frames: u64,
    /// Maximum admitted target buffer.
    pub max_buffer_frames: u64,
    /// Maximum relation error under resource budget.
    pub max_relation_error_frames: u64,
    /// Caller fit residual threshold.
    pub max_fit_error_frames: u32,
    /// Caller anchored output-grid error threshold.
    pub max_grid_error_frames: u64,
    /// Maximum original source read/allocation.
    pub max_source_frames: u64,
    /// Maximum derived target frame allocation.
    pub max_output_frames: u64,
    /// Requested bounded converter chunk.
    pub chunk_frames: u64,
    /// Actually reported path latency (target frames); converter reserve
    /// is explicitly another 64, never claimed as measured hardware latency.
    pub reported_latency_frames: u64,
    /// Actual conservative target-frame reservation admitted by RF.
    pub reserved_target_frames: u64,
}

/// Whole explicit measured conversion receipt, including selected new
/// Project timeline position. All source/target clock coordinates remain
/// device-local; they are not interpreted as timeline positions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeClockDerivation {
    /// Original native recording selected for conversion.
    pub source: NativeMeasurementSource,
    /// Original native reference clock/media, not mutated by conversion.
    pub reference: NativeMeasurementSource,
    /// Exact external measured correspondences.
    pub pairs: Vec<NativeMeasurementPair>,
    /// Actual fitted tracked estimated relation.
    pub fit: NativeMeasuredFit,
    /// Whole admitted original-device interval.
    pub input: ClockFrameInterval,
    /// Whole resulting target-grid device interval.
    pub output: ClockFrameInterval,
    /// Exact converter input step numerator/denominator.
    pub input_step: (u64, u64),
    /// Observed anchored-output grid error in target frames.
    pub grid_error_frames: u64,
    /// Explicit fail-stop request bounds and actual latency/reservation.
    pub budget: NativeDerivationBudget,
    /// Finite converter recipe identity, including interpolation/phase.
    pub recipe: String,
    /// SHA-256 of delivered interleaved F32LE derived PCM.
    pub derived_pcm_sha256: String,
    /// SHA-256 of canonical WAV actually published separately.
    pub derived_canonical_sha256: String,
    /// Explicit selected destination lane.
    pub destination_lane: LaneId,
    /// Explicit Project frame anchor at target rate. Reference-clock frame
    /// zero is not a Project origin, and no default is inferred.
    pub project_anchor_frame: i64,
}

/// Stored independent derivative identities and immutable provenance digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeDerivedRecording {
    /// Stable new derivative Source.
    pub source_id: SourceId,
    /// Stable new derivative Asset.
    pub asset_id: AssetId,
    /// Initially placed Clip (later edits/removal do not rewrite provenance).
    pub initial_clip_id: ClipId,
    /// Whole original distinct source/reference and conversion receipt.
    pub derivation: NativeClockDerivation,
    /// Strong digest of the explicit selection, geometry, recipe, output and
    /// placement. Retrying the same receipt cannot materialize another Clip.
    pub provenance_sha256: String,
}

pub(crate) fn deserialize_derivations<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<SourceId, NativeDerivedRecording>, D::Error> {
    struct DerivedVisitor;
    impl<'de> Visitor<'de> for DerivedVisitor {
        type Value = BTreeMap<SourceId, NativeDerivedRecording>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("native derivatives with unique Source IDs")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
            let mut rows = BTreeMap::new();
            while let Some((source, row)) = access.next_entry()? {
                if rows.insert(source, row).is_some() {
                    return Err(A::Error::custom("duplicate native derived Source ID"));
                }
            }
            Ok(rows)
        }
    }
    deserializer.deserialize_map(DerivedVisitor)
}

impl NativeMeasurementSource {
    /// Validate this measurement's selected, independently adopted native
    /// Source against the currently authoritative Project.
    /// # Errors
    /// Changed selection, missing/incomplete native record, raw/WAV or actual
    /// layout mismatch. Backend epoch itself is external measurement input.
    pub fn validate_native_source(&self, project: &Project) -> Result<(), Error> {
        let record = project
            .recording
            .native_recordings
            .get(&self.session_id)
            .ok_or_else(|| invalid("native batch missing"))?;
        let row = record
            .streams
            .iter()
            .find(|r| r.observation.stream_id == self.stream_id)
            .ok_or_else(|| invalid("native stream missing"))?;
        let observed = &row.observation;
        self.frames.len()?;
        if row.source_id != Some(self.source_id)
            || !self.matches(observed)
            || project.sources.get(&self.source_id).is_none_or(|source| {
                source.content_digest != self.canonical_sha256
                    || source.state != SourceState::Committed
            })
        {
            return Err(invalid("native observation or committed source differs"));
        }
        Ok(())
    }

    fn matches(&self, observed: &NativeRecordingObservation) -> bool {
        observed.status == NativeRecordingStatus::Complete
            && observed.clock_epoch == self.capture_epoch
            && observed.domain == self.domain
            && observed.sample_rate == self.sample_rate
            && observed.first_input_frame == Some(self.frames.start)
            && observed.end_input_frame == Some(self.frames.end)
            && observed.input_speaker_mask == Some(self.speaker_mask)
            && match observed.input_channels {
                1 => self.speaker_mask == ChannelLayout::Mono.speaker_mask().bits(),
                2 => self.speaker_mask == ChannelLayout::Stereo.speaker_mask().bits(),
                _ => false,
            }
            && observed
                .channel_map
                .iter()
                .copied()
                .eq(0..observed.input_channels)
            && observed.raw_sha256 == self.raw_sha256
            && observed.canonical_sha256.as_ref() == Some(&self.canonical_sha256)
    }
}

impl NativeMeasuredFit {
    fn model(self) -> Result<ClockRateModel, Error> {
        ClockRateModel::tracked(
            i128::from(self.offset_ticks),
            self.ratio_num,
            self.ratio_den,
            self.drift_ppm_num,
            self.drift_ppm_den,
            self.valid.start,
            self.valid.end,
        )
        .map_err(|_| invalid("unrepresentable tracked RF relation"))
    }
}

impl NativeClockDerivation {
    /// Stable identity of exactly this measured conversion + explicit placement.
    /// # Errors
    /// Receipt serialization failure.
    pub fn provenance_digest(&self) -> Result<String, Error> {
        let bytes =
            serde_json::to_vec(self).map_err(|_| invalid("cannot encode measured receipt"))?;
        Ok(crate::ContentDigest::sha256(&bytes).to_string())
    }

    fn validate_fit_and_pairs(&self) -> Result<(), Error> {
        let model = self.fit.model()?;
        let residual = f64::from_bits(self.fit.residual_bits);
        let budget = self.budget;
        if self.source.domain == self.reference.domain
            || self.source.domain == ClockDomainId::UNKNOWN.get()
            || self.reference.domain == ClockDomainId::UNKNOWN.get()
            || self.source.capture_epoch == self.reference.capture_epoch
            || self.source.stream_id == self.reference.stream_id
            || self.source.source_id == self.reference.source_id
            || self.pairs.len() < 4
            || self.fit.observations
                != u64::try_from(self.pairs.len()).map_err(|_| Error::Overflow)?
            || !residual.is_finite()
            || residual < 0.0
            || residual > f64::from(budget.max_fit_error_frames)
            || self.fit.error_frames > budget.max_relation_error_frames
            || self.fit.error_frames > budget.required_error_frames
            || self.fit.ratio_num == 0
            || u128::from(self.fit.drift_ppm_num.unsigned_abs())
                > u128::from(budget.max_drift_ppm) * u128::from(self.fit.drift_ppm_den)
            || !self.fit.valid.contains_interval(self.input)
            || !self.source.frames.contains_interval(self.input)
            || !self.reference.frames.contains_interval(self.output)
        {
            return Err(invalid(
                "measurement identity, relation, fit or coverage differs",
            ));
        }
        if self.pairs.iter().any(|pair| {
            pair.source_backend_epoch != self.source.backend_epoch
                || pair.target_backend_epoch != self.reference.backend_epoch
                || !self.source.frames.contains(pair.source_frame)
                || !self.reference.frames.contains(pair.target_frame)
        }) || self.pairs.windows(2).any(|pair| {
            pair[0].source_frame >= pair[1].source_frame
                || pair[0].target_frame >= pair[1].target_frame
        }) {
            return Err(invalid("mixed epoch or unordered measurement pairs"));
        }
        let first = self
            .pairs
            .first()
            .ok_or_else(|| invalid("missing first measurement"))?;
        let last = self
            .pairs
            .last()
            .ok_or_else(|| invalid("missing last measurement"))?;
        let error = u32::try_from(self.fit.error_frames)
            .map_err(|_| invalid("fit error outside reported threshold"))?;
        if residual.ceil().to_bits() != f64::from(error).to_bits()
            || u128::from(self.fit.ratio_num) * u128::from(self.source.sample_rate)
                != u128::from(self.fit.ratio_den) * u128::from(self.reference.sample_rate)
            || self.pairs.iter().any(|pair| {
                model
                    .map_ticks(pair.source_frame)
                    .and_then(|v| u64::try_from(v).ok())
                    .is_none_or(|frame| frame.abs_diff(pair.target_frame) > self.fit.error_frames)
            })
        {
            return Err(invalid(
                "stored fitted mapping does not satisfy measured pairs",
            ));
        }
        if self.fit.observation_span != last.source_frame - first.source_frame
            || self.fit.valid.start != first.source_frame
            || last.source_frame.checked_add(1) != Some(self.fit.valid.end)
            || u64::try_from(
                model
                    .map_ticks(self.input.start)
                    .ok_or_else(|| invalid("unmapped source origin"))?,
            )
            .map_err(|_| invalid("negative derived target origin"))?
                != self.output.start
        {
            return Err(invalid("tracked fit interval or derived anchor differs"));
        }
        Ok(())
    }

    fn validate_converter_step(&self) -> Result<(), Error> {
        let (num, den) = (u128::from(self.input_step.0), u128::from(self.input_step.1));
        let ppm_scale = i128::from(self.fit.drift_ppm_den) * 1_000_000;
        let corrected = u128::try_from(
            ppm_scale
                .checked_add(i128::from(self.fit.drift_ppm_num))
                .ok_or(Error::Overflow)?,
        )
        .map_err(|_| invalid("nonpositive tracked ratio correction"))?;
        let base = u128::try_from(ppm_scale).map_err(|_| Error::Overflow)?;
        let output_num = u128::from(self.fit.ratio_num)
            .checked_mul(corrected)
            .ok_or(Error::Overflow)?;
        let output_den = u128::from(self.fit.ratio_den)
            .checked_mul(base)
            .ok_or(Error::Overflow)?;
        if output_num == 0
            || output_den == 0
            || num.checked_mul(output_num) != den.checked_mul(output_den)
            || num.checked_mul(output_num).is_none()
        {
            return Err(invalid(
                "converter step differs from measured tracked relation",
            ));
        }
        let model = self.fit.model()?;
        let last = model
            .map_ticks(self.input.end - 1)
            .and_then(|v| u64::try_from(v).ok())
            .ok_or_else(|| invalid("unmapped measured endpoint"))?;
        if last
            .checked_sub(self.output.start)
            .and_then(|n| n.checked_add(3))
            != Some(self.budget.reserved_target_frames)
        {
            return Err(invalid("actual converter reservation differs"));
        }
        let mut worst = 0u64;
        let mut observations = 0usize;
        for p in self
            .pairs
            .iter()
            .filter(|p| self.input.contains(p.source_frame))
        {
            observations += 1;
            let scaled = u128::from(p.source_frame - self.input.start)
                .checked_mul(den)
                .ok_or(Error::Overflow)?;
            let q = scaled / num;
            let remainder = scaled % num;
            let rounded = q + u128::from(
                remainder > num - remainder || (remainder == num - remainder && q % 2 == 1),
            );
            let actual = self
                .output
                .start
                .checked_add(u64::try_from(rounded).map_err(|_| Error::Overflow)?)
                .ok_or(Error::Overflow)?;
            worst = worst.max(actual.abs_diff(p.target_frame));
        }
        if observations < 2 || worst != self.grid_error_frames {
            return Err(invalid(
                "derived frame grid differs from measured correspondence",
            ));
        }
        Ok(())
    }

    fn validate_geometry(&self) -> Result<(), Error> {
        self.validate_fit_and_pairs()?;
        let output_len = self.output.len()?;
        let (num, den) = (u128::from(self.input_step.0), u128::from(self.input_step.1));
        if num == 0
            || den == 0
            || num * 2 < den
            || num > den * 2
            || (u128::from(self.input.len()?) * den).div_ceil(num) != u128::from(output_len)
            || self.grid_error_frames > self.budget.max_grid_error_frames
            || self.budget.reserved_target_frames > self.budget.max_buffer_frames
            || output_len > self.budget.reserved_target_frames
            || output_len > self.budget.max_output_frames
            || self.source.frames.len()? > self.budget.max_source_frames
            || self
                .budget
                .reported_latency_frames
                .checked_add(64)
                .is_none_or(|n| n > self.budget.max_latency_frames)
            || self.budget.chunk_frames == 0
            || self.budget.chunk_frames > (1 << 20)
            || self.recipe
                != format!(
                    "clock-v1:{}..{}:target={}:step={}/{}:sv-native-offline-clock/1:sinc64:phase=0:nearest-even-anchor:f32",
                    self.input.start,
                    self.input.end,
                    self.output.start,
                    self.input_step.0,
                    self.input_step.1,
                )
            || !AssetDigest::parse(&self.derived_pcm_sha256).is_content_addressed()
            || !AssetDigest::parse(&self.derived_canonical_sha256).is_content_addressed()
        {
            return Err(invalid(
                "converter geometry, resource bounds or derived digests differ",
            ));
        }
        self.validate_converter_step()?;
        // Explicit placement must be representable; never infer it from a
        // target device-clock frame (which can have an arbitrary origin).
        let _ = self.placement_and_playback()?;
        Ok(())
    }

    fn placement_and_playback(&self) -> Result<(ClipPlacement, ClipPlayback), Error> {
        let frames = i64::try_from(self.output.len()?).map_err(|_| Error::Overflow)?;
        let anchor = MediaTimeValue::new(self.project_anchor_frame, 1, self.reference.sample_rate)?;
        let extent = MediaDuration::new(frames, 1, self.reference.sample_rate)?;
        let _ = self
            .project_anchor_frame
            .checked_add(frames)
            .ok_or(Error::Overflow)?;
        let placement = ClipPlacement {
            anchor: TimeAnchor::Absolute(anchor),
            extent: ClipExtent::Absolute(extent),
        };
        let playback = ClipPlayback {
            source_region: SourceRange::try_new(SourceFrame::ZERO, SourceFrame::new(frames)?)?,
            mapping: PlaybackMapping::Natural,
        };
        Ok((placement, playback))
    }

    /// Validate measured receipt and current original native identities.
    /// # Errors
    /// Invalid relation, resource/coverage/format/selected source or lane.
    pub fn validate(&self, project: &Project) -> Result<(), Error> {
        self.source.validate_native_source(project)?;
        self.reference.validate_native_source(project)?;
        self.validate_geometry()?;
        let lane = project
            .lanes
            .get(&self.destination_lane)
            .ok_or_else(|| invalid("destination lane missing"))?;
        if !project
            .tracks
            .get(&lane.track_id)
            .is_some_and(|track| track.lane_ids.contains(&self.destination_lane))
            || project.frozen_tracks.contains_key(&lane.track_id)
        {
            return Err(invalid(
                "selected destination track is unavailable or frozen",
            ));
        }
        Ok(())
    }
}

/// One atomic Project registration after actual separately verified media
/// publication. The storage-aware player owns the lease/capability.
#[derive(Clone, Debug)]
pub struct RegisterNativeClockDerivation {
    /// Actual produced and independently selected conversion receipt.
    pub derivation: NativeClockDerivation,
}

impl Operation for RegisterNativeClockDerivation {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        self.derivation.validate(project)?;
        let digest = self.derivation.provenance_digest()?;
        if project
            .recording
            .native_derivations
            .values()
            .any(|row| row.provenance_sha256 == digest)
        {
            return Err(invalid("derivation already applied"));
        }
        Ok(())
    }

    fn apply(&self, project: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error> {
        let asset_id = AssetId::new(ids.next());
        let source_id = SourceId::new(ids.next());
        let clip_id = ClipId::new(ids.next());
        let raw = [asset_id.raw(), source_id.raw(), clip_id.raw()];
        if raw
            .into_iter()
            .any(|id| !is_issuable_raw(id) || project.contains_issued_raw_id(id))
            || raw.into_iter().collect::<BTreeSet<_>>().len() != 3
        {
            return Err(invalid("derived identity collision"));
        }
        let d = &self.derivation;
        let (placement, playback) = d.placement_and_playback()?;
        let digest = d.provenance_digest()?;
        project.assets.insert(
            asset_id,
            Asset {
                id: asset_id,
                digest: d.derived_canonical_sha256.clone(),
            },
        );
        project.sources.insert(
            source_id,
            Source {
                id: source_id,
                asset_id,
                content_digest: d.derived_canonical_sha256.clone(),
                state: SourceState::Committed,
            },
        );
        project.clips.insert(
            clip_id,
            Clip {
                id: clip_id,
                lane_id: d.destination_lane,
                source_id,
                placement,
                playback,
                muted: false,
            },
        );
        project
            .lanes
            .get_mut(&d.destination_lane)
            .ok_or_else(|| invalid("destination lane vanished"))?
            .clip_ids
            .push(clip_id);
        project.recording.native_derivations.insert(
            source_id,
            NativeDerivedRecording {
                source_id,
                asset_id,
                initial_clip_id: clip_id,
                derivation: d.clone(),
                provenance_sha256: digest,
            },
        );
        Ok(())
    }
}

impl Project {
    pub(crate) fn validate_native_derivations(&self) -> Result<(), Error> {
        if self.recording.native_derivations.is_empty() {
            return Ok(());
        }
        let mut ownership = BTreeMap::<u128, usize>::new();
        self.for_each_issuable_raw(|raw| *ownership.entry(raw).or_default() += 1);
        let mut digests = BTreeSet::new();
        for (key, row) in &self.recording.native_derivations {
            let d = &row.derivation;
            d.source.validate_native_source(self)?;
            d.reference.validate_native_source(self)?;
            d.validate_geometry()?;
            // The remembered initial lane/clip is evidence, not a constraint
            // on a subsequent explicit move or deletion of the Clip.
            let available_frames = d.output.len()?;
            if self
                .clips
                .values()
                .filter(|clip| clip.source_id == *key)
                .any(|clip| {
                    clip.playback.source_region.end().value().cast_unsigned() > available_frames
                })
            {
                return Err(invalid("derived clip reads beyond actual published PCM"));
            }
            if [
                row.asset_id.raw(),
                row.source_id.raw(),
                row.initial_clip_id.raw(),
            ]
            .into_iter()
            .any(|raw| !is_issuable_raw(raw) || ownership.get(&raw) != Some(&1))
                || *key != row.source_id
                || row.source_id == d.source.source_id
                || row.source_id == d.reference.source_id
                || row.provenance_sha256 != d.provenance_digest()?
                || !digests.insert(&row.provenance_sha256)
                || self.sources.get(key).is_none_or(|s| {
                    s.asset_id != row.asset_id
                        || s.content_digest != d.derived_canonical_sha256
                        || s.state != SourceState::Committed
                })
                || self
                    .assets
                    .get(&row.asset_id)
                    .is_none_or(|a| a.digest != d.derived_canonical_sha256)
                || self
                    .clips
                    .get(&row.initial_clip_id)
                    .is_some_and(|c| c.source_id != *key)
            {
                return Err(invalid(
                    "derived Source/Asset/Clip ownership or receipt digest differs",
                ));
            }
        }
        Ok(())
    }
}

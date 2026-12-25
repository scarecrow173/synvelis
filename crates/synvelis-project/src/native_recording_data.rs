//! Persisted `NativeOnly` recordings. A stream owns a device-local frame
//! interval; it cannot be misread as an aligned `CaptureSegment` or `Take`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use ruviform_media_core::ClockDomainId;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error as _, MapAccess, Visitor},
};

use crate::{
    Asset, AssetId, CaptureStream, CaptureStreamId, ClockEpoch, ClockEpochId, Error, IdGenerator,
    LaneId, Project, ProjectId, RecordingPass, RecordingPassId, RecordingSession,
    RecordingSessionId, SessionState, Source, SourceId, SourceState, WELL_KNOWN_BASE,
    controller::Operation,
    is_issuable_raw,
    project::{AppliedRecordingCommit, AssetDigest},
};

/// Native capture/availability result. None of these imply Project alignment.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeRecordingStatus {
    /// Verified complete capture with canonical playable source.
    Complete,
    /// Verified prefix, not automatically promoted to a source.
    RecoverablePrefix,
    /// No retained frames; no source registered.
    Empty,
    /// Complete raw capture, but the native channel layout is outside the
    /// current canonical publisher's accepted layouts. Raw bytes retained.
    UnsupportedCanonicalFormat,
}

/// Device-local native evidence from one selected stream's immutable stage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeRecordingObservation {
    /// Selection order; unique within this batch.
    pub stream_index: u16,
    /// Stable stage and Project stream identity.
    pub stream_id: CaptureStreamId,
    /// Intended destination lane; no clip or aligned Take is made.
    pub lane_id: LaneId,
    /// Independently allocated capture lifetime epoch.
    pub clock_epoch: ClockEpochId,
    /// Actual observed backend clock domain, not a global clock relation.
    pub domain: u64,
    /// Negotiated native callback sample rate.
    pub sample_rate: u32,
    /// Actual opened input channel count.
    pub input_channels: u32,
    /// Actual opened input layout speaker mask; absent in older staging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_speaker_mask: Option<u32>,
    /// Ordered channel selection; stored raw PCM is F32LE interleaved.
    pub channel_map: Vec<u32>,
    /// Explicit acquisition bound for this source.
    pub max_frames: u64,
    /// Number of durable verified frames; local source interval is `[0, frames)`.
    pub frames: u64,
    /// Actual first device frame position, absent for empty capture.
    pub first_input_frame: Option<u64>,
    /// Actual exclusive verified device-frame endpoint.
    pub end_input_frame: Option<u64>,
    /// SHA-256 of the exact raw interleaved verified PCM prefix.
    pub raw_sha256: String,
    /// Observed stop-time fault bits; absent for a recovered incomplete capture.
    pub fault_bits: Option<u32>,
    /// Whether the source was admissible for canonical publication.
    pub status: NativeRecordingStatus,
    /// SHA-256 of the published canonical container, not of its raw PCM.
    pub canonical_sha256: Option<String>,
}

impl NativeRecordingObservation {
    fn validate(&self) -> Result<(), Error> {
        let valid_interval = if self.frames == 0 {
            self.first_input_frame.is_none() && self.end_input_frame.is_none()
        } else {
            self.first_input_frame
                .and_then(|start| start.checked_add(self.frames))
                == self.end_input_frame
                && self.end_input_frame.is_some()
        };
        if self.domain == ClockDomainId::UNKNOWN.get()
            || self.sample_rate == 0
            || self.max_frames == 0
            || self.frames > self.max_frames
            || self
                .input_speaker_mask
                .is_some_and(|mask| mask.count_ones() != self.input_channels)
            || self.channel_map.is_empty()
            || self.channel_map.iter().any(|&ch| ch >= self.input_channels)
            || !valid_interval
            || !AssetDigest::parse(&self.raw_sha256).is_content_addressed()
            || !is_issuable_raw(self.stream_id.raw())
            || !is_issuable_raw(self.clock_epoch.raw())
            || self
                .frames
                .checked_mul(
                    u64::try_from(self.channel_map.len())
                        .map_err(|_| invalid("channel overflow"))?,
                )
                .and_then(|samples| samples.checked_mul(4))
                .is_none()
        {
            return Err(invalid("invalid native clock/frames/format/digest"));
        }
        match self.status {
            NativeRecordingStatus::Complete => {
                if self.frames == 0
                    || self.fault_bits != Some(0)
                    || self.channel_map.len() > 2
                    || self
                        .canonical_sha256
                        .as_ref()
                        .is_none_or(|digest| !AssetDigest::parse(digest).is_content_addressed())
                {
                    return Err(invalid(
                        "complete source without canonical publication evidence",
                    ));
                }
            }
            NativeRecordingStatus::RecoverablePrefix => {
                if self.frames == 0 || self.canonical_sha256.is_some() {
                    return Err(invalid("invalid recoverable prefix"));
                }
            }
            NativeRecordingStatus::Empty => {
                if self.frames != 0 || self.canonical_sha256.is_some() {
                    return Err(invalid("empty source claims retained media"));
                }
            }
            NativeRecordingStatus::UnsupportedCanonicalFormat => {
                if self.frames == 0
                    || self.channel_map.len() <= 2
                    || self.fault_bits != Some(0)
                    || self.canonical_sha256.is_some()
                {
                    return Err(invalid("invalid unsupported-format observation"));
                }
            }
        }
        Ok(())
    }
}

/// One persistent stream receipt, with a distinct source ID when adopted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeRecordingStream {
    /// Immutable native capture and publication observation.
    pub observation: NativeRecordingObservation,
    /// Source registered only for complete canonical media.
    pub source_id: Option<SourceId>,
}

/// A committed independent native recording batch with no aligned placement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeRecording {
    /// Session identity, also the retry identity.
    pub session_id: RecordingSessionId,
    /// Single acquisition pass. This is not an aligned Take.
    pub pass_id: RecordingPassId,
    /// Distinct stream receipts, in selected order.
    pub streams: Vec<NativeRecordingStream>,
}

// Native batch identity is a stable map key, not last-value-wins metadata.
// Reject duplicate entries instead of silently dropping an observation on load.
pub(crate) fn deserialize_recordings<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<RecordingSessionId, NativeRecording>, D::Error> {
    struct NativeVisitor;
    impl<'de> Visitor<'de> for NativeVisitor {
        type Value = BTreeMap<RecordingSessionId, NativeRecording>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a native recording map with unique stable session IDs")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
            let mut result = BTreeMap::new();
            while let Some((session, recording)) = access.next_entry()? {
                if result.insert(session, recording).is_some() {
                    return Err(A::Error::custom("duplicate native recording session"));
                }
            }
            Ok(result)
        }
    }
    deserializer.deserialize_map(NativeVisitor)
}

impl NativeRecording {
    /// Compare a subsequent verified observation without allocating IDs again.
    #[must_use]
    pub fn matches(&self, observations: &[NativeRecordingObservation]) -> bool {
        self.streams.len() == observations.len()
            && self
                .streams
                .iter()
                .zip(observations)
                .all(|(stream, observed)| &stream.observation == observed)
    }
}

fn validate_observations(
    project: &Project,
    session_id: RecordingSessionId,
    observations: &[NativeRecordingObservation],
) -> Result<(), Error> {
    if observations.is_empty() || !is_issuable_raw(session_id.raw()) {
        return Err(invalid("empty selection or invalid session"));
    }
    let mut identities = BTreeSet::from([session_id.raw()]);
    for (index, observed) in observations.iter().enumerate() {
        observed.validate()?;
        if usize::from(observed.stream_index) != index
            || !project.lanes.contains_key(&observed.lane_id)
            || !identities.insert(observed.stream_id.raw())
            || !identities.insert(observed.clock_epoch.raw())
        {
            return Err(invalid(
                "duplicate identity, unordered stream or unknown lane",
            ));
        }
    }
    Ok(())
}

fn content_hash(
    session_id: RecordingSessionId,
    observations: &[NativeRecordingObservation],
) -> Result<String, Error> {
    let bytes = serde_json::to_vec(&(session_id, observations))
        .map_err(|e| Error::Validation(e.to_string()))?;
    Ok(crate::ContentDigest::sha256(&bytes)
        .to_string()
        .trim_start_matches("sha256:")
        .to_owned())
}

/// The same validation oracle is used by edit and reload.
impl Project {
    pub(crate) fn validate_native_recordings(&self) -> Result<(), Error> {
        let registry = &self.recording;
        if registry.native_recordings.is_empty() {
            return Ok(());
        }
        let mut owned_sources = BTreeSet::new();
        let mut reserved_owners = BTreeMap::<u128, u8>::new();
        for (&key, recording) in &registry.native_recordings {
            if key != recording.session_id
                || !registry.sessions.get(&key).is_some_and(|session| {
                    session.id == key && session.state == SessionState::Finalized
                })
                || !registry.passes.get(&recording.pass_id).is_some_and(|pass| {
                    pass.id == recording.pass_id && pass.session_id == key && pass.index == 0
                })
                || registry
                    .passes
                    .values()
                    .filter(|pass| pass.session_id == key)
                    .count()
                    != 1
                || registry
                    .streams
                    .values()
                    .filter(|stream| stream.session_id == key)
                    .count()
                    != recording.streams.len()
                || registry.takes.values().any(|take| take.session_id == key)
                || registry
                    .midi_takes
                    .values()
                    .any(|take| take.receipt.session_id == key)
                || registry
                    .segments
                    .values()
                    .any(|segment| segment.pass_id == recording.pass_id)
            {
                return Err(invalid("mixed/aligned or inconsistent native session"));
            }
            let observations = recording
                .streams
                .iter()
                .map(|stream| stream.observation.clone())
                .collect::<Vec<_>>();
            validate_observations(self, key, &observations)?;
            for raw in
                std::iter::once(key.raw()).chain(observations.iter().flat_map(|observation| {
                    [observation.stream_id.raw(), observation.clock_epoch.raw()]
                }))
            {
                if reserved_owners.insert(raw, 0).is_some() {
                    return Err(invalid("native reservation owned more than once"));
                }
            }
            let sources = validate_stream_owners(self, key, recording, &mut owned_sources)?;
            let applied = registry
                .applied_commits
                .get(&key)
                .ok_or_else(|| invalid("native commit receipt missing"))?;
            if applied.source_ids != sources
                || !applied.take_ids.is_empty()
                || !applied.clip_ids.is_empty()
                || applied.content_hash != content_hash(key, &observations)?
            {
                return Err(invalid("native commit receipt diverges from observations"));
            }
        }
        self.for_each_issuable_raw(|raw| {
            if let Some(count) = reserved_owners.get_mut(&raw) {
                *count = count.saturating_add(1);
            }
        });
        if reserved_owners.values().any(|&count| count != 1) {
            return Err(invalid(
                "native reservation collides with another issued entity",
            ));
        }
        Ok(())
    }
}

fn validate_stream_owners(
    project: &Project,
    key: RecordingSessionId,
    recording: &NativeRecording,
    owned_sources: &mut BTreeSet<SourceId>,
) -> Result<Vec<SourceId>, Error> {
    let registry = &project.recording;
    let mut sources = Vec::new();
    for receipt in &recording.streams {
        let observed = &receipt.observation;
        if !registry
            .streams
            .get(&observed.stream_id)
            .is_some_and(|stream| {
                stream.id == observed.stream_id
                    && stream.session_id == key
                    && stream.lane_id == observed.lane_id
                    && stream.clock_epoch_id == observed.clock_epoch
            })
            || project
                .clock_epochs
                .get(&observed.clock_epoch)
                .is_none_or(|clock| clock.id != observed.clock_epoch)
            || registry
                .segments
                .values()
                .any(|segment| segment.stream_id == observed.stream_id)
        {
            return Err(invalid("native stream owner mismatch"));
        }
        match (&observed.canonical_sha256, receipt.source_id) {
            (Some(digest), Some(source_id)) => {
                let source = project
                    .sources
                    .get(&source_id)
                    .ok_or_else(|| invalid("native source missing"))?;
                if !owned_sources.insert(source_id)
                    || source.id != source_id
                    || source.state < SourceState::Committed
                    || source.content_digest != *digest
                    || project
                        .assets
                        .get(&source.asset_id)
                        .is_none_or(|asset| asset.digest != *digest)
                {
                    return Err(invalid("native source identity/digest mismatch"));
                }
                sources.push(source_id);
            }
            (None, None) => {}
            _ => return Err(invalid("native source/publication mismatch")),
        }
    }
    Ok(sources)
}

/// Register only verified stage observations prepared by the native adoption
/// coordinator. The coordinator owns file evidence and the live publication
/// leases; this operation owns the atomic Project state transition.
pub struct RegisterNativeRecording {
    /// Expected originating Project identity.
    pub project_id: ProjectId,
    /// Batch identity reserved at explicit capture selection.
    pub session_id: RecordingSessionId,
    /// Verified, ordered observations with canonical SHA for complete streams.
    pub observations: Vec<NativeRecordingObservation>,
}

fn reserve_adoption_ids(
    session_id: RecordingSessionId,
    observations: &[NativeRecordingObservation],
    ids: &mut dyn IdGenerator,
) -> Result<(), Error> {
    let reserved_end = observations
        .iter()
        .fold(session_id.raw(), |max, obs| {
            max.max(obs.stream_id.raw()).max(obs.clock_epoch.raw())
        })
        .checked_add(1)
        .ok_or_else(|| invalid("reserved ID overflow"))?;
    let next = ids.peek().max(reserved_end);
    let required = u128::try_from(observations.len())
        .map_err(|_| invalid("stream count overflow"))?
        .checked_mul(2)
        .and_then(|n| n.checked_add(1))
        .ok_or_else(|| invalid("ID space exhausted"))?;
    if next
        .checked_add(required)
        .is_none_or(|end| end >= WELL_KNOWN_BASE)
    {
        return Err(invalid("ID space exhausted"));
    }
    if next > ids.peek() {
        ids.reseed(next);
    }
    Ok(())
}

impl Operation for RegisterNativeRecording {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        if self.project_id != project.project_id
            || project.recording.sessions.contains_key(&self.session_id)
            || project
                .recording
                .applied_commits
                .contains_key(&self.session_id)
        {
            return Err(invalid("foreign or already registered native session"));
        }
        validate_observations(project, self.session_id, &self.observations)?;
        let reserved = std::iter::once(self.session_id.raw())
            .chain(self.observations.iter().flat_map(|observation| {
                [observation.stream_id.raw(), observation.clock_epoch.raw()]
            }))
            .collect::<BTreeSet<_>>();
        let mut conflict = false;
        project.for_each_issuable_raw(|raw| conflict |= reserved.contains(&raw));
        if conflict {
            return Err(invalid(
                "native reservation collides with an existing issued entity",
            ));
        }
        Ok(())
    }

    fn apply(&self, project: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error> {
        reserve_adoption_ids(self.session_id, &self.observations, ids)?;
        let pass_id = RecordingPassId::new(ids.next());
        let registry = &mut project.recording;
        registry.sessions.insert(
            self.session_id,
            RecordingSession {
                id: self.session_id,
                name: "Native input recording".into(),
                state: SessionState::Finalized,
            },
        );
        registry.passes.insert(
            pass_id,
            RecordingPass {
                id: pass_id,
                session_id: self.session_id,
                index: 0,
            },
        );
        let mut streams = Vec::with_capacity(self.observations.len());
        let mut source_ids = Vec::new();
        for observation in &self.observations {
            project.clock_epochs.insert(
                observation.clock_epoch,
                ClockEpoch {
                    id: observation.clock_epoch,
                    description: "Independent native input".into(),
                },
            );
            registry.streams.insert(
                observation.stream_id,
                CaptureStream {
                    id: observation.stream_id,
                    session_id: self.session_id,
                    lane_id: observation.lane_id,
                    clock_epoch_id: observation.clock_epoch,
                },
            );
            let source_id = observation.canonical_sha256.as_ref().map(|digest| {
                let asset_id = AssetId::new(ids.next());
                let source_id = SourceId::new(ids.next());
                project.assets.insert(
                    asset_id,
                    Asset {
                        id: asset_id,
                        digest: digest.clone(),
                    },
                );
                project.sources.insert(
                    source_id,
                    Source {
                        id: source_id,
                        asset_id,
                        content_digest: digest.clone(),
                        state: SourceState::Committed,
                    },
                );
                source_ids.push(source_id);
                source_id
            });
            streams.push(NativeRecordingStream {
                observation: observation.clone(),
                source_id,
            });
        }
        registry.native_recordings.insert(
            self.session_id,
            NativeRecording {
                session_id: self.session_id,
                pass_id,
                streams,
            },
        );
        registry.applied_commits.insert(
            self.session_id,
            AppliedRecordingCommit {
                content_hash: content_hash(self.session_id, &self.observations)?,
                source_ids,
                take_ids: vec![],
                clip_ids: vec![],
            },
        );
        Ok(())
    }
}

fn invalid(reason: &str) -> Error {
    Error::Validation(format!("native recording: {reason}"))
}

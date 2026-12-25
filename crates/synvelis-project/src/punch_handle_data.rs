//! Persisted provenance of explicitly captured Punch handles. The capture
//! window and the initially placed Body are separate authorities.
use std::collections::{BTreeMap, BTreeSet};

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error as _, MapAccess, Visitor},
};

use crate::{
    CaptureStreamId, ClockEpochId, Error, LaneId, MusicalRange, Project, RecordingSessionId,
    SessionRange, SessionState, SourceFrame, SourceId, SourceRange, SourceState,
    project::{AssetDigest, DigestKind},
};

fn invalid(reason: &str) -> Error {
    Error::Validation(format!("punch handle receipt: {reason}"))
}

/// Explicit retention selected for this recording. The finite current
/// capture path never keeps unconsented background or historical input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PunchRetention {
    /// Retain only the actually acquired authorized prefix for review.
    KeepForReview,
}

/// Immutable explicit Record authorization and effective bounded capture
/// window. An ordinary recording has no such receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PunchHandleCapture {
    /// Frozen aligned Project epoch, not an inferred hardware epoch.
    pub clock_epoch: ClockEpochId,
    /// Actual common input clock domain.
    pub clock_domain: u64,
    /// Actual capture sample rate.
    pub sample_rate: u32,
    /// Requested maximum pre-body frames.
    pub requested_pre: u64,
    /// Requested maximum post-body frames.
    pub requested_post: u64,
    /// Explicit overall PCM ceiling across all selected channels.
    pub max_pcm_bytes: u64,
    /// Explicit acquisition and retention decision (not an inferred default).
    pub retention: PunchRetention,
    /// Effective authorized window, clamped at Record origin/session end.
    pub capture: SessionRange,
    /// Existing Punch interval; only it initially creates clips.
    pub body: SessionRange,
}

/// Classification of an actually retained interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PunchRetainedRole {
    /// Before the Punch, after explicit Record authorization.
    Pre,
    /// The original Punch extent.
    Body,
    /// Following the Punch, before actual Stop.
    Post,
}

/// Exact retained session/source offsets. Only Body has a musical mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PunchRetainedSpan {
    /// Explicit retained role.
    pub role: PunchRetainedRole,
    /// Session-relative frame interval.
    pub session: SessionRange,
    /// Packed raw/canonical source frame interval.
    pub source: SourceRange,
    /// Musical interval at capture, omitted for handles.
    pub body_ticks: Option<MusicalRange>,
}

/// Verified fully captured Body with possibly shorter actual post handle.
/// This origin records the full retained media, not a rendered Body-only file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PunchHandleOrigin {
    /// Selected capture stream in immutable stage order.
    pub stream_id: CaptureStreamId,
    /// Original capture lane.
    pub lane_id: LaneId,
    /// Actual input channel count.
    pub input_channels: u32,
    /// Actual opened input speaker mask.
    pub input_speaker_mask: u32,
    /// Input channel selection/order, also determines retained channel count.
    pub channel_map: Vec<u32>,
    /// Source length including all actually retained handles.
    pub source_frames: u64,
    /// Independent verified raw F32LE digest.
    pub raw_sha256: String,
    /// Independently published canonical full retained PCM digest.
    pub canonical_sha256: String,
    /// Exact ordered retained roles. No gaps or padded samples.
    pub spans: Vec<PunchRetainedSpan>,
}

/// Committed Source identity and its captured origin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PunchHandleStream {
    /// Stable adopted canonical Source (not a second hidden source).
    pub source_id: SourceId,
    /// Immutable verified role/range provenance.
    pub origin: PunchHandleOrigin,
}

/// One fully admitted explicit Punch-handle recording.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PunchHandleRecording {
    /// Existing aligned recording session.
    pub session_id: RecordingSessionId,
    /// Frozen authorization and exact Body.
    pub capture: PunchHandleCapture,
    /// All explicitly selected streams in stage order.
    pub streams: Vec<PunchHandleStream>,
    /// Strong digest of the immutable selected capture and Source receipts.
    pub provenance_sha256: String,
}

pub(crate) fn deserialize_recordings<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<RecordingSessionId, PunchHandleRecording>, D::Error> {
    struct HandleVisitor;
    impl<'de> Visitor<'de> for HandleVisitor {
        type Value = BTreeMap<RecordingSessionId, PunchHandleRecording>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a Punch handle recording map with unique session IDs")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
            let mut result = BTreeMap::new();
            while let Some((session, recording)) = access.next_entry()? {
                if result.insert(session, recording).is_some() {
                    return Err(A::Error::custom("duplicate Punch handle recording session"));
                }
            }
            Ok(result)
        }
    }
    deserializer.deserialize_map(HandleVisitor)
}

fn sha256(digest: &str) -> bool {
    AssetDigest::parse(digest).kind() == DigestKind::Sha256
}

impl PunchHandleCapture {
    fn validate_window(self) -> Result<(), Error> {
        if self.sample_rate == 0
            || self.clock_domain == 0
            || self.requested_pre == 0 && self.requested_post == 0
            || self.capture.start() > self.body.start()
            || self.body.is_empty()
            || self.body.end() > self.capture.end()
            || self
                .body
                .start()
                .frames_since(self.capture.start())?
                .cast_unsigned()
                > self.requested_pre
            || self
                .capture
                .end()
                .frames_since(self.body.end())?
                .cast_unsigned()
                > self.requested_post
        {
            return Err(invalid("invalid authorization or effective window"));
        }
        Ok(())
    }

    fn role(self, session: SessionRange) -> Option<PunchRetainedRole> {
        if session.is_empty()
            || session.start() < self.capture.start()
            || session.end() > self.capture.end()
        {
            return None;
        }
        if session.end() <= self.body.start() {
            Some(PunchRetainedRole::Pre)
        } else if session.start() >= self.body.start() && session.end() <= self.body.end() {
            Some(PunchRetainedRole::Body)
        } else if session.start() >= self.body.end() {
            Some(PunchRetainedRole::Post)
        } else {
            None
        }
    }
}

impl PunchHandleOrigin {
    fn validate(&self, capture: PunchHandleCapture) -> Result<(), Error> {
        if self.input_speaker_mask.count_ones() != self.input_channels
            || !matches!(self.channel_map.len(), 1 | 2)
            || self.channel_map.iter().any(|ch| *ch >= self.input_channels)
            || !sha256(&self.raw_sha256)
            || !sha256(&self.canonical_sha256)
        {
            return Err(invalid("missing verified actual capture layout or digest"));
        }
        let mut next_session = capture.capture.start();
        let mut next_source = SourceFrame::new(0)?;
        let mut body_frames = 0u64;
        let mut body_ticks: Option<MusicalRange> = None;
        for span in &self.spans {
            let len = span.session.end().frames_since(span.session.start())?;
            if len <= 0
                || span.session.start() != next_session
                || span.source.start() != next_source
                || span.source.end().frames_since(span.source.start())? != len
                || capture.role(span.session) != Some(span.role)
                || match span.role {
                    PunchRetainedRole::Body => span.body_ticks.is_none(),
                    PunchRetainedRole::Pre | PunchRetainedRole::Post => span.body_ticks.is_some(),
                }
            {
                return Err(invalid("noncontiguous or mislabeled retained interval"));
            }
            if let Some(ticks) = span.body_ticks {
                body_ticks = Some(if let Some(previous) = body_ticks {
                    if previous.end() != ticks.start() {
                        return Err(invalid("noncontiguous original Body tick mapping"));
                    }
                    MusicalRange::try_new(previous.start(), ticks.end())?
                } else {
                    ticks
                });
                body_frames = body_frames
                    .checked_add(len.cast_unsigned())
                    .ok_or_else(|| invalid("body frame overflow"))?;
            }
            next_session = span.session.end();
            next_source = span.source.end();
        }
        if body_ticks.is_none_or(|ticks| ticks.is_empty())
            || next_source.value().cast_unsigned() != self.source_frames
            || body_frames
                != capture
                    .body
                    .end()
                    .frames_since(capture.body.start())?
                    .cast_unsigned()
        {
            return Err(invalid("incomplete Body or mismatched source length"));
        }
        Ok(())
    }
}

impl PunchHandleRecording {
    /// Build the immutable selected role receipt and bind its canonical digest.
    /// # Errors
    /// Unrepresentable or inconsistent retained geometry.
    pub fn new(
        session_id: RecordingSessionId,
        capture: PunchHandleCapture,
        streams: Vec<PunchHandleStream>,
    ) -> Result<Self, Error> {
        let mut recording = Self {
            session_id,
            capture,
            streams,
            provenance_sha256: String::new(),
        };
        recording.provenance_sha256 = recording.compute_provenance_digest()?;
        recording.validate_geometry()?;
        Ok(recording)
    }

    fn compute_provenance_digest(&self) -> Result<String, Error> {
        let data = serde_json::to_vec(&(self.session_id, self.capture, &self.streams))
            .map_err(|_| invalid("cannot encode capture provenance"))?;
        Ok(crate::ContentDigest::sha256(&data).to_string())
    }

    /// Validate exact roles, bounds and selected stream/source identity set.
    /// This excludes aborted/incomplete Body receipts from Project adoption.
    /// # Errors
    /// Invalid authorization, incomplete or noncontiguous roles, duplicate
    /// stream/source or retention budget exceeded.
    pub fn validate_geometry(&self) -> Result<(), Error> {
        self.capture.validate_window()?;
        if self.provenance_sha256 != self.compute_provenance_digest()? {
            return Err(invalid(
                "immutable retained-role provenance differs from digest",
            ));
        }
        if self.streams.is_empty() {
            return Err(invalid("empty handle selection"));
        }
        let mut streams = BTreeSet::new();
        let mut sources = BTreeSet::new();
        let mut channels = 0u64;
        for stream in &self.streams {
            let origin = &stream.origin;
            origin.validate(self.capture)?;
            if !streams.insert(origin.stream_id) || !sources.insert(stream.source_id) {
                return Err(invalid("duplicate stream/source selection"));
            }
            channels = channels
                .checked_add(u64::try_from(origin.channel_map.len()).map_err(|_| Error::Overflow)?)
                .ok_or(Error::Overflow)?;
        }
        let bytes = self
            .capture
            .capture
            .end()
            .frames_since(self.capture.capture.start())?
            .cast_unsigned()
            .checked_mul(channels)
            .and_then(|samples| samples.checked_mul(4));
        if bytes.is_none_or(|b| b == 0 || b > self.capture.max_pcm_bytes) {
            return Err(invalid("capture-byte ceiling exceeded"));
        }
        Ok(())
    }
}

impl Project {
    pub(crate) fn validate_punch_handle_recordings(&self) -> Result<(), Error> {
        let mut capture_streams = BTreeSet::new();
        let mut capture_sources = BTreeSet::new();
        for (session_id, recording) in &self.recording.punch_handle_recordings {
            recording.validate_geometry()?;
            let applied = self
                .recording
                .applied_commits
                .get(session_id)
                .ok_or_else(|| invalid("applied recording missing"))?;
            let session = self
                .recording
                .sessions
                .get(session_id)
                .ok_or_else(|| invalid("recording session missing"))?;
            if *session_id != recording.session_id
                || session.state != SessionState::Finalized
                || !applied
                    .source_ids
                    .iter()
                    .copied()
                    .eq(recording.streams.iter().map(|s| s.source_id))
            {
                return Err(invalid("applied recording identity differs"));
            }
            for stream in &recording.streams {
                if !capture_streams.insert(stream.origin.stream_id)
                    || !capture_sources.insert(stream.source_id)
                {
                    return Err(invalid(
                        "duplicate retained recording stream/Source identity",
                    ));
                }
                self.validate_punch_handle_stream(*session_id, recording.capture, stream)?;
            }
        }
        Ok(())
    }

    fn validate_punch_handle_stream(
        &self,
        session_id: RecordingSessionId,
        capture: PunchHandleCapture,
        stream: &PunchHandleStream,
    ) -> Result<(), Error> {
        let origin = &stream.origin;
        let registered = self
            .recording
            .streams
            .get(&origin.stream_id)
            .ok_or_else(|| invalid("capture stream missing"))?;
        let source = self
            .sources
            .get(&stream.source_id)
            .ok_or_else(|| invalid("canonical Source missing"))?;
        if registered.session_id != session_id
            || registered.lane_id != origin.lane_id
            || registered.clock_epoch_id != capture.clock_epoch
            || source.state != SourceState::Committed
            || source.content_digest != origin.canonical_sha256
            || self
                .assets
                .get(&source.asset_id)
                .is_none_or(|asset| asset.digest != origin.canonical_sha256)
        {
            return Err(invalid("capture and canonical Source identities differ"));
        }
        // The original capture segments may describe only Body. Explicit
        // later playback edits can select the retained raw Source window.
        let body_start = capture.body.start().frames_since(capture.capture.start())?;
        let body_end = capture.body.end().frames_since(capture.capture.start())?;
        let mut segments = self
            .recording
            .segments
            .values()
            .filter(|s| s.stream_id == origin.stream_id)
            .collect::<Vec<_>>();
        segments.sort_by_key(|seg| seg.session_range.start());
        let mut next_frame = capture.body.start();
        for segment in segments {
            if segment.source_id != stream.source_id
                || segment.session_range.start() != next_frame
                || segment.session_range.is_empty()
                || segment.session_range.start() < capture.body.start()
                || segment.session_range.end() > capture.body.end()
                || segment.source_range.start().value() < body_start
                || segment.source_range.end().value() > body_end
                || segment
                    .session_range
                    .start()
                    .frames_since(capture.capture.start())?
                    != segment.source_range.start().value()
                || segment
                    .session_range
                    .end()
                    .frames_since(capture.capture.start())?
                    != segment.source_range.end().value()
            {
                return Err(invalid("segment is not an original retained Body interval"));
            }
            next_frame = segment.session_range.end();
        }
        if next_frame != capture.body.end() {
            return Err(invalid("original Body segment coverage is incomplete"));
        }
        // Any clip on this Source (including an explicit future edit) can
        // read the retained material, but never fabricate unavailable audio.
        if self
            .clips
            .values()
            .filter(|clip| clip.source_id == stream.source_id)
            .any(|clip| {
                clip.playback.source_region.end().value().cast_unsigned() > origin.source_frames
            })
        {
            return Err(invalid("clip reads outside actual retained PCM"));
        }
        Ok(())
    }
}

/// Explicit non-destructive selection of retained Punch audio. The caller
/// selects both the half-open captured source interval and its placement;
/// no audio is exposed by merely arming or rendering the original Body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectPunchHandleRange {
    /// Clip whose Source has a committed explicit Punch receipt.
    pub clip_id: crate::ClipId,
    /// Caller-selected absolute or musical placement.
    pub placement: crate::ClipPlacement,
    /// Exact retained source frames to select.
    pub source_range: SourceRange,
}

impl crate::Operation for SelectPunchHandleRange {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        let clip = project
            .clips
            .get(&self.clip_id)
            .ok_or_else(|| Error::NotFound(format!("clip {}", self.clip_id)))?;
        let (capture, origin) = project
            .recording
            .punch_handle_recordings
            .values()
            .find_map(|recording| {
                recording
                    .streams
                    .iter()
                    .find(|s| s.source_id == clip.source_id)
                    .map(|s| (recording.capture, &s.origin))
            })
            .ok_or_else(|| invalid("clip Source has no adopted Punch receipt"))?;
        if self.source_range.is_empty()
            || self.source_range.end().value().cast_unsigned() > origin.source_frames
        {
            return Err(invalid("selection outside actual retained PCM"));
        }
        let playback = crate::ClipPlayback {
            source_region: self.source_range,
            mapping: crate::PlaybackMapping::Natural,
        };
        let tempo = crate::TickTimeMapping::new(&project.tempo_map)?;
        let resolved = self
            .placement
            .resolve(&playback, Some(&tempo), capture.sample_rate)?;
        if resolved.source_len
            != self
                .source_range
                .end()
                .frames_since(self.source_range.start())?
                .cast_unsigned()
        {
            return Err(invalid(
                "placement length does not select exactly the requested retained frames",
            ));
        }
        Ok(())
    }

    fn apply(&self, project: &mut Project, _ids: &mut dyn crate::IdGenerator) -> Result<(), Error> {
        let clip = project
            .clips
            .get_mut(&self.clip_id)
            .ok_or_else(|| Error::NotFound(format!("clip {}", self.clip_id)))?;
        clip.placement = self.placement;
        clip.playback = crate::ClipPlayback {
            source_region: self.source_range,
            mapping: crate::PlaybackMapping::Natural,
        };
        Ok(())
    }
}

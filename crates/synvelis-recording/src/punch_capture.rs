//! Actual same-clock input/writer path for explicitly authorized Punch
//! handles. Durable stage evidence is distinct from Project placement. The
//! ordinary aligned commit and publisher cannot adopt this mode.

use std::{
    collections::BTreeMap,
    fmt, fs, io,
    ops::Range,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use ruviform_audio_core::device::{Device, DeviceError};
use ruviform_media_core::ClockDomainId;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use synvelis_project::{
    CaptureStreamId, ClockEpochId, LaneId, MusicalTick, ProjectId, SessionFrame, SessionRange,
};

use crate::{
    ArmState, ChunkSink, FAULT_CONTRACT, FAULT_EPOCH_DISCONTINUITY, FinalizedOutcome,
    FinalizedSourceRef, InputBindError, InputSession, InputStreamSpec, PreparedRecordingPlan,
    RecordPayload, StagingArea, StagingError, StagingSessionConfig, StreamWriter, TapWriterEnds,
    WriterError,
    crc32::IntegrityDigest,
    load_finalized,
    punch_handles::{
        CaptureRole, HandleGateError, HandleRequest, HandleRetention, HandleWindow, PunchHandlePlan,
    },
    recovery::verify_stream,
    replay_journal,
    staging::{PCM_FORMAT, STAGING_SCHEMA_VERSION, publish_atomic_create_new},
    writer::{DurableFrontier, FinalizedSpan, verified_prefix_sha256},
};

/// Frozen mapping of each actual selected input tap.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandleStageTarget {
    /// Existing prepared target index.
    pub stream_index: u16,
    /// Input format channel count before selecting channels.
    pub input_channels: u32,
    /// Actual negotiated speaker layout.
    pub input_speaker_mask: u32,
    /// Output-channel to input-channel order.
    pub channel_map: Vec<u32>,
}

/// Durable explicit consent/bounds, written before Record. An ordinary
/// capture stage omits this field and cannot acquire handle semantics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandleStageManifest {
    /// Originating Project identity.
    pub project_id: ProjectId,
    /// Existing aligned recording epoch.
    pub clock_epoch: ClockEpochId,
    /// Actual common input clock domain.
    pub domain: u64,
    /// Exact user request (no hidden default retention).
    pub request: HandleRequest,
    /// Effective clamped non-loop authorization.
    pub window: HandleWindow,
    /// Total PCM byte ceiling across all targets.
    pub pcm_bytes: u64,
    /// Ordered selected tap identities.
    pub targets: Vec<HandleStageTarget>,
}

/// One explicitly supplied device and its existing aligned input spec.
pub struct HandleInput<'a> {
    /// Actual injected device.
    pub device: &'a dyn Device,
    /// Negotiated-format request and all armed taps.
    pub spec: &'a InputStreamSpec,
}

/// Failure does not enlarge authorized PCM retention or create any source
/// or clip. A partial stage remains available for explicit raw review.
#[derive(Debug)]
pub enum HandleCaptureError {
    /// Invalid selection/identity or inconsistent durable evidence.
    Invalid(&'static str),
    /// Preparation rejected consent/capacity/window.
    Gate(HandleGateError),
    /// Input open/format/domain error.
    Bind(InputBindError),
    /// Backend Record start failure.
    Device(DeviceError),
    /// Staging creation failure.
    Stage(StagingError),
    /// Writer or independent journal verification failure.
    Writer(WriterError),
    /// I/O failure.
    Io(io::Error),
    /// Stop evidence encode/decode failure.
    Receipt(serde_json::Error),
}

impl fmt::Display for HandleCaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
            Self::Gate(error) => write!(f, "{error}"),
            Self::Bind(error) => write!(f, "{error}"),
            Self::Device(error) => write!(f, "{error}"),
            Self::Stage(error) => write!(f, "{error}"),
            Self::Writer(error) => write!(f, "{error}"),
            Self::Io(error) => write!(f, "{error}"),
            Self::Receipt(error) => write!(f, "{error}"),
        }
    }
}
impl std::error::Error for HandleCaptureError {}

/// Durable role and packed-source provenance. Only Body contains project
/// ticks; handles do not create ordinary placement spans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedHandleSpan {
    /// Pre/Body/Post role, re-derived from the explicit stage window.
    pub role: CaptureRole,
    /// Recording-relative interval.
    pub session: SessionRange,
    /// Packed PCM interval (half-open).
    pub source: Range<u64>,
    /// Existing Punch body ticks, absent for handles.
    pub body_ticks: Option<(MusicalTick, MusicalTick)>,
}

/// Revalidated stream state, not a Project commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleCaptureStatus {
    /// Explicit successful Stop with full verified Punch Body.
    BodyComplete,
    /// Explicitly retained verified prefix for review (including early stop
    /// before body completion or cancelled/faulted/incomplete stage).
    RecoverablePrefix,
    /// No verified raw frames.
    Empty,
}

/// Reopened raw evidence for one stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandleStreamReceipt {
    /// Finalized and independently revalidated raw prefix.
    pub finalized: FinalizedSourceRef,
    /// Explicit capture status.
    pub status: HandleCaptureStatus,
    /// Ordered exact role/source interval rows.
    pub spans: Vec<VerifiedHandleSpan>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum StopKind {
    Stopped,
    Cancelled,
    DeviceFailure,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StopStream {
    stream_index: u16,
    source_frames: u64,
    raw_sha256: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HandleStop {
    disposition: StopKind,
    fault_bits: u32,
    selection_sha256: String,
    streams: Vec<StopStream>,
}

fn manifest_sha(area: &StagingArea) -> Result<String, HandleCaptureError> {
    let bytes = serde_json::to_vec(&area.manifest).map_err(HandleCaptureError::Receipt)?;
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

fn selected_targets(
    body: &PreparedRecordingPlan,
    inputs: &[HandleInput<'_>],
) -> Result<Vec<HandleStageTarget>, HandleCaptureError> {
    if inputs.is_empty() || body.targets.is_empty() {
        return Err(HandleCaptureError::Invalid(
            "handle capture selection mismatch",
        ));
    }
    let mut selected = BTreeMap::new();
    for input in inputs {
        let spec = input.spec;
        if spec.clock_epoch != body.clock_epoch
            || spec.max_block_frames != body.max_block_frames
            || spec.config.format.sample_rate.get() != body.sample_rate
        {
            return Err(HandleCaptureError::Invalid(
                "handle clock/rate/block contract mismatch",
            ));
        }
        for tap in &spec.taps {
            if tap.binding.arm != ArmState::On {
                continue;
            }
            let index = usize::from(tap.stream_index);
            let target = body
                .targets
                .get(index)
                .ok_or(HandleCaptureError::Invalid("unknown handle target"))?;
            if tap.session_end != body.session_end
                || tap.budget != body.budget
                || usize::try_from(target.channels).ok() != Some(tap.binding.channel_map.len())
            {
                return Err(HandleCaptureError::Invalid(
                    "handle target identity mismatch",
                ));
            }
            let layout = spec.config.format.layout;
            let row = HandleStageTarget {
                stream_index: tap.stream_index,
                input_channels: layout.channels(),
                input_speaker_mask: layout.speaker_mask().bits(),
                channel_map: tap.binding.channel_map.channels().to_vec(),
            };
            if selected.insert(tap.stream_index, row).is_some() {
                return Err(HandleCaptureError::Invalid("duplicate handle target"));
            }
        }
    }
    if selected.len() != body.targets.len() {
        return Err(HandleCaptureError::Invalid(
            "missing handle input selection",
        ));
    }
    Ok(selected.into_values().collect())
}

fn validate_manifest(area: &StagingArea) -> Result<&HandleStageManifest, HandleCaptureError> {
    let stage = area
        .manifest
        .punch_handles
        .as_ref()
        .ok_or(HandleCaptureError::Invalid("not a punch handle stage"))?;
    let w = stage.window;
    if area.manifest.native_clock.is_some()
        || area.manifest.pcm_format != PCM_FORMAT
        || area.manifest.sample_rate == 0
        || stage.domain == ClockDomainId::UNKNOWN.get()
        || stage.request.retention != Some(HandleRetention::KeepForReview)
        || (stage.request.pre_frames == 0 && stage.request.post_frames == 0)
        || w.capture_start.value() < 0
        || w.capture_start > w.body_start
        || w.body_start >= w.body_end
        || w.body_end > w.capture_end
        || (w.body_start.value() - w.capture_start.value()).cast_unsigned()
            > stage.request.pre_frames
        || (w.capture_end.value() - w.body_end.value()).cast_unsigned() > stage.request.post_frames
        || stage.targets.len() != area.manifest.streams.len()
        || stage.targets.is_empty()
    {
        return Err(HandleCaptureError::Invalid(
            "invalid explicit handle stage metadata",
        ));
    }
    let mut channels = 0u64;
    for (index, (target, stream)) in stage.targets.iter().zip(&area.manifest.streams).enumerate() {
        if usize::from(target.stream_index) != index
            || stream.stream_index != target.stream_index
            || target.input_speaker_mask.count_ones() != target.input_channels
            || target.channel_map.len() != usize::try_from(stream.channels).unwrap_or(usize::MAX)
            || target.channel_map.is_empty()
            || target
                .channel_map
                .iter()
                .any(|&ch| ch >= target.input_channels)
        {
            return Err(HandleCaptureError::Invalid("invalid handle stage target"));
        }
        channels = channels
            .checked_add(u64::from(stream.channels))
            .ok_or(HandleCaptureError::Invalid("handle channel bound overflow"))?;
    }
    let bytes = (w.capture_end.value() - w.capture_start.value())
        .cast_unsigned()
        .checked_mul(channels)
        .and_then(|samples| samples.checked_mul(4));
    if bytes != Some(stage.pcm_bytes) || stage.pcm_bytes > stage.request.max_pcm_bytes {
        return Err(HandleCaptureError::Invalid(
            "handle retention byte bound mismatch",
        ));
    }
    Ok(stage)
}

/// Opened, but never authorized, handle inputs. This allows the App to
/// retain its existing device-open-before-Project-mutation contract while
/// binding the actual stable Project session/stream IDs afterward.
pub struct PreparedPunchCapture {
    input: InputSession,
    ends: Vec<TapWriterEnds>,
    plan: PunchHandlePlan,
    enabled: Arc<AtomicBool>,
    targets: Vec<HandleStageTarget>,
    project_targets: Vec<(LaneId, u32)>,
    clock_epoch: ClockEpochId,
    sample_rate: u32,
}

impl PreparedPunchCapture {
    /// Validate consent and open all selected same-clock inputs with the
    /// shared Record gate closed. No writer or raw stage is created.
    /// # Errors
    /// Invalid plan/selection or actual input open/format/domain.
    pub fn prepare(
        body: &PreparedRecordingPlan,
        request: HandleRequest,
        inputs: &[HandleInput<'_>],
    ) -> Result<Self, HandleCaptureError> {
        let plan = PunchHandlePlan::prepare(body, request)
            .map_err(HandleCaptureError::Gate)?
            .ok_or(HandleCaptureError::Invalid(
                "zero handles use ordinary recording",
            ))?;
        let targets = selected_targets(body, inputs)?;
        let first = inputs
            .first()
            .ok_or(HandleCaptureError::Invalid("no handle input"))?;
        let enabled = Arc::new(AtomicBool::new(false));
        let (mut input, mut ends) =
            InputSession::open_handle_capture(first.device, first.spec, Arc::clone(&enabled))
                .map_err(HandleCaptureError::Bind)?;
        for next in &inputs[1..] {
            ends.extend(
                input
                    .add(next.device, next.spec)
                    .map_err(HandleCaptureError::Bind)?,
            );
        }
        if input.adapters()[0].stream().clock_domain() == ClockDomainId::UNKNOWN {
            return Err(HandleCaptureError::Invalid(
                "unknown Punch input clock domain",
            ));
        }
        let project_targets = body
            .targets
            .iter()
            .map(|target| (target.lane_id, target.channels))
            .collect();
        Ok(Self {
            input,
            ends,
            plan,
            enabled,
            targets,
            project_targets,
            clock_epoch: body.clock_epoch,
            sample_rate: body.sample_rate,
        })
    }

    /// Bind the actual registered Project recording IDs, create the durable
    /// immutable stage and existing writers. Record remains unauthorized.
    /// # Errors
    /// Stage identity/configuration mismatch, stage/writer/IO failure.
    pub fn bind_stage(
        self,
        project_id: ProjectId,
        root: &Path,
        cfg: &StagingSessionConfig,
    ) -> Result<PunchCaptureSession, HandleCaptureError> {
        if cfg.sample_rate != self.sample_rate
            || cfg.streams.len() != self.project_targets.len()
            || cfg
                .streams
                .iter()
                .zip(&self.project_targets)
                .zip(&self.targets)
                .any(|((stream, (lane, channels)), selected)| {
                    stream.stream_index != selected.stream_index
                        || CaptureStreamId::from_tagged(&stream.capture_stream_id).is_err()
                        || stream.lane_id != lane.to_tagged()
                        || stream.channels != *channels
                })
        {
            return Err(HandleCaptureError::Invalid(
                "handle staged target identity mismatch",
            ));
        }
        let stage = HandleStageManifest {
            project_id,
            clock_epoch: self.clock_epoch,
            domain: self.input.adapters()[0].stream().clock_domain().get(),
            request: self.plan.request(),
            window: self.plan.window(),
            pcm_bytes: self.plan.pcm_bytes(),
            targets: self.targets,
        };
        let area = StagingArea::create_punch_handles(root, cfg, stage)
            .map_err(HandleCaptureError::Stage)?;
        validate_manifest(&area)?;
        let mut writers = BTreeMap::new();
        for end in self.ends {
            let config = cfg.streams.get(usize::from(end.stream_index)).ok_or(
                HandleCaptureError::Invalid("handle writer selection missing"),
            )?;
            let writer =
                StreamWriter::create(&area, config.clone(), end.ends, self.input.fault().clone())
                    .map_err(HandleCaptureError::Writer)?;
            writers.insert(end.stream_index, writer);
        }
        if writers.len() != cfg.streams.len() {
            return Err(HandleCaptureError::Invalid(
                "handle writer set is incomplete",
            ));
        }
        Ok(PunchCaptureSession {
            area,
            input: self.input,
            plan: self.plan,
            writers,
            enabled: self.enabled,
            attempted: false,
            stopped: false,
        })
    }
}

/// Non-RT owner of the existing same-clock input/session/engine/writers.
/// Only its explicit Record authorization can admit callback work.
pub struct PunchCaptureSession {
    area: StagingArea,
    input: InputSession,
    plan: PunchHandlePlan,
    writers: BTreeMap<u16, StreamWriter>,
    enabled: Arc<AtomicBool>,
    attempted: bool,
    stopped: bool,
}

impl PunchCaptureSession {
    /// Open all existing aligned input adapters with a closed shared gate.
    /// Zero handles are not a new mode; callers use ordinary capture instead.
    ///
    /// # Errors
    /// Invalid/unsupported explicit selection, input open, stage or writer.
    pub fn open(
        project_id: ProjectId,
        root: &Path,
        body: &PreparedRecordingPlan,
        request: HandleRequest,
        cfg: &StagingSessionConfig,
        inputs: &[HandleInput<'_>],
    ) -> Result<Self, HandleCaptureError> {
        // Preserve the existing direct worker entry's no-open-on-invalid
        // staged identity contract. The split App entry obtains its actual
        // Project IDs after prepare, never by guessing them.
        if cfg.sample_rate != body.sample_rate
            || cfg.streams.len() != body.targets.len()
            || cfg
                .streams
                .iter()
                .zip(&body.targets)
                .enumerate()
                .any(|(i, (stream, target))| {
                    usize::from(stream.stream_index) != i
                        || CaptureStreamId::from_tagged(&stream.capture_stream_id).is_err()
                        || stream.lane_id != target.lane_id.to_tagged()
                        || stream.channels != target.channels
                })
        {
            return Err(HandleCaptureError::Invalid(
                "handle staged target identity mismatch",
            ));
        }
        PreparedPunchCapture::prepare(body, request, inputs)?.bind_stage(project_id, root, cfg)
    }

    /// Explicit Record. The callback gate is shared by every input.
    ///
    /// # Errors
    /// Repeated start, prior input fault or backend failure. After a
    /// backend failure Stop can still classify preserved authorized data.
    pub fn start(&mut self) -> Result<(), HandleCaptureError> {
        if self.attempted || self.stopped {
            return Err(HandleCaptureError::Invalid(
                "handle capture is not startable",
            ));
        }
        self.attempted = true;
        if self.input.fault().is_faulted() {
            return Err(HandleCaptureError::Invalid("handle input already faulted"));
        }
        self.enabled.store(true, Ordering::Release);
        for adapter in self.input.adapters() {
            if let Err(error) = adapter.stream().start() {
                self.enabled.store(false, Ordering::Release);
                self.input.fault().set(FAULT_CONTRACT);
                return Err(HandleCaptureError::Device(error));
            }
        }
        Ok(())
    }

    /// Drain prior authorized input work. Existing bounded `CaptureEngine`
    /// retains only the frozen handle window, not the preceding queue.
    pub fn pump(&mut self) {
        if !self.attempted {
            return;
        }
        let domain = self.area.manifest.punch_handles.as_ref().map(|s| s.domain);
        for adapter in self.input.adapters() {
            adapter.verify_format();
            if domain != Some(adapter.stream().clock_domain().get()) {
                self.input.fault().set(FAULT_EPOCH_DISCONTINUITY);
            }
        }
        self.input.pump_all(self.plan.capture_scheduler());
        for writer in self.writers.values_mut() {
            writer.pump();
        }
    }

    /// Current capture fault bits, without clearing the latch.
    #[must_use]
    pub fn fault_bits(&self) -> u32 {
        self.input.fault().bits()
    }

    /// Durable checkpoint of all selected streams.
    ///
    /// # Errors
    /// Not recording or writer synchronization failure.
    pub fn checkpoint(&mut self) -> Result<(), HandleCaptureError> {
        if !self.attempted || self.stopped {
            return Err(HandleCaptureError::Invalid("handle recording inactive"));
        }
        self.pump();
        for writer in self.writers.values_mut() {
            writer.checkpoint().map_err(HandleCaptureError::Writer)?;
        }
        Ok(())
    }

    /// Immutable actual stage selection for explicit review.
    #[must_use]
    pub const fn area(&self) -> &StagingArea {
        &self.area
    }

    /// Finish the captured prefix; no new callback work after Stop.
    ///
    /// # Errors
    /// Invalid lifecycle or durable verification failure.
    pub fn finish(self) -> Result<Vec<HandleStreamReceipt>, HandleCaptureError> {
        self.end(false)
    }

    /// Explicit cancellation: keep only the recorded authorized prefix for
    /// review. No automatic Source/Clip/placement.
    ///
    /// # Errors
    /// Durable stage finalization/verification failure.
    pub fn cancel(self) -> Result<Vec<HandleStreamReceipt>, HandleCaptureError> {
        self.end(true)
    }

    fn end(mut self, cancelled: bool) -> Result<Vec<HandleStreamReceipt>, HandleCaptureError> {
        if !self.attempted && !cancelled {
            return Err(HandleCaptureError::Invalid(
                "handle capture has not started",
            ));
        }
        // Revoke every input before the first device Stop can block.
        self.enabled.store(false, Ordering::Release);
        let mut failed = false;
        if self.attempted {
            for adapter in self.input.adapters() {
                failed |= adapter.stream().stop().is_err();
            }
        }
        self.stopped = true;
        self.pump();
        if failed {
            self.input.fault().set(FAULT_CONTRACT);
        }
        let fault_bits = self.input.fault().bits();
        let disposition = if failed {
            StopKind::DeviceFailure
        } else if cancelled {
            StopKind::Cancelled
        } else {
            StopKind::Stopped
        };
        if disposition != StopKind::Stopped || fault_bits != 0 {
            self.area
                .record_capture_fault(&format!("handle {disposition:?}, fault={fault_bits:#x}"))
                .map_err(HandleCaptureError::Io)?;
        }
        let mut streams = Vec::new();
        for writer in self.writers.values_mut() {
            let fin = writer
                .finalize(
                    &self.area.manifest.session_id,
                    self.area.manifest.sample_rate,
                )
                .map_err(HandleCaptureError::Writer)?;
            streams.push(StopStream {
                stream_index: fin.stream_index,
                source_frames: fin.source_frames,
                raw_sha256: fin.verified_sha256,
            });
        }
        let stop = HandleStop {
            disposition,
            fault_bits,
            selection_sha256: manifest_sha(&self.area)?,
            streams,
        };
        let bytes = serde_json::to_vec(&stop).map_err(HandleCaptureError::Receipt)?;
        publish_atomic_create_new(&self.area.session_dir.join("handle-stop.json"), &bytes)
            .map_err(HandleCaptureError::Io)?;
        inspect_punch_capture(&self.area)
    }
}
impl Drop for PunchCaptureSession {
    fn drop(&mut self) {
        self.enabled.store(false, Ordering::Release);
        if self.attempted && !self.stopped {
            for adapter in self.input.adapters() {
                let _ = adapter.stream().stop();
            }
        }
    }
}

fn classify_role(
    w: HandleWindow,
    span: &FinalizedSpan,
) -> Result<(CaptureRole, Option<(MusicalTick, MusicalTick)>), HandleCaptureError> {
    if span.session_start >= w.capture_start.value() && span.session_end <= w.body_start.value() {
        if span.project_in != 0 || span.project_out != 0 {
            return Err(HandleCaptureError::Invalid(
                "leading handle claims project placement",
            ));
        }
        Ok((CaptureRole::Pre, None))
    } else if span.session_start >= w.body_start.value() && span.session_end <= w.body_end.value() {
        if span.project_out < span.project_in {
            return Err(HandleCaptureError::Invalid("inverted body projection"));
        }
        Ok((
            CaptureRole::Body,
            Some((
                MusicalTick::new(span.project_in),
                MusicalTick::new(span.project_out),
            )),
        ))
    } else if span.session_start >= w.body_end.value() && span.session_end <= w.capture_end.value()
    {
        if span.project_in != 0 || span.project_out != 0 {
            return Err(HandleCaptureError::Invalid(
                "trailing handle claims project placement",
            ));
        }
        Ok((CaptureRole::Post, None))
    } else {
        Err(HandleCaptureError::Invalid(
            "span outside a single authorized handle role",
        ))
    }
}

fn verified_roles(
    stage: &HandleStageManifest,
    fin: &FinalizedSourceRef,
) -> Result<(Vec<VerifiedHandleSpan>, u64), HandleCaptureError> {
    let mut session = stage.window.capture_start.value();
    let mut source = 0u64;
    let mut body_frames = 0u64;
    let bytes_per_frame = u64::from(fin.channels) * 4;
    let mut spans = Vec::with_capacity(fin.spans.len());
    for span in &fin.spans {
        let frames = span
            .session_end
            .checked_sub(span.session_start)
            .and_then(|n| u64::try_from(n).ok())
            .filter(|&n| n > 0)
            .ok_or(HandleCaptureError::Invalid("invalid handle span length"))?;
        let end = source
            .checked_add(frames)
            .ok_or(HandleCaptureError::Invalid("handle source overflow"))?;
        if span.pass_index != 0
            || span.session_start != session
            || u64::try_from(span.source_start).ok() != Some(source)
            || u64::try_from(span.source_end).ok() != Some(end)
            || source.checked_mul(bytes_per_frame) != Some(span.media_offset)
            || frames.checked_mul(bytes_per_frame) != Some(span.media_len)
        {
            return Err(HandleCaptureError::Invalid(
                "noncontiguous handle source/session/bytes",
            ));
        }
        let (role, body_ticks) = classify_role(stage.window, span)?;
        if role == CaptureRole::Body {
            body_frames = body_frames
                .checked_add(frames)
                .ok_or(HandleCaptureError::Invalid("body frame overflow"))?;
        }
        let frame = |n| {
            SessionFrame::new(n).map_err(|_| HandleCaptureError::Invalid("invalid handle frame"))
        };
        spans.push(VerifiedHandleSpan {
            role,
            session: SessionRange::try_new(frame(span.session_start)?, frame(span.session_end)?)
                .map_err(|_| HandleCaptureError::Invalid("invalid handle range"))?,
            source: source..end,
            body_ticks,
        });
        session = span.session_end;
        source = end;
    }
    if source != fin.source_frames
        || source.checked_mul(bytes_per_frame) != Some(fin.media_byte_len)
    {
        return Err(HandleCaptureError::Invalid("handle source length mismatch"));
    }
    Ok((spans, body_frames))
}

fn verify_finalized(
    area: &StagingArea,
    fin: &FinalizedSourceRef,
) -> Result<bool, HandleCaptureError> {
    let stream = area
        .stream(fin.stream_index)
        .ok_or(HandleCaptureError::Invalid(
            "unknown handle finalized stream",
        ))?;
    if fin.schema_version != STAGING_SCHEMA_VERSION
        || fin.session_id != area.manifest.session_id
        || fin.capture_stream_id != stream.capture_stream_id
        || fin.lane_id != stream.lane_id
        || fin.sample_rate != area.manifest.sample_rate
        || fin.channels != stream.channels
        || fin.pcm_format != PCM_FORMAT
        || fin.media != stream.media
    {
        return Err(HandleCaptureError::Invalid(
            "handle finalized identity mismatch",
        ));
    }
    let journal = area.journal_path(fin.stream_index);
    let replay = replay_journal(&fs::read(&journal).map_err(HandleCaptureError::Io)?);
    let checkpoint = replay
        .records
        .iter()
        .find(|r| r.seq == fin.journal_seq)
        .and_then(|r| {
            if let RecordPayload::Checkpoint(c) = &r.payload {
                Some(*c)
            } else {
                None
            }
        })
        .ok_or(HandleCaptureError::Invalid("handle checkpoint missing"))?;
    if checkpoint.checkpoint_index != fin.checkpoint_index
        || checkpoint.media_len != fin.media_byte_len
        || checkpoint.source_frames != fin.source_frames
        || IntegrityDigest(checkpoint.digest_fold).to_hex() != fin.digest
    {
        return Err(HandleCaptureError::Invalid("handle checkpoint mismatch"));
    }
    let frontier = DurableFrontier {
        seq: fin.journal_seq,
        checkpoint_index: checkpoint.checkpoint_index,
        media_len: checkpoint.media_len,
        source_frames: checkpoint.source_frames,
        digest_fold: IntegrityDigest(checkpoint.digest_fold),
    };
    let media = area.media_path(fin.stream_index);
    let verified = verify_stream(&media, &journal, frontier, fin.channels)
        .map_err(HandleCaptureError::Writer)?;
    let sha =
        verified_prefix_sha256(&media, fin.media_byte_len).map_err(HandleCaptureError::Writer)?;
    if fin.verified_sha256.as_deref() != Some(sha.as_str()) || verified.spans != fin.spans {
        return Err(HandleCaptureError::Invalid(
            "handle verified raw bytes/roles mismatch",
        ));
    }
    Ok(replay.stop == crate::StopReason::CleanEnd
        && verified.validated_tail_bytes == 0
        && verified.unverified_tail_bytes == 0)
}

/// Independently reopen the actual durable journal and raw PCM. Unknown
/// stop evidence is review-only; no Project/Clip is generated here.
///
/// # Errors
/// Missing stage/ref, corrupt identity/journal/media/stop receipt.
pub fn inspect_punch_capture(
    area: &StagingArea,
) -> Result<Vec<HandleStreamReceipt>, HandleCaptureError> {
    let session = synvelis_project::RecordingSessionId::from_tagged(&area.manifest.session_id)
        .map_err(|_| HandleCaptureError::Invalid("invalid handle session tag"))?;
    let reopened = StagingArea::open(&area.root, session).map_err(HandleCaptureError::Stage)?;
    if reopened.manifest != area.manifest || reopened.session_dir != area.session_dir {
        return Err(HandleCaptureError::Invalid(
            "handle stage selection changed",
        ));
    }
    let stage = validate_manifest(area)?;
    let stop = match fs::read(area.session_dir.join("handle-stop.json")) {
        Ok(bytes) => Some(
            serde_json::from_slice::<HandleStop>(&bytes).map_err(HandleCaptureError::Receipt)?,
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(HandleCaptureError::Io(error)),
    };
    if let Some(stop) = &stop
        && (stop.selection_sha256 != manifest_sha(area)?
            || stop.streams.len() != stage.targets.len())
    {
        return Err(HandleCaptureError::Invalid(
            "handle stop selection mismatch",
        ));
    }
    let mut receipts = Vec::new();
    let full_body =
        (stage.window.body_end.value() - stage.window.body_start.value()).cast_unsigned();
    for (index, result) in load_finalized(area).into_iter().enumerate() {
        let fin = result.finalized.ok_or(HandleCaptureError::Invalid(
            "handle finalized receipt missing",
        ))?;
        let clean = verify_finalized(area, &fin)?;
        let (spans, body_frames) = verified_roles(stage, &fin)?;
        if let Some(stop) = &stop
            && stop.streams.get(index)
                != Some(&StopStream {
                    stream_index: fin.stream_index,
                    source_frames: fin.source_frames,
                    raw_sha256: fin.verified_sha256.clone(),
                })
        {
            return Err(HandleCaptureError::Invalid(
                "handle stop raw receipt mismatch",
            ));
        }
        let status = if fin.source_frames == 0 {
            HandleCaptureStatus::Empty
        } else if clean
            && body_frames == full_body
            && fin.outcome == FinalizedOutcome::Complete
            && !area.capture_fault_marker_exists()
            && stop
                .as_ref()
                .is_some_and(|s| s.disposition == StopKind::Stopped && s.fault_bits == 0)
        {
            HandleCaptureStatus::BodyComplete
        } else {
            HandleCaptureStatus::RecoverablePrefix
        };
        receipts.push(HandleStreamReceipt {
            finalized: fin,
            status,
            spans,
        });
    }
    if receipts.len() != stage.targets.len() {
        return Err(HandleCaptureError::Invalid("incomplete handle receipt set"));
    }
    Ok(receipts)
}

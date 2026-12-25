//! Explicit, unplaced native input capture. Each worker uses its own device
//! frame axis, clock epoch, fault latch, buffer pool and durable journal. No
//! Project tempo/clock relation is inferred from a device's nominal rate.

#![allow(clippy::module_name_repetitions)]

use std::{
    fmt, fs, io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use ruviform_audio_core::device::{Device, DeviceError, InputStreamConfig};
use ruviform_media_core::ClockDomainId;
use serde::{Deserialize, Serialize};
use synvelis_project::{
    CaptureStreamId, ClockEpochId, LaneId, ProjectId, RecordingSessionId, SessionFrame,
};

use crate::{
    ArmState, BufferBudget, ChannelMap, ChunkSink, FAULT_CONTRACT, FAULT_EPOCH_DISCONTINUITY,
    FaultLatch, FinalizedOutcome, FinalizedSourceRef, InputAdapter, InputBindError, InputBinding,
    InputStreamSpec, InputTapSpec, MonitorState, RecordPayload, StagingArea, StagingError,
    StagingSessionConfig, StagingStreamConfig, StreamWriter, WriterError,
    crc32::IntegrityDigest,
    gate::GateScheduler,
    load_finalized,
    recovery::{recover_finalize, verify_stream},
    replay_journal,
    staging::{NativeStageClock, PCM_FORMAT, publish_atomic_create_new},
    writer::{DurableFrontier, verified_prefix_sha256},
};

/// Explicitly selected source identity, negotiated format and storage bounds.
#[derive(Clone, Debug)]
pub struct NativeCaptureSpec {
    /// Originating project, not an alignment authority.
    pub project_id: ProjectId,
    /// Batch/session identity shared by independent streams.
    pub session_id: RecordingSessionId,
    /// Unique stream identity in the batch.
    pub stream_id: CaptureStreamId,
    /// Intended lane (no placement is created).
    pub lane_id: LaneId,
    /// Independent capture lifetime ID. Never reused after restart.
    pub clock_epoch: ClockEpochId,
    /// Stream index within the batch; staging is separate for each stream.
    pub stream_index: u16,
    /// Selected native F32 callback format.
    pub config: InputStreamConfig,
    /// Native channels retained, in source-channel order.
    pub channel_map: ChannelMap,
    /// Maximum authorized frames retained by this stream.
    pub max_frames: u64,
    /// Callback and writer pool bounds.
    pub budget: BufferBudget,
    /// Maximum data callback frames.
    pub max_block_frames: u32,
    /// Maximum queued callback blocks.
    pub callback_queue: usize,
}

/// Outcome never promotes a damaged/interrupted prefix into completed capture.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeCaptureStatus {
    /// A successful explicit stop and fully verified nonempty prefix.
    Complete,
    /// Durable audio exists, but capture completion was not established.
    RecoverablePrefix,
    /// No audio was verified; there is no source to adopt.
    Empty,
}

/// A verified native stream observation; placement is intentionally absent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeCaptureReceipt {
    /// Immutable clock and selection evidence from the opened stream.
    pub clock: NativeStageClock,
    /// Stream identity, actual raw frame count, and verified raw digest.
    pub finalized: FinalizedSourceRef,
    /// Actual first device frame position, absent for an empty capture.
    pub first_input_frame: Option<u64>,
    /// Exclusive end of the verified native frame interval.
    pub end_input_frame: Option<u64>,
    /// Recording fail-stop classification; absent after unobserved shutdown.
    pub fault_bits: Option<u32>,
    /// Completion classification.
    pub status: NativeCaptureStatus,
}

/// Native capture failure, preserving the underlying subsystem's diagnostic.
#[derive(Debug)]
pub enum NativeCaptureError {
    /// Invalid request or contradictory persisted observation.
    Invalid(&'static str),
    /// Input adapter refused the selected stream.
    Input(InputBindError),
    /// Device lifecycle error.
    Device(DeviceError),
    /// Staging operation failed.
    Stage(StagingError),
    /// Writer verification/finalization failed.
    Writer(WriterError),
    /// File access/publication failed.
    Io(io::Error),
    /// Receipt encoding/decoding error.
    Receipt(serde_json::Error),
}

impl fmt::Display for NativeCaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
            Self::Input(error) => write!(f, "native input: {error}"),
            Self::Device(error) => write!(f, "native device: {error}"),
            Self::Stage(error) => write!(f, "native stage: {error}"),
            Self::Writer(error) => write!(f, "native writer: {error}"),
            Self::Io(error) => write!(f, "native I/O: {error}"),
            Self::Receipt(error) => write!(f, "native receipt: {error}"),
        }
    }
}

impl std::error::Error for NativeCaptureError {}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeStop {
    stopped: bool,
    fault_bits: u32,
    raw_sha256: Option<String>,
    source_frames: u64,
}

/// One explicit native stream worker. Multiple workers may run together
/// without sharing clocks, rate conversion, gates or fail-stop state.
pub struct NativeCapture {
    area: StagingArea,
    adapter: InputAdapter,
    writer: StreamWriter,
    scheduler: GateScheduler,
    enabled: Arc<AtomicBool>,
    attempted_start: bool,
    stopped: bool,
}

impl NativeCapture {
    /// Open but do not record. A separate immutable stage per worker permits
    /// distinct actual sample rates. No sample is retained before `start`.
    /// # Errors
    /// Invalid bounds/binding, unknown domain, format mismatch, or I/O.
    pub fn open(
        root: &Path,
        device: &dyn Device,
        spec: &NativeCaptureSpec,
    ) -> Result<Self, NativeCaptureError> {
        let end = validate_request(spec)?;
        let enabled = Arc::new(AtomicBool::new(false));
        let fault = FaultLatch::new();
        let input = InputStreamSpec {
            config: spec.config,
            clock_epoch: spec.clock_epoch,
            max_block_frames: spec.max_block_frames,
            callback_queue: spec.callback_queue,
            taps: vec![InputTapSpec {
                binding: InputBinding {
                    channel_map: spec.channel_map.clone(),
                    arm: ArmState::On,
                    monitor: MonitorState::Off,
                },
                stream_index: spec.stream_index,
                session_end: end,
                budget: spec.budget,
            }],
        };
        let mut opened =
            InputAdapter::open_native(device, &input, fault.clone(), Arc::clone(&enabled))
                .map_err(NativeCaptureError::Input)?;
        let format = opened.adapter.stream().format();
        let channels = u32::try_from(spec.channel_map.len())
            .map_err(|_| NativeCaptureError::Invalid("channel count overflow"))?;
        let input_channels = format.layout.channels();
        let config = StagingStreamConfig {
            stream_index: spec.stream_index,
            capture_stream_id: spec.stream_id.to_tagged(),
            lane_id: spec.lane_id.to_tagged(),
            channels,
        };
        let area = StagingArea::create_native(
            root,
            &StagingSessionConfig {
                session_id: spec.session_id,
                sample_rate: format.sample_rate.get(),
                streams: vec![config.clone()],
            },
            NativeStageClock {
                project_id: spec.project_id,
                domain: opened.adapter.stream().clock_domain().get(),
                epoch: spec.clock_epoch,
                max_frames: spec.max_frames,
                input_channels,
                input_speaker_mask: Some(format.layout.speaker_mask().bits()),
                channel_map: spec.channel_map.channels().to_vec(),
            },
        )
        .map_err(NativeCaptureError::Stage)?;
        let ends = opened
            .writer_ends
            .pop()
            .ok_or(NativeCaptureError::Invalid("native writer missing"))?;
        let writer = StreamWriter::create(&area, config, ends.ends, fault)
            .map_err(NativeCaptureError::Writer)?;
        Ok(Self {
            area,
            adapter: opened.adapter,
            writer,
            scheduler: GateScheduler::native(end),
            enabled,
            attempted_start: false,
            stopped: false,
        })
    }

    /// Explicit one-shot recording authorization. Restart requires a new epoch and stage.
    /// # Errors
    /// Repeated start or backend refusal.
    pub fn start(&mut self) -> Result<(), NativeCaptureError> {
        if self.attempted_start {
            return Err(NativeCaptureError::Invalid(
                "native capture is not startable",
            ));
        }
        // An explicit attempt may find a device already invalidated. The
        // owner can still close it and classify a zero-length native receipt.
        self.attempted_start = true;
        if self.adapter.is_faulted() {
            return Err(NativeCaptureError::Invalid(
                "native capture failed before start",
            ));
        }
        self.enabled.store(true, Ordering::Release);
        if let Err(error) = self.adapter.stream().start() {
            self.enabled.store(false, Ordering::Release);
            self.adapter.fault().set(FAULT_CONTRACT);
            return Err(NativeCaptureError::Device(error));
        }
        Ok(())
    }

    /// Drain only this stream on the non-RT worker, preserving independent faults.
    pub fn pump(&mut self) {
        if !self.attempted_start {
            return;
        }
        self.adapter.verify_format();
        if self
            .area
            .manifest
            .native_clock
            .as_ref()
            .is_none_or(|clock| self.adapter.stream().clock_domain().get() != clock.domain)
        {
            self.adapter.fault().set(FAULT_EPOCH_DISCONTINUITY);
        }
        self.adapter.pump(&self.scheduler);
        self.writer.pump();
    }

    /// Durable checkpoint, independent of other native streams.
    /// # Errors
    /// Writer synchronization or invalid lifecycle.
    pub fn checkpoint(&mut self) -> Result<(), NativeCaptureError> {
        if !self.attempted_start {
            return Err(NativeCaptureError::Invalid(
                "native capture has not started",
            ));
        }
        self.pump();
        self.writer
            .checkpoint()
            .map_err(NativeCaptureError::Writer)?;
        Ok(())
    }

    /// Read-only stage identity, for explicit restart/recovery selection.
    #[must_use]
    pub const fn area(&self) -> &StagingArea {
        &self.area
    }

    /// Current capture fault bits without blocking the callback.
    #[must_use]
    pub fn fault_bits(&self) -> u32 {
        self.adapter.fault().bits()
    }

    // A batch must close every authorization gate before the first worker
    // waits on a device stop or writes finalization evidence.
    pub(crate) fn request_stop(&self) {
        self.enabled.store(false, Ordering::Release);
    }

    /// Disable capture before stopping the device, drain, finalize and verify.
    /// A stop error is preserved as incomplete rather than reporting success.
    /// # Errors
    /// Invalid lifecycle or durable publication/verification failure. Raw
    /// data remains in staging for explicit recovery.
    pub fn stop(mut self) -> Result<NativeCaptureReceipt, NativeCaptureError> {
        if !self.attempted_start {
            return Err(NativeCaptureError::Invalid(
                "native capture has not started",
            ));
        }
        self.enabled.store(false, Ordering::Release);
        self.stopped = self.adapter.stream().stop().is_ok();
        self.pump();
        let fault_bits = self.adapter.fault().bits();
        if fault_bits != 0 || !self.stopped {
            self.area
                .record_capture_fault(&format!(
                    "native fault={fault_bits:#x}; stop={}",
                    self.stopped
                ))
                .map_err(NativeCaptureError::Io)?;
        }
        let fin = self
            .writer
            .finalize(
                &self.area.manifest.session_id,
                self.area.manifest.sample_rate,
            )
            .map_err(NativeCaptureError::Writer)?;
        let stop = NativeStop {
            stopped: self.stopped,
            fault_bits,
            raw_sha256: fin.verified_sha256.clone(),
            source_frames: fin.source_frames,
        };
        let bytes = serde_json::to_vec(&stop).map_err(NativeCaptureError::Receipt)?;
        publish_atomic_create_new(&self.area.session_dir.join("native-stop.json"), &bytes)
            .map_err(NativeCaptureError::Io)?;
        inspect_native(&self.area)
    }
}

impl Drop for NativeCapture {
    fn drop(&mut self) {
        self.enabled.store(false, Ordering::Release);
        if self.attempted_start && !self.stopped {
            let _ = self.adapter.stream().stop();
        }
    }
}

fn validate_request(spec: &NativeCaptureSpec) -> Result<SessionFrame, NativeCaptureError> {
    let b = spec.budget;
    if spec.max_frames == 0
        || spec.max_block_frames == 0
        || spec.callback_queue == 0
        || b.chunks == 0
        || b.filled_capacity == 0
        || b.filled_capacity > b.chunks
        || b.spans_per_chunk == 0
        || b.lookahead_spans == 0
        || b.chunk_frames < spec.max_block_frames
        || u32::try_from(b.chunks).is_err()
        || spec.channel_map.is_empty()
    {
        return Err(NativeCaptureError::Invalid("invalid native capture bounds"));
    }
    let channels = u64::try_from(spec.channel_map.len())
        .map_err(|_| NativeCaptureError::Invalid("channel count overflow"))?;
    if spec
        .max_frames
        .checked_mul(channels)
        .and_then(|samples| samples.checked_mul(4))
        .is_none()
    {
        return Err(NativeCaptureError::Invalid("native byte budget overflow"));
    }
    let end = i64::try_from(spec.max_frames)
        .map_err(|_| NativeCaptureError::Invalid("native frame budget overflow"))?;
    SessionFrame::new(end).map_err(|_| NativeCaptureError::Invalid("invalid native frame budget"))
}

fn verify_clock(area: &StagingArea) -> Result<&NativeStageClock, NativeCaptureError> {
    let clock = area
        .manifest
        .native_clock
        .as_ref()
        .ok_or(NativeCaptureError::Invalid("not NativeOnly staging"))?;
    if clock.domain == ClockDomainId::UNKNOWN.get()
        || clock.max_frames == 0
        || area.manifest.sample_rate == 0
        || area.manifest.streams.len() != 1
        || area.manifest.pcm_format != PCM_FORMAT
        || clock
            .input_speaker_mask
            .is_some_and(|mask| mask.count_ones() != clock.input_channels)
        || clock.channel_map.is_empty()
        || clock
            .channel_map
            .iter()
            .any(|&index| index >= clock.input_channels)
        || usize::try_from(area.manifest.streams[0].channels).ok() != Some(clock.channel_map.len())
    {
        return Err(NativeCaptureError::Invalid(
            "invalid native staging identity",
        ));
    }
    Ok(clock)
}

/// Read and independently reverify a finalized native journal's exact raw prefix.
/// No Project placement is generated. An absent stop receipt is incomplete.
/// # Errors
/// Missing/inconsistent `NativeOnly` stage, finalize evidence or bytes.
#[allow(clippy::too_many_lines)] // one sequential evidence reconciliation
pub fn inspect_native(area: &StagingArea) -> Result<NativeCaptureReceipt, NativeCaptureError> {
    let clock = verify_clock(area)?.clone();
    let stream = &area.manifest.streams[0];
    let fin = load_finalized(area)
        .pop()
        .and_then(|entry| entry.finalized)
        .ok_or(NativeCaptureError::Invalid("native finalize missing"))?;
    if fin.schema_version != crate::staging::STAGING_SCHEMA_VERSION
        || fin.session_id != area.manifest.session_id
        || fin.stream_index != stream.stream_index
        || fin.capture_stream_id != stream.capture_stream_id
        || fin.lane_id != stream.lane_id
        || fin.pcm_format != PCM_FORMAT
        || fin.sample_rate != area.manifest.sample_rate
        || fin.channels != stream.channels
        || fin.source_frames > clock.max_frames
        || fin.media != stream.media
        || fin.source_frames.checked_mul(u64::from(fin.channels) * 4) != Some(fin.media_byte_len)
    {
        return Err(NativeCaptureError::Invalid(
            "native finalized identity mismatch",
        ));
    }
    let journal_bytes =
        fs::read(area.journal_path(stream.stream_index)).map_err(NativeCaptureError::Io)?;
    let replay = replay_journal(&journal_bytes);
    let checkpoint = replay
        .records
        .iter()
        .find(|record| record.seq == fin.journal_seq)
        .and_then(|record| {
            if let RecordPayload::Checkpoint(value) = &record.payload {
                Some(*value)
            } else {
                None
            }
        })
        .ok_or(NativeCaptureError::Invalid("native checkpoint missing"))?;
    if checkpoint.checkpoint_index != fin.checkpoint_index
        || checkpoint.media_len != fin.media_byte_len
        || checkpoint.source_frames != fin.source_frames
        || IntegrityDigest(checkpoint.digest_fold).to_hex() != fin.digest
    {
        return Err(NativeCaptureError::Invalid("native checkpoint mismatch"));
    }
    let frontier = DurableFrontier {
        seq: fin.journal_seq,
        checkpoint_index: checkpoint.checkpoint_index,
        media_len: checkpoint.media_len,
        source_frames: checkpoint.source_frames,
        digest_fold: IntegrityDigest(checkpoint.digest_fold),
    };
    let media = area.media_path(stream.stream_index);
    let verified = verify_stream(
        &media,
        &area.journal_path(stream.stream_index),
        frontier,
        stream.channels,
    )
    .map_err(NativeCaptureError::Writer)?;
    let sha =
        verified_prefix_sha256(&media, fin.media_byte_len).map_err(NativeCaptureError::Writer)?;
    if fin.verified_sha256.as_deref() != Some(sha.as_str()) || verified.spans != fin.spans {
        return Err(NativeCaptureError::Invalid(
            "native verified content mismatch",
        ));
    }
    let mut first = None;
    let mut cursor = 0u64;
    for record in replay
        .records
        .iter()
        .take_while(|record| record.seq <= fin.journal_seq)
    {
        let RecordPayload::Chunk(chunk) = &record.payload else {
            continue;
        };
        let origin = *first.get_or_insert(chunk.first_input_frame);
        let local = i64::try_from(cursor)
            .map_err(|_| NativeCaptureError::Invalid("native frame overflow"))?;
        if origin.checked_add(cursor) != Some(chunk.first_input_frame)
            || chunk.session_start != local
            || chunk.spans.len() != 1
            || chunk.stored_frames == 0
            || chunk.stored_frames > chunk.block_frames
            || chunk.media_offset
                != cursor
                    .checked_mul(u64::from(fin.channels) * 4)
                    .ok_or(NativeCaptureError::Invalid("native byte overflow"))?
        {
            return Err(NativeCaptureError::Invalid("native frame discontinuity"));
        }
        let span = &chunk.spans[0];
        if span.pass_index != 0
            || span.project_in != 0
            || span.project_out != 0
            || span.session_start != local
            || span.source_start != local
            || span.frame_count != chunk.stored_frames
            || span.media_offset != chunk.media_offset
        {
            return Err(NativeCaptureError::Invalid(
                "native span claims alignment or discontinuity",
            ));
        }
        cursor = cursor
            .checked_add(u64::from(chunk.stored_frames))
            .ok_or(NativeCaptureError::Invalid("native frame overflow"))?;
    }
    if cursor != fin.source_frames {
        return Err(NativeCaptureError::Invalid(
            "native journal frame total mismatch",
        ));
    }
    let end = first
        .map(|origin| {
            origin
                .checked_add(cursor)
                .ok_or(NativeCaptureError::Invalid("native end frame overflow"))
        })
        .transpose()?;
    let stop = match fs::read(area.session_dir.join("native-stop.json")) {
        Ok(bytes) => Some(
            serde_json::from_slice::<NativeStop>(&bytes).map_err(NativeCaptureError::Receipt)?,
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(NativeCaptureError::Io(error)),
    };
    if stop
        .as_ref()
        .is_some_and(|stop| stop.raw_sha256 != fin.verified_sha256 || stop.source_frames != cursor)
    {
        return Err(NativeCaptureError::Invalid("native stop receipt mismatch"));
    }
    let status = if cursor == 0 {
        NativeCaptureStatus::Empty
    } else if fin.outcome == FinalizedOutcome::Complete
        && !area.capture_fault_marker_exists()
        && verified.validated_tail_bytes == 0
        && verified.unverified_tail_bytes == 0
        && replay.stop == crate::StopReason::CleanEnd
        && stop
            .as_ref()
            .is_some_and(|stop| stop.stopped && stop.fault_bits == 0)
    {
        NativeCaptureStatus::Complete
    } else {
        NativeCaptureStatus::RecoverablePrefix
    };
    Ok(NativeCaptureReceipt {
        clock,
        finalized: fin,
        first_input_frame: first,
        end_input_frame: end,
        fault_bits: stop.map(|stop| stop.fault_bits),
        status,
    })
}

/// Recovery entry after the worker has been stopped or is no longer running.
/// Existing journal/recovery implementation verifies the durable checkpoint;
/// no missing stop, frames or Project placement is fabricated.
/// # Errors
/// Missing verifiable durable prefix or invalid `NativeOnly` stage.
pub fn recover_native(area: &StagingArea) -> Result<NativeCaptureReceipt, NativeCaptureError> {
    verify_clock(area)?;
    let index = area.manifest.streams[0].stream_index;
    if !area.finalized_path(index).exists() {
        let (_, recovered) = recover_finalize(area)
            .pop()
            .ok_or(NativeCaptureError::Invalid("native recovery missing"))?;
        recovered.map_err(NativeCaptureError::Writer)?;
    }
    inspect_native(area)
}

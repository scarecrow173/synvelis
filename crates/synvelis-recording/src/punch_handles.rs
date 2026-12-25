//! Explicit one-recording authorization for bounded Punch capture handles.
//! This is the capture-window engine, not a staging or Project commit API:
//! only the normal Punch body carries a Project tick mapping. The extra
//! windows are raw input references, never ordinary timeline spans.

use std::{fmt, ops::Range};

use serde::{Deserialize, Serialize};
use synvelis_project::{ClockEpochId, MusicalTick, SessionFrame, SessionRange};

use crate::{
    BoundedVec, CapturePiece, GateSchedule, GateScheduler, GateSpec, InputBlock,
    PreparedRecordingPlan, gate::evaluate_gate,
};

/// The finite first retention policy. Cancellation/failed recording can
/// leave only the explicitly authorized prefix for later user review.
/// No automatic adoption, background capture, or implicit retention policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HandleRetention {
    /// Keep only the actually captured authorized prefix for explicit review.
    KeepForReview,
}

/// Explicit per-recording request, measured in session-rate sample frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandleRequest {
    /// Maximum frames immediately preceding the Punch body; default zero.
    pub pre_frames: u64,
    /// Maximum frames immediately following the Punch body; default zero.
    pub post_frames: u64,
    /// Overall maximum raw PCM bytes across all selected capture targets.
    /// No disk reservation or existing storage lease is implied by this value.
    pub max_pcm_bytes: u64,
    /// Explicit selection for this recording, absent by default.
    pub retention: Option<HandleRetention>,
}

/// The role of a retained piece. Only Body belongs to the automatic clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureRole {
    /// Raw leading handle, never an automatic Project clip.
    Pre,
    /// The existing Punch interval and Project tick mapping.
    Body,
    /// Raw trailing handle, never an automatic Project clip.
    Post,
}

/// Half-open, clamped session bounds. Requested versus effective handles
/// are independently observable; missing session extent is not padded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandleWindow {
    /// First authorized session frame (never before explicit Record start).
    pub capture_start: SessionFrame,
    /// Existing Punch body start.
    pub body_start: SessionFrame,
    /// Existing Punch body end.
    pub body_end: SessionFrame,
    /// Last authorized frame boundary (exclusive).
    pub capture_end: SessionFrame,
}

impl HandleWindow {
    fn role(self, piece: &CapturePiece) -> Option<CaptureRole> {
        if piece.session_in >= self.capture_start && piece.session_out <= self.body_start {
            Some(CaptureRole::Pre)
        } else if piece.session_in >= self.body_start && piece.session_out <= self.body_end {
            Some(CaptureRole::Body)
        } else if piece.session_in >= self.body_end && piece.session_out <= self.capture_end {
            Some(CaptureRole::Post)
        } else {
            None
        }
    }
}

/// Preparation and observation failures. Non-RT preparation does not
/// authorize capture; any malformed active block makes the gate terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleGateError {
    /// Nonzero handles require explicit per-recording consent.
    ConsentRequired,
    /// This finite mode requires an ordinary non-loop Punch.
    UnsupportedGate,
    /// Maximum PCM or prepared scratch capacity is insufficient.
    Capacity,
    /// The recording was not explicitly started or already ended.
    NotRecording,
    /// A malformed input shape, epoch or discontinuous callback.
    Discontinuity,
    /// Internal schedule/role/offset arithmetic cannot be satisfied.
    Contract,
}

impl fmt::Display for HandleGateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ConsentRequired => "punch handles require explicit per-recording consent",
            Self::UnsupportedGate => "punch handles require a non-loop punch",
            Self::Capacity => "punch handle PCM or span budget exceeded",
            Self::NotRecording => "punch handle gate is not recording",
            Self::Discontinuity => "punch handle input is invalid or discontinuous",
            Self::Contract => "punch handle schedule or frame contract failed",
        })
    }
}

impl std::error::Error for HandleGateError {}

/// Frozen gate and retention request. The original body plan remains
/// unchanged and is the only schedule used for audible monitoring.
pub struct PunchHandlePlan {
    window: HandleWindow,
    request: HandleRequest,
    pcm_bytes: u64,
    clock_epoch: ClockEpochId,
    session_end: SessionFrame,
    max_block_frames: u32,
    span_budget: usize,
    scheduler: GateScheduler,
}

impl PunchHandlePlan {
    /// Prepare the explicit finite capture window. Zero/zero handles select
    /// the unchanged existing recording path, regardless of transport mode.
    /// # Errors
    /// Consent, non-loop Punch, frame/PCM bounds or scratch budget failure.
    pub fn prepare(
        body: &PreparedRecordingPlan,
        request: HandleRequest,
    ) -> Result<Option<Self>, HandleGateError> {
        if request.pre_frames == 0 && request.post_frames == 0 {
            return Ok(None);
        }
        if request.retention.is_none() {
            return Err(HandleGateError::ConsentRequired);
        }
        if !matches!(body.gate, GateSpec::Punch { .. }) {
            return Err(HandleGateError::UnsupportedGate);
        }
        let (start, end) = body
            .scheduler
            .punch_bounds()
            .ok_or(HandleGateError::Contract)?;
        let pre = request.pre_frames.min(start.cast_unsigned());
        let remaining = body
            .session_end
            .value()
            .checked_sub(end)
            .and_then(|frames| u64::try_from(frames).ok())
            .ok_or(HandleGateError::Contract)?;
        let post = request.post_frames.min(remaining);
        let pre_start = start - i64::try_from(pre).map_err(|_| HandleGateError::Capacity)?;
        let post_end = end + i64::try_from(post).map_err(|_| HandleGateError::Capacity)?;
        let frame = |value| SessionFrame::new(value).map_err(|_| HandleGateError::Contract);
        let window = HandleWindow {
            capture_start: frame(pre_start)?,
            body_start: frame(start)?,
            body_end: frame(end)?,
            capture_end: frame(post_end)?,
        };
        let frames = (post_end - pre_start).cast_unsigned();
        let channels = body
            .targets
            .iter()
            .try_fold(0u64, |total, target| {
                total.checked_add(u64::from(target.channels))
            })
            .ok_or(HandleGateError::Capacity)?;
        let pcm_bytes = frames
            .checked_mul(channels)
            .and_then(|samples| samples.checked_mul(4))
            .filter(|bytes| *bytes > 0 && *bytes <= request.max_pcm_bytes)
            .ok_or(HandleGateError::Capacity)?;
        let span_budget = body.budget.lookahead_spans.min(body.budget.spans_per_chunk);
        // Reserve enough existing scratch slots for all finite templates.
        // Do not allow a crossing block to retain only an ambiguous prefix.
        let scheduler = body
            .scheduler
            .with_punch_handles(pre_start, post_end, span_budget)
            .ok_or(HandleGateError::Capacity)?;
        Ok(Some(Self {
            window,
            request,
            pcm_bytes,
            clock_epoch: body.clock_epoch,
            session_end: body.session_end,
            max_block_frames: body.max_block_frames,
            span_budget,
            scheduler,
        }))
    }

    /// Effective window after clamping at explicit Record origin and session end.
    #[must_use]
    pub const fn window(&self) -> HandleWindow {
        self.window
    }

    /// Original (not expanded or silently rounded) request.
    #[must_use]
    pub const fn request(&self) -> HandleRequest {
        self.request
    }

    /// Maximum retained PCM byte count for all prepared targets.
    #[must_use]
    pub const fn pcm_bytes(&self) -> u64 {
        self.pcm_bytes
    }

    // Shared with the actual device/writer path; never used by the
    // ordinary playback/monitor gate or legacy commit.
    pub(crate) const fn capture_scheduler(&self) -> &GateScheduler {
        &self.scheduler
    }

    /// Construct a one-shot gate. An armed/prepared recording cannot retain
    /// a block until explicit Record authorization.
    #[must_use]
    pub fn gate(self) -> PunchHandleGate {
        let capacity = self.span_budget;
        PunchHandleGate {
            plan: self,
            state: HandleGateState::Ready,
            session_cursor: SessionFrame::ZERO,
            source_cursor: 0,
            next_input: None,
            schedule: GateSchedule::new(capacity),
            scratch: BoundedVec::with_capacity(capacity),
            output: BoundedVec::with_capacity(capacity),
        }
    }
}

/// Recording lifecycle. Terminal states cannot restart this gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleGateState {
    /// No input is permitted.
    Ready,
    /// Explicit Record has started.
    Recording,
    /// Record ended; no additional input can be retained.
    Stopped,
    /// Cancelled; only explicit review of already authorized raw is permitted.
    Cancelled,
    /// Input was not continuous/valid; keep verified prefix for review only.
    Faulted,
}

/// Typed authorization for one input slice. Neither a handle nor its
/// `SourceFrame` range is a timeline placement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorizedCapturePiece {
    /// Distinct pre/body/post role.
    pub role: CaptureRole,
    /// Recording-relative interval.
    pub session: SessionRange,
    /// Position within the actual input block.
    pub input_offset_frames: u32,
    /// Packed source frame interval for the actual captured prefix.
    pub source: Range<u64>,
    /// Existing body mapping; deliberately absent for handles.
    pub body_ticks: Option<(MusicalTick, MusicalTick)>,
}

/// One stream's explicit gate, with bounded preallocated observation storage.
/// The accepted range is a live observation, not durable media evidence.
pub struct PunchHandleGate {
    plan: PunchHandlePlan,
    state: HandleGateState,
    session_cursor: SessionFrame,
    source_cursor: u64,
    next_input: Option<u64>,
    schedule: GateSchedule,
    scratch: BoundedVec<CapturePiece>,
    output: BoundedVec<AuthorizedCapturePiece>,
}

impl PunchHandleGate {
    /// Explicit one-shot Record, before providing any live blocks.
    /// # Errors
    /// Gate did not remain in Ready.
    pub fn start(&mut self) -> Result<(), HandleGateError> {
        if self.state != HandleGateState::Ready {
            return Err(HandleGateError::NotRecording);
        }
        self.state = HandleGateState::Recording;
        Ok(())
    }

    /// Current lifecycle.
    #[must_use]
    pub const fn state(&self) -> HandleGateState {
        self.state
    }

    /// Number of source frames actually authorized from observed live blocks.
    #[must_use]
    pub const fn observed_frames(&self) -> u64 {
        self.source_cursor
    }

    /// Stop is always decisive: no subsequent input, including the remaining
    /// requested post-Handle, can enlarge the observed range.
    pub fn stop(&mut self) {
        if matches!(
            self.state,
            HandleGateState::Ready | HandleGateState::Recording
        ) {
            self.state = HandleGateState::Stopped;
        }
        self.output.clear();
    }

    /// Cancel is terminal and carries no automatic clip/commit authorization.
    pub fn cancel(&mut self) {
        if matches!(
            self.state,
            HandleGateState::Ready | HandleGateState::Recording
        ) {
            self.state = HandleGateState::Cancelled;
        }
        self.output.clear();
    }

    /// Observe one live input block. No preroll buffer is accepted: frame zero
    /// is the first input delivered after explicit Record. This method only
    /// authorizes slices; it neither stores audio nor claims durable capture.
    /// # Errors
    /// Inactive gate or malformed/discontinuous block. Faults latch before
    /// exposing any slice from the rejected block.
    pub fn observe(
        &mut self,
        block: &InputBlock,
    ) -> Result<&[AuthorizedCapturePiece], HandleGateError> {
        self.output.clear();
        if self.state != HandleGateState::Recording {
            return Err(HandleGateError::NotRecording);
        }
        if let Err(error) = self.observe_inner(block) {
            self.state = HandleGateState::Faulted;
            self.output.clear();
            return Err(error);
        }
        Ok(self.output.as_slice())
    }

    fn observe_inner(&mut self, block: &InputBlock) -> Result<(), HandleGateError> {
        if block.frames == 0
            || block.frames > self.plan.max_block_frames
            || block.clock_epoch != self.plan.clock_epoch
            || self
                .next_input
                .is_some_and(|next| next != block.first_input_frame)
        {
            return Err(HandleGateError::Discontinuity);
        }
        let next_input = block
            .first_input_frame
            .checked_add(u64::from(block.frames))
            .ok_or(HandleGateError::Discontinuity)?;
        let end = self
            .session_cursor
            .checked_add(i64::from(block.frames))
            .map_err(|_| HandleGateError::Contract)?
            .min(self.plan.session_end);
        let range = SessionRange::try_new(self.session_cursor, end)
            .map_err(|_| HandleGateError::Contract)?;
        self.plan
            .scheduler
            .extend(&mut self.schedule, end)
            .map_err(|_| HandleGateError::Contract)?;
        self.scratch.clear();
        evaluate_gate(&mut self.schedule, range, &mut self.scratch)
            .map_err(|_| HandleGateError::Capacity)?;
        let mut cursor = self.source_cursor;
        for piece in self.scratch.as_slice() {
            let role = self
                .plan
                .window
                .role(piece)
                .ok_or(HandleGateError::Contract)?;
            let count = (piece.session_out.value() - piece.session_in.value()).cast_unsigned();
            let next = cursor.checked_add(count).ok_or(HandleGateError::Contract)?;
            let session = SessionRange::try_new(piece.session_in, piece.session_out)
                .map_err(|_| HandleGateError::Contract)?;
            let input_offset_frames =
                u32::try_from(piece.session_in.value() - range.start().value())
                    .map_err(|_| HandleGateError::Contract)?;
            self.output
                .push(AuthorizedCapturePiece {
                    role,
                    session,
                    input_offset_frames,
                    source: cursor..next,
                    body_ticks: (role == CaptureRole::Body)
                        .then_some((piece.project_in, piece.project_out)),
                })
                .map_err(|_| HandleGateError::Capacity)?;
            cursor = next;
        }
        self.source_cursor = cursor;
        self.session_cursor = end;
        self.next_input = Some(next_input);
        if end == self.plan.session_end {
            self.state = HandleGateState::Stopped;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BufferBudget, CaptureTarget, MockInput, MockPcm, RecordingRequest, Scenario, preflight,
    };
    use synvelis_project::{
        ClockEpoch, Lane, LaneId, Project, ProjectId, TempoMapRef, Track, TrackId,
    };

    const EPOCH: ClockEpochId = ClockEpochId::new(22);
    fn frame(n: i64) -> SessionFrame {
        SessionFrame::new(n).unwrap()
    }
    fn plan(gate: GateSpec, span_budget: usize) -> PreparedRecordingPlan {
        plan_for_channels(gate, span_budget, &[2])
    }
    fn plan_for_channels(
        gate: GateSpec,
        span_budget: usize,
        channels: &[u32],
    ) -> PreparedRecordingPlan {
        let mut p = Project::new(ProjectId::new(1), "explicit-punch");
        let mut targets = Vec::new();
        for (index, &channels) in channels.iter().enumerate() {
            let track_id = TrackId::new(2 + u128::try_from(index).unwrap() * 2);
            let lane_id = LaneId::new(3 + u128::try_from(index).unwrap() * 2);
            p.tracks.insert(
                track_id,
                Track {
                    id: track_id,
                    name: format!("raw {index}"),
                    lane_ids: vec![lane_id],
                },
            );
            p.lanes.insert(
                lane_id,
                Lane {
                    id: lane_id,
                    track_id,
                    clip_ids: Vec::new(),
                },
            );
            targets.push(CaptureTarget { lane_id, channels });
        }
        p.clock_epochs.insert(
            EPOCH,
            ClockEpoch {
                id: EPOCH,
                description: "test".into(),
            },
        );
        preflight(
            &p,
            RecordingRequest {
                targets,
                clock_epoch: EPOCH,
                tempo_map: TempoMapRef { revision: 0 },
                transport_start: MusicalTick::ZERO,
                stop: MusicalTick::new(40),
                gate,
                budget: BufferBudget {
                    chunks: 4,
                    chunk_frames: 384,
                    spans_per_chunk: span_budget,
                    filled_capacity: 4,
                    lookahead_spans: span_budget,
                },
                max_block_frames: 384,
            },
            48_000,
        )
        .unwrap()
    }
    fn punch() -> GateSpec {
        GateSpec::Punch {
            punch_in: MusicalTick::new(12),
            punch_out: MusicalTick::new(28),
        }
    }
    fn request() -> HandleRequest {
        HandleRequest {
            pre_frames: 100,
            post_frames: 200,
            max_pcm_bytes: 5_600,
            retention: Some(HandleRetention::KeepForReview),
        }
    }
    fn prepared() -> PunchHandlePlan {
        PunchHandlePlan::prepare(&plan(punch(), 8), request())
            .unwrap()
            .unwrap()
    }

    #[test]
    fn punch_handles_have_zero_default_explicit_consent_and_exact_clamped_budget() {
        let body = plan(punch(), 8);
        assert!(
            PunchHandlePlan::prepare(&body, HandleRequest::default())
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            PunchHandlePlan::prepare(
                &body,
                HandleRequest {
                    retention: None,
                    ..request()
                }
            ),
            Err(HandleGateError::ConsentRequired)
        ));
        assert!(matches!(
            PunchHandlePlan::prepare(
                &body,
                HandleRequest {
                    max_pcm_bytes: 5_599,
                    ..request()
                }
            ),
            Err(HandleGateError::Capacity)
        ));
        assert!(matches!(
            PunchHandlePlan::prepare(&plan(punch(), 2), request()),
            Err(HandleGateError::Capacity)
        ));
        let normal = plan(
            GateSpec::Normal {
                open: MusicalTick::ZERO,
            },
            8,
        );
        assert!(matches!(
            PunchHandlePlan::prepare(&normal, request()),
            Err(HandleGateError::UnsupportedGate)
        ));
        let widened = PunchHandlePlan::prepare(
            &body,
            HandleRequest {
                pre_frames: 5_000,
                post_frames: 4_000,
                max_pcm_bytes: 8_000,
                ..request()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            widened.window(),
            HandleWindow {
                capture_start: frame(0),
                body_start: frame(300),
                body_end: frame(700),
                capture_end: frame(1_000),
            }
        );
        assert_eq!(widened.request().pre_frames, 5_000);
        assert_eq!(widened.request().post_frames, 4_000);
        assert_eq!(widened.pcm_bytes(), 8_000);
    }

    #[test]
    fn punch_handle_budget_counts_all_selected_target_channels() {
        let body = plan_for_channels(punch(), 8, &[1, 2, 4]);
        assert!(matches!(
            PunchHandlePlan::prepare(
                &body,
                HandleRequest {
                    max_pcm_bytes: 19_599,
                    ..request()
                }
            ),
            Err(HandleGateError::Capacity)
        ));
        let exact = PunchHandlePlan::prepare(
            &body,
            HandleRequest {
                max_pcm_bytes: 19_600,
                ..request()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(exact.pcm_bytes(), 19_600);
    }

    #[test]
    fn punch_handle_observation_has_no_pre_record_or_post_stop_authorization() {
        let mut gate = prepared().gate();
        let mut input = MockInput::new(EPOCH, 10_000);
        let earlier = input.block(100);
        assert_eq!(gate.observe(&earlier), Err(HandleGateError::NotRecording));
        assert_eq!(gate.observed_frames(), 0);
        gate.start().unwrap();
        let live = input.block(350);
        let pieces = gate.observe(&live).unwrap();
        assert_eq!(
            pieces[0],
            AuthorizedCapturePiece {
                role: CaptureRole::Pre,
                session: SessionRange::try_new(frame(200), frame(300)).unwrap(),
                input_offset_frames: 200,
                source: 0..100,
                body_ticks: None,
            }
        );
        assert_eq!(pieces[1].role, CaptureRole::Body);
        assert_eq!(pieces[1].source, 100..150);
        assert_eq!(
            pieces[1].body_ticks,
            Some((MusicalTick::new(12), MusicalTick::new(14)))
        );
        assert_eq!(gate.observed_frames(), 150);
        gate.stop();
        assert_eq!(
            gate.observe(&input.block(384)),
            Err(HandleGateError::NotRecording)
        );
        assert_eq!(gate.state(), HandleGateState::Stopped);
        assert_eq!(gate.observed_frames(), 150);
        assert_eq!(gate.start(), Err(HandleGateError::NotRecording));
        let mut cancelled = prepared().gate();
        cancelled.start().unwrap();
        cancelled.cancel();
        assert_eq!(
            cancelled.observe(&input.block(384)),
            Err(HandleGateError::NotRecording)
        );
        assert_eq!(cancelled.state(), HandleGateState::Cancelled);
        assert_eq!(cancelled.observed_frames(), 0);
    }

    #[test]
    fn punch_handle_fault_preserves_only_prior_authorized_prefix() {
        for mode in 0..4 {
            let mut gate = prepared().gate();
            let mut input = MockInput::new(EPOCH, 10_000);
            gate.start().unwrap();
            assert_eq!(gate.observe(&input.block(384)).unwrap().len(), 2);
            let mut bad = input.block(384);
            match mode {
                0 => bad.first_input_frame += 1,
                1 => bad.clock_epoch = ClockEpochId::new(24),
                2 => bad.frames = 385,
                _ => bad.frames = 0,
            }
            assert_eq!(gate.observe(&bad), Err(HandleGateError::Discontinuity));
            assert_eq!(gate.state(), HandleGateState::Faulted);
            assert_eq!(gate.observed_frames(), 184);
            assert_eq!(
                gate.observe(&input.block(50)),
                Err(HandleGateError::NotRecording)
            );
        }
    }

    #[test]
    fn punch_handle_scheduler_real_capture_engine_preserves_body_pcm_and_tick_spans() {
        // Two independent executions of the production CaptureEngine. The
        // extended scheduler remains private to the explicit handle module;
        // no test writes its raw handles through the legacy Stage/Commit API.
        let mut capture = plan(punch(), 8);
        let handle_plan = PunchHandlePlan::prepare(&capture, request())
            .unwrap()
            .unwrap();
        capture.scheduler = handle_plan.scheduler;
        let mut extended = Scenario::build(capture);
        let mut legacy = Scenario::build(plan(punch(), 8));
        let mut observed = prepared().gate();
        let mut input = MockInput::new(EPOCH, 10_000);
        observed.start().unwrap();
        let mut roles = [0u64; 3];
        for size in [384, 384, 384] {
            let block = input.block(size);
            for piece in observed.observe(&block).unwrap() {
                let index = match piece.role {
                    CaptureRole::Pre => 0,
                    CaptureRole::Body => 1,
                    CaptureRole::Post => 2,
                };
                roles[index] += piece.source.end - piece.source.start;
                assert_eq!(piece.body_ticks.is_some(), index == 1);
            }
            extended.feed(&block);
            legacy.feed(&block);
        }
        assert_eq!(roles, [100, 400, 200]);
        assert_eq!(observed.state(), HandleGateState::Stopped);
        assert_eq!(observed.observed_frames(), 700);
        assert!(!extended.fault.is_faulted());
        assert!(!legacy.fault.is_faulted());
        let pcm = |scenario: &Scenario| {
            scenario.rigs[0]
                .writer
                .log
                .iter()
                .flat_map(|chunk| chunk.pcm.iter().map(|sample| sample.to_bits()))
                .collect::<Vec<_>>()
        };
        let expected = |first, count| {
            MockPcm { seed: 0 }
                .block_pcm(first, count, 2)
                .iter()
                .map(|sample| sample.to_bits())
                .collect::<Vec<_>>()
        };
        let raw = pcm(&extended);
        let body = pcm(&legacy);
        assert_eq!(raw, expected(10_200, 700));
        assert_eq!(body, expected(10_300, 400));
        assert_eq!(&raw[200..1_000], &body);
        let body_spans = |scenario: &Scenario| {
            scenario.rigs[0]
                .writer
                .log
                .iter()
                .flat_map(|chunk| &chunk.spans)
                .filter(|span| {
                    span.session_start.value() >= 300 && span.session_start.value() < 700
                })
                .map(|span| {
                    (
                        span.session_start,
                        span.frame_count,
                        span.project_in,
                        span.project_out,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(body_spans(&extended), body_spans(&legacy));
        assert_eq!(
            observed.observe(&input.block(10)),
            Err(HandleGateError::NotRecording)
        );
    }
}

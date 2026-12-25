//! Connect an explicitly negotiated monitor sink to the app's real
//! session commands. The driver remains the source of block clock and
//! validated monitor-route tiles; no audio backend is selected here.

use std::{cell::OnceCell, ops::Range, path::Path};

use ruviform_audio_core::AudioFormat;

use synvelis_player::{
    MonitorRtControlError, MonitorRtNodeConfig, MonitorRtSchedule, MonitorRtSegment,
    monitor_rt::{
        cue::{CueError, CuePlan},
        output::{
            MonitorAuditionBasis, MonitorAuditionBlock, MonitorAuditionError,
            MonitorAuditionPermit, MonitorOutputCallback, MonitorOutputControl, MonitorOutputError,
            prepare_monitor_output,
        },
    },
};
use synvelis_project::{
    ClockEpochId, MusicalTick, SessionFrame, TempoMapData, TrackId,
    variant::{
        ComparisonFreshness, ComparisonOrchestrator, DirectoryBranchContentStore,
        match_audition::{MatchKey, MatchUnavailable},
    },
};
use synvelis_recording::{BoundedVec, GateSpec, MonitorProbe, TransportPhase};

use super::{
    MonitorSessionState,
    audition_source::{
        AuditionSourceRefusal, AuditionSourceRequest, Context as AuditionSourceContext,
        PreparedAuditionSource, TrustedAuditionPcm, prepare_source,
    },
};
use crate::SynvelisApp;

/// Monitor sink availability and scheduling refusals.
#[derive(Debug)]
pub enum MonitorOutputBindingError {
    /// An existing session must stop first.
    SessionActive,
    /// The supplied clock epoch does not exist in this project.
    UnknownClock,
    /// The app has no negotiated output.
    Unavailable,
    /// No monitoring session is active.
    NoSession,
    /// Session, driver or tempo revision changed.
    ClockMismatch,
    /// Ordinary monitor routing rejected the submitted packet.
    Route(MonitorRtControlError),
    /// A selected track has no current declared/observed monitor context.
    UnknownTrack,
    /// The selected timeline tile is outside the admitted non-loop session
    /// interval or cannot be covered by its prepared gate.
    TrackTileUnavailable,
    /// The existing cue planner rejected the request.
    Cue(CueError),
    /// The separate PCM graph could not be prepared.
    Output(MonitorOutputError),
}

/// A single callback tile within the immutable, aligned audition window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MonitorAuditionTile {
    /// Sequence from the negotiated monitor output driver.
    pub sequence: u64,
    /// Absolute content frame, not a callback clock/count.
    pub start: u64,
    /// Number of frames this callback will consume.
    pub frames: usize,
}

/// App audition queue refusal, never an applied/output state.
#[derive(Debug)]
pub enum MonitorAuditionSubmissionError {
    /// Source, project, selection or monitor lifetime is unavailable/retired.
    Inactive,
    /// Tile is empty or outside the prepared exact content window.
    OutsideWindow,
    /// The existing monitor route refused to queue the tile.
    Output(MonitorAuditionError),
}

/// A non-RT receipt. Only the actual monitor callback proves PCM.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MonitorOutputSubmission {
    /// True when the route was queued together with a cue tile.
    pub cue_queued: bool,
    /// Cue-only refusal; the ordinary route was still queued.
    pub cue_unavailable: Option<CueError>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ArmScope {
    window: Range<MusicalTick>,
    audible: Vec<Range<MusicalTick>>,
    repeat_from: Option<MusicalTick>,
}

struct Arm {
    scope: ArmScope,
    next_frame: i64,
}

pub(super) struct OutputBinding {
    pub(super) clock: ClockEpochId,
    pub(super) rate: u32,
    format: AudioFormat,
    max_block_frames: usize,
    control: MonitorOutputControl,
    last_epoch: u64,
    armed: Option<Arm>,
    audition_lifetime: OnceCell<MonitorAuditionBasis>,
    needs_reanchor: bool,
    pub(super) unavailable: Option<CueError>,
}

impl Drop for OutputBinding {
    fn drop(&mut self) {
        self.retire_audition_lifetime();
        self.retire_cue();
    }
}

impl OutputBinding {
    fn audition_permit(&self) -> MonitorAuditionPermit {
        self.audition_lifetime
            .get_or_init(MonitorAuditionBasis::default)
            .permit()
    }

    pub(super) fn retire_audition_lifetime(&mut self) {
        drop(self.audition_lifetime.take());
    }

    pub(super) fn retire_cue(&mut self) {
        self.control.schedule().stop_click();
        self.armed = None;
        self.needs_reanchor = false;
        self.unavailable = None;
    }

    fn invalidate_cue(&mut self) {
        self.retire_cue();
        self.needs_reanchor = true;
    }

    fn submit(
        &mut self,
        session: &MonitorSessionState,
        tempo: &TempoMapData,
        clock: ClockEpochId,
        start: i64,
        route: MonitorRtSchedule,
    ) -> Result<MonitorOutputSubmission, MonitorOutputBindingError> {
        if clock != self.clock
            || clock != session.clock_epoch
            || self.rate != session.sample_rate
            || tempo.revision != session.cue_tempo_revision
        {
            self.invalidate_cue();
            return Err(MonitorOutputBindingError::ClockMismatch);
        }
        if let Some(reason) = self.unavailable {
            return self.submit_plain(route, Some(reason));
        }
        let result = self.submit_current(session, tempo, start, route);
        if let Err(MonitorOutputBindingError::Cue(
            reason @ (CueError::Meter | CueError::Output | CueError::Capacity),
        )) = result
        {
            // These refusals affect the cue only, not the ordinary route
            // on the already validated output clock.
            self.retire_cue();
            self.unavailable = Some(reason);
            return self.submit_plain(route, Some(reason));
        }
        if result.is_err() {
            self.invalidate_cue();
        }
        result
    }

    fn submit_plain(
        &mut self,
        route: MonitorRtSchedule,
        unavailable: Option<CueError>,
    ) -> Result<MonitorOutputSubmission, MonitorOutputBindingError> {
        let segments = route
            .segments
            .get(..usize::from(route.len))
            .ok_or(MonitorOutputBindingError::Cue(CueError::Timing))?;
        self.control
            .schedule()
            .push_tile(route.sequence, route.frames, segments)
            .map_err(MonitorOutputBindingError::Route)?;
        Ok(MonitorOutputSubmission {
            cue_queued: false,
            cue_unavailable: unavailable,
        })
    }

    fn submit_current(
        &mut self,
        session: &MonitorSessionState,
        tempo: &TempoMapData,
        start: i64,
        route: MonitorRtSchedule,
    ) -> Result<MonitorOutputSubmission, MonitorOutputBindingError> {
        let segments = route
            .segments
            .get(..usize::from(route.len))
            .ok_or(MonitorOutputBindingError::Cue(CueError::Timing))?;
        let end = start
            .checked_add(i64::from(route.frames))
            .ok_or(CueError::Timing);
        let scope = cue_scope(
            session,
            start,
            end.map_err(MonitorOutputBindingError::Cue)?,
            self.armed.as_ref().map(|arm| &arm.scope),
        )
        .map_err(MonitorOutputBindingError::Cue)?;
        let Some(scope) = scope else {
            self.retire_cue();
            return self.submit_plain(route, None);
        };
        let expected = self
            .armed
            .as_ref()
            .map_or_else(
                || media_frame(session, session.position),
                |arm| Ok(arm.next_frame),
            )
            .map_err(MonitorOutputBindingError::Cue)?;
        if self.needs_reanchor || expected != start {
            return Err(MonitorOutputBindingError::Cue(CueError::Epoch));
        }
        let next = next_frame(session, &scope, start, route.frames)
            .map_err(MonitorOutputBindingError::Cue)?;
        if self
            .armed
            .as_ref()
            .is_none_or(|arm| arm.next_frame != start || arm.scope != scope)
        {
            let continuing = self
                .armed
                .as_ref()
                .is_some_and(|arm| arm.next_frame == start);
            if !continuing {
                self.last_epoch = self
                    .last_epoch
                    .checked_add(1)
                    .ok_or(MonitorOutputBindingError::Cue(CueError::Epoch))?;
            }
            let plan = CuePlan::prepare_selected(
                self.last_epoch,
                tempo,
                self.rate,
                scope.window.clone(),
                &scope.audible,
            )
            .map_err(MonitorOutputBindingError::Cue)?;
            let playback = match scope.repeat_from {
                Some(tick) => plan.start_repeating_from(
                    start,
                    media_frame(session, tick).map_err(MonitorOutputBindingError::Cue)?,
                    tempo.revision,
                    Some(self.rate),
                ),
                None => plan.start(start, false, tempo.revision, Some(self.rate)),
            }
            .map_err(MonitorOutputBindingError::Cue)?;
            let lane = self.control.schedule();
            if continuing {
                lane.continue_click(playback)
            } else {
                lane.arm_click(playback)
            }
            .map_err(MonitorOutputBindingError::Cue)?;
        }
        self.control
            .schedule()
            .push_click_tile(route.sequence, route.frames, segments)
            .map_err(MonitorOutputBindingError::Cue)?;
        self.armed = Some(Arm {
            scope,
            next_frame: next,
        });
        Ok(MonitorOutputSubmission {
            cue_queued: true,
            cue_unavailable: None,
        })
    }
}

fn media_frame(session: &MonitorSessionState, tick: MusicalTick) -> Result<i64, CueError> {
    session
        .plan
        .mapping
        .tick_to_media(tick, 1, session.sample_rate)
        .map(|media| media.value())
        .map_err(|_| CueError::Timing)
}

fn loop_window(session: &MonitorSessionState) -> Option<Range<MusicalTick>> {
    match session.plan.gate {
        GateSpec::Loop {
            loop_start,
            loop_end,
        }
        | GateSpec::PunchInLoop {
            loop_start,
            loop_end,
            ..
        } => Some(loop_start..loop_end),
        GateSpec::Normal { .. } | GateSpec::Punch { .. } => None,
    }
}

fn cue_scope(
    session: &MonitorSessionState,
    start: i64,
    end: i64,
    armed: Option<&ArmScope>,
) -> Result<Option<ArmScope>, CueError> {
    if !session.playing || (!session.cue_metronome && session.count_in.is_none()) {
        return Ok(None);
    }
    if session.cue_metronome
        && let Some(loop_ticks) = loop_window(session)
    {
        let loop_start = media_frame(session, loop_ticks.start)?;
        let loop_end = media_frame(session, loop_ticks.end)?;
        if start >= loop_start && start < loop_end {
            // The preceding approach and the first loop pass are one
            // continuous prepared epoch. A scope replacement here
            // would lose an already audible pulse from the approach.
            if let Some(scope) = armed.filter(|scope| {
                scope.repeat_from == Some(loop_ticks.start) && scope.window.end == loop_ticks.end
            }) {
                return Ok(Some(scope.clone()));
            }
            // A new in-loop start/seek has no preceding audible
            // approach to preserve and compiles only the loop window.
            return Ok(Some(ArmScope {
                window: loop_ticks.clone(),
                repeat_from: Some(loop_ticks.start),
                audible: vec![loop_ticks],
            }));
        }
        // The driver must split a discontinuity that enters and wraps
        // a loop within the same block. Do not invent a linear clock.
        if start < loop_start && end > loop_end {
            return Err(CueError::Timing);
        }
    }
    let earliest = [session.count_in, session.pre_roll]
        .into_iter()
        .flatten()
        .map(|(start, _)| start)
        .fold(session.transport_start, Ord::min);
    if start >= media_frame(session, session.stop)? {
        return Ok(None);
    }
    if start < media_frame(session, earliest)? {
        return Err(CueError::Timing);
    }
    let mut audible = Vec::with_capacity(2);
    if let Some((start, stop)) = session.count_in {
        audible.push(start..stop);
    }
    if session.cue_metronome {
        // Before the first loop entry, still play the approach without
        // looping the earlier count-in or pre-roll.
        if let Some(loop_ticks) = loop_window(session) {
            if start >= media_frame(session, loop_ticks.end)? {
                return Err(CueError::Timing);
            }
            audible.push(session.transport_start..loop_ticks.end);
            return Ok(Some(ArmScope {
                window: earliest..loop_ticks.end,
                audible,
                repeat_from: Some(loop_ticks.start),
            }));
        }
        audible.push(session.transport_start..session.stop);
    }
    Ok(Some(ArmScope {
        window: earliest..session.stop,
        audible,
        repeat_from: None,
    }))
}

fn next_frame(
    session: &MonitorSessionState,
    scope: &ArmScope,
    start: i64,
    frames: u32,
) -> Result<i64, CueError> {
    let end = start
        .checked_add(i64::from(frames))
        .ok_or(CueError::Timing)?;
    let Some(repeat_from) = scope.repeat_from else {
        return Ok(end);
    };
    let begin = i128::from(media_frame(session, repeat_from)?);
    let limit = i128::from(media_frame(session, scope.window.end)?);
    if begin >= limit {
        return Err(CueError::Timing);
    }
    // Approach frames before the first loop end advance linearly.
    // Only an actual boundary crossing wraps to the declared origin.
    if i128::from(end) < limit {
        return Ok(end);
    }
    i64::try_from(begin + (i128::from(end) - begin).rem_euclid(limit - begin))
        .map_err(|_| CueError::Timing)
}

impl SynvelisApp {
    /// Prepare selected PCM for this exact negotiated monitor format.
    /// Does not open a sink, queue any audio, mutate Project/Undo or publish
    /// evidence of output. The render owner must supply current exact pins.
    /// Rechecks the comparison against the open bundle before measuring PCM.
    ///
    /// # Errors
    /// An unavailable sink, bundle or comparison; mismatched pins,
    /// policy, frame provenance or PCM.
    pub fn prepare_monitor_audition_source(
        &self,
        request: &AuditionSourceRequest<'_>,
        sides: &[TrustedAuditionPcm<'_>; 2],
    ) -> Result<PreparedAuditionSource, AuditionSourceRefusal> {
        let output = self
            .monitoring
            .output
            .as_ref()
            .ok_or(AuditionSourceRefusal::Unavailable)?;
        let monitor = self
            .monitoring
            .session
            .as_ref()
            .ok_or(AuditionSourceRefusal::Unavailable)?;
        let controller = self.workspace.session().controller();
        if output.clock != request.clock
            || monitor.clock_epoch != request.clock
            || monitor.sample_rate != output.format.sample_rate.get()
            || monitor.cue_tempo_revision != controller.live().tempo_map.revision
            || request.comparison.pinned_context.project_revision != controller.live_revision()
        {
            return Err(AuditionSourceRefusal::Stale);
        }
        if !monitor.playing || monitor.cue_metronome || monitor.count_in.is_some() {
            return Err(AuditionSourceRefusal::Unavailable);
        }
        let manual_gain = request.comparison.monitor.gain_db;
        if !manual_gain.is_finite() || manual_gain.abs() > 0.0 {
            // Level match is not an implementation of independent output gain.
            return Err(AuditionSourceRefusal::Match(MatchUnavailable::Unsupported));
        }
        let key = MatchKey::from_session(request.comparison, request.window)
            .map_err(AuditionSourceRefusal::Match)?;
        let root = self
            .bundle_path
            .as_deref()
            .ok_or(AuditionSourceRefusal::Unavailable)?;
        let store = DirectoryBranchContentStore::for_bundle(Path::new(root));
        // An earlier comparison and its PCM may still be internally
        // consistent after the bundle can no longer prove the branches.
        match ComparisonOrchestrator::new(0).freshness(
            request.comparison,
            controller.live(),
            &store,
            controller.live_revision(),
        ) {
            Ok(ComparisonFreshness::Current) => {}
            Ok(ComparisonFreshness::Stale { .. }) => return Err(AuditionSourceRefusal::Stale),
            Err(_) => return Err(AuditionSourceRefusal::Unavailable),
        }
        let prepared = prepare_source(
            AuditionSourceContext {
                project: controller.live().project_id,
                revision: controller.live_revision(),
                clock: request.clock,
                format: output.format,
            },
            key,
            sides,
            request.side,
            request.alignment,
        )?;
        Ok(prepared.bind_app_lifetimes(output.audition_permit(), controller.revision_lease()))
    }

    /// Prepare the explicitly selected source with the trusted selection owner's
    /// revocable scope. This is still not a queue submission or playback proof.
    ///
    /// # Errors
    /// A retired selection or the ordinary source preparation refusals.
    pub fn prepare_selected_monitor_audition(
        &self,
        request: &AuditionSourceRequest<'_>,
        sides: &[TrustedAuditionPcm<'_>; 2],
        selection: MonitorAuditionPermit,
    ) -> Result<PreparedAuditionSource, AuditionSourceRefusal> {
        if !selection.is_live() {
            return Err(AuditionSourceRefusal::Stale);
        }
        let prepared = self.prepare_monitor_audition_source(request, sides)?;
        if !selection.is_live() {
            return Err(AuditionSourceRefusal::Stale);
        }
        Ok(prepared.bind_selection_lifetime(selection))
    }

    /// Queue an exact prepared tile on the existing dedicated monitor output.
    /// Off RT only. Deliver the opaque block to the matching callback; queue
    /// acceptance alone is not a software copy or native playback receipt.
    /// Neither raw playback, project, capture nor authored history is written.
    ///
    /// # Errors
    /// An unbound/stale source, invalid tile, or the ordinary output refusal.
    pub fn submit_monitor_audition(
        &mut self,
        source: &PreparedAuditionSource,
        tile: MonitorAuditionTile,
    ) -> Result<MonitorAuditionBlock, MonitorAuditionSubmissionError> {
        let controller = self.workspace.session().controller();
        let (guards, revision) = source
            .queue_lifetimes(controller)
            .ok_or(MonitorAuditionSubmissionError::Inactive)?;
        let monitor = self
            .monitoring
            .session
            .as_ref()
            .ok_or(MonitorAuditionSubmissionError::Inactive)?;
        let output = self
            .monitoring
            .output
            .as_mut()
            .ok_or(MonitorAuditionSubmissionError::Inactive)?;
        if !monitor.playing
            || monitor.cue_metronome
            || monitor.count_in.is_some()
            || monitor.clock_epoch != output.clock
            || monitor.cue_tempo_revision != controller.live().tempo_map.revision
        {
            return Err(MonitorAuditionSubmissionError::Inactive);
        }
        let window = source.window();
        let origin = window
            .start
            .ok_or(MonitorAuditionSubmissionError::OutsideWindow)?;
        let offset = tile
            .start
            .checked_sub(origin)
            .and_then(|offset| usize::try_from(offset).ok())
            .ok_or(MonitorAuditionSubmissionError::OutsideWindow)?;
        let end = offset
            .checked_add(tile.frames)
            .ok_or(MonitorAuditionSubmissionError::OutsideWindow)?;
        if tile.frames == 0 || tile.frames > output.max_block_frames || end > window.frames {
            return Err(MonitorAuditionSubmissionError::OutsideWindow);
        }
        let planes = source
            .monitor_planes()
            .map(|plane| plane[offset..end].into());
        output
            .control
            .queue_revision_guarded_audition_block(tile.sequence, planes, guards, revision)
            .map_err(MonitorAuditionSubmissionError::Output)
    }
}

impl SynvelisApp {
    /// Attach an already negotiated monitor output for this project's
    /// clock. The caller owns the returned audio callback; attaching
    /// alone does not mean playback or capture has started.
    ///
    /// # Errors
    /// An active session, absent clock, or an invalid sink configuration.
    pub fn install_monitor_output(
        &mut self,
        clock: ClockEpochId,
        config: MonitorRtNodeConfig,
    ) -> Result<MonitorOutputCallback, MonitorOutputBindingError> {
        if self.monitoring.session.is_some() {
            return Err(MonitorOutputBindingError::SessionActive);
        }
        if !self
            .workspace
            .session()
            .project()
            .clock_epochs
            .contains_key(&clock)
        {
            return Err(MonitorOutputBindingError::UnknownClock);
        }
        let (control, callback) =
            prepare_monitor_output(config).map_err(MonitorOutputBindingError::Output)?;
        self.monitoring.output = Some(OutputBinding {
            clock,
            rate: config.format.sample_rate.get(),
            format: config.format,
            max_block_frames: config.max_block_frames,
            control,
            last_epoch: 0,
            armed: None,
            audition_lifetime: OnceCell::new(),
            needs_reanchor: false,
            unavailable: None,
        });
        Ok(callback)
    }

    /// Disconnect this negotiated sink and retire queued cues and tiles
    /// for subsequent callback entries. The driver retires the native
    /// endpoint and any callbacks already in flight.
    pub fn detach_monitor_output(&mut self) {
        self.monitoring.output = None;
    }

    /// Resolve and queue a selected track's actual monitor route, rather
    /// than requiring a driver to reconstruct the session mixing policy.
    /// The current no-loop content frame unambiguously maps to the frozen
    /// recording session; repeating and pre-session ranges remain on the
    /// existing explicit driver tile path.
    /// # Errors
    /// Missing track/sink/session, clock mismatch, unsupported/out-of-range
    /// timeline tile, or route scheduling refusal. No partial tile is queued.
    pub fn queue_track_monitor_output(
        &mut self,
        track: TrackId,
        clock: ClockEpochId,
        timeline_frame: i64,
        sequence: u64,
        frames: u32,
    ) -> Result<MonitorOutputSubmission, MonitorOutputBindingError> {
        let route = self.track_monitor_tile(track, timeline_frame, sequence, frames)?;
        self.queue_monitor_output(clock, timeline_frame, route)
    }

    fn track_monitor_tile(
        &self,
        track: TrackId,
        timeline_frame: i64,
        sequence: u64,
        frames: u32,
    ) -> Result<MonitorRtSchedule, MonitorOutputBindingError> {
        let refused = MonitorOutputBindingError::TrackTileUnavailable;
        let output = self
            .monitoring
            .output
            .as_ref()
            .ok_or(MonitorOutputBindingError::Unavailable)?;
        let session = self
            .monitoring
            .session
            .as_ref()
            .ok_or(MonitorOutputBindingError::NoSession)?;
        let project = self.workspace.session().project();
        if !project.tracks.contains_key(&track) {
            return Err(MonitorOutputBindingError::UnknownTrack);
        }
        let ctx = self
            .monitoring
            .contexts(project)
            .into_iter()
            .find(|(id, _)| *id == track)
            .map(|(_, ctx)| ctx)
            .ok_or(MonitorOutputBindingError::UnknownTrack)?;
        let start = timeline_frame
            .checked_sub(session.plan.transport_start_frame)
            .and_then(|frame| SessionFrame::new(frame).ok())
            .ok_or(refused)?;
        let refused = MonitorOutputBindingError::TrackTileUnavailable;
        let end = start.checked_add(i64::from(frames)).map_err(|_| refused)?;
        if frames == 0
            || frames > session.plan.max_block_frames
            || usize::try_from(frames).unwrap_or(usize::MAX) > output.max_block_frames
            || end > session.plan.session_end
        {
            return Err(MonitorOutputBindingError::TrackTileUnavailable);
        }
        let mut probe = MonitorProbe::new_nonloop_at(&session.plan, ctx, start)
            .ok_or(MonitorOutputBindingError::TrackTileUnavailable)?;
        probe.set_mix_mode(self.monitoring.mix(track));
        let phase = if session.playing && !session.paused {
            TransportPhase::Playing
        } else {
            TransportPhase::Stopped
        };
        let mut observed = BoundedVec::with_capacity(64);
        probe.feed(frames, phase, &mut observed);
        if probe.faulted() || probe.cursor() != end {
            return Err(MonitorOutputBindingError::TrackTileUnavailable);
        }
        let segments = observed
            .as_slice()
            .iter()
            .map(|seg| {
                let offset = |frame: SessionFrame| {
                    u32::try_from(frame.value() - start.value())
                        .map_err(|_| MonitorOutputBindingError::TrackTileUnavailable)
                };
                Ok(MonitorRtSegment::new(
                    offset(seg.session.start())?,
                    offset(seg.session.end())?,
                    seg.route,
                ))
            })
            .collect::<Result<Vec<_>, MonitorOutputBindingError>>()?;
        MonitorRtSchedule::tile(sequence, frames, &segments, output.max_block_frames).map_err(
            |error| MonitorOutputBindingError::Route(MonitorRtControlError::InvalidSchedule(error)),
        )
    }

    /// Queue one verified monitor-route tile on the non-RT owner. Supply
    /// the backend's current **timeline** frame, not its raw callback
    /// count. Session commands decide count-in and metronome intent.
    ///
    /// # Errors
    /// No matching sink/session, stale clock, or a refused schedule.
    pub fn queue_monitor_output(
        &mut self,
        clock: ClockEpochId,
        timeline_frame: i64,
        route: MonitorRtSchedule,
    ) -> Result<MonitorOutputSubmission, MonitorOutputBindingError> {
        let output = self
            .monitoring
            .output
            .as_mut()
            .ok_or(MonitorOutputBindingError::Unavailable)?;
        let session = self
            .monitoring
            .session
            .as_ref()
            .ok_or(MonitorOutputBindingError::NoSession)?;
        output.submit(
            session,
            &self.workspace.session().project().tempo_map,
            clock,
            timeline_frame,
            route,
        )
    }
}

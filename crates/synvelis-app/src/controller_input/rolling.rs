//! Correspondence between a carried CC stamp and a completed graph
//! callback. Only the live RT owner can supply the current head.

use std::{collections::BTreeMap, ops::Range, rc::Rc};

use ruviform_media_core::{EngineFrame, InputStamp, MediaTime, TempoMap};
use synvelis_player::{
    PluginParameterBinding, TickReport,
    routing_control::{
        CurrentControlError, CurrentControlPin, CurrentControlReference, CurrentControlRequest,
        ScheduledAutomationControl, ScheduledPlanInstallEvidence,
    },
    routing_engine::{ObservedBlock, ObservedCallback},
};
use synvelis_project::{
    AutomationTimeScope, BeatPoint, ControlOwner, ControllerMappingId, ParameterRole,
    ParameterTargetId, ProjectRevision, RuntimeInstanceId, strip_channel_target_id,
};
use synvelis_workspace::{LoopPassId, PlaybackStatus, ProjectSession};

use super::{
    ControllerCcSample, ControllerClockWitness, ControllerGrantId,
    playback::{ControllerPlayback, LiveAccess, ReadOwner},
};
use crate::SessionRoutingControl;

/// A late input's measured position on the graph input clock. It cannot
/// authorize a later write or establish plugin delivery.
#[derive(Clone, Debug, PartialEq)]
pub struct ControllerRollingPosition {
    /// Mapping on the current Project revision.
    pub mapping: ControllerMappingId,
    /// Original MIDI timestamp, before clock-domain conversion.
    pub stamp: InputStamp,
    /// Original seven-bit CC value.
    pub value: u8,
    /// Mapped device frame, unchanged by polling.
    pub frame: EngineFrame,
    /// Runtime owning the terminal reservation.
    pub runtime: RuntimeInstanceId,
    /// Half-open interval between consecutive measured device cursors.
    pub device: Range<EngineFrame>,
    /// Actual callback window relative to this graph generation.
    pub node: ObservedBlock,
    /// Half-open interval on the graph's project frame clock.
    pub graph: Range<MediaTime>,
    /// Discontinuity count of the project frame clock.
    pub graph_epoch: u64,
    /// Project media time at the sample.
    pub position: MediaTime,
    /// Exact musical position from the same revision's tempo map.
    pub beat: BeatPoint,
    /// Committed Project revision of the active graph.
    pub revision: ProjectRevision,
    /// Tempo revision used by this graph.
    pub tempo_revision: u64,
    /// Uninterrupted control-session transport run.
    pub transport_generation: u64,
    /// Control-session loop pass observed at both endpoints.
    pub pass: LoopPassId,
}

pub(super) struct RollingBoundary {
    pub(super) callback: ObservedCallback,
    pub(super) plugin: Option<PluginBoundary>,
    clock: ControllerClockWitness,
    tempo: Rc<TempoMap>,
    transport_generation: u64,
    pass: LoopPassId,
    owners: BTreeMap<ControllerMappingId, (ControllerGrantId, u64)>,
}

pub(super) struct PluginBoundary {
    pub pin: CurrentControlPin,
    pub bindings: BTreeMap<ParameterTargetId, PluginParameterBinding>,
}

impl PluginBoundary {
    fn capture(
        session: &ProjectSession,
        engine: &SessionRoutingControl,
        callback: &ObservedCallback,
    ) -> Option<Self> {
        let project = session.project();
        engine.with_control_dispatch(|dispatch| {
            let pin = dispatch.capture_controller_node(project, session.revision(), callback)?;
            let bindings: BTreeMap<_, _> = project
                .control
                .controller_mappings
                .values()
                .filter(|mapping| mapping.enabled)
                .filter_map(|mapping| project.control.targets.get(&mapping.target))
                .filter(|target| {
                    target.owner == ControlOwner::Processor(pin.processor())
                        && target.role == ParameterRole::ProcessorParam
                        && target.time_scope == AutomationTimeScope::ProjectMusical
                        && target.capability.is_some()
                        && !target.is_readonly()
                })
                .filter_map(|target| Some((target.id, dispatch.binding(target.id)?)))
                .collect();
            (!bindings.is_empty()).then_some(Self { pin, bindings })
        })?
    }
}

#[derive(Clone, Copy)]
pub(super) struct RollingWindow<'a> {
    prior: &'a RollingBoundary,
    current: &'a RollingBoundary,
}

/// Keep only the two endpoints of the last measured interval. A stop or
/// pause seals them for late reports. Neither endpoint can then be used
/// to stage references or establish continuity with a later run.
#[derive(Default)]
pub(super) struct RollingHistory {
    prior: Option<RollingBoundary>,
    current: Option<RollingBoundary>,
    retired: bool,
}

impl RollingHistory {
    pub fn active(&self) -> Option<&RollingBoundary> {
        self.current.as_ref().filter(|_| !self.retired)
    }

    pub fn observe(&mut self, status: PlaybackStatus, current: Option<RollingBoundary>) {
        if status != PlaybackStatus::Playing {
            self.retired = true;
            return;
        }
        if self.retired || current.is_none() {
            self.prior = None;
        } else if self
            .current
            .as_ref()
            .is_none_or(|end| !end.callback.is_latest())
        {
            self.prior = self.current.take();
        }
        self.current = current;
        self.retired = false;
    }

    pub fn active_window(&self) -> Option<RollingWindow<'_>> {
        if self.retired {
            return None;
        }
        self.measured_window()
    }

    // A single observed endpoint can veto a stopped gesture, even if a
    // missing callback prevents us from reporting a position. Nothing
    // beyond that endpoint can be attributed to this run.
    pub fn observed_through(&self, sample: ControllerCcSample) -> bool {
        self.current.as_ref().is_some_and(|boundary| {
            let end = boundary.callback.device_end;
            sample.frame.same_epoch(end) && sample.frame.frame() <= end.frame()
        })
    }

    fn measured_window(&self) -> Option<RollingWindow<'_>> {
        self.current.as_ref()?.after(self.prior.as_ref()?)
    }

    /// Only the measured position is available after retirement. This
    /// never supplies a window for staging a reference at its right edge.
    pub fn retired_position(
        &self,
        session: &ProjectSession,
        read: &ReadOwner<'_>,
        generation: u64,
        mapping: ControllerMappingId,
        sample: ControllerCcSample,
    ) -> Option<ControllerRollingPosition> {
        let window = self.measured_window()?;
        let end = window.current;
        let control = session.control();
        let playback = control.playback();
        // Stop invalidates the run once. Pause preserves it. Another
        // discontinuity cannot be identified with this interval.
        let expected = match playback.status {
            PlaybackStatus::Stopped => end.transport_generation.checked_add(1)?,
            PlaybackStatus::Paused => end.transport_generation,
            PlaybackStatus::Playing => return None,
        };
        if control.transport_generation() != Some(expected)
            || playback.pass != end.pass
            || playback.epoch != end.callback.device_end.epoch()
            || end.callback.block.generation != generation
            || end.callback.key.project_revision != read.revision
            || !end.clock.same_owner(read.clock)
            || end.callback.tempo_revision != session.project().tempo_map.revision
            || sample.grant != read.grant
            || !window.owned_during(mapping, sample.grant)
        {
            return None;
        }
        window.position(mapping, sample)
    }
}

impl RollingBoundary {
    pub fn capture(
        session: &ProjectSession,
        engine: &SessionRoutingControl,
        access: &LiveAccess<'_>,
        prior: Option<&Self>,
    ) -> Option<Self> {
        let control = session.control();
        let playback = control.playback();
        if playback.status != PlaybackStatus::Playing || playback.loop_range.is_some() {
            return None;
        }
        let project = session.project();
        let clock = access.clock?;
        let callback = engine.controller_callback(&clock.baseline, session.revision())?;
        if callback.block.generation != access.active_generation
            || callback.key.project_id != project.project_id
            || callback.key.runtime_instance != clock.runtime
            || callback.key.engine_config_generation != clock.geometry
            || callback.key.device_clock_epoch != clock.device_epoch
            || callback.device_end != clock.now
            || callback.graph.start.base() != clock.frame_base
            || callback.tempo_revision != project.tempo_map.revision
            || playback.epoch != clock.now.epoch()
        {
            return None;
        }
        let tempo = match prior {
            Some(prev) if callback.same_graph(&prev.callback) => Rc::clone(&prev.tempo),
            _ => Rc::new(project.tempo_map.compile().ok()?),
        };
        // The session can veto a mismatched graph. Its UI playhead never
        // supplies either endpoint or the position of an input sample.
        if BeatPoint::from_beat(tempo.media_to_beat(callback.graph.end).ok()?) != playback.position
        {
            return None;
        }
        Some(Self {
            plugin: PluginBoundary::capture(session, engine, &callback),
            callback,
            clock: clock.clone(),
            tempo,
            transport_generation: control.transport_generation()?,
            pass: playback.pass,
            owners: BTreeMap::new(),
        })
    }

    // An idle release may have retired a lease or advanced pickup.
    // Freeze ownership after that transition, before reading the batch.
    pub fn bind_owners(
        mut self,
        session: &ProjectSession,
        access: &LiveAccess<'_>,
        playback: &ControllerPlayback,
    ) -> Option<Self> {
        let project = session.project();
        let master = project.routing.buses.get(&project.routing.master)?.strip;
        let targets = [ParameterRole::Fader, ParameterRole::Pan]
            .map(|role| strip_channel_target_id(project, master, role));
        let learning = access.owner.arm.as_ref().map(|arm| arm.grant);
        for mapping in project.control.controller_mappings.values() {
            let Some(&grant) = access.slots.get(&mapping.source) else {
                continue;
            };
            let target = project.control.targets.get(&mapping.target)?;
            if mapping.enabled
                && Some(grant) != learning
                && ((targets.contains(&Some(target.id))
                    && target.capability.is_none()
                    && (self.callback.master_fader || self.callback.master_pan))
                    || self
                        .plugin
                        .as_ref()
                        .is_some_and(|p| p.bindings.contains_key(&target.id)))
                && target.time_scope == AutomationTimeScope::ProjectMusical
                && let Some(pickup) = playback.pickup_origin(session, mapping.id, target.id)
            {
                self.owners.insert(mapping.id, (grant, pickup));
            }
        }
        Some(self)
    }

    pub fn current_head(
        &self,
        rt: &synvelis_player::routing_engine::RoutingRt,
    ) -> Option<BeatPoint> {
        let head = if self.plugin.is_some() {
            rt.current_input_head(&self.callback)?
        } else {
            rt.current_master_head(&self.callback)?
        };
        Some(BeatPoint::from_beat(self.tempo.media_to_beat(head).ok()?))
    }

    pub fn stage_plugin(
        &self,
        session: &ProjectSession,
        engine: &SessionRoutingControl,
        pos: BeatPoint,
        frames: usize,
        references: &[CurrentControlReference],
    ) -> Option<Result<(TickReport, ScheduledPlanInstallEvidence), CurrentControlError>> {
        let request = CurrentControlRequest {
            pin: &self.plugin.as_ref()?.pin,
            window_frames: u32::try_from(frames).ok()?,
            scheduled: ScheduledAutomationControl {
                pos,
                position: self.callback.graph.end,
                offset_frames: 0,
            },
            references,
        };
        engine.with_control_dispatch(|dispatch| {
            dispatch.tick_at_controller_head(
                session.project(),
                session.revision(),
                &self.callback,
                request,
            )
        })
    }

    pub fn same_head(&self, prior: &Self) -> bool {
        prior.callback.is_latest()
            && self.callback.same_graph(&prior.callback)
            && self.same_authority(prior)
            && self
                .plugin
                .as_ref()
                .zip(prior.plugin.as_ref())
                .is_none_or(|(now, old)| now.pin.same_owner(&old.pin))
    }

    fn same_authority(&self, prior: &Self) -> bool {
        if self.transport_generation != prior.transport_generation || self.pass != prior.pass {
            return false;
        }
        match (&self.plugin, &prior.plugin) {
            (None, None) => true,
            (Some(now), Some(old)) => now.pin.same_run(&old.pin) && now.bindings == old.bindings,
            _ => false,
        }
    }

    pub fn after<'a>(&'a self, prior: &'a Self) -> Option<RollingWindow<'a>> {
        (self.callback.follows(&prior.callback) && self.same_authority(prior)).then_some(
            RollingWindow {
                prior,
                current: self,
            },
        )
    }
}

impl RollingWindow<'_> {
    fn contains(self, sample: ControllerCcSample) -> bool {
        let start = self.prior.callback.device_end;
        sample.frame.same_epoch(start)
            && (start.frame()..self.current.callback.device_end.frame())
                .contains(&sample.frame.frame())
    }

    pub fn supports(self, target: &synvelis_project::ParameterTarget) -> bool {
        match target.role {
            ParameterRole::Fader => {
                target.capability.is_none() && self.current.callback.master_fader
            }
            ParameterRole::Pan => target.capability.is_none() && self.current.callback.master_pan,
            ParameterRole::ProcessorParam => self
                .current
                .plugin
                .as_ref()
                .is_some_and(|p| p.bindings.contains_key(&target.id)),
            _ => false,
        }
    }

    /// The right edge is not a member of the completed span. It may
    /// wait for the exclusive callback owner to supply the actual head.
    pub fn at_edge(
        self,
        read: &ReadOwner<'_>,
        access: &LiveAccess<'_>,
        mapping: ControllerMappingId,
        sample: ControllerCcSample,
    ) -> bool {
        sample.frame == self.current.callback.device_end && self.owns(read, access, mapping, sample)
    }

    fn owns(
        self,
        read: &ReadOwner<'_>,
        access: &LiveAccess<'_>,
        mapping: ControllerMappingId,
        sample: ControllerCcSample,
    ) -> bool {
        let callback = &self.current.callback;
        self.owned_during(mapping, sample.grant)
            && callback.block.generation == access.active_generation
            && callback.is_latest()
            && read.clock.now == callback.device_end
            && access
                .clock
                .is_some_and(|clock| clock.now == callback.device_end)
    }

    fn owned_during(self, mapping: ControllerMappingId, grant: ControllerGrantId) -> bool {
        self.current
            .owners
            .get(&mapping)
            .is_some_and(|owner| owner.0 == grant && Some(owner) == self.prior.owners.get(&mapping))
    }

    pub fn resolve(
        self,
        read: &ReadOwner<'_>,
        access: &LiveAccess<'_>,
        mapping: ControllerMappingId,
        sample: ControllerCcSample,
    ) -> Option<ControllerRollingPosition> {
        if !self.owns(read, access, mapping, sample) {
            return None;
        }
        self.position(mapping, sample)
    }

    fn position(
        self,
        mapping: ControllerMappingId,
        sample: ControllerCcSample,
    ) -> Option<ControllerRollingPosition> {
        if !self.contains(sample) {
            return None;
        }
        let callback = &self.current.callback;
        let start = self.prior.callback.device_end;
        let end = callback.device_end;
        let offset = sample.frame.frame().checked_sub(start.frame())?;
        let position = MediaTime::new(
            callback
                .graph
                .start
                .value()
                .checked_add(i64::try_from(offset).ok()?)?,
            callback.graph.start.base(),
        );
        let beat = BeatPoint::from_beat(self.current.tempo.media_to_beat(position).ok()?);
        Some(ControllerRollingPosition {
            mapping,
            stamp: sample.stamp,
            value: sample.value,
            frame: sample.frame,
            runtime: callback.key.runtime_instance,
            device: start..end,
            node: callback.block,
            graph: callback.graph.clone(),
            graph_epoch: callback.graph_epoch,
            position,
            beat,
            revision: callback.key.project_revision,
            tempo_revision: callback.tempo_revision,
            transport_generation: self.current.transport_generation,
            pass: self.current.pass,
        })
    }
}

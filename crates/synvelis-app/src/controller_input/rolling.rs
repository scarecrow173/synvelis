//! Correspondence between a carried CC stamp and a completed master
//! callback. Only the live RT owner can supply the current head.

use std::{collections::BTreeMap, ops::Range, rc::Rc};

use ruviform_media_core::{EngineFrame, InputStamp, MediaTime, TempoMap};
use synvelis_player::routing_engine::{ObservedBlock, ObservedCallback};
use synvelis_project::{
    AutomationTimeScope, BeatPoint, ControllerMappingId, ParameterRole, ProjectRevision,
    RuntimeInstanceId, strip_channel_target_id,
};
use synvelis_workspace::{LoopPassId, PlaybackStatus, ProjectSession};

use super::{
    ControllerCcSample, ControllerGrantId,
    playback::{ControllerPlayback, LiveAccess, ReadOwner},
};
use crate::SessionRoutingControl;

/// A late input's measured position in the built-in graph. This cannot
/// be used as a plugin clock, a future scheduling token or an application
/// receipt.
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
    /// Actual master window relative to this graph generation.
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
    tempo: Rc<TempoMap>,
    transport_generation: u64,
    pass: LoopPassId,
    owners: BTreeMap<ControllerMappingId, (ControllerGrantId, u64)>,
}

#[derive(Clone, Copy)]
pub(super) struct RollingWindow<'a> {
    prior: &'a RollingBoundary,
    current: &'a RollingBoundary,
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
            callback,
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
        let control = session.control();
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
                && targets.contains(&Some(target.id))
                && target.time_scope == AutomationTimeScope::ProjectMusical
                && target.capability.is_none()
                && playback.can_write(session, mapping.id, target.id)
                && let Some(pickup) = control.controller_pickup_generation(target.id)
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
        let head = rt.current_master_head(&self.callback)?;
        Some(BeatPoint::from_beat(self.tempo.media_to_beat(head).ok()?))
    }

    pub fn after<'a>(&'a self, prior: &'a Self) -> Option<RollingWindow<'a>> {
        (self.callback.follows(&prior.callback)
            && self.transport_generation == prior.transport_generation
            && self.pass == prior.pass)
            .then_some(RollingWindow {
                prior,
                current: self,
            })
    }
}

impl RollingWindow<'_> {
    pub fn supports(self, role: ParameterRole) -> bool {
        match role {
            ParameterRole::Fader => self.current.callback.master_fader,
            ParameterRole::Pan => self.current.callback.master_pan,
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
        self.current.owners.get(&mapping).is_some_and(|owner| {
            owner.0 == sample.grant && Some(owner) == self.prior.owners.get(&mapping)
        }) && callback.block.generation == access.active_generation
            && callback.is_latest()
            && read.clock.now == callback.device_end
            && access
                .clock
                .is_some_and(|clock| clock.now == callback.device_end)
    }

    pub fn resolve(
        self,
        read: &ReadOwner<'_>,
        access: &LiveAccess<'_>,
        mapping: ControllerMappingId,
        sample: ControllerCcSample,
    ) -> Option<ControllerRollingPosition> {
        let callback = &self.current.callback;
        let start = self.prior.callback.device_end;
        let end = callback.device_end;
        if !self.owns(read, access, mapping, sample)
            || !sample.frame.same_epoch(start)
            || !(start.frame()..end.frame()).contains(&sample.frame.frame())
        {
            return None;
        }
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
            revision: read.revision,
            tempo_revision: callback.tempo_revision,
            transport_generation: self.current.transport_generation,
            pass: self.current.pass,
        })
    }
}

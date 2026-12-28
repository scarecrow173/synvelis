//! Map a carried CC stamp only inside a completed master callback.
//! Its exclusive end can qualify a ticket, never a predicted span.

use std::{collections::BTreeMap, ops::Range, rc::Rc};

use ruviform_media_core::{EngineFrame, InputStamp, MediaTime, TempoMap};
use synvelis_player::routing_engine::{ObservedBlock, ObservedCallback};
use synvelis_project::{
    AutomationTimeScope, BeatPoint, ControllerMappingId, ParameterRole, ParameterTargetId,
    ProjectRevision, RuntimeInstanceId, strip_channel_target_id,
};
use synvelis_workspace::{LoopPassId, PlaybackStatus, ProjectSession};

use super::{
    ControllerCcSample, ControllerGrantId,
    playback::{ControllerPlayback, LiveAccess, ReadOwner},
};
use crate::SessionRoutingControl;

/// A carried input's measured position in the built-in graph. This cannot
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
    pub callback: ObservedCallback,
    tempo: Rc<TempoMap>,
    transport_generation: u64,
    pass: LoopPassId,
    targets: [Option<ParameterTargetId>; 2],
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
        bindings: &ControllerPlayback,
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
        let master = project.routing.buses.get(&project.routing.master)?.strip;
        let targets = [ParameterRole::Fader, ParameterRole::Pan].map(|role| {
            let id = strip_channel_target_id(project, master, role)?;
            let target = project.control.targets.get(&id)?;
            (target.time_scope == AutomationTimeScope::ProjectMusical
                && target.capability.is_none())
            .then_some(id)
        });
        let mut boundary = Self {
            callback,
            tempo,
            transport_generation: control.transport_generation()?,
            pass: playback.pass,
            targets,
            owners: BTreeMap::new(),
        };
        boundary.refresh_owners(session, access, bindings);
        Some(boundary)
    }

    pub fn refresh_owners(
        &mut self,
        session: &ProjectSession,
        access: &LiveAccess<'_>,
        bindings: &ControllerPlayback,
    ) {
        self.owners.clear();
        let control = session.control();
        let project = session.project();
        let learning = access.owner.arm.as_ref().map(|arm| arm.grant);
        for mapping in project.control.controller_mappings.values() {
            let Some(&grant) = access.slots.get(&mapping.source) else {
                continue;
            };
            if mapping.enabled
                && Some(grant) != learning
                && self.targets.contains(&Some(mapping.target))
                && bindings.writer_available(session, mapping, grant)
                && let Some(pickup) = control.controller_pickup_generation(mapping.target)
            {
                self.owners.insert(mapping.id, (grant, pickup));
            }
        }
    }

    pub fn owns(
        &self,
        mapping: ControllerMappingId,
        grant: ControllerGrantId,
        pickup: Option<u64>,
    ) -> bool {
        pickup.is_some_and(|generation| self.owners.get(&mapping) == Some(&(grant, generation)))
            && self.callback.is_latest()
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
    pub fn supports(self, target: ParameterTargetId) -> bool {
        self.current.targets.contains(&Some(target))
    }

    pub fn start_beat(self) -> Option<BeatPoint> {
        let head = self.current.callback.graph.start;
        Some(BeatPoint::from_beat(
            self.current.tempo.media_to_beat(head).ok()?,
        ))
    }

    pub fn matches_owner(
        self,
        mapping: ControllerMappingId,
        grant: ControllerGrantId,
        pickup: Option<u64>,
    ) -> bool {
        self.current.owns(mapping, grant, pickup)
            && self.prior.owners.get(&mapping) == self.current.owners.get(&mapping)
    }

    pub fn is_current(self, read: &ReadOwner<'_>, access: &LiveAccess<'_>) -> bool {
        let callback = &self.current.callback;
        callback.block.generation == access.active_generation
            && callback.is_latest()
            && read.clock.now == callback.device_end
            && access
                .clock
                .is_some_and(|clock| clock.now == callback.device_end)
    }

    pub fn resolve(
        self,
        revision: ProjectRevision,
        mapping: ControllerMappingId,
        sample: ControllerCcSample,
    ) -> Option<ControllerRollingPosition> {
        let callback = &self.current.callback;
        let start = self.prior.callback.device_end;
        let end = callback.device_end;
        let owner = self.current.owners.get(&mapping)?;
        if owner.0 != sample.grant
            || Some(owner) != self.prior.owners.get(&mapping)
            || !callback.is_latest()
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
            revision,
            tempo_revision: callback.tempo_revision,
            transport_generation: self.current.transport_generation,
            pass: self.current.pass,
        })
    }
}

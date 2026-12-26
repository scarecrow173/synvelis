//! Offline-only graph projection for one closed track's true pre-fader cut.
//! The result is neither verified processor state nor an approved freeze artifact.

use std::collections::BTreeSet;

use ruviform_audio_core::AudioFormat;
use synvelis_project::{
    BuildBudget, BuildMode, ChannelStrip, ConnectionKind, LOWERING_POLICY_VERSION, PlaybackMapping,
    PortBinding, PortDirection, PortOwner, PortRole, ProcessorBinding, Project, RoutingBuildKey,
    RoutingModel, SemanticPort, SemanticPortId, SignalDomain, SourceId, StripOwner, TrackId,
    port_capability_generation, routing_fingerprint,
};

use super::{
    EngineConfig, GraphPortRef, Lower, PortId, SemanticLowerError, SemanticLowered, SemanticOutput,
    SkippedPlayback, engine_format,
};
use crate::lowering::plan_plain_track_playbacks;

/// A rejected request for an isolated pre-fader render graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackPreFaderError {
    /// The build identity does not describe this offline project.
    BuildKey,
    /// The selected route and engine geometry are incompatible.
    EngineGeometry,
    /// The selected track's inputs and outputs do not form a supported cut.
    OpenCut {
        /// Observable reason the cut was refused.
        detail: &'static str,
    },
    /// No supported active audio, or an unsupported selected playback.
    Playback,
    /// The existing semantic graph builder rejected its typed input or budget.
    Graph(SemanticLowerError),
}

/// A generation-local graph whose boundary carries only the selected
/// track's post-chain/pre-fader signal.
pub struct IsolatedTrackPreFader {
    track: TrackId,
    graph: SemanticLowered,
}

impl IsolatedTrackPreFader {
    /// The selected track.
    #[must_use]
    pub const fn track(&self) -> TrackId {
        self.track
    }

    /// The private offline sink boundary (not a device or the master bus).
    #[must_use]
    pub const fn boundary(&self) -> PortId {
        self.graph.device_in
    }

    /// Borrow the structural graph for independently verified offline compilation.
    #[must_use]
    pub const fn graph(&self) -> &SemanticLowered {
        &self.graph
    }
}

/// Lower only the selected track's clips, declared insert chain and
/// true pre-fader boundary. No master DSP, other tracks, live inputs,
/// send/return effects or unrelated media lookups are introduced.
///
/// Call only with an immutable snapshot. This structural step does not
/// independently verify revisions, input bytes, processor state, automation,
/// latency/tail or PCM. Never publish the isolated graph to a live device.
///
/// # Errors
/// Rejects a mismatched build key, unsupported geometry, any open cut,
/// unsupported selected playback or graph budget overrun.
pub fn lower_track_pre_fader(
    project: &Project,
    track: TrackId,
    canonical_of: &dyn Fn(SourceId) -> Option<AudioFormat>,
    engine: &EngineConfig,
    key: &RoutingBuildKey,
    generation: u64,
    budget: &BuildBudget,
) -> Result<IsolatedTrackPreFader, TrackPreFaderError> {
    if let Some(target) = super::unsupported_baked_target(project) {
        return Err(TrackPreFaderError::Graph(
            SemanticLowerError::BakedAutomationUnavailable { target },
        ));
    }
    if key.build_mode != BuildMode::Offline
        || key.lowering_policy_version != LOWERING_POLICY_VERSION
        || key.project_id != project.project_id
        || key.routing_fingerprint != routing_fingerprint(project)
        || key.capability_generation != port_capability_generation(project)
    {
        return Err(TrackPreFaderError::BuildKey);
    }
    if engine.sample_rate == 0
        || engine.block_frames == 0
        || engine.block_frames > budget.max_frames
        || !matches!(engine.channels, 1 | 2)
    {
        return Err(TrackPreFaderError::EngineGeometry);
    }
    if project.frozen_tracks.contains_key(&track) {
        return Err(open("track already frozen"));
    }
    if project.clips.values().any(|clip| {
        project
            .lanes
            .get(&clip.lane_id)
            .is_some_and(|lane| lane.track_id == track)
            && synvelis_project::control::clip_gain::target_of(project, clip.id).is_some()
    }) {
        return Err(open("ClipGain is not yet qualified for the Freeze pre-cut"));
    }
    let strip = closed_strip(project, track, u32::from(engine.channels))?;
    let mut lower = Lower::new(project, engine, SemanticOutput::default());
    if !lower.audible.contains_strip(strip.id) {
        return Err(open("track is not audible"));
    }

    let exact_format = engine_format(engine);
    let (plans, skipped) = plan_plain_track_playbacks(project, canonical_of, engine, track);
    if plans.is_empty()
        || plans.iter().any(|p| {
            p.canonical != exact_format
                || p.window.engine_len == 0
                || p.window.source_len != p.window.engine_len
                || p.loop_window.is_some()
                || p.fade.is_some()
        })
        || skipped
            .iter()
            .any(|reason| !matches!(reason, SkippedPlayback::Muted { .. }))
    {
        return Err(TrackPreFaderError::Playback);
    }

    lower.emit_device_sink();
    lower.emit_strip(strip).map_err(TrackPreFaderError::Graph)?;
    let wiring = lower
        .strip_wiring
        .get(&strip.id)
        .ok_or_else(|| open("missing lowered strip"))?;
    let (node, port) = lower.device.ok_or_else(|| open("missing private sink"))?;
    // This is an exact copy of the last insert's output, NOT the gain/pan main out.
    lower.connect(wiring.pre_tap, GraphPortRef { node, port }, None);
    let mut playbacks = Vec::with_capacity(plans.len());
    for (ordinal, plan) in plans.iter().enumerate() {
        playbacks.push(
            lower
                .emit_playback(plan, ordinal)
                .map_err(TrackPreFaderError::Graph)?,
        );
    }
    Ok(IsolatedTrackPreFader {
        track,
        graph: lower
            .finish(key, generation, budget, playbacks, vec![], skipped)
            .map_err(TrackPreFaderError::Graph)?,
    })
}

fn open(detail: &'static str) -> TrackPreFaderError {
    TrackPreFaderError::OpenCut { detail }
}

fn closed_strip(
    project: &Project,
    track: TrackId,
    channels: u32,
) -> Result<&ChannelStrip, TrackPreFaderError> {
    let routing = &project.routing;
    let mut candidates = routing
        .strips
        .values()
        .filter(|s| s.owner == StripOwner::Track(track));
    let strip = candidates
        .next()
        .ok_or_else(|| open("no authored track strip"))?;
    if candidates.next().is_some() || !project.tracks.contains_key(&track) {
        return Err(open("track must own exactly one strip"));
    }
    if project.monitoring.tracks.contains_key(&track) {
        return Err(open("track declares monitoring or recording input"));
    }
    if project.comp.take_groups.values().any(|group| {
        group.active_comp_id.is_some()
            && project
                .lanes
                .get(&group.owner_lane_id)
                .is_some_and(|lane| lane.track_id == track)
    }) {
        return Err(open("active comp can change selected playback"));
    }
    if project.clips.values().any(|clip| {
        !clip.muted
            && project
                .lanes
                .get(&clip.lane_id)
                .is_some_and(|lane| lane.track_id == track)
            && !matches!(&clip.playback.mapping, PlaybackMapping::Natural)
    }) {
        return Err(TrackPreFaderError::Playback);
    }
    let mut ports = checked_main_ports(
        routing,
        &strip.port_ids,
        PortOwner::Strip(strip.id),
        channels,
        |port| matches!(port.binding, PortBinding::Internal),
    )?;
    let chain = routing
        .chains
        .get(&strip.chain)
        .ok_or_else(|| open("missing track chain"))?;
    if routing
        .strips
        .values()
        .filter(|other| other.chain == strip.chain)
        .count()
        != 1
    {
        return Err(open("track chain has multiple strip owners"));
    }
    let mut processors = BTreeSet::new();
    for id in &chain.processors {
        let p = routing
            .processors
            .get(id)
            .ok_or_else(|| open("missing track processor"))?;
        let ProcessorBinding::Resolved(expected) = &p.binding else {
            return Err(open("unresolved track processor"));
        };
        if p.id != *id
            || !processors.insert(*id)
            || routing
                .chains
                .values()
                .filter(|other| other.processors.contains(id))
                .count()
                != 1
        {
            return Err(open("track processor is not uniquely owned"));
        }
        ports.extend(checked_main_ports(routing, &p.port_ids, PortOwner::Processor(*id), channels,
            |port| matches!(&port.binding, PortBinding::PluginDeclared {
                plugin, capability_revision, ..
            } if *plugin == expected.descriptor && *capability_revision == expected.capability_revision))?);
    }
    require_single_main(routing, strip, channels, &ports)?;
    Ok(strip)
}

fn checked_main_ports(
    routing: &RoutingModel,
    ids: &[SemanticPortId],
    owner: PortOwner,
    channels: u32,
    bound: impl Fn(&SemanticPort) -> bool,
) -> Result<BTreeSet<SemanticPortId>, TrackPreFaderError> {
    // Do not trust only the owner's port_ids array: a route through a
    // hidden owner port would otherwise escape the crossing-edge check.
    if ids.len() != 2 || routing.ports.values().filter(|p| p.owner == owner).count() != 2 {
        return Err(open("cut owner does not have exactly two main ports"));
    }
    let mut directions = (false, false);
    for id in ids {
        let port = routing
            .ports
            .get(id)
            .ok_or_else(|| open("declared port missing"))?;
        if port.id != *id
            || port.owner != owner
            || port.role != PortRole::Main
            || port.domain != SignalDomain::Audio
            || !bound(port)
        {
            return Err(open("sidechain, unbound or inconsistent port"));
        }
        if port.channels != channels {
            return Err(TrackPreFaderError::EngineGeometry);
        }
        match port.direction {
            PortDirection::Input => directions.0 = true,
            PortDirection::Output => directions.1 = true,
        }
    }
    if directions != (true, true) {
        return Err(open("main ports must include one input and one output"));
    }
    Ok(ids.iter().copied().collect())
}

fn require_single_main(
    routing: &RoutingModel,
    strip: &ChannelStrip,
    channels: u32,
    ports: &BTreeSet<SemanticPortId>,
) -> Result<(), TrackPreFaderError> {
    let master = routing
        .buses
        .get(&routing.master)
        .and_then(|b| routing.strips.get(&b.strip))
        .ok_or_else(|| open("missing master strip"))?;
    if master.owner != StripOwner::Bus(routing.master) {
        return Err(open("master strip does not belong to the master bus"));
    }
    let master_ports = checked_main_ports(
        routing,
        &master.port_ids,
        PortOwner::Strip(master.id),
        channels,
        |port| matches!(port.binding, PortBinding::Internal),
    )?;
    let mut outgoing = false;
    for conn in routing.connections.values().filter(|conn| conn.enabled) {
        if ports.contains(&conn.destination) {
            return Err(open("incoming route crosses the cut"));
        }
        if !ports.contains(&conn.source) {
            continue;
        }
        let (Some(from), Some(to)) = (
            routing.ports.get(&conn.source),
            routing.ports.get(&conn.destination),
        ) else {
            return Err(open("cut route endpoint missing"));
        };
        if outgoing
            || conn.kind != ConnectionKind::Main
            || conn.channel_map.is_some()
            || from.owner != PortOwner::Strip(strip.id)
            || from.direction != PortDirection::Output
            || !master_ports.contains(&conn.destination)
            || to.direction != PortDirection::Input
        {
            return Err(open(
                "only one unconverted main route to master is supported",
            ));
        }
        outgoing = true;
    }
    if outgoing {
        Ok(())
    } else {
        Err(open("downstream main route missing"))
    }
}

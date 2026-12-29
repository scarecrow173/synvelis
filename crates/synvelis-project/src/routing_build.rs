//! SF-03 slice 1 — semantic→runtime build contract types.
//!
//! This module owns the *boundary contract* between the persisted
//! semantic routing model ([`crate::routing`]) and the Ruviform typed
//! graph/runtime: the build key that binds a prepared plan to an exact
//! project snapshot and capability set, the compile request, the
//! generation-scoped [`RoutingSourceMap`] that resolves stable
//! semantic IDs to transient runtime IDs, and the activation
//! state/receipt evidence that keeps non-RT publish success distinct
//! from RT-observed activation.
//!
//! Runtime IDs (`NodeId`/`PortId`/`ConnectionId`) issued by
//! `ruviform_graph::GraphBuilder` are graph-local and never persisted
//! into `Project`; they exist only inside a [`RoutingSourceMap`]
//! scoped to one build generation. Nothing in this module performs
//! I/O or owns a runtime — it is pure contract and projection.

use std::collections::{BTreeMap, BTreeSet};

use ruviform_graph::{ConnectionId, NodeId, PortId, PortRef};
use serde::Serialize;

use crate::control::{ParameterRole, ParameterTarget};
use crate::controller::ProjectRevision;
use crate::id::{
    BusId, ClipId, CompId, CompRegionId, CompTransitionId, ProcessorId, ProjectId,
    RoutingConnectionId, SemanticPortId, SendId, StripId,
};
use crate::project::Project;

/// Bumped when the semantic→graph lowering policy changes shape.
/// Part of [`RoutingBuildKey`]: a policy bump invalidates every
/// prepared plan even when the project snapshot is unchanged.
pub const LOWERING_POLICY_VERSION: u32 = 1;

/// Caller correlation id for one compile/publish attempt.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RoutingBuildRequestId(pub u64);

/// Identity of one runtime instance — generation numbers are only
/// meaningful within the instance that issued them, so receipts and
/// build keys carry it explicitly.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuntimeInstanceId(pub u64);

/// Device/engine clock epoch a build targets — distinct from the
/// persisted project `ClockEpochId`; runtime-scoped evidence only.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuntimeClockEpochRef(pub u64);

/// Whether the build feeds a realtime engine or an offline render.
/// Kept explicit so preview tolerance and export fail-closed policy
/// can diverge later without changing the contract.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BuildMode {
    /// Realtime playback path.
    Realtime,
    /// Offline render path.
    Offline,
}

/// Resource ceiling the compile must respect.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BuildBudget {
    /// Maximum graph nodes the lowering may emit.
    pub max_nodes: usize,
    /// Maximum graph connections the lowering may emit.
    pub max_connections: usize,
    /// Maximum callback frames the compiled plan serves.
    pub max_frames: usize,
}

/// Deterministic fingerprint of the graph-relevant semantic content
/// of a project — routing model, strip/processor control bases,
/// timeline structure and comp registry. Project `name`, view state
/// and automation *curves* are excluded: they cannot change the
/// lowered graph.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RoutingFingerprint(pub u64);

/// The full identity of one prepared routing build. Two keys are
/// publish-compatible only when every field matches; [`Self::semantic_eq`]
/// compares everything except `project_revision` for the `NoRebuild`
/// evidence path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingBuildKey {
    /// Owning project.
    pub project_id: ProjectId,
    /// Committed project revision the semantic snapshot came from.
    pub project_revision: ProjectRevision,
    /// Graph-relevant semantic content fingerprint.
    pub routing_fingerprint: RoutingFingerprint,
    /// Resolved-plugin/declared-port capability generation — the
    /// *project-side* half of the capability pin
    /// ([`crate::port_capability_generation`]). Host-side capability
    /// state (processor-host boundary/catalog/factory registrations)
    /// is outside the persisted model and is pinned separately by
    /// `synvelis_player::RoutingEngine` at `prepare`/`publish` —
    /// drift on either half mints
    /// `RoutingFault::PluginCapabilityChanged`.
    pub capability_generation: u64,
    /// Engine geometry generation (rate/channels/block).
    pub engine_config_generation: u64,
    /// Canonical source format generation.
    pub source_format_generation: u64,
    /// Lowering policy version.
    pub lowering_policy_version: u32,
    /// Realtime vs offline intent.
    pub build_mode: BuildMode,
    /// Target device clock epoch.
    pub device_clock_epoch: RuntimeClockEpochRef,
    /// Runtime instance the plan is built for.
    pub runtime_instance: RuntimeInstanceId,
}

impl RoutingBuildKey {
    /// Whether `self` and `other` describe the same executable graph
    /// ignoring only the project revision — the `NoRebuild` evidence
    /// comparison (a rename or view-only change keeps this true).
    #[must_use]
    pub fn semantic_eq(&self, other: &Self) -> bool {
        self.project_id == other.project_id
            && self.routing_fingerprint == other.routing_fingerprint
            && self.capability_generation == other.capability_generation
            && self.engine_config_generation == other.engine_config_generation
            && self.source_format_generation == other.source_format_generation
            && self.lowering_policy_version == other.lowering_policy_version
            && self.build_mode == other.build_mode
            && self.device_clock_epoch == other.device_clock_epoch
            && self.runtime_instance == other.runtime_instance
    }
}

/// Everything a caller supplies to start one build. The semantic
/// snapshot itself is the live `&Project` passed alongside — the
/// request pins *which* revision/capability set it must match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingCompileRequest {
    /// Caller correlation id echoed into receipts.
    pub request_id: RoutingBuildRequestId,
    /// The committed revision the caller believes is live.
    pub expected_project_revision: ProjectRevision,
    /// Realtime vs offline intent.
    pub mode: BuildMode,
    /// Resource ceiling for the compile.
    pub resource_budget: BuildBudget,
    /// Runtime instance being built for.
    pub runtime_instance: RuntimeInstanceId,
    /// Target device clock epoch.
    pub device_clock_epoch: RuntimeClockEpochRef,
}

/// Why a semantic entity could not be resolved to a runtime object —
/// explicit, never a silent fallback.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AvailabilityReason {
    /// A plugin/processor instance is not available for this build.
    PluginUnavailable,
    /// The resolved binding drifted from its declared capability.
    CapabilityMismatch,
    /// A required runtime instance was not supplied.
    InstanceMissing,
}

/// Why a semantic entity is outside this slice's lowerable domain.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UnsupportedReason {
    /// Signal domain the lowering does not carry.
    DomainUnsupported,
    /// Port/channel layout the engine cannot represent.
    FormatUnsupported,
    /// Routing topology the lowering refuses to reinterpret.
    TopologyUnsupported,
}

/// Why a semantic entity produced no runtime object.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NotLoweredReason {
    /// The owning strip is muted/solo-excluded under `audible_strips`.
    MutedStrip,
    /// The semantic connection is disabled.
    DisabledConnection,
    /// Deliberately out of this slice's scope.
    OutOfScope,
}

/// Resolution of one semantic entity to its runtime counterpart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MappingResolution<T> {
    /// Mapped to a live runtime ID.
    Resolved(T),
    /// Entity exists but its runtime object is unavailable.
    Unavailable(AvailabilityReason),
    /// Entity is outside the lowerable domain.
    Unsupported(UnsupportedReason),
    /// Entity intentionally produced nothing.
    NotLowered(NotLoweredReason),
}

/// A semantic signal-bearing entity — the stable ID side of the
/// `SourceMap`'s node table.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SemanticNodeRef {
    /// A channel strip.
    Strip(StripId),
    /// A bus (resolved through its strip).
    Bus(BusId),
    /// A chain processor.
    Processor(ProcessorId),
}

/// What a lowered playback node plays — the stable provenance side of
/// [`RoutingPlaybackRef`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PlaybackContentRef {
    /// Explicit frozen input belongs directly to its track.
    FrozenTrack(crate::id::TrackId),
    /// A project clip.
    Clip(ClipId),
    /// An adopted comp region's base read.
    CompSegment {
        /// Owning comp.
        comp_id: CompId,
        /// Comp region.
        region_id: CompRegionId,
    },
    /// A comp transition's extended read.
    CompOverlap {
        /// Owning comp.
        comp_id: CompId,
        /// Comp transition.
        transition_id: CompTransitionId,
        /// Which side of the overlap.
        side: PlaybackOverlapSide,
    },
}

/// Side of a comp transition overlap.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PlaybackOverlapSide {
    /// Left (outgoing) side.
    Left,
    /// Right (incoming) side.
    Right,
}

/// Generation-scoped binding of one lowered playback node back to its
/// semantic provenance and destination port.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RoutingPlaybackRef {
    /// What the node plays.
    pub content: PlaybackContentRef,
    /// Runtime node ID (graph-local, never persisted).
    pub node_id: NodeId,
    /// The node's audio output port.
    pub out_port: PortId,
    /// Semantic port this playback feeds (the owning strip's main
    /// input).
    pub destination: SemanticPortId,
}

/// The semantic→runtime map for exactly one build generation. Every
/// runtime ID in here is transient: a new lowering reissues them and
/// this map is replaced wholesale — stale maps must never be applied
/// to a different generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingSourceMap {
    /// Owning project.
    pub project_id: ProjectId,
    /// Committed revision the semantic snapshot came from — must
    /// agree with the `Project` used to build the graph.
    pub project_revision: ProjectRevision,
    /// The build key this map belongs to.
    pub build_key: RoutingBuildKey,
    /// Compiled plan generation the IDs are scoped to.
    pub generation: u64,
    /// Semantic entity → runtime node resolution.
    pub semantic_nodes: BTreeMap<SemanticNodeRef, MappingResolution<NodeId>>,
    /// Semantic port → runtime port resolution.
    pub ports: BTreeMap<SemanticPortId, MappingResolution<PortRef>>,
    /// Semantic connection → runtime connection resolution.
    pub connections: BTreeMap<RoutingConnectionId, MappingResolution<ConnectionId>>,
    /// Send → resolved tap port (pre-fader dry out or post-fader main
    /// out), recorded separately because one semantic port resolves
    /// to two runtime ports depending on the send's tap.
    pub send_taps: BTreeMap<SendId, PortRef>,
    /// Playback node provenance for actual feed edges. A qualified
    /// Solo Safe relay may keep a local playback prepared but isolated;
    /// such a node has no destination binding here.
    pub playback_bindings: Vec<RoutingPlaybackRef>,
}

/// Explicit build/activation failure taxonomy — Issue #106 §5 plus
/// transactional publication admission and external commit failures.
/// Distinct contract failures retain distinct categories.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RoutingFault {
    /// The committed project revision (or project identity) moved past
    /// the prepared key — `StaleProjectSnapshot`.
    StaleProjectSnapshot,
    /// The live project's semantic fingerprint differs from the
    /// prepared key at an equal revision — a speculative plan that
    /// does not match the committed snapshot.
    SpeculativeMismatch,
    /// Plugin/port capability generation drifted from the build key.
    PluginCapabilityChanged,
    /// A clip/comp source could not be resolved for playback — the
    /// build fails closed rather than lowering to fake silence.
    MissingSource,
    /// A processor has no usable plugin/processor instance.
    PluginUnavailable,
    /// A live preset missed a due output or could no longer verify the
    /// physical stream. The committed state needs a fresh graph.
    PresetOutputUnavailable,
    /// A semantic port reference cannot be resolved to a port entity.
    PortUnresolved,
    /// A signal format, channel layout, or time mapping the lowering
    /// cannot represent.
    UnsupportedFormatOrTimeMap,
    /// The semantic routing model or lowered spec is structurally
    /// invalid (non-cycle validation, broken entity references).
    InvalidRouting,
    /// The graph contains a cycle the validator rejects.
    Cycle,
    /// A resource bound (node/connection/frame/slot/delay/processor
    /// budget) was exceeded.
    CompileResourceExceeded,
    /// The runtime command/event channel could not hold the plan
    /// delta — nothing was published, last-good retained.
    PublishQueueFull,
    /// The preceding published graph is still pending RT activation, so a
    /// transactional candidate was not admitted or externally committed.
    PreviousGenerationPending,
    /// The externally owned Project/history precommit rejected publication.
    PrecommitRejected,
    /// A published plan was processed but its generation was never
    /// observed active — activation evidence is overdue.
    ActivationNotObserved,
    /// Processor/plan retirement overflowed the bounded retire
    /// channel — a resource degradation, never a clean success.
    RetireOverflow,
    /// The request's device clock epoch or runtime instance differs
    /// from the engine's — the plan would target the wrong runtime.
    DeviceEpochChanged,
    /// The prepared plan's generation is not newer than the last
    /// published generation — an out-of-order publish that must not
    /// displace the newer plan.
    Superseded,
    /// The prepared bundle's source map / build key / generation are
    /// internally incoherent, or the published map drifted from the
    /// live state.
    BadSourceMap,
    /// Generation-tagged stale events/commands were discarded by the
    /// RT side (observed via `SharedStatus` counters).
    EventStale,
    /// An offline build included a processor instance that does not
    /// report `OfflineRenderSupport::Verified`.
    OfflineCapabilityMismatch,
}

/// Activation evidence state — `Configured`/`Validated`/`Prepared` are
/// non-RT milestones, `Published` is the non-RT `GraphRuntime::publish`
/// success point, and `Active` requires RT-observed generation
/// evidence. They are never conflated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoutingActivationState {
    /// Semantic snapshot accepted; nothing built yet.
    Configured {
        /// Project revision configured.
        project_revision: ProjectRevision,
    },
    /// Generic graph validation passed.
    Validated {
        /// Project revision validated.
        project_revision: ProjectRevision,
    },
    /// Compile finished; plan generation assigned but not published.
    Prepared {
        /// Project revision prepared.
        project_revision: ProjectRevision,
        /// Planned (compiled) generation.
        planned_generation: u64,
    },
    /// Non-RT publish succeeded — *not* proof of RT activation.
    Published {
        /// Project revision published.
        project_revision: ProjectRevision,
        /// Published generation awaiting RT observation.
        generation: u64,
    },
    /// RT callback observed the published generation. For ordinary builds
    /// (including initial load and reopen) this is graph routing evidence.
    /// A plugin may still be warming up or substituting output. The player
    /// exposes the per-attachment audio evidence separately. A live preset
    /// replacement additionally requires the first due plugin output.
    /// A later miss changes it to Failed. Last-good still identifies the
    /// last confirmed generation, even when that generation has since failed.
    Active {
        /// Project revision active.
        project_revision: ProjectRevision,
        /// Active generation.
        generation: u64,
        /// Clock epoch the activation was observed in.
        epoch: RuntimeClockEpochRef,
    },
    /// Activation cannot proceed; the previous active plan remains
    /// last-good.
    Blocked {
        /// Why activation is blocked.
        fault: RoutingFault,
        /// Last generation observed active, if any.
        last_good_generation: Option<u64>,
    },
    /// Activation attempted and failed; last-good retained.
    Failed {
        /// What failed.
        fault: RoutingFault,
        /// Last generation observed active, if any.
        last_good_generation: Option<u64>,
    },
    /// This build's plan was superseded or retired.
    Retired,
}

/// One activation evidence record — the honest answer to "how far did
/// this build actually get?" `published_generation` and
/// `observed_active_generation` are separate fields precisely so a
/// non-RT publish success can never masquerade as RT activation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingActivationReceipt {
    /// Caller correlation id, when the build came from a request.
    pub request_id: Option<RoutingBuildRequestId>,
    /// Build key the receipt refers to.
    pub build_key: Option<RoutingBuildKey>,
    /// Current evidence state.
    pub state: RoutingActivationState,
    /// Generation the compile planned.
    pub planned_generation: Option<u64>,
    /// Generation `GraphRuntime::publish` accepted.
    pub published_generation: Option<u64>,
    /// Generation the RT side was observed running.
    pub observed_active_generation: Option<u64>,
    /// Last generation confirmed under the same rules as
    /// [`RoutingActivationState::Active`]. For ordinary graphs this tracks
    /// routing, including during plugin warmup.
    pub last_good_generation: Option<u64>,
    /// Frames processed while this receipt's plan was active.
    pub frames_observed: u64,
    /// Failure detail when `state` is `Blocked`/`Failed`.
    pub fault: Option<RoutingFault>,
}

/// One drift aspect detected by reconciliation between the last
/// published plan's [`RoutingBuildKey`] and the live committed
/// snapshot / runtime counters.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RoutingReconcileMismatch {
    /// The published source map / plan identity is incoherent —
    /// project mismatch, generation gap, or key/map disagreement.
    SourceMapIdentity,
    /// The committed project revision moved past the published key.
    ProjectRevision,
    /// The live semantic fingerprint drifted from the published key.
    RoutingFingerprint,
    /// The port capability generation drifted.
    CapabilityGeneration,
    /// The engine geometry generation drifted.
    EngineConfigGeneration,
    /// The canonical source format generation drifted.
    SourceFormatGeneration,
    /// The device clock epoch or runtime instance changed.
    DeviceEpoch,
    /// RT stale-discard or retire-overflow counters advanced since
    /// the previous reconcile.
    RuntimeCounters,
    /// The published plan's RT activation is overdue or disagrees
    /// with the observed generation.
    PendingActivation,
}

/// Point-in-time reconciliation result: every drift aspect detected
/// plus the single [`RoutingFault`] recorded on the activation
/// receipt. An empty `mismatches` with `fault: None` means the
/// published plan is fully current.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingReconcileReport {
    /// Build key of the last published plan — `None` before the first
    /// successful publish (nothing to reconcile).
    pub plan_key: Option<RoutingBuildKey>,
    /// Every drift aspect detected, in check order.
    pub mismatches: Vec<RoutingReconcileMismatch>,
    /// The fault recorded on the receipt, when the plan is not
    /// current. `None` when fully current or nothing published.
    pub fault: Option<RoutingFault>,
}

/// Evidence that a newly configured project revision needs no
/// rebuild: the last published plan's [`RoutingBuildKey`] already
/// covers it on every field except `project_revision` (a rename,
/// view-only change or undo/redo that restored identical graph
/// content). This is *not* an activation receipt — it asserts only
/// that the live plan remains the correct executable graph for the
/// new revision; the plan's own `Active`/`Published` evidence is
/// unchanged and no new generation was planned, compiled or
/// published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionEquivalence {
    /// The revision the caller just configured — semantically
    /// covered by the live plan but not physically rebuilt into it.
    pub configured_project_revision: ProjectRevision,
    /// The revision the live published plan was actually built
    /// from.
    pub active_built_from_revision: ProjectRevision,
    /// The live plan's build key — every field except
    /// `project_revision` matched the new request's key.
    pub matching_semantic_build_key: RoutingBuildKey,
    /// Generation of the live published plan the IDs/evidence are
    /// scoped to.
    pub plan_generation: u64,
}

/// FNV-1a 64 over the canonical JSON projection of the
/// graph-relevant project content. Deterministic across processes;
/// collisions are possible in principle but the fingerprint is a
/// *change detector*, not a cryptographic identity — the full
/// [`RoutingBuildKey`] equality check still gates publish.
#[must_use]
pub fn routing_fingerprint(project: &Project) -> RoutingFingerprint {
    /// Trimmed target projection: display `name` cannot change the
    /// graph, so it is excluded from the fingerprint.
    #[derive(Serialize)]
    struct TargetProjection<'a> {
        id: &'a crate::id::ParameterTargetId,
        owner: crate::control::ControlOwner,
        role: ParameterRole,
        time_scope: crate::control::AutomationTimeScope,
        kind: crate::control::ValueKind,
        mapping: crate::control::ParamMapping,
        capability: Option<crate::control::TargetCapability>,
        base: f64,
    }

    let targets: Vec<TargetProjection<'_>> = project
        .control
        .targets
        .values()
        .map(|t: &ParameterTarget| TargetProjection {
            id: &t.id,
            owner: t.owner,
            role: t.role,
            time_scope: t.time_scope,
            kind: t.kind,
            mapping: t.mapping,
            capability: t.capability,
            base: t.base,
        })
        .collect();
    let mut projection = serde_json::json!({
        "routing": project.routing,
        "targets": targets,
        "tracks": project.tracks,
        "lanes": project.lanes,
        "clips": project.clips,
        "comp": project.comp,
    });
    // Same descriptor/binding with a different authored state must not
    // qualify the old runtime via execution equivalence. Keep the exact
    // legacy projection when no state is attached.
    let state_refs: std::collections::BTreeMap<_, _> = project
        .plugin_instances
        .instances
        .iter()
        .filter_map(|(processor, owner)| {
            owner
                .authored_state
                .as_ref()
                .map(|state| (processor, state))
        })
        .collect();
    if !state_refs.is_empty() {
        projection["plugin_preset_states"] = serde_json::json!(state_refs);
    }
    if !project.frozen_tracks.is_empty() {
        projection["frozen_tracks"] = serde_json::json!(project.frozen_tracks);
    }
    if !project.baked_automation.is_empty() {
        projection["baked_automation"] = serde_json::json!(project.baked_automation);
    }
    // Preserve legacy static projection exactly. When a fader/pan has
    // authored control, the prepared graph freezes the reachable series,
    // enabled source/assignment definitions and tempo. Changes in any must
    // not qualify an old graph as execution-equivalent.
    if let Some(inputs) = strip_control_inputs(project) {
        projection["strip_control"] = inputs;
    }
    if let Some(inputs) = authored_control_inputs(
        project,
        project
            .control
            .targets
            .values()
            .filter(|target| target.role == ParameterRole::ClipGain)
            .map(|target| target.id)
            .collect(),
    ) {
        projection["clip_gain_control"] = inputs;
    }
    let bytes = serde_json::to_vec(&projection).unwrap_or_default();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    RoutingFingerprint(hash)
}

fn strip_control_inputs(project: &Project) -> Option<serde_json::Value> {
    use crate::control::{ControlOwner, has_authored_time_control};
    let pending: Vec<_> = project
        .control
        .targets
        .values()
        .filter(|target| {
            matches!(target.owner, ControlOwner::Strip(_))
                && matches!(target.role, ParameterRole::Fader | ParameterRole::Pan)
                && has_authored_time_control(project, target.id)
        })
        .map(|target| target.id)
        .collect();
    authored_control_inputs(project, pending)
}

fn authored_control_inputs(
    project: &Project,
    mut pending: Vec<crate::ParameterTargetId>,
) -> Option<serde_json::Value> {
    if pending.is_empty() {
        return None;
    }
    let mut targets = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if targets.insert(id) {
            pending.extend(
                project
                    .control
                    .assignments
                    .values()
                    .filter(|link| link.enabled && link.target == id)
                    .filter_map(|link| link.depth_source),
            );
        }
    }
    let links: Vec<_> = project
        .control
        .assignments
        .values()
        .filter(|link| link.enabled && targets.contains(&link.target))
        .collect();
    let sources: BTreeSet<_> = links.iter().map(|link| link.source).collect();
    Some(serde_json::json!({
        "tempo": project.tempo_map,
        "lanes": project.control.lanes.values().filter(|lane| targets.contains(&lane.target)).collect::<Vec<_>>(),
        "assignments": links,
        "sources": project.control.sources.values().filter(|source| sources.contains(&source.id)).collect::<Vec<_>>(),
    }))
}

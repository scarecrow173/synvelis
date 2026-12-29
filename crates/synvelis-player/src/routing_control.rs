//! SF-03 slice 6 — SF-ACT-06 headless consumer: generation-scoped
//! automation→`TimedParamEvent` wiring plus the fast-control
//! active-generation gate with a bounded re-validating queue.
//!
//! [`crate::PluginBindingSession`] + [`crate::ParamDispatch`] already
//! own per-instance binding pins and plan staging, and
//! [`crate::routing_engine::RoutingEngine::take_processor_control`]
//! vends each published generation's non-RT control halves exactly
//! once. This module is the missing orchestration seam between them
//! and the semantic [`Project`]: it attaches one control surface per
//! routing plan generation, lowers evaluated automation into
//! generation-pinned `TimedParamEvent` batches, and gates point-in-time
//! fast-control writes on the **RT-observed** active generation —
//! never on the merely-published one.
//!
//! Contract highlights:
//!
//! - **Active-generation gate.** Automation ticks and fast-control
//!   deliveries run only while `active_generation == surface.generation`
//!   (the value [`RoutingEngine::rt_status`] reports after
//!   `RtRuntime::process` observes the swap). A published-but-not-yet-
//!   observed generation dispatches nothing; automation is
//!   position-driven so the next tick self-corrects, while fast
//!   controls wait in a bounded FIFO.
//! - **Bounded queue, re-validated replay.** Queued writes are never
//!   forwarded by stale `(node, param)` pairs: on drain each write is
//!   re-resolved through the *current* surface's verified binding
//!   record (`synvelis target → plugin ParamId`), so a generation swap
//!   delivers the same semantic intent to the new generation's plugin
//!   instance — or drops it typed when the target no longer binds.
//!   Overflow rejects the new write (`QueueFull`); nothing is silently
//!   evicted.
//! - **One plan per node per tick.** [`ParamDispatch::dispatch`]
//!   replaces the node's staged plan, so automation events and drained
//!   fast controls for the same node are merged into a single atomic
//!   [`PluginBindingSession::dispatch`] batch — a later batch can
//!   never silently drop an earlier write's pending events *inside one
//!   service call*. Across calls the upstream plan-replace semantics
//!   stand: a superseded plan's undelivered events are recorded
//!   `PlanReplaced` in the dispatch ledger (observable via
//!   [`ParamDispatch::observe`]), so consumers should stamp
//!   ≈current positions and service controls at a cadence where
//!   stamped events deliver before the next dispatch — automation
//!   self-corrects every tick, fast writes are point-in-time intents.
//! - **Generation-scoped evidence.** Every [`PluginParameterBinding`]
//!   pins `graph_generation` to the routing plan generation it was
//!   minted under; [`RoutingControlDispatch::sync`] mints a fresh
//!   surface (new sessions, new instance ids) per generation and the
//!   queue survives the swap for re-validation.
//! - **Reported-observation consumption.** [`Self::drain_output_reports`]
//!   is the single consumer of the plugin→host report channel
//!   (`PluginHost::drain_output_reports`): drained `ParamValue` events
//!   resolve `ParamId → target` through the same verified session
//!   bindings deliveries use, `Unavailable` answers and dead handles
//!   terminate pending ledger entries honestly, and non-terminal host
//!   errors stay typed evidence. [`Self::observe_cycle`] is the
//!   generation-scoped per-node projection half — the two never share
//!   a drain.
//! - **Parameter-notice invalidation.** [`Self::drain_param_notices`]
//!   is the `PluginHost::drain_param_notices` consumer half on the
//!   same cadence: a drained `RescanRequested` re-queries the node's
//!   publication so upstream's conservative structural invalidation
//!   reaches the surface as `Invalidated` — capability revoked,
//!   queued writes discarded, bindings refreshed — before any later
//!   enumeration runs. Other notice kinds never trigger a snapshot
//!   query; re-enumeration stays an explicit quiesced control-plane
//!   op.
//!
//! Non-RT only: attach/sync/drain run on the orchestration thread.
//! Instance snapshots take precedence over legacy caller catalogs.
//! An explicit rescan runs only on the non-RT control plane.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use ruviform_audio_plugin_bridge::{NodeStatusSnapshot, ProcessOutcomeBatch, ProcessOutcomeReport};
use ruviform_media_core::{
    ClockEpochId, EngineFrame, MediaTime, MidiEvent, PlanGeneration, ScheduleCorrelationToken,
    TimeBase, TransportCommand, TransportGeneration, TransportPlan, TransportSpan, TransportStatus,
    media_time_ticks,
};
use ruviform_plugin_core::{
    Event, EventKind, ParamInfo, ParamNotice, ParamWriteMeans, ParameterEnumerationStatus,
    ProcessStatus, TimedParamEvent,
};
use ruviform_plugin_host::{
    EndpointDetachToken, HostError, PluginHandle, ProcessOutcomeProvenance,
    ProcessOutcomeSubstitution, ReportDrain,
};
use synvelis_project::trace::ProbeObservation;
use synvelis_project::{
    BeatPoint, ClipId, ControlGraph, ControlOwner, ControlTrace, EvalPlan, EvalScratch,
    ParameterTargetId, ProcessorId, Project, ProjectRevision, RoutingSourceMap, lower_event,
    port_capability_generation,
};

use crate::binding::{
    BindingError, PluginBindingSession, PluginParameterBinding, StablePluginInstanceId,
};
use crate::dispatch::{DispatchCycle, DispatchError, ParamDispatch, ScheduledPlanKind};
use crate::driver::TransportMirror;
use crate::host::{PluginParameterSnapshotEndpoint, PluginReportDrain, ProcessorControl};
use crate::musical_transport::{MusicalTransportError, compile_project_musical_transport};
use crate::plugin_state::PluginStateEndpoint;
use crate::process_boundary::{
    BoundaryKind, BoundaryPoint, BoundarySessionError, PrecisionProvenance, ProcessBoundaryPlan,
    ProcessBoundarySession, ScheduledBoundaryCommand, ScheduledBoundaryItem, WrapSim,
};
use crate::routing_engine::{
    RoutingControl, RoutingEngine,
    targeted_preset::{PresetStatus, SplitPreset},
};
use crate::trace::{DispatchTraceAdapter, TraceAdapterConfig, TraceContext};

mod controller;
mod fast_queue;
mod preset_output;
use preset_output::PresetOutcomeLedger;
pub use preset_output::{PresetAudioReadiness, PresetOutputFailure};
mod reported_readback;
use fast_queue::FastControlQueue;
use reported_readback::ReadbackOwner;
pub use reported_readback::{CurrentPluginReadback, PluginReadbackBlock};

/// Legacy static discovery evidence for processors without a host snapshot endpoint.
pub type ParamCatalog = BTreeMap<ProcessorId, Vec<ParamInfo>>;

/// Narrow non-RT routing control surface needed to attach or sync a
/// [`RoutingControlDispatch`].
///
/// Both the legacy unified [`RoutingEngine`] and the split
/// [`RoutingControl`] implement this seam. It exposes publication
/// metadata and one-shot processor-control vending only; it never
/// exposes RT processing, so a control surface cannot use it to reach
/// the callback-owned runtime.
pub trait RoutingControlPlane {
    /// Latest generation-scoped source map, when a plan is published.
    fn control_source_map(&self) -> Option<&RoutingSourceMap>;

    /// Vends the one-shot non-RT control half for one processor in
    /// `generation`.
    fn take_control_processor(
        &mut self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<ProcessorControl>;
}

impl RoutingControlPlane for RoutingEngine {
    fn control_source_map(&self) -> Option<&RoutingSourceMap> {
        RoutingEngine::source_map(self)
    }

    fn take_control_processor(
        &mut self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<ProcessorControl> {
        RoutingEngine::take_processor_control(self, generation, processor)
    }
}

impl RoutingControlPlane for RoutingControl {
    fn control_source_map(&self) -> Option<&RoutingSourceMap> {
        RoutingControl::source_map(self)
    }

    fn take_control_processor(
        &mut self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<ProcessorControl> {
        RoutingControl::take_processor_control(self, generation, processor)
    }
}

/// A point-in-time fast-control write in the normalized host domain —
/// the same value domain [`PluginBindingSession::eval_event`] emits.
///
/// `position`/`means` are the delivery stamp; `project_revision` is
/// correlation evidence for trace keys — replay identity is decided
/// by binding re-resolution, never by the revision stamp.
#[derive(Clone, Debug, PartialEq)]
pub struct FastControlWrite {
    /// Semantic target the write addresses.
    pub target: ParameterTargetId,
    /// Normalized host value (`eval_rt`'s `host_normalized` domain).
    pub value: f64,
    /// Delivery precision the target's capability must accept.
    pub means: ParamWriteMeans,
    /// Absolute media position the event is stamped at.
    pub position: MediaTime,
    /// Project revision the intent was authored against (evidence).
    pub project_revision: ProjectRevision,
    /// Optional transport-generation binding for one-shot writes.
    /// `None` preserves the ordinary absolute-event behavior; `Some`
    /// binds the lowered event to the caller-named transport position
    /// epoch through the upstream plan-builder contract.
    pub transport_generation: Option<TransportGeneration>,
}

/// Why an accepted, queued write could not be delivered.
#[derive(Clone, Debug, PartialEq)]
pub enum FastControlDiscardReason {
    /// A published replacement lost its plugin.
    PluginUnavailable,
    /// The published preset lost output evidence, possibly after activation.
    PresetOutputUnavailable,
    /// The processor's parameter authority changed before delivery.
    ParameterAuthorityChanged(ProcessorId),
    /// The current project or surface has no binding for this target.
    UnboundTarget,
    /// The current target's capability or value check failed.
    Lowering(synvelis_project::Error),
    /// The node rejected the whole atomic batch. Every member shares
    /// the original error. A full channel is retried, never discarded.
    Dispatch(Arc<BindingError>),
}

/// One accepted write revoked before delivery.
#[derive(Clone, Debug, PartialEq)]
pub struct FastControlDiscard {
    /// Surface generation that accepted the semantic write.
    pub accepted_generation: u64,
    /// Surface generation on which delivery became impossible.
    pub generation: u64,
    /// Reason the accepted write could no longer be delivered.
    pub reason: FastControlDiscardReason,
    /// Original semantic target, value and timing pins.
    pub write: FastControlWrite,
}

/// Whether the next history edge can use the current preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetActivation {
    /// No outstanding switch and the current instance is available.
    Ready,
    /// Awaiting evidence or unable to inspect the current instance.
    Pending,
    /// The published instance is no longer usable.
    Failed,
}

/// Why a fast-control write was refused instead of delivered or
/// queued. Every variant is typed — a rejection is never a silent
/// success or a reroute to another parameter.
#[derive(Debug)]
pub enum FastControlBlock {
    /// No generation surface is attached yet.
    NoSurface,
    /// The attached surface's capability/graph pins no longer match
    /// the project — `sync` to a fresh generation is required.
    StaleSurface,
    /// The write's queue is full; the new write was rejected (older
    /// queued writes are never evicted).
    QueueFull,
    /// The target has no verified binding in the active surface.
    UnboundTarget,
    /// [`synvelis_project::lower_event`]'s capability/write gate
    /// rejected the write (missing capability, unsupported means,
    /// non-finite value).
    Lowering(synvelis_project::Error),
    /// The pinned-binding batch dispatch rejected the write
    /// ([`BindingError`] — defunct/foreign pins, node `QueueFull`,
    /// unrepresentable position).
    Dispatch(BindingError),
}

impl fmt::Display for FastControlBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSurface => write!(f, "no control surface attached"),
            Self::StaleSurface => write!(f, "control surface pins are stale"),
            Self::QueueFull => write!(f, "fast-control queue is full"),
            Self::UnboundTarget => write!(f, "target has no verified binding"),
            Self::Lowering(e) => write!(f, "lowering rejected: {e}"),
            Self::Dispatch(e) => write!(f, "dispatch rejected: {e}"),
        }
    }
}

impl std::error::Error for FastControlBlock {}

/// `Copy` projection of [`FastControlBlock`] for outcome reporting —
/// the full typed reason is available through
/// [`RoutingControlDispatch::last_block`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FastControlBlockKind {
    /// See [`FastControlBlock::NoSurface`].
    NoSurface,
    /// See [`FastControlBlock::StaleSurface`].
    StaleSurface,
    /// See [`FastControlBlock::QueueFull`].
    QueueFull,
    /// See [`FastControlBlock::UnboundTarget`].
    UnboundTarget,
    /// See [`FastControlBlock::Lowering`].
    Lowering,
    /// See [`FastControlBlock::Dispatch`].
    Dispatch,
}

impl FastControlBlock {
    /// The `Copy` kind of this block.
    #[must_use]
    pub const fn kind(&self) -> FastControlBlockKind {
        match self {
            Self::NoSurface => FastControlBlockKind::NoSurface,
            Self::StaleSurface => FastControlBlockKind::StaleSurface,
            Self::QueueFull => FastControlBlockKind::QueueFull,
            Self::UnboundTarget => FastControlBlockKind::UnboundTarget,
            Self::Lowering(_) => FastControlBlockKind::Lowering,
            Self::Dispatch(_) => FastControlBlockKind::Dispatch,
        }
    }
}

/// Why a [`RoutingControlDispatch::boundary_plan_window`] /
/// [`RoutingControlDispatch::boundary_stage_window`] call refused —
/// typed, never a silent skip. The session's own
/// [`BoundarySessionError`] is preserved verbatim under
/// [`Self::Session`].
#[derive(Debug)]
pub enum BoundaryStageError {
    /// No generation surface is attached yet.
    NoSurface,
    /// The attached surface's capability/graph pins no longer match
    /// the project — `sync` to a fresh generation is required.
    StaleSurface,
    /// The RT-observed `active_generation` does not match the
    /// surface's generation — staging is gated on activation
    /// evidence, never on the merely-published generation.
    InactiveGeneration {
        /// The generation the attached surface serves.
        surface: u64,
        /// The caller's RT-observed activation (`None` = not active).
        active: Option<u64>,
    },
    /// The processor has no boundary session on this surface —
    /// undeclared attach, no vended control, or a boundary-open
    /// refusal already recorded in `SurfaceReport::without_control`.
    NoSession(ProcessorId),
    /// The scheduled batch contained no commands. Accepting it would
    /// fabricate an outcome for a control that never existed.
    EmptyBatch,
    /// A window-relative apply offset lies outside the half-open
    /// window. The surface rejects it instead of clamping to head/end.
    ScheduleOutOfWindow {
        /// Zero-based command index in caller order.
        item: usize,
        /// Requested offset.
        offset_frames: u32,
        /// Upcoming window length.
        window_frames: u32,
    },
    /// Window prediction or checked absolute-frame materialization was
    /// unavailable. The surface never rounds or fabricates a frame.
    ScheduleWindowUnavailable,
    /// The node/restart monotonic correlation counter was exhausted.
    /// This is fail-closed because token reuse could corrupt evidence.
    CorrelationExhausted,
    /// The project musical transport source could not compile for a
    /// scheduled musical refresh; no silent default/fallback is used.
    MusicalTransportUnavailable(String),
    /// Automation evaluation or batch pin validation refused. Nothing
    /// was minted or staged.
    Binding(BindingError),
    /// Scheduled replacement-plan minting or validation refused.
    Dispatch(DispatchError),
    /// The [`ProcessBoundarySession`] refused — stale provenance,
    /// oracle refusal, or node-side `QueueFull`; the typed
    /// [`BoundarySessionError`] is preserved verbatim.
    Session(BoundarySessionError),
    /// A partially applied clock restart left the surface's node
    /// epochs divergent. Staging/wrap derivation is fail-closed until
    /// [`RoutingControlDispatch::restart_clock`] realigns every node.
    ClockEpochDiverged,
}

impl fmt::Display for BoundaryStageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSurface => write!(f, "no control surface attached"),
            Self::StaleSurface => write!(f, "control surface pins are stale"),
            Self::InactiveGeneration { surface, active } => {
                write!(
                    f,
                    "generation {surface} is not RT-active (observed {active:?})"
                )
            }
            Self::NoSession(processor) => {
                write!(f, "processor {processor} has no boundary session")
            }
            Self::EmptyBatch => write!(f, "scheduled control batch is empty"),
            Self::ScheduleOutOfWindow {
                item,
                offset_frames,
                window_frames,
            } => write!(
                f,
                "scheduled control item {item} offset {offset_frames} is outside window of {window_frames} frames"
            ),
            Self::ScheduleWindowUnavailable => {
                write!(f, "scheduled window frame materialization unavailable")
            }
            Self::CorrelationExhausted => {
                write!(f, "scheduled correlation token counter exhausted")
            }
            Self::MusicalTransportUnavailable(error) => {
                write!(f, "musical transport source unavailable: {error}")
            }
            Self::Binding(e) => write!(f, "scheduled binding validation refused: {e}"),
            Self::Dispatch(e) => write!(f, "scheduled plan mint refused: {e}"),
            Self::Session(e) => write!(f, "boundary session refused: {e}"),
            Self::ClockEpochDiverged => write!(f, "surface clock epochs diverged"),
        }
    }
}

impl std::error::Error for BoundaryStageError {}

/// Evidence for one uniform surface clock restart.
///
/// `clock_epoch` is command-predicted from the surface mirrors after a
/// successful push to every applicable node; drained scheduler receipts
/// remain the confirming truth on later observations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockRestartReport {
    /// Routing generation whose surface restarted.
    pub generation: u64,
    /// Node-cursor frame at which the new epoch starts.
    pub base_frame: u64,
    /// Uniform post-restart plugin scheduler epoch predicted for the surface.
    pub clock_epoch: ClockEpochId,
    /// Nodes that received `DeviceRestart` in this call. During divergence
    /// recovery already-restarted nodes are deliberately absent.
    pub restarted: Vec<ProcessorId>,
    /// Whether this call repaired a previously divergent surface.
    pub recovered_divergence: bool,
}

/// Why [`RoutingControlDispatch::restart_clock`] refused or partially
/// applied a clock restart — typed, never a silent mixed-epoch success.
#[derive(Debug)]
#[non_exhaustive]
pub enum ClockRestartError {
    /// No generation surface is attached yet.
    NoSurface,
    /// The RT-observed `active_generation` does not match the surface's
    /// generation — restart application is gated on activation evidence.
    InactiveGeneration {
        /// The generation the attached surface serves.
        surface: u64,
        /// The caller's RT-observed activation (`None` = not active).
        active: Option<u64>,
    },
    /// The surface has no vended plugin control nodes to restart.
    NoControlNodes,
    /// A retained node or split playback cursor needs a new graph to restart.
    RetainedCursorRequiresRebuild,
    /// A node's bounded control queue refused `DeviceRestart`. `diverged`
    /// reports whether earlier nodes in this surface had already accepted
    /// a restart; when true the surface is fail-closed until a later
    /// restart call realigns the lagging nodes.
    QueueFull {
        /// Node whose queue refused the control.
        processor: ProcessorId,
        /// Whether the surface now has divergent node clock epochs.
        diverged: bool,
    },
}

impl fmt::Display for ClockRestartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSurface => write!(f, "no control surface attached"),
            Self::InactiveGeneration { surface, active } => {
                write!(
                    f,
                    "generation {surface} is not RT-active (observed {active:?})"
                )
            }
            Self::NoControlNodes => write!(f, "surface has no plugin control nodes"),
            Self::RetainedCursorRequiresRebuild => write!(
                f,
                "retained cursor needs a fresh graph for device-clock restart"
            ),
            Self::QueueFull {
                processor,
                diverged,
            } => write!(
                f,
                "processor {processor} control queue full (clock epochs diverged: {diverged})"
            ),
        }
    }
}

impl std::error::Error for ClockRestartError {}

/// Result of [`RoutingControlDispatch::fast_control`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FastControlOutcome {
    /// Staged on the RT-active generation's plugin node.
    Delivered,
    /// Held in the bounded queue awaiting activation or re-validation.
    Queued {
        /// Queue depth after this write was accepted.
        depth: usize,
    },
    /// Refused — see [`FastControlBlock`].
    Blocked(FastControlBlockKind),
}

/// Surface-level musical transport evidence for production plans.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MusicalTransportEvidence {
    /// No project snapshot has been evaluated on this surface yet.
    #[default]
    NotEvaluated,
    /// A complete project-owned source is being supplied to new plans.
    Available {
        /// Persisted tempo snapshot revision.
        tempo_revision: u64,
        /// Project PPQN carried by the plan.
        ppqn: u16,
    },
    /// The project snapshot cannot supply musical transport; plans
    /// deliberately carry no musical half.
    Unavailable {
        /// Typed compile/validation failure.
        error: MusicalTransportError,
    },
}

/// Result of reconciling node plans with the current project musical source.
#[derive(Clone, Debug, Default)]
pub struct MusicalTransportSyncReport {
    /// `false` when no generation surface is attached.
    pub attached: bool,
    /// Source availability after evaluating the project snapshot.
    pub source: MusicalTransportEvidence,
    /// Nodes whose existing plan was rebuilt with the current source.
    pub refreshed: Vec<ProcessorId>,
    /// Nodes whose existing plan could not be rebuilt yet. The desired
    /// source remains pending and the next sync retries; the stale plan is
    /// never treated as current evidence.
    pub refresh_errors: BTreeMap<ProcessorId, String>,
}

/// Per-surface attach/sync evidence: which processors obtained
/// plugin control halves, which targets bound, which failed typed.
#[derive(Clone, Debug, Default)]
pub struct SurfaceReport {
    /// Routing plan generation this surface serves.
    pub generation: u64,
    /// Plugin-backed chain processors with a live control surface.
    pub controlled_processors: Vec<ProcessorId>,
    /// Semantic processors that yielded no control half
    /// ([`crate::StaticProcessorHost`] connections, already-vended
    /// handles, or processors absent from the published generation).
    pub without_control: Vec<ProcessorId>,
    /// Targets with a verified [`PluginParameterBinding`].
    pub bound_targets: usize,
    /// Targets whose bind failed — `target → rejection` evidence.
    pub unbound: BTreeMap<ParameterTargetId, String>,
    /// Project musical source evaluated for this surface's production plans.
    pub musical_transport: MusicalTransportEvidence,
    /// Per-node plan refresh failures from the latest musical sync.
    pub musical_refresh_errors: BTreeMap<ProcessorId, String>,
}

/// Whether the surface's per-node plugin scheduler clock epochs are
/// uniform enough for honest single-window observation.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ClockEpochSurfaceState {
    /// Every node mirror reports the same epoch (or no divergence has
    /// been detected). Observation may proceed within the ordinary
    /// generation gates.
    #[default]
    Uniform,
    /// A partially applied clock restart left node epochs divergent.
    /// Delivery, staging, and observation are fail-closed until a
    /// uniform recovery succeeds.
    Diverged,
}

impl ClockEpochSurfaceState {
    /// `true` when the surface is fail-closed for mixed clock epochs.
    #[must_use]
    pub const fn is_diverged(self) -> bool {
        matches!(self, Self::Diverged)
    }
}

/// Counters from one [`RoutingControlDispatch::tick`] call.
#[derive(Clone, Debug, Default)]
pub struct TickReport {
    /// `false` when no surface is attached — nothing ran.
    pub attached: bool,
    /// The surface's routing plan generation.
    pub generation: u64,
    /// `true` when `active_generation` did not match the surface —
    /// the tick dispatched nothing (automation self-corrects next
    /// tick; queued fast controls stay queued).
    pub gated: bool,
    /// `true` when capability/graph pins drifted — the surface is
    /// stale and requires [`RoutingControlDispatch::sync`].
    pub stale: bool,
    /// Clock-epoch uniformity evidence for this tick. `Diverged`
    /// means the tick dispatched nothing until a uniform
    /// [`RoutingControlDispatch::restart_clock`] recovery succeeds.
    pub clock_epochs: ClockEpochSurfaceState,
    /// Queued writes in atomic batches the control nodes accepted this tick.
    pub queue_delivered: usize,
    /// Queue writes dropped during drain or revoked since the prior tick.
    pub queue_dropped: usize,
    /// Each drop in `queue_dropped` exactly once, in FIFO order per drain.
    pub queue_revoked: Vec<FastControlDiscard>,
    /// Queue writes retained because the node's bounded channel was
    /// full — retried on the next active tick.
    pub queue_retained: usize,
    /// Automation evaluations attempted (bound, project-owned targets).
    pub evaluated: usize,
    /// Bound targets skipped because evaluation or lowering failed.
    pub eval_skipped: usize,
    /// `TimedParamEvent`s staged across all nodes.
    pub events: usize,
    /// Nodes that accepted a dispatch batch.
    pub nodes_dispatched: usize,
    /// Nodes whose batch dispatch failed.
    pub dispatch_errors: usize,
}

/// Counters from one [`RoutingControlDispatch::drain_output_reports`]
/// call — the generation-scoped plugin→host report consumption.
///
/// The embedded process-outcome half is the rf#1129/#1133 typed
/// observability drain collected on the same control-plane pass.
///
/// One production process outcome drained from a plugin node, pinned to
/// the generation/instance/node identity of the control surface that
/// observed it. `report.provenance` remains the upstream rf#1129/#1133
/// vocabulary verbatim: only `Observed` licenses interpreting
/// `report.result` as the plugin's own answer.
#[derive(Clone, Debug)]
pub struct ProcessOutcomeObservation {
    /// Semantic processor owning the plugin node.
    pub processor: ProcessorId,
    /// Generation of the control surface that drained the outcome.
    pub generation: u64,
    /// Stable runtime instance identity pinned by the surface session.
    pub instance_id: crate::StablePluginInstanceId,
    /// Graph node the outcome came from.
    pub node: ruviform_graph::NodeId,
    /// Endpoint detach token minted for the same attach, when the backend
    /// exposes L1 detach observability. It is identity evidence only; it
    /// never upgrades an unobserved process outcome.
    pub endpoint_detach_token: Option<ruviform_audio_plugin_bridge::EndpointDetachToken>,
    /// Upstream outcome report verbatim — physical call start/frames,
    /// legacy result value and typed provenance.
    pub report: ProcessOutcomeReport,
}

/// Loss-bracket evidence for one node's process-outcome channel.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ProcessOutcomeLossBracket {
    /// Semantic processor owning the node.
    pub processor: ProcessorId,
    /// Cumulative dropped-outcome count immediately before this drain.
    pub outcome_overflows_before: u64,
    /// Cumulative dropped-outcome count immediately after this drain.
    pub outcome_overflows_after: u64,
    /// Outcomes dropped while this drain was in progress.
    pub loss_while_draining: u64,
    /// Outcomes dropped since the previous production drain of this
    /// surface. `None` on the first drain because no earlier consumer
    /// exists to establish a tighter attribution than the cumulative
    /// counters; the cumulative values above still record that loss.
    pub loss_since_previous_drain: Option<u64>,
}

/// Typed result of draining production process-outcome channels.
#[derive(Clone, Debug, Default)]
pub struct ProcessOutcomeDrainReport {
    /// Whether a control surface was attached.
    pub attached: bool,
    /// Attached surface generation when present.
    pub generation: Option<u64>,
    /// `generation` did not name the attached surface.
    pub generation_gated: bool,
    /// The RT-observed active generation did not match the surface.
    pub inactive_gated: bool,
    /// Nodes whose outcome channel was drained.
    pub nodes_drained: usize,
    /// drained outcomes in channel order per node, flattened in processor order.
    pub outcomes: Vec<ProcessOutcomeObservation>,
    /// Per-node loss brackets, including nodes that produced no outcome.
    pub loss_brackets: Vec<ProcessOutcomeLossBracket>,
}

/// Counters from one control-plane output-report plus process-outcome
/// drain pass. Neither half fabricates success: unavailable endpoints,
/// host errors, unobservable outcomes and loss brackets remain typed.
#[derive(Clone, Debug, Default)]
pub struct ReportDrainReport {
    /// `false` when no surface is attached — nothing drained.
    pub attached: bool,
    /// The surface's routing plan generation.
    pub generation: u64,
    /// `true` when `generation` did not name the surface — every
    /// endpoint was refused before any drain ran, so a report vended
    /// for another generation can never be attributed here.
    pub generation_gated: bool,
    /// `true` when `active_generation` did not match the surface —
    /// reports stay queued plugin-side under the same gate deliveries
    /// use; the next active drain still sees them.
    pub inactive_gated: bool,
    /// Endpoints answered [`ReportDrain::Drained`].
    pub drained: usize,
    /// Endpoints with no usable report channel — `Unavailable`, a
    /// stale handle or a converged-failed instance — whose pending
    /// ledger entries moved to `Unavailable`.
    pub unavailable: usize,
    /// Endpoints whose drain failed non-terminally or answered an
    /// unknown [`ReportDrain`] variant — the ledger stays untouched.
    pub failed: usize,
    /// `Event`s appended across all drained endpoints (every kind).
    pub events: usize,
    /// `EventKind::ParamValue` reports consumed.
    pub param_reports: usize,
    /// Reports that advanced a ledger entry to `Reported`.
    pub reported: usize,
    /// Param reports without a unique current binding (including revoked
    /// and ambiguously reused raw IDs) — counted, never attributed.
    pub unbound_param: usize,
    /// Bound-param reports [`ParamDispatch::record_reported`]
    /// declined — no eligible `Scheduled`/`Dispatched` entry exists
    /// (plugin-initiated reports or already-terminal writes).
    pub no_pending: usize,
    /// Endpoints skipped: the processor has no node surface on this
    /// generation (static host connection or unvend control).
    pub unrouted: usize,
    /// Every `Err(HostError)` drain answer as `(processor, error)`;
    /// `unavailable`/`failed` record how each was classified.
    pub errors: Vec<(ProcessorId, HostError)>,
    /// Production process-outcome drain evidence collected on the same
    /// control-plane pass. This is observability only: no degradation,
    /// recovery, restart or UI policy is derived from it here.
    pub process_outcomes: ProcessOutcomeDrainReport,
}

/// Counters from one control-plane parameter-notice drain pass —
/// the `PluginHost::drain_param_notices` consumer half. Draining
/// records conservative structural invalidation upstream-side; this
/// report records what the surface observed afterwards. Nothing here
/// fabricates success: unavailable endpoints, host errors and gated
/// generations stay typed.
#[derive(Clone, Debug, Default)]
pub struct ParamNoticeDrainReport {
    /// `false` when no surface is attached — nothing drained.
    pub attached: bool,
    /// The surface's routing plan generation.
    pub generation: u64,
    /// `true` when `generation` did not name the surface — every
    /// endpoint was refused before any drain ran.
    pub generation_gated: bool,
    /// `true` when `active_generation` did not match the surface —
    /// notices stay queued plugin-side under the same gate deliveries
    /// use; the next active drain still sees them.
    pub inactive_gated: bool,
    /// Endpoints answered [`ReportDrain::Drained`].
    pub drained: usize,
    /// Endpoints with no usable notice channel — `Unavailable`, a
    /// stale handle or a converged-failed instance.
    pub unavailable: usize,
    /// Endpoints whose drain failed non-terminally or answered an
    /// unknown [`ReportDrain`] variant — notices stay queued
    /// plugin-side and the surface is untouched.
    pub failed: usize,
    /// `ParamNotice`s appended across all drained endpoints (every
    /// kind — value reports, gesture edges, rescan requests, drops).
    pub notices: usize,
    /// Drained endpoints whose batch held at least one
    /// `RescanRequested` — the only notice kind that can invalidate
    /// the host publication, so only these re-query parameter status.
    pub rescans: usize,
    /// Nodes whose post-drain status query reported an authority
    /// change or a sync error — queued writes for the processor were
    /// discarded and surface bindings refreshed, matching
    /// [`Self::sync`]'s authority-change handling.
    pub authority_changed: Vec<ProcessorId>,
    /// Endpoints skipped: the processor has no node surface on this
    /// generation (static host connection or unvend control).
    pub unrouted: usize,
    /// Every `Err(HostError)` drain answer as `(processor, error)`;
    /// `unavailable`/`failed` record how each was classified.
    pub errors: Vec<(ProcessorId, HostError)>,
}

/// Evidence from one combined drain pass — the output-report +
/// process-outcome [`ReportDrainReport`] and the parameter-notice
/// [`ParamNoticeDrainReport`] legs run together by
/// `PluginReportDrain::drain_with_project` /
/// `SessionRoutingEngine::control_drain_reports_with_project`. The
/// legs stay separate typed reports: [`ReportDrainReport`] keeps its
/// all-public field set so external struct-literal construction —
/// including the `..Default::default()` spread — is unaffected, and
/// the notice leg's evidence is never hidden inside it.
#[derive(Clone, Debug, Default)]
pub struct DrainPassReport {
    /// Output-report + process-outcome drain evidence.
    pub report: ReportDrainReport,
    /// Parameter-notice leg evidence — the combined pass always runs
    /// the leg, so this is never absent.
    pub param_notices: ParamNoticeDrainReport,
}

/// Result of [`RoutingControlDispatch::sync`].
#[derive(Clone, Debug)]
pub enum SyncOutcome {
    /// Same generation — surface refreshed in place (plan recompile /
    /// rebind as needed); no controls were re-vended.
    Current(SurfaceReport),
    /// A different generation was attached — fresh sessions, fresh
    /// instance ids; the fast-control queue was retained for
    /// re-validated replay.
    Swapped(SurfaceReport),
}

/// Failure to attach or sync a control surface.
#[derive(Debug)]
pub enum ControlDispatchError {
    /// The control model does not compile against `project`
    /// ([`ControlGraph::compile`]).
    Project(synvelis_project::Error),
    /// [`ParamDispatch::new`] rejected the vended control's frame
    /// base — unreachable through [`RoutingEngine`] (the engine mints
    /// `frame_base` from its own sample rate) but typed anyway.
    Dispatch(DispatchError),
    /// The requested generation has no matching published
    /// [`synvelis_project::RoutingSourceMap`], so no honest
    /// project-revision/graph-generation trace context exists.
    SourceMap {
        /// Generation the caller asked to attach.
        generation: u64,
    },
}

/// Why a [`RoutingControlDispatch::stage_midi_plan`] /
/// [`RoutingControlDispatch::clear_midi_plan`] call refused — typed,
/// never a silent skip (TIM-02 node delivery, synvelis#623).
#[derive(Debug)]
#[non_exhaustive]
pub enum MidiStageError {
    /// A live preset has no confirmed, observable replacement yet.
    PresetActivationPending,
    /// No generation surface is attached yet.
    NoSurface,
    /// The attached surface's capability/graph pins no longer match
    /// the project — `sync` to a fresh generation is required.
    StaleSurface,
    /// The processor has no vended control node on this surface —
    /// undeclared attach, static host, or a vend failure already
    /// recorded in `SurfaceReport::without_control`.
    NoNode(ProcessorId),
    /// The [`ProcessBoundarySession`] refused — stale provenance or
    /// node-side `QueueFull`; the typed [`BoundarySessionError`] is
    /// preserved verbatim.
    Boundary(BoundarySessionError),
    /// [`ParamDispatch`] refused — `QueueFull` on the plan install,
    /// or `PositionUnrepresentable` on a frame
    /// the plan base cannot express.
    Dispatch(DispatchError),
    /// A partially applied clock restart left the surface's node
    /// epochs divergent. MIDI staging is fail-closed until
    /// [`RoutingControlDispatch::restart_clock`] realigns every node.
    ClockEpochDiverged,
}

impl fmt::Display for MidiStageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PresetActivationPending => write!(f, "live preset activation pending"),
            Self::NoSurface => write!(f, "no control surface attached"),
            Self::StaleSurface => write!(f, "control surface pins are stale"),
            Self::NoNode(processor) => {
                write!(f, "processor {processor} has no control node")
            }
            Self::Boundary(e) => write!(f, "boundary session refused: {e}"),
            Self::Dispatch(e) => write!(f, "midi dispatch refused: {e}"),
            Self::ClockEpochDiverged => write!(f, "surface clock epochs diverged"),
        }
    }
}

impl std::error::Error for MidiStageError {}

/// Counters from one [`RoutingControlDispatch::sync_midi_plans`]
/// reconcile — typed evidence for the per-node outcomes, never a
/// silent skip (synvelis#623).
#[derive(Clone, Debug, Default)]
pub struct MidiStageReport {
    /// Nodes whose staged clip content was (re-)installed — listed
    /// processors with non-empty event sets that staged cleanly.
    pub staged: Vec<ProcessorId>,
    /// Nodes whose staged clip content was dropped via an empty-plan
    /// install — processors absent from the reconcile map (or listed
    /// with an empty set) that previously held staged MIDI.
    pub cleared: Vec<ProcessorId>,
    /// Nodes whose stage/clear failed — `(processor, rendered
    /// error)` pairs preserving the typed [`MidiStageError`].
    pub errors: Vec<(ProcessorId, String)>,
}

impl fmt::Display for ControlDispatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Project(e) => write!(f, "control plan compile failed: {e}"),
            Self::Dispatch(e) => write!(f, "param dispatch attach failed: {e}"),
            Self::SourceMap { generation } => {
                write!(
                    f,
                    "no published source map for control generation {generation}"
                )
            }
        }
    }
}

impl std::error::Error for ControlDispatchError {}

/// One published generation's control surface: per-processor
/// [`PluginBindingSession`] + [`ParamDispatch`] pairs, the compiled
/// [`EvalPlan`], the caller-vended param catalogs and the last
/// attach/sync [`SurfaceReport`].
struct GenerationSurface {
    generation: u64,
    /// Capability generation pinned at attach — sessions carry the
    /// same pin; freshness is always checked against the *live*
    /// project value, never this snapshot.
    capability_generation: u64,
    /// A partially applied clock restart left node epochs divergent.
    /// While set, delivery and observation are fail-closed; a later
    /// [`RoutingControlDispatch::restart_clock`] call restarts only the
    /// lagging nodes and clears the flag once their mirror epochs realign.
    clock_epoch_diverged: bool,
    // A retained local node's generation-relative window must be proven by
    // its first actual physical receipt before any new control authority.
    targeted_window_invalid: bool,
    /// Source-map-backed trace key context for this exact routing
    /// generation. Every adapter evidence write refreshes from this
    /// pin; it is never caller-fabricated.
    trace_context: TraceContext,
    nodes: BTreeMap<ProcessorId, NodeSurface>,
    catalogs: ParamCatalog,
    plan: EvalPlan,
    scratch: EvalScratch,
    report: SurfaceReport,
}

impl GenerationSurface {
    fn prepare(
        trace_context: TraceContext,
        project: &Project,
        catalogs: &ParamCatalog,
    ) -> Result<Self, ControlDispatchError> {
        let generation = trace_context.graph_generation;
        let plan = ControlGraph::compile(project).map_err(ControlDispatchError::Project)?;
        Ok(Self {
            generation,
            capability_generation: port_capability_generation(project),
            clock_epoch_diverged: false,
            targeted_window_invalid: false,
            trace_context,
            nodes: BTreeMap::new(),
            catalogs: catalogs.clone(),
            scratch: plan.scratch(),
            plan,
            report: SurfaceReport {
                generation,
                ..SurfaceReport::default()
            },
        })
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct ReceiptAxes {
    epoch: ClockEpochId,
    transport: TransportGeneration,
    plan: PlanGeneration,
}

/// Actual control-plane observations of a stopped preset target. This is
/// not a state-capture authorization: the owner must independently prove
/// its stopped manual transport and reconcile these calls with the host's
/// accepted/settled block watermark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuiescentPresetControlEvidence {
    /// Exact attach identity from the same control node.
    pub endpoint: EndpointDetachToken,
    /// Physical calls issued and fully covered by the ordinary outcome drain.
    pub physical_calls: u64,
    /// Calls with an actual non-error outcome from the plugin.
    pub observed_calls: u64,
    /// Explicit latency warmup; never counted as an observed plugin outcome.
    pub latency_warmup_calls: u64,
    /// The scheduler and process receipts end on the same physical frame.
    pub window_confirmed: bool,
}

/// One chain processor's verified control pair.
struct NodeSurface {
    controller: controller::ControllerNode,
    // The initial empty musical plan is not a parameter/MIDI write.
    // Pin its identity so even a later clear cannot hide an old edit.
    initial_musical_plan: Option<PlanGeneration>,
    session: PluginBindingSession,
    dispatch: DispatchTraceAdapter,
    parameter_snapshot: Option<PluginParameterSnapshotEndpoint>,
    readback: ReadbackOwner,
    write_rejections: BTreeMap<ParameterTargetId, String>,
    /// Targets admitted by the latest binding pass. The session retains
    /// historical snapshot bindings to reject stale tokens; that history
    /// is not live authority for untagged plugin output reports.
    report_targets: BTreeSet<ParameterTargetId>,
    /// TIM-03 per-generation [`ProcessBoundarySession`] — `Some` only
    /// when the vended [`crate::ProcessorControl`] carried a
    /// [`crate::BoundarySessionSpec`] (the processor was attached
    /// under a boundary declaration). Pinned to this surface's
    /// instance/node/capability/graph generations; a surface swap
    /// mints a fresh session with fresh pins.
    boundary: Option<ProcessBoundarySession>,
    /// PC-C4-07 commanded-transport mirror — the same
    /// [`TransportMirror`] the driver path projects span contexts
    /// through, reused here so [`RoutingControlDispatch::observe_block`]
    /// derives each node's [`TransportSpan`] internally instead of
    /// demanding caller-fabricated transport evidence. Commanded
    /// state only: commands the surface cannot see (out-of-band
    /// `ParamDispatch::control()` pushes, scheduler-side rejections)
    /// are corrected by the next drained receipt on the generation
    /// axes — the same honesty contract the driver documents.
    transport: TransportMirror,
    /// Transport commands confirmed pushed since the last
    /// `observe_block`, in push order, with their callback-head-relative
    /// `due_frames` — resolved to absolute node-cursor dues by the
    /// next observed `call_start` (the head the node pops them at).
    staged_transport: Vec<(TransportCommand, u64)>,
    /// [`Self::staged_transport`] entries already resolved to absolute
    /// node-cursor apply frames, sorted by due — folded into
    /// `transport` once an observed `call_start` reaches each apply
    /// frame. Entries past the observed window stay queued for later
    /// observations.
    scheduled_transport: Vec<(u64, TransportCommand)>,
    /// Scheduler-faithful scalar transport projection for loop-wrap
    /// derivation — re-anchors at every wrap like upstream
    /// `TransportScheduler`, advanced through each observed window by
    /// [`Self::observe_node_block`]. Unlike `transport` (the lazy-fold
    /// mirror), this state reproduces `pos_at` across loop-region
    /// changes; see [`WrapSim`].
    wrap_sim: WrapSim,
    /// Monotonic non-zero correlation counter for scheduled control
    /// items minted by this consumer. It is never reset while the node
    /// surface lives, including across clock restarts, so in-flight
    /// tokens cannot collide; upstream treats tokens as opaque.
    next_schedule_correlation: u64,
    /// The first span `observe_block` projected for this node —
    /// diagnostic evidence mirroring the driver's `last_span`.
    last_span: Option<TransportSpan>,
    /// Exact physical node-window end supplied by its observation owner,
    /// and actual latest scheduler receipt axes, never mirror prediction.
    observed_end: Option<u64>,
    receipt_axes: Option<ReceiptAxes>,
    /// High-water mark of the upstream cumulative outcome-overflow
    /// counter accepted by the previous production drain. The counter
    /// starts at zero for a fresh attach, so zero is the correct initial
    /// baseline; outcomes overflowing before the first drain appear in
    /// `loss_since_previous_drain` as `Some(before)`.
    outcome_overflow_high_water: Option<u64>,
    /// Evidence consumed by the ordinary outcome drain, tied to this
    /// unique node/control attachment. Never reset on a clock refresh.
    preset_outcomes: PresetOutcomeLedger,
    targeted_offset: Option<u64>,
    targeted_first: bool,
    held_outcomes: Option<ProcessOutcomeBatch>,
}

type BatchEntry = (
    PluginParameterBinding,
    TimedParamEvent,
    Option<TransportGeneration>,
);

/// A node accepts or rejects the entire merged batch. Its result is
/// available to every queued write, independent of processor order.
#[derive(Default)]
struct NodeBatch {
    writes: Vec<BatchEntry>,
    outcome: Option<BatchOutcome>,
}

enum BatchOutcome {
    Delivered,
    QueueFull,
    Rejected(Arc<BindingError>),
}

/// One transport command plus its public window-relative apply
/// coordinate. This is the player-side canonical representation the app
/// seam validates and converts exactly once; upstream never receives
/// the relative value.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ScheduledTransportControl {
    /// Converted upstream transport command.
    pub command: TransportCommand,
    /// Half-open-window-relative apply offset in frames.
    pub offset_frames: u32,
}

/// One scheduled automation evaluation intent. `pos` and `position`
/// are the same instant in beat/media coordinates; the app conversion
/// owner performs the beat→media conversion exactly once.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScheduledAutomationControl {
    /// Beat-domain evaluation instant.
    pub pos: BeatPoint,
    /// Media-domain evaluation instant used as the event position.
    pub position: MediaTime,
    /// Half-open-window-relative plan-install offset in frames.
    pub offset_frames: u32,
}

/// One scheduled plan-install intent whose content is owned by the
/// surface (musical refresh or currently staged clip MIDI).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ScheduledPlanInstallControl {
    /// Half-open-window-relative plan-install offset in frames.
    pub offset_frames: u32,
}

/// One atomic scheduled-control item in semantic caller order.
#[derive(Clone, Debug, PartialEq)]
pub enum ScheduledControlBatchItem {
    /// Transport command.
    Transport(ScheduledTransportControl),
    /// Automation parameter batch evaluated at one instant.
    Automation(ScheduledAutomationControl),
    /// Current musical-source refresh install.
    MusicalPlanInstall(ScheduledPlanInstallControl),
    /// Current staged clip MIDI plan install.
    MidiPlanInstall(ScheduledPlanInstallControl),
}

impl ScheduledControlBatchItem {
    /// Window-relative apply/install offset.
    #[must_use]
    pub const fn offset_frames(&self) -> u32 {
        match *self {
            Self::Transport(item) => item.offset_frames,
            Self::Automation(item) => item.offset_frames,
            Self::MusicalPlanInstall(item) | Self::MidiPlanInstall(item) => item.offset_frames,
        }
    }
}

/// Atomic scheduled-control batch for one processor and one predicted
/// physical window. `window_start_frame` is node-cursor evidence owned
/// by the control surface; callers never supply an absolute
/// `EngineFrame` or clock epoch.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledControlBatch {
    /// Processor whose node receives the atomic group.
    pub processor: ProcessorId,
    /// Predicted node-cursor start of the upcoming window.
    pub window_start_frame: u64,
    /// Upcoming window length in frames.
    pub window_frames: u32,
    /// Commands and plan installs in caller batch order. Order is semantic.
    pub items: Vec<ScheduledControlBatchItem>,
}

/// Correlation-bearing evidence for one command accepted into the
/// atomic staging path. Acceptance is not application: terminal apply
/// or rejection evidence arrives through upstream receipts.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ScheduledControlItemEvidence {
    /// Zero-based item position in the caller's unified batch order.
    pub order: usize,
    /// Window-relative public coordinate.
    pub offset_frames: u32,
    /// Absolute epoch-scoped frame materialized by the control surface.
    pub absolute_apply: EngineFrame,
    /// Converted command staged upstream.
    pub command: TransportCommand,
    /// Consumer-minted non-zero correlation token echoed by upstream.
    pub correlation: ScheduleCorrelationToken,
}

/// Correlation-bearing evidence for one scheduled plan install accepted
/// into the atomic staging path. Acceptance is not application.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledPlanInstallEvidence {
    /// Zero-based item position in the caller's unified batch order.
    pub order: usize,
    /// Install semantic kind.
    pub kind: crate::dispatch::ScheduledPlanKind,
    /// Window-relative public coordinate.
    pub offset_frames: u32,
    /// Absolute epoch-scoped frame materialized by the control surface.
    pub absolute_apply: EngineFrame,
    /// Minted plan generation.
    pub plan_generation: PlanGeneration,
    /// Capability stamp when this is a stamped install.
    pub capability_generation: Option<ruviform_plugin_core::CapabilityGeneration>,
    /// Consumer-minted non-zero correlation token echoed by upstream.
    pub correlation: ScheduleCorrelationToken,
}

/// Result of successful scheduled-control validation, oracle approval,
/// and atomic enqueue. This proves staging, not application.
#[derive(Clone, Debug)]
pub struct ScheduledControlStageReport {
    /// Boundary oracle plan that authorized the interior discontinuities.
    pub plan: ProcessBoundaryPlan,
    /// Transport-command evidence in caller batch order.
    pub commands: Vec<ScheduledControlItemEvidence>,
    /// Plan-install evidence in caller batch order.
    pub installs: Vec<ScheduledPlanInstallEvidence>,
}

/// One exact observed current node context. The authority is only a
/// process-local generation/receipt pin, never a MIDI grant or device
/// timestamp mapping. A caller must independently prove the live input
/// owner and actual musical instant before staging a reference.
#[derive(Clone, Debug)]
pub struct CurrentControlPin {
    owner: Arc<()>,
    processor: ProcessorId,
    revision: ProjectRevision,
    generation: u64,
    axes: ReceiptAxes,
    observed_end: u64,
}

impl CurrentControlPin {
    /// Same uninterrupted attachment, host authority and transport.
    /// Individual plan installs and observed windows can advance.
    #[must_use]
    pub fn same_run(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
            && self.processor == other.processor
            && self.revision == other.revision
            && self.generation == other.generation
            && self.axes.epoch == other.axes.epoch
            && self.axes.transport == other.axes.transport
    }

    /// Identical receipt axes and physical head in the same run.
    #[must_use]
    pub fn same_owner(&self, other: &Self) -> bool {
        self.same_run(other) && self.axes == other.axes && self.observed_end == other.observed_end
    }

    /// Processor owning the observed physical call.
    #[must_use]
    pub const fn processor(&self) -> ProcessorId {
        self.processor
    }

    /// Next node-window head following the actually observed window.
    #[must_use]
    pub const fn window_start_frame(&self) -> u64 {
        self.observed_end
    }

    /// Last receipt-confirmed node clock epoch.
    #[must_use]
    pub const fn clock_epoch(&self) -> ClockEpochId {
        self.axes.epoch
    }

    /// Last receipt-confirmed node transport generation.
    #[must_use]
    pub const fn transport_generation(&self) -> TransportGeneration {
        self.axes.transport
    }
}

/// One normalized pre-modulation manual reference at a verified current
/// automation instant. The full binding is a stale/foreign-token guard,
/// not authority to address a raw plugin parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct CurrentControlReference {
    /// Expected full current binding from the surface.
    pub binding: PluginParameterBinding,
    /// Finite normalized reference in `[0, 1]`.
    pub reference: f64,
}

/// One finite, already qualified current manual/automation batch.
#[derive(Clone, Copy, Debug)]
pub struct CurrentControlRequest<'a> {
    /// Process-local actual receipt context captured before the input handoff.
    pub pin: &'a CurrentControlPin,
    /// Upcoming physical node-window frame count.
    pub window_frames: u32,
    /// Caller-qualified beat/media instant at window offset zero.
    pub scheduled: ScheduledAutomationControl,
    /// Exact bound reference overrides within the ordinary node evaluation.
    pub references: &'a [CurrentControlReference],
}

/// Current-only admission failures. None of these enter the legacy
/// semantic replay queue or enqueue an implicit transport Play.
#[derive(Debug)]
pub enum CurrentControlError {
    /// No current attached surface or project revision pin.
    StaleSurface,
    /// RT activation does not name the attached generation.
    Inactive,
    /// The current clock/transport/plan receipt or window is unproven.
    NoCurrentReceipt,
    /// The previously captured process-local context has retired.
    RetiredPin,
    /// A different pending command, install or legacy write must settle.
    Busy,
    /// The current request is not the next continuous window head.
    WrongWindow,
    /// Empty, repeated, non-finite or out-of-domain manual references.
    InvalidReference,
    /// A target's exact current binding cannot admit this reference.
    ChangedBinding,
    /// The existing atomic scheduled group refused the stage.
    Stage(BoundaryStageError),
}

struct CurrentManualOverrides {
    values: BTreeMap<ParameterTargetId, f64>,
    transport: TransportGeneration,
}

/// Why [`RoutingControlDispatch::lower_for_node`] refused a write —
/// permanent failures only (node `QueueFull` surfaces later at
/// dispatch time, never here).
enum LowerFail {
    /// No project target / processor owner / bound session record.
    Unbound,
    /// [`lower_event`]'s capability/write gate rejected the write.
    Lowering(synvelis_project::Error),
}

/// SF-ACT-06 headless control dispatcher: attaches one verified
/// control surface per routing plan generation and gates every
/// delivery on the RT-observed active generation.
///
/// Construct with [`Self::attach`] for the first generation and
/// [`Self::sync`] whenever the published generation changes; drive
/// [`Self::tick`] at the consumer's control cadence and
/// [`Self::fast_control`] for point-in-time writes.
pub struct RoutingControlDispatch {
    queue_capacity: usize,
    surface: Option<GenerationSurface>,
    queue: FastControlQueue,
    last_block: Option<FastControlBlock>,
    /// Whether the most recent [`Self::observe_block`] call observed
    /// a probe-relevant transport discontinuity — a loop wrap the
    /// node's scheduler-faithful [`WrapSim`] window walk reported,
    /// or a `SetLoop`/`ClearLoop` command that folded into a node's
    /// transport mirror — on any surface node. Recomputed on every
    /// `observe_block` (a generation-mismatched call clears it
    /// without observing); meaningful only read immediately after
    /// an `observe_block` that returned `Some`. Detection only —
    /// declaring the probe clock-epoch cut is the caller's
    /// responsibility ([`RoutingEngine::declare_probe_discontinuity`]).
    last_observed_loop_discontinuity: bool,
    // Old target control is kept through the new RT-observed activation;
    // it is never a source of commands for the newly attached surface.
    retiring_target: Option<(u64, NodeSurface)>,
    pub(crate) split_preset: Option<Rc<SplitPreset>>,
    #[cfg(feature = "binding-replay-test")]
    oversize_next_preset: bool,
}

impl RoutingControlDispatch {
    /// Attaches the control surface for `generation` of `engine`:
    /// vends each semantic processor's one-shot
    /// [`ProcessorControl`](crate::ProcessorControl), opens a
    /// [`PluginBindingSession`] + [`ParamDispatch`] pair pinned to
    /// `generation`/`port_capability_generation(project)`, compiles
    /// the [`EvalPlan`], and binds every `ControlOwner::Processor`
    /// target that declares a plugin capability.
    ///
    /// `catalogs` is compatibility evidence only for nodes without a
    /// host snapshot endpoint.
    ///
    /// # Errors
    /// [`ControlDispatchError::Project`] when the control model does
    /// not compile; [`ControlDispatchError::Dispatch`] on a frame-base
    /// mismatch (unreachable via [`RoutingEngine`]).
    pub fn attach(
        engine: &mut (impl RoutingControlPlane + ?Sized),
        generation: u64,
        project: &Project,
        catalogs: &ParamCatalog,
    ) -> Result<Self, ControlDispatchError> {
        let mut dispatcher = Self {
            queue_capacity: 64,
            surface: None,
            queue: FastControlQueue::default(),
            last_block: None,
            last_observed_loop_discontinuity: false,
            retiring_target: None,
            split_preset: None,
            #[cfg(feature = "binding-replay-test")]
            oversize_next_preset: false,
        };
        dispatcher.sync(engine, generation, project, catalogs)?;
        Ok(dispatcher)
    }

    /// Overrides the fast-control queue capacity (default 64).
    /// Unreported revocations count toward capacity until the next tick.
    /// Excess writes are rejected with `QueueFull` and never evict older entries.
    #[must_use]
    pub fn with_queue_capacity(mut self, capacity: usize) -> Self {
        self.queue_capacity = capacity;
        self
    }

    /// The attached surface's routing plan generation, if any.
    #[must_use]
    pub fn generation(&self) -> Option<u64> {
        self.surface.as_ref().map(|s| s.generation)
    }

    /// Whether the retirement fence or child confirmation is still pending.
    #[must_use]
    pub fn preset_activation_pending(&self) -> bool {
        self.retiring_target.is_some()
            || self
                .split_preset
                .as_ref()
                .is_some_and(|p| !p.failed() && !p.confirmed())
    }

    /// Refresh the current owner for history or plan reuse. A failed
    /// owner loses its bindings and queued writes even ahead of the UI poll.
    #[must_use]
    pub fn preset_activation(&mut self) -> PresetActivation {
        match self.check_split_preset() {
            PresetStatus::Failed => PresetActivation::Failed,
            PresetStatus::Ready if self.retiring_target.is_none() => PresetActivation::Ready,
            _ => PresetActivation::Pending,
        }
    }

    /// Revoke the failed replacement's bindings and discard all writes
    /// queued since its publication. The predecessor is still fenced by
    /// the first completed master block, even on the failure path.
    fn revoke_preset_control(&mut self, generation: u64) {
        let reason = match self.split_preset.as_ref().and_then(|p| p.fault()) {
            Some(synvelis_project::RoutingFault::PresetOutputUnavailable) => {
                FastControlDiscardReason::PresetOutputUnavailable
            }
            _ => FastControlDiscardReason::PluginUnavailable,
        };
        self.queue.revoke_plugin(generation, &reason);
        self.surface = None;
        self.last_observed_loop_discontinuity = false;
    }

    fn check_split_preset(&mut self) -> PresetStatus {
        let Some(preset) = &self.split_preset else {
            return PresetStatus::Ready;
        };
        // Writes and history can arrive before the next activation poll.
        // Only that poll can confirm the initial master fence.
        if preset.confirmed() {
            preset.sample_output(self.surface.as_mut());
        }
        let status = preset.control_status();
        if status == PresetStatus::Failed {
            self.revoke_preset_control(preset.generation);
        }
        status
    }

    /// Apply the control-side effects of a non-RT activation poll.
    #[doc(hidden)]
    pub fn observe_preset_activation(
        &mut self,
        receipt: &synvelis_project::RoutingActivationReceipt,
    ) {
        if let Some(preset) = &self.split_preset {
            // Use the ledger's sample for this poll. A second read could
            // revoke a surface while returning a just-issued Active receipt.
            let generation = preset.generation;
            if preset.failed() {
                self.revoke_preset_control(generation);
            }
            self.retire_preset_control(generation);
        } else if let synvelis_project::RoutingActivationState::Active { generation, .. } =
            receipt.state
        {
            self.retire_preset_control(generation);
        }
    }

    /// Release the old control after a completed block of its successor.
    /// A split owner polls activation without driving manual observation.
    #[doc(hidden)]
    pub fn retire_preset_control(&mut self, generation: u64) {
        if self
            .split_preset
            .as_ref()
            .is_some_and(|preset| preset.completed_generation() != Some(generation))
        {
            return;
        }
        if self
            .retiring_target
            .as_ref()
            .is_some_and(|(expected, _)| *expected == generation)
        {
            self.retiring_target = None;
        }
    }

    /// Current fast-control queue depth.
    #[must_use]
    pub fn queue_depth(&self) -> usize {
        self.queue.len()
    }

    /// Whether the exact sole control node is stopped at a quiescent
    /// origin with no outstanding consumer-owned dispatch to discard.
    ///
    /// This finite check is for manual preset adoption; it is not permission
    /// to replace a running graph or an out-of-band scheduler.
    #[must_use]
    pub fn is_quiescent_for_preset(&self, generation: u64, processor: ProcessorId) -> bool {
        self.static_preset_node(generation, processor)
            .is_some_and(|node| node.dispatch.is_quiescent_for_preset())
    }

    fn static_preset_node(&self, generation: u64, processor: ProcessorId) -> Option<&NodeSurface> {
        if !self.queue.is_empty() {
            return None;
        }
        let surface = self.surface.as_ref()?;
        if surface.generation != generation
            || surface.clock_epoch_diverged
            || surface.nodes.len() != 1
            || !surface.report.musical_refresh_errors.is_empty()
        {
            return None;
        }
        surface.nodes.get(&processor).filter(|node| {
            node.staged_transport.is_empty()
                && node.scheduled_transport.is_empty()
                && node.transport.is_quiescent_preset_origin()
        })
    }

    /// Return the finite capture control evidence only for the actual
    /// active, settled single-node surface. The caller must first execute
    /// the existing ordinary output/process-outcome drain and retain its
    /// reports. This read does not consume reports or send commands.
    ///
    /// Silence/warmup and observed outcomes remain separate; matching
    /// this count with a host watermark does not prove audible PCM or
    /// plugin-private state. Any unknown or late history refuses.
    #[must_use]
    pub fn quiescent_preset_control_evidence(
        &mut self,
        generation: u64,
        active_generation: Option<u64>,
        processor: ProcessorId,
    ) -> Option<QuiescentPresetControlEvidence> {
        if active_generation != Some(generation)
            || !self.is_quiescent_for_preset(generation, processor)
        {
            return None;
        }
        let node = self.surface.as_mut()?.nodes.get_mut(&processor)?;
        let outcome_ledger = node.preset_outcomes;
        let control = node.dispatch.control();
        let status = control.status().snapshot();
        if !outcome_ledger.fully_observed(&status) {
            return None;
        }
        Some(QuiescentPresetControlEvidence {
            endpoint: control.endpoint_detach_token()?,
            physical_calls: status.physical_calls,
            observed_calls: outcome_ledger.observed,
            latency_warmup_calls: outcome_ledger.latency_warmup,
            window_confirmed: node.observed_end == Some(outcome_ledger.physical_end),
        })
    }

    /// The most recent [`FastControlBlock`] — typed rejection evidence
    /// for [`FastControlOutcome::Blocked`].
    #[must_use]
    pub fn last_block(&self) -> Option<&FastControlBlock> {
        self.last_block.as_ref()
    }

    /// The attached surface's evidence report.
    #[must_use]
    pub fn report(&self) -> Option<&SurfaceReport> {
        self.surface.as_ref().map(|s| &s.report)
    }

    /// Whether a partially applied clock restart left the attached
    /// surface's node scheduler epochs divergent. While true the
    /// surface is fail-closed for delivery and observation; only
    /// [`Self::restart_clock`] may run, restarting lagging nodes until
    /// every mirror epoch realigns. `false` before attach.
    #[must_use]
    pub fn clock_epoch_diverged(&self) -> bool {
        self.surface
            .as_ref()
            .is_some_and(|surface| surface.clock_epoch_diverged)
    }

    /// The surface mirror's current plugin scheduler clock epoch for
    /// `processor` — command-predicted after a successful restart push
    /// and corrected by same-or-newer epoch receipts. `None` before
    /// attach or when the processor has no control node.
    #[must_use]
    pub fn clock_epoch(&self, processor: ProcessorId) -> Option<ClockEpochId> {
        self.surface
            .as_ref()?
            .nodes
            .get(&processor)
            .map(|node| node.transport.clock_epoch())
    }

    fn nodes_clock_epoch_diverged(nodes: &BTreeMap<ProcessorId, NodeSurface>) -> bool {
        let mut epochs = nodes.values().map(|node| node.transport.clock_epoch());
        let Some(first) = epochs.next() else {
            return false;
        };
        epochs.any(|epoch| epoch != first)
    }

    /// Explicitly restarts the plugin-node clock epoch for the attached
    /// routing surface at `base_frame` in the shared node-cursor frame
    /// series. `base_frame` must be the current shared cursor head —
    /// including recovery calls — so the rebase preserves frame continuity
    /// instead of rewinding node cursors.
    ///
    /// This is the routing-path counterpart of
    /// [`crate::HeadlessDriver::restart_attached_clock`]: every surface
    /// node receives `DeviceRestart`, the optimistic transport mirrors
    /// and scheduler-faithful wrap sims move to the new epoch/base frame,
    /// and pre-restart staged/scheduled transport entries are cleared
    /// because upstream rejects every pending apply as stale. A restart
    /// is not a seek, transport-generation bump, plan install, or frame
    /// re-validation; post-restart transport requires explicit command
    /// staging through [`Self::boundary_stage_window`], and post-restart
    /// events require an explicit plan install.
    ///
    /// Epoch ownership boundary: [`crate::routing_engine::ObservedBlock`]
    /// supplies only the physical node-cursor frame series. This surface
    /// owns per-node scheduler epoch projection through these
    /// command-predicted mirror updates and later receipt correction.
    ///
    /// Uniform application is required. If a bounded node queue refuses
    /// after earlier nodes accepted, the surface records clock divergence
    /// and becomes fail-closed. Calling this method again restarts only
    /// nodes behind the maximum mirror epoch; once every node aligns, the
    /// divergence clears. A failure before any divergence leaves the
    /// surface usable, with the refusal typed as [`ClockRestartError`].
    ///
    /// # Errors
    /// [`ClockRestartError::RetainedCursorRequiresRebuild`] for a targeted
    /// cursor or live split replacement, including after activation.
    /// [`ClockRestartError::NoSurface`] before attach,
    /// [`ClockRestartError::InactiveGeneration`] unless the surface is
    /// RT-active, [`ClockRestartError::NoControlNodes`] when nothing can
    /// restart, or [`ClockRestartError::QueueFull`] on a node queue
    /// refusal (possibly after partial application).
    pub fn restart_clock(
        &mut self,
        base_frame: u64,
        active_generation: Option<u64>,
    ) -> Result<ClockRestartReport, ClockRestartError> {
        let surface = self.surface.as_mut().ok_or(ClockRestartError::NoSurface)?;
        if self.split_preset.is_some()
            || surface
                .nodes
                .values()
                .any(|node| node.targeted_offset.is_some())
        {
            return Err(ClockRestartError::RetainedCursorRequiresRebuild);
        }
        if active_generation != Some(surface.generation) {
            return Err(ClockRestartError::InactiveGeneration {
                surface: surface.generation,
                active: active_generation,
            });
        }
        if surface.nodes.is_empty() {
            return Err(ClockRestartError::NoControlNodes);
        }
        let diverged_before = surface.clock_epoch_diverged;
        let max_epoch = surface
            .nodes
            .values()
            .map(|node| node.transport.clock_epoch().get())
            .max()
            .unwrap_or(0);
        let target_raw = if diverged_before {
            max_epoch
        } else {
            max_epoch.saturating_add(1)
        };
        let target = ClockEpochId::new(target_raw);
        let mut restarted = Vec::new();
        let mut epochs: Vec<u64> = surface
            .nodes
            .values()
            .map(|node| node.transport.clock_epoch().get())
            .collect();
        for (index, (processor, node)) in surface.nodes.iter_mut().enumerate() {
            let mut node_restarted = false;
            while node.transport.clock_epoch().get() < target_raw {
                if node.dispatch.control().device_restart(base_frame).is_err() {
                    let diverged = epochs
                        .iter()
                        .any(|epoch| Some(*epoch) != epochs.first().copied());
                    surface.clock_epoch_diverged = diverged;
                    return Err(ClockRestartError::QueueFull {
                        processor: *processor,
                        diverged,
                    });
                }
                node.transport.note_device_restart(base_frame);
                node.wrap_sim.device_restart(base_frame);
                epochs[index] = epochs[index].saturating_add(1);
                node_restarted = true;
            }
            if node_restarted {
                node.staged_transport.clear();
                node.scheduled_transport.clear();
                restarted.push(*processor);
            }
        }
        let diverged = Self::nodes_clock_epoch_diverged(&surface.nodes);
        surface.clock_epoch_diverged = diverged;
        if diverged {
            // Internal invariant: successful pushes always advance the
            // lagging node toward the maximum epoch. This branch is
            // defensive evidence, not a silent success path.
            return Err(ClockRestartError::QueueFull {
                processor: *surface.nodes.keys().next().unwrap_or(&ProcessorId::new(0)),
                diverged: true,
            });
        }
        Ok(ClockRestartReport {
            generation: surface.generation,
            base_frame,
            clock_epoch: target,
            restarted,
            recovered_divergence: diverged_before,
        })
    }

    /// Reconciles every surface node's production plan with the current
    /// project's complete musical source. Refresh rebuilds copy the prior
    /// plan's payload exactly; unavailable project state is compiled into
    /// an honest empty musical half rather than a fallback.
    pub fn sync_musical_transport(&mut self, project: &Project) -> MusicalTransportSyncReport {
        let ready = self.check_split_preset() == PresetStatus::Ready;
        let Some(mut surface) = self.surface.take() else {
            return MusicalTransportSyncReport::default();
        };
        if !ready || Self::targeted_window_unverified(&surface) {
            let report = MusicalTransportSyncReport {
                attached: true,
                source: surface.report.musical_transport.clone(),
                ..MusicalTransportSyncReport::default()
            };
            self.surface = Some(surface);
            return report;
        }
        let mut report = Self::sync_surface_musical_transport(&mut surface, project, true);
        report.attached = true;
        self.surface = Some(surface);
        report
    }

    /// The endpoint detach token of `processor`'s attached plugin node,
    /// when the backend minted one. This is a read-only identity vend:
    /// receipt query/finalize stays on the host control plane and this
    /// method neither allocates nor blocks the RT path.
    #[must_use]
    pub fn endpoint_detach_token(
        &mut self,
        processor: ProcessorId,
    ) -> Option<ruviform_audio_plugin_bridge::EndpointDetachToken> {
        self.surface
            .as_mut()?
            .nodes
            .get_mut(&processor)?
            .dispatch
            .control()
            .endpoint_detach_token()
    }

    /// The verified attach-time frame base shared by the surface's
    /// nodes (`None` before attach or when no processor is
    /// plugin-backed). Positions for [`Self::fast_control`] and
    /// automation ticks are stamped in this base.
    #[must_use]
    pub fn frame_base(&self) -> Option<TimeBase> {
        self.surface
            .as_ref()
            .and_then(|s| s.nodes.values().next().map(|n| n.dispatch.frame_base()))
    }

    /// The verified [`PluginParameterBinding`] for `target` on the
    /// attached surface — generation/capability/instance pins included.
    /// `None` before attach, for unbound targets, or after the binding
    /// went defunct. This is the cross-consumer evidence seam: the
    /// record's `graph_generation` must equal the routing plan
    /// generation the engine's receipt/source map reports.
    #[must_use]
    pub fn binding(&self, target: ParameterTargetId) -> Option<PluginParameterBinding> {
        let surface = self.surface.as_ref()?;
        if surface.report.unbound.contains_key(&target) {
            return None;
        }
        surface
            .nodes
            .values()
            .find_map(|node| node.session.binding(target).cloned())
    }

    /// Replays one caller-held `(binding, event)` pair through the
    /// current surface's generation-scoped admission and staging path.
    ///
    /// This is a feature-gated test-only oracle seam (`binding-replay-test`):
    /// production asynchronous plugin notifications do not carry binding
    /// tokens, so delayed/stale token admission cannot be stimulated through
    /// their drain path. The seam exists only to replay production-minted
    /// binding records through the same admission validation; it is compiled
    /// out of production builds and must not gain production callers.
    ///
    /// Asynchronous parameter-write responses can arrive after a
    /// detach or generation replacement. This seam applies the exact
    /// [`PluginBindingSession::dispatch`] validation before staging:
    /// a stale generation, foreign instance/node, clock mismatch, or
    /// binding-scope drift rejects atomically and reaches neither the
    /// dispatch ledger nor the plugin. `Ok(None)` means the surface is
    /// awaiting RT activation or child confirmation, so nothing was staged.
    ///
    /// # Errors
    /// [`BindingError::TargetNotBound`] when the surface or processor
    /// is absent; otherwise the first typed pin/staging violation.
    #[cfg(feature = "binding-replay-test")]
    pub fn dispatch_binding_write(
        &mut self,
        processor: ProcessorId,
        binding: &PluginParameterBinding,
        event: &TimedParamEvent,
        active_generation: Option<u64>,
    ) -> Result<Option<Arc<TransportPlan<EventKind>>>, BindingError> {
        match self.check_split_preset() {
            PresetStatus::Ready => {}
            PresetStatus::AwaitingOutput => return Ok(None),
            PresetStatus::Unobserved | PresetStatus::Failed => {
                return Err(BindingError::TargetNotBound);
            }
        }
        let Some(surface) = self.surface.as_mut() else {
            return Err(BindingError::TargetNotBound);
        };
        if active_generation != Some(surface.generation) {
            return Ok(None);
        }
        if Self::targeted_window_unverified(surface) {
            return Err(BindingError::WriteRejected {
                means: "targeted retention".into(),
                rejection: "physical window not verified".into(),
            });
        }
        if surface.clock_epoch_diverged {
            return Err(BindingError::WriteRejected {
                means: "clock_restart".into(),
                rejection: "clock_epoch_diverged".into(),
            });
        }
        let node = surface
            .nodes
            .get_mut(&processor)
            .ok_or(BindingError::TargetNotBound)?;
        let writes = [(binding.clone(), *event, None)];
        let plan = Self::dispatch_batch(node, &writes)?;
        node.staged_transport.push((TransportCommand::Play, 0));
        Ok(Some(plan))
    }

    /// The control trace for `target`, when this surface owns evidence
    /// for it. Traces are keyed by the same persisted
    /// [`ParameterTargetId`] the control model and probe subscriptions
    /// use — never by a raw node/plugin parameter id.
    #[must_use]
    pub fn trace(&self, target: ParameterTargetId) -> Option<&ControlTrace> {
        self.surface
            .as_ref()?
            .nodes
            .values()
            .find_map(|node| node.dispatch.trace(target))
    }

    /// Every control trace currently tracked by this surface.
    /// Non-RT (allocates).
    #[must_use]
    pub fn traces(&self) -> Vec<(ParameterTargetId, ControlTrace)> {
        let Some(surface) = self.surface.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for node in surface.nodes.values() {
            out.extend(node.dispatch.traces());
        }
        out
    }

    /// Records probe-channel evidence into the adapter that owns the
    /// target's verified binding or existing trace. Returns `false`
    /// when no surface node can honestly claim the target — the caller
    /// surfaces that as an unrouted drop, never as observed evidence.
    pub fn record_probe(
        &mut self,
        target: ParameterTargetId,
        observation: ProbeObservation,
    ) -> bool {
        let Some(surface) = self.surface.as_mut() else {
            return false;
        };
        let Some((_, node)) = surface.nodes.iter_mut().find(|(_, node)| {
            node.session.binding(target).is_some() || node.dispatch.trace(target).is_some()
        }) else {
            return false;
        };
        node.dispatch.record_probe(target, observation);
        true
    }

    /// The source-map-backed trace context for `generation` — the
    /// only honest source of project revision and graph generation
    /// for [`DispatchTraceAdapter`] keys.
    fn trace_context(
        engine: &(impl RoutingControlPlane + ?Sized),
        generation: u64,
    ) -> Result<TraceContext, ControlDispatchError> {
        let map = engine
            .control_source_map()
            .filter(|map| map.generation == generation)
            .ok_or(ControlDispatchError::SourceMap { generation })?;
        Ok(TraceContext {
            project_id: map.project_id,
            project_revision: map.project_revision,
            graph_generation: map.generation,
        })
    }

    /// Swaps the control surface to `generation`: same generation
    /// refreshes bindings in place (one-shot controls are *not*
    /// re-vended — sessions and dispatches persist); a different
    /// generation vends fresh controls, mints fresh sessions and
    /// retains the fast-control queue for re-validated replay.
    ///
    /// # Errors
    /// Same as [`Self::attach`].
    pub fn sync(
        &mut self,
        engine: &mut (impl RoutingControlPlane + ?Sized),
        generation: u64,
        project: &Project,
        catalogs: &ParamCatalog,
    ) -> Result<SyncOutcome, ControlDispatchError> {
        let trace_context = Self::trace_context(engine, generation)?;
        if self.check_split_preset() != PresetStatus::Ready
            && self
                .split_preset
                .as_ref()
                .is_some_and(|preset| preset.generation == generation)
        {
            return Err(ControlDispatchError::Dispatch(
                DispatchError::WriteRejected {
                    means: "bind".into(),
                    rejection: "preset_unavailable".into(),
                },
            ));
        }
        if let Some(surface) = self.surface.as_mut()
            && surface.generation == generation
        {
            if Self::targeted_window_unverified(surface) {
                return Ok(SyncOutcome::Current(surface.report.clone()));
            }
            surface.trace_context = trace_context;
            for (processor, node) in &mut surface.nodes {
                node.dispatch.update_context(trace_context);
                if Self::query_node_parameter_status(node) {
                    self.queue
                        .revoke_processor(surface.generation, project, *processor);
                }
            }
            Self::refresh_surface(surface, project, catalogs);
            Self::sync_surface_musical_transport(surface, project, false);
            return Ok(SyncOutcome::Current(surface.report.clone()));
        }
        let mut surface = GenerationSurface::prepare(trace_context, project, catalogs)?;
        Self::vend_nodes(engine, &mut surface, project);
        Self::sync_surface_musical_transport(&mut surface, project, false);
        let report = surface.report.clone();
        self.retiring_target = None;
        self.split_preset = None;
        self.surface = Some(surface);
        Ok(SyncOutcome::Swapped(report))
    }

    /// Replaces legacy static catalogs. This never replaces or refreshes
    /// host publications.
    pub fn refresh_catalogs(&mut self, project: &Project, catalogs: &ParamCatalog) {
        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        Self::refresh_surface(surface, project, catalogs);
    }

    /// Last host publication observed for `processor`, if snapshot-backed.
    #[must_use]
    pub fn parameter_status(
        &mut self,
        processor: ProcessorId,
    ) -> Option<&ParameterEnumerationStatus> {
        self.surface
            .as_mut()?
            .nodes
            .get_mut(&processor)?
            .dispatch
            .boundary_dispatch_mut()
            .parameter_status()
    }

    /// Explicitly rescans the attached instance and synchronizes its publication
    /// before admitting another write. Call only on the control plane with
    /// processing quiesced; no tick or render path invokes this method.
    ///
    /// # Errors
    /// Propagates host errors or `Unsupported` for a processor without a snapshot
    /// endpoint. A bridge lineage limit fails closed as `PluginFailed`.
    pub fn reenumerate_parameters(
        &mut self,
        project: &Project,
        processor: ProcessorId,
    ) -> Result<ParameterEnumerationStatus, HostError> {
        let surface = self.surface.as_mut().ok_or(HostError::InvalidHandle)?;
        let node = surface
            .nodes
            .get_mut(&processor)
            .ok_or(HostError::InvalidHandle)?;
        let endpoint = node
            .parameter_snapshot
            .clone()
            .ok_or(HostError::Unsupported)?;
        // Raw reports have no producer capability epoch. No later scan
        // on this handle can re-arm the finite initial readback owner.
        node.readback.retire();
        node.controller.retire();
        // A failed scan must not leave the preceding capability writable.
        if Self::query_node_parameter_status(node) {
            self.queue
                .revoke_processor(surface.generation, project, processor);
            let catalogs = surface.catalogs.clone();
            Self::refresh_surface(surface, project, &catalogs);
        }
        let status = endpoint.reenumerate()?;
        let node = surface
            .nodes
            .get_mut(&processor)
            .ok_or(HostError::InvalidHandle)?;
        let dispatch = node.dispatch.boundary_dispatch_mut();
        let authority_changed = Self::parameter_authority_changed(dispatch, &status);
        let result = dispatch.sync_parameter_status(status.clone());
        if authority_changed || result.is_err() {
            self.queue
                .revoke_processor(surface.generation, project, processor);
        }
        let catalogs = surface.catalogs.clone();
        Self::refresh_surface(surface, project, &catalogs);
        result.map_err(|_| HostError::PluginFailed)?;
        Ok(status)
    }

    /// Evaluates every bound automation target at `pos` (beat domain)
    /// / `position` (media domain — the same instant) and stages one
    /// merged batch per node, but only while `active_generation`
    /// equals the surface's generation — the RT-observed activation
    /// evidence, not the published one.
    ///
    /// `pos` and `position` must denote the same transport instant in
    /// the beat and media domains. When the surface is gated or stale
    /// the tick dispatches nothing and reports why; queued fast
    /// controls drain only on an active, current surface. For a live preset
    /// that also requires the activation poll to confirm on-time plugin output.
    /// Revocations are reported once, including on gated or detached ticks.
    pub fn tick(
        &mut self,
        project: &Project,
        pos: BeatPoint,
        position: MediaTime,
        active_generation: Option<u64>,
    ) -> TickReport {
        let status = self.check_split_preset();
        let mut report = TickReport {
            queue_revoked: self.queue.take_revoked(),
            ..TickReport::default()
        };
        if status != PresetStatus::Ready {
            if let Some(surface) = &self.surface {
                report.attached = true;
                report.generation = surface.generation;
                report.gated = true;
            }
        } else if let Some(mut surface) = self.surface.take() {
            self.tick_inner(
                &mut surface,
                project,
                pos,
                position,
                active_generation,
                &mut report,
            );
            self.surface = Some(surface);
        }
        report.queue_dropped = report.queue_revoked.len();
        report
    }

    fn tick_inner(
        &mut self,
        surface: &mut GenerationSurface,
        project: &Project,
        pos: BeatPoint,
        position: MediaTime,
        active_generation: Option<u64>,
        report: &mut TickReport,
    ) {
        report.attached = true;
        report.generation = surface.generation;
        if !Self::surface_is_current(surface, project) {
            report.stale = true;
            return;
        }
        if surface.clock_epoch_diverged {
            report.clock_epochs = ClockEpochSurfaceState::Diverged;
            return;
        }
        if surface.plan.is_stale(project) {
            let catalogs = surface.catalogs.clone();
            Self::refresh_surface(surface, project, &catalogs);
        }
        if active_generation != Some(surface.generation) {
            report.gated = true;
            return;
        }
        let mut batches: BTreeMap<ProcessorId, NodeBatch> = BTreeMap::new();
        let queued = self.queue.drain(surface, project, &mut batches);
        Self::collect_automation(surface, project, pos, position, &mut batches, report);
        Self::flush_batches(surface, &mut batches, report);
        self.queue.settle(queued, &batches, report);
    }

    /// Submits a point-in-time fast-control write.
    ///
    /// While the surface's generation is RT-active the write lowers
    /// through [`lower_event`] and dispatches immediately against the
    /// verified binding; otherwise it queues (bounded — overflow is
    /// `Blocked(QueueFull)`). Queue drain re-resolves every write
    /// through the *current* surface's bindings, so a generation swap
    /// forwards the same semantic intent to the new instance's
    /// parameter — never to a stale `(node, param)` pair.
    ///
    /// `active_generation` is the caller's RT-observed value
    /// ([`RoutingEngine::rt_status`]); `None` (stopped engine, no
    /// observed activation) always queues or blocks — never delivers.
    pub fn fast_control(
        &mut self,
        project: &Project,
        write: FastControlWrite,
        active_generation: Option<u64>,
    ) -> FastControlOutcome {
        self.last_block = None;
        let active_generation = match self.check_split_preset() {
            PresetStatus::Ready => active_generation,
            PresetStatus::AwaitingOutput => None,
            PresetStatus::Unobserved => return self.block(FastControlBlock::StaleSurface),
            PresetStatus::Failed => return self.block(FastControlBlock::NoSurface),
        };
        let Some(mut surface) = self.surface.take() else {
            return self.block(FastControlBlock::NoSurface);
        };
        let outcome = self.fast_control_inner(&mut surface, project, write, active_generation);
        self.surface = Some(surface);
        outcome
    }

    fn fast_control_inner(
        &mut self,
        surface: &mut GenerationSurface,
        project: &Project,
        write: FastControlWrite,
        active_generation: Option<u64>,
    ) -> FastControlOutcome {
        if !Self::surface_is_current(surface, project) {
            return self.block(FastControlBlock::StaleSurface);
        }
        if surface.clock_epoch_diverged {
            return self.block(FastControlBlock::Dispatch(BindingError::WriteRejected {
                means: "clock_restart".into(),
                rejection: "clock_epoch_diverged".into(),
            }));
        }
        if surface.plan.is_stale(project) {
            let catalogs = surface.catalogs.clone();
            Self::refresh_surface(surface, project, &catalogs);
        }
        if active_generation != Some(surface.generation) {
            return self.enqueue(surface.generation, write);
        }
        let (processor, entry) = match Self::lower_for_node(surface, project, &write) {
            Ok(pair) => pair,
            Err(LowerFail::Unbound) => return self.block(FastControlBlock::UnboundTarget),
            Err(LowerFail::Lowering(e)) => {
                return self.block(FastControlBlock::Lowering(e));
            }
        };
        let Some(node) = surface.nodes.get_mut(&processor) else {
            return self.block(FastControlBlock::UnboundTarget);
        };
        match Self::dispatch_batch(node, &[entry]) {
            Ok(_) => {
                // `ParamDispatch::dispatch` stages `Play` (due 0)
                // before the plan install — a successful dispatch
                // means both reached the node's control queue, so the
                // mirror records the same command at the same due.
                node.staged_transport.push((TransportCommand::Play, 0));
                FastControlOutcome::Delivered
            }
            Err(BindingError::Dispatch(DispatchError::QueueFull)) => {
                self.enqueue(surface.generation, write)
            }
            Err(e) => self.block(FastControlBlock::Dispatch(e)),
        }
    }

    /// Drains plugin→host output reports for `endpoints` — the
    /// `PluginHost::drain_output_reports` consumer half — into the
    /// attached surface's per-node dispatch ledgers.
    ///
    /// `endpoints` is the caller-vended `(processor, PluginHandle)`
    /// set for `generation` ([`RoutingEngine::plugin_state_handles`]).
    /// `drain` is the caller's host borrow — e.g.
    /// `|handle, out| host.borrow_mut().drain_output_reports(handle, out)`
    /// — injected as a seam so this surface stays host-type thin and
    /// the drain answer stays testable without an L1 worker.
    /// `generation` must name the attached surface and
    /// `active_generation` the RT-observed one ([`RoutingEngine::rt_status`]);
    /// either mismatch gates the whole call before any endpoint drains,
    /// so reports stay queued plugin-side and a foreign generation's
    /// reports can never be attributed to this surface's bindings.
    ///
    /// A `Drained` answer's events map through the node's verified
    /// session bindings — the same `ParamId → synvelis target` table
    /// deliveries resolve through, so a report can only land on a
    /// target this generation actually bound. `EventKind::ParamValue`
    /// advances the ledger via [`ParamDispatch::record_reported`];
    /// Drains every attached node's typed process-outcome channel with
    /// its upstream loss bracket. This is the single production consumer
    /// of `PluginNodeControl::drain_process_outcomes_with_loss`; callers
    /// must not drain that channel independently and then treat the
    /// evidence here as complete. Generation gates match
    /// [`Self::drain_output_reports`]: a foreign or RT-inactive generation
    /// leaves the bounded channels queued rather than attributing their
    /// outcomes to this surface.
    ///
    /// Non-RT only — draining allocates and is driven from the control
    /// cadence, never the audio callback. The outcome vocabulary is kept
    /// verbatim (`Observed`/`Substituted`/`Unobservable`); this method
    /// performs no product policy action on fatal or defined errors.
    pub fn drain_process_outcomes(
        &mut self,
        generation: u64,
        active_generation: Option<u64>,
    ) -> ProcessOutcomeDrainReport {
        let mut report = ProcessOutcomeDrainReport::default();
        let Some(mut surface) = self.surface.take() else {
            return report;
        };
        report.attached = true;
        report.generation = Some(surface.generation);
        if generation != surface.generation {
            report.generation_gated = true;
        } else if active_generation != Some(surface.generation) {
            report.inactive_gated = true;
        } else {
            for (processor, node) in &mut surface.nodes {
                let instance_id = node.session.instance_id();
                let graph_node = node.dispatch.node();
                let endpoint_detach_token = node.dispatch.control().endpoint_detach_token();
                let batch = node.take_outcomes();
                let previous_high_water = node.outcome_overflow_high_water;
                let loss_since_previous_drain = previous_high_water
                    .map(|previous| batch.outcome_overflows_before.saturating_sub(previous));
                report.nodes_drained += 1;
                report.loss_brackets.push(ProcessOutcomeLossBracket {
                    processor: *processor,
                    outcome_overflows_before: batch.outcome_overflows_before,
                    outcome_overflows_after: batch.outcome_overflows_after,
                    loss_while_draining: batch.loss_while_draining(),
                    loss_since_previous_drain,
                });
                node.outcome_overflow_high_water = Some(batch.outcome_overflows_after);
                report
                    .outcomes
                    .extend(
                        batch
                            .outcomes
                            .into_iter()
                            .map(|outcome| ProcessOutcomeObservation {
                                processor: *processor,
                                generation: surface.generation,
                                instance_id,
                                node: graph_node,
                                endpoint_detach_token,
                                report: outcome,
                            }),
                    );
            }
        }
        self.surface = Some(surface);
        if !report.generation_gated && !report.inactive_gated {
            self.sample_preset_output(generation);
        }
        report
    }

    /// `Unavailable` and stale/failed handles terminate pending
    /// entries honestly via
    /// [`ParamDispatch::mark_reporting_unavailable`]; non-terminal
    /// [`HostError`]s are typed `errors` evidence with the ledger
    /// untouched. `EventKind::Midi` and future kinds count toward
    /// `events` but never reach the parameter ledger.
    ///
    /// Non-RT only. These are the plugin's *output* reports — the
    /// node scheduler report channel stays owned by
    /// [`Self::observe_cycle`]; the two never share a drain.
    pub fn drain_output_reports(
        &mut self,
        endpoints: &[PluginStateEndpoint],
        generation: u64,
        active_generation: Option<u64>,
        drain: impl FnMut(PluginHandle, &mut Vec<Event>) -> Result<ReportDrain, HostError>,
    ) -> ReportDrainReport {
        self.drain_output_reports_inner(endpoints, generation, active_generation, None, drain)
    }

    pub(crate) fn drain_actual_output_reports(
        &mut self,
        endpoints: &[PluginStateEndpoint],
        generation: u64,
        active_generation: Option<u64>,
        actual: &PluginReportDrain,
    ) -> ReportDrainReport {
        self.drain_output_reports_inner(
            endpoints,
            generation,
            active_generation,
            Some(actual),
            |handle, out| actual.pull_output_reports(handle, out),
        )
    }

    fn drain_output_reports_inner(
        &mut self,
        endpoints: &[PluginStateEndpoint],
        generation: u64,
        active_generation: Option<u64>,
        actual: Option<&PluginReportDrain>,
        mut drain: impl FnMut(PluginHandle, &mut Vec<Event>) -> Result<ReportDrain, HostError>,
    ) -> ReportDrainReport {
        let mut report = ReportDrainReport::default();
        let Some(mut surface) = self.surface.take() else {
            return report;
        };
        report.attached = true;
        report.generation = surface.generation;
        if generation != surface.generation {
            report.generation_gated = true;
        } else if active_generation != Some(surface.generation) {
            report.inactive_gated = true;
        } else {
            let mut out = Vec::new();
            let targeted_unverified = Self::targeted_window_unverified(&surface);
            for endpoint in endpoints {
                let Some(node) = surface.nodes.get_mut(&endpoint.processor) else {
                    report.unrouted += 1;
                    continue;
                };
                let bound = Self::trusted_readback_bound(
                    node,
                    actual,
                    endpoint.handle,
                    surface.generation,
                    surface.trace_context.project_revision,
                    surface.clock_epoch_diverged || targeted_unverified,
                );
                out.clear();
                match drain(endpoint.handle, &mut out) {
                    Ok(ReportDrain::Drained) => {
                        report.drained += 1;
                        report.events += out.len();
                        if bound.is_some() && out.is_empty() {
                            node.readback.empty_output(node.transport.clock_epoch());
                        }
                        Self::consume_output_report_batch(node, &out, bound, &mut report);
                    }
                    Ok(ReportDrain::Unavailable) => {
                        node.readback.retire();
                        report.unavailable += 1;
                        node.dispatch.mark_reporting_unavailable();
                    }
                    Ok(_) => {
                        node.readback.retire();
                        report.failed += 1;
                    }
                    Err(error) => {
                        node.readback.retire();
                        report.errors.push((endpoint.processor, error));
                        if matches!(
                            error,
                            HostError::InvalidHandle
                                | HostError::Failed
                                | HostError::CommandTimeout
                        ) {
                            report.unavailable += 1;
                            node.dispatch.mark_reporting_unavailable();
                        } else {
                            report.failed += 1;
                        }
                    }
                }
            }
        }
        self.surface = Some(surface);
        report
    }

    fn consume_output_report_batch(
        node: &mut NodeSurface,
        out: &[Event],
        bound: Option<u32>,
        report: &mut ReportDrainReport,
    ) {
        for event in out {
            let EventKind::ParamValue(param) = event.kind() else {
                continue;
            };
            report.param_reports += 1;
            // Output events carry a raw ID, not the capability
            // generation. Never resolve one through a revoked
            // or previously removed session row, or attribute
            // an ambiguous reused ID to a different target.
            let target = {
                let mut matches = node
                    .session
                    .bindings()
                    .filter(|b| b.plugin_param == param.param_id);
                let first = matches.next();
                first
                    .filter(|binding| {
                        matches.next().is_none()
                            && node.report_targets.contains(&binding.synvelis_target)
                    })
                    .map(|binding| binding.synvelis_target)
            };
            let target = target.filter(|target| {
                node.dispatch
                    .boundary_dispatch_mut()
                    .resolve_write(*target)
                    .is_ok_and(|binding| binding.param == param.param_id)
            });
            if let Some(target) = target {
                if node.dispatch.record_reported(target, param.value) {
                    report.reported += 1;
                    // A current ordinary ABI offset must fit the fresh
                    // connection's actual negotiated maximum. That
                    // does not prove which block produced this report.
                    if bound.is_some_and(|max| event.frame_offset() < max)
                        && let Some(observation) = node
                            .dispatch
                            .boundary_dispatch_mut()
                            .latest_reported_observation(target)
                            .filter(|obs| obs.value == Some(param.value))
                    {
                        node.readback.accepted(target, observation);
                    } else {
                        node.readback.clear_target(target);
                    }
                } else {
                    report.no_pending += 1;
                    node.readback.clear_target(target);
                }
            } else {
                report.unbound_param += 1;
            }
        }
    }

    /// Drains plugin→host parameter notices for `endpoints` — the
    /// `PluginHost::drain_param_notices` consumer half — and reflects
    /// publication invalidation into the attached surface before any
    /// later enumeration runs (CTL-02 notice auto-sync).
    ///
    /// `endpoints`, `generation` and `active_generation` gate exactly
    /// like [`Self::drain_output_reports`]: a foreign or RT-inactive
    /// generation refuses the whole pass before any endpoint drains,
    /// so notices stay queued plugin-side. `drain` is the caller's
    /// host borrow — e.g.
    /// `|handle, out| host.borrow_mut().drain_param_notices(handle, out)`
    /// — injected as a seam so this surface stays host-type thin.
    /// `project` feeds the same authority-change handling
    /// [`Self::sync`] runs: queued writes for a changed processor are
    /// discarded and surface bindings refreshed.
    ///
    /// Draining itself never scans — upstream records conservative
    /// structural invalidation into the instance tracker, and only a
    /// `RescanRequested` notice can do so. This method re-queries a
    /// node's publication only when its drained batch held one, so a
    /// `RescanRequested` reaches the consumer as `Invalidated` —
    /// capability revoked, queued writes discarded, bindings
    /// refreshed — while value reports, gesture edges, preset events
    /// and flush/clear requests never trigger a snapshot query.
    /// Re-enumeration stays an explicit quiesced control-plane op
    /// ([`Self::reenumerate_parameters`]); this drain only fails
    /// closed until it runs.
    ///
    /// Non-RT only — draining allocates and is driven from the control
    /// cadence, never the audio callback.
    pub fn drain_param_notices(
        &mut self,
        endpoints: &[PluginStateEndpoint],
        generation: u64,
        active_generation: Option<u64>,
        project: &Project,
        drain: impl FnMut(PluginHandle, &mut Vec<ParamNotice>) -> Result<ReportDrain, HostError>,
    ) -> ParamNoticeDrainReport {
        self.drain_param_notices_inner(
            endpoints,
            generation,
            active_generation,
            project,
            None,
            drain,
        )
    }

    pub(crate) fn drain_actual_param_notices(
        &mut self,
        endpoints: &[PluginStateEndpoint],
        generation: u64,
        active_generation: Option<u64>,
        project: &Project,
        actual: &PluginReportDrain,
    ) -> ParamNoticeDrainReport {
        self.drain_param_notices_inner(
            endpoints,
            generation,
            active_generation,
            project,
            Some(actual),
            |handle, out| actual.pull_param_notices(handle, out),
        )
    }

    fn drain_param_notices_inner(
        &mut self,
        endpoints: &[PluginStateEndpoint],
        generation: u64,
        active_generation: Option<u64>,
        project: &Project,
        actual: Option<&PluginReportDrain>,
        mut drain: impl FnMut(PluginHandle, &mut Vec<ParamNotice>) -> Result<ReportDrain, HostError>,
    ) -> ParamNoticeDrainReport {
        let mut report = ParamNoticeDrainReport::default();
        let Some(mut surface) = self.surface.take() else {
            return report;
        };
        report.attached = true;
        report.generation = surface.generation;
        for node in surface.nodes.values_mut() {
            node.controller.notices_current = false;
        }
        if generation != surface.generation {
            report.generation_gated = true;
        } else if active_generation != Some(surface.generation) {
            report.inactive_gated = true;
        } else {
            let mut notices = Vec::new();
            let targeted_unverified = Self::targeted_window_unverified(&surface);
            for endpoint in endpoints {
                let Some(node) = surface.nodes.get_mut(&endpoint.processor) else {
                    report.unrouted += 1;
                    continue;
                };
                let trusted = |node: &mut NodeSurface| {
                    Self::trusted_readback_bound(
                        node,
                        actual,
                        endpoint.handle,
                        surface.generation,
                        surface.trace_context.project_revision,
                        surface.clock_epoch_diverged || targeted_unverified,
                    )
                    .is_some()
                };
                let trusted_before = trusted(node);
                notices.clear();
                match drain(endpoint.handle, &mut notices) {
                    Ok(ReportDrain::Drained) => {
                        report.drained += 1;
                        report.notices += notices.len();
                        if !notices
                            .iter()
                            .any(|notice| matches!(notice, ParamNotice::RescanRequested { .. }))
                        {
                            // Only the actual post-report notice pass with the
                            // same live registry publication can confirm a marker.
                            node.controller.notices_current = actual.is_some_and(|drain| {
                                node.parameter_snapshot.as_ref().is_some_and(|snapshot| {
                                    snapshot.is_report_source(drain, endpoint.handle)
                                })
                            });
                            if trusted_before && trusted(node) {
                                node.readback.notices_current();
                            }
                            continue;
                        }
                        node.readback.retire();
                        report.rescans += 1;
                        if Self::query_node_parameter_status(node) {
                            report.authority_changed.push(endpoint.processor);
                            self.queue.revoke_processor(
                                surface.generation,
                                project,
                                endpoint.processor,
                            );
                        }
                    }
                    Ok(ReportDrain::Unavailable) => {
                        node.readback.retire();
                        report.unavailable += 1;
                    }
                    Ok(_) => {
                        node.readback.retire();
                        report.failed += 1;
                    }
                    Err(error) => {
                        node.readback.retire();
                        report.errors.push((endpoint.processor, error));
                        if matches!(
                            error,
                            HostError::InvalidHandle
                                | HostError::Failed
                                | HostError::CommandTimeout
                        ) {
                            report.unavailable += 1;
                        } else {
                            report.failed += 1;
                        }
                    }
                }
            }
            for node in surface.nodes.values_mut() {
                if !node.controller.notices_current {
                    node.controller.retire();
                }
            }
            if !report.authority_changed.is_empty() {
                let catalogs = surface.catalogs.clone();
                Self::refresh_surface(&mut surface, project, &catalogs);
            }
        }
        self.surface = Some(surface);
        report
    }

    fn trusted_readback_bound(
        node: &mut NodeSurface,
        actual: Option<&PluginReportDrain>,
        handle: PluginHandle,
        generation: u64,
        revision: ProjectRevision,
        clock_diverged: bool,
    ) -> Option<u32> {
        // No extra host registry RPC on ordinary control cadence when
        // this node has no explicit current readback requester.
        if !node.readback.monitoring() {
            return None;
        }
        let Some(actual) = actual else {
            // Legacy externally supplied drains keep their ledger evidence,
            // but cannot authorize current actual-source readback.
            node.readback.retire();
            return None;
        };
        let Some(endpoint) = node.parameter_snapshot.as_ref() else {
            node.readback.retire();
            return None;
        };
        let bound = endpoint.fresh_report_bound(generation);
        let matches =
            bound.is_some() && endpoint.is_report_source(actual, handle) && !clock_diverged;
        let status = if matches { endpoint.query().ok() } else { None };
        if node.readback.current(
            revision,
            node.transport.clock_epoch(),
            status.as_ref(),
            matches,
        ) {
            bound
        } else {
            None
        }
    }

    fn readback_node(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        target: ParameterTargetId,
        active_generation: Option<u64>,
    ) -> Result<(&mut NodeSurface, u64), PluginReadbackBlock> {
        let surface = self
            .surface
            .as_mut()
            .ok_or(PluginReadbackBlock::StaleSurface)?;
        if !Self::surface_is_current(surface, project)
            || surface.plan.is_stale(project)
            || surface.trace_context.project_id != project.project_id
            || surface.trace_context.project_revision != revision
            || surface.clock_epoch_diverged
        {
            return Err(PluginReadbackBlock::StaleSurface);
        }
        if active_generation != Some(surface.generation) {
            return Err(PluginReadbackBlock::InactiveGeneration);
        }
        let generation = surface.generation;
        let target_row = project
            .control
            .targets
            .get(&target)
            .ok_or(PluginReadbackBlock::ChangedBinding)?;
        let (ControlOwner::Processor(processor), Some(capability)) =
            (target_row.owner, target_row.capability)
        else {
            return Err(PluginReadbackBlock::ChangedBinding);
        };
        let node = surface
            .nodes
            .get_mut(&processor)
            .ok_or(PluginReadbackBlock::ChangedBinding)?;
        if node.readback.retired() {
            return Err(PluginReadbackBlock::RetiredSource);
        }
        if !node.report_targets.contains(&target)
            || node
                .session
                .binding(target)
                .is_none_or(|binding| binding.plugin_param.0 != capability.param_id)
            || !node
                .dispatch
                .boundary_dispatch_mut()
                .resolve_write(target)
                .is_ok_and(|binding| binding.param.0 == capability.param_id)
        {
            node.readback.clear_target(target);
            return Err(PluginReadbackBlock::ChangedBinding);
        }
        Ok((node, generation))
    }

    /// Explicitly request observation of this node's initial live report
    /// publication. No write, scan, transport or output permission is
    /// implied. The actual empty and notice boundaries will follow.
    ///
    /// # Errors
    /// Stale or inactive surface, changed current binding, unsupported
    /// publication or permanently retired initial owner.
    pub fn request_plugin_readback(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        target: ParameterTargetId,
        active_generation: Option<u64>,
    ) -> Result<(), PluginReadbackBlock> {
        let (node, generation) =
            self.readback_node(project, revision, target, active_generation)?;
        let Some(endpoint) = node.parameter_snapshot.as_ref() else {
            return Err(PluginReadbackBlock::UnsupportedInitialPublication);
        };
        let status = endpoint.query().ok();
        let fresh = endpoint.fresh_report_bound(generation).is_some();
        node.readback.request(
            revision,
            node.transport.clock_epoch(),
            status.as_ref(),
            fresh,
        )
    }

    /// Latest finite actual-host readback after the explicit request,
    /// empty boundary, real accepted report and subsequent actual notice
    /// pass. Active generation must be observed by the caller. This is
    /// neither a transport-timestamp receipt nor a manual reference.
    ///
    /// # Errors
    /// Unproven owner/publication, stale graph/Project revision, inactive
    /// generation, changed binding, or no exact current reported value.
    pub fn current_plugin_readback(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        target: ParameterTargetId,
        active_generation: Option<u64>,
    ) -> Result<CurrentPluginReadback, PluginReadbackBlock> {
        let (node, generation) =
            self.readback_node(project, revision, target, active_generation)?;
        if node.readback.monitoring() {
            let Some(endpoint) = node.parameter_snapshot.as_ref() else {
                return Err(PluginReadbackBlock::UnsupportedInitialPublication);
            };
            let status = endpoint.query().ok();
            let fresh = endpoint.fresh_report_bound(generation).is_some();
            let _ = node.readback.current(
                revision,
                node.transport.clock_epoch(),
                status.as_ref(),
                fresh,
            );
        }
        let latest = node
            .dispatch
            .boundary_dispatch_mut()
            .latest_reported_observation(target);
        node.readback.observation(target, latest, generation)
    }

    /// Advances one node's dispatch ledger through one physical call
    /// window — the generation-scoped
    /// [`ParamDispatch::observe_cycle`]: drains the node's scheduler
    /// report channel, applies receipts/faults, projects `Scheduled`
    /// entries onto `[call_start, call_start + call_frames)` of
    /// `span`, and returns observations plus scheduler receipts.
    ///
    /// `generation` must name the attached surface and `processor` a
    /// plugin-backed chain node on it — either mismatch returns
    /// `None`, fail-closed: a foreign generation's window can never
    /// mint `Dispatched` entries here. The caller supplies the
    /// span/call window because the physical call partition lives
    /// inside the RT runtime; this method is the non-RT side
    /// observing what the node reported. Non-RT only.
    #[must_use]
    pub fn observe_cycle(
        &mut self,
        processor: ProcessorId,
        generation: u64,
        span: &TransportSpan,
        call_start: EngineFrame,
        call_frames: u32,
    ) -> Option<DispatchCycle> {
        let surface = self.surface.as_mut()?;
        if surface.generation != generation
            || surface.clock_epoch_diverged
            || Self::targeted_window_unverified(surface)
        {
            return None;
        }
        let node = surface.nodes.get_mut(&processor)?;
        if node.targeted_offset.is_some() {
            return None;
        }
        Some(
            node.dispatch
                .observe_cycle(span, call_start, call_frames, &surface.trace_context),
        )
    }

    /// Reads the consumer-owned scheduled plan install ledger for one
    /// surface node — attribution evidence for scheduled install
    /// outcomes, not event delivery evidence. Returns `None` when no
    /// surface is attached or `processor` is not a plugin-backed node
    /// on it, fail-closed like [`Self::observe_cycle`]. Non-RT only.
    #[must_use]
    pub fn scheduled_install_records(
        &self,
        processor: ProcessorId,
    ) -> Option<Vec<crate::dispatch::PlanInstallRecord>> {
        let surface = self.surface.as_ref()?;
        let node = surface.nodes.get(&processor)?;
        Some(node.dispatch.scheduled_install_records())
    }

    /// Advances every surface node's dispatch ledger through one
    /// physical call window — the per-block observation the RT run
    /// loop needs — deriving each node's [`TransportSpan`] from its
    /// own [`TransportMirror`] instead of demanding caller-fabricated
    /// transport evidence.
    ///
    /// `call_start`/`call_frames` are the caller-supplied physical
    /// window: the node's own cursor frame series, supplied once per
    /// node callback in order. Transport commands staged through
    /// [`Self::boundary_stage_window`] or [`ParamDispatch::dispatch`]'s
    /// internal `Play` resolve their callback-head-relative `due_frames`
    /// against the first `call_start` observed after staging — the
    /// same next-callback head the node pops them at — and fold into
    /// the mirror at their absolute apply frame. Each window splits at
    /// apply frames strictly inside it, the same partition the node
    /// scheduler emits, so a mid-window `Seek`/`Stop`/`SetLoop` projects
    /// the post-command context from its exact apply frame onward.
    ///
    /// `generation` must name the attached surface — a mismatch
    /// returns `None`, fail-closed like [`Self::observe_cycle`]. The
    /// returned map carries one merged [`DispatchCycle`] per surface
    /// node (later window segments win per target).
    ///
    /// Commanded-state projection, non-RT only: a push racing a
    /// callback head resolves against the next observed window, and
    /// scheduler-side rejections never reach the mirror — receipts
    /// correct the transport/plan generation axes; status and position
    /// remain commanded approximations under those races, the same
    /// honesty contract the driver's mirror documents.
    #[must_use]
    pub fn observe_block(
        &mut self,
        generation: u64,
        call_start: EngineFrame,
        call_frames: u32,
    ) -> Option<BTreeMap<ProcessorId, DispatchCycle>> {
        // Backwards-compatible frame-only adapter: plugin scheduler epochs
        // are owned by the surface mirrors, so the caller's epoch is not
        // evidence and is deliberately ignored.
        self.observe_block_frames(generation, call_start.frame(), call_frames)
    }

    /// [`Self::observe_block`] with the physical window expressed as the
    /// node-cursor frame series the engine actually owns. This is the
    /// production observation contract: `call_start_frame` carries no
    /// clock-epoch claim. Each node's epoch comes from its restart-aware
    /// [`TransportMirror`], command-predicted at successful restart push
    /// and corrected by drained scheduler receipts.
    #[must_use]
    pub fn observe_block_frames(
        &mut self,
        generation: u64,
        call_start_frame: u64,
        call_frames: u32,
    ) -> Option<BTreeMap<ProcessorId, DispatchCycle>> {
        self.last_observed_loop_discontinuity = false;
        let surface = self.surface.as_ref()?;
        if surface.generation != generation
            || surface.clock_epoch_diverged
            || surface.targeted_window_invalid
        {
            return None;
        }
        self.retire_preset_control(generation);
        let surface = self.surface.as_mut()?;
        if !Self::verify_targeted_first_window(surface, call_start_frame, call_frames) {
            return None;
        }
        let mut out = BTreeMap::new();
        let mut discontinuity = false;
        for (processor, node) in &mut surface.nodes {
            node.controller.observed = None;
            node.controller.notices_current = false;
            let start_frame = call_start_frame + node.targeted_offset.unwrap_or(0);
            let end_frame = start_frame.saturating_add(u64::from(call_frames));
            let (cycle, node_discontinuity) =
                Self::observe_node_block(node, start_frame, end_frame, &surface.trace_context);
            node.observed_end = start_frame
                .checked_add(u64::from(call_frames))
                .filter(|_| call_frames > 0);
            discontinuity |= node_discontinuity;
            out.insert(*processor, cycle);
        }
        self.last_observed_loop_discontinuity = discontinuity;
        Some(out)
    }

    /// [`Self::observe_block`]'s per-node half: resolves staged
    /// commands against `call_start`, folds every apply at or before
    /// each segment head into the mirror, and projects the window
    /// split at in-window apply frames. Returns the merged cycle
    /// plus whether the window contained a probe-relevant transport
    /// discontinuity — a `LoopWrap` point the [`WrapSim`] walk
    /// reported, or a `SetLoop`/`ClearLoop` command the fold
    /// actually noted into the mirror.
    fn observe_node_block(
        node: &mut NodeSurface,
        start_frame: u64,
        end_frame: u64,
        trace_context: &TraceContext,
    ) -> (DispatchCycle, bool) {
        for (command, due) in std::mem::take(&mut node.staged_transport) {
            node.scheduled_transport
                .push((start_frame.saturating_add(due), command));
        }
        node.scheduled_transport.sort_by_key(|(due, _)| *due);

        // Advance the scheduler-faithful wrap sim through this window
        // — the same pending applies the segment loop folds below.
        // Entries due at/past `end_frame` belong to later callbacks.
        let pending: Vec<(u64, TransportCommand)> = node
            .scheduled_transport
            .iter()
            .filter(|(due, _)| *due < end_frame)
            .copied()
            .collect();
        let wrap_points = node.wrap_sim.walk_window(
            start_frame,
            u32::try_from(end_frame - start_frame).unwrap_or(u32::MAX),
            &pending,
        );
        let loop_wrap = wrap_points
            .iter()
            .any(|point| point.kind == BoundaryKind::LoopWrap);

        let mut bounds = vec![start_frame, end_frame];
        bounds.extend(
            node.scheduled_transport
                .iter()
                .map(|(due, _)| *due)
                .filter(|due| *due > start_frame && *due < end_frame),
        );
        bounds.sort_unstable();
        bounds.dedup();

        let epoch = node.transport.clock_epoch();
        let mut merged = DispatchCycle {
            observations: Vec::new(),
            receipts: Vec::new(),
            scheduled_control: Vec::new(),
        };
        let mut loop_apply = false;
        let mut first_span = None;
        for window in bounds.windows(2) {
            let (seg_start, seg_end) = (window[0], window[1]);
            // Commands due at or before this segment head have applied
            // upstream — fold them in due order before projecting.
            let fold = node
                .scheduled_transport
                .partition_point(|(due, _)| *due <= seg_start);
            for (due, command) in node.scheduled_transport.drain(..fold) {
                loop_apply |= Self::note_transport_command(
                    &mut node.transport,
                    due,
                    command,
                    node.dispatch.frame_base(),
                );
            }
            let seg_start_frame = EngineFrame::new(epoch, seg_start);
            let mut ctx = node.transport.span_context(
                seg_start,
                node.dispatch.frame_base(),
                epoch,
                node.dispatch
                    .last_plan_generation()
                    .unwrap_or_else(|| PlanGeneration::new(0)),
            );
            if let Some(plan) = node.dispatch.last_plan() {
                ctx.tempo_revision = plan.tempo_revision;
            }
            let span = TransportSpan {
                start: seg_start_frame,
                end: EngineFrame::new(epoch, seg_end),
                ctx,
                deliverable: true,
            };
            let call_frames = u32::try_from(seg_end - seg_start).unwrap_or(u32::MAX);
            let cycle =
                node.dispatch
                    .observe_cycle(&span, seg_start_frame, call_frames, trace_context);
            for (target, observation) in cycle.observations {
                match merged
                    .observations
                    .iter_mut()
                    .find(|(existing, _)| *existing == target)
                {
                    Some(slot) => slot.1 = observation,
                    None => merged.observations.push((target, observation)),
                }
            }
            merged.receipts.extend(cycle.receipts);
            merged.scheduled_control.extend(cycle.scheduled_control);
            if first_span.is_none() {
                first_span = Some(span);
            }
        }
        Self::note_observed_receipts(node, &merged, first_span);
        // Applies due at or past the window end belong to later
        // callbacks — they stay scheduled for the next observation.
        node.scheduled_transport
            .retain(|(due, _)| *due >= end_frame);
        (merged, loop_wrap || loop_apply)
    }

    /// Folds same-or-newer epoch receipts into the node mirror and
    /// stores post-block span evidence. Clock epochs are monotonic for
    /// one plugin scheduler instance: receipts produced before a
    /// restart can remain in the bounded report channel until a later
    /// observation (notably while a diverged surface was fail-closed),
    /// but folding their old epoch tags into the mirror would regress
    /// the post-restart epoch. They remain in the returned cycle as
    /// evidence; they just cannot correct current mirror state.
    fn note_observed_receipts(
        node: &mut NodeSurface,
        cycle: &DispatchCycle,
        first_span: Option<TransportSpan>,
    ) {
        let mirror_epoch = node.transport.clock_epoch();
        let current_receipts: Vec<_> = cycle
            .receipts
            .iter()
            .copied()
            .filter(|receipt| receipt.clock_epoch.get() >= mirror_epoch.get())
            .collect();
        if let Some(receipt) = current_receipts.last() {
            node.receipt_axes = Some(ReceiptAxes {
                epoch: receipt.clock_epoch,
                transport: receipt.transport_generation,
                plan: receipt.plan_generation,
            });
        }
        node.transport.note_receipts(&current_receipts);
        // Projection inside `observe_cycle` uses the staged plan
        // generation because same-head installs apply before events in
        // the block; the receipt gate suppresses `Dispatched` when that
        // install never became live. Stored span evidence is post-block
        // truth, so correct its epoch/transport/plan axes with the
        // receipts just drained (the driver path uses the same split).
        if let Some(mut span) = first_span {
            let epoch = node.transport.clock_epoch();
            span.start = EngineFrame::new(epoch, span.start.frame());
            span.end = EngineFrame::new(epoch, span.end.frame());
            span.ctx.clock_epoch = epoch;
            span.ctx.transport_generation = node.transport.effective_generation();
            if let Some(live_plan) = node.dispatch.scheduler_plan_generation() {
                span.ctx.plan_generation = live_plan;
            }
            node.last_span = Some(span);
        }
    }

    /// Folds one staged [`TransportCommand`] into the mirror at its
    /// absolute apply `frame` — the routing-control counterpart of the
    /// driver's per-command `note_*` calls. `Seek`/`SetLoop` positions
    /// convert through the node's verified frame base under the
    /// scheduler's own validity rules (`media_time_ticks`, non-negative
    /// seek, non-empty loop); a command upstream would reject is never
    /// noted, so the mirror cannot project an apply that cannot happen.
    ///
    /// Returns `true` only when the command was a loop-region change
    /// (`SetLoop`/`ClearLoop`) that actually applied to the mirror —
    /// the probe-discontinuity detection input
    /// [`Self::observe_node_block`] aggregates. `Seek` applies are
    /// deliberately not reported: session transport seeks declare
    /// through [`RoutingEngine::seek`], and node-level seek commands
    /// are boundary-transport infrastructure outside this slice's
    /// contract.
    fn note_transport_command(
        transport: &mut TransportMirror,
        frame: u64,
        command: TransportCommand,
        frame_base: TimeBase,
    ) -> bool {
        match command {
            TransportCommand::Play => transport.note_play(frame),
            TransportCommand::Pause => transport.note_pause(frame),
            TransportCommand::Stop => transport.note_stop(frame),
            TransportCommand::Seek(position) => {
                if let Some(ticks) = media_time_ticks(position, frame_base)
                    && ticks >= 0
                {
                    transport.note_seek(frame, ticks);
                }
            }
            TransportCommand::SetLoop(range) => {
                if let (Some(start), Some(end)) = (
                    media_time_ticks(range.start(), frame_base),
                    media_time_ticks(range.end(), frame_base),
                ) && start >= 0
                    && end > start
                {
                    transport.note_set_loop(frame, (start, end));
                    return true;
                }
            }
            TransportCommand::ClearLoop => {
                transport.note_clear_loop(frame);
                return true;
            }
            _ => {}
        }
        false
    }

    /// The [`TransportSpan`] [`Self::observe_block`] last projected
    /// onto `processor`'s node — diagnostic evidence mirroring the
    /// driver's `attached_span`. `None` before the first observed
    /// block or for processors without a control node.
    #[must_use]
    pub fn last_observed_span(&self, processor: ProcessorId) -> Option<&TransportSpan> {
        self.surface
            .as_ref()?
            .nodes
            .get(&processor)?
            .last_span
            .as_ref()
    }

    /// Whether the most recent [`Self::observe_block`] call observed
    /// a probe-relevant transport discontinuity — a loop wrap the
    /// node's scheduler-faithful [`WrapSim`] window walk reported,
    /// or a `SetLoop`/`ClearLoop` command that folded into a node's
    /// transport mirror — on any surface node (SF-PROBE-07 loop
    /// leg). Read it immediately after `observe_block` returns
    /// `Some`; the flag is recomputed per call and cleared by a
    /// generation-mismatched call, so a stale `true` can never
    /// survive into the next window.
    ///
    /// Detection only: `observe_block` never declares — the
    /// composition root reads this and calls
    /// [`RoutingEngine::declare_probe_discontinuity`] itself, once
    /// per observed block, so the probe clock-epoch cut lands
    /// before the next block's records (SF-04 slice8 contract).
    #[must_use]
    pub fn observed_loop_discontinuity(&self) -> bool {
        self.last_observed_loop_discontinuity
    }

    /// The processor's [`ProcessBoundarySession`] on the attached
    /// surface — `None` before attach, for processors attached
    /// without a boundary declaration, or when no control was
    /// vended. Read-only evidence accessor; request evaluation goes
    /// through the scoped `boundary_*` methods which hold the
    /// surface's dispatch half.
    #[must_use]
    pub fn boundary_session(&self, processor: ProcessorId) -> Option<&ProcessBoundarySession> {
        self.surface
            .as_ref()?
            .nodes
            .get(&processor)?
            .boundary
            .as_ref()
    }

    /// The session's pinned [`PrecisionProvenance`] — the
    /// instance/node/capability/graph-generation evidence this
    /// surface opened with.
    #[must_use]
    pub fn boundary_provenance(&self, processor: ProcessorId) -> Option<PrecisionProvenance> {
        self.boundary_session(processor)
            .map(ProcessBoundarySession::provenance)
    }

    /// Pure evaluation of one upcoming window through the
    /// processor's [`ProcessBoundarySession`] — provenance check
    /// plus the non-RT oracle with the session's fixed attach
    /// inputs. Nothing is staged.
    ///
    /// # Errors
    /// [`BoundaryStageError::NoSurface`] / [`StaleSurface`] /
    /// [`NoSession`] on surface/session gating; [`Session`] on
    /// stale provenance or oracle refusal.
    pub fn boundary_plan_window(
        &self,
        processor: ProcessorId,
        project: &Project,
        window_frames: u32,
        boundaries: Vec<BoundaryPoint>,
    ) -> Result<ProcessBoundaryPlan, BoundaryStageError> {
        let surface = self.surface.as_ref().ok_or(BoundaryStageError::NoSurface)?;
        if !Self::surface_is_current(surface, project) {
            return Err(BoundaryStageError::StaleSurface);
        }
        if surface.clock_epoch_diverged {
            return Err(BoundaryStageError::ClockEpochDiverged);
        }
        let node = surface
            .nodes
            .get(&processor)
            .ok_or(BoundaryStageError::NoSession(processor))?;
        let session = node
            .boundary
            .as_ref()
            .ok_or(BoundaryStageError::NoSession(processor))?;
        let pin = session.provenance();
        let current = PrecisionProvenance::new(
            pin.instance(),
            pin.node(),
            port_capability_generation(project),
            surface.generation,
        );
        session
            .plan_window(&current, window_frames, boundaries)
            .map_err(BoundaryStageError::Session)
    }

    /// [`Self::boundary_plan_window`] plus staging `commands` on the
    /// node's control — the per-request wiring of transport
    /// discontinuities through the generation surface. The session
    /// adds command-derived boundary points, evaluates the plan
    /// first, and only then pushes; an oracle refusal stages
    /// nothing, and a node-side `QueueFull` preserves earlier
    /// commands as staged (bounded-queue reality, typed under
    /// [`BoundaryStageError::Session`]).
    ///
    /// Gated on the RT-observed `active_generation` matching the
    /// surface — the same activation evidence `tick`/`fast_control`
    /// require; a merely-published generation never stages.
    ///
    /// # Errors
    /// As [`Self::boundary_plan_window`], plus
    /// [`BoundaryStageError::InactiveGeneration`] when the surface's
    /// generation is not the RT-active one.
    pub fn boundary_stage_window(
        &mut self,
        processor: ProcessorId,
        project: &Project,
        window_frames: u32,
        boundaries: Vec<BoundaryPoint>,
        commands: &[(TransportCommand, u64)],
        active_generation: Option<u64>,
    ) -> Result<ProcessBoundaryPlan, BoundaryStageError> {
        let surface = self.surface.as_mut().ok_or(BoundaryStageError::NoSurface)?;
        if !Self::surface_is_current(surface, project) {
            return Err(BoundaryStageError::StaleSurface);
        }
        if surface.clock_epoch_diverged {
            return Err(BoundaryStageError::ClockEpochDiverged);
        }
        if active_generation != Some(surface.generation) {
            return Err(BoundaryStageError::InactiveGeneration {
                surface: surface.generation,
                active: active_generation,
            });
        }
        let generation = surface.generation;
        let capability = port_capability_generation(project);
        let node = surface
            .nodes
            .get_mut(&processor)
            .ok_or(BoundaryStageError::NoSession(processor))?;
        let Some(session) = node.boundary.as_ref() else {
            return Err(BoundaryStageError::NoSession(processor));
        };
        let pin = session.provenance();
        let current = PrecisionProvenance::new(pin.instance(), pin.node(), capability, generation);
        let plan = session
            .stage_window(
                node.dispatch.control(),
                &current,
                window_frames,
                boundaries,
                commands,
            )
            .map_err(BoundaryStageError::Session)?;
        // PC-C4-07: the mirror observes exactly what `stage_window`
        // confirmed pushed — a fully successful call staged every
        // command in order. A `QueueFull` mid-batch can leave earlier
        // commands queued without this evidence; like the driver's
        // mirror, unobserved pushes stay a documented commanded-state
        // approximation until receipts correct the generation axes.
        node.staged_transport.extend_from_slice(commands);
        Ok(plan)
    }

    /// Generation/provenance-gated atomic staging for one ordered
    /// scheduled control batch of transport commands and replacement-plan
    /// installs. The surface is the authoritative gate:
    /// it checks the current surface, clock-epoch uniformity, and the
    /// RT-observed active generation exactly once, materializes each
    /// caller's window-relative coordinate into an absolute
    /// epoch-scoped [`EngineFrame`], mints correlation tokens, and only
    /// then asks the boundary session to oracle and enqueue one
    /// upstream [`ruviform_audio_plugin_bridge::ScheduledControlGroup`].
    ///
    /// Caller batch order is preserved. No per-command legacy
    /// `control.request` fallback exists, so enqueue/group validation
    /// failure cannot produce partial staging. Mirror staging evidence
    /// advances only after the atomic enqueue succeeds.
    ///
    /// # Errors
    /// As [`Self::boundary_stage_window`], plus
    /// [`BoundaryStageError::EmptyBatch`],
    /// [`BoundaryStageError::ScheduleOutOfWindow`],
    /// [`BoundaryStageError::ScheduleWindowUnavailable`], and
    /// [`BoundaryStageError::CorrelationExhausted`]. Automation groups
    /// also refuse a stale compiled evaluator before staging any item;
    /// synchronize the surface using [`Self::sync`] before resubmitting.
    ///
    /// # Panics
    /// Panics only if the boundary-session presence check is invalidated
    /// internally before the session is reborrowed; this cannot be caused
    /// by caller input because the surface node is exclusively borrowed.
    pub fn boundary_stage_window_scheduled(
        &mut self,
        project: &Project,
        batch: &ScheduledControlBatch,
        boundaries: Vec<BoundaryPoint>,
        active_generation: Option<u64>,
    ) -> Result<ScheduledControlStageReport, BoundaryStageError> {
        self.stage_window_scheduled_inner(project, batch, boundaries, active_generation, None)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "caller-order minting, rollback, and atomic enqueue form one cohesive transaction"
    )]
    fn stage_window_scheduled_inner(
        &mut self,
        project: &Project,
        batch: &ScheduledControlBatch,
        boundaries: Vec<BoundaryPoint>,
        active_generation: Option<u64>,
        manual: Option<&CurrentManualOverrides>,
    ) -> Result<ScheduledControlStageReport, BoundaryStageError> {
        let surface = self.surface.as_mut().ok_or(BoundaryStageError::NoSurface)?;
        if !Self::surface_is_current(surface, project) {
            return Err(BoundaryStageError::StaleSurface);
        }
        if surface.clock_epoch_diverged {
            return Err(BoundaryStageError::ClockEpochDiverged);
        }
        if active_generation != Some(surface.generation) {
            return Err(BoundaryStageError::InactiveGeneration {
                surface: surface.generation,
                active: active_generation,
            });
        }
        if batch.items.is_empty() {
            return Err(BoundaryStageError::EmptyBatch);
        }
        for (item, command) in batch.items.iter().enumerate() {
            let offset_frames = command.offset_frames();
            if offset_frames >= batch.window_frames {
                return Err(BoundaryStageError::ScheduleOutOfWindow {
                    item,
                    offset_frames,
                    window_frames: batch.window_frames,
                });
            }
        }
        let generation = surface.generation;
        let capability = port_capability_generation(project);
        let node = surface
            .nodes
            .get_mut(&batch.processor)
            .ok_or(BoundaryStageError::NoSession(batch.processor))?;
        if node.boundary.is_none() {
            return Err(BoundaryStageError::NoSession(batch.processor));
        }
        // The generation pin is not a control-model revision pin. A recipe,
        // depth or automation edit can invalidate the compiled evaluator
        // without replacing the processor. Refuse the *whole* group before
        // minting correlations or plans; caller can sync and retry.
        if batch
            .items
            .iter()
            .any(|item| matches!(item, ScheduledControlBatchItem::Automation(_)))
            && surface.plan.is_stale(project)
        {
            return Err(BoundaryStageError::Binding(BindingError::PlanStale));
        }
        let pin = node
            .boundary
            .as_ref()
            .expect("boundary presence checked before scheduled staging")
            .provenance();
        let current = PrecisionProvenance::new(pin.instance(), pin.node(), capability, generation);
        let epoch = node.transport.clock_epoch();
        let mut boundary_commands = Vec::with_capacity(batch.items.len());
        let mut command_evidence = Vec::new();
        let mut install_evidence = Vec::new();
        let minting_result = (|| -> Result<(), BoundaryStageError> {
            for (order, item) in batch.items.iter().enumerate() {
                let offset = u64::from(item.offset_frames());
                let frame = batch
                    .window_start_frame
                    .checked_add(offset)
                    .ok_or(BoundaryStageError::ScheduleWindowUnavailable)?;
                let absolute_apply = EngineFrame::new(epoch, frame);
                let raw = node.next_schedule_correlation;
                let correlation = ScheduleCorrelationToken::try_new(raw)
                    .ok_or(BoundaryStageError::CorrelationExhausted)?;
                node.next_schedule_correlation = raw
                    .checked_add(1)
                    .ok_or(BoundaryStageError::CorrelationExhausted)?;
                match item {
                    ScheduledControlBatchItem::Transport(scheduled) => {
                        boundary_commands.push(ScheduledBoundaryItem::Transport(
                            ScheduledBoundaryCommand {
                                command: scheduled.command,
                                window_offset: offset,
                                apply_at: absolute_apply,
                                correlation,
                            },
                        ));
                        command_evidence.push(ScheduledControlItemEvidence {
                            order,
                            offset_frames: scheduled.offset_frames,
                            absolute_apply,
                            command: scheduled.command,
                            correlation,
                        });
                    }
                    ScheduledControlBatchItem::Automation(scheduled) => {
                        let targets = Self::automation_targets(
                            node,
                            batch.processor,
                            project,
                            &surface.report,
                        );
                        if targets.is_empty() {
                            Err(BoundaryStageError::Dispatch(DispatchError::Empty))?;
                        }
                        let mut writes = Vec::with_capacity(targets.len());
                        for target in targets {
                            let manual_value =
                                manual.and_then(|overrides| overrides.values.get(&target).copied());
                            let event = node
                                .session
                                .eval_event(
                                    project,
                                    &surface.plan,
                                    &mut surface.scratch,
                                    target,
                                    scheduled.pos,
                                    manual_value,
                                    scheduled.position,
                                    ParamWriteMeans::TimedEvent,
                                )
                                .map_err(BoundaryStageError::Binding)?;
                            let binding = node
                                .session
                                .binding(target)
                                .cloned()
                                .ok_or(BindingError::TargetNotBound)
                                .map_err(BoundaryStageError::Binding)?;
                            let transport = manual_value
                                .and_then(|_| manual.map(|overrides| overrides.transport));
                            writes.push((binding, event, transport));
                        }
                        let validated = Self::validate_batch(node, &writes)
                            .map_err(BoundaryStageError::Binding)?;
                        let minted = node
                            .dispatch
                            .mint_param_plan_with_transport_generations(&validated)
                            .map_err(BoundaryStageError::Dispatch)?;
                        boundary_commands.push(ScheduledBoundaryItem::InstallPlan {
                            plan: Arc::clone(&minted.plan),
                            window_offset: offset,
                            apply_at: absolute_apply,
                            correlation,
                            capability_generation: minted.capability_generation,
                        });
                        install_evidence.push(ScheduledPlanInstallEvidence {
                            order,
                            kind: ScheduledPlanKind::AutomationParams,
                            offset_frames: scheduled.offset_frames,
                            absolute_apply,
                            plan_generation: minted.plan.generation,
                            capability_generation: minted.capability_generation,
                            correlation,
                        });
                        node.dispatch.prepare_scheduled_install(
                            correlation,
                            ScheduledPlanKind::AutomationParams,
                            minted,
                            absolute_apply,
                        );
                    }
                    ScheduledControlBatchItem::MusicalPlanInstall(scheduled) => {
                        let source =
                            compile_project_musical_transport(project).map_err(|error| {
                                BoundaryStageError::MusicalTransportUnavailable(error.to_string())
                            })?;
                        let minted = node
                            .dispatch
                            .mint_musical_refresh_plan_with_source(source)
                            .map_err(BoundaryStageError::Dispatch)?;
                        boundary_commands.push(ScheduledBoundaryItem::InstallPlan {
                            plan: Arc::clone(&minted.plan),
                            window_offset: offset,
                            apply_at: absolute_apply,
                            correlation,
                            capability_generation: minted.capability_generation,
                        });
                        install_evidence.push(ScheduledPlanInstallEvidence {
                            order,
                            kind: ScheduledPlanKind::MusicalRefresh,
                            offset_frames: scheduled.offset_frames,
                            absolute_apply,
                            plan_generation: minted.plan.generation,
                            capability_generation: minted.capability_generation,
                            correlation,
                        });
                        node.dispatch.prepare_scheduled_install(
                            correlation,
                            ScheduledPlanKind::MusicalRefresh,
                            minted,
                            absolute_apply,
                        );
                    }
                    ScheduledControlBatchItem::MidiPlanInstall(scheduled) => {
                        let minted = node
                            .dispatch
                            .mint_current_midi_plan()
                            .map_err(BoundaryStageError::Dispatch)?;
                        boundary_commands.push(ScheduledBoundaryItem::InstallPlan {
                            plan: Arc::clone(&minted.plan),
                            window_offset: offset,
                            apply_at: absolute_apply,
                            correlation,
                            capability_generation: minted.capability_generation,
                        });
                        install_evidence.push(ScheduledPlanInstallEvidence {
                            order,
                            kind: ScheduledPlanKind::MidiClip,
                            offset_frames: scheduled.offset_frames,
                            absolute_apply,
                            plan_generation: minted.plan.generation,
                            capability_generation: minted.capability_generation,
                            correlation,
                        });
                        node.dispatch.prepare_scheduled_install(
                            correlation,
                            ScheduledPlanKind::MidiClip,
                            minted,
                            absolute_apply,
                        );
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = minting_result {
            node.dispatch.rollback_prepared_installs(
                &install_evidence
                    .iter()
                    .map(|evidence| evidence.correlation)
                    .collect::<Vec<_>>(),
            );
            return Err(error);
        }
        let session = node
            .boundary
            .as_ref()
            .expect("boundary presence checked before scheduled staging");
        let plan = session
            .stage_window_scheduled_group(
                node.dispatch.control(),
                &current,
                batch.window_frames,
                boundaries,
                &boundary_commands,
            )
            .map_err(BoundaryStageError::Session)
            .inspect_err(|_| {
                node.dispatch.rollback_prepared_installs(
                    &install_evidence
                        .iter()
                        .map(|evidence| evidence.correlation)
                        .collect::<Vec<_>>(),
                );
            })?;
        node.dispatch.mark_scheduled_group_queued(
            install_evidence
                .iter()
                .map(|evidence| evidence.correlation)
                .collect(),
        );
        node.staged_transport
            .extend(batch.items.iter().filter_map(|item| match item {
                ScheduledControlBatchItem::Transport(command) => {
                    Some((command.command, u64::from(command.offset_frames)))
                }
                _ => None,
            }));
        Ok(ScheduledControlStageReport {
            plan,
            commands: command_evidence,
            installs: install_evidence,
        })
    }

    /// Captures current generation and receipt axes for a single
    /// uninterrupted node window. No command, plan, or write is staged.
    /// This does not establish device-to-node timestamp correspondence.
    ///
    /// # Errors
    /// Missing/stale surface, inactive generation, missing receipt,
    /// known pending work or unavailable continuous-window evidence.
    pub fn capture_current_control(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        processor: ProcessorId,
        active_generation: Option<u64>,
    ) -> Result<CurrentControlPin, CurrentControlError> {
        if !self.queue.is_empty() {
            return Err(CurrentControlError::Busy);
        }
        let surface = self
            .surface
            .as_mut()
            .ok_or(CurrentControlError::StaleSurface)?;
        if !Self::surface_is_current(surface, project)
            || surface.plan.is_stale(project)
            || surface.trace_context.project_id != project.project_id
            || surface.trace_context.project_revision != revision
        {
            return Err(CurrentControlError::StaleSurface);
        }
        if surface.clock_epoch_diverged {
            return Err(CurrentControlError::NoCurrentReceipt);
        }
        if active_generation != Some(surface.generation) {
            return Err(CurrentControlError::Inactive);
        }
        let node = surface
            .nodes
            .get_mut(&processor)
            .ok_or(CurrentControlError::ChangedBinding)?;
        let (Some(axes), Some(observed_end), Some(span)) = (
            node.receipt_axes,
            node.observed_end,
            node.last_span.as_ref(),
        ) else {
            return Err(CurrentControlError::NoCurrentReceipt);
        };
        if node.boundary.is_none()
            || span.ctx.status != TransportStatus::Playing
            || span.ctx.loop_ticks.is_some()
            || span.start.epoch() != axes.epoch
            || span.end.epoch() != axes.epoch
            || span.end.frame() != observed_end
            || span.start.frame() >= observed_end
            || span.ctx.transport_generation != axes.transport
            || span.ctx.plan_generation != axes.plan
            || node.transport.clock_epoch() != axes.epoch
            || node.transport.effective_generation() != axes.transport
            || node.dispatch.scheduler_plan_generation() != Some(axes.plan)
            || node.dispatch.control().status().snapshot().report_overflows != 0
        {
            return Err(CurrentControlError::NoCurrentReceipt);
        }
        if !node.staged_transport.is_empty()
            || !node.scheduled_transport.is_empty()
            || node.dispatch.last_plan().map(|plan| plan.generation) != Some(axes.plan)
            || node
                .dispatch
                .scheduled_install_records()
                .iter()
                .any(|record| {
                    !matches!(
                        record.lifecycle,
                        crate::dispatch::PlanInstallLifecycle::Applied
                            | crate::dispatch::PlanInstallLifecycle::Rejected
                    )
                })
        {
            return Err(CurrentControlError::Busy);
        }
        Ok(CurrentControlPin {
            owner: Arc::clone(&node.controller.owner),
            processor,
            revision,
            generation: surface.generation,
            axes,
            observed_end,
        })
    }

    /// Atomically stages current manual references together with the
    /// existing ordinary automation evaluation and staged clip MIDI.
    /// Never queues a semantic write or stages a transport command.
    ///
    /// The caller must already have qualified each input grant and the
    /// actual beat/media instant. The narrow next-window consistency
    /// check below does not establish device-to-transport provenance.
    /// Refused/queued/applied are distinct; success here is only the
    /// existing atomic scheduled install's accepted staging report.
    ///
    /// # Errors
    /// Retired generation/receipt/revision/binding, pending work, invalid
    /// reference, unavailable window or existing atomic stage refusal.
    pub fn stage_current_references(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        request: CurrentControlRequest<'_>,
        active_generation: Option<u64>,
    ) -> Result<ScheduledControlStageReport, CurrentControlError> {
        let pin = request.pin;
        let current =
            self.capture_current_control(project, revision, pin.processor, active_generation)?;
        if !pin.same_owner(&current) {
            return Err(CurrentControlError::RetiredPin);
        }
        if request.references.is_empty() {
            return Err(CurrentControlError::InvalidReference);
        }
        self.stage_current_batch(project, request)
    }

    fn stage_current_batch(
        &mut self,
        project: &Project,
        request: CurrentControlRequest<'_>,
    ) -> Result<ScheduledControlStageReport, CurrentControlError> {
        let CurrentControlRequest {
            pin,
            window_frames,
            scheduled,
            references,
        } = request;
        let values = self.validate_current_reference_batch(
            project,
            pin,
            window_frames,
            scheduled,
            references,
        )?;
        let batch = ScheduledControlBatch {
            processor: pin.processor,
            window_start_frame: pin.observed_end,
            window_frames,
            items: vec![ScheduledControlBatchItem::Automation(scheduled)],
        };
        let manual = CurrentManualOverrides {
            values,
            transport: pin.axes.transport,
        };
        self.stage_window_scheduled_inner(
            project,
            &batch,
            Vec::new(),
            Some(pin.generation),
            Some(&manual),
        )
        .map_err(CurrentControlError::Stage)
    }

    fn validate_current_reference_batch(
        &self,
        project: &Project,
        pin: &CurrentControlPin,
        window_frames: u32,
        scheduled: ScheduledAutomationControl,
        references: &[CurrentControlReference],
    ) -> Result<BTreeMap<ParameterTargetId, f64>, CurrentControlError> {
        let surface = self
            .surface
            .as_ref()
            .ok_or(CurrentControlError::StaleSurface)?;
        let node = surface
            .nodes
            .get(&pin.processor)
            .ok_or(CurrentControlError::ChangedBinding)?;
        let span = node
            .last_span
            .as_ref()
            .ok_or(CurrentControlError::NoCurrentReceipt)?;
        let length = i64::try_from(
            span.end
                .frame()
                .checked_sub(span.start.frame())
                .ok_or(CurrentControlError::WrongWindow)?,
        )
        .map_err(|_| CurrentControlError::WrongWindow)?;
        let head = span
            .ctx
            .position_ticks
            .checked_add(length)
            .ok_or(CurrentControlError::WrongWindow)?;
        if scheduled.offset_frames != 0
            || window_frames == 0
            || pin
                .observed_end
                .checked_add(u64::from(window_frames))
                .is_none()
            || media_time_ticks(scheduled.position, span.ctx.position_base) != Some(head)
        {
            return Err(CurrentControlError::WrongWindow);
        }
        // Do not silently replace another still-future parameter write.
        // Clip MIDI is kept by the existing plan-composition mint path.
        if node.dispatch.last_plan().is_some_and(|plan| {
            plan.events.iter().any(|event| {
                matches!(event.payload, EventKind::ParamValue(_))
                    && media_time_ticks(event.position, span.ctx.position_base)
                        .is_none_or(|ticks| ticks >= head)
            })
        }) {
            return Err(CurrentControlError::Busy);
        }
        let mut values = BTreeMap::new();
        for reference in references {
            let target = reference.binding.synvelis_target;
            if !reference.reference.is_finite()
                || !(0.0..=1.0).contains(&reference.reference)
                || values.insert(target, reference.reference).is_some()
            {
                return Err(CurrentControlError::InvalidReference);
            }
            if surface.report.unbound.contains_key(&target)
                || node.session.binding(target) != Some(&reference.binding)
                || !project.control.targets.get(&target).is_some_and(|row| {
                    row.owner == ControlOwner::Processor(pin.processor) && !row.is_readonly()
                })
            {
                return Err(CurrentControlError::ChangedBinding);
            }
        }
        Ok(values)
    }

    /// Backwards-compatible adapter for hand-constructed windows. The
    /// epoch half of `call_start` is ignored; loop-wrap derivation uses
    /// only the physical node-cursor frame series plus the surface's
    /// restart-aware mirrors.
    ///
    /// # Errors
    /// Same as [`Self::boundary_loop_wraps_frames`].
    pub fn boundary_loop_wraps(
        &self,
        processor: ProcessorId,
        project: &Project,
        call_start: EngineFrame,
        call_frames: u32,
    ) -> Result<Vec<BoundaryPoint>, BoundaryStageError> {
        self.boundary_loop_wraps_frames(processor, project, call_start.frame(), call_frames)
    }

    /// Derives the loop-wrap [`BoundaryPoint`]s inside the upcoming
    /// window `[call_start, call_start + call_frames)` from the
    /// node's scheduler-faithful [`WrapSim`] state and its pending
    /// transport commands — the position-derived boundary supply
    /// [`Self::boundary_plan_window`] /
    /// [`Self::boundary_stage_window`] callers previously had to
    /// enumerate by hand.
    ///
    /// `call_start`/`call_frames` are the same physical window the
    /// next [`Self::observe_block`] will cover, in the node's cursor
    /// domain: staged `due_frames` resolve against that head exactly
    /// like `observe_node_block` resolves them, so call this
    /// *before* the window's `observe_block` while the sim still
    /// holds the pre-window state. The returned points drop straight
    /// into the `boundaries` argument of the two `boundary_*window`
    /// calls — the session adds command-derived points and dedups
    /// by offset on top.
    ///
    /// Pure read (`&self`): the sim is cloned for the walk — nothing
    /// is staged, folded, or mutated. Nodes without a
    /// [`ProcessBoundarySession`] still derive (the sim is
    /// maintained for every vended control node); the points are
    /// only consumable where a session exists.
    ///
    /// # Errors
    /// [`BoundaryStageError::NoSurface`] / [`StaleSurface`] on
    /// surface gating (same as [`Self::boundary_plan_window`]) and
    /// [`BoundaryStageError::NoSession`] when the processor has no
    /// vended control node on the surface.
    pub fn boundary_loop_wraps_frames(
        &self,
        processor: ProcessorId,
        project: &Project,
        call_start_frame: u64,
        call_frames: u32,
    ) -> Result<Vec<BoundaryPoint>, BoundaryStageError> {
        let surface = self.surface.as_ref().ok_or(BoundaryStageError::NoSurface)?;
        if !Self::surface_is_current(surface, project) {
            return Err(BoundaryStageError::StaleSurface);
        }
        if surface.clock_epoch_diverged {
            return Err(BoundaryStageError::ClockEpochDiverged);
        }
        let node = surface
            .nodes
            .get(&processor)
            .ok_or(BoundaryStageError::NoSession(processor))?;
        let ws = call_start_frame;
        let we = ws.saturating_add(u64::from(call_frames));
        // Scheduled applies carry absolute dues resolved by earlier
        // `observe_block` calls; staged ones resolve against this
        // window's head — the same resolution `observe_node_block`
        // performs next. The stable sort keeps scheduled-before-staged
        // order on ties: staged entries are always the newer pushes,
        // matching the scheduler's FIFO pending queue. Dues at/past
        // the window end belong to later windows.
        let mut pending =
            Vec::with_capacity(node.scheduled_transport.len() + node.staged_transport.len());
        pending.extend(
            node.scheduled_transport
                .iter()
                .filter(|(due, _)| *due < we)
                .map(|&(due, cmd)| (due, cmd)),
        );
        pending.extend(
            node.staged_transport
                .iter()
                .map(|&(cmd, due)| (ws.saturating_add(due), cmd))
                .filter(|(due, _)| *due < we),
        );
        pending.sort_by_key(|&(due, _)| due);
        let mut sim = node.wrap_sim;
        Ok(sim.walk_window(ws, call_frames, &pending))
    }

    /// Stages `events` — `(engine frame, MidiEvent)` pairs — as the
    /// processor node's clip MIDI content and installs it as one
    /// merged `EventKind` plan (TIM-02 node delivery, synvelis#623).
    ///
    /// The events become the node's [`ParamDispatch::staged_midi`]:
    /// every later param batch dispatch merges them into the same
    /// plan, so the single-live-plan wholesale replace keeps the
    /// clip content instead of dropping it on the next tick.
    ///
    /// No transport command is pushed. Clip staging is content
    /// installation only: Play/Pause/Stop/Seek/loop ownership stays
    /// with the explicit transport control seam (the app-owned
    /// boundary-stage window, or a driver where one owns the node).
    /// In particular a generation swap that reinstalls unchanged
    /// clip content must never fabricate `Play` behind a paused or
    /// stopped app transport. `staged_transport` therefore records
    /// only commands the transport owner explicitly staged.
    ///
    /// Boundary-declared processors route the install through the
    /// node's [`ProcessBoundarySession::dispatch_midi`] — the
    /// TIM-03 provenance gate. Undeclared nodes go straight to
    /// `dispatch_midi`: the dispatch/session pair was minted
    /// together by `vend_nodes`, so the instance/node pins the
    /// session would check cannot drift inside one `NodeSurface`,
    /// and [`Self::surface_is_current`] already validated the
    /// capability/graph pins against the live project.
    ///
    /// Ordinary builds may pre-stage generation-tagged clip content. A
    /// live preset replacement requires confirmed activation first.
    ///
    /// # Errors
    /// [`MidiStageError::PresetActivationPending`] during a live switch;
    /// [`MidiStageError::NoSurface`] / [`StaleSurface`] /
    /// [`NoNode`] on surface/node gating;
    /// [`MidiStageError::Boundary`] on the boundary session's
    /// provenance or oracle refusal; [`MidiStageError::Dispatch`]
    /// on `QueueFull`/`PositionUnrepresentable` (also when `events`
    /// is empty — use [`Self::clear_midi_plan`] for that).
    pub fn stage_midi_plan(
        &mut self,
        project: &Project,
        processor: ProcessorId,
        events: &[(i64, MidiEvent)],
    ) -> Result<Arc<TransportPlan<EventKind>>, MidiStageError> {
        let surface = self.midi_surface(project)?;
        let generation = surface.generation;
        let capability = port_capability_generation(project);
        let node = surface
            .nodes
            .get_mut(&processor)
            .ok_or(MidiStageError::NoNode(processor))?;
        let plan = match node.boundary.as_ref() {
            Some(session) => {
                let pin = session.provenance();
                let current =
                    PrecisionProvenance::new(pin.instance(), pin.node(), capability, generation);
                {
                    let previous_generation = node.dispatch.last_plan_generation();
                    let plan = session
                        .dispatch_midi(node.dispatch.boundary_dispatch_mut(), &current, events)
                        .map_err(MidiStageError::Boundary)?;
                    node.dispatch
                        .note_external_plan_revision(plan.generation, previous_generation);
                    plan
                }
            }
            None => node
                .dispatch
                .dispatch_midi(events)
                .map_err(MidiStageError::Dispatch)?,
        };
        Ok(plan)
    }

    /// Drops the processor node's staged clip MIDI content through
    /// an explicit empty-plan install — the deliberate wholesale
    /// replace that releases sounding notes (synvelis#623). Same
    /// surface gating as [`Self::stage_midi_plan`].
    ///
    /// There is no boundary-session clear path, so the install goes
    /// straight to [`ParamDispatch::clear_midi_plan`] — the session
    /// pins it would check are the same ones
    /// [`Self::surface_is_current`] validates (capability/graph) or
    /// that cannot drift inside one `NodeSurface` (instance/node).
    ///
    /// # Errors
    /// As [`Self::stage_midi_plan`].
    pub fn clear_midi_plan(
        &mut self,
        project: &Project,
        processor: ProcessorId,
    ) -> Result<Arc<TransportPlan<EventKind>>, MidiStageError> {
        let surface = self.midi_surface(project)?;
        let node = surface
            .nodes
            .get_mut(&processor)
            .ok_or(MidiStageError::NoNode(processor))?;
        node.dispatch
            .clear_midi_plan()
            .map_err(MidiStageError::Dispatch)
    }

    fn midi_surface(
        &mut self,
        project: &Project,
    ) -> Result<&mut GenerationSurface, MidiStageError> {
        match self.check_split_preset() {
            PresetStatus::Ready => {}
            PresetStatus::Failed => return Err(MidiStageError::NoSurface),
            PresetStatus::AwaitingOutput | PresetStatus::Unobserved => {
                return Err(MidiStageError::PresetActivationPending);
            }
        }
        let surface = self.surface.as_mut().ok_or(MidiStageError::NoSurface)?;
        if !Self::surface_is_current(surface, project) {
            return Err(MidiStageError::StaleSurface);
        }
        if surface.clock_epoch_diverged {
            return Err(MidiStageError::ClockEpochDiverged);
        }
        Ok(surface)
    }

    /// Reconciles every surface node's staged clip MIDI content
    /// with `plans` — the per-processor event sets the caller
    /// resolved from the project's MIDI clips (synvelis#623).
    ///
    /// For each listed processor: a non-empty set is
    /// [`Self::stage_midi_plan`]'d, an empty set is
    /// [`Self::clear_midi_plan`]'d. Processors absent from `plans`
    /// that still hold staged MIDI are cleared too — a clip removed
    /// between builds must not keep sounding. Nodes not in `plans`
    /// with no staged content are left alone. No surface is not an
    /// error: nothing could stage, so the report carries zeroed
    /// counters (the caller's evidence is the empty staged set).
    pub fn sync_midi_plans(
        &mut self,
        project: &Project,
        plans: &BTreeMap<ProcessorId, Vec<(i64, MidiEvent)>>,
    ) -> MidiStageReport {
        let mut report = MidiStageReport::default();
        if self.surface.is_none() {
            return report;
        }
        // Even a no-op reconciliation reports delivery. Only reuse an
        // existing plan when this surface can actually accept one.
        let can_reuse = self.check_split_preset() == PresetStatus::Ready;
        for (processor, events) in plans {
            if can_reuse
                && events.is_empty()
                && self
                    .staged_midi(*processor)
                    .is_some_and(<[(i64, MidiEvent)]>::is_empty)
            {
                report.cleared.push(*processor);
                continue;
            }
            if can_reuse
                && !events.is_empty()
                && self
                    .staged_midi(*processor)
                    .is_some_and(|staged| staged == events.as_slice())
            {
                // Content already current: reconciliation must not mint
                // another plan generation or risk dropping unrelated
                // events. The processor still counts as staged for the
                // caller's delivery evidence.
                report.staged.push(*processor);
                continue;
            }
            let result = if events.is_empty() {
                self.clear_midi_plan(project, *processor).map(|_| ())
            } else {
                self.stage_midi_plan(project, *processor, events)
                    .map(|_| ())
            };
            match result {
                Ok(()) if events.is_empty() => report.cleared.push(*processor),
                Ok(()) => report.staged.push(*processor),
                Err(e) => report.errors.push((*processor, e.to_string())),
            }
        }
        let stale: Vec<ProcessorId> = self.surface.as_ref().map_or_default(|surface| {
            surface
                .nodes
                .iter()
                .filter(|(processor, node)| {
                    !plans.contains_key(*processor) && !node.dispatch.staged_midi().is_empty()
                })
                .map(|(processor, _)| *processor)
                .collect()
        });
        for processor in stale {
            match self.clear_midi_plan(project, processor) {
                Ok(_) => report.cleared.push(processor),
                Err(e) => report.errors.push((processor, e.to_string())),
            }
        }
        report
    }

    /// Whether the processor's last staged plan carries the surface's
    /// currently desired complete musical source. Unlike comparing a
    /// separately compiled tempo-map `Arc`, this checks the dispatcher's
    /// retained project source identity — the production freshness gate.
    /// `None` before attach or when the processor has no control node.
    #[must_use]
    pub fn last_plan_musical_is_current(&self, processor: ProcessorId) -> Option<bool> {
        Some(
            self.surface
                .as_ref()?
                .nodes
                .get(&processor)?
                .dispatch
                .last_plan_musical_is_current(),
        )
    }

    /// The exact last plan this surface staged for `processor`, if any.
    /// Production evidence uses this read-only view to compare tempo
    /// revision/map identity, project PPQN, event ordering, payload, and
    /// optional transport-generation bindings before and after a refresh;
    /// it is never a mutation or install seam.
    #[must_use]
    pub fn last_plan(&self, processor: ProcessorId) -> Option<&Arc<TransportPlan<EventKind>>> {
        self.surface
            .as_ref()?
            .nodes
            .get(&processor)?
            .dispatch
            .last_plan()
    }

    /// The processor node's currently staged clip MIDI content —
    /// empty when nothing was staged or the last reconcile cleared
    /// it. `None` before attach or for a processor with no vended
    /// control node.
    #[must_use]
    pub fn staged_midi(&self, processor: ProcessorId) -> Option<&[(i64, MidiEvent)]> {
        Some(
            self.surface
                .as_ref()?
                .nodes
                .get(&processor)?
                .dispatch
                .staged_midi(),
        )
    }

    fn block(&mut self, block: FastControlBlock) -> FastControlOutcome {
        let kind = block.kind();
        self.last_block = Some(block);
        FastControlOutcome::Blocked(kind)
    }

    fn enqueue(&mut self, generation: u64, write: FastControlWrite) -> FastControlOutcome {
        match self.queue.enqueue(self.queue_capacity, generation, write) {
            Some(depth) => FastControlOutcome::Queued { depth },
            None => self.block(FastControlBlock::QueueFull),
        }
    }

    /// Builds the generation surface's per-processor control pairs.
    /// One-shot vends that return `None` (static hosts, foreign
    /// generations, already-taken handles) land in
    /// `report.without_control`; bind failures land in
    /// `report.unbound` — both typed, never silent.
    fn vend_nodes(
        engine: &mut (impl RoutingControlPlane + ?Sized),
        surface: &mut GenerationSurface,
        project: &Project,
    ) {
        for processor in project.routing.processors.keys() {
            let Some(control) = engine.take_control_processor(surface.generation, *processor)
            else {
                surface.report.without_control.push(*processor);
                continue;
            };
            if let Some(node) = Self::make_node(surface, project, *processor, control) {
                surface.report.controlled_processors.push(*processor);
                surface.nodes.insert(*processor, node);
            }
        }
    }

    fn make_node(
        surface: &mut GenerationSurface,
        project: &Project,
        processor: ProcessorId,
        control: crate::ProcessorControl,
    ) -> Option<NodeSurface> {
        // PC-C4-02: a control that cannot vouch for the instance's
        // authored plugin identity never backs a binding session —
        // typed `without_control` evidence, not a silent skip.
        let Some(plugin) = control.plugin else {
            surface.report.without_control.push(processor);
            return None;
        };
        // PC-C4-05: hydrate the persisted plugin-instance identity —
        // `Project::plugin_instances` is the sole allocator, so the
        // same authored processor/plugin pair carries the same
        // `StablePluginInstanceId` across save→reload and engine
        // restart. A missing entry, plugin drift (incl.
        // `capability_revision`) or out-of-range id all resolve to
        // `None` → typed `without_control` evidence, never a
        // freshly minted runtime id.
        let Some(instance) = project.plugin_instances.resolve(processor, &plugin) else {
            surface.report.without_control.push(processor);
            return None;
        };
        let instance = StablePluginInstanceId::new(instance.get());
        // TIM-03: a vended boundary spec opens the node's
        // per-generation session pinned to this surface's
        // capability/graph generations and the same instance id
        // the binding session mints — one identity per surface.
        // `connect` already projected the identical
        // `attach_delivery`, so an open refusal is unreachable in
        // practice; it still fails closed into typed
        // `without_control` evidence rather than a silent skip.
        let boundary = match control.boundary {
            Some(spec) => {
                let provenance = PrecisionProvenance::new(
                    instance,
                    control.node,
                    surface.capability_generation,
                    surface.generation,
                );
                if let Ok(session) = ProcessBoundarySession::open(
                    &control.control,
                    spec.capability,
                    spec.mode,
                    spec.consent,
                    spec.budget,
                    provenance,
                ) {
                    Some(session)
                } else {
                    surface.report.without_control.push(processor);
                    return None;
                }
            }
            None => None,
        };
        let session = PluginBindingSession::attach(
            &control.control,
            control.node,
            processor,
            plugin,
            surface.generation,
            surface.capability_generation,
            instance,
        );
        let Ok(dispatch) = ParamDispatch::new(control.control, control.node, control.frame_base)
        else {
            surface.report.without_control.push(processor);
            return None;
        };
        let dispatch = DispatchTraceAdapter::new(
            dispatch,
            control.frame_base,
            TraceAdapterConfig::default(),
            surface.trace_context,
        );
        let mut node = NodeSurface {
            controller: controller::ControllerNode::default(),
            session,
            parameter_snapshot: control.parameter_snapshot,
            readback: ReadbackOwner::new(surface.trace_context.project_revision, None, false),
            write_rejections: BTreeMap::new(),
            report_targets: BTreeSet::new(),
            wrap_sim: WrapSim::new(control.frame_base),
            next_schedule_correlation: 1,
            dispatch,
            boundary,
            transport: TransportMirror::new(),
            staged_transport: Vec::new(),
            scheduled_transport: Vec::new(),
            last_span: None,
            observed_end: None,
            receipt_axes: None,
            outcome_overflow_high_water: Some(0),
            preset_outcomes: PresetOutcomeLedger::default(),
            targeted_offset: None,
            initial_musical_plan: None,
            targeted_first: false,
            held_outcomes: None,
        };
        Self::query_node_parameter_status(&mut node);
        node.preset_outcomes.horizon = node
            .parameter_snapshot
            .as_ref()
            .and_then(|endpoint| endpoint.pcm_horizon(surface.generation));
        let fresh = node
            .parameter_snapshot
            .as_ref()
            .and_then(|endpoint| endpoint.fresh_report_bound(surface.generation))
            .is_some();
        node.readback = ReadbackOwner::new(
            surface.trace_context.project_revision,
            node.dispatch.boundary_dispatch_mut().parameter_status(),
            fresh,
        );
        Self::bind_node(
            &mut node,
            &surface.catalogs,
            &mut surface.report,
            project,
            processor,
        );
        Some(node)
    }

    fn query_node_parameter_status(node: &mut NodeSurface) -> bool {
        let Some(endpoint) = &node.parameter_snapshot else {
            return false;
        };
        let status = match endpoint.query() {
            Ok(status) => status,
            Err(HostError::Unsupported) => ParameterEnumerationStatus::Unsupported,
            Err(_) => ParameterEnumerationStatus::Unknown,
        };
        let dispatch = node.dispatch.boundary_dispatch_mut();
        let authority_changed = Self::parameter_authority_changed(dispatch, &status);
        dispatch.sync_parameter_status(status).is_err() || authority_changed
    }

    fn parameter_authority_changed(
        dispatch: &ParamDispatch,
        status: &ParameterEnumerationStatus,
    ) -> bool {
        match (dispatch.parameter_status(), status) {
            (
                Some(ParameterEnumerationStatus::Current(previous)),
                ParameterEnumerationStatus::Current(next),
            ) => previous.generation() != next.generation(),
            (previous, next) => previous != Some(next),
        }
    }

    /// Rebinds every eligible target on `node` against the stored
    /// catalogs — used at attach, plan-stale refresh and catalog
    /// refresh. Failures replace the `unbound` evidence.
    fn bind_node(
        node: &mut NodeSurface,
        catalogs: &ParamCatalog,
        report: &mut SurfaceReport,
        project: &Project,
        processor: ProcessorId,
    ) {
        let params: &[ParamInfo] = catalogs.get(&processor).map_or(&[], Vec::as_slice);
        node.write_rejections.clear();
        node.report_targets.clear();
        for target in project.control.targets.values() {
            if target.owner != ControlOwner::Processor(processor) || target.capability.is_none() {
                continue;
            }
            match node
                .dispatch
                .bind_with_session(&mut node.session, project, target.id, params)
            {
                Ok(_) => {
                    node.report_targets.insert(target.id);
                    report.unbound.remove(&target.id);
                    report.bound_targets += 1;
                }
                Err(e) => {
                    if node.parameter_snapshot.is_some()
                        && let BindingError::WriteRejected { rejection, .. } = &e
                    {
                        node.write_rejections.insert(target.id, rejection.clone());
                    }
                    report.unbound.insert(target.id, e.to_string());
                }
            }
        }
    }

    fn sync_surface_musical_transport(
        surface: &mut GenerationSurface,
        project: &Project,
        install_initial: bool,
    ) -> MusicalTransportSyncReport {
        let compiled = compile_project_musical_transport(project);
        let (source, evidence) = match compiled {
            Ok(source) => {
                let evidence = MusicalTransportEvidence::Available {
                    tempo_revision: project.tempo_map.revision,
                    ppqn: source.ppqn().ticks_per_quarter(),
                };
                (Some(source), evidence)
            }
            Err(error) => (None, MusicalTransportEvidence::Unavailable { error }),
        };
        surface.report.musical_transport = evidence.clone();
        surface.report.musical_refresh_errors.clear();
        let mut report = MusicalTransportSyncReport {
            attached: true,
            source: evidence,
            refreshed: Vec::new(),
            refresh_errors: BTreeMap::new(),
        };
        for (processor, node) in &mut surface.nodes {
            node.dispatch.set_musical_transport(source.clone());
            let result = if node.dispatch.last_plan().is_none() {
                // A content-free instrument otherwise receives no plan at
                // all. Installing the first explicit empty musical plan is
                // intentional: it is not an accidental empty dispatch, and
                // because no prior plan exists it does not erase payload or
                // manufacture a discontinuity in existing delivery.
                if install_initial && source.is_some() {
                    node.dispatch.clear_midi_plan().map(|plan| {
                        node.initial_musical_plan = Some(plan.generation);
                        Some(plan)
                    })
                } else {
                    Ok(None)
                }
            } else if node.dispatch.last_plan_musical_is_current() {
                Ok(None)
            } else {
                node.dispatch.refresh_musical_plan()
            };
            match result {
                Ok(Some(_)) => report.refreshed.push(*processor),
                Ok(None) => {}
                Err(error) => {
                    let rendered = error.to_string();
                    surface
                        .report
                        .musical_refresh_errors
                        .insert(*processor, rendered.clone());
                    report.refresh_errors.insert(*processor, rendered);
                }
            }
        }
        report
    }

    /// Refresh path: recompile the plan when the control model drifted
    /// and rebind every node — sessions and dispatches persist
    /// (controls are one-shot), so Equivalent prepares that keep the
    /// generation still pick up new automation lanes and capability
    /// changes. Nodes whose session pins no longer match the live
    /// capability generation are skipped — `surface_is_current`
    /// reports the surface stale for `sync` instead.
    fn refresh_surface(
        surface: &mut GenerationSurface,
        project: &Project,
        catalogs: &ParamCatalog,
    ) {
        surface.catalogs = catalogs.clone();
        if surface.plan.is_stale(project)
            && let Ok(plan) = ControlGraph::compile(project)
        {
            surface.scratch = plan.scratch();
            surface.plan = plan;
        }
        let capability = port_capability_generation(project);
        surface.report.unbound.clear();
        surface.report.bound_targets = 0;
        for (processor, node) in &mut surface.nodes {
            if !node.session.is_current(capability, surface.generation) {
                node.report_targets.clear();
                continue;
            }
            // Enumeration drift flips bindings defunct before rebind —
            // a param the plugin dropped can never keep delivering.
            if node.parameter_snapshot.is_none() {
                let params: &[ParamInfo] = catalogs.get(processor).map_or(&[], Vec::as_slice);
                let bound: Vec<ParameterTargetId> =
                    node.session.bindings().map(|b| b.synvelis_target).collect();
                for target in bound {
                    node.dispatch
                        .revalidate_with_session(&mut node.session, target, params);
                }
            }
            Self::bind_node(node, catalogs, &mut surface.report, project, *processor);
        }
        surface.report.controlled_processors = surface.nodes.keys().copied().collect();
        surface.report.without_control = project
            .routing
            .processors
            .keys()
            .filter(|id| !surface.nodes.contains_key(*id))
            .copied()
            .collect();
    }

    /// `false` when any node's session pins no longer match the live
    /// project's capability generation — the surface needs a new
    /// generation (`sync`), not a refresh.
    fn surface_is_current(surface: &GenerationSurface, project: &Project) -> bool {
        let capability = port_capability_generation(project);
        !Self::targeted_window_unverified(surface)
            && surface
                .nodes
                .values()
                .all(|node| node.session.is_current(capability, surface.generation))
    }

    // A dynamic host keeps retired tokens for typed rejection. Neither a
    // scheduled plan nor an ordinary tick may evaluate those bindings.
    fn automation_targets(
        node: &NodeSurface,
        processor: ProcessorId,
        project: &Project,
        report: &SurfaceReport,
    ) -> Vec<ParameterTargetId> {
        node.session
            .bindings()
            .map(|b| b.synvelis_target)
            .filter(|target| {
                (node.parameter_snapshot.is_none() || !report.unbound.contains_key(target))
                    && project
                        .control
                        .targets
                        .get(target)
                        .is_some_and(|t| t.owner == ControlOwner::Processor(processor))
            })
            .collect()
    }

    /// Collects automation evaluations into per-node batches.
    fn collect_automation(
        surface: &mut GenerationSurface,
        project: &Project,
        pos: BeatPoint,
        position: MediaTime,
        batches: &mut BTreeMap<ProcessorId, NodeBatch>,
        report: &mut TickReport,
    ) {
        for (processor, node) in &mut surface.nodes {
            let targets = Self::automation_targets(node, *processor, project, &surface.report);
            for target in targets {
                report.evaluated += 1;
                match node.session.eval_event(
                    project,
                    &surface.plan,
                    &mut surface.scratch,
                    target,
                    pos,
                    None,
                    position,
                    ParamWriteMeans::TimedEvent,
                ) {
                    Ok(event) => {
                        if let Some(binding) = node.session.binding(target).cloned() {
                            batches
                                .entry(*processor)
                                .or_default()
                                .writes
                                .push((binding, event, None));
                        } else {
                            report.eval_skipped += 1;
                        }
                    }
                    Err(_) => report.eval_skipped += 1,
                }
            }
        }
    }

    /// Validates a batch against the node/session pins and lowers it to
    /// dispatcher input. Validation is atomic; no plan is minted or
    /// staged on the first mismatch.
    fn validate_batch(
        node: &NodeSurface,
        writes: &[BatchEntry],
    ) -> Result<
        Vec<(
            ParameterTargetId,
            TimedParamEvent,
            Option<TransportGeneration>,
        )>,
        BindingError,
    > {
        if writes.is_empty() {
            return Err(DispatchError::Empty.into());
        }
        node.dispatch.check_binding_dispatch(&node.session)?;
        for (binding, event, _) in writes {
            let recorded = node
                .session
                .binding(binding.synvelis_target)
                .ok_or(BindingError::TargetNotBound)?;
            if binding.instance_id != node.session.instance_id() {
                return Err(BindingError::InstanceMismatch);
            }
            if binding.node != node.session.node() {
                return Err(BindingError::NodeMismatch);
            }
            if binding.capability_generation != recorded.capability_generation {
                return Err(BindingError::CapabilityGeneration {
                    expected: recorded.capability_generation,
                    actual: binding.capability_generation,
                });
            }
            if binding.graph_generation != node.session.graph_generation() {
                return Err(BindingError::GraphGeneration {
                    expected: node.session.graph_generation(),
                    actual: binding.graph_generation,
                });
            }
            if binding.plugin != *node.session.plugin() {
                return Err(BindingError::PluginMismatch {
                    expected: node.session.plugin().clone(),
                    actual: binding.plugin.clone(),
                });
            }
            node.session
                .clock_context()
                .check_frame_base(binding.attach_clock_context.frame_base())
                .map_err(BindingError::FrameBaseMismatch)?;
            if binding != recorded {
                return Err(BindingError::BindingDefunct);
            }
            if binding.plugin_param != event.event.param_id {
                return Err(DispatchError::WriteRejected {
                    means: "dispatch".into(),
                    rejection: "param_mismatch".into(),
                }
                .into());
            }
        }
        Ok(writes
            .iter()
            .map(|(binding, event, generation)| (binding.synvelis_target, *event, *generation))
            .collect())
    }

    /// Dispatches one validated batch, preserving the existing
    /// [`PluginBindingSession::dispatch`] path byte-for-byte when every
    /// write is unbound. A generation-bound write needs the richer
    /// dispatcher input, so its batch is validated against the same
    /// session pins here before minting the plan; validation remains
    /// atomic and nothing is staged on the first mismatch.
    fn dispatch_batch(
        node: &mut NodeSurface,
        writes: &[BatchEntry],
    ) -> Result<Arc<TransportPlan<EventKind>>, BindingError> {
        if writes.iter().all(|(_, _, generation)| generation.is_none()) {
            let unbound: Vec<(PluginParameterBinding, TimedParamEvent)> = writes
                .iter()
                .map(|(binding, event, _)| (binding.clone(), *event))
                .collect();
            return node.dispatch.dispatch_with_session(&node.session, &unbound);
        }
        let batch = Self::validate_batch(node, writes)?;
        node.dispatch
            .dispatch_with_transport_generations(&batch)
            .map_err(BindingError::Dispatch)
    }

    /// Stages every node's merged batch through its pinned session —
    /// one atomic [`PluginBindingSession::dispatch`] per node so queued
    /// fast controls and automation events land in the same plan.
    fn flush_batches(
        surface: &mut GenerationSurface,
        batches: &mut BTreeMap<ProcessorId, NodeBatch>,
        report: &mut TickReport,
    ) {
        for (processor, batch) in batches {
            let result = surface
                .nodes
                .get_mut(processor)
                .ok_or(BindingError::TargetNotBound)
                .and_then(|node| {
                    Self::dispatch_batch(node, &batch.writes)?;
                    // The dispatch also enqueued Play at due 0.
                    node.staged_transport.push((TransportCommand::Play, 0));
                    Ok(())
                });
            batch.outcome = Some(match result {
                Ok(()) => {
                    report.nodes_dispatched += 1;
                    report.events += batch.writes.len();
                    BatchOutcome::Delivered
                }
                Err(error) => {
                    report.dispatch_errors += 1;
                    match error {
                        BindingError::Dispatch(DispatchError::QueueFull) => BatchOutcome::QueueFull,
                        other => BatchOutcome::Rejected(Arc::new(other)),
                    }
                }
            });
        }
    }

    /// Resolves `write.target` to its owning node surface and lowers it
    /// to a pinned batch entry. `Err` means the write can never deliver
    /// on this surface (unbound target, owner drift, lowering
    /// rejection) — queue drain drops it, `fast_control` blocks it.
    fn lower_for_node(
        surface: &GenerationSurface,
        project: &Project,
        write: &FastControlWrite,
    ) -> Result<(ProcessorId, BatchEntry), LowerFail> {
        let project_target = project
            .control
            .targets
            .get(&write.target)
            .ok_or(LowerFail::Unbound)?;
        let ControlOwner::Processor(processor) = project_target.owner else {
            return Err(LowerFail::Unbound);
        };
        let node = surface.nodes.get(&processor).ok_or(LowerFail::Unbound)?;
        if let Some(rejection) = node.write_rejections.get(&write.target) {
            return Err(LowerFail::Lowering(
                synvelis_project::Error::WriteRejected {
                    means: "bind".into(),
                    rejection: rejection.clone(),
                },
            ));
        }
        if node.parameter_snapshot.is_some() && surface.report.unbound.contains_key(&write.target) {
            return Err(LowerFail::Unbound);
        }
        let Some(binding) = node.session.binding(write.target).cloned() else {
            return Err(LowerFail::Unbound);
        };
        let event = lower_event(project_target, write.value, write.position, write.means)
            .map_err(LowerFail::Lowering)?;
        Ok((processor, (binding, event, write.transport_generation)))
    }
}

/// Resolves a MIDI clip to its delivery processor — the clip's lane
/// → track → `strip_of_track` → strip chain **head** (TIM-02 node
/// delivery, synvelis#623).
///
/// The chain's first processor is the instrument slot under the
/// insert-chain convention: an instrument lives
/// at the head of its track's chain and effects follow. The rule is
/// strict — only `processors[0]` qualifies, so a clip never
/// "falls through" to an effect when the head is unresolved; the
/// caller records the `None` as typed no-instrument evidence.
///
/// `None` on any missing link: unknown clip, unknown lane, no strip
/// bound to the lane's track, or an empty chain.
#[must_use]
pub fn instrument_node_for_clip(project: &Project, clip: ClipId) -> Option<ProcessorId> {
    let lane_id = project
        .clips
        .get(&clip)
        .map(|clip| clip.lane_id)
        .or_else(|| project.smpte_smf_clips.get(&clip).map(|clip| clip.lane_id))?;
    let lane = project.lanes.get(&lane_id)?;
    let strip = project.routing.strip_of_track(lane.track_id)?;
    let chain = project.routing.chains.get(&strip.chain)?;
    chain.processors.first().copied()
}

#[cfg(test)]
mod preset_outcome_ledger_tests {
    use super::*;
    use crate::host::PcmHorizon;
    use ruviform_plugin_core::ProcessResult;
    use ruviform_plugin_host::ProcessOutcomeUnobservability;

    fn outcome(
        provenance: ProcessOutcomeProvenance,
        status: ProcessStatus,
    ) -> ProcessOutcomeReport {
        ProcessOutcomeReport {
            start: 0,
            frames: 256,
            result: ProcessResult::new(status, 0),
            provenance,
        }
    }

    fn batch(outcomes: Vec<ProcessOutcomeReport>) -> ProcessOutcomeBatch {
        ProcessOutcomeBatch {
            outcomes,
            outcome_overflows_before: 0,
            outcome_overflows_after: 0,
        }
    }

    fn legacy(lookahead_calls: u64) -> PresetOutcomeLedger {
        PresetOutcomeLedger {
            horizon: Some(PcmHorizon::Legacy { lookahead_calls }),
            ..Default::default()
        }
    }

    fn indexed() -> PresetOutcomeLedger {
        PresetOutcomeLedger {
            horizon: Some(PcmHorizon::FrameIndexed {
                latency_frames: 512,
            }),
            ..Default::default()
        }
    }

    fn split_stream(split: u32) -> [ProcessOutcomeReport; 6] {
        let mut start = 0;
        std::array::from_fn(|i| {
            let frames = if i % 2 == 0 { split } else { 256 - split };
            let provenance = if i < 4 {
                ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup)
            } else {
                ProcessOutcomeProvenance::Observed
            };
            let call = ProcessOutcomeReport {
                start,
                frames,
                ..outcome(provenance, ProcessStatus::Continue)
            };
            start += u64::from(frames);
            call
        })
    }

    #[test]
    fn frame_indexed_split_waits_for_the_first_due_start() {
        for split in 1..256 {
            let stream = split_stream(split);
            let mut ledger = indexed();
            ledger.observe(&batch(stream[..4].to_vec()));
            assert_eq!(ledger.readiness, PresetAudioReadiness::Pending);
            assert_eq!((ledger.latency_warmup, ledger.physical_end), (4, 512));
            ledger.observe(&batch(stream[4..].to_vec()));
            assert_eq!(ledger.readiness, PresetAudioReadiness::Observed(stream[4]));
            assert_eq!((ledger.observed, ledger.physical_end), (2, 768));
        }
    }

    #[test]
    fn a_later_short_call_can_disqualify_an_observed_stream() {
        for split in 1..256 {
            let stream = split_stream(split);
            let mut ledger = indexed();
            ledger.observe(&batch(stream[..5].to_vec()));
            assert_eq!(ledger.readiness, PresetAudioReadiness::Observed(stream[4]));
            assert!(!ledger.needs_sample(5));

            // Sampling during the next physical call sees no report yet.
            assert!(ledger.needs_sample(6));
            ledger.observe(&batch(Vec::new()));
            assert!(ledger.needs_sample(6));
            assert_eq!(ledger.readiness, PresetAudioReadiness::Observed(stream[4]));

            let missing = ProcessOutcomeReport {
                provenance: ProcessOutcomeProvenance::Unobservable(
                    ProcessOutcomeUnobservability::Missing,
                ),
                ..stream[5]
            };
            let later = ProcessOutcomeReport {
                start: 768,
                ..stream[4]
            };
            ledger.observe(&batch(vec![missing, later]));
            assert_eq!(
                ledger.readiness,
                PresetAudioReadiness::Failed(PresetOutputFailure::Outcome(missing))
            );
            assert!(!ledger.needs_sample(8));
        }
    }

    #[test]
    fn warmup_reports_do_not_consume_the_due_output_budget() {
        use ruviform_audio_plugin_bridge::REPORT_CHANNEL_CAPACITY;
        let mut ledger = indexed();
        let mut held: Vec<_> = (0..512)
            .map(|start| ProcessOutcomeReport {
                start,
                frames: 1,
                ..outcome(
                    ProcessOutcomeProvenance::Substituted(
                        ProcessOutcomeSubstitution::LatencyWarmup,
                    ),
                    ProcessStatus::Continue,
                )
            })
            .collect();
        held.extend((0..=REPORT_CHANNEL_CAPACITY).map(|i| ProcessOutcomeReport {
            start: 512 + i as u64,
            frames: 1,
            ..outcome(ProcessOutcomeProvenance::Observed, ProcessStatus::Continue)
        }));
        let extra = held.pop().unwrap();
        ledger.observe(&batch(held.clone()));
        ledger.check_backlog(&held);
        assert_eq!(ledger.readiness, PresetAudioReadiness::Observed(held[512]));
        ledger.observe(&batch(vec![extra]));
        held.push(extra);
        ledger.check_backlog(&held);
        assert_eq!(
            ledger.readiness,
            PresetAudioReadiness::Failed(PresetOutputFailure::Undrained)
        );
    }

    #[test]
    fn frame_indexed_split_rejects_early_late_and_missing_output() {
        use ProcessOutcomeProvenance::{Observed, Substituted, Unobservable};
        for (i, provenance) in [
            (2, Observed),
            (3, Observed),
            (4, Substituted(ProcessOutcomeSubstitution::LatencyWarmup)),
            (4, Unobservable(ProcessOutcomeUnobservability::Missing)),
        ] {
            let mut stream = split_stream(73);
            stream[i].provenance = provenance;
            let mut ledger = indexed();
            ledger.observe(&batch(stream.to_vec()));
            assert_eq!(
                ledger.readiness,
                PresetAudioReadiness::Failed(PresetOutputFailure::Outcome(stream[i]))
            );
        }
    }

    #[test]
    fn a_call_straddling_the_frame_horizon_is_still_warmup() {
        let mut stream = split_stream(73);
        stream[3].frames += 1;
        stream[4].start += 1;
        stream[5].start += 1;
        let mut ledger = indexed();
        ledger.observe(&batch(stream.to_vec()));
        assert_eq!(stream[4].start, 513);
        assert_eq!(ledger.readiness, PresetAudioReadiness::Observed(stream[4]));

        let mut unknown = PresetOutcomeLedger::default();
        unknown.observe(&batch(stream.to_vec()));
        assert_eq!(
            unknown.readiness,
            PresetAudioReadiness::Failed(PresetOutputFailure::Unavailable)
        );
    }

    fn at_horizon() -> (PresetOutcomeLedger, ProcessOutcomeReport) {
        let mut ledger = legacy(2);
        let mut call = outcome(
            ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup),
            ProcessStatus::Continue,
        );
        // Only LegacyBlockCount reaches its horizon after two short calls.
        for frames in [128, 256] {
            call.frames = frames;
            ledger.observe(&batch(vec![call]));
            assert_eq!(ledger.readiness, PresetAudioReadiness::Pending);
            call.start += u64::from(frames);
        }
        call.provenance = ProcessOutcomeProvenance::Observed;
        (ledger, call)
    }

    #[test]
    fn only_the_exact_first_due_outcome_can_confirm_a_preset() {
        let (mut ledger, first) = at_horizon();
        assert_eq!(first.start, 384);
        let mut later = first;
        later.start += u64::from(first.frames);
        ledger.observe(&batch(vec![first, later]));
        assert_eq!(ledger.readiness, PresetAudioReadiness::Observed(first));

        let mut early = legacy(2);
        let call = outcome(ProcessOutcomeProvenance::Observed, ProcessStatus::Continue);
        early.observe(&batch(vec![call]));
        assert_eq!(
            early.readiness,
            PresetAudioReadiness::Failed(PresetOutputFailure::Outcome(call))
        );
    }

    #[test]
    fn a_later_render_cannot_repair_a_substituted_or_lost_first_output() {
        use ProcessOutcomeProvenance::{Substituted, Unobservable};
        use ProcessOutcomeSubstitution::{
            FailedConvergence, InvalidActivation, LatencyWarmup, StateOperationInProgress,
            SubmitDropped,
        };
        use ProcessOutcomeUnobservability::{Mismatch, Missing, Rejected};
        for provenance in [
            Unobservable(Missing),
            Unobservable(Mismatch),
            Unobservable(Rejected),
            Substituted(SubmitDropped),
            Substituted(LatencyWarmup),
            Substituted(FailedConvergence),
            Substituted(InvalidActivation),
            Substituted(StateOperationInProgress),
        ] {
            let (mut ledger, due) = at_horizon();
            let bad = ProcessOutcomeReport { provenance, ..due };
            ledger.observe(&batch(vec![bad]));
            let mut later = due;
            later.start += u64::from(due.frames);
            ledger.observe(&batch(vec![later]));
            assert_eq!(
                ledger.readiness,
                PresetAudioReadiness::Failed(PresetOutputFailure::Outcome(bad))
            );
        }
    }

    #[test]
    fn discontinuity_overflow_and_error_cannot_certify_a_preset() {
        let (prefix, due) = at_horizon();
        for (before, after) in [(0, 1), (1, 1)] {
            let mut ledger = prefix;
            let mut lost = batch(vec![due]);
            lost.outcome_overflows_before = before;
            lost.outcome_overflows_after = after;
            ledger.observe(&lost);
            assert_eq!(
                ledger.readiness,
                PresetAudioReadiness::Failed(PresetOutputFailure::Overflow)
            );
        }
        for (start, frames) in [(128, 256), (385, 256), (384, 0), (u64::MAX, 256)] {
            let mut ledger = prefix;
            ledger.observe(&batch(vec![ProcessOutcomeReport {
                start,
                frames,
                ..due
            }]));
            assert_eq!(
                ledger.readiness,
                PresetAudioReadiness::Failed(PresetOutputFailure::Discontinuous)
            );
        }
        for result in [
            ProcessResult::new(ProcessStatus::Error, 0),
            ProcessResult::new(ProcessStatus::Continue, 1),
        ] {
            let mut ledger = prefix;
            let bad = ProcessOutcomeReport { result, ..due };
            ledger.observe(&batch(vec![bad]));
            assert_eq!(
                ledger.readiness,
                PresetAudioReadiness::Failed(PresetOutputFailure::Outcome(bad))
            );
        }
    }

    #[test]
    fn ordinary_drain_counts_warmup_separately_and_requires_every_actual_call() {
        let mut ledger = legacy(1);
        let warmup = outcome(
            ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::LatencyWarmup),
            ProcessStatus::Continue,
        );
        let mut actual = outcome(ProcessOutcomeProvenance::Observed, ProcessStatus::Continue);
        actual.start = 256;
        ledger.observe(&batch(vec![warmup]));
        let mut status = NodeStatusSnapshot {
            physical_calls: 1,
            ..NodeStatusSnapshot::default()
        };
        assert!(
            !ledger.fully_observed(&status),
            "warmup alone is not actual evidence"
        );
        ledger.observe(&batch(vec![actual]));
        status.physical_calls = 2;
        assert!(ledger.fully_observed(&status));
        assert_eq!((ledger.observed, ledger.latency_warmup), (1, 1));
        status.physical_calls = 3;
        assert!(!ledger.fully_observed(&status), "new undrained actual call");
        status.physical_calls = 2;
        status.param_capability_invalidated_through = 1;
        assert!(!ledger.fully_observed(&status), "stale parameter authority");
        status.param_capability_invalidated_through = 0;
        status.report_overflows = 1;
        assert!(!ledger.fully_observed(&status), "lost scheduler evidence");
    }

    #[test]
    fn duplicate_or_missing_windows_and_outstanding_tails_refuse_preset_capture() {
        let status = NodeStatusSnapshot {
            physical_calls: 2,
            ..NodeStatusSnapshot::default()
        };
        let first = outcome(ProcessOutcomeProvenance::Observed, ProcessStatus::Continue);
        for (start, tail) in [(0, 0), (512, 0), (256, 1), (256, u32::MAX)] {
            let mut second = first;
            second.start = start;
            second.result.tail_frames = tail;
            let mut ledger = legacy(0);
            ledger.observe(&batch(vec![first, second]));
            assert!(!ledger.fully_observed(&status), "start={start} tail={tail}");
        }
    }

    #[test]
    fn missing_error_dropped_and_overflow_never_become_capture_evidence() {
        let status = NodeStatusSnapshot {
            physical_calls: 2,
            ..NodeStatusSnapshot::default()
        };
        let mut actual = outcome(ProcessOutcomeProvenance::Observed, ProcessStatus::Continue);
        actual.start = 256;
        for bad in [
            outcome(
                ProcessOutcomeProvenance::Unobservable(ProcessOutcomeUnobservability::Missing),
                ProcessStatus::Continue,
            ),
            outcome(
                ProcessOutcomeProvenance::Substituted(ProcessOutcomeSubstitution::SubmitDropped),
                ProcessStatus::Continue,
            ),
            outcome(ProcessOutcomeProvenance::Observed, ProcessStatus::Error),
        ] {
            let mut ledger = legacy(0);
            ledger.observe(&batch(vec![bad, actual]));
            assert!(!ledger.fully_observed(&status));
        }
        let mut ledger = legacy(0);
        let mut lost = batch(vec![]);
        lost.outcome_overflows_after = 1;
        ledger.observe(&lost);
        ledger.observe(&batch(vec![
            outcome(ProcessOutcomeProvenance::Observed, ProcessStatus::Continue),
            actual,
        ]));
        assert!(
            !ledger.fully_observed(&status),
            "cumulative loss cannot be erased"
        );
    }
}

#[path = "routing_control/targeted_preset.rs"]
mod targeted_preset;

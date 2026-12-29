//! SF-03 slice 1 — `RoutingEngine`: the semantic-routing activation
//! owner. It composes the same Ruviform primitives [`HeadlessDriver`]
//! uses — `GraphProject` validation, `Compiler`, `GraphRuntime`
//! publish and `RtRuntime` processing — but keyed by
//! [`RoutingBuildKey`] so prepare/publish/activate evidence stays
//! honest:
//!
//! - `Configured → Validated → Prepared → Published → Active` are
//!   distinct receipt states; `Published` is non-RT evidence only —
//!   `Active` requires the RT side to have observed the generation.
//! - Any prepare/compile/publish failure leaves the previously
//!   published plan live (last-good) and records a `Failed` receipt.
//! - `publish` re-validates the live project against the prepared
//!   key: a moved revision is `StaleProjectSnapshot`, semantic drift
//!   is `SpeculativeMismatch`, capability drift is
//!   `PluginCapabilityChanged` — a stale plan can never displace a
//!   newer committed snapshot, and an out-of-order generation is
//!   `Superseded`. Capability drift covers both halves of the pin:
//!   the project-side port/processor capability sum inside the
//!   build key *and* the [`ProcessorHost::capability_generation`]
//!   captured at `prepare` (host registrations the project
//!   fingerprint cannot see).
//! - `reconcile` re-checks the published plan's build key and source
//!   map against the live committed snapshot, the live host
//!   capability generation and RT counters, recording every drift
//!   aspect as a typed [`RoutingFault`] while the last-good plan
//!   stays live.
//! - Generation-tagged stale events/commands are rejected by
//!   `RtRuntime` itself and counted on `SharedStatus`; the engine
//!   surfaces that counter through `reconcile`, it does not
//!   reinterpret it.
//!
//! [`RoutingFault`] covers Issue #106 §5 and transactional publication failures.

use std::cell::{Ref, RefMut};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

mod callback_clock;
use callback_clock::CallbackClock;
pub(crate) use callback_clock::MasterCursor;
pub use callback_clock::{
    DeviceReservationClock, MasterAdmission, MasterReferences, ObservedCallback,
};

use ruviform_audio::typed::probe::{ProbeConfig, ProbeCounts, ProbeEvent};
use ruviform_audio::typed::{
    ActivationError, CompileError, CompiledPlan, Compiler, CompilerConfig, FactoryError,
    GraphProcessor, GraphRuntime, InstalledInfo, OfflineRenderSupport, PrecommitPublishError,
    PrepareOutcome, ProcessError, RtRuntime, SharedStatusSnapshot, Slot,
};
use ruviform_audio::{
    TerminalNonFiniteBoundary, TerminalNonFiniteConfig, TerminalNonFiniteError,
    TerminalNonFiniteStats,
};
use ruviform_audio_core::AudioFormat;
use ruviform_audio_core::NonFiniteBlockReport;
use ruviform_graph::{
    GraphProject, GraphSpec, NodeId, NodeSpec, PortId, PrepareError, ValidationError,
};
use ruviform_media_core::TimeBase;
use ruviform_media_reader::{PrefetchHandle, PrefetchProducer, PumpOutcome, SourceFrame};
use ruviform_rt::RtContext;

use synvelis_project::BuildMode;
use synvelis_project::{
    ExecutionEquivalence, LOWERING_POLICY_VERSION, PluginRef, ProbeCaptureSegment, ProbeMode,
    ProbeSubscriptionKey, ProcessorBinding, ProcessorId, Project, ProjectRevision,
    RoutingActivationReceipt, RoutingActivationState, RoutingBuildKey, RoutingBuildRequestId,
    RoutingCompileRequest, RoutingFault, RoutingReconcileMismatch, RoutingReconcileReport,
    RoutingSourceMap, RuntimeClockEpochRef, RuntimeInstanceId, SemanticProbeBinding,
    port_capability_generation, routing_fingerprint,
};

use crate::driver::{DriverState, PlayReport, PumpPolicy};
use crate::host::{
    ProcessorConnectRequest, ProcessorConnection, ProcessorControl, ProcessorHost, ProcessorLease,
    StaticProcessorHost,
};
use crate::lowering::{
    CompSkipReason, EngineConfig, NodeContent, PlaybackBinding, SkippedPlayback,
};
use crate::nonfinite_output::product_terminal_nonfinite_config;
use crate::probe::{ProbeRequestError, ProbeSession};
use crate::process_boundary::BoundarySessionSpec;
use crate::processor::{ClipPlayer, ClipSync, PlaybackStats};
use crate::resolver::PreparedClip;
use crate::routing_lower::{
    ClipGainGraph, GainProcessor, LiveInputBinding, SemanticInput, SemanticLowered,
    SemanticNodeRole, StripControlGraph, StripProcessor, engine_format, lower_semantic_with_inputs,
};
use targeted_preset::{PresetStatus, SplitPreset, SplitProgress};

/// Failure from the prospective publication path. External commit refusal
/// is not stale Project input or a queue failure.
#[derive(Debug)]
pub enum RoutingPrecommitError<E> {
    /// Semantic/build identity validation failed before the callback.
    Routing(RoutingFault),
    /// Ruviform refused the generation or complete command reservation.
    Activation(ActivationError),
    /// The caller rejected its external commit.
    Precommit(E),
}

impl<E: std::fmt::Display> std::fmt::Display for RoutingPrecommitError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Routing(fault) => write!(f, "routing publication rejected: {fault:?}"),
            Self::Activation(error) => std::fmt::Display::fmt(error, f),
            Self::Precommit(error) => write!(f, "project precommit rejected: {error}"),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for RoutingPrecommitError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Routing(_) => None,
            Self::Activation(error) => Some(error),
            Self::Precommit(error) => Some(error),
        }
    }
}

fn publication_fault(error: &ActivationError) -> RoutingFault {
    match error {
        ActivationError::CommandChannelFull | ActivationError::EventChannelFull => {
            RoutingFault::PublishQueueFull
        }
        ActivationError::PreviousGenerationPending { .. } => {
            RoutingFault::PreviousGenerationPending
        }
        ActivationError::GenerationNotFresh { .. } => RoutingFault::Superseded,
        // The SDK's enum is non-exhaustive. Preserve the concrete SDK error
        // in RoutingPrecommitError and fail closed if an unknown rejection
        // appears; never claim it was an ordinary queue overflow.
        _ => RoutingFault::InvalidRouting,
    }
}

/// External inputs one build consumes — prepared clips in
/// `SemanticLowered::playbacks` order, declared live audio inputs in
/// `SemanticLowered::inputs` order, and the generation counters the
/// build key pins (engine geometry / canonical source format
/// revisions managed by the caller). Chain processors are *not*
/// supplied here: they are provisioned through the engine's
/// [`ProcessorHost`] during `stage_build`.
pub struct RoutingDeps<'a> {
    /// Canonical-format resolver shared with the legacy lowering.
    pub canonical_of: &'a dyn Fn(synvelis_project::SourceId) -> Option<AudioFormat>,
    /// One [`PreparedClip`] per lowered playback, same order.
    pub clips: Vec<PreparedClip>,
    /// Declared live audio inputs — each lowers to a processor-less
    /// `NodeKind::Source` boundary the callback driver feeds through
    /// `RoutingRt::input_writer`. Order is the binding order the
    /// control half vends through [`RoutingControl::input_bindings`].
    pub inputs: Vec<SemanticInput>,
    /// Engine geometry generation (rate/channels/block revision).
    pub engine_config_generation: u64,
    /// Canonical source format generation.
    pub source_format_generation: u64,
}

/// One host connection's non-RT halves retained for its generation:
/// the teardown lease plus — for real plugin hosts — the node's
/// [`PluginNodeControl`](ruviform_audio_plugin_bridge::PluginNodeControl)
/// that [`RoutingEngine::take_processor_control`] may vend once.
/// Field order is load-bearing: `lease` drops before `control`, so
/// host teardown (StopProcessing→Deactivate→Destroy) always runs
/// before the control channel's producer end closes — the same
/// order the lease closure used to enforce internally.
struct RetainedConnection {
    /// Semantic processor this connection serves.
    processor: ProcessorId,
    /// Generation-local graph node the processor fills.
    node: NodeId,
    /// Host teardown token — drop runs the lifecycle teardown once.
    lease: Rc<ProcessorLease>,
    // Original real L1 attachment identity survives one-shot control vending.
    attachment: Option<(
        std::sync::Weak<ruviform_audio_plugin_bridge::NodeStatus>,
        ruviform_audio_plugin_bridge::EndpointDetachToken,
    )>,
    /// Non-RT plugin control half, `Some` only for real plugin
    /// hosts; `None` for [`StaticProcessorHost`] connections.
    control: Option<ruviform_audio_plugin_bridge::PluginNodeControl>,
    /// Plugin instance handle for non-RT state operations (TIM-04),
    /// `Some` only for real plugin hosts. `Copy` — the host's own
    /// generation counter rejects stale handles, so vending a copy
    /// is safe; the lease still owns teardown order.
    state_handle: Option<ruviform_plugin_host::PluginHandle>,
    /// The authored plugin identity captured from
    /// `ProcessorConnectRequest.processor.binding` at connect time —
    /// `Some` only for `ProcessorBinding::Resolved`. This is the
    /// instance's *own* identity evidence (what it was actually
    /// instantiated as), deliberately distinct from the live
    /// project's current binding claim; vended once through
    /// [`ProcessorControl::plugin`] for [`crate::PluginBindingSession`]
    /// pins (PC-C4-02).
    plugin: Option<PluginRef>,
    /// The [`BoundarySessionSpec`] the host resolved for this
    /// connection via [`ProcessorHost::boundary_attach`] — `Some`
    /// only for processors attached under a TIM-03 boundary
    /// declaration. Vended once through [`ProcessorControl::boundary`]
    /// so downstream sessions open with the attach-time
    /// policy/budget the scheduler runs.
    boundary: Option<BoundarySessionSpec>,
}

impl RetainedConnection {
    fn take_control(
        &mut self,
        host: &dyn ProcessorHost,
        sample_rate: u32,
    ) -> Option<ProcessorControl> {
        let frame_base = TimeBase::sample_rate(sample_rate).ok()?;
        let control = self.control.take()?;
        Some(ProcessorControl {
            parameter_snapshot: self
                .state_handle
                .and_then(|handle| host.parameter_snapshot_endpoint(handle)),
            node: self.node,
            control,
            frame_base,
            plugin: self.plugin.clone(),
            boundary: self.boundary,
        })
    }
}

/// A fully prepared routing build: compiled plan plus the staged
/// playback runtime state committed only on successful `publish`.
pub struct PreparedRouting {
    /// Build identity this plan was compiled under.
    pub key: RoutingBuildKey,
    /// Caller correlation id.
    pub request_id: RoutingBuildRequestId,
    /// The lowered spec (evidence/debug; the compiled plan is
    /// authoritative).
    pub spec: GraphSpec,
    /// Generation-scoped semantic→runtime map.
    pub source_map: RoutingSourceMap,
    /// Compiled plan awaiting publish.
    pub compiled: CompiledPlan,
    /// Device sink input port — the graph output tap.
    pub device_in: PortId,
    /// Playback bindings in plan order.
    pub playbacks: Vec<PlaybackBinding>,
    /// Live-input boundary bindings in declaration order — the
    /// callback driver feeds each `out_port` through
    /// `RoutingRt::input_writer`.
    pub inputs: Vec<LiveInputBinding>,
    /// Generation assigned at compile time.
    pub generation: u64,
    retain_playback: bool,
    /// Published registry/allocator generation this candidate compiled against.
    base_generation: u64,
    /// Staged prefetch producers (commit on publish).
    producers: Vec<PrefetchProducer>,
    /// Staged prefetch seek handles.
    handles: Vec<PrefetchHandle>,
    /// Staged per-clip seek nonces.
    seek_nonces: Vec<Arc<AtomicU64>>,
    /// Staged per-clip drain nonces.
    drain_nonces: Vec<Arc<AtomicU64>>,
    /// Staged per-content playback stats.
    stats: Vec<(NodeContent, Arc<PlaybackStats>)>,
    // Exact verified raw identities of the retained prefetch consumers.
    playback_digests: Vec<String>,
    /// Host connections for this build's chain processors —
    /// committed to the engine's generation ledger on `publish`.
    connections: Vec<RetainedConnection>,
    /// [`ProcessorHost::capability_generation`] captured at
    /// `prepare` — the host-side half of the capability pin. Kept
    /// per-prepare (not in the shared ledger) so two outstanding
    /// prepares each carry the generation *they* were built under;
    /// `publish` rejects the bundle when the live host generation
    /// has moved (`PluginCapabilityChanged`).
    host_capability_generation: u64,
    /// Non-RT boundary handle for this generation's terminal-output event ring.
    nonfinite_boundary: Option<TerminalNonFiniteBoundary>,
}

impl PreparedRouting {
    /// Whether this prepared candidate owns exactly one isolated plugin-state
    /// endpoint for the expected semantic processor. No candidate handle is
    /// vended before publication.
    #[must_use]
    pub fn has_isolated_preset_target(
        &self,
        processor: ProcessorId,
        previous: ruviform_plugin_host::PluginHandle,
    ) -> bool {
        let [connection] = self.connections.as_slice() else {
            return false;
        };
        connection.processor == processor
            && Rc::strong_count(&connection.lease) == 1
            && connection.plugin.is_some()
            && connection.control.is_some()
            && connection
                .state_handle
                .is_some_and(|handle| handle != previous)
    }
}

/// The outcome of [`RoutingEngine::prepare`]: either a freshly
/// compiled [`PreparedRouting`] or proof that the live published
/// plan already covers the configured revision
/// ([`ExecutionEquivalence`]) — the `NoRebuild` path. The two are
/// mutually exclusive by construction: `Equivalent` carries nothing
/// publishable and updates no receipt, generation counter or host
/// connection.
pub enum RoutingPrepare {
    /// A new plan was lowered, host-connected and compiled —
    /// publish it against the same committed revision. Boxed: the
    /// prepared bundle is far larger than the equivalence evidence.
    Built(Box<PreparedRouting>),
    /// The last published plan's build key matches this request on
    /// every field except `project_revision` — no rebuild was
    /// needed. Carries the equivalence evidence; the live plan's
    /// receipt state is unchanged.
    Equivalent(ExecutionEquivalence),
}

impl std::fmt::Debug for RoutingPrepare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Built(_) => f.write_str("RoutingPrepare::Built(..)"),
            Self::Equivalent(equivalence) => f
                .debug_tuple("RoutingPrepare::Equivalent")
                .field(equivalence)
                .finish(),
        }
    }
}

impl RoutingPrepare {
    /// The prepared plan, or a panic describing the equivalence —
    /// for callers/tests that require a fresh build. Prefer
    /// matching on the enum when `Equivalent` is meaningful.
    ///
    /// # Panics
    /// Panics when the result is [`Self::Equivalent`].
    #[must_use]
    #[track_caller]
    pub fn expect_built(self) -> PreparedRouting {
        match self {
            Self::Built(prepared) => *prepared,
            Self::Equivalent(equivalence) => panic!(
                "prepare returned ExecutionEquivalence (plan generation {} covers revision {})",
                equivalence.plan_generation, equivalence.configured_project_revision.0
            ),
        }
    }
}

/// Playback/processor state staged by `prepare` — committed to the
/// engine's live fields only on successful `publish`.
struct StagedBuild {
    /// node → processor for the compile factory.
    pending: BTreeMap<NodeId, Box<dyn GraphProcessor>>,
    /// Host connections for every host-connected chain processor.
    connections: Vec<RetainedConnection>,
    producers: Vec<PrefetchProducer>,
    handles: Vec<PrefetchHandle>,
    seek_nonces: Vec<Arc<AtomicU64>>,
    drain_nonces: Vec<Arc<AtomicU64>>,
    stats: Vec<(NodeContent, Arc<PlaybackStats>)>,
    // Exact verified raw identities of the retained prefetch consumers.
    playback_digests: Vec<String>,
    /// Non-RT boundary handle for this generation's terminal-output event ring.
    nonfinite_boundary: Option<TerminalNonFiniteBoundary>,
    // Held until the actual compiler has certified each strip's timeline.
    strip_controls: Option<StripControlGraph>,
}

/// The clip half of a [`StagedBuild`] — [`RoutingEngine::stage_playbacks`]
/// output before chain processors merge into `pending`/`connections`.
struct StagedPlayback {
    /// Clip node → processor for the compile factory.
    pending: BTreeMap<NodeId, Box<dyn GraphProcessor>>,
    producers: Vec<PrefetchProducer>,
    handles: Vec<PrefetchHandle>,
    seek_nonces: Vec<Arc<AtomicU64>>,
    drain_nonces: Vec<Arc<AtomicU64>>,
    stats: Vec<(NodeContent, Arc<PlaybackStats>)>,
    // Exact verified raw identities of the retained prefetch consumers.
    playback_digests: Vec<String>,
}

/// A published plan awaiting RT-observed activation.
struct PendingActivation {
    key: RoutingBuildKey,
    request_id: RoutingBuildRequestId,
    generation: u64,
    project_revision: ProjectRevision,
    /// Frames processed since publish — activation requires > 0.
    frames: u64,
    progress: ActivationProgress,
}

enum ActivationProgress {
    SincePublish(u64),
    // A split callback can straddle publication. Its global frame count
    // cannot tell us which generation actually completed those frames.
    SplitMaster,
}

/// Activation evidence ledger — the receipt is the honest answer to
/// "how far did the latest build get?".
#[derive(Default)]
struct Ledger {
    receipt: Option<RoutingActivationReceipt>,
    pending: Option<PendingActivation>,
    split_preset: Option<Rc<SplitPreset>>,
    last_good_generation: Option<u64>,
    planned_generation: Option<u64>,
    published_generation: Option<u64>,
    /// Request id of the last successful publish — reused for
    /// reconcile receipts which have no request of their own.
    published_request_id: Option<RoutingBuildRequestId>,
    /// Frames observed at the last activation — kept so the receipt's
    /// `frames_observed` survives the pending slot being cleared.
    observed_frames: u64,
    /// `SharedStatus` counter baselines for `reconcile` drift checks.
    last_stale_events: u64,
    last_stale_commands: u64,
    last_retire_overflows: u64,
    last_plan_retire_overflows: u64,
    /// Host capability generation the last published plan was built
    /// under — `Some` once a publish commits (always paired with
    /// `published_generation`). `reconcile` and the `NoRebuild`
    /// equivalence probe compare it against the live host so
    /// host-side drift surfaces as `CapabilityGeneration` /
    /// `PluginCapabilityChanged` instead of hiding behind the
    /// project fingerprint.
    published_host_capability_generation: Option<u64>,
}

impl Ledger {
    fn preset_status(&self) -> PresetStatus {
        self.split_preset
            .as_ref()
            .map_or(PresetStatus::Ready, |preset| preset.control_status())
    }
}

/// One-use proof of the actual Active receipt before a prospective
/// publication. It is bound to this engine and one candidate request;
/// the ordinary prepare/publish receipts retain their existing meaning
/// unless a caller explicitly revalidates a rejected transaction.
#[derive(Debug)]
pub struct ActivePublicationCheckpoint {
    engine: std::sync::Weak<AtomicU64>,
    candidate: RoutingBuildRequestId,
    generation: u64,
    receipt: RoutingActivationReceipt,
    source_map: RoutingSourceMap,
    planned_generation: Option<u64>,
    host_capability_generation: u64,
    processed_frames: u64,
    cursor: u64,
}

/// One processed block's node-domain call window — the physical
/// frame-series input [`RoutingControlDispatch::observe_block_frames`]
/// needs per successful `rt.process`: the generation whose plan ran the
/// block and the `[call_start_frame, call_start_frame + call_frames)`
/// window in *node cursor* frames.
///
/// This is deliberately a frame series, not an [`ruviform_media_core::EngineFrame`]: plugin
/// scheduler clock epochs are per-node control/scheduler state. They
/// restart through explicit `DeviceRestart` controls without any
/// corresponding graph-wide engine event, so the engine cannot truthfully
/// mint one. `RoutingControlDispatch` owns the restart-aware epoch
/// projection from its per-node transport mirrors and drained receipts.
///
/// The node cursor frame domain is per-generation and attach-anchored —
/// plugin nodes count frames from their own plan's activation (cursor
/// `0` at the first callback under it), which diverges from the engine
/// `cursor`: seeks re-anchor `cursor` while node cursors keep counting,
/// and a generation switch restarts every node's count. Callers must
/// never substitute `cursor()` for `call_start_frame`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObservedBlock {
    /// RT-observed generation that ran the block — the post-`process`
    /// `active_generation` (`0` before any plan activates; no plugin
    /// nodes exist then, so control surfaces reject the window).
    pub generation: u64,
    /// Node-cursor frame the block's callback head started at.
    pub call_start_frame: u64,
    /// Block length in frames (saturated to `u32::MAX`).
    pub call_frames: u32,
}

/// Deterministic semantic-routing playback/activation engine.
pub struct RoutingEngine {
    engine: EngineConfig,
    project_rt: GraphProject,
    compiler: Compiler,
    graph: GraphRuntime,
    rt: Option<RtRuntime>,
    ctx: Option<RtContext>,
    clock: Arc<AtomicU64>,
    callback_clock: Arc<CallbackClock>,
    strip_control_faults: Arc<AtomicU64>,
    strip_control_unqualified_frames: Arc<AtomicU64>,
    strip_control_epoch: Arc<AtomicU64>,
    /// Successful callback frames since engine construction — shared
    /// with a split [`RoutingRt`] so control can observe activation
    /// without owning the callback.
    processed_frames: Arc<AtomicU64>,
    #[cfg(feature = "binding-replay-test")]
    preset_serviced_frames: Arc<AtomicU64>,
    cursor: u64,
    state: DriverState,
    producers: Vec<PrefetchProducer>,
    handles: Vec<PrefetchHandle>,
    seek_nonces: Vec<Arc<AtomicU64>>,
    drain_nonces: Vec<Arc<AtomicU64>>,
    bindings: Vec<PlaybackBinding>,
    stats: Vec<(NodeContent, Arc<PlaybackStats>)>,
    // Exact verified raw identities of the retained prefetch consumers.
    playback_digests: Vec<String>,
    device_in: Option<PortId>,
    /// Published plan's live-input boundary bindings in declaration
    /// order — empty when the build declared no [`SemanticInput`]s.
    inputs: Vec<LiveInputBinding>,
    /// Latest published plan's source map (replaced wholesale per
    /// publish — runtime IDs are generation-scoped, never persisted).
    source_map: Option<RoutingSourceMap>,
    /// Latest published plan's `GraphSpec` — semantic probe points
    /// resolve against it alongside `source_map` (Issue #107).
    published_spec: Option<GraphSpec>,
    /// Semantic probe session (Issue #107): broker + collector +
    /// binding/segment ledgers. The RT `ProbeDeck` lives inside `rt`
    /// and rebinds on every successful `publish`.
    probes: ProbeSession,
    /// Next generation to assign — starts at 1 like the driver, and
    /// is *reserved* at `prepare` so two outstanding prepares can
    /// never share a generation.
    generation: u64,
    instance: RuntimeInstanceId,
    epoch: RuntimeClockEpochRef,
    ledger: Ledger,
    /// Processor provisioning boundary — connects semantic chain
    /// processors to runtime `GraphProcessor`s plus teardown leases.
    /// Replaced wholesale by [`Self::set_processor_host`]; leases
    /// already minted keep their own host handle.
    host: Box<dyn ProcessorHost>,
    /// Generation → retained host connections for every published
    /// plan. A generation's connections drop only when its plan can
    /// no longer be RT-active: displaced pending generations release
    /// at the next publish, and all non-active generations release
    /// once a newer generation is RT-observed.
    connections: BTreeMap<u64, Vec<RetainedConnection>>,
    /// Preparation-time terminal device-output non-finite policy.
    nonfinite_config: TerminalNonFiniteConfig,
    /// Root boundary for this continuous output stream. The first
    /// generation uses this handle directly; later generations branch
    /// from it so counters and output-frame accounting stay continuous.
    nonfinite_root: Option<Arc<TerminalNonFiniteBoundary>>,
    /// Generation-scoped non-RT boundary handles for branched event rings.
    /// Retired branch handles stay until their final ring is drained so
    /// republish cannot silently discard completed diagnostic records.
    nonfinite_events: BTreeMap<u64, TerminalNonFiniteBoundary>,
    /// Branch generations whose processors can no longer write events. Their
    /// rings are final; `drain_non_finite_events` empties and then drops them.
    nonfinite_retired: BTreeSet<u64>,
    /// Node-cursor domain tracking for [`Self::run_observed`]: the
    /// generation the last processed block ran under and the node
    /// frame the next block's callback head starts at. Plugin nodes
    /// count frames per plan activation from cursor `0`, so a block
    /// whose post-process `active_generation` differs from
    /// `observe_gen` is that generation's activation block and its
    /// nodes started at `0`.
    observe_gen: u64,
    observe_head: u64,
}

/// Non-RT routing owner after [`RoutingEngine::split_rt_ownership`].
///
/// This half owns graph publication, playback prefetch producers,
/// activation evidence, processor control vending, probe control and
/// retirement drains. It has no `process` method and cannot touch the
/// callback-owned [`RtRuntime`]. Project, merge, journal and session
/// types remain outside this type; callers supply project snapshots only
/// to prepare/publish/reconcile calls on the non-RT side.
pub struct RoutingControl {
    engine: RoutingEngine,
}

/// Callback-owned RT half after [`RoutingEngine::split_rt_ownership`].
///
/// The public surface is deliberately limited to boundary input,
/// processing and boundary output drain. It owns no Project, merge,
/// journal, session, mutex or blocking-I/O object. Transport clock and
/// processed-frame telemetry are atomics shared with the non-RT control
/// half; ownership of the callback cursor itself stays here.
pub struct RoutingRt {
    rt: RtRuntime,
    ctx: RtContext,
    clock: Arc<AtomicU64>,
    callback_clock: Arc<CallbackClock>,
    strip_control_faults: Arc<AtomicU64>,
    strip_control_unqualified_frames: Arc<AtomicU64>,
    processed_frames: Arc<AtomicU64>,
    cursor: u64,
}

impl RoutingRt {
    /// Writes one boundary input for the next callback — see
    /// [`RtRuntime::input_writer`]. RT-suitable.
    pub fn input_writer(&self, port: PortId, frames: usize) -> Option<RefMut<'_, Slot>> {
        self.rt.input_writer(port, frames)
    }

    /// Processes one callback block. RT-suitable: atomic clock/frame
    /// telemetry only, plus upstream [`RtRuntime::process`].
    ///
    /// # Errors
    /// [`ProcessError`] from the runtime.
    pub fn process(&mut self, frames: usize) -> Result<(), ProcessError> {
        let ticket = self.callback_clock.begin();
        self.clock.store(self.cursor, Ordering::Relaxed);
        let result = self.rt.process(frames, &self.ctx);
        if result.is_ok() && frames > 0 {
            self.processed_frames
                .fetch_add(frames as u64, Ordering::Relaxed);
            self.cursor = self.cursor.saturating_add(frames as u64);
        }
        self.callback_clock.finish(ticket, result.is_ok(), frames);
        result
    }

    /// Count of dynamic strip blocks with unrepresentable or
    /// unqualified time. Affected post-fader samples are silenced.
    #[must_use]
    pub fn strip_control_faults(&self) -> u64 {
        self.strip_control_faults.load(Ordering::Relaxed)
    }

    /// Total uncertified post-fader frames across time-varying strips.
    /// A seek/discontinuity may temporarily refuse dynamic post-fader
    /// output until its own input latency has elapsed. This does not
    /// certify the rest of the graph's old delay history.
    #[must_use]
    pub fn strip_control_unqualified_frames(&self) -> u64 {
        self.strip_control_unqualified_frames
            .load(Ordering::Relaxed)
    }

    /// Reads one boundary output after a callback — see
    /// [`RtRuntime::output_reader`]. RT-suitable.
    pub fn output_reader(&self, port: PortId) -> Option<Ref<'_, Slot>> {
        self.rt.output_reader(port)
    }
}

impl RoutingEngine {
    /// Creates an engine over `engine` geometry bound to one runtime
    /// instance and clock epoch. Requests carrying a different
    /// `runtime_instance`/`device_clock_epoch` are rejected at
    /// `prepare` — a plan can never target the wrong runtime.
    #[must_use]
    pub fn new(
        engine: EngineConfig,
        instance: RuntimeInstanceId,
        epoch: RuntimeClockEpochRef,
    ) -> Self {
        Self::new_inner(engine, instance, epoch, product_terminal_nonfinite_config())
    }

    /// Creates an engine with a caller-selected terminal device-output
    /// non-finite policy fixed before any RT callback starts.
    ///
    /// # Errors
    /// [`TerminalNonFiniteError`] when the replacement or notification
    /// capacity is invalid.
    pub fn new_with_non_finite_output(
        engine: EngineConfig,
        instance: RuntimeInstanceId,
        epoch: RuntimeClockEpochRef,
        nonfinite: TerminalNonFiniteConfig,
    ) -> Result<Self, TerminalNonFiniteError> {
        // The upstream terminal boundary owns config validation. This
        // non-RT probe catches invalid policy configuration at engine
        // construction; geometry is validated again when the typed
        // processor is prepared for a concrete graph generation.
        TerminalNonFiniteBoundary::prepare_output(nonfinite)?;
        Ok(Self::new_inner(engine, instance, epoch, nonfinite))
    }

    fn new_inner(
        engine: EngineConfig,
        instance: RuntimeInstanceId,
        epoch: RuntimeClockEpochRef,
        nonfinite: TerminalNonFiniteConfig,
    ) -> Self {
        let config = CompilerConfig {
            max_frames: engine.block_frames,
            ..CompilerConfig::default()
        };
        let (graph, mut rt) = GraphRuntime::new(&config, 64, 64);
        // Semantic probe deck (Issue #107): chunk sizing follows the
        // engine's process geometry (`chunk_frames >= max_frames`);
        // the control-plane half stays in `ProbeSession`.
        let probe_config = ProbeConfig {
            chunk_frames: engine.block_frames.max(1),
            ..ProbeConfig::default()
        };
        let (probes, deck) = ProbeSession::pair(
            &probe_config,
            u64::try_from(engine.block_frames).unwrap_or(u64::MAX),
            engine.sample_rate,
        );
        rt.set_probe_deck(deck);
        let processed_frames = Arc::new(AtomicU64::new(0));
        Self {
            engine,
            project_rt: GraphProject::new(),
            compiler: Compiler::new(config),
            graph,
            rt: Some(rt),
            ctx: Some(RtContext::mint()),
            clock: Arc::new(AtomicU64::new(0)),
            callback_clock: Arc::default(),
            strip_control_faults: Arc::new(AtomicU64::new(0)),
            strip_control_unqualified_frames: Arc::new(AtomicU64::new(0)),
            strip_control_epoch: Arc::new(AtomicU64::new(0)),
            processed_frames,
            #[cfg(feature = "binding-replay-test")]
            preset_serviced_frames: Arc::default(),
            cursor: 0,
            state: DriverState::Stopped,
            producers: Vec::new(),
            handles: Vec::new(),
            seek_nonces: Vec::new(),
            drain_nonces: Vec::new(),
            bindings: Vec::new(),
            stats: Vec::new(),
            playback_digests: Vec::new(),
            device_in: None,
            inputs: Vec::new(),
            source_map: None,
            published_spec: None,
            probes,
            generation: 1,
            instance,
            epoch,
            ledger: Ledger::default(),
            host: Box::new(StaticProcessorHost::new()),
            connections: BTreeMap::new(),
            nonfinite_config: nonfinite,
            nonfinite_root: None,
            nonfinite_events: BTreeMap::new(),
            nonfinite_retired: BTreeSet::new(),
            observe_gen: 0,
            observe_head: 0,
        }
    }

    /// Replaces the processor host used by *future* `prepare` calls.
    /// Leases already minted keep their own host reference, so
    /// in-flight generations still tear down correctly; only new
    /// connects observe the swap.
    pub fn set_processor_host(&mut self, host: Box<dyn ProcessorHost>) {
        self.host = host;
    }

    /// Lowers, validates and compiles `project`'s semantic routing
    /// into a [`RoutingPrepare::Built`] — nothing is published and no
    /// RT state changes. The returned plan must go through
    /// [`Self::publish`] against the same committed revision.
    ///
    /// **`NoRebuild`:** when the last published plan's
    /// [`RoutingBuildKey`] already matches this request on every
    /// field except `project_revision` (a rename, view-only change
    /// or undo/redo that restored identical graph content), the
    /// compile is skipped entirely — no generation is reserved, no
    /// lowering/host-connect/compile runs and no receipt is
    /// recorded. The result is [`RoutingPrepare::Equivalent`]
    /// carrying [`ExecutionEquivalence`] evidence; the live plan's
    /// `Active`/`Published` state is untouched, so a new revision is
    /// never falsely reported as RT-active. A re-prepare at the
    /// *same* revision always builds — it is the explicit rebuild
    /// path.
    ///
    /// `revision` is the caller-observed committed revision; it must
    /// equal `request.expected_project_revision` — a stale candidate
    /// (e.g. a gesture preview built before commit) is rejected
    /// before any graph work, equivalence included.
    ///
    /// # Errors
    /// [`RoutingFault`] — recorded on the activation receipt; the
    /// previously published plan is untouched.
    pub fn prepare(
        &mut self,
        request: &RoutingCompileRequest,
        project: &Project,
        revision: ProjectRevision,
        deps: RoutingDeps<'_>,
    ) -> Result<RoutingPrepare, RoutingFault> {
        self.prepare_inner(request, project, revision, deps, false)
    }

    fn prepare_inner(
        &mut self,
        request: &RoutingCompileRequest,
        project: &Project,
        revision: ProjectRevision,
        deps: RoutingDeps<'_>,
        retain_playback: bool,
    ) -> Result<RoutingPrepare, RoutingFault> {
        let key = self.checked_key(request, project, revision, &deps)?;
        // Host-side capability pin: captured before any connect so
        // the value describes the provisioning state this build
        // assumes — `connect` consumption is part of the build, not
        // drift (see `ProcessorHost::capability_generation`).
        let host_capability_generation = self.host.capability_generation();

        // NoRebuild equivalence: runs after `checked_key` so stale
        // candidates, wrong epochs and under-budgeted requests are
        // still rejected, and before generation reservation so an
        // equivalent prepare consumes nothing. The declared live
        // inputs participate: they are build inputs outside the
        // project fingerprint, so a changed set must rebuild.
        if let Some(equivalence) = self.equivalence(&key, &deps.inputs) {
            return Ok(RoutingPrepare::Equivalent(equivalence));
        }

        // Reserve the generation up front — a failed prepare leaves a
        // gap, never a duplicate.
        let generation = self.generation;
        self.generation += 1;

        let lowered = lower_semantic_with_inputs(
            project,
            deps.canonical_of,
            &self.engine,
            &key,
            generation,
            &request.resource_budget,
            &deps.inputs,
        )
        .map_err(|e| self.fail(request, &key, e.fault()))?;

        // Skipped playbacks that are not intentional silence fail the
        // build closed — a clip that should play but cannot is never
        // lowered to fake silence. This runs before the clip-count
        // check so the skip's own fault is reported, not masked as a
        // count mismatch.
        if let Some(fault) = skipped_fault(&lowered.skipped) {
            return Err(self.fail(request, &key, fault));
        }

        if deps.clips.len() != lowered.playbacks.len() {
            return Err(self.fail(request, &key, RoutingFault::InvalidRouting));
        }

        let staged = self.stage_build(request, &key, &lowered, project, deps, retain_playback)?;
        if key.build_mode == BuildMode::Offline {
            self.check_offline_capability(request, &key, &lowered, &staged.pending)?;
        }
        self.compile_staged(
            request,
            &key,
            host_capability_generation,
            lowered,
            staged,
            retain_playback,
        )
    }

    /// Compiles the staged build against the validated spec and
    /// packages the result as [`PreparedRouting`] — the second half
    /// of [`Self::prepare`] once lowering and staging succeeded.
    /// Processor-less nodes (clip sources, declared input sources,
    /// the device sink) resolve to [`PrepareOutcome::Boundary`] in
    /// the compile factory; every other node must have staged a
    /// processor during [`Self::stage_build`].
    fn compile_staged(
        &mut self,
        request: &RoutingCompileRequest,
        key: &RoutingBuildKey,
        host_capability_generation: u64,
        lowered: SemanticLowered,
        staged: StagedBuild,
        retain_playback: bool,
    ) -> Result<RoutingPrepare, RoutingFault> {
        let generation = lowered.source_map.generation;
        let StagedBuild {
            mut pending,
            connections,
            producers,
            handles,
            seek_nonces,
            drain_nonces,
            stats,
            playback_digests,
            nonfinite_boundary,
            strip_controls,
        } = staged;

        self.project_rt
            .prepare(lowered.spec.clone())
            .map_err(|e| self.fail(request, key, graph_prepare_fault(&e)))?;
        let Some(published) = self.project_rt.published() else {
            return Err(self.fail(request, key, RoutingFault::InvalidRouting));
        };
        let validated = published.graph();
        let mut factory = |node: &NodeSpec,
                           existing: Option<&InstalledInfo>|
         -> Result<PrepareOutcome, FactoryError> {
            if retain_playback
                && lowered
                    .playbacks
                    .iter()
                    .any(|clip| clip.node_id == node.id())
            {
                return existing
                    .map(|_| PrepareOutcome::Reuse)
                    .ok_or_else(|| FactoryError("missing live clip player".into()));
            }
            pending
                .remove(&node.id())
                .map_or(Ok(PrepareOutcome::Boundary), |proc| {
                    Ok(PrepareOutcome::New(proc))
                })
        };
        let compiled = self
            .compiler
            .compile(
                validated,
                &mut factory,
                self.graph.registry(),
                self.graph.allocator(),
                generation,
            )
            .map_err(|e| self.fail(request, key, compile_fault(&e)))?;
        if let Some(controls) = strip_controls {
            controls
                .bind_compiled_time(&lowered, &compiled.plan)
                .map_err(|_| self.fail(request, key, RoutingFault::UnsupportedFormatOrTimeMap))?;
        }

        let SemanticLowered {
            source_map,
            playbacks,
            inputs,
            device_in,
            skipped: _,
            spec,
            node_roles: _,
            inserts: _,
            nonfinite_output: _,
        } = lowered;
        self.ledger.planned_generation = Some(generation);
        self.record_state(
            Some(request.request_id),
            Some(key.clone()),
            RoutingActivationState::Prepared {
                project_revision: key.project_revision,
                planned_generation: generation,
            },
        );
        Ok(RoutingPrepare::Built(Box::new(PreparedRouting {
            key: key.clone(),
            request_id: request.request_id,
            spec,
            source_map,
            compiled,
            device_in,
            playbacks,
            inputs,
            generation,
            base_generation: self.graph.generation(),
            retain_playback,
            producers,
            handles,
            seek_nonces,
            drain_nonces,
            stats,
            playback_digests,
            connections,
            host_capability_generation,
            nonfinite_boundary,
        })))
    }

    /// The `NoRebuild` probe: `Some(ExecutionEquivalence)` when the
    /// last published plan's build key matches `key` on every field
    /// except `project_revision` — and the revisions actually
    /// differ. A same-revision re-prepare is *not* equivalent: it is
    /// the explicit rebuild path. Pending published-but-not-yet-
    /// active plans count as live evidence — their key is what RT
    /// will run once observed.
    ///
    /// Host-side capability drift also defeats equivalence: the live
    /// plan's attach/catalog/factory evidence no longer matches what
    /// a rebuild would provision, so the prepare must build fresh
    /// rather than skip onto stale capability evidence.
    fn equivalence(
        &self,
        key: &RoutingBuildKey,
        inputs: &[SemanticInput],
    ) -> Option<ExecutionEquivalence> {
        let source_map = self.source_map.as_ref()?;
        // Declared live inputs are build inputs outside the project
        // fingerprint — the published bindings' strips must match the
        // requested declaration exactly or the plan's boundary ports
        // no longer correspond to the feeds the caller will drive.
        let inputs_match = inputs.len() == self.inputs.len()
            && inputs
                .iter()
                .zip(&self.inputs)
                .all(|(spec, binding)| spec.strip == binding.strip);
        if !inputs_match || self.ledger.preset_status() != PresetStatus::Ready {
            return None;
        }
        let live = &source_map.build_key;
        let host_current = self.ledger.published_host_capability_generation
            == Some(self.host.capability_generation());
        (live.project_revision != key.project_revision && live.semantic_eq(key) && host_current)
            .then(|| ExecutionEquivalence {
                configured_project_revision: key.project_revision,
                active_built_from_revision: live.project_revision,
                matching_semantic_build_key: live.clone(),
                plan_generation: source_map.generation,
            })
    }

    /// Builds the [`RoutingBuildKey`] for `project@revision` and
    /// rejects stale/misdirected requests before any graph work:
    /// expected-revision drift is `StaleProjectSnapshot`, a foreign
    /// runtime instance/epoch is `DeviceEpochChanged`, and an
    /// under-budgeted request is `CompileResourceExceeded`.
    fn checked_key(
        &mut self,
        request: &RoutingCompileRequest,
        project: &Project,
        revision: ProjectRevision,
        deps: &RoutingDeps<'_>,
    ) -> Result<RoutingBuildKey, RoutingFault> {
        let key = RoutingBuildKey {
            project_id: project.project_id,
            project_revision: revision,
            routing_fingerprint: routing_fingerprint(project),
            capability_generation: port_capability_generation(project),
            engine_config_generation: deps.engine_config_generation,
            source_format_generation: deps.source_format_generation,
            lowering_policy_version: LOWERING_POLICY_VERSION,
            build_mode: request.mode,
            device_clock_epoch: request.device_clock_epoch,
            runtime_instance: request.runtime_instance,
        };
        if request.expected_project_revision != revision {
            return Err(self.fail(request, &key, RoutingFault::StaleProjectSnapshot));
        }
        if request.runtime_instance != self.instance || request.device_clock_epoch != self.epoch {
            return Err(self.fail(request, &key, RoutingFault::DeviceEpochChanged));
        }
        if self.engine.block_frames > request.resource_budget.max_frames {
            return Err(self.fail(request, &key, RoutingFault::CompileResourceExceeded));
        }
        Ok(key)
    }

    /// Offline builds require every host-connected chain processor
    /// that actually enters the graph to report
    /// [`OfflineRenderSupport::Verified`] — `Unknown`/`Declared` are
    /// never treated as verified exact offline support. Instances
    /// absent from `pending` are left to the compile factory, which
    /// reports `PluginUnavailable`.
    fn check_offline_capability(
        &mut self,
        request: &RoutingCompileRequest,
        key: &RoutingBuildKey,
        lowered: &SemanticLowered,
        pending: &BTreeMap<NodeId, Box<dyn GraphProcessor>>,
    ) -> Result<(), RoutingFault> {
        for (node, role) in &lowered.node_roles {
            if let SemanticNodeRole::ChainProcessor { .. } = role
                && let Some(instance) = pending.get(node)
                && instance.offline_support() != OfflineRenderSupport::Verified
            {
                return Err(self.fail(request, key, RoutingFault::OfflineCapabilityMismatch));
            }
        }
        Ok(())
    }

    fn prepare_strip_controls(
        &mut self,
        request: &RoutingCompileRequest,
        key: &RoutingBuildKey,
        lowered: &SemanticLowered,
        project: &Project,
    ) -> Result<Option<StripControlGraph>, RoutingFault> {
        let live_master = project
            .routing
            .buses
            .get(&project.routing.master)
            .filter(|_| {
                key.build_mode == synvelis_project::BuildMode::Realtime
                    && lowered
                        .spec
                        .connections()
                        .iter()
                        .all(|edge| edge.delay() == ruviform_graph::EdgeDelay::Zero)
            })
            .map(|bus| bus.strip);
        StripControlGraph::prepare_inner(
            project,
            self.engine,
            lowered.node_roles.values().filter_map(|role| match role {
                SemanticNodeRole::StripFader { strip, .. } => Some(*strip),
                _ => None,
            }),
            Arc::clone(&self.strip_control_faults),
            live_master,
        )
        .map(|controls| {
            controls.map(|graph| {
                graph.with_live_timing(
                    Arc::clone(&self.strip_control_epoch),
                    Arc::clone(&self.strip_control_unqualified_frames),
                )
            })
        })
        .map_err(|_| self.fail(request, key, RoutingFault::UnsupportedFormatOrTimeMap))
    }

    fn check_strip_control_clock(
        &mut self,
        request: &RoutingCompileRequest,
        key: &RoutingBuildKey,
        lowered: &SemanticLowered,
        strip_controls: Option<&StripControlGraph>,
    ) -> Result<(), RoutingFault> {
        // Explicit-delay/feedback graphs have not established one signal
        // time per strip. Ordinary feedforward PDC is bound only after the
        // actual compiler fixes each schedule entry.
        if strip_controls.is_some()
            && lowered
                .spec
                .connections()
                .iter()
                .any(|edge| edge.delay() != ruviform_graph::EdgeDelay::Zero)
        {
            return Err(self.fail(request, key, RoutingFault::UnsupportedFormatOrTimeMap));
        }
        Ok(())
    }

    fn stage_nonfinite_boundary(
        &mut self,
        request: &RoutingCompileRequest,
        key: &RoutingBuildKey,
        lowered: &SemanticLowered,
        port_format: AudioFormat,
        pending: &mut BTreeMap<NodeId, Box<dyn GraphProcessor>>,
    ) -> Result<Option<TerminalNonFiniteBoundary>, RoutingFault> {
        let mut nonfinite_boundary = None;
        if let Some(binding) = lowered.nonfinite_output {
            let channels = usize::try_from(port_format.layout.channels())
                .map_err(|_| self.fail(request, key, RoutingFault::InvalidRouting))?;
            let prepared = match self.nonfinite_root.as_ref() {
                Some(root) => root.prepare_processor_branch(
                    self.nonfinite_config,
                    channels,
                    self.engine.block_frames,
                ),
                None => TerminalNonFiniteBoundary::prepare_processor(
                    self.nonfinite_config,
                    channels,
                    self.engine.block_frames,
                ),
            };
            let (boundary, processor) =
                prepared.map_err(|_| self.fail(request, key, RoutingFault::InvalidRouting))?;
            if self.nonfinite_root.is_none() {
                self.nonfinite_root = Some(Arc::new(boundary));
            } else {
                nonfinite_boundary = Some(boundary);
            }
            pending.insert(binding.node_id, Box::new(processor));
        }
        Ok(nonfinite_boundary)
    }

    /// Stages clip players, role-driven stages and host-connected
    /// chain processors for the compile factory. Each
    /// [`SemanticNodeRole::ChainProcessor`] goes through
    /// [`ProcessorHost::connect`]; a connect failure fails the whole
    /// build closed (`fault()` mapping) and every lease minted so far
    /// drops — running its teardown — before the error propagates.
    fn stage_build(
        &mut self,
        request: &RoutingCompileRequest,
        key: &RoutingBuildKey,
        lowered: &SemanticLowered,
        project: &Project,
        deps: RoutingDeps<'_>,
        retain_playback: bool,
    ) -> Result<StagedBuild, RoutingFault> {
        let generation = lowered.source_map.generation;
        let clip_gains = ClipGainGraph::prepare(
            project,
            self.engine,
            &lowered.playbacks,
            Arc::new(AtomicU64::new(0)),
        )
        .map_err(|_| self.fail(request, key, RoutingFault::UnsupportedFormatOrTimeMap))?;
        let staged = self.stage_playbacks(
            request,
            key,
            &lowered.playbacks,
            deps.clips,
            clip_gains.as_ref(),
        )?;
        let mut pending = staged.pending;
        let mut connections: Vec<RetainedConnection> = Vec::new();

        let port_format = engine_format(&self.engine);
        let max_frames = u32::try_from(self.engine.block_frames)
            .map_err(|_| self.fail(request, key, RoutingFault::InvalidRouting))?;
        let strip_controls = self.prepare_strip_controls(request, key, lowered, project)?;
        for (node, role) in &lowered.node_roles {
            match role {
                SemanticNodeRole::Playback(_) => {}
                SemanticNodeRole::StripFader { strip, gains } => {
                    let mut processor = StripProcessor::live(
                        *gains,
                        strip_controls.as_ref(),
                        *strip,
                        Arc::clone(&self.clock),
                    );
                    processor.master_cursor =
                        MasterCursor::for_strip(&self.callback_clock, project, *strip, generation);
                    pending.insert(*node, Box::new(processor));
                }
                SemanticNodeRole::SendGain { gain, .. } => {
                    pending.insert(*node, Box::new(GainProcessor::new(*gain)));
                }
                SemanticNodeRole::ChainProcessor { processor } => {
                    let Some(semantic) = project.routing.processors.get(processor) else {
                        return Err(self.fail(request, key, RoutingFault::InvalidRouting));
                    };
                    let mut ports = Vec::with_capacity(semantic.port_ids.len());
                    for port_id in &semantic.port_ids {
                        let Some(port) = project.routing.ports.get(port_id) else {
                            return Err(self.fail(request, key, RoutingFault::InvalidRouting));
                        };
                        ports.push(port.clone());
                    }
                    let connect_request = ProcessorConnectRequest {
                        processor: semantic.clone(),
                        ports,
                        mode: request.mode,
                        generation,
                        node: *node,
                        port_format,
                        max_frames,
                    };
                    // TIM-03: resolve the boundary spec before connect —
                    // the same inputs `connect` projects onto
                    // `AttachConfig::{policy, budget}`, carried to the
                    // vended control so downstream sessions open with
                    // the attach-time policy.
                    let boundary = self.host.boundary_attach(&connect_request);
                    let state = project
                        .plugin_instances
                        .instances
                        .get(processor)
                        .and_then(|owner| owner.authored_state.as_ref());
                    let connection = if retain_playback {
                        self.connect_split_preset(connect_request, state)
                    } else {
                        self.host
                            .connect_with_preset_state(connect_request, state)
                            .map_err(crate::ProcessorConnectError::fault)
                    }
                    .map_err(|fault| self.fail(request, key, fault))?;
                    Self::retain_connection(
                        &mut pending,
                        &mut connections,
                        semantic.id,
                        *node,
                        connection,
                        Self::connect_plugin_identity(&semantic.binding),
                        boundary,
                    );
                }
            }
        }
        self.check_strip_control_clock(request, key, lowered, strip_controls.as_ref())?;
        let nonfinite_boundary =
            self.stage_nonfinite_boundary(request, key, lowered, port_format, &mut pending)?;
        Ok(StagedBuild {
            pending,
            connections,
            producers: staged.producers,
            handles: staged.handles,
            seek_nonces: staged.seek_nonces,
            drain_nonces: staged.drain_nonces,
            stats: staged.stats,
            playback_digests: staged.playback_digests,
            nonfinite_boundary,
            strip_controls,
        })
    }

    /// Stages one [`ClipPlayer`] per playback binding — the clip half
    /// of [`Self::stage_build`]. `clips` must yield one
    /// [`PreparedClip`] per binding, in order; a shortfall is
    /// `InvalidRouting` (same contract the inline loop enforced).
    fn stage_playbacks(
        &mut self,
        request: &RoutingCompileRequest,
        key: &RoutingBuildKey,
        playbacks: &[PlaybackBinding],
        clips: Vec<PreparedClip>,
        clip_gains: Option<&ClipGainGraph>,
    ) -> Result<StagedPlayback, RoutingFault> {
        let mut staged = StagedPlayback {
            pending: BTreeMap::new(),
            producers: Vec::with_capacity(playbacks.len()),
            handles: Vec::with_capacity(playbacks.len()),
            seek_nonces: Vec::with_capacity(playbacks.len()),
            drain_nonces: Vec::with_capacity(playbacks.len()),
            stats: Vec::with_capacity(playbacks.len()),
            playback_digests: Vec::with_capacity(playbacks.len()),
        };
        let mut clips = clips.into_iter();
        for binding in playbacks {
            let Some(mut clip) = clips.next() else {
                return Err(self.fail(request, key, RoutingFault::InvalidRouting));
            };
            let loop_pcm = crate::loop_audio::LoopPcm::for_binding(binding, &mut clip)
                .map_err(|_| self.fail(request, key, RoutingFault::BadSourceMap))?;
            let stat = Arc::new(PlaybackStats::default());
            let nonce = Arc::new(AtomicU64::new(0));
            let drain = Arc::new(AtomicU64::new(0));
            staged.pending.insert(
                binding.node_id,
                Box::new(
                    ClipPlayer::new(
                        clip.consumer,
                        binding.window,
                        binding.fade,
                        ClipSync {
                            clock: Arc::clone(&self.clock),
                            pending_seek: Arc::clone(&nonce),
                            drain: Arc::clone(&drain),
                        },
                        Arc::clone(&stat),
                        self.engine.block_frames,
                        clip.canonical.layout.channels() as usize,
                    )
                    .with_loop(loop_pcm)
                    .with_clip_gain(clip_gains.and_then(|graph| graph.stage(binding.content))),
                ),
            );
            staged.stats.push((binding.content, stat));
            staged.playback_digests.push(clip.digest);
            if binding.loop_window.is_none()
                && clip
                    .handle
                    .seek(SourceFrame(binding.window.source_start))
                    .is_ok()
            {
                nonce.fetch_add(1, Ordering::Relaxed);
            }
            staged.producers.push(clip.producer);
            staged.handles.push(clip.handle);
            staged.seek_nonces.push(nonce);
            staged.drain_nonces.push(drain);
        }
        Ok(staged)
    }

    /// The authored plugin identity captured at connect time —
    /// `Some` only for [`ProcessorBinding::Resolved`]. This is the
    /// instance's own evidence (what it was actually instantiated
    /// as), deliberately distinct from the live project's current
    /// binding claim (PC-C4-02).
    fn connect_plugin_identity(binding: &ProcessorBinding) -> Option<PluginRef> {
        match binding {
            ProcessorBinding::Resolved(plugin) => Some(plugin.clone()),
            ProcessorBinding::Unresolved { .. } => None,
        }
    }

    /// Splits a successful host connect into its RT half (the graph
    /// processor) and its generation-retained non-RT halves (lease +
    /// optional plugin control).
    fn retain_connection(
        pending: &mut BTreeMap<NodeId, Box<dyn GraphProcessor>>,
        connections: &mut Vec<RetainedConnection>,
        processor: ProcessorId,
        node: NodeId,
        connection: ProcessorConnection,
        plugin: Option<PluginRef>,
        boundary: Option<BoundarySessionSpec>,
    ) {
        let attachment = connection.control.as_ref().and_then(|control| {
            Some((
                Arc::downgrade(control.status()),
                control.endpoint_detach_token()?,
            ))
        });
        pending.insert(node, connection.processor);
        connections.push(RetainedConnection {
            processor,
            node,
            lease: Rc::new(connection.lease),
            attachment,
            control: connection.control,
            state_handle: connection.state_handle,
            plugin,
            boundary,
        });
    }

    /// Publishes a [`PreparedRouting`] after re-validating it against
    /// the live project: the committed revision must still equal the
    /// prepared key's, the semantic fingerprint must not have drifted
    /// (`SpeculativeMismatch`), neither capability generation may
    /// have moved — the project-side sum inside the key nor the
    /// [`ProcessorHost::capability_generation`] pinned at `prepare`
    /// (`PluginCapabilityChanged`) — the prepared bundle must be
    /// internally coherent (`BadSourceMap`), and its generation must
    /// be newer than the last published plan (`Superseded`). On
    /// success the staged playback state commits and the receipt
    /// moves to `Published` — non-RT evidence only; `Active` still
    /// requires RT observation.
    ///
    /// # Errors
    /// [`RoutingFault::StaleProjectSnapshot`] /
    /// [`RoutingFault::SpeculativeMismatch`] /
    /// [`RoutingFault::PluginCapabilityChanged`] /
    /// [`RoutingFault::BadSourceMap`] /
    /// [`RoutingFault::Superseded`] when the live snapshot moved or
    /// the plan is stale, [`RoutingFault::PublishQueueFull`] when the
    /// runtime command channel cannot hold the plan delta. Every
    /// failure leaves the last-good plan live.
    pub fn publish(
        &mut self,
        prepared: PreparedRouting,
        project: &Project,
        revision: ProjectRevision,
    ) -> Result<RoutingActivationReceipt, RoutingFault> {
        self.publish_using(prepared, project, revision, |graph, compiled| {
            graph
                .publish(compiled)
                .map_err(RoutingPrecommitError::<core::convert::Infallible>::Activation)
        })
        .map_err(|error| match error {
            RoutingPrecommitError::Routing(fault) => fault,
            RoutingPrecommitError::Activation(error) => publication_fault(&error),
            RoutingPrecommitError::Precommit(never) => match never {},
        })
    }

    /// Pin the *already-observed* old Active authority before staging
    /// one prospective candidate on the attached manual, stopped engine.
    /// Nothing is restored or recorded by this observation. A failed
    /// candidate normally records its own milestone/fault; its caller may
    /// use the returned one-use token to revalidate the old authority.
    #[must_use]
    pub fn checkpoint_active_publication(
        &self,
        expected_generation: u64,
        candidate: RoutingBuildRequestId,
    ) -> Option<ActivePublicationCheckpoint> {
        let receipt = self.ledger.receipt.as_ref()?;
        let source_map = self.source_map.as_ref()?;
        let host_capability_generation = self.ledger.published_host_capability_generation?;
        if !matches!(
            receipt.state,
            RoutingActivationState::Active { generation, project_revision, epoch }
                if generation == expected_generation
                    && project_revision == source_map.project_revision
                    && epoch == self.epoch
        ) || receipt.build_key.as_ref() != Some(&source_map.build_key)
            || receipt.request_id != self.ledger.published_request_id
            || receipt.request_id == Some(candidate)
            || receipt.planned_generation != self.ledger.planned_generation
            || receipt.published_generation != Some(expected_generation)
            || receipt.observed_active_generation != Some(expected_generation)
            || receipt.last_good_generation != Some(expected_generation)
            || receipt.frames_observed != self.ledger.observed_frames
            || receipt.fault.is_some()
            || receipt.frames_observed == 0
            || !self.matches_active_publication(expected_generation, host_capability_generation)
        {
            return None;
        }
        Some(ActivePublicationCheckpoint {
            engine: Arc::downgrade(&self.clock),
            candidate,
            generation: expected_generation,
            receipt: receipt.clone(),
            source_map: source_map.clone(),
            planned_generation: self.ledger.planned_generation,
            host_capability_generation,
            processed_frames: self.processed_frames.load(Ordering::Relaxed),
            cursor: self.cursor,
        })
    }

    /// Restore only the old authority receipt and its planned-generation
    /// ledger after an explicitly rejected prospective transaction.
    ///
    /// The original typed candidate rejection belongs to the caller.
    /// This never rewinds attempt/generation allocation, recreates a plan,
    /// restores old project data, or conceals a successful new publication.
    /// A live runtime/host/canonical-source discrepancy leaves authority
    /// unverified and returns false instead of reinstating a stale receipt.
    #[must_use]
    pub fn restore_active_publication(
        &mut self,
        checkpoint: ActivePublicationCheckpoint,
        current: &Project,
        revision: ProjectRevision,
        engine_config_generation: u64,
        source_format_generation: u64,
    ) -> bool {
        let candidate_only = self.ledger.receipt.as_ref().is_some_and(|receipt| {
            *receipt == checkpoint.receipt
                || (receipt.request_id == Some(checkpoint.candidate)
                    && matches!(
                        receipt.state,
                        RoutingActivationState::Prepared { .. }
                            | RoutingActivationState::Failed { .. }
                            | RoutingActivationState::Blocked { .. }
                    ))
        });
        if !candidate_only || !self.matches_checkpoint(&checkpoint) {
            return false;
        }
        let report = self.reconcile(
            current,
            revision,
            engine_config_generation,
            source_format_generation,
        );
        if !report.mismatches.is_empty() || !self.matches_checkpoint(&checkpoint) {
            return false;
        }
        self.ledger.planned_generation = checkpoint.planned_generation;
        self.ledger.receipt = Some(checkpoint.receipt);
        true
    }

    pub(crate) fn owns_stopped_rt(&self) -> bool {
        self.rt.is_some() && self.state == DriverState::Stopped
    }

    fn matches_active_publication(&self, generation: u64, host_generation: u64) -> bool {
        self.owns_stopped_rt() && self.matches_published_generation(generation, host_generation)
    }

    fn matches_published_generation(&self, generation: u64, host_generation: u64) -> bool {
        generation != 0
            && self.graph.generation() == generation
            && self.graph.published_plan().generation == generation
            && self.rt_status().active_generation == generation
            && self.ledger.pending.is_none()
            && self.ledger.published_generation == Some(generation)
            && self.ledger.last_good_generation == Some(generation)
            && self.ledger.preset_status() == PresetStatus::Ready
            && self.ledger.published_host_capability_generation == Some(host_generation)
            && self.host.capability_generation() == host_generation
            && self
                .source_map
                .as_ref()
                .is_some_and(|map| map.generation == generation)
    }

    fn matches_checkpoint(&self, checkpoint: &ActivePublicationCheckpoint) -> bool {
        self.matches_active_publication(
            checkpoint.generation,
            checkpoint.host_capability_generation,
        ) && checkpoint.engine.ptr_eq(&Arc::downgrade(&self.clock))
            && self.cursor == checkpoint.cursor
            && self.source_map.as_ref() == Some(&checkpoint.source_map)
            && self.ledger.published_request_id == checkpoint.receipt.request_id
            && self.ledger.observed_frames == checkpoint.receipt.frames_observed
            && self.processed_frames.load(Ordering::Relaxed) == checkpoint.processed_frames
    }

    /// Publishes a prospective snapshot only after an external non-RT
    /// precommit succeeds, through Ruviform's complete-batch reservation.
    ///
    /// The current published generation must still equal the caller's pin
    /// and the registry generation used at compile. The SDK additionally
    /// proves that the prior generation is RT-active and admits the whole
    /// delta before calling `precommit`. Candidate errors preserve the old
    /// source map, processor leases, prefetch and published/active generation.
    /// `project` is the prepared prospective image; the closure must
    /// independently recheck and commit its external history or reject
    /// without changing it. Successful return is only Published evidence.
    ///
    /// # Errors
    /// [`RoutingPrecommitError`] preserves typed routing validation, SDK
    /// admission failure and the caller's exact commit error separately.
    pub fn publish_with_precommit<E>(
        &mut self,
        prepared: PreparedRouting,
        project: &Project,
        revision: ProjectRevision,
        expected_previous_generation: u64,
        precommit: impl FnOnce() -> Result<(), E>,
    ) -> Result<RoutingActivationReceipt, RoutingPrecommitError<E>> {
        if self.graph.generation() != expected_previous_generation
            || prepared.base_generation != expected_previous_generation
        {
            return Err(RoutingPrecommitError::Routing(self.blocked(
                prepared.request_id,
                &prepared.key,
                RoutingFault::Superseded,
            )));
        }
        self.publish_using(prepared, project, revision, |graph, compiled| {
            graph
                .publish_with_precommit(compiled, precommit)
                .map_err(|error| match error {
                    PrecommitPublishError::Activation(error) => {
                        RoutingPrecommitError::Activation(error)
                    }
                    PrecommitPublishError::Precommit(error) => {
                        RoutingPrecommitError::Precommit(error)
                    }
                    _ => RoutingPrecommitError::Routing(RoutingFault::InvalidRouting),
                })
        })
    }

    #[expect(clippy::too_many_lines)] // validate, publish and install one coherent generation ledger
    fn publish_using<E>(
        &mut self,
        prepared: PreparedRouting,
        project: &Project,
        revision: ProjectRevision,
        publish: impl FnOnce(&mut GraphRuntime, CompiledPlan) -> Result<(), RoutingPrecommitError<E>>,
    ) -> Result<RoutingActivationReceipt, RoutingPrecommitError<E>> {
        let request_id = prepared.request_id;
        let key = prepared.key.clone();
        if key.project_revision != revision || project.project_id != key.project_id {
            return Err(RoutingPrecommitError::Routing(self.blocked(
                request_id,
                &key,
                RoutingFault::StaleProjectSnapshot,
            )));
        }
        if routing_fingerprint(project) != key.routing_fingerprint {
            return Err(RoutingPrecommitError::Routing(self.blocked(
                request_id,
                &key,
                RoutingFault::SpeculativeMismatch,
            )));
        }
        // Capability drift has two halves: the project-side port /
        // processor capability sum inside the build key, and the
        // host-side generation pinned at `prepare` — boundary
        // declarations, parameter catalogs and factory/route
        // registrations the project fingerprint cannot see. Either
        // moving rejects the publish before the plan reaches the
        // runtime.
        if port_capability_generation(project) != key.capability_generation
            || prepared.host_capability_generation != self.host.capability_generation()
        {
            return Err(RoutingPrecommitError::Routing(self.blocked(
                request_id,
                &key,
                RoutingFault::PluginCapabilityChanged,
            )));
        }

        let generation = prepared.compiled.plan.generation;
        // The prepared bundle is caller-constructed — its source map,
        // build key and generation counters must agree before the
        // plan is allowed near the runtime.
        if prepared.generation != generation
            || prepared.source_map.generation != generation
            || prepared.source_map.build_key != key
            || prepared.source_map.project_id != key.project_id
            || prepared.source_map.project_revision != key.project_revision
        {
            return Err(RoutingPrecommitError::Routing(self.blocked(
                request_id,
                &key,
                RoutingFault::BadSourceMap,
            )));
        }
        // Generations are monotonic: a plan that is not newer than the
        // last published one is superseded — it must never displace
        // the newer plan or rewind the generation counter.
        if generation <= self.graph.published_plan().generation {
            return Err(RoutingPrecommitError::Routing(self.blocked(
                request_id,
                &key,
                RoutingFault::Superseded,
            )));
        }

        if prepared.retain_playback && self.graph.writer_retire_overflows() != 0 {
            return Err(RoutingPrecommitError::Routing(RoutingFault::RetireOverflow));
        }
        let nonfinite_boundary = prepared.nonfinite_boundary;
        match publish(&mut self.graph, prepared.compiled) {
            Ok(()) => {
                if !prepared.retain_playback {
                    self.bindings = prepared.playbacks;
                    self.stats = prepared.stats;
                    self.playback_digests = prepared.playback_digests;
                    self.producers = prepared.producers;
                    self.handles = prepared.handles;
                    self.seek_nonces = prepared.seek_nonces;
                    self.drain_nonces = prepared.drain_nonces;
                }
                self.device_in = Some(prepared.device_in);
                self.inputs = prepared.inputs;
                // Semantic probes (Issue #107): semantic re-resolution
                // + staged generation-scoped rebind of every installed
                // probe against the just-published plan — the
                // `RebindReceipt` is requested/enqueued evidence only;
                // RT confirmation arrives via `probe_drain`.
                // `StopAtBoundary` policy (broker default) cuts
                // captures at the generation boundary — never silently
                // continued — and a full command channel leaves
                // bindings on their previous generation (RT emits
                // `Unbound` → `StaleGeneration`) without failing
                // publish.
                let spec = prepared.spec;
                self.source_map = Some(prepared.source_map);
                if let Some(map) = self.source_map.as_ref() {
                    let _ = self.probes.on_publish(&self.graph, &spec, project, map);
                }
                self.published_spec = Some(spec);
                self.connections.insert(generation, prepared.connections);
                // The new plan displaces every generation that is
                // neither RT-active nor this one — a displaced
                // pending generation can never activate, so its
                // plugin instances tear down now. The still-active
                // generation's leases stay until RT observes the
                // swap (or a later publish displaces it too).
                let active = if prepared.retain_playback {
                    // RT can have switched already, before completing a block.
                    // Keep the predecessor lease until observe_activation.
                    prepared.base_generation
                } else {
                    self.graph.status().snapshot().active_generation
                };
                self.connections
                    .retain(|g, _| *g == generation || *g == active);
                for retired in self
                    .nonfinite_events
                    .keys()
                    .filter(|g| **g != generation && **g != active)
                    .copied()
                    .collect::<Vec<_>>()
                {
                    self.nonfinite_retired.insert(retired);
                }
                if let Some(boundary) = nonfinite_boundary {
                    self.nonfinite_retired.remove(&generation);
                    self.nonfinite_events.insert(generation, boundary);
                }
                self.ledger.published_generation = Some(generation);
                self.ledger.published_request_id = Some(request_id);
                self.ledger.split_preset = None;
                // The publish gate already proved this equals the
                // live host generation — pin it so `reconcile` and
                // the `NoRebuild` probe detect later host drift.
                self.ledger.published_host_capability_generation =
                    Some(prepared.host_capability_generation);
                self.ledger.pending = Some(PendingActivation {
                    key: key.clone(),
                    request_id,
                    generation,
                    project_revision: revision,
                    frames: 0,
                    progress: if prepared.retain_playback {
                        ActivationProgress::SplitMaster
                    } else {
                        ActivationProgress::SincePublish(
                            self.processed_frames.load(Ordering::Relaxed),
                        )
                    },
                });
                Ok(self.record_state(
                    Some(request_id),
                    Some(key),
                    RoutingActivationState::Published {
                        project_revision: revision,
                        generation,
                    },
                ))
            }
            Err(error) => {
                let fault = match &error {
                    RoutingPrecommitError::Routing(fault) => *fault,
                    RoutingPrecommitError::Activation(error) => publication_fault(error),
                    RoutingPrecommitError::Precommit(_) => RoutingFault::PrecommitRejected,
                };
                self.fail_receipt(
                    Some(request_id),
                    &key,
                    RoutingActivationState::Failed {
                        fault,
                        last_good_generation: self.ledger.last_good_generation,
                    },
                    fault,
                );
                Err(error)
            }
        }
    }

    /// Reconciles the last published plan against the live committed
    /// snapshot, the live host capability generation and the RT
    /// status counters. Every drift aspect is reported in
    /// [`RoutingReconcileReport::mismatches`]; when any exists, the
    /// highest-precedence one is recorded on the activation receipt
    /// as `Blocked` while the last-good plan stays live. A clean
    /// reconcile leaves the receipt untouched.
    ///
    /// This is the pre-publish/pre-retry gate: it detects stale CAS,
    /// semantic/capability/format/epoch drift (capability covers the
    /// project-side sum *and* the host-side generation pinned at
    /// publish), source-map identity corruption, RT counter
    /// regressions and overdue activations — so a speculative plan
    /// with zero publishes can never slip past a changed live state.
    ///
    /// Fault precedence (first match wins): `BadSourceMap` →
    /// `StaleProjectSnapshot` → `SpeculativeMismatch` →
    /// `PluginCapabilityChanged` → `UnsupportedFormatOrTimeMap` →
    /// `DeviceEpochChanged` → `RetireOverflow` → `EventStale` →
    /// `ActivationNotObserved`.
    #[must_use]
    pub fn reconcile(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        engine_config_generation: u64,
        source_format_generation: u64,
    ) -> RoutingReconcileReport {
        let Some(source_map) = self.source_map.clone() else {
            return RoutingReconcileReport {
                plan_key: None,
                mismatches: Vec::new(),
                fault: None,
            };
        };
        let key = source_map.build_key.clone();
        let mut mismatches = Vec::new();

        // Source-map / plan identity coherence.
        if project.project_id != key.project_id
            || source_map.project_id != key.project_id
            || source_map.project_revision != key.project_revision
            || self.ledger.published_generation != Some(source_map.generation)
        {
            mismatches.push(RoutingReconcileMismatch::SourceMapIdentity);
        }
        // Committed-snapshot CAS and semantic drift. A revision-only
        // advance is *not* drift when the live semantic content still
        // matches the published key — the `NoRebuild` path leaves the
        // plan covering the newer revision without a rebuild, and a
        // rename must not surface as `StaleProjectSnapshot`.
        if key.project_revision != revision
            && !self.revision_covered(
                &key,
                project,
                revision,
                engine_config_generation,
                source_format_generation,
            )
        {
            mismatches.push(RoutingReconcileMismatch::ProjectRevision);
        }
        if routing_fingerprint(project) != key.routing_fingerprint {
            mismatches.push(RoutingReconcileMismatch::RoutingFingerprint);
        }
        // Capability drift: the project-side sum inside the build
        // key plus the host-side generation the published plan was
        // built under — host registrations the project fingerprint
        // cannot see.
        if port_capability_generation(project) != key.capability_generation
            || self.ledger.published_host_capability_generation
                != Some(self.host.capability_generation())
        {
            mismatches.push(RoutingReconcileMismatch::CapabilityGeneration);
        }
        if engine_config_generation != key.engine_config_generation {
            mismatches.push(RoutingReconcileMismatch::EngineConfigGeneration);
        }
        if source_format_generation != key.source_format_generation {
            mismatches.push(RoutingReconcileMismatch::SourceFormatGeneration);
        }
        if self.epoch != key.device_clock_epoch || self.instance != key.runtime_instance {
            mismatches.push(RoutingReconcileMismatch::DeviceEpoch);
        }

        // RT counters — baselines advance on every reconcile so only
        // new discards/overflows are reported.
        let snap = self.rt_status();
        let retire_advanced = snap.retire_overflows > self.ledger.last_retire_overflows
            || snap.plan_retire_overflows > self.ledger.last_plan_retire_overflows;
        let stale_advanced = snap.stale_events > self.ledger.last_stale_events
            || snap.stale_commands > self.ledger.last_stale_commands;
        if retire_advanced || stale_advanced {
            mismatches.push(RoutingReconcileMismatch::RuntimeCounters);
        }
        self.ledger.last_stale_events = snap.stale_events;
        self.ledger.last_stale_commands = snap.stale_commands;
        self.ledger.last_retire_overflows = snap.retire_overflows;
        self.ledger.last_plan_retire_overflows = snap.plan_retire_overflows;

        // Pending activation: frames were processed but the published
        // generation was never observed — activation is overdue.
        // `frames == 0` is transient (published, not yet run) and is
        // never a fault.
        let pending_overdue = self
            .ledger
            .pending
            .as_ref()
            .is_some_and(|p| p.frames > 0 && snap.active_generation != p.generation);
        if pending_overdue {
            mismatches.push(RoutingReconcileMismatch::PendingActivation);
        }

        // Mismatches are pushed in precedence order — the first one
        // determines the receipt fault.
        let mut fault = mismatches
            .iter()
            .map(|mismatch| Self::fault_for(*mismatch, retire_advanced))
            .next();
        if let Some(fault) = fault {
            self.record_state(
                self.ledger.published_request_id,
                Some(key),
                RoutingActivationState::Blocked {
                    fault,
                    last_good_generation: self.ledger.last_good_generation,
                },
            );
        } else if self.ledger.preset_status() == PresetStatus::Failed {
            fault = self.ledger.split_preset.as_ref().and_then(|p| p.fault());
            if let Some(reason) = fault {
                self.record_preset_failure(reason);
            }
        }
        RoutingReconcileReport {
            plan_key: Some(source_map.build_key),
            mismatches,
            fault,
        }
    }

    /// The receipt fault a reconcile mismatch maps to — precedence
    /// order is the order mismatches are pushed in `reconcile`.
    fn fault_for(mismatch: RoutingReconcileMismatch, retire_advanced: bool) -> RoutingFault {
        match mismatch {
            RoutingReconcileMismatch::SourceMapIdentity => RoutingFault::BadSourceMap,
            RoutingReconcileMismatch::ProjectRevision => RoutingFault::StaleProjectSnapshot,
            RoutingReconcileMismatch::RoutingFingerprint => RoutingFault::SpeculativeMismatch,
            RoutingReconcileMismatch::CapabilityGeneration => RoutingFault::PluginCapabilityChanged,
            RoutingReconcileMismatch::EngineConfigGeneration
            | RoutingReconcileMismatch::SourceFormatGeneration => {
                RoutingFault::UnsupportedFormatOrTimeMap
            }
            RoutingReconcileMismatch::DeviceEpoch => RoutingFault::DeviceEpochChanged,
            RoutingReconcileMismatch::RuntimeCounters => {
                if retire_advanced {
                    RoutingFault::RetireOverflow
                } else {
                    RoutingFault::EventStale
                }
            }
            RoutingReconcileMismatch::PendingActivation => RoutingFault::ActivationNotObserved,
        }
    }

    /// Whether the committed `project@revision` still describes the
    /// same executable graph as the published `key` — the
    /// reconcile-side `NoRebuild` probe. The live key is rebuilt from
    /// the same inputs `prepare` would use; `build_mode` comes from
    /// `key` because reconcile inputs carry no mode (a mode change
    /// surfaces at the next `prepare` as a key difference, not here).
    fn revision_covered(
        &self,
        key: &RoutingBuildKey,
        project: &Project,
        revision: ProjectRevision,
        engine_config_generation: u64,
        source_format_generation: u64,
    ) -> bool {
        let live_key = RoutingBuildKey {
            project_id: project.project_id,
            project_revision: revision,
            routing_fingerprint: routing_fingerprint(project),
            capability_generation: port_capability_generation(project),
            engine_config_generation,
            source_format_generation,
            lowering_policy_version: LOWERING_POLICY_VERSION,
            build_mode: key.build_mode,
            device_clock_epoch: self.epoch,
            runtime_instance: self.instance,
        };
        key.semantic_eq(&live_key)
    }

    /// The latest activation receipt — `None` before the first
    /// `prepare`.
    #[must_use]
    pub fn receipt(&self) -> Option<&RoutingActivationReceipt> {
        self.ledger.receipt.as_ref()
    }

    /// Count of post-fader blocks with dynamic control failure or
    /// uncertified history at a transport discontinuity.
    #[must_use]
    pub fn strip_control_faults(&self) -> u64 {
        self.strip_control_faults.load(Ordering::Relaxed)
    }

    /// Total uncertified post-fader frames across time-varying strips.
    /// A seek/discontinuity may temporarily refuse dynamic post-fader
    /// output until its own input latency has elapsed. This does not
    /// certify the rest of the graph's old delay history.
    #[must_use]
    pub fn strip_control_unqualified_frames(&self) -> u64 {
        self.strip_control_unqualified_frames
            .load(Ordering::Relaxed)
    }

    /// Point-in-time RT status counters (stale events/commands,
    /// uninit reads, fault flags, observed active generation).
    #[must_use]
    pub fn rt_status(&self) -> SharedStatusSnapshot {
        self.graph.status().snapshot()
    }

    /// The latest published plan's source map — `None` before the
    /// first successful publish. Runtime IDs here are scoped to the
    /// published generation; never persist them.
    #[must_use]
    pub fn source_map(&self) -> Option<&RoutingSourceMap> {
        self.source_map.as_ref()
    }

    /// Requests semantic probe observation of `key`'s point in `mode`
    /// (Issue #107). Resolution goes through the active source map +
    /// published spec — fail-closed: `Unavailable`/`Unsupported`/
    /// `Unresolved` are recorded on the returned binding ledger,
    /// never faked. Idempotent per key; the default mode is `Off`
    /// only in the sense that nothing observes until requested.
    ///
    /// # Errors
    /// [`ProbeRequestError::NoActivePlan`] before the first publish,
    /// [`ProbeRequestError::ProjectMismatch`] when `project` is not
    /// the published plan's project, [`ProbeRequestError::Broker`]
    /// on install failure.
    pub fn probe_request(
        &mut self,
        project: &Project,
        key: ProbeSubscriptionKey,
        mode: ProbeMode,
    ) -> Result<(), ProbeRequestError> {
        let (Some(map), Some(spec)) = (self.source_map.as_ref(), self.published_spec.as_ref())
        else {
            return Err(ProbeRequestError::NoActivePlan);
        };
        if map.project_id != project.project_id {
            return Err(ProbeRequestError::ProjectMismatch);
        }
        self.probes
            .request(&self.graph, spec, project, map, key, mode)
    }

    /// Requests a probe mode change — see [`ProbeSession::set_mode`].
    ///
    /// # Errors
    /// [`ProbeRequestError::UnknownKey`]/[`ProbeRequestError::NotBound`]/
    /// [`ProbeRequestError::Broker`].
    pub fn probe_set_mode(
        &mut self,
        key: ProbeSubscriptionKey,
        mode: ProbeMode,
    ) -> Result<(), ProbeRequestError> {
        self.probes.set_mode(key, mode)
    }

    /// Starts a bounded probe capture — an explicit new capture
    /// session. See [`ProbeSession::capture`].
    ///
    /// # Errors
    /// [`ProbeRequestError::UnknownKey`]/[`ProbeRequestError::NotBound`]/
    /// [`ProbeRequestError::AlreadyCapturing`]/[`ProbeRequestError::Broker`].
    pub fn probe_capture(
        &mut self,
        key: ProbeSubscriptionKey,
        max_frames: u64,
    ) -> Result<(), ProbeRequestError> {
        self.probes.capture(key, max_frames)
    }

    /// Stops an in-flight capture (RT returns to `Monitor`). The
    /// segment closes only on the RT `CaptureStopped` status — see
    /// [`ProbeSession::stop_capture`].
    ///
    /// # Errors
    /// [`ProbeRequestError::UnknownKey`]/[`ProbeRequestError::NotBound`]/
    /// [`ProbeRequestError::Broker`].
    pub fn probe_stop_capture(
        &mut self,
        key: ProbeSubscriptionKey,
    ) -> Result<(), ProbeRequestError> {
        self.probes.stop_capture(key)
    }

    /// Removes a probe subscription — see [`ProbeSession::remove`].
    ///
    /// # Errors
    /// [`ProbeRequestError::UnknownKey`]/[`ProbeRequestError::Broker`].
    pub fn probe_remove(&mut self, key: ProbeSubscriptionKey) -> Result<(), ProbeRequestError> {
        self.probes.remove(key)
    }

    /// Drains probe telemetry/capture/status events — the binding
    /// ledger updates from RT evidence *before* `f` sees each event.
    /// Call after `run`/`collect` cycles; events are produced RT-side
    /// during `process`.
    pub fn probe_drain(&mut self, f: impl FnMut(ProbeEvent<'_>)) -> usize {
        self.probes.drain(f)
    }

    /// The probe binding ledger — requested/queued state stays
    /// distinct from RT-confirmed state per binding.
    #[must_use]
    pub fn probe_bindings(&self) -> &BTreeMap<ProbeSubscriptionKey, SemanticProbeBinding> {
        self.probes.bindings()
    }

    /// Closed probe capture segments in close order.
    #[must_use]
    pub fn probe_segments(&self) -> &[ProbeCaptureSegment] {
        self.probes.segments()
    }

    /// Broker/collector probe loss counters — cumulative since the
    /// session started (channel-level evidence, not per-subscription).
    #[must_use]
    pub fn probe_counts(&self) -> ProbeCounts {
        self.probes.counts()
    }

    /// The probe cursor-series time context — clock domain/epoch,
    /// runtime instance and generation window (Issue #107 / Ruviform
    /// #309). `epoch` advances on declared discontinuities such as
    /// [`Self::seek`]; record-level `ClockContextRef`s on bindings and
    /// segments carry the same identity.
    #[must_use]
    pub fn probe_time_context(&self) -> &ruviform_audio::typed::probe::ProbeTimeContext {
        self.probes.time_context()
    }

    /// Takes the non-RT control handle for `processor` of a
    /// **published** `generation` — one-shot: the engine retains the
    /// connection's [`PluginNodeControl`](ruviform_audio_plugin_bridge::PluginNodeControl)
    /// only until it is vended here or the generation retires.
    ///
    /// Returns `None` for an unknown generation or processor, a
    /// connection without a plugin control half
    /// ([`StaticProcessorHost`]), or an already-taken handle. The
    /// vended [`ProcessorControl`] is caller-owned: it keeps working
    /// after the generation retires, but its channel is dedicated to
    /// that generation's plugin instance — staged commands can never
    /// reach another generation's plugin (wrong-plugin 0 by
    /// construction), and pushes against a dead node fail as
    /// `QueueFull` or sit in the bounded buffer undelivered.
    ///
    /// `frame_base` is the attach-time `AttachConfig::frame_base`
    /// (`TimeBase::sample_rate(engine.sample_rate)`) — the exact
    /// value [`crate::ParamDispatch::new`] requires.
    pub fn take_processor_control(
        &mut self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<ProcessorControl> {
        self.connections
            .get_mut(&generation)?
            .iter_mut()
            .find(|connection| connection.processor == processor)?
            .take_control(&*self.host, self.engine.sample_rate)
    }

    /// Vends the plugin-state endpoints of a **published**
    /// `generation` — `(processor, PluginHandle)` pairs for every
    /// chain connection backed by a real plugin host
    /// ([`crate::plugin_state::PluginStateEndpoint`]).
    ///
    /// Unlike [`Self::take_processor_control`] this is a read-only
    /// `&self` copy vend: `PluginHandle` is `Copy` and the host's
    /// own generation counter rejects handles whose instance was
    /// destroyed, so copies cannot reach another generation's
    /// plugin. Returns an empty `Vec` for unknown generations and
    /// skips [`StaticProcessorHost`] connections (no plugin
    /// instance exists to snapshot).
    ///
    /// **Non-RT only** — callers feed the endpoints into
    /// [`crate::plugin_state::PluginStateHost::bind`] before running
    /// [`synvelis_project::PluginStateSession`] saves/restores.
    #[must_use]
    pub fn plugin_state_handles(
        &self,
        generation: u64,
    ) -> Vec<crate::plugin_state::PluginStateEndpoint> {
        self.connections
            .get(&generation)
            .map_or_default(|connections| {
                connections
                    .iter()
                    .filter_map(|connection| {
                        connection.state_handle.map(|handle| {
                            crate::plugin_state::PluginStateEndpoint {
                                processor: connection.processor,
                                handle,
                            }
                        })
                    })
                    .collect()
            })
    }

    /// Runs `blocks` blocks of `engine.block_frames`, collecting the
    /// master output — the same pump/process/capture loop as
    /// [`HeadlessDriver::run`], plus activation observation: after
    /// each processed block the RT-reported `active_generation` is
    /// compared against the pending publish.
    ///
    /// # Errors
    /// [`ProcessError`] from the runtime.
    pub fn run(&mut self, blocks: usize, policy: PumpPolicy) -> Result<PlayReport, ProcessError> {
        self.run_observed(blocks, policy, &mut |_| {})
    }

    /// [`Self::run`] plus a per-block observer: after each successful
    /// `rt.process`, `observe` receives the [`ObservedBlock`] window
    /// the block covered in node-cursor domain — the input triple
    /// `RoutingControlDispatch::observe_block` needs. Windows are
    /// reported in processing order, once per processed block, so
    /// per-node report channels drain against the window that
    /// actually produced them. `run` delegates here with a no-op
    /// observer; existing callers are unaffected.
    ///
    /// # Errors
    /// [`ProcessError`] from the runtime.
    pub fn run_observed(
        &mut self,
        blocks: usize,
        policy: PumpPolicy,
        observe: &mut dyn FnMut(ObservedBlock),
    ) -> Result<PlayReport, ProcessError> {
        self.state = DriverState::Playing;
        let channels = usize::from(self.engine.channels);
        let block = self.engine.block_frames;
        let mut pcm: Vec<Vec<f32>> = vec![Vec::with_capacity(blocks * block); channels];
        for index in 0..blocks as u64 {
            let PumpPolicy::Every(n) = policy;
            if n > 0 && index % n == 0 {
                let _ = self.pump_prefetch();
            }
            self.process_rt(block)?;
            self.observe_activation();
            if let Some(window) = self.note_processed_block(block as u64) {
                observe(window);
            }
            if let Some(port) = self.device_in
                && let Some(slot) = self.rt.as_ref().and_then(|rt| rt.output_reader(port))
            {
                for (c, channel_pcm) in pcm.iter_mut().enumerate() {
                    if let Some(channel) = slot.data.channel(c) {
                        channel_pcm.extend_from_slice(&channel[..block]);
                    }
                }
            }
        }
        let mut crc = 0_u64;
        for channel in &pcm {
            for sample in channel {
                crc = crc
                    .wrapping_mul(31)
                    .wrapping_add(u64::from(sample.to_bits()));
            }
        }
        Ok(PlayReport {
            pcm,
            crc,
            frames: blocks as u64 * block as u64,
        })
    }

    /// Re-anchors transport after a seek — one quiesced process pass
    /// drains in-flight rings, then every clip handle seeks to the
    /// frame its window maps `engine_frame` onto (clamped to the
    /// window, same convention as the driver).
    pub fn seek(&mut self, engine_frame: u64) {
        self.seek_observed(engine_frame, &mut |_| {});
    }

    /// [`Self::seek`] plus the same per-block observer as
    /// [`Self::run_observed`]: when the quiesce pass actually
    /// processes a block, its node-domain window is reported so
    /// observation heads stay aligned with the node cursors the pass
    /// advanced. A failed pass advances no node cursor and reports
    /// nothing; [`Self::seek`] delegates here with a no-op observer.
    pub fn seek_observed(&mut self, engine_frame: u64, observe: &mut dyn FnMut(ObservedBlock)) {
        if !self.drain_nonces.is_empty() {
            for nonce in &self.drain_nonces {
                nonce.fetch_add(1, Ordering::Relaxed);
            }
            let processed = self.process_rt(self.engine.block_frames).is_ok();
            // The drain pass can activate a pending plan — observe it
            // so activation evidence and lease teardown do not wait
            // for the next `run`.
            self.observe_activation();
            if processed
                && let Some(window) = self.note_processed_block(self.engine.block_frames as u64)
            {
                observe(window);
            }
        }
        self.strip_control_epoch.fetch_add(1, Ordering::Release);
        self.cursor = engine_frame;
        for (index, binding) in self.bindings.iter().enumerate() {
            if binding.loop_window.is_some() {
                continue;
            }
            if let Some(target) = binding.window.seek_target(engine_frame)
                && self.handles[index].seek(target).is_ok()
            {
                self.seek_nonces[index].fetch_add(1, Ordering::Relaxed);
            }
        }
        // Probe cursor-series discontinuity (Issue #107 / Ruviform
        // #309): the RT frame cursor keeps counting processed frames
        // across a seek, so positions alone cannot mark the jump —
        // the clock epoch is the only evidence that post-seek records
        // must not align with pre-seek spans. Best-effort: the drain
        // pass above emptied the command channel, so failure is
        // limited to the no-drain path with a full channel; the
        // broker epoch still advances and the next successful wire
        // resyncs the deck (observable via `probe_time_context`).
        let _ = self.probes.bump_clock_epoch();
    }

    /// Declares a cursor-series discontinuity that does **not** move
    /// the engine cursor — the probe-side counterpart of
    /// [`Self::seek`] for transport events the cursor cannot express
    /// (Issue #107 / Ruviform #309). Bumps the probe clock epoch so
    /// records after the boundary classify as
    /// `EpochMismatch`/`DiscontinuityInWindow` instead of silently
    /// aligning with pre-discontinuity spans; open capture segments
    /// cut lazily at `ClockEpoch` on the first new-epoch evidence,
    /// exactly as on seek. Post-declaration chunks match no open
    /// segment and are discarded — never re-attributed, never
    /// auto-recaptured.
    ///
    /// This is the single declaration point for non-seek
    /// discontinuities: `stop`/`run` never move the cursor and are
    /// therefore *not* declaration points, and a device restart is
    /// an engine recreation — a fresh `ProbeSession`/clock context,
    /// not a bump on the old one. Transport seek must keep going
    /// through [`Self::seek`], which re-anchors the cursor *and*
    /// declares; calling this instead would leave clip handles and
    /// the cursor un-reanchored.
    ///
    /// # Errors
    /// [`ProbeRequestError::Broker`] on `CommandChannelFull` — the
    /// broker epoch still advances (upstream bumps before the push),
    /// so `probe_time_context().epoch` and the deck's mark disagree
    /// until a later `wire_clock_mark`/`bump_epoch` lands;
    /// observable, never silently aligned. Unlike [`Self::seek`]'s
    /// best-effort bump, an explicit declaration reports the failure
    /// honestly — the caller owns the retry decision.
    pub fn declare_probe_discontinuity(&mut self) -> Result<(), ProbeRequestError> {
        self.strip_control_epoch.fetch_add(1, Ordering::Release);
        self.probes.bump_clock_epoch()
    }

    /// Explicit stop — transport state, not a missing plan.
    pub fn stop(&mut self) {
        self.state = DriverState::Stopped;
    }

    /// Drains deferred processor/plan retirement on the non-RT side —
    /// drops retired `GraphProcessor`s (including detached plugin
    /// endpoints, whose `SendCore` share is what finally releases a
    /// destroyed plugin instance) and retired plan `Arc`s. Call after
    /// generations have been superseded; the channel is bounded, so
    /// skipping this leaks on overflow.
    pub fn collect(&mut self) -> usize {
        self.graph.collect()
    }

    /// Current transport state.
    #[must_use]
    pub const fn state(&self) -> DriverState {
        self.state
    }

    /// Engine frame the next block starts at.
    #[must_use]
    pub const fn cursor(&self) -> u64 {
        self.cursor
    }

    /// Drains pending fixed-size terminal-output non-finite reports.
    ///
    /// Reports are ordered by continuous output-stream frame. Each
    /// generation's ring is bounded; when one is full, upstream drops
    /// newer RT records and counts that loss in
    /// [`TerminalNonFiniteStats::dropped_notifications`]. Retired branch
    /// rings are final and remain stored until this drain empties them, so
    /// republish does not silently discard completed diagnostic records.
    ///
    /// **RT contract:** non-RT only — allocates the returned vector and
    /// may update activation evidence.
    #[allow(clippy::must_use_candidate)]
    pub fn drain_non_finite_events(&mut self) -> Vec<NonFiniteBlockReport> {
        self.observe_activation();
        let mut reports = self
            .nonfinite_root
            .as_deref()
            .map_or_else(Vec::new, TerminalNonFiniteBoundary::drain_events);
        for boundary in self.nonfinite_events.values() {
            reports.extend(boundary.drain_events());
        }
        for generation in std::mem::take(&mut self.nonfinite_retired) {
            self.nonfinite_events.remove(&generation);
        }
        reports.sort_by_key(|report| report.first_frame);
        reports
    }

    /// Reads the cumulative terminal-output non-finite counters.
    ///
    /// **RT contract:** non-RT only — monitoring accessor.
    #[must_use]
    pub fn non_finite_stats(&self) -> TerminalNonFiniteStats {
        self.nonfinite_root.as_deref().map_or_else(
            TerminalNonFiniteStats::default,
            TerminalNonFiniteBoundary::stats,
        )
    }

    /// Reads the terminal boundary's cumulative output-frame cursor.
    ///
    /// This is the device-boundary accounting cursor, distinct from the
    /// transport cursor: rejected and substituted blocks still advance it.
    ///
    /// **RT contract:** non-RT only — monitoring accessor.
    #[must_use]
    pub fn non_finite_output_frames(&self) -> u64 {
        self.nonfinite_root
            .as_deref()
            .map_or(0, TerminalNonFiniteBoundary::output_frames)
    }

    /// Per-content playback stats of the active plan.
    #[must_use]
    pub fn stats(&self) -> &[(NodeContent, Arc<PlaybackStats>)] {
        &self.stats
    }

    /// Records one successfully processed block for observation and
    /// returns the [`ObservedBlock`] window it covered, or `None`
    /// when `frames == 0` (a zero-frame `rt.process` is a no-op — no
    /// node callback ran, so no window exists to report).
    ///
    /// Node cursors are per-generation and attach-anchored: a block
    /// whose post-process `active_generation` differs from
    /// `observe_gen` is that generation's activation block, so its
    /// nodes started at cursor `0`. Otherwise the block started at
    /// `observe_head` — the node frame the previous block under the
    /// same generation ended at. This tracking runs for *every*
    /// successful `rt.process`, observed or not, so later windows
    /// never drift from the node cursors.
    fn note_processed_block(&mut self, frames: u64) -> Option<ObservedBlock> {
        if frames == 0 {
            return None;
        }
        let ran = self.graph.status().snapshot().active_generation;
        let start = if ran == self.observe_gen {
            self.observe_head
        } else {
            0
        };
        self.observe_gen = ran;
        self.observe_head = start.saturating_add(frames);
        Some(ObservedBlock {
            generation: ran,
            call_start_frame: start,
            call_frames: u32::try_from(frames).unwrap_or(u32::MAX),
        })
    }

    fn completed_master(&mut self) -> Option<PendingActivation> {
        let mut pending = self.ledger.pending.take()?;
        pending.frames = match pending.progress {
            ActivationProgress::SincePublish(start) => self
                .processed_frames
                .load(Ordering::Relaxed)
                .saturating_sub(start),
            // Keep the retirement fence through a concurrent callback,
            // but advance it to cover the actual first due output.
            ActivationProgress::SplitMaster => self
                .completed_split_frames(pending.generation)
                .unwrap_or(pending.frames),
        };
        if pending.frames == 0 || self.rt_status().active_generation != pending.generation {
            self.ledger.pending = Some(pending);
            return None;
        }
        Some(pending)
    }

    // A completed master block fences retirement even on warmup or
    // substituted silence. The first due output must also be observed.
    fn observe_activation(&mut self) {
        let completed = self.completed_master();
        let mut status = self
            .ledger
            .split_preset
            .as_ref()
            .map_or(PresetStatus::Ready, |preset| preset.status());
        if let Some(pending) = completed {
            if status != PresetStatus::Unobserved {
                self.observe_master_completion(&pending);
            }
            if status == PresetStatus::Ready
                && self
                    .ledger
                    .split_preset
                    .as_ref()
                    .is_some_and(|p| !p.covered_by(pending.frames))
            {
                status = PresetStatus::AwaitingOutput;
            }
            match status {
                PresetStatus::Ready => {
                    if let Some(preset) = &self.ledger.split_preset {
                        preset.progress.set(SplitProgress::Active);
                    }
                    self.record_active(pending);
                }
                PresetStatus::AwaitingOutput | PresetStatus::Unobserved => {
                    self.ledger.pending = Some(pending);
                }
                PresetStatus::Failed => {}
            }
        }
        if status == PresetStatus::Failed
            && let Some(fault) = self.ledger.split_preset.as_ref().and_then(|p| p.fault())
        {
            self.record_preset_failure(fault);
        }
    }

    fn observe_master_completion(&mut self, pending: &PendingActivation) {
        if self.ledger.split_preset.as_ref().is_none_or(|preset| {
            preset.progress.replace(SplitProgress::MasterCompleted) == SplitProgress::Published
        }) {
            self.retire_predecessors(pending.generation);
        }
        self.ledger.observed_frames = pending.frames;
        if let Some(receipt) = &mut self.ledger.receipt {
            receipt.observed_active_generation = Some(pending.generation);
            if receipt.request_id == Some(pending.request_id)
                && receipt.build_key.as_ref() == Some(&pending.key)
                && matches!(receipt.state, RoutingActivationState::Published { .. })
            {
                receipt.frames_observed = pending.frames;
            }
        }
    }

    fn retire_predecessors(&mut self, generation: u64) {
        self.connections.retain(|g, _| *g == generation);
        for retired in self
            .nonfinite_events
            .keys()
            .filter(|g| **g != generation)
            .copied()
            .collect::<Vec<_>>()
        {
            self.nonfinite_retired.insert(retired);
        }
    }

    fn record_preset_failure(&mut self, fault: RoutingFault) {
        let Some(receipt) = &mut self.ledger.receipt else {
            return;
        };
        if receipt.request_id != self.ledger.published_request_id
            || receipt.build_key.as_ref() != self.source_map.as_ref().map(|map| &map.build_key)
            || !matches!(
                receipt.state,
                RoutingActivationState::Published { .. }
                    | RoutingActivationState::Active { .. }
                    | RoutingActivationState::Blocked {
                        fault: RoutingFault::ActivationNotObserved,
                        ..
                    }
                    | RoutingActivationState::Failed {
                        fault: RoutingFault::PluginUnavailable
                            | RoutingFault::PresetOutputUnavailable,
                        ..
                    }
            )
        {
            return;
        }
        receipt.state = RoutingActivationState::Failed {
            fault,
            last_good_generation: self.ledger.last_good_generation,
        };
        receipt.fault = Some(fault);
        receipt.frames_observed = self
            .ledger
            .pending
            .as_ref()
            .map_or(self.ledger.observed_frames, |pending| pending.frames);
    }

    fn record_active(&mut self, pending: PendingActivation) {
        let PendingActivation {
            key,
            request_id,
            generation,
            project_revision: revision,
            ..
        } = pending;
        self.ledger.last_good_generation = Some(generation);
        // RT ran the published plan, not necessarily the latest attempt.
        // A prepare or refusal can already have replaced its receipt. Keep
        // that attempt's identity, milestone, fault and frame count; update
        // only the independent observation of which generation actually ran.
        if let Some(receipt) = &mut self.ledger.receipt {
            let awaiting = match receipt.state {
                RoutingActivationState::Published {
                    generation: published,
                    ..
                } => published == generation,
                RoutingActivationState::Blocked {
                    fault: RoutingFault::ActivationNotObserved,
                    ..
                } => true,
                _ => false,
            };
            if !awaiting
                || receipt.request_id != Some(request_id)
                || receipt.build_key.as_ref() != Some(&key)
            {
                receipt.last_good_generation = Some(generation);
                if let RoutingActivationState::Blocked {
                    last_good_generation,
                    ..
                }
                | RoutingActivationState::Failed {
                    last_good_generation,
                    ..
                } = &mut receipt.state
                {
                    *last_good_generation = Some(generation);
                }
                return;
            }
        }
        self.record_state(
            Some(request_id),
            Some(key),
            RoutingActivationState::Active {
                project_revision: revision,
                generation,
                epoch: self.epoch,
            },
        );
    }

    /// Records a `Failed` receipt for a `prepare`-stage fault and
    /// returns the fault.
    fn fail(
        &mut self,
        request: &RoutingCompileRequest,
        key: &RoutingBuildKey,
        fault: RoutingFault,
    ) -> RoutingFault {
        self.record_state(
            Some(request.request_id),
            Some(key.clone()),
            RoutingActivationState::Failed {
                fault,
                last_good_generation: self.ledger.last_good_generation,
            },
        );
        fault
    }

    /// Records a `Blocked` receipt for a `publish`-stage rejection
    /// and returns the fault.
    fn blocked(
        &mut self,
        request_id: RoutingBuildRequestId,
        key: &RoutingBuildKey,
        fault: RoutingFault,
    ) -> RoutingFault {
        self.fail_receipt(
            Some(request_id),
            key,
            RoutingActivationState::Blocked {
                fault,
                last_good_generation: self.ledger.last_good_generation,
            },
            fault,
        )
    }

    /// Records a `Blocked`/`Failed` receipt for a `publish`-stage
    /// fault and returns the fault.
    fn fail_receipt(
        &mut self,
        request_id: Option<RoutingBuildRequestId>,
        key: &RoutingBuildKey,
        state: RoutingActivationState,
        fault: RoutingFault,
    ) -> RoutingFault {
        self.record_state(request_id, Some(key.clone()), state);
        fault
    }

    /// Writes the current receipt, keeping shared fields (planned/
    /// published/observed generations, frames) coherent.
    fn record_state(
        &mut self,
        request_id: Option<RoutingBuildRequestId>,
        build_key: Option<RoutingBuildKey>,
        state: RoutingActivationState,
    ) -> RoutingActivationReceipt {
        let fault = match &state {
            RoutingActivationState::Blocked { fault, .. }
            | RoutingActivationState::Failed { fault, .. } => Some(*fault),
            _ => None,
        };
        let receipt = RoutingActivationReceipt {
            request_id,
            build_key,
            state,
            planned_generation: self.ledger.planned_generation,
            published_generation: self.ledger.published_generation,
            observed_active_generation: Some(self.graph.status().snapshot().active_generation),
            last_good_generation: self.ledger.last_good_generation,
            frames_observed: self
                .ledger
                .pending
                .as_ref()
                .map_or(self.ledger.observed_frames, |p| p.frames),
            fault,
        };
        self.ledger.receipt = Some(receipt.clone());
        receipt
    }

    /// Processes one block through the still-attached headless RT half.
    fn process_rt(&mut self, frames: usize) -> Result<(), ProcessError> {
        self.clock.store(self.cursor, Ordering::Relaxed);
        let rt = self.rt.as_mut().expect("headless RT half is attached");
        let ctx = self.ctx.as_ref().expect("headless RT context is attached");
        rt.process(frames, ctx)?;
        if frames > 0 {
            self.processed_frames
                .fetch_add(frames as u64, Ordering::Relaxed);
            self.cursor = self.cursor.saturating_add(frames as u64);
        }
        Ok(())
    }

    /// Pumps each prefetch producer once in the same bounded batch the
    /// headless run loop uses. Returns the number of ring items pushed.
    /// Non-RT only: decode and source I/O belong to this control side.
    pub fn pump_prefetch(&mut self) -> usize {
        Self::pump_producers(&self.bindings, &mut self.producers)
    }

    fn pump_producers(bindings: &[PlaybackBinding], producers: &mut [PrefetchProducer]) -> usize {
        let mut pushed = 0;
        for (binding, producer) in bindings.iter().zip(producers) {
            if binding.loop_window.is_some() {
                continue;
            }
            for _ in 0..64 {
                if matches!(producer.pump(), Ok(PumpOutcome::Pushed)) {
                    pushed += 1;
                } else {
                    break;
                }
            }
        }
        pushed
    }

    /// Polls RT activation/frame telemetry and updates the activation
    /// receipt. A live preset also requires the host's child audio counters
    /// and the dispatch owner's physical outcomes. Keep sampling them
    /// after Active so a missed output can fail the same generation.
    /// Non-RT only; safe to call while the callback continues processing.
    pub fn poll_activation(&mut self) -> Option<&RoutingActivationReceipt> {
        self.observe_activation();
        self.receipt()
    }

    /// The graph output tap (device sink input port) of the latest
    /// published plan. Non-RT metadata used by the caller to identify
    /// which boundary output the callback owner may drain.
    #[must_use]
    pub const fn device_input(&self) -> Option<PortId> {
        self.device_in
    }

    /// The latest published plan's live-input boundary bindings in
    /// declaration order — the ports the callback owner feeds through
    /// `RoutingRt::input_writer`. Empty before the first publish or
    /// when the build declared no [`SemanticInput`]s. Runtime IDs are
    /// generation-scoped: re-read after every publish before rebinding
    /// the callback driver.
    #[must_use]
    pub fn input_bindings(&self) -> &[LiveInputBinding] {
        &self.inputs
    }

    /// Splits this headless engine once into its non-RT control owner
    /// and callback-owned RT half. Consuming `self` makes the move
    /// one-shot by type: no second `RtRuntime` can be vended, and the
    /// returned [`RoutingControl`] exposes no processing method.
    ///
    /// # Panics
    /// Panics only if the private constructor invariant that the RT half
    /// is still attached has already been broken inside this module;
    /// consuming `self` makes that unreachable through the public API.
    #[must_use]
    pub fn split_rt_ownership(mut self) -> (RoutingControl, RoutingRt) {
        let rt = self.rt.take().expect("RT runtime present before split");
        let ctx = self.ctx.take().expect("RT context present before split");
        let half = RoutingRt {
            rt,
            ctx,
            clock: Arc::clone(&self.clock),
            callback_clock: Arc::clone(&self.callback_clock),
            strip_control_faults: Arc::clone(&self.strip_control_faults),
            strip_control_unqualified_frames: Arc::clone(&self.strip_control_unqualified_frames),
            processed_frames: Arc::clone(&self.processed_frames),
            cursor: self.cursor,
        };
        (RoutingControl { engine: self }, half)
    }
}

impl RoutingControl {
    /// Replaces the processor host used by future prepares.
    pub fn set_processor_host(&mut self, host: Box<dyn ProcessorHost>) {
        self.engine.set_processor_host(host);
    }

    /// Prepares one routing build on the non-RT owner.
    ///
    /// # Errors
    /// [`RoutingFault`] from the underlying activation owner.
    pub fn prepare(
        &mut self,
        request: &RoutingCompileRequest,
        project: &Project,
        revision: ProjectRevision,
        deps: RoutingDeps<'_>,
    ) -> Result<RoutingPrepare, RoutingFault> {
        self.engine.prepare(request, project, revision, deps)
    }

    /// Publishes a prepared plan on the non-RT owner.
    ///
    /// # Errors
    /// [`RoutingFault`] from the underlying activation owner.
    pub fn publish(
        &mut self,
        prepared: PreparedRouting,
        project: &Project,
        revision: ProjectRevision,
    ) -> Result<RoutingActivationReceipt, RoutingFault> {
        self.engine.publish(prepared, project, revision)
    }

    /// Reconciles published state against a non-RT project snapshot.
    #[must_use]
    pub fn reconcile(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        engine_config_generation: u64,
        source_format_generation: u64,
    ) -> RoutingReconcileReport {
        self.engine.reconcile(
            project,
            revision,
            engine_config_generation,
            source_format_generation,
        )
    }

    /// Pumps non-RT prefetch producers once.
    pub fn pump_prefetch(&mut self) -> usize {
        self.engine.pump_prefetch()
    }

    /// Polls RT activation evidence without owning the callback.
    pub fn poll_activation(&mut self) -> Option<&RoutingActivationReceipt> {
        self.engine.poll_activation()
    }

    /// Drains retired plans/processors on the non-RT owner.
    pub fn collect(&mut self) -> usize {
        self.engine.collect()
    }

    /// The latest activation receipt.
    #[must_use]
    pub fn receipt(&self) -> Option<&RoutingActivationReceipt> {
        self.engine.receipt()
    }

    /// Count of post-fader blocks with dynamic control failure or
    /// uncertified history at a transport discontinuity.
    #[must_use]
    pub fn strip_control_faults(&self) -> u64 {
        self.engine.strip_control_faults()
    }

    /// Uncertified post-fader strip frames during latency realignment.
    #[must_use]
    pub fn strip_control_unqualified_frames(&self) -> u64 {
        self.engine.strip_control_unqualified_frames()
    }

    /// Shared RT status counters.
    #[must_use]
    pub fn rt_status(&self) -> SharedStatusSnapshot {
        self.engine.rt_status()
    }

    /// The latest generation-scoped source map.
    #[must_use]
    pub fn source_map(&self) -> Option<&RoutingSourceMap> {
        self.engine.source_map()
    }

    /// The published device output tap.
    #[must_use]
    pub const fn device_input(&self) -> Option<PortId> {
        self.engine.device_input()
    }

    /// The published plan's live-input boundary bindings in
    /// declaration order — see [`RoutingEngine::input_bindings`].
    #[must_use]
    pub fn input_bindings(&self) -> &[LiveInputBinding] {
        self.engine.input_bindings()
    }

    /// Drains pending terminal-output non-finite reports on the non-RT owner.
    #[allow(clippy::must_use_candidate)]
    pub fn drain_non_finite_events(&mut self) -> Vec<NonFiniteBlockReport> {
        self.engine.drain_non_finite_events()
    }

    /// Reads cumulative terminal-output non-finite counters.
    #[must_use]
    pub fn non_finite_stats(&self) -> TerminalNonFiniteStats {
        self.engine.non_finite_stats()
    }

    /// Reads the terminal boundary output-frame cursor.
    #[must_use]
    pub fn non_finite_output_frames(&self) -> u64 {
        self.engine.non_finite_output_frames()
    }

    /// Per-content playback statistics.
    #[must_use]
    pub fn stats(&self) -> &[(NodeContent, Arc<PlaybackStats>)] {
        self.engine.stats()
    }

    /// Takes a one-shot non-RT processor control handle.
    pub fn take_processor_control(
        &mut self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<ProcessorControl> {
        self.engine.take_processor_control(generation, processor)
    }

    /// Vends non-RT plugin-state endpoints for a generation.
    #[must_use]
    pub fn plugin_state_handles(
        &self,
        generation: u64,
    ) -> Vec<crate::plugin_state::PluginStateEndpoint> {
        self.engine.plugin_state_handles(generation)
    }

    /// Declares a probe cursor discontinuity from the non-RT owner.
    ///
    /// # Errors
    /// [`ProbeRequestError::Broker`] when the bounded command channel is full.
    pub fn declare_probe_discontinuity(&mut self) -> Result<(), ProbeRequestError> {
        self.engine.declare_probe_discontinuity()
    }

    /// Requests semantic probe observation.
    ///
    /// # Errors
    /// [`ProbeRequestError`] from the probe control owner.
    pub fn probe_request(
        &mut self,
        project: &Project,
        key: ProbeSubscriptionKey,
        mode: ProbeMode,
    ) -> Result<(), ProbeRequestError> {
        self.engine.probe_request(project, key, mode)
    }

    /// Changes a probe mode.
    ///
    /// # Errors
    /// [`ProbeRequestError`] from the probe control owner.
    pub fn probe_set_mode(
        &mut self,
        key: ProbeSubscriptionKey,
        mode: ProbeMode,
    ) -> Result<(), ProbeRequestError> {
        self.engine.probe_set_mode(key, mode)
    }

    /// Starts a bounded probe capture.
    ///
    /// # Errors
    /// [`ProbeRequestError`] from the probe control owner.
    pub fn probe_capture(
        &mut self,
        key: ProbeSubscriptionKey,
        max_frames: u64,
    ) -> Result<(), ProbeRequestError> {
        self.engine.probe_capture(key, max_frames)
    }

    /// Stops an in-flight probe capture.
    ///
    /// # Errors
    /// [`ProbeRequestError`] from the probe control owner.
    pub fn probe_stop_capture(
        &mut self,
        key: ProbeSubscriptionKey,
    ) -> Result<(), ProbeRequestError> {
        self.engine.probe_stop_capture(key)
    }

    /// Removes a probe subscription.
    ///
    /// # Errors
    /// [`ProbeRequestError`] from the probe control owner.
    pub fn probe_remove(&mut self, key: ProbeSubscriptionKey) -> Result<(), ProbeRequestError> {
        self.engine.probe_remove(key)
    }

    /// Drains probe events on the non-RT owner.
    pub fn probe_drain(&mut self, f: impl FnMut(ProbeEvent<'_>)) -> usize {
        self.engine.probe_drain(f)
    }

    /// Probe binding ledger.
    #[must_use]
    pub fn probe_bindings(&self) -> &BTreeMap<ProbeSubscriptionKey, SemanticProbeBinding> {
        self.engine.probe_bindings()
    }

    /// Closed probe capture segments.
    #[must_use]
    pub fn probe_segments(&self) -> &[ProbeCaptureSegment] {
        self.engine.probe_segments()
    }

    /// Probe loss counters.
    #[must_use]
    pub fn probe_counts(&self) -> ProbeCounts {
        self.engine.probe_counts()
    }

    /// Probe cursor-series time context.
    #[must_use]
    pub fn probe_time_context(&self) -> &ruviform_audio::typed::probe::ProbeTimeContext {
        self.engine.probe_time_context()
    }
}

/// Maps a non-intentional [`SkippedPlayback`] to the [`RoutingFault`]
/// the build must fail with. Intentional silence — `Muted`,
/// `SupersededByComp`, `CompSilence`, `MidiClip` (the MIDI pass owns
/// it — not audio content) — returns `None`; everything else means
/// content that should play could not be lowered and is never
/// silently replaced by silence.
fn skipped_fault(skipped: &[SkippedPlayback]) -> Option<RoutingFault> {
    skipped.iter().find_map(|skip| match skip {
        SkippedPlayback::Muted { .. }
        | SkippedPlayback::SupersededByComp { .. }
        | SkippedPlayback::ReplacedByFreeze { .. }
        | SkippedPlayback::CompSilence { .. }
        | SkippedPlayback::MidiClip { .. }
        | SkippedPlayback::UnsupportedSmpteSmf { .. } => None,
        SkippedPlayback::FrozenUnavailable { track, reason, .. } => Some(
            crate::routing_lower::SemanticLowerError::FrozenUnavailable {
                track: *track,
                reason: *reason,
            }
            .fault(),
        ),
        SkippedPlayback::MissingSource { .. } => Some(RoutingFault::MissingSource),
        SkippedPlayback::RateMismatch { .. }
        | SkippedPlayback::UnresolvableAnchor { .. }
        | SkippedPlayback::UnsupportedMapping { .. }
        | SkippedPlayback::ClipGainUnavailable { .. } => {
            Some(RoutingFault::UnsupportedFormatOrTimeMap)
        }
        SkippedPlayback::CompProjection { .. } => Some(RoutingFault::InvalidRouting),
        SkippedPlayback::CompSegment { reason, .. }
        | SkippedPlayback::CompOverlap { reason, .. } => match reason {
            CompSkipReason::MissingSource(_) => Some(RoutingFault::MissingSource),
            CompSkipReason::RateMismatch(_)
            | CompSkipReason::Unresolvable
            | CompSkipReason::UnsupportedMapping => Some(RoutingFault::UnsupportedFormatOrTimeMap),
        },
    })
}

/// Classifies a `GraphProject::prepare` rejection: validator cycle
/// errors are `Cycle`, every other validation failure is
/// `InvalidRouting`.
fn graph_prepare_fault(error: &PrepareError) -> RoutingFault {
    match error {
        PrepareError::Validation { errors, .. }
            if errors.errors().iter().any(|e| {
                matches!(
                    e,
                    ValidationError::ZeroDelayCycle { .. }
                        | ValidationError::DelayedCycleUnsupported { .. }
                )
            }) =>
        {
            RoutingFault::Cycle
        }
        _ => RoutingFault::InvalidRouting,
    }
}

/// Classifies a typed-compiler rejection: a missing processor
/// instance is `PluginUnavailable`, resource overflows are
/// `CompileResourceExceeded`, and every other rejection means the
/// lowered spec itself is invalid.
fn compile_fault(error: &CompileError) -> RoutingFault {
    match error {
        CompileError::MissingProcessor { .. } => RoutingFault::PluginUnavailable,
        CompileError::SlotOverflow { .. }
        | CompileError::DelayLineOverflow { .. }
        | CompileError::DelayOverflow { .. }
        | CompileError::ProcessorOverflow { .. } => RoutingFault::CompileResourceExceeded,
        _ => RoutingFault::InvalidRouting,
    }
}

// Narrow stopped target-only transaction; the default prepare/publish remains unchanged.
#[path = "routing_engine/targeted_preset.rs"]
pub(crate) mod targeted_preset;

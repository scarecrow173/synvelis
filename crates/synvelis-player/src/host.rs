//! SF-03 slice 3 — processor host connection boundary.
//!
//! [`ProcessorHost`] is the single seam through which semantic-routing
//! chain processors obtain their runtime [`GraphProcessor`] plus a
//! non-RT teardown [`ProcessorLease`]. Two implementations ship:
//!
//! - [`StaticProcessorHost`] — headless tests and callers that already
//!   hold processor instances; consumes one instance per connect and
//!   returns a no-op lease.
//! - [`PluginHostProcessors`] — the real `ruviform-plugin-host`
//!   adapter: resolves the semantic [`ProcessorBinding`], drives the
//!   full host lifecycle (`Instantiate → Initialize → Activate →
//!   StartProcessing → attach`) and returns the bridge
//!   [`PluginNode`](ruviform_audio_plugin_bridge::PluginNode) as the
//!   RT processor. The lease performs best-effort
//!   `StopProcessing → Deactivate → Destroy` on drop.
//!
//! **RT contract:** `connect` and lease teardown are non-RT only —
//! host lifecycle commands may allocate and call plugin hooks. Only
//! the returned `GraphProcessor` crosses into the runtime graph;
//! `PluginHost`, handles, endpoints' non-RT halves and leases never
//! do. `PluginHostProcessors` is deliberately `!Send` (`Rc<RefCell>`)
//! — the engine is a single-owner headless object; moving it across
//! threads is out of this slice's contract.

mod certified_range;
pub use certified_range::{
    CertifiedProcessRange, CertifiedRangeActivations, ProcessRangeObservation,
};

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use ruviform_audio::typed::GraphProcessor;
use ruviform_audio_core::AudioFormat;
use ruviform_audio_core::device::DeviceError;
use ruviform_audio_core::midi_input::MidiInput;
use ruviform_audio_plugin_bridge::{
    AttachConfig, AttachError, AttachOptions, FrameIndexedPcmSurface, InputConfig, InputTx,
    OfflineRenderAttestation, PluginNodeControl, PumpStats,
    attach_with_offline_attestation_and_options, attach_with_options,
};
use ruviform_graph::NodeId;
use ruviform_media_core::{DeliveryPolicy, InBlockTransportSupport, ScheduleBudget, TimeBase};
use ruviform_plugin_core::{
    BusDescriptor, BusDirection, BusRole, L1PcmDeliveryContract, ParamInfo, ParamNotice,
    ParameterEnumerationStatus, PluginFactory, ProcessConfig,
};
use ruviform_plugin_host::{
    EndpointBounds, HostCommand, HostError, HostReply, OutOfProcessSpec, PluginHandle, PluginHost,
};

use synvelis_project::{
    BuildMode, PluginRef, PortDirection, PortRole, Processor, ProcessorBinding, ProcessorId,
    Project, RoutingFault, SemanticPort,
};

mod preset_state;
use preset_state::PreparedStateAttach;
pub use preset_state::PresetStateConnectError;
pub(crate) use preset_state::verify_unplayed_preset;
use synvelis_project::{plugin_state::PluginStateStore, preset_state::PluginPresetStateRef};

use crate::process_boundary::{
    AttachDelivery, BoundarySessionSpec, CapabilityMatrix, CapabilityScope, DegradedConsent,
    ExecutionMode, ProcessBoundaryError, ProcessCapability, TimingPrecision,
};

/// One processor provisioning request — everything a host needs to
/// connect a semantic chain processor for one build generation.
///
/// `ports` carries the processor's [`SemanticPort`]s in
/// `processor.port_ids` order; the host derives the declared bus table
/// from it and the runtime pairing (`io.input(i)`/`io.output(i)`)
/// depends on that order being preserved per direction.
#[derive(Clone, Debug)]
pub struct ProcessorConnectRequest {
    /// The semantic processor being connected (identity + binding).
    pub processor: Processor,
    /// Resolved semantic ports in `processor.port_ids` order.
    pub ports: Vec<SemanticPort>,
    /// Realtime vs offline build intent.
    pub mode: BuildMode,
    /// Build generation this connection belongs to.
    pub generation: u64,
    /// Generation-local graph node the processor will fill.
    pub node: NodeId,
    /// Engine audio format every port binds.
    pub port_format: AudioFormat,
    /// Engine block size ceiling (`u32` frames per process call).
    pub max_frames: u32,
}

/// A successful connect: the RT processor plus its teardown lease.
pub struct ProcessorConnection {
    /// The runtime processor — installed into the compiled plan.
    pub processor: Box<dyn GraphProcessor>,
    /// Non-RT teardown token; drop runs the host-side teardown once.
    pub lease: ProcessorLease,
    /// The node's non-RT control half (`attach`'s
    /// [`PluginNodeControl`]) — `Some` only for real plugin hosts.
    /// The engine retains it for the connection's generation
    /// lifetime and may vend it once via
    /// [`crate::routing_engine::RoutingEngine::take_processor_control`];
    /// untaken controls drop together with the generation's lease.
    /// `None` for [`StaticProcessorHost`] and other non-plugin hosts.
    pub control: Option<PluginNodeControl>,
    /// The plugin instance handle for non-RT state operations
    /// (TIM-04 `SaveState`/`RestoreState`) — `Some` only for real
    /// plugin hosts. Retained per generation and vended through
    /// [`crate::routing_engine::RoutingEngine::plugin_state_handles`];
    /// the handle is generation-checked by the host, so a stale
    /// handle fails closed instead of reaching another generation's
    /// plugin. `None` for [`StaticProcessorHost`].
    pub state_handle: Option<PluginHandle>,
}

/// A successful connect plus the scoped offline-render attestation the
/// attached node carried. The sidecar keeps non-RT verification evidence
/// out of the RT processor while giving offline render exactly the same
/// lifetime boundary as the connection itself.
pub struct AttestedProcessorConnection {
    /// The processor connection.
    pub connection: ProcessorConnection,
    /// Scoped attestation cloned from the attached [`PluginNode`], when
    /// the host issued one for this exact instance.
    pub offline_attestation: Option<OfflineRenderAttestation>,
}

/// One-shot access to a published generation's chain-processor
/// control channel — the non-RT halves a caller needs to drive
/// [`crate::ParamDispatch`] for exactly this generation's plugin
/// instance.
pub struct ProcessorControl {
    /// Non-RT registry endpoint for this exact connection, when the host provides one.
    pub parameter_snapshot: Option<PluginParameterSnapshotEndpoint>,
    /// Generation-local graph node the control drives.
    pub node: NodeId,
    /// The node's non-RT control handle — its channel is dedicated
    /// to this generation's plugin instance, so staged transport
    /// commands can never reach another generation's plugin
    /// (wrong-plugin 0 by construction). Its `install_plan` is the
    /// upstream legacy/unstamped seam: plans carrying `ParamValue`
    /// installed through it bypass `ParamTargetTable`/`ParamDispatch`
    /// validation entirely, so parameter writes must go through
    /// [`crate::ParamDispatch`] (see `tests/ctl_02.rs`'s boundary pin).
    pub control: PluginNodeControl,
    /// The `AttachConfig::frame_base` the node was bound with.
    /// [`PluginNodeControl::frame_base`] exposes the same verified
    /// value (Ruviform #307); the engine still vends it alongside the
    /// control so callers can construct a [`crate::ParamDispatch`]
    /// (whose `new` verifies the base via `check_frame_base`) or a
    /// [`crate::PluginBindingSession`] without a second lookup.
    pub frame_base: TimeBase,
    /// The authored plugin identity this generation's instance was
    /// connected with — the `ProcessorBinding::Resolved` `PluginRef`
    /// captured at `connect` time, i.e. the instance's *own* identity
    /// evidence, not the live project's current claim. `Some` only
    /// when the semantic binding was `Resolved`; `None` means the
    /// control cannot vouch for plugin identity and must not back a
    /// [`crate::PluginBindingSession`] (PC-C4-02).
    pub plugin: Option<PluginRef>,
    /// The attach-resolved [`BoundarySessionSpec`] the host vended for
    /// this connection — `Some` only when the host attached the node
    /// under a TIM-03 boundary declaration. Downstream composition
    /// ([`crate::RoutingControlDispatch`], driver attachment) opens
    /// its [`crate::ProcessBoundarySession`] with exactly these
    /// inputs — the same ones `connect` projected onto
    /// `AttachConfig::{policy, budget}` — so the session's delivery
    /// policy can never diverge from the scheduler's. `None` for
    /// undeclared processors and non-plugin hosts.
    pub boundary: Option<BoundarySessionSpec>,
}

/// Opaque per-connection teardown token. Dropping it runs the
/// host-side teardown exactly once (best-effort); the engine only
/// stores and drops it — generation lifecycle decides *when*.
pub struct ProcessorLease {
    teardown: Option<Box<dyn FnOnce()>>,
}

impl ProcessorLease {
    /// Wraps a teardown closure. The closure runs once on drop and
    /// must be non-blocking and best-effort — it executes on whatever
    /// thread drops the lease (always non-RT in the engine contract).
    /// External [`ProcessorHost`] implementations mint leases through
    /// this constructor.
    pub fn new(teardown: impl FnOnce() + 'static) -> Self {
        Self {
            teardown: Some(Box::new(teardown)),
        }
    }

    /// No-op lease for hosts whose instances need no teardown
    /// ([`StaticProcessorHost`]).
    pub(crate) fn noop() -> Self {
        Self { teardown: None }
    }
}

impl Drop for ProcessorLease {
    fn drop(&mut self) {
        if let Some(teardown) = self.teardown.take() {
            teardown();
        }
    }
}

/// Why a [`ProcessorHost::connect`] failed. [`Self::fault`] maps each
/// variant onto the existing [`RoutingFault`] taxonomy — no new fault
/// categories are introduced.
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ProcessorConnectError {
    /// The plugin/instance cannot be provided: unresolved binding,
    /// unknown plugin id, instance exhaustion or an unavailable
    /// endpoint.
    Unavailable,
    /// A host lifecycle step rejected the instance (initialize,
    /// activate, start-processing or attach-time host failure).
    Lifecycle,
    /// The declared bus table or bounds are incompatible with what
    /// the plugin/host reports.
    Incompatible,
    /// The request itself is malformed (bad config, port/binding
    /// inconsistency).
    Invalid,
    /// The instance's certified boundary capability is
    /// [`TimingPrecision::Unsupported`] or its activated block
    /// contract is degenerate — the requested delivery cannot be
    /// provided (TIM-03 `ProcessBoundaryError::Unsupported`).
    CapabilityUnsupported,
    /// An offline build requires certified exact-class timing
    /// precision and the registered [`BoundaryDeclaration`]'s
    /// certified [`TimingPrecision`] is not exact-class (TIM-03
    /// `ProcessBoundaryError::OfflineUncertified`).
    OfflineUncertified,
    /// Authored state cannot be verified/restored by this fresh L1 connection.
    PresetState(PresetStateConnectError),
}

impl ProcessorConnectError {
    /// Deterministic [`RoutingFault`] mapping (design §fault table):
    /// `Unavailable`/`Lifecycle`/`CapabilityUnsupported` →
    /// `PluginUnavailable`, `Incompatible` →
    /// `UnsupportedFormatOrTimeMap`, `Invalid` → `InvalidRouting`,
    /// `OfflineUncertified` → `OfflineCapabilityMismatch`.
    #[must_use]
    pub const fn fault(self) -> RoutingFault {
        match self {
            Self::Unavailable
            | Self::Lifecycle
            | Self::CapabilityUnsupported
            | Self::PresetState(_) => RoutingFault::PluginUnavailable,
            Self::Incompatible => RoutingFault::UnsupportedFormatOrTimeMap,
            Self::Invalid => RoutingFault::InvalidRouting,
            Self::OfflineUncertified => RoutingFault::OfflineCapabilityMismatch,
        }
    }
}

/// generation 内の 1 processor に対応する live MIDI input の識別子。
///
/// このハンドルは `InputTx` そのものではなく、registry 内の generation
/// scoped slot を指す写し可能な証跡である。generation の lease が退役すると
/// slot は削除され、残ったハンドルは [`LiveMidiInputError::StaleGeneration`]
/// で fail-closed する。フィールドは非公開なので、呼び出し側が別 generation
/// の node へ向けたハンドルを構成することはできない。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LiveMidiInputHandle {
    generation: u64,
    processor: ProcessorId,
    node: NodeId,
}

impl LiveMidiInputHandle {
    /// この input slot を mint した routing generation。
    #[must_use]
    pub const fn generation(self) -> u64 {
        self.generation
    }

    /// input を opt-in した semantic processor。
    #[must_use]
    pub const fn processor(self) -> ProcessorId {
        self.processor
    }

    /// generation 内で attach された graph node。
    #[must_use]
    pub const fn node(self) -> NodeId {
        self.node
    }

    const fn key(self) -> LiveMidiInputKey {
        LiveMidiInputKey {
            generation: self.generation,
            processor: self.processor,
        }
    }
}

/// live input pump の失敗分類。
///
/// stale handle は backend error より先に返す。これは退役済み generation の
/// channel へイベントを送らないための fail-closed 契約である。
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum LiveMidiInputError {
    /// handle の generation/processor slot は既に退役した。
    StaleGeneration,
    /// backend subscription の `read` が失敗した。既に channel へ入った
    /// event は upstream `InputTx` 契約どおり配送済みとして残る。
    Input(DeviceError),
}

impl core::fmt::Display for LiveMidiInputError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::StaleGeneration => f.write_str("live MIDI input generation is stale"),
            Self::Input(error) => write!(f, "live MIDI input read failed: {error}"),
        }
    }
}

impl core::error::Error for LiveMidiInputError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Input(error) => Some(error),
            _ => None,
        }
    }
}

/// registry が観測した cumulative input カウンタ。
///
/// upstream `InputTx` の counter をそのまま写す。backend 側の drop と
/// unsupported vocabulary は別種の事象なので合計しない。
#[non_exhaustive]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct LiveMidiInputSnapshot {
    /// backend queue が `read` までに落とした event 数の累計。
    pub dropped_backend: u64,
    /// channel-voice vocabulary に写せなかった message 数の累計。
    pub unsupported_backend: u64,
    /// channel 側の空き待ちで `InputTx` staging に残っている event 数。
    pub deferred: usize,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct LiveMidiInputKey {
    generation: u64,
    processor: ProcessorId,
}

struct LiveMidiInputSlot {
    node: NodeId,
    tx: InputTx,
    live: Rc<Cell<bool>>,
}

/// `PluginHostProcessors` が generation lease と同じ寿命で管理する live
/// MIDI input registry。
///
/// composition root は engine へ host を渡す前に [`Self::clone`] しておき、
/// publish 済み generation と semantic processor から handle を引いて非RT
/// pump を駆動する。`InputTx` は expose せず、すべての pump は generation
/// scoped handle を再検査する。これにより generation 切替後の stale handle
/// が旧 instance へ誤配送することを structural に防ぐ。
///
/// **RT contract:** non-RT only。registry の `pump` は backend queue の
/// lock と bounded staging buffer を使い、RT callback 内では呼ばない。
#[derive(Clone)]
pub struct LiveMidiInputRegistry {
    slots: Rc<RefCell<BTreeMap<LiveMidiInputKey, LiveMidiInputSlot>>>,
}

impl LiveMidiInputRegistry {
    /// 空の registry。通常は [`PluginHostProcessors::live_input_registry`]
    /// から共有ハンドルを取得する。
    #[must_use]
    pub fn new() -> Self {
        Self {
            slots: Rc::new(RefCell::new(BTreeMap::new())),
        }
    }

    /// publish 済み generation と processor に対応する live handle を返す。
    /// input を opt-in していない processor、未接続 generation、退役済み
    /// generation では `None`。
    #[must_use]
    pub fn handle(&self, generation: u64, processor: ProcessorId) -> Option<LiveMidiInputHandle> {
        let key = LiveMidiInputKey {
            generation,
            processor,
        };
        self.slots.borrow().get(&key).and_then(|slot| {
            slot.live.get().then_some(LiveMidiInputHandle {
                generation,
                processor,
                node: slot.node,
            })
        })
    }

    /// 現在 live な handle を generation/processor 順で列挙する。
    #[must_use]
    pub fn handles(&self) -> Vec<LiveMidiInputHandle> {
        self.slots
            .borrow()
            .iter()
            .filter(|(_, slot)| slot.live.get())
            .map(|(key, slot)| LiveMidiInputHandle {
                generation: key.generation,
                processor: key.processor,
                node: slot.node,
            })
            .collect()
    }

    /// 1回分の non-RT pump を実行する。
    ///
    /// handle が指す `(generation, processor, node)` slot が live でなければ
    /// backend を読まずに [`LiveMidiInputError::StaleGeneration`] を返す。
    /// したがって generation 切替や detach 後に残ったハンドルから新規
    /// event は配送されない。
    ///
    /// # Errors
    /// [`LiveMidiInputError::StaleGeneration`] は handle が退役済みまたは
    /// 不明な場合、[`LiveMidiInputError::Input`] は backend `read` の
    /// 失敗を表す。
    pub fn pump(
        &self,
        handle: LiveMidiInputHandle,
        input: &mut dyn MidiInput,
    ) -> Result<PumpStats, LiveMidiInputError> {
        let key = handle.key();
        let mut slots = self.slots.borrow_mut();
        let Some(slot) = slots.get_mut(&key) else {
            return Err(LiveMidiInputError::StaleGeneration);
        };
        if slot.node != handle.node || !slot.live.get() {
            return Err(LiveMidiInputError::StaleGeneration);
        }
        slot.tx.pump(input).map_err(LiveMidiInputError::Input)
    }

    /// cumulative counter の snapshot。stale/unknown handle では `None`。
    #[must_use]
    pub fn snapshot(&self, handle: LiveMidiInputHandle) -> Option<LiveMidiInputSnapshot> {
        let key = handle.key();
        self.slots.borrow().get(&key).and_then(|slot| {
            (slot.node == handle.node && slot.live.get()).then_some(LiveMidiInputSnapshot {
                dropped_backend: slot.tx.dropped_backend(),
                unsupported_backend: slot.tx.unsupported_backend(),
                deferred: slot.tx.deferred(),
            })
        })
    }

    fn contains(&self, generation: u64, processor: ProcessorId) -> bool {
        self.slots.borrow().contains_key(&LiveMidiInputKey {
            generation,
            processor,
        })
    }

    fn insert(
        &self,
        generation: u64,
        processor: ProcessorId,
        node: NodeId,
        tx: InputTx,
    ) -> Option<LiveMidiInputLease> {
        let key = LiveMidiInputKey {
            generation,
            processor,
        };
        let live = Rc::new(Cell::new(true));
        let mut slots = self.slots.borrow_mut();
        if slots.contains_key(&key) {
            return None;
        }
        slots.insert(
            key,
            LiveMidiInputSlot {
                node,
                tx,
                live: Rc::clone(&live),
            },
        );
        drop(slots);
        Some(LiveMidiInputLease {
            registry: self.clone(),
            key,
            live,
        })
    }
}

impl Default for LiveMidiInputRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// attach 成功時に mint され、`ProcessorLease` の teardown に捕捉される
/// input slot の退役 token。drop は常に non-RT teardown の一部である。
struct LiveMidiInputLease {
    registry: LiveMidiInputRegistry,
    key: LiveMidiInputKey,
    live: Rc<Cell<bool>>,
}

impl Drop for LiveMidiInputLease {
    fn drop(&mut self) {
        // `pump` の再入で registry が借用中でも、先に live flag を倒す。
        // slot 削除に失敗しても後続 pump は必ず stale で止まる。
        self.live.set(false);
        if let Ok(mut slots) = self.registry.slots.try_borrow_mut() {
            slots.remove(&self.key);
        }
    }
}

/// Processor provisioning boundary — the only way semantic chain
/// processors reach the runtime graph.
///
/// **RT contract:** non-RT only. Implementations may run plugin
/// lifecycle hooks; they must return before the engine compiles.
pub trait ProcessorHost {
    /// Connects one semantic processor for `request`'s generation.
    ///
    /// # Errors
    /// [`ProcessorConnectError`] — the engine records `fault()` on the
    /// activation receipt and any already-minted leases drop (teardown)
    /// before the error propagates.
    fn connect(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<ProcessorConnection, ProcessorConnectError>;

    /// Connects and returns any scoped offline attestation beside the
    /// connection. Hosts without attestation evidence use this default;
    /// real plugin hosts override it so offline render does not need to
    /// reach through the type-erased RT processor.
    ///
    /// # Errors
    /// Same as [`Self::connect`].
    fn connect_with_offline_attestation(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        self.connect(request)
            .map(|connection| AttestedProcessorConnection {
                connection,
                offline_attestation: None,
            })
    }

    /// Connect with the revision-owned opaque preset state. Hosts that do
    /// not implement the exact-restore path must refuse an attached ref,
    /// not silently instantiate default state.
    ///
    /// # Errors
    /// Same as `connect`; an unsupported/missing state route is a refusal.
    fn connect_with_preset_state(
        &mut self,
        request: ProcessorConnectRequest,
        state: Option<&PluginPresetStateRef>,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        if state.is_some() {
            return Err(PresetStateConnectError::UnsupportedRoute.into());
        }
        self.connect(request)
    }

    /// Offline attestation is obtained after any authored state is restored.
    /// Default hosts refuse refs instead of dropping state authority.
    ///
    /// # Errors
    /// Same as `connect_with_offline_attestation`, or state refusal.
    fn connect_with_offline_attestation_and_preset_state(
        &mut self,
        request: ProcessorConnectRequest,
        state: Option<&PluginPresetStateRef>,
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        if state.is_some() {
            return Err(PresetStateConnectError::UnsupportedRoute.into());
        }
        self.connect_with_offline_attestation(request)
    }

    /// Vends a non-RT parameter endpoint for a retained instance.
    fn parameter_snapshot_endpoint(
        &self,
        _handle: PluginHandle,
    ) -> Option<PluginParameterSnapshotEndpoint> {
        None
    }

    /// host が generation lease と同期して管理する live MIDI input registry。
    /// input seam を持たない host は `None`。
    fn live_input_registry(&self) -> Option<LiveMidiInputRegistry> {
        None
    }

    /// The [`BoundarySessionSpec`] this host will attach `request`'s
    /// processor under — resolved from the same inputs `connect`
    /// projects onto `AttachConfig::{policy, budget}`. The engine
    /// calls this immediately before `connect` and carries the result
    /// to [`crate::ProcessorControl::boundary`], so a downstream
    /// [`crate::ProcessBoundarySession`] opens with the attach-time
    /// policy/budget the scheduler actually runs.
    ///
    /// Default `None` — hosts without a boundary declaration attach
    /// every processor undeclared. Implementations must return the
    /// same spec `connect` would project (a spec inconsistent with
    /// the real attach fails the session open closed downstream).
    /// Non-RT only.
    fn boundary_attach(&self, _request: &ProcessorConnectRequest) -> Option<BoundarySessionSpec> {
        None
    }

    /// Host-side capability generation — a deterministic change
    /// detector over the capability set this host can provision:
    /// boundary declarations, parameter catalogs, plugin factory /
    /// route registrations and any other registration state a build
    /// depends on staying put between `prepare` and `publish`.
    ///
    /// The engine folds this into its publish re-validation,
    /// `NoRebuild` equivalence probe and `reconcile` so host-side
    /// drift mints `RoutingFault::PluginCapabilityChanged` /
    /// `RoutingReconcileMismatch::CapabilityGeneration` instead of
    /// hiding behind the project fingerprint (which cannot see host
    /// state). Only *registration* mutations count — instances
    /// consumed by `connect` are part of the build the generation
    /// describes, not drift, so hosts whose provisioning evidence is
    /// fully consumed into the compiled plan (e.g.
    /// [`StaticProcessorHost`]) report the default `0`.
    ///
    /// Default `0` — hosts without observable capability state.
    /// Implementations must be cheap, deterministic and non-RT;
    /// equal capability state must yield equal values across calls.
    fn capability_generation(&self) -> u64 {
        0
    }
}

/// Headless/test host: a `ProcessorId → GraphProcessor` instance map.
/// `connect` consumes the instance (a failed build needs a fresh host,
/// same contract the old `RoutingDeps.processors` map had) and returns
/// a no-op lease — instances are caller-owned plain processors with
/// no host lifecycle to tear down.
#[derive(Default)]
pub struct StaticProcessorHost {
    instances: BTreeMap<ProcessorId, Box<dyn GraphProcessor>>,
}

impl StaticProcessorHost {
    /// An empty host — every chain processor connect reports
    /// [`ProcessorConnectError::Unavailable`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `processor` under `id`, replacing any prior entry.
    pub fn insert(&mut self, id: ProcessorId, processor: Box<dyn GraphProcessor>) {
        self.instances.insert(id, processor);
    }
}

impl ProcessorHost for StaticProcessorHost {
    fn connect(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        let processor = self
            .instances
            .remove(&request.processor.id)
            .ok_or(ProcessorConnectError::Unavailable)?;
        Ok(ProcessorConnection {
            processor,
            lease: ProcessorLease::noop(),
            control: None,
            state_handle: None,
        })
    }
}

/// The composition root's attach-time boundary declaration for one
/// semantic processor (TIM-03): the capability claims and delivery
/// consent/budget [`PluginHostProcessors::connect`] projects into
/// `AttachConfig::{policy, budget}` through
/// [`ProcessCapability::attach_delivery`].
///
/// `precision` is the certified [`TimingPrecision`] claim for the
/// instance — [`TimingPrecision::Unknown`] until measured; it is
/// never upgraded by assumption. `in_block` is the adapter-attested
/// [`InBlockTransportSupport`] (only `Verified` claims verified
/// in-block transport, per the upstream contract). `consent` is the
/// explicit degraded consent for realtime delivery — `None` attaches
/// `Exact`; `Some` attaches `Degraded` bounded by
/// `min(consent.max_deferral, budget.max_deferral)`. `budget` is the
/// node's bounded-work budget. Offline builds ignore `consent` —
/// delivery is always `Exact` and uncertified precision fails the
/// connect closed.
#[derive(Clone, Debug)]
pub struct BoundaryDeclaration {
    /// Certified timing precision for this instance.
    pub precision: TimingPrecision,
    /// Adapter-attested in-block transport support.
    pub in_block: InBlockTransportSupport,
    /// Explicit degraded consent for realtime delivery.
    pub consent: Option<DegradedConsent>,
    /// The node's bounded-work budget.
    pub budget: ScheduleBudget,
}

impl BoundaryDeclaration {
    /// Projects an exact-scope matrix lookup into the existing attach seam.
    ///
    /// The caller supplies the live scope and adapter attestation. Missing
    /// evidence leaves precision `Unknown`; this never grants degraded consent.
    #[must_use]
    pub fn from_matrix(
        matrix: &CapabilityMatrix,
        scope: &CapabilityScope,
        in_block: InBlockTransportSupport,
        budget: ScheduleBudget,
    ) -> Self {
        Self {
            precision: matrix
                .cell(scope)
                .map_or(TimingPrecision::Unknown, |cell| cell.precision(in_block)),
            in_block,
            consent: None,
            budget,
        }
    }
}

/// Real `ruviform-plugin-host` adapter. Owns (a shared handle to) one
/// [`PluginHost`]; every `connect` instantiates a fresh plugin
/// instance, drives it to `Processing`, attaches a bridge endpoint and
/// returns the [`PluginNode`](ruviform_audio_plugin_bridge::PluginNode)
/// plus a lease that tears the instance down on drop.
///
/// `!Send` by design — `PluginHost` is single-owner non-RT state.
pub struct PluginHostProcessors {
    host: Rc<RefCell<PluginHost>>,
    // Only successful actual fresh host connections mint these pins.
    // The existing generation lease retires the matching handle.
    readback_connections: Rc<RefCell<Vec<ReadbackConnection>>>,
    offline_attestation: Option<Box<OfflineAttestationSource>>,
    preset_state_store: Option<Rc<dyn PluginStateStore>>,
    /// TIM-03 attach-time boundary declarations keyed by semantic
    /// [`ProcessorId`] — processors without a declaration keep the
    /// legacy `Exact` + default-budget attach.
    boundaries: BTreeMap<ProcessorId, BoundaryDeclaration>,
    /// live MIDI input を opt-in した processor の attach config。
    /// registration drift は `registration_epoch` で publish gate に見える。
    inputs: BTreeMap<ProcessorId, InputConfig>,
    ranges: CertifiedRangeActivations,
    qualified_runners: BTreeMap<String, std::path::PathBuf>,
    /// production composition が登録した L1 out-of-process route の descriptor id。
    /// これらの route だけが `l1.frame_indexed_pcm.v1` を明示要求する。
    frame_indexed_pcm_routes: BTreeSet<String>,
    /// attach 済み input の generation lifetime registry。lease teardown
    /// と同じ境界で退役する。
    live_inputs: LiveMidiInputRegistry,
    /// Legacy static catalog registrations, not instance snapshot evidence.
    catalogs: BTreeMap<String, Vec<ParamInfo>>,
    /// Compatibility cell for pre-snapshot consumers.
    vendored: Rc<RefCell<crate::ParamCatalog>>,
    /// Registration-mutation epoch — bumped by every
    /// [`Self::register_boundary`]/[`Self::register_params`] call.
    /// Folded into [`ProcessorHost::capability_generation`] so
    /// adapter-owned registration drift (which `Scan` cannot see)
    /// moves the generation the engine pins at `prepare`.
    registration_epoch: u64,
}

#[derive(Clone)]
struct ReadbackConnection {
    restored: Option<Rc<preset_state::RestoredPreset>>,
    handle: PluginHandle,
    graph_generation: u64,
    max_frames: u32,
    horizon: Option<PcmHorizon>,
}

/// The actual attached endpoint selects the time domain. A short call
/// advances the frame-indexed clock only by its physical frame count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PcmHorizon {
    FrameIndexed { latency_frames: u64 },
    Legacy { lookahead_calls: u64 },
}

impl PcmHorizon {
    fn attached(surface: &FrameIndexedPcmSurface, max_frames: u32) -> Option<Self> {
        let latency = surface.endpoint_latency_frames();
        match surface.pcm_delivery_contract() {
            L1PcmDeliveryContract::FrameIndexedPcmV1 => {
                let budget = surface.budget()?;
                (budget.fixed_latency_frames() == latency && budget.max_frames() == max_frames)
                    .then_some(Self::FrameIndexed {
                        latency_frames: u64::from(latency),
                    })
            }
            L1PcmDeliveryContract::LegacyBlockCount
                if max_frames != 0 && latency.is_multiple_of(max_frames) =>
            {
                Some(Self::Legacy {
                    lookahead_calls: u64::from(latency / max_frames),
                })
            }
            _ => None,
        }
    }
}

type OfflineAttestationSource = dyn FnMut(
    &mut PluginHost,
    PluginHandle,
    &ProcessorConnectRequest,
    &AttachConfig,
) -> Option<OfflineRenderAttestation>;

type OfflineAttestationObserver<'a> = dyn FnMut(&mut PluginHost, PluginHandle, &ProcessorConnectRequest, &OfflineRenderAttestation)
    + 'a;

impl PluginHostProcessors {
    /// Wraps `host`. The same `Rc` is shared with every minted lease so
    /// teardown reaches the host regardless of which generation drops
    /// first.
    #[must_use]
    pub fn new(host: PluginHost) -> Self {
        Self {
            host: Rc::new(RefCell::new(host)),
            readback_connections: Rc::new(RefCell::new(Vec::new())),
            offline_attestation: None,
            preset_state_store: None,
            boundaries: BTreeMap::new(),
            inputs: BTreeMap::new(),
            ranges: CertifiedRangeActivations::default(),
            qualified_runners: BTreeMap::new(),
            frame_indexed_pcm_routes: BTreeSet::new(),
            live_inputs: LiveMidiInputRegistry::new(),
            catalogs: BTreeMap::new(),
            vendored: Rc::new(RefCell::new(BTreeMap::new())),
            registration_epoch: 0,
        }
    }

    /// Install the current Project bundle's trusted non-RT CAS resolver.
    /// Existing no-reference connections are unaffected. Registration drift
    /// invalidates outstanding prepared builds.
    pub fn set_preset_state_store(&mut self, store: Rc<dyn PluginStateStore>) {
        self.preset_state_store = Some(store);
        self.registration_epoch = self.registration_epoch.saturating_add(1);
    }

    /// Installs a trusted, non-RT source of scoped offline attestations.
    ///
    /// Offline connects invoke it for the freshly activated instance before
    /// `StartProcessing`, so the source can capture the actual initial state
    /// and bind its attestation to that instance. The bridge rechecks host
    /// provenance and attach geometry. The offline driver remains responsible
    /// for checking the runtime program digest and the rest of the render
    /// scope. Returning `None` leaves offline support `Unknown`; realtime
    /// connects never invoke the source.
    #[must_use]
    pub fn with_offline_attestation_source(
        mut self,
        source: impl FnMut(
            &mut PluginHost,
            PluginHandle,
            &ProcessorConnectRequest,
            &AttachConfig,
        ) -> Option<OfflineRenderAttestation>
        + 'static,
    ) -> Self {
        self.offline_attestation = Some(Box::new(source));
        self.registration_epoch = self.registration_epoch.saturating_add(1);
        self
    }

    /// Registers (or replaces) the TIM-03 [`BoundaryDeclaration`] for
    /// `processor`. Non-RT orchestration — takes effect on the next
    /// `connect` for that processor; other processors are unaffected.
    /// Every call bumps the registration epoch, so a declaration
    /// change between `prepare` and `publish` fails the publish as
    /// `PluginCapabilityChanged`.
    pub fn register_boundary(&mut self, processor: ProcessorId, declaration: BoundaryDeclaration) {
        self.boundaries.insert(processor, declaration);
        self.registration_epoch = self.registration_epoch.saturating_add(1);
    }

    /// Registers a measured L1 physical range, together with the processor's
    /// independent timing/consent policy. Invalid or replaced evidence never
    /// relaxes an already attached instance. Non-RT only.
    pub fn register_certified_process_range(
        &mut self,
        processor: ProcessorId,
        declaration: BoundaryDeclaration,
        range: CertifiedProcessRange,
    ) {
        self.ranges.register(processor, range);
        self.register_boundary(processor, declaration);
    }

    /// Live lease-scoped attestations used to restore the original geometry.
    #[must_use]
    pub fn certified_range_activations(&self) -> CertifiedRangeActivations {
        self.ranges.clone()
    }

    /// Registers (or replaces) the live-MIDI input leg for `processor`。
    ///
    /// 次の `connect` で `AttachConfig::input = Some(config)` を投影する。
    /// 未登録 processor は従来どおり `input = None` で、登録済みでも外した
    /// 既存 generation は影響を受けない。登録変更は registration epoch を
    /// 進め、prepare/publish 間の drift を `PluginCapabilityChanged` にする。
    pub fn register_input(&mut self, processor: ProcessorId, config: InputConfig) {
        self.inputs.insert(processor, config);
        self.registration_epoch = self.registration_epoch.saturating_add(1);
    }

    /// Removes `processor`'s live-input opt-in. Returns whether a registration existed.
    /// 既に attach 済みの generation は lease 退役まで live のまま残る。
    pub fn unregister_input(&mut self, processor: ProcessorId) -> bool {
        let removed = self.inputs.remove(&processor).is_some();
        if removed {
            self.registration_epoch = self.registration_epoch.saturating_add(1);
        }
        removed
    }

    /// The shared generation-scoped live-input registry. Clone it before boxing
    /// this host into an engine; every handle in it retires with the connection lease.
    #[must_use]
    pub fn live_input_registry(&self) -> LiveMidiInputRegistry {
        self.live_inputs.clone()
    }

    /// Registers (or replaces) a legacy static [`ParamInfo`] table for the plugin
    /// whose descriptor id is `plugin_id` — the same id
    /// [`ProcessorBinding::Resolved`] carries. Non-RT orchestration —
    /// takes effect on the next `connect` for instances of that
    /// plugin; other plugins are unaffected. Every call bumps the
    /// registration epoch (see [`Self::register_boundary`]).
    pub fn register_params(&mut self, plugin_id: &str, params: Vec<ParamInfo>) {
        self.catalogs.insert(plugin_id.to_owned(), params);
        self.registration_epoch = self.registration_epoch.saturating_add(1);
    }

    /// The catalog accumulated by successful `connect`s so far —
    /// `ProcessorId → ParamInfo` evidence vended through the host
    /// path. Cloned out of the shared cell; prefer
    /// [`Self::param_catalog_cell`] when the consumer must observe
    /// later connects (e.g. per-generation attach/sync).
    #[must_use]
    pub fn param_catalog(&self) -> crate::ParamCatalog {
        self.vendored.borrow().clone()
    }

    /// The shared catalog cell — clones handed to the composition
    /// root before the host is boxed into the engine keep reading the
    /// live accumulated catalog.
    #[must_use]
    pub fn param_catalog_cell(&self) -> Rc<RefCell<crate::ParamCatalog>> {
        Rc::clone(&self.vendored)
    }

    /// Resolves the [`BoundarySessionSpec`] for `request.processor`
    /// from its registered [`BoundaryDeclaration`] — `None` when
    /// undeclared (the legacy `Exact` + default-budget attach).
    /// `connect` projects the spec through
    /// [`ProcessCapability::attach_delivery`] and
    /// [`ProcessorHost::boundary_attach`] vends it verbatim, so the
    /// session inputs downstream consumers open with are exactly the
    /// attach-time inputs — one resolution site, no divergence.
    fn boundary_spec(
        &self,
        request: &ProcessorConnectRequest,
        process_config: &ProcessConfig,
    ) -> Option<BoundarySessionSpec> {
        let declaration = self.boundaries.get(&request.processor.id)?;
        let capability = ProcessCapability::from_process_config(
            process_config,
            declaration.in_block,
            declaration.precision,
        );
        let mode = match request.mode {
            BuildMode::Realtime => ExecutionMode::Realtime,
            BuildMode::Offline => ExecutionMode::OfflineExact,
        };
        Some(BoundarySessionSpec {
            capability,
            mode,
            consent: declaration.consent,
            budget: declaration.budget,
        })
    }

    /// Projects the registered [`BoundaryDeclaration`] for
    /// `request.processor` onto the attach-time delivery decision.
    /// `None` — no declaration: the legacy `Exact` +
    /// default-budget attach. `Some` — the oracle's
    /// [`ProcessCapability::attach_delivery`] verdict; boundary
    /// refusals fail the connect before any instance is minted.
    fn boundary_delivery(
        &self,
        request: &ProcessorConnectRequest,
        process_config: &ProcessConfig,
    ) -> Result<Option<AttachDelivery>, ProcessorConnectError> {
        self.boundary_spec(request, process_config)
            .map(|spec| {
                spec.capability
                    .attach_delivery(spec.mode, spec.consent, spec.budget)
            })
            .transpose()
            .map_err(|error| boundary_error(&error))
    }

    /// Shared access to the underlying host — tests/observers only;
    /// the engine never calls back through it. Do not hold a
    /// `borrow_mut` across engine calls: `connect` borrows the same
    /// cell and would panic.
    #[must_use]
    pub fn host(&self) -> Rc<RefCell<PluginHost>> {
        Rc::clone(&self.host)
    }

    /// Composition-root constructor (PC-C4 drain slice): wraps a
    /// fresh [`PluginHost`] with `factories` registered for
    /// `Scan`/`Instantiate`. Non-RT only — may allocate.
    #[must_use]
    pub fn product(factories: impl IntoIterator<Item = Box<dyn PluginFactory>>) -> Self {
        let mut host = PluginHost::new();
        for factory in factories {
            host.register_factory(factory);
        }
        Self::new(host)
    }

    /// Composition-root constructor for a mixed L0/L1 registry:
    /// in-process factories plus typed out-of-process route specs.
    /// The L1 [`OutOfProcessSpec`] is registered verbatim — descriptor,
    /// runner program/argv, lookahead, timeouts and isolation keep the
    /// upstream meaning; this adapter neither infers nor upgrades any
    /// timing precision from the route. Registration remains non-RT.
    ///
    /// # Errors
    ///
    /// [`HostError::DuplicatePluginId`] when an L1 route id was already
    /// claimed by either registration route.
    pub fn product_with_out_of_process(
        factories: impl IntoIterator<Item = Box<dyn PluginFactory>>,
        out_of_process: impl IntoIterator<Item = OutOfProcessSpec>,
    ) -> Result<Self, HostError> {
        let mut host = PluginHost::new();
        for factory in factories {
            host.register_factory(factory);
        }
        let mut frame_indexed_pcm_routes = BTreeSet::new();
        let mut qualified_runners = BTreeMap::new();
        for spec in out_of_process {
            if let Some(runner) = certified_range::qualified_runner(&spec) {
                qualified_runners.insert(spec.descriptor.id.to_owned(), runner);
            }
            frame_indexed_pcm_routes.insert(spec.descriptor.id.to_owned());
            host.register_out_of_process(spec)?;
        }
        let mut processors = Self::new(host);
        processors.frame_indexed_pcm_routes = frame_indexed_pcm_routes;
        processors.qualified_runners = qualified_runners;
        Ok(processors)
    }

    /// The periodic plugin→host report drain over the same shared
    /// host cell — hand to the app composition root so the control
    /// cadence can drive `drain_output_reports` without the app
    /// naming host types (PC-C4 drain slice, synvelis#101).
    #[must_use]
    pub fn report_drain(&self) -> PluginReportDrain {
        PluginReportDrain::new(Rc::clone(&self.host))
    }
}

/// An instance-scoped, non-RT parameter registry endpoint.
#[derive(Clone)]
pub struct PluginParameterSnapshotEndpoint {
    host: Rc<RefCell<PluginHost>>,
    handle: PluginHandle,
    fresh: Option<ReadbackConnection>,
}

impl PluginParameterSnapshotEndpoint {
    pub(crate) fn restored_preset(&self, generation: u64) -> Option<&preset_state::RestoredPreset> {
        self.fresh_report_bound(generation)?;
        self.fresh.as_ref()?.restored.as_deref()
    }

    pub(crate) fn fresh_report_bound(&self, graph_generation: u64) -> Option<u32> {
        let fresh = self.fresh.as_ref()?;
        (fresh.handle == self.handle && fresh.graph_generation == graph_generation)
            .then_some(fresh.max_frames)
    }

    pub(crate) fn is_report_source(&self, drain: &PluginReportDrain, handle: PluginHandle) -> bool {
        handle == self.handle && drain.is_for_host(&self.host)
    }

    pub(crate) fn pcm_horizon(&self, generation: u64) -> Option<PcmHorizon> {
        self.fresh_report_bound(generation)?;
        self.fresh.as_ref()?.horizon
    }

    /// Reads the published registry state without invoking the plugin's scan hook.
    ///
    /// # Errors
    /// Propagates host errors, including an invalid handle or unsupported wire peer.
    pub fn query(&self) -> Result<ParameterEnumerationStatus, HostError> {
        self.execute(HostCommand::GetParameterSnapshot {
            handle: self.handle,
        })
    }

    /// Explicitly asks the host to scan on the non-RT control plane.
    /// The caller must quiesce processing before invoking a scan.
    ///
    /// # Errors
    /// Propagates host and plugin scan errors without substituting static metadata.
    pub fn reenumerate(&self) -> Result<ParameterEnumerationStatus, HostError> {
        self.execute(HostCommand::ReenumerateParameters {
            handle: self.handle,
        })
    }

    fn execute(&self, command: HostCommand) -> Result<ParameterEnumerationStatus, HostError> {
        match self.host.borrow_mut().execute(command)? {
            HostReply::ParameterSnapshot { status } => Ok(status),
            _ => Err(HostError::PluginFailed),
        }
    }
}

/// Composition-root driver for the periodic plugin→host output
/// report drain (PC-C4 drain slice, synvelis#101).
///
/// Wraps the same shared `PluginHost` cell [`PluginHostProcessors`]
/// vends, so the app control cadence can run
/// [`crate::RoutingControlDispatch::drain_output_reports`] without
/// naming host types. `Clone` — the handle is a second `Rc` to the
/// one cell, never a second host.
///
/// **RT contract:** non-RT only —
/// `PluginHost::drain_output_reports` may allocate and take shared
/// locks; call from the UI/control cadence, never inside `process`.
#[derive(Clone)]
pub struct PluginReportDrain {
    host: Rc<RefCell<PluginHost>>,
}

impl PluginReportDrain {
    /// Handles are local to a host. Equal slots and generations alone
    /// cannot identify the source of parameter notices or reports.
    #[must_use]
    pub fn is_for_host(&self, host: &Rc<RefCell<PluginHost>>) -> bool {
        Rc::ptr_eq(&self.host, host)
    }

    pub(crate) fn pull_output_reports(
        &self,
        handle: PluginHandle,
        out: &mut Vec<ruviform_plugin_core::Event>,
    ) -> Result<ruviform_plugin_host::ReportDrain, HostError> {
        self.host.borrow_mut().drain_output_reports(handle, out)
    }

    pub(crate) fn pull_param_notices(
        &self,
        handle: PluginHandle,
        out: &mut Vec<ParamNotice>,
    ) -> Result<ruviform_plugin_host::ReportDrain, HostError> {
        self.host.borrow_mut().drain_param_notices(handle, out)
    }

    /// Wraps the shared host cell — composition roots obtain it via
    /// [`PluginHostProcessors::report_drain`].
    #[must_use]
    pub fn new(host: Rc<RefCell<PluginHost>>) -> Self {
        Self { host }
    }

    /// Runs one drain pass for `endpoints` against `dispatch` —
    /// generation/active-generation gating stays inside the
    /// dispatcher; this handle only supplies the host borrow. The
    /// pass covers plugin→host output reports and the production
    /// process-outcome channels — the parameter-notice leg needs the
    /// caller's `project` for authority-change handling and runs only
    /// through [`Self::drain_param_notices`] (standalone, the
    /// `ui_pump` pre-tick cadence) or [`Self::drain_with_project`]
    /// (combined pass), so this compatibility signature leaves
    /// plugin-side notices queued exactly like the pre-CTL-02 drain.
    /// Returns the typed [`crate::ReportDrainReport`] verbatim.
    #[must_use]
    pub fn drain(
        &self,
        dispatch: &mut crate::RoutingControlDispatch,
        endpoints: &[crate::plugin_state::PluginStateEndpoint],
        generation: u64,
        active_generation: Option<u64>,
    ) -> crate::ReportDrainReport {
        let mut report =
            dispatch.drain_actual_output_reports(endpoints, generation, active_generation, self);
        report.process_outcomes = dispatch.drain_process_outcomes(generation, active_generation);
        report
    }

    /// [`crate::RoutingControlDispatch::drain_param_notices`] alone —
    /// the parameter-notice leg without the output-report or
    /// process-outcome legs. `ui_pump` runs this *before* the control
    /// tick so a drained `RescanRequested` invalidates parameter
    /// authority ahead of write dispatch (synvelis#122); the
    /// remaining legs keep their post-tick position through
    /// [`Self::drain`]/[`Self::drain_with_project`]. Returns the
    /// typed [`crate::ParamNoticeDrainReport`] verbatim.
    #[must_use]
    pub fn drain_param_notices(
        &self,
        dispatch: &mut crate::RoutingControlDispatch,
        endpoints: &[crate::plugin_state::PluginStateEndpoint],
        generation: u64,
        active_generation: Option<u64>,
        project: &Project,
    ) -> crate::ParamNoticeDrainReport {
        dispatch.drain_actual_param_notices(endpoints, generation, active_generation, project, self)
    }

    /// [`Self::drain`] plus the parameter-notice leg (CTL-02 notice
    /// auto-sync): a drained `RescanRequested` re-queries the node's
    /// publication so structural invalidation fails writes closed
    /// before any later enumeration. `project` feeds the dispatch's
    /// authority-change handling on that leg — the same
    /// caller-supplied project convention `control_tick` and
    /// `control_fast_control` use. The legs' typed reports come back
    /// separately in [`crate::DrainPassReport`] — the notice evidence
    /// is never embedded in [`crate::ReportDrainReport`], whose
    /// all-public field set external struct literals rely on.
    #[must_use]
    pub fn drain_with_project(
        &self,
        dispatch: &mut crate::RoutingControlDispatch,
        endpoints: &[crate::plugin_state::PluginStateEndpoint],
        generation: u64,
        active_generation: Option<u64>,
        project: &Project,
    ) -> crate::DrainPassReport {
        // An untagged ParamValue drained in this pass may have been
        // emitted before a structural rescan. Publish invalidation first,
        // matching the separate pre-tick and post-tick production legs.
        let param_notices =
            self.drain_param_notices(dispatch, endpoints, generation, active_generation, project);
        crate::DrainPassReport {
            report: self.drain(dispatch, endpoints, generation, active_generation),
            param_notices,
        }
    }
}

impl PluginHostProcessors {
    /// Connect through the usual trusted attestation source and observe its
    /// result on the same Activated control owner, before `StartProcessing`.
    ///
    /// The per-connect observer cannot install an attestation. It is not
    /// called without an attestation or during a realtime connect. The
    /// bridge still determines whether the attestation is valid.
    ///
    /// # Errors
    /// Returns the same lifecycle, configuration or bridge failures as
    /// [`ProcessorHost::connect_with_offline_attestation`].
    pub fn connect_observing_offline_attestation(
        &mut self,
        request: &ProcessorConnectRequest,
        observe: impl FnMut(
            &mut PluginHost,
            PluginHandle,
            &ProcessorConnectRequest,
            &OfflineRenderAttestation,
        ),
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        self.connect_observing_offline_attestation_with_preset_state(request, None, observe)
    }

    /// Observe the attestation on the fresh owner AFTER exact authored
    /// state restoration and before `StartProcessing`. Never restore an
    /// old live instance on this connection path.
    ///
    /// # Errors
    /// State verification, host lifecycle or scoped attestation refusal.
    pub fn connect_observing_offline_attestation_with_preset_state(
        &mut self,
        request: &ProcessorConnectRequest,
        state: Option<&PluginPresetStateRef>,
        mut observe: impl FnMut(
            &mut PluginHost,
            PluginHandle,
            &ProcessorConnectRequest,
            &OfflineRenderAttestation,
        ),
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        self.connect_core(request, state, Some(&mut observe)).map(
            |(connection, offline_attestation)| AttestedProcessorConnection {
                connection,
                offline_attestation,
            },
        )
    }

    #[expect(clippy::too_many_lines)] // one instantiate/attach/lease-teardown ownership path
    fn connect_core(
        &mut self,
        request: &ProcessorConnectRequest,
        state: Option<&PluginPresetStateRef>,
        observer: Option<&mut OfflineAttestationObserver<'_>>,
    ) -> Result<(ProcessorConnection, Option<OfflineRenderAttestation>), ProcessorConnectError>
    {
        let ProcessorBinding::Resolved(plugin) = &request.processor.binding else {
            return Err(ProcessorConnectError::Unavailable);
        };
        let process_config = self.ranges.resolve(request)?;
        // TIM-03: the boundary declaration is evaluated before any
        // instance exists — a refused capability/precision fails the
        // connect with nothing to tear down.
        let delivery = self.boundary_delivery(request, &process_config)?;
        let input = self.inputs.get(&request.processor.id).copied();
        // `(generation, processor)` is the registry key. A duplicate connect
        // for the same key cannot own one authoritative input pump.
        if input.is_some()
            && self
                .live_inputs
                .contains(request.generation, request.processor.id)
        {
            return Err(ProcessorConnectError::Invalid);
        }
        let frame_indexed_pcm = self
            .frame_indexed_pcm_routes
            .contains(plugin.descriptor.as_str());
        let state = state
            .map(|reference| {
                PreparedStateAttach::read(request, reference, self.preset_state_store.as_deref())
            })
            .transpose()?;
        let mut host = self.host.borrow_mut();
        let handle = if state.is_some() {
            match host
                .instantiate_dedicated(&plugin.descriptor)
                .map_err(PresetStateConnectError::Isolation)?
            {
                HostReply::Instantiated { handle } => handle,
                _ => return Err(PresetStateConnectError::Isolation(HostError::PluginFailed).into()),
            }
        } else {
            instantiate(&mut host, plugin)?
        };
        let range_lease = match self.ranges.bind(
            request,
            &mut host,
            handle,
            self.qualified_runners.get(&plugin.descriptor),
        ) {
            Ok(lease) => lease,
            Err(error) => {
                teardown(&mut host, handle);
                return Err(error);
            }
        };
        // From here on the instance exists — every failure path must
        // run the same best-effort teardown before returning.
        let result = connect_attached(
            &mut host,
            handle,
            request,
            process_config,
            ConnectAttachmentInput {
                delivery,
                input,
                frame_indexed_pcm,
                offline_attestation: self.offline_attestation.as_deref_mut(),
                observer,
                state,
            },
        );
        match result {
            Ok((attached, restored)) => {
                let input_lease = match (input, attached.input_tx) {
                    (Some(_), Some(tx)) => {
                        if let Some(lease) = self.live_inputs.insert(
                            request.generation,
                            request.processor.id,
                            request.node,
                            tx,
                        ) {
                            Some(lease)
                        } else {
                            teardown(&mut host, handle);
                            return Err(ProcessorConnectError::Invalid);
                        }
                    }
                    (Some(_), None) => {
                        teardown(&mut host, handle);
                        return Err(ProcessorConnectError::Invalid);
                    }
                    (None, _) => None,
                };
                let readback_connections = Rc::clone(&self.readback_connections);
                readback_connections.borrow_mut().push(ReadbackConnection {
                    // A live input pump can mutate the instance independently.
                    restored: restored.filter(|_| input.is_none()).map(Rc::new),
                    handle,
                    graph_generation: request.generation,
                    max_frames: process_config.max_frames(),
                    horizon: PcmHorizon::attached(
                        &attached.frame_indexed_pcm,
                        process_config.max_frames(),
                    ),
                });
                let host_rc = Rc::clone(&self.host);
                let lease = ProcessorLease::new(move || {
                    // Retire the exact actual connection's readback before host teardown.
                    if let Ok(mut connections) = readback_connections.try_borrow_mut() {
                        connections.retain(|entry| entry.handle != handle);
                    }
                    // Retire the input slot before plugin teardown. Its drop
                    // is deliberately inside the same generation lease, so a
                    // stale registry handle stops pumping even while the old
                    // plugin instance is still being torn down.
                    drop(input_lease);
                    drop(range_lease);
                    // `try_borrow_mut`: a lease may drop while the host
                    // is mutably borrowed elsewhere only on a bug —
                    // teardown is best-effort and must never panic in
                    // `Drop`.
                    if let Ok(mut host) = host_rc.try_borrow_mut() {
                        teardown(&mut host, handle);
                    }
                });
                if let Some(params) = self.catalogs.get(&plugin.descriptor) {
                    self.vendored
                        .borrow_mut()
                        .insert(request.processor.id, params.clone());
                }
                let offline_attestation = attached.node.offline_attestation().cloned();
                Ok((
                    ProcessorConnection {
                        processor: Box::new(attached.node),
                        lease,
                        control: Some(attached.control),
                        state_handle: Some(handle),
                    },
                    offline_attestation,
                ))
            }
            Err(error) => {
                teardown(&mut host, handle);
                Err(error)
            }
        }
    }
}

impl ProcessorHost for PluginHostProcessors {
    fn parameter_snapshot_endpoint(
        &self,
        handle: PluginHandle,
    ) -> Option<PluginParameterSnapshotEndpoint> {
        let matches = self.readback_connections.borrow();
        let mut entries = matches.iter().filter(|entry| entry.handle == handle);
        let fresh = entries.next().cloned().filter(|_| entries.next().is_none());
        Some(PluginParameterSnapshotEndpoint {
            host: Rc::clone(&self.host),
            handle,
            fresh,
        })
    }

    fn live_input_registry(&self) -> Option<LiveMidiInputRegistry> {
        Some(self.live_inputs.clone())
    }

    fn connect(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        self.connect_core(&request, None, None)
            .map(|(connection, _)| connection)
    }

    fn connect_with_offline_attestation(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        self.connect_core(&request, None, None)
            .map(
                |(connection, offline_attestation)| AttestedProcessorConnection {
                    connection,
                    offline_attestation,
                },
            )
    }

    fn connect_with_preset_state(
        &mut self,
        request: ProcessorConnectRequest,
        state: Option<&PluginPresetStateRef>,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        self.connect_core(&request, state, None)
            .map(|(connection, _)| connection)
    }

    fn connect_with_offline_attestation_and_preset_state(
        &mut self,
        request: ProcessorConnectRequest,
        state: Option<&PluginPresetStateRef>,
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        self.connect_core(&request, state, None)
            .map(
                |(connection, offline_attestation)| AttestedProcessorConnection {
                    connection,
                    offline_attestation,
                },
            )
    }

    /// Vends the [`BoundarySessionSpec`] `connect` resolved for this
    /// request — the identical [`Self::boundary_spec`] inputs, so the
    /// spec a downstream session opens with always matches the
    /// `AttachConfig::{policy, budget}` the node was attached under.
    /// `ProcessConfig` construction mirrors `connect`'s (same
    /// sample-rate/max-frames derivation); a config `connect` would
    /// reject yields `None` here and the connect fails on its own.
    fn boundary_attach(&self, request: &ProcessorConnectRequest) -> Option<BoundarySessionSpec> {
        let process_config = self.ranges.resolve(request).ok()?;
        self.boundary_spec(request, &process_config)
    }

    /// FNV-1a fold over the registration epoch plus the composite
    /// host's audio `Scan` table — every audio factory/route
    /// registration in order, shadowed duplicates included, so drift
    /// registered through the shared [`Self::host`] handle (which
    /// bypasses the adapter's own counters) still moves the
    /// generation. Non-RT only; borrows the same host cell `connect`
    /// does, so it must not run while a `borrow_mut` is held (the
    /// same contract [`Self::host`] documents).
    fn capability_generation(&self) -> u64 {
        let mut hash = fnv_fold(
            0xcbf2_9ce4_8422_2325,
            &self.registration_epoch.to_le_bytes(),
        );
        let mut host = self.host.borrow_mut();
        if let Ok(HostReply::Scanned(descriptors)) = host.execute(HostCommand::Scan) {
            for descriptor in &descriptors {
                for field in [
                    descriptor.id,
                    descriptor.name,
                    descriptor.vendor,
                    descriptor.version,
                ] {
                    hash = fnv_fold(hash, field.as_bytes());
                }
                for feature in descriptor.features {
                    hash = fnv_fold(hash, feature.as_bytes());
                }
            }
        }
        hash
    }
}

/// FNV-1a byte fold — the same non-cryptographic change-detector
/// contract [`synvelis_project::routing_fingerprint`] documents:
/// deterministic across processes, collisions possible in principle,
/// never a cryptographic identity.
fn fnv_fold(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// `Instantiate` + the three lifecycle commands up to
/// `StartProcessing`. Any failure before `attach` maps through
/// [`host_error`]; the caller owns teardown of `handle`.
struct ConnectAttachmentInput<'a, 'o> {
    delivery: Option<AttachDelivery>,
    input: Option<InputConfig>,
    frame_indexed_pcm: bool,
    offline_attestation: Option<&'a mut OfflineAttestationSource>,
    observer: Option<&'a mut OfflineAttestationObserver<'o>>,
    state: Option<PreparedStateAttach>,
}

fn connect_attached(
    host: &mut PluginHost,
    handle: PluginHandle,
    request: &ProcessorConnectRequest,
    process_config: ProcessConfig,
    attachment: ConnectAttachmentInput<'_, '_>,
) -> Result<
    (
        ruviform_audio_plugin_bridge::Attached,
        Option<preset_state::RestoredPreset>,
    ),
    ProcessorConnectError,
> {
    let ConnectAttachmentInput {
        delivery,
        input,
        frame_indexed_pcm,
        offline_attestation,
        observer,
        state,
    } = attachment;
    exec(host, HostCommand::Initialize { handle }).map_err(lifecycle)?;
    exec(
        host,
        HostCommand::Activate {
            handle,
            config: process_config,
        },
    )
    .map_err(lifecycle)?;
    let restored = state.map(|state| state.restore(host, handle)).transpose()?;
    let source = offline_attestation.filter(|_| request.mode == BuildMode::Offline);
    if source.is_none() {
        exec(host, HostCommand::StartProcessing { handle }).map_err(lifecycle)?;
    }
    let bounds = EndpointBounds {
        max_frames: process_config.max_frames(),
        channels: request.port_format.layout.channels(),
    };
    let frame_base = TimeBase::sample_rate(request.port_format.sample_rate.get())
        .map_err(|_| ProcessorConnectError::Invalid)?;
    // TIM-03: a projected delivery installs its policy/budget;
    // undeclared processors keep the legacy Exact/default attach.
    let (policy, budget) = delivery.map_or_else(
        || (DeliveryPolicy::Exact, ScheduleBudget::default()),
        |delivery| (delivery.policy, delivery.budget),
    );
    let config = AttachConfig {
        buses: semantic_buses(request)?,
        port_format: request.port_format,
        bounds,
        process_config,
        frame_base,
        policy,
        budget,
        input,
    };
    let attestation = if let Some(source) = source {
        let attestation = source(host, handle, request, &config);
        if let (Some(observer), Some(attestation)) = (observer, attestation.as_ref()) {
            observer(host, handle, request, attestation);
        }
        exec(host, HostCommand::StartProcessing { handle }).map_err(lifecycle)?;
        attestation
    } else {
        None
    };
    let options = if frame_indexed_pcm {
        AttachOptions::frame_indexed_pcm_v1()
    } else {
        AttachOptions::legacy()
    };
    let attached = match attestation {
        Some(attestation) => attach_with_offline_attestation_and_options(
            host,
            handle,
            &config,
            &attestation,
            options,
        ),
        None => attach_with_options(host, handle, &config, options),
    }
    .map_err(|error| attach_error(&error))?;
    // upstream attach currently always honors this pair. Validate at the
    // seam anyway: a silently missing input half must fail closed rather
    // than minting a processor that can never be pumped.
    if config.input.is_some() != attached.input_tx.is_some() {
        return Err(ProcessorConnectError::Invalid);
    }
    Ok((attached, restored))
}

/// `Instantiate { plugin_id }` → handle. Unknown/exhausted plugin
/// supply is [`ProcessorConnectError::Unavailable`]; other host
/// rejections are [`ProcessorConnectError::Lifecycle`].
fn instantiate(
    host: &mut PluginHost,
    plugin: &PluginRef,
) -> Result<PluginHandle, ProcessorConnectError> {
    match host.execute(HostCommand::Instantiate {
        plugin_id: plugin.descriptor.clone(),
    }) {
        Ok(HostReply::Instantiated { handle }) => Ok(handle),
        Ok(_) => Err(ProcessorConnectError::Lifecycle),
        Err(error) => Err(match error {
            HostError::UnknownPluginId | HostError::InstanceLimit => {
                ProcessorConnectError::Unavailable
            }
            _ => ProcessorConnectError::Lifecycle,
        }),
    }
}

/// Executes a command that must answer `HostReply::Ok`.
fn exec(host: &mut PluginHost, command: HostCommand) -> Result<HostReply, HostError> {
    host.execute(command).and_then(|reply| match reply {
        HostReply::Ok => Ok(reply),
        _ => Err(HostError::Failed),
    })
}

/// Lifecycle-command failure → `Lifecycle` fault class (a plugin
/// that refuses `Initialize`/`Activate`/`StartProcessing` is
/// unavailable to this build, not a format problem).
fn lifecycle(_error: HostError) -> ProcessorConnectError {
    ProcessorConnectError::Lifecycle
}

/// TIM-03 boundary refusal → connect error.
/// [`ProcessCapability::attach_delivery`] can only produce
/// `Unsupported`/`OfflineUncertified`; any future variant fails
/// closed as `Invalid`.
fn boundary_error(error: &ProcessBoundaryError) -> ProcessorConnectError {
    match error {
        ProcessBoundaryError::Unsupported { .. } => ProcessorConnectError::CapabilityUnsupported,
        ProcessBoundaryError::OfflineUncertified { .. } => {
            ProcessorConnectError::OfflineUncertified
        }
        _ => ProcessorConnectError::Invalid,
    }
}

/// `attach` failure mapping: bus-table/bounds disagreement is
/// `Incompatible`; a host-side endpoint refusal is `Unavailable`;
/// every other known or future variant fails closed as `Lifecycle`.
fn attach_error(error: &AttachError) -> ProcessorConnectError {
    match error {
        AttachError::Bus(_) | AttachError::BoundsMismatch => ProcessorConnectError::Incompatible,
        AttachError::InputConfig => ProcessorConnectError::Invalid,
        AttachError::Host(HostError::EndpointUnavailable) => ProcessorConnectError::Unavailable,
        // `AttachError` is `#[non_exhaustive]` — an unknown future
        // variant fails closed as a lifecycle rejection.
        _ => ProcessorConnectError::Lifecycle,
    }
}

/// Semantic ports → declared [`BusDescriptor`]s, preserving
/// `port_ids` order — the bridge pairs the k-th input/output bus
/// with the k-th same-direction `NodeIo` port, which is exactly the
/// order `emit_processor_node` emitted the graph spec in.
fn semantic_buses(
    request: &ProcessorConnectRequest,
) -> Result<Vec<BusDescriptor>, ProcessorConnectError> {
    if request.ports.is_empty() {
        return Err(ProcessorConnectError::Invalid);
    }
    let mut buses = Vec::with_capacity(request.ports.len());
    for port in &request.ports {
        if port.owner != synvelis_project::PortOwner::Processor(request.processor.id)
            || port.domain != synvelis_project::SignalDomain::Audio
        {
            return Err(ProcessorConnectError::Invalid);
        }
        let (direction, role) = match (port.direction, port.role) {
            (PortDirection::Input, PortRole::Main) => (BusDirection::Input, BusRole::Main),
            (PortDirection::Input, PortRole::Sidechain) => {
                (BusDirection::Input, BusRole::Sidechain)
            }
            (PortDirection::Output, PortRole::Main) => (BusDirection::Output, BusRole::Main),
            // `PortRole`/`PortDirection` are non-exhaustive upstream —
            // an unknown combination cannot be declared honestly.
            _ => return Err(ProcessorConnectError::Invalid),
        };
        buses.push(BusDescriptor {
            direction,
            layout: request.port_format.layout,
            name: "",
            role,
            enabled: true,
        });
    }
    Ok(buses)
}

/// Best-effort reverse lifecycle: stop processing, deactivate,
/// destroy. Every step's result is ignored — teardown must never
/// panic or block; a failed step leaves the host's own state machine
/// to reject the next one.
fn teardown(host: &mut PluginHost, handle: PluginHandle) {
    for command in [
        HostCommand::StopProcessing { handle },
        HostCommand::Deactivate { handle },
        HostCommand::Destroy { handle },
    ] {
        let _ = host.execute(command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruviform_plugin_core::PluginDescriptor;

    const L1_DESCRIPTOR: PluginDescriptor = PluginDescriptor {
        id: "org.synvelis.test.frame-indexed-l1",
        name: "Frame Indexed L1",
        vendor: "Synvelis",
        version: "0.1.0",
        features: &[],
    };

    fn l1_spec() -> OutOfProcessSpec {
        OutOfProcessSpec::new(L1_DESCRIPTOR, std::ffi::OsString::from("unused-runner"))
    }

    #[test]
    fn product_l1_route_is_the_frame_indexed_opt_in_route() {
        let processors = PluginHostProcessors::product_with_out_of_process(
            Vec::<Box<dyn PluginFactory>>::new(),
            vec![l1_spec()],
        )
        .unwrap();

        assert!(
            processors
                .frame_indexed_pcm_routes
                .contains(L1_DESCRIPTOR.id)
        );
        assert!(
            !processors
                .frame_indexed_pcm_routes
                .contains("org.synvelis.test.in-process")
        );
    }

    #[test]
    fn manual_l1_registration_is_not_implicitly_upgraded() {
        let mut host = PluginHost::new();
        host.register_out_of_process(l1_spec()).unwrap();

        let processors = PluginHostProcessors::new(host);

        assert!(processors.frame_indexed_pcm_routes.is_empty());
    }
}

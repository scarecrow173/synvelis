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

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use ruviform_audio::typed::GraphProcessor;
use ruviform_audio_core::AudioFormat;
use ruviform_audio_plugin_bridge::{
    AttachConfig, AttachError, OfflineRenderAttestation, PluginNodeControl, attach,
    attach_with_offline_attestation,
};
use ruviform_graph::NodeId;
use ruviform_media_core::{DeliveryPolicy, InBlockTransportSupport, ScheduleBudget, TimeBase};
use ruviform_plugin_core::{
    BusDescriptor, BusDirection, BusRole, ParamInfo, ParameterEnumerationStatus, PluginFactory,
    ProcessConfig,
};
use ruviform_plugin_host::{
    EndpointBounds, HostCommand, HostError, HostReply, OutOfProcessSpec, PluginHandle, PluginHost,
};

use synvelis_project::{
    BuildMode, PluginRef, PortDirection, PortRole, Processor, ProcessorBinding, ProcessorId,
    RoutingFault, SemanticPort,
};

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
    /// (wrong-plugin 0 by construction).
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
            Self::Unavailable | Self::Lifecycle | Self::CapabilityUnsupported => {
                RoutingFault::PluginUnavailable
            }
            Self::Incompatible => RoutingFault::UnsupportedFormatOrTimeMap,
            Self::Invalid => RoutingFault::InvalidRouting,
            Self::OfflineUncertified => RoutingFault::OfflineCapabilityMismatch,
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

    /// Vends a non-RT parameter endpoint for a retained instance.
    fn parameter_snapshot_endpoint(
        &self,
        _handle: PluginHandle,
    ) -> Option<PluginParameterSnapshotEndpoint> {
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
    offline_attestation: Option<Box<OfflineAttestationSource>>,
    /// TIM-03 attach-time boundary declarations keyed by semantic
    /// [`ProcessorId`] — processors without a declaration keep the
    /// legacy `Exact` + default-budget attach.
    boundaries: BTreeMap<ProcessorId, BoundaryDeclaration>,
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

type OfflineAttestationSource = dyn FnMut(
    &mut PluginHost,
    PluginHandle,
    &ProcessorConnectRequest,
    &AttachConfig,
) -> Option<OfflineRenderAttestation>;

impl PluginHostProcessors {
    /// Wraps `host`. The same `Rc` is shared with every minted lease so
    /// teardown reaches the host regardless of which generation drops
    /// first.
    #[must_use]
    pub fn new(host: PluginHost) -> Self {
        Self {
            host: Rc::new(RefCell::new(host)),
            offline_attestation: None,
            boundaries: BTreeMap::new(),
            catalogs: BTreeMap::new(),
            vendored: Rc::new(RefCell::new(BTreeMap::new())),
            registration_epoch: 0,
        }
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
        for spec in out_of_process {
            host.register_out_of_process(spec)?;
        }
        Ok(Self::new(host))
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
}

impl PluginParameterSnapshotEndpoint {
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
    /// Wraps the shared host cell — composition roots obtain it via
    /// [`PluginHostProcessors::report_drain`].
    #[must_use]
    pub fn new(host: Rc<RefCell<PluginHost>>) -> Self {
        Self { host }
    }

    /// Runs one `drain_output_reports` pass for `endpoints` against
    /// `dispatch` — generation/active-generation gating stays inside
    /// the dispatcher; this handle only supplies the host borrow.
    /// Returns the typed [`crate::ReportDrainReport`] verbatim.
    #[must_use]
    pub fn drain(
        &self,
        dispatch: &mut crate::RoutingControlDispatch,
        endpoints: &[crate::plugin_state::PluginStateEndpoint],
        generation: u64,
        active_generation: Option<u64>,
    ) -> crate::ReportDrainReport {
        dispatch.drain_output_reports(
            endpoints,
            generation,
            active_generation,
            &mut |handle: PluginHandle, out: &mut Vec<ruviform_plugin_core::Event>| {
                self.host.borrow_mut().drain_output_reports(handle, out)
            },
        )
    }
}

impl PluginHostProcessors {
    fn connect_core(
        &mut self,
        request: &ProcessorConnectRequest,
    ) -> Result<(ProcessorConnection, Option<OfflineRenderAttestation>), ProcessorConnectError>
    {
        let ProcessorBinding::Resolved(plugin) = &request.processor.binding else {
            return Err(ProcessorConnectError::Unavailable);
        };
        let max_frames = request.max_frames;
        if max_frames == 0 {
            return Err(ProcessorConnectError::Invalid);
        }
        let process_config = ProcessConfig::new(request.port_format.sample_rate, 1, max_frames)
            .map_err(|_| ProcessorConnectError::Invalid)?;
        // TIM-03: the boundary declaration is evaluated before any
        // instance exists — a refused capability/precision fails the
        // connect with nothing to tear down.
        let delivery = self.boundary_delivery(request, &process_config)?;
        let mut host = self.host.borrow_mut();
        let handle = instantiate(&mut host, plugin)?;
        // From here on the instance exists — every failure path must
        // run the same best-effort teardown before returning.
        let result = connect_attached(
            &mut host,
            handle,
            request,
            process_config,
            delivery,
            self.offline_attestation.as_deref_mut(),
        );
        match result {
            Ok(attached) => {
                let host_rc = Rc::clone(&self.host);
                let lease = ProcessorLease::new(move || {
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
        Some(PluginParameterSnapshotEndpoint {
            host: Rc::clone(&self.host),
            handle,
        })
    }

    fn connect(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        self.connect_core(&request)
            .map(|(connection, _)| connection)
    }

    fn connect_with_offline_attestation(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        self.connect_core(&request)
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
        if request.max_frames == 0 {
            return None;
        }
        let process_config =
            ProcessConfig::new(request.port_format.sample_rate, 1, request.max_frames).ok()?;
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
fn connect_attached(
    host: &mut PluginHost,
    handle: PluginHandle,
    request: &ProcessorConnectRequest,
    process_config: ProcessConfig,
    delivery: Option<AttachDelivery>,
    offline_attestation: Option<&mut OfflineAttestationSource>,
) -> Result<ruviform_audio_plugin_bridge::Attached, ProcessorConnectError> {
    exec(host, HostCommand::Initialize { handle }).map_err(lifecycle)?;
    exec(
        host,
        HostCommand::Activate {
            handle,
            config: process_config,
        },
    )
    .map_err(lifecycle)?;
    let source = offline_attestation.filter(|_| request.mode == BuildMode::Offline);
    if source.is_none() {
        exec(host, HostCommand::StartProcessing { handle }).map_err(lifecycle)?;
    }
    let bounds = EndpointBounds {
        max_frames: request.max_frames,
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
        input: None,
    };
    let attestation = if let Some(source) = source {
        let attestation = source(host, handle, request, &config);
        exec(host, HostCommand::StartProcessing { handle }).map_err(lifecycle)?;
        attestation
    } else {
        None
    };
    match attestation {
        Some(attestation) => attach_with_offline_attestation(host, handle, &config, &attestation),
        None => attach(host, handle, &config),
    }
    .map_err(|error| attach_error(&error))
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

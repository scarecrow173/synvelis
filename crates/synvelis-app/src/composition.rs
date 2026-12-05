//! Production composition root for the session routing engine and
//! its control surface (PC-C4 drain slice, synvelis#101).
//!
//! [`compose_routing_engine`] is the single place the product turns
//! "plugin registry + engine geometry" into a live
//! [`SessionRoutingEngine`] attached to [`SynvelisApp`]: it builds
//! [`PluginHostProcessors`] over a fresh `PluginHost`
//! ([`PluginHostProcessors::product`]), vends a parameter snapshot endpoint
//! for each connected instance, hands the [`PluginReportDrain`] handle
//! to the engine/app pair, and
//! attaches the engine as the session's
//! [`EnginePort`](synvelis_workspace::EnginePort). The app and
//! the entry binaries never name `PluginHost` — the shared
//! parameter registry stays inside the host.
//!
//! Project recreate (`project.new`/`project.open`) detaches the
//! engine and clears the drain registration; re-composition for the
//! new session's media root is the deferred project-switch engine
//! wiring slice (SF-03 slice 5), not this root's job.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use ruviform_audio_core::SampleRate;
use ruviform_plugin_core::{
    GuiSize, LifecycleState, ParamInfo, ParamNotice, ParameterEnumerationStatus, ParentSlotLease,
    PluginEditorSessionId, PluginFactory, PluginProvenance, ProcessConfig, StateCaptureMode,
    StateCaptureOutcome, wire,
};
use ruviform_plugin_host::{
    AttachMode, AudioCounterSnapshot, EditorCapabilities, EditorOpError, EditorSessionOps,
    EditorSize, FailureCause, HostCommand, HostError, HostNotification, HostReply, LeaseRedeemer,
    OutOfProcessSpec, PluginHandle, PluginHost, ReportDrain, Support as EditorSupport,
};

use synvelis_player::host::{
    AttestedProcessorConnection, BoundaryDeclaration, PluginHostProcessors,
    PluginParameterSnapshotEndpoint, PluginReportDrain,
};
use synvelis_player::process_boundary::BoundarySessionSpec;
use synvelis_player::{
    LiveMidiInputRegistry, ProcessorConnectError, ProcessorConnectRequest, ProcessorConnection,
    ProcessorHost,
};
use synvelis_project::{
    BuildBudget, BuildMode, ProbeTracePort, ProcessorBinding, ProcessorId, Project,
    RoutingActivationState, RuntimeClockEpochRef, RuntimeInstanceId,
};
use synvelis_workspace::script_editor::{
    AnalyzeRequest, AnalyzeResult, AnalyzerDescriptor, AnalyzerError, ScriptEditorAuthority,
};

use crate::SynvelisApp;
use crate::engine::{
    SessionEngineConfig, SessionRoutingBackend, SessionRoutingControl, SessionRoutingEngine,
    SessionRoutingSplit,
};
use crate::midi_input::{LiveMidiInputOwner, LiveMidiInputSubscriptions};
use crate::plugin_dock::{PluginEditorHost, PluginEditorResolution};
use synvelis_player::StablePluginInstanceId;
use synvelis_player::{lowering::EngineConfig, plugin_state::PluginStateEndpoint};

/// Script editor analyzer composition failures that make the product
/// truth itself invalid. Analyzer connection failures are deliberately
/// not represented here: they stay in the analyzer port's typed error
/// vocabulary so the app can boot while the analyzer reports
/// unavailable/unsupported/rejected honestly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptEditorCompositionError {
    /// The live capability registry -> canonical surface -> script API
    /// model capture failed.
    Discovery(String),
    /// The fixed analyzer registry rejected its single Luau registration.
    AnalyzerRegistration(String),
    /// The script API model could not generate the Luau definitions the
    /// editor authority injects.
    ApiModel(String),
}

impl std::fmt::Display for ScriptEditorCompositionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Discovery(message) => write!(f, "script discovery composition failed: {message}"),
            Self::AnalyzerRegistration(message) => {
                write!(f, "script analyzer registration failed: {message}")
            }
            Self::ApiModel(message) => write!(f, "script API model composition failed: {message}"),
        }
    }
}

impl std::error::Error for ScriptEditorCompositionError {}

type ScriptEditorAnalyze =
    Box<dyn Fn(&AnalyzeRequest) -> Result<(AnalyzeResult, AnalyzerDescriptor), AnalyzerError>>;

/// Composes the production Script Editor analyzer authority.
///
/// The model is captured through `synvelis-automation`'s production
/// discovery truth API (`capture_discovery_script_model`); no fixture
/// surface, hand-written snapshot, or CLI adapter dependency is
/// admitted here. The analyzer path goes through `AnalyzerRegistry`,
/// keeping language, capability, and contract-version resolution in
/// the automation crate instead of duplicating those fail-closed rules
/// in app composition.
///
/// `LuauAnalyzer::connect(true)` advertises completion because editor
/// documents may pass a cursor. A connect failure is captured in the
/// authority closure as the original typed analyzer error: the runtime
/// can still boot, while analysis reports the honest analyzer state.
///
/// # Errors
/// [`ScriptEditorCompositionError`] when live registry capture, fixed
/// analyzer registration, or model/definition generation fails. Native
/// analyzer connection errors are instead preserved in the returned
/// authority's typed analyzer outcome.
pub fn compose_script_editor_authority()
-> Result<ScriptEditorAuthority, ScriptEditorCompositionError> {
    let model = synvelis_automation::capture_discovery_script_model()
        .map_err(|e| ScriptEditorCompositionError::Discovery(e.to_string()))?;

    let analyze: ScriptEditorAnalyze = match synvelis_script_luau::LuauAnalyzer::connect(true) {
        Ok(analyzer) => {
            let mut registry = synvelis_automation::AnalyzerRegistry::new();
            registry
                .register(Box::new(analyzer))
                .map_err(|e| ScriptEditorCompositionError::AnalyzerRegistration(e.to_string()))?;
            Box::new(move |request| registry.analyze_described(request))
        }
        Err(error) => Box::new(move |_request| Err(error.clone())),
    };

    ScriptEditorAuthority::new(&model, analyze)
        .map_err(|e| ScriptEditorCompositionError::ApiModel(e.to_string()))
}

/// live input subscription を持つ場合だけ使う processor host adapter。
///
/// provisioning は `PluginHostProcessors` へ委譲し、新しく attach された
/// node の one-shot control を routing control surface へ渡す前に、
/// subscription の timestamp anchor を queue へ publish する。message は
/// callback head で適用されるため、input leg は anchor 未設定の stampを
/// 受け付けない。
struct LiveInputProcessorHost {
    inner: PluginHostProcessors,
    anchors: BTreeMap<ProcessorId, ruviform_media_core::ClockAnchor>,
}

impl LiveInputProcessorHost {
    fn new(
        inner: PluginHostProcessors,
        anchors: BTreeMap<ProcessorId, ruviform_media_core::ClockAnchor>,
    ) -> Self {
        Self { inner, anchors }
    }

    fn publish_anchor(
        &self,
        processor: ProcessorId,
        connection: &mut ProcessorConnection,
    ) -> Result<(), ProcessorConnectError> {
        let Some(anchor) = self.anchors.get(&processor) else {
            return Ok(());
        };
        let control = connection
            .control
            .as_mut()
            .ok_or(ProcessorConnectError::Invalid)?;
        control
            .set_clock_anchor(Some(*anchor))
            .map_err(|_| ProcessorConnectError::Lifecycle)
    }
}

impl ProcessorHost for LiveInputProcessorHost {
    fn connect(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        let processor = request.processor.id;
        let mut connection = self.inner.connect(request)?;
        self.publish_anchor(processor, &mut connection)?;
        Ok(connection)
    }

    fn connect_with_offline_attestation(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        let processor = request.processor.id;
        let mut attested = self.inner.connect_with_offline_attestation(request)?;
        self.publish_anchor(processor, &mut attested.connection)?;
        Ok(attested)
    }

    fn parameter_snapshot_endpoint(
        &self,
        handle: PluginHandle,
    ) -> Option<PluginParameterSnapshotEndpoint> {
        self.inner.parameter_snapshot_endpoint(handle)
    }

    fn live_input_registry(&self) -> Option<LiveMidiInputRegistry> {
        Some(self.inner.live_input_registry())
    }

    fn boundary_attach(&self, request: &ProcessorConnectRequest) -> Option<BoundarySessionSpec> {
        self.inner.boundary_attach(request)
    }

    fn capability_generation(&self) -> u64 {
        self.inner.capability_generation()
    }
}

/// One product plugin registration for [`compose_routing_engine`]:
/// the factory the host instantiates for `Scan`/`Instantiate`.
pub struct ProductPlugin {
    /// Factory registered on the host.
    pub factory: Box<dyn PluginFactory>,
    /// Legacy pre-attach metadata retained for source compatibility.
    /// Production binding ignores it and reads the instance's host snapshot.
    pub params: Vec<ParamInfo>,
}

/// One product out-of-process (L1) plugin route registration for
/// [`compose_routing_engine_with_out_of_process`]. The spec is passed
/// to `PluginHost::register_out_of_process` verbatim: the composition
/// root does not reinterpret the descriptor, runner program/argv,
/// lookahead, timeout or isolation fields, and never upgrades an L1
/// route to a precision-exact claim.
pub struct ProductOutOfProcessPlugin {
    /// Out-of-process route registered on the host.
    pub spec: OutOfProcessSpec,
    /// Legacy pre-attach metadata retained for source compatibility.
    /// Production binding ignores it and reads the instance's host snapshot.
    pub params: Vec<ParamInfo>,
}

trait PublishedPluginStateEndpoints {
    fn active_plugin_state_endpoints(&self) -> Option<(u64, Vec<PluginStateEndpoint>)>;
}

impl<B: SessionRoutingBackend + ProbeTracePort> PublishedPluginStateEndpoints
    for SessionRoutingEngine<B>
{
    fn active_plugin_state_endpoints(&self) -> Option<(u64, Vec<PluginStateEndpoint>)> {
        let receipt = self.receipt()?;
        let RoutingActivationState::Active { generation, .. } = receipt.state else {
            return None;
        };
        Some((generation, self.plugin_state_handles(generation)))
    }
}

/// Coverage mismatch observed while binding one active generation for
/// plugin-state capture. These are wiring facts, not capture successes.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum PluginStateCoverageIssue {
    /// A live project processor has no endpoint in the active generation.
    ProjectProcessorWithoutEndpoint {
        /// Semantic processor missing from the endpoint set.
        processor_id: ProcessorId,
    },
    /// The active generation vended an endpoint with no matching project processor.
    EndpointWithoutProjectProcessor {
        /// Semantic processor named by the endpoint.
        processor_id: ProcessorId,
        /// Host handle slot.
        handle_slot: u32,
        /// Host handle generation.
        handle_generation: u16,
    },
    /// The project processor binding is unresolved.
    ProjectBindingUnresolved {
        /// Semantic processor whose binding is unresolved.
        processor_id: ProcessorId,
    },
    /// The processor has no stable plugin instance identity.
    MissingStableIdentity {
        /// Semantic processor without identity evidence.
        processor_id: ProcessorId,
    },
    /// Stable instance identity and routing binding disagree.
    BindingIdentityMismatch {
        /// Semantic processor whose identities disagree.
        processor_id: ProcessorId,
    },
}

/// A generation-scoped adapter plus the binding coverage evidence used to build it.
pub(crate) struct PluginStateCaptureBinding {
    /// Freshly bound non-RT state port over the composition-owned host.
    pub(crate) port: synvelis_player::plugin_state::PluginStateHost,
    /// Active routing generation the bindings belong to.
    pub(crate) generation: u64,
    /// Coverage mismatches observed while binding.
    pub(crate) coverage_issues: Vec<PluginStateCoverageIssue>,
}

/// Production capture composition over the same host and routing control
/// generation that the app attached. Never a parallel host.
pub(crate) struct PluginStateCaptureComposition {
    host: Rc<RefCell<PluginHost>>,
    endpoints: Rc<dyn PublishedPluginStateEndpoints>,
}

impl PluginStateCaptureComposition {
    fn new<B: SessionRoutingBackend + ProbeTracePort + 'static>(
        host: Rc<RefCell<PluginHost>>,
        engine: SessionRoutingEngine<B>,
    ) -> Self {
        Self {
            host,
            endpoints: Rc::new(engine),
        }
    }

    /// Builds a fresh generation-scoped port for `project`, or `None` when
    /// no active routing generation exists.
    pub(crate) fn bind_for_project(&self, project: &Project) -> Option<PluginStateCaptureBinding> {
        let (generation, endpoints) = self.endpoints.active_plugin_state_endpoints()?;
        let mut port = synvelis_player::plugin_state::PluginStateHost::new(Rc::clone(&self.host));
        let mut coverage_issues = Vec::new();
        let mut endpoint_processors = std::collections::BTreeSet::new();

        for endpoint in endpoints.iter().copied() {
            endpoint_processors.insert(endpoint.processor);
            let Some(processor) = project.routing.processors.get(&endpoint.processor) else {
                coverage_issues.push(PluginStateCoverageIssue::EndpointWithoutProjectProcessor {
                    processor_id: endpoint.processor,
                    handle_slot: endpoint.handle.slot(),
                    handle_generation: endpoint.handle.generation(),
                });
                continue;
            };
            let ProcessorBinding::Resolved(plugin) = &processor.binding else {
                coverage_issues.push(PluginStateCoverageIssue::ProjectBindingUnresolved {
                    processor_id: endpoint.processor,
                });
                continue;
            };
            match project.plugin_instances.instances.get(&endpoint.processor) {
                Some(identity) if identity.plugin == *plugin => {
                    port.bind(endpoint.processor, endpoint.handle, plugin, generation);
                }
                Some(_) => {
                    coverage_issues.push(PluginStateCoverageIssue::BindingIdentityMismatch {
                        processor_id: endpoint.processor,
                    });
                }
                None => {
                    coverage_issues.push(PluginStateCoverageIssue::MissingStableIdentity {
                        processor_id: endpoint.processor,
                    });
                }
            }
        }

        for processor_id in project.routing.processors.keys() {
            if !endpoint_processors.contains(processor_id) {
                coverage_issues.push(PluginStateCoverageIssue::ProjectProcessorWithoutEndpoint {
                    processor_id: *processor_id,
                });
            }
        }

        Some(PluginStateCaptureBinding {
            port,
            generation,
            coverage_issues,
        })
    }
}

/// Composes the split production routing adapter with in-process
/// plugin factories.
///
/// The returned control half is attached to `app`'s current session as
/// its [`EnginePort`](synvelis_workspace::EnginePort); the returned
/// callback half is not pumped by this composition root. Moving the
/// callback half into an OS/audio or headless driver is the caller's
/// ownership decision. This seam deliberately remains separate from
/// [`compose_routing_engine`], whose caller-driven `run` compatibility
/// contract existing headless oracles depend on.
///
/// # Errors
/// Returns a registration error if plugin processor registration fails.
pub fn compose_split_routing_engine(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    plugins: Vec<ProductPlugin>,
) -> Result<SessionRoutingSplit, HostError> {
    let processors = processors_for_routes(plugins, Vec::new(), Vec::new())?;
    Ok(finish_split_composition(app, config, processors))
}

/// Composes and attaches the production routing engine: fresh
/// `PluginHost` + registered factories → `PluginHostProcessors` →
/// `SessionRoutingEngine` with processor host and report drain wired — then
/// attaches the engine to `app`'s session and registers the drain
/// so `ui_pump`/`drain_control_reports` drive the periodic
/// `drain_output_reports` pass. Returns the engine handle for the
/// caller-driven RT pump (`run`) and evidence reads.
///
/// Non-RT only — host construction and registration may allocate.
/// Re-composition over an already-attached engine replaces the app
/// handles; the previous engine's session port is superseded by the
/// new attach.
pub fn compose_routing_engine(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    plugins: Vec<ProductPlugin>,
) -> SessionRoutingEngine {
    compose_routing_engine_with_live_inputs(app, config, plugins, BTreeMap::new())
}

/// [`compose_routing_engine`] に明示的な live MIDI input subscriptionを
/// 加える production composition。processor ごとの `InputConfig` は最初の
/// attach より前に `PluginHostProcessors` へ投影され、app-side owner は
/// generation-scoped registry cloneと backend ownershipを受け取る。
///
/// この slice は headless subscription のみを扱う。OS port enumeration/open
/// や real OS backend の注入は行わない。
#[must_use]
pub fn compose_routing_engine_with_live_inputs(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    plugins: Vec<ProductPlugin>,
    live_inputs: LiveMidiInputSubscriptions,
) -> SessionRoutingEngine {
    let processors = processors_for_routes(plugins, Vec::new(), Vec::new())
        .unwrap_or_else(|error| unreachable!("an empty L1 route table cannot fail: {error:?}"));
    finish_composition_with_live_inputs(app, config, processors, live_inputs)
}

/// Production composition for a mixed L0/L1 registry. This is the
/// typed L1 seam: callers construct [`ProductOutOfProcessPlugin`]
/// values explicitly instead of smuggling a runner route through a
/// `Box<dyn PluginFactory>`. Route registration failures (currently
/// the host's duplicate-id rejection) are returned before any engine
/// is attached to the app.
///
/// # Errors
///
/// [`HostError`] from `PluginHost::register_out_of_process`.
pub fn compose_routing_engine_with_out_of_process(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    plugins: Vec<ProductPlugin>,
    out_of_process: Vec<ProductOutOfProcessPlugin>,
) -> Result<SessionRoutingEngine, HostError> {
    compose_routing_engine_with_out_of_process_and_boundaries(
        app,
        config,
        plugins,
        out_of_process,
        Vec::new(),
    )
}

/// Production composition for a mixed L0/L1 registry plus TIM-03
/// boundary declarations. Declarations are keyed by semantic
/// [`ProcessorId`] and registered on [`PluginHostProcessors`] before
/// the host is boxed into the engine, so vended control surfaces carry
/// the same process-boundary session provenance as the production
/// attach. The composition root does not infer or upgrade precision:
/// callers supply the certified declaration explicitly.
///
/// # Errors
///
/// [`HostError`] from `PluginHost::register_out_of_process`.
pub fn compose_routing_engine_with_out_of_process_and_boundaries(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    plugins: Vec<ProductPlugin>,
    out_of_process: Vec<ProductOutOfProcessPlugin>,
    boundaries: Vec<(ProcessorId, BoundaryDeclaration)>,
) -> Result<SessionRoutingEngine, HostError> {
    let processors = processors_for_routes(plugins, out_of_process, boundaries)?;
    Ok(finish_composition(app, config, processors))
}

/// Read-only failure/liveness observation over the plugin host owned by
/// a composed routing engine. The composition root uses this seam only
/// to expose upstream typed evidence (`HostNotification`, lifecycle and
/// audio counters) that already exists inside `PluginHost`; it provides
/// no restart, recovery, UI-notification or lifecycle-mutation policy.
///
/// The observer is intentionally narrow: callers can drain the host's
/// asynchronous failure queue and inspect instance state, but cannot
/// send lifecycle commands through this type. `try_recv_notification`
/// consumes the upstream notification queue because that is the only
/// typed failure surface the pinned host exposes.
#[derive(Clone)]
pub struct PluginHostFailureObserver {
    host: Rc<RefCell<PluginHost>>,
}

impl PluginHostFailureObserver {
    fn new(host: Rc<RefCell<PluginHost>>) -> Self {
        Self { host }
    }

    /// Current lifecycle mirror for `handle`, or `None` after the slot
    /// was destroyed. Non-RT only.
    #[must_use]
    pub fn lifecycle_state(&self, handle: PluginHandle) -> Option<LifecycleState> {
        self.host.borrow().lifecycle_state(handle)
    }

    /// L1 audio-leg counters for `handle` when available. Non-RT only.
    #[must_use]
    pub fn audio_counters(&self, handle: PluginHandle) -> Option<AudioCounterSnapshot> {
        self.host.borrow().audio_counters(handle)
    }

    /// Drains one asynchronous host notification. Non-RT only.
    #[must_use]
    pub fn try_recv_notification(&self) -> Option<HostNotification> {
        self.host.borrow_mut().try_recv_notification()
    }

    /// Retained typed failure cause in the host diagnostics registry,
    /// when the L1 convergence already attributed one. Non-RT only.
    #[must_use]
    pub fn failure_cause(&self, handle: PluginHandle) -> Option<FailureCause> {
        self.host
            .borrow()
            .diagnostics_for_handle(handle)
            .and_then(|record| record.cause)
    }

    /// Queries the upstream typed detach receipt for `token` verbatim.
    /// Non-RT control/lifecycle evidence only — the query is a bounded
    /// host-side read and must not be called from an audio callback.
    #[must_use]
    pub fn endpoint_detach_receipt(
        &self,
        token: ruviform_plugin_host::EndpointDetachToken,
    ) -> ruviform_plugin_host::EndpointDetachReceipt {
        self.host.borrow_mut().endpoint_detach_receipt(token)
    }

    /// Finalizes the upstream detach-receipt observation window for
    /// `token` and returns the final typed receipt verbatim. Non-RT only;
    /// finalization is lifecycle evidence, never an RT operation.
    #[must_use]
    pub fn finalize_endpoint_detach_receipt(
        &self,
        token: ruviform_plugin_host::EndpointDetachToken,
    ) -> ruviform_plugin_host::EndpointDetachReceipt {
        self.host
            .borrow_mut()
            .finalize_endpoint_detach_receipt(token)
    }
}

/// Production same-instance editor-host adapter (synvelis#176).
///
/// This is the single authoritative bridge between project-side stable
/// plugin instance identities and the live plugin host owned by routing
/// composition. It never mints a parallel host or fabricates a handle.
pub struct SameInstancePluginEditorHost<B> {
    host: Rc<RefCell<PluginHost>>,
    engine: SessionRoutingEngine<B>,
}

impl<B> SameInstancePluginEditorHost<B> {
    fn new(host: Rc<RefCell<PluginHost>>, engine: SessionRoutingEngine<B>) -> Self {
        Self { host, engine }
    }
}

/// The same-instance resolution rule, isolated from the engine/host
/// borrow shape so its fail-closed matrix is deterministically testable.
/// `endpoints` must already belong to one published generation of the
/// same host whose liveness `is_live` queries.
fn resolve_same_instance(
    project: &Project,
    instance: StablePluginInstanceId,
    endpoints: &[PluginStateEndpoint],
    is_live: impl FnOnce(PluginHandle) -> bool,
) -> PluginEditorResolution {
    let Some((processor, identity)) = project
        .plugin_instances
        .instances
        .iter()
        .find(|(_, identity)| identity.id.get() == instance.get())
    else {
        return PluginEditorResolution::UnknownInstance;
    };
    let Some(processor_model) = project.routing.processors.get(processor) else {
        return PluginEditorResolution::Unavailable;
    };
    let ProcessorBinding::Resolved(plugin) = &processor_model.binding else {
        return PluginEditorResolution::Unavailable;
    };
    if plugin != &identity.plugin {
        return PluginEditorResolution::Unavailable;
    }
    let Some(endpoint) = endpoints
        .iter()
        .find(|endpoint| endpoint.processor == *processor)
    else {
        return PluginEditorResolution::Unavailable;
    };
    if !is_live(endpoint.handle) {
        return PluginEditorResolution::Unavailable;
    }
    PluginEditorResolution::Live(endpoint.handle)
}

impl<B: SessionRoutingBackend + ProbeTracePort> PluginEditorHost
    for SameInstancePluginEditorHost<B>
{
    fn resolve(&mut self, _instance: StablePluginInstanceId) -> Option<PluginHandle> {
        // A context-free lookup cannot prove authored identity or the
        // published generation, so production resolution must not vend one.
        None
    }

    fn resolve_in_project(
        &mut self,
        project: &Project,
        instance: StablePluginInstanceId,
    ) -> PluginEditorResolution {
        let Some(generation) = self
            .engine
            .receipt()
            .and_then(|receipt| receipt.published_generation)
        else {
            return PluginEditorResolution::Unavailable;
        };
        let endpoints = self.engine.plugin_state_handles(generation);
        resolve_same_instance(project, instance, &endpoints, |handle| {
            self.host.borrow().lifecycle_state(handle).is_some()
        })
    }

    fn ops<'a>(
        &'a mut self,
        handle: PluginHandle,
        redeem: Box<LeaseRedeemer<'a>>,
    ) -> Result<Box<dyn EditorSessionOps + 'a>, EditorOpError> {
        if self.host.borrow().lifecycle_state(handle).is_none() {
            return Err(EditorOpError::HostLost);
        }
        Ok(Box::new(SharedHostEditorOps {
            host: Rc::clone(&self.host),
            instance: handle,
            redeem,
            opened_capabilities: None,
        }))
    }
}

/// `EditorSessionOps` over the composition-owned shared `PluginHost`.
/// L0 slots accept docked opens/reattach; L1 slots are floating-only
/// and refuse dock/reparent before a lease is redeemed.
struct SharedHostEditorOps<'a> {
    host: Rc<RefCell<PluginHost>>,
    instance: PluginHandle,
    redeem: Box<LeaseRedeemer<'a>>,
    opened_capabilities: Option<EditorCapabilities>,
}

impl SharedHostEditorOps<'_> {
    fn route(&self) -> Result<EditorRoute, EditorOpError> {
        match self
            .host
            .borrow()
            .negotiated_gui_capabilities(self.instance)
        {
            Ok(mask) => Ok(EditorRoute::OutOfProcess {
                floating_advertised: mask & wire::WIRE_CAPABILITY_GUI_FLOATING != 0,
            }),
            Err(HostError::Unsupported) => Ok(EditorRoute::InProcess),
            Err(error) => Err(map_host_error(error)),
        }
    }

    fn execute(&mut self, command: HostCommand) -> Result<HostReply, EditorOpError> {
        self.host
            .borrow_mut()
            .execute(command)
            .map_err(map_host_error)
    }

    fn execute_ok(&mut self, command: HostCommand) -> Result<(), EditorOpError> {
        match self.execute(command)? {
            HostReply::Ok => Ok(()),
            _ => Err(EditorOpError::Plugin),
        }
    }
}

#[derive(Copy, Clone)]
enum EditorRoute {
    InProcess,
    OutOfProcess { floating_advertised: bool },
}

impl EditorSessionOps for SharedHostEditorOps<'_> {
    fn capabilities(
        &self,
        _session: PluginEditorSessionId,
    ) -> Result<EditorCapabilities, EditorOpError> {
        match self.route()? {
            EditorRoute::InProcess => Ok(self.opened_capabilities.unwrap_or_default()),
            EditorRoute::OutOfProcess {
                floating_advertised,
            } => {
                if !floating_advertised {
                    return Err(EditorOpError::Unsupported);
                }
                Ok(self.opened_capabilities.unwrap_or(EditorCapabilities {
                    float: EditorSupport::Supported,
                    close: EditorSupport::Supported,
                    ..EditorCapabilities::default()
                }))
            }
        }
    }

    fn open(
        &mut self,
        _session: PluginEditorSessionId,
        lease: &ParentSlotLease,
        size: EditorSize,
        mode: AttachMode,
    ) -> Result<EditorCapabilities, EditorOpError> {
        match self.route()? {
            EditorRoute::InProcess => {
                if mode != AttachMode::Docked {
                    return Err(EditorOpError::Unsupported);
                }
            }
            EditorRoute::OutOfProcess {
                floating_advertised,
            } => {
                if mode != AttachMode::Floating || !floating_advertised {
                    return Err(EditorOpError::Unsupported);
                }
            }
        }
        let parent = (self.redeem)(lease)?;
        match self.execute(HostCommand::OpenGui {
            handle: self.instance,
            parent,
            size: GuiSize {
                width: size.width,
                height: size.height,
            },
        })? {
            HostReply::Opened { capabilities, .. } => {
                let capabilities = capabilities_from_bits(capabilities);
                self.opened_capabilities = Some(capabilities);
                Ok(capabilities)
            }
            _ => Err(EditorOpError::Plugin),
        }
    }

    fn close(&mut self, _session: PluginEditorSessionId) -> Result<(), EditorOpError> {
        self.execute_ok(HostCommand::CloseGui {
            handle: self.instance,
        })
    }

    fn set_size(
        &mut self,
        _session: PluginEditorSessionId,
        size: EditorSize,
    ) -> Result<(), EditorOpError> {
        self.execute_ok(HostCommand::SetGuiSize {
            handle: self.instance,
            size: GuiSize {
                width: size.width,
                height: size.height,
            },
        })
    }

    fn set_visibility(
        &mut self,
        _session: PluginEditorSessionId,
        visible: bool,
    ) -> Result<(), EditorOpError> {
        self.execute_ok(HostCommand::SetGuiVisibility {
            handle: self.instance,
            visible,
        })
    }

    fn reattach(
        &mut self,
        _session: PluginEditorSessionId,
        lease: &ParentSlotLease,
    ) -> Result<(), EditorOpError> {
        if matches!(self.route()?, EditorRoute::OutOfProcess { .. }) {
            return Err(EditorOpError::Unsupported);
        }
        let parent = (self.redeem)(lease)?;
        self.execute_ok(HostCommand::SetGuiParent {
            handle: self.instance,
            parent,
        })
    }

    fn set_focus(
        &mut self,
        _session: PluginEditorSessionId,
        focused: bool,
    ) -> Result<(), EditorOpError> {
        self.execute_ok(HostCommand::SetGuiFocus {
            handle: self.instance,
            focused,
        })
    }

    fn send_key(
        &mut self,
        _session: PluginEditorSessionId,
        event: ruviform_plugin_core::GuiKeyEvent,
    ) -> Result<(), EditorOpError> {
        self.execute_ok(HostCommand::SendGuiKey {
            handle: self.instance,
            event,
        })
    }

    fn set_focus_target(
        &mut self,
        _session: PluginEditorSessionId,
        target: ruviform_plugin_core::GuiFocusTarget,
    ) -> Result<(), EditorOpError> {
        self.execute_ok(HostCommand::SetGuiFocusTarget {
            handle: self.instance,
            target,
        })
    }

    fn set_popup(
        &mut self,
        _session: PluginEditorSessionId,
        kind: ruviform_plugin_core::GuiPopupKind,
        open: bool,
    ) -> Result<(), EditorOpError> {
        self.execute_ok(HostCommand::SetGuiPopup {
            handle: self.instance,
            kind,
            open,
        })
    }

    fn drain_gui_requests(
        &mut self,
        _session: PluginEditorSessionId,
        out: &mut Vec<ruviform_plugin_core::GuiRequest>,
    ) -> Result<(), EditorOpError> {
        // The pinned composite `PluginHost` does not vend the L0 queued
        // request drain through its unified surface. Refuse the channel
        // explicitly rather than reporting a possibly-false empty drain.
        let _ = out;
        Err(EditorOpError::Unsupported)
    }
}

fn capabilities_from_bits(bits: u32) -> EditorCapabilities {
    let support = |bit: u32| {
        if bits & (1 << bit) != 0 {
            EditorSupport::Supported
        } else {
            EditorSupport::Unsupported
        }
    };
    EditorCapabilities {
        dock: support(0),
        float: support(1),
        resize: support(2),
        hide_show: support(3),
        reparent: support(4),
        ime: support(5),
        popup: support(6),
        close: support(7),
        input: support(8),
        focus: support(9),
    }
}

fn map_host_error(error: HostError) -> EditorOpError {
    match error {
        HostError::Unsupported => EditorOpError::Unsupported,
        HostError::InvalidHandle | HostError::Failed => EditorOpError::HostLost,
        HostError::PluginFailed => EditorOpError::Plugin,
        HostError::Ipc => EditorOpError::Io,
        HostError::InvalidValue => EditorOpError::InvalidValue,
        HostError::EndpointUnavailable => EditorOpError::InvalidState,
        _ => EditorOpError::Internal,
    }
}

/// Engine plus its composition-owned host observation seam. Returning
/// the two together keeps the production composition path explicit:
/// tests and future product diagnostics observe the same host instances
/// that were connected into the routing engine, never a parallel host.
pub struct ObservedRoutingComposition {
    /// The composed production routing engine.
    pub engine: SessionRoutingEngine,
    /// Typed failure/liveness observer over the composed plugin host.
    pub failure_observer: PluginHostFailureObserver,
    /// Production plugin-output report drain handle for the same host.
    /// The engine remains the control-plane owner; this field only
    /// preserves the composition-time pairing that `finish_composition`
    /// also registers on the app.
    pub report_drain: PluginReportDrain,
}

/// Production routing and its generation-gated plugin state surface.
pub struct StatefulRoutingComposition(ObservedRoutingComposition, EngineConfig);

impl StatefulRoutingComposition {
    /// The engine paired with the capture surface.
    #[must_use]
    pub const fn engine(&self) -> &SessionRoutingEngine {
        &self.0.engine
    }

    /// Host-side liveness and audio observations for the same composition.
    #[must_use]
    pub const fn observer(&self) -> &PluginHostFailureObserver {
        &self.0.failure_observer
    }

    /// Production plugin-output report drain paired with the same composition.
    #[must_use]
    pub const fn report_drain(&self) -> &PluginReportDrain {
        &self.0.report_drain
    }

    /// Captures state and queries provenance for the exact active graph binding.
    ///
    /// Non-RT only: the composed host may round-trip to its L1 child. This is
    /// an ad-hoc observation, not a save-quality or agreement guarantee.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::InvalidHandle`] for a stale generation or endpoint,
    /// or propagates a failure from the host's query or state capture.
    pub fn capture_plugin_state(
        &self,
        generation: u64,
        endpoint: PluginStateEndpoint,
    ) -> Result<(StateCaptureOutcome, Box<PluginProvenance>), HostError> {
        if !self.contains_active_endpoint(generation, endpoint) {
            return Err(HostError::InvalidHandle);
        }
        let handle = endpoint.handle;
        let mut host = self.observer().host.borrow_mut();
        let HostReply::Provenance { provenance } =
            host.execute(HostCommand::QueryProvenance { handle })?
        else {
            return Err(HostError::PluginFailed);
        };
        let HostReply::CapturedState { outcome } = host.execute(HostCommand::CaptureState {
            handle,
            mode: StateCaptureMode::AdHoc,
        })?
        else {
            return Err(HostError::PluginFailed);
        };
        Ok((outcome, provenance))
    }

    /// Restores opaque state on the attached instance and refreshes its
    /// parameter authority before resuming the plugin.
    ///
    /// Call on the control plane with the graph's audio driver quiesced
    /// for the entire operation. The graph and instance handle are retained.
    ///
    /// # Errors
    /// Rejects a stale endpoint or divergent control generation, and propagates
    /// lifecycle, restore, notice-drain and scan errors. Once stopped, the
    /// plugin is not restarted on failure.
    pub fn restore_plugin_state_quiesced(
        &self,
        generation: u64,
        endpoint: PluginStateEndpoint,
        project: &Project,
        bytes: Vec<u8>,
    ) -> Result<(ParameterEnumerationStatus, Vec<ParamNotice>), HostError> {
        if !self.contains_active_endpoint(generation, endpoint)
            || self.engine().control_generation() != Some(generation)
        {
            return Err(HostError::InvalidHandle);
        }
        let sample_rate =
            SampleRate::new(self.1.sample_rate).map_err(|_| HostError::InvalidValue)?;
        let max_frames = u32::try_from(self.1.block_frames).map_err(|_| HostError::InvalidValue)?;
        let config =
            ProcessConfig::new(sample_rate, 1, max_frames).map_err(|_| HostError::InvalidValue)?;
        let handle = endpoint.handle;
        let mut notices = Vec::new();
        {
            let mut host = self.observer().host.borrow_mut();
            host.execute(HostCommand::StopProcessing { handle })?;
            host.execute(HostCommand::Deactivate { handle })?;
            host.execute(HostCommand::RestoreState { handle, bytes })?;
            if host.drain_param_notices(handle, &mut notices)? != ReportDrain::Drained {
                return Err(HostError::Unsupported);
            }
        }
        let status = self
            .engine()
            .with_control_dispatch(|dispatch| {
                dispatch.reenumerate_parameters(project, endpoint.processor)
            })
            .ok_or(HostError::InvalidHandle)??;
        let mut host = self.observer().host.borrow_mut();
        host.execute(HostCommand::Activate { handle, config })?;
        host.execute(HostCommand::StartProcessing { handle })?;
        Ok((status, notices))
    }

    fn contains_active_endpoint(&self, generation: u64, endpoint: PluginStateEndpoint) -> bool {
        self.engine().receipt().is_some_and(|receipt| {
            matches!(receipt.state, RoutingActivationState::Active { generation: active, .. } if active == generation)
        }) && self.engine().plugin_state_handles(generation).iter().any(|live| {
            live.processor == endpoint.processor && live.handle == endpoint.handle
        })
    }
}

/// Production composition for a mixed L0/L1 registry plus TIM-03
/// boundary declarations, additionally returning a narrow typed failure
/// observer over the same `PluginHost`. This is the minimal evidence
/// seam for fault isolation: it does not alter engine behavior and adds
/// no restart/recovery/notification policy.
///
/// # Errors
///
/// [`HostError`] from `PluginHost::register_out_of_process`.
pub fn compose_routing_engine_with_out_of_process_and_boundaries_observed(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    plugins: Vec<ProductPlugin>,
    out_of_process: Vec<ProductOutOfProcessPlugin>,
    boundaries: Vec<(ProcessorId, BoundaryDeclaration)>,
) -> Result<ObservedRoutingComposition, HostError> {
    let processors = processors_for_routes(plugins, out_of_process, boundaries)?;
    let failure_observer = PluginHostFailureObserver::new(processors.host());
    let report_drain = processors.report_drain();
    let engine = finish_composition(app, config, processors);
    Ok(ObservedRoutingComposition {
        engine,
        failure_observer,
        report_drain,
    })
}

/// Composes production routing with non-RT state capture on that same host.
///
/// # Errors
///
/// Returns a registration error if an out-of-process route cannot be registered.
pub fn compose_routing_engine_with_state_capture(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    out_of_process: Vec<ProductOutOfProcessPlugin>,
    boundaries: Vec<(ProcessorId, BoundaryDeclaration)>,
) -> Result<StatefulRoutingComposition, HostError> {
    let geometry = config.engine;
    compose_routing_engine_with_out_of_process_and_boundaries_observed(
        app,
        config,
        Vec::new(),
        out_of_process,
        boundaries,
    )
    .map(|observed| StatefulRoutingComposition(observed, geometry))
}

fn processors_for_routes(
    plugins: Vec<ProductPlugin>,
    out_of_process: Vec<ProductOutOfProcessPlugin>,
    boundaries: Vec<(ProcessorId, BoundaryDeclaration)>,
) -> Result<PluginHostProcessors, HostError> {
    let factories = plugins.into_iter().map(|plugin| plugin.factory);
    let specs = out_of_process.into_iter().map(|plugin| plugin.spec);
    let mut processors = PluginHostProcessors::product_with_out_of_process(factories, specs)?;
    for (processor, declaration) in boundaries {
        processors.register_boundary(processor, declaration);
    }
    Ok(processors)
}

fn finish_composition(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    processors: PluginHostProcessors,
) -> SessionRoutingEngine {
    finish_composition_with_live_inputs(app, config, processors, BTreeMap::new())
}

fn finish_composition_with_live_inputs(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    mut processors: PluginHostProcessors,
    live_inputs: LiveMidiInputSubscriptions,
) -> SessionRoutingEngine {
    for (&processor, input) in &live_inputs {
        processors.register_input(processor, input.config());
    }
    let registry = processors.live_input_registry();
    let anchors = live_inputs
        .iter()
        .map(|(&processor, input)| (processor, input.anchor()))
        .collect::<BTreeMap<_, _>>();
    let owner = LiveMidiInputOwner::new(registry, live_inputs);
    let host = processors.host();
    let drain = processors.report_drain();
    let engine = SessionRoutingEngine::new(config);
    if anchors.is_empty() {
        engine.set_processor_host(Box::new(processors));
    } else {
        engine.set_processor_host(Box::new(LiveInputProcessorHost::new(processors, anchors)));
    }
    app.clear_control_delivery_evidence();
    app.attach_routing_engine(engine.clone());
    app.install_live_midi_inputs(owner);
    app.set_control_report_drain(drain);
    app.set_plugin_state_capture(PluginStateCaptureComposition::new(
        host.clone(),
        engine.clone(),
    ));
    app.set_plugin_editor_host(Box::new(SameInstancePluginEditorHost::new(
        host,
        engine.clone(),
    )));
    engine
}

fn finish_split_composition(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    processors: PluginHostProcessors,
) -> SessionRoutingSplit {
    let host = processors.host();
    let drain = processors.report_drain();
    let split = SessionRoutingControl::new_split(config);
    split.control.set_processor_host(Box::new(processors));
    app.clear_control_delivery_evidence();
    app.attach_split_routing_control(split.control.clone());
    app.install_live_midi_inputs(LiveMidiInputOwner::new(
        LiveMidiInputRegistry::default(),
        BTreeMap::new(),
    ));
    app.set_control_report_drain(drain);
    app.set_plugin_state_capture(PluginStateCaptureComposition::new(
        host.clone(),
        split.control.clone(),
    ));
    app.set_plugin_editor_host(Box::new(SameInstancePluginEditorHost::new(
        host,
        split.control.clone(),
    )));
    split
}

/// Product routing composition for the desktop bins (PC-C4 webview
/// composition, synvelis#101): attaches the session routing engine
/// for a boot project directory — `media_root` is the verified blob
/// store beside the bundle at `<dir>/media`, the compatibility wrapper passes an empty plugin registry
/// (plugin-bound processors fail typed `PluginUnavailable`, never
/// fabricated; explicit registries use
/// [`compose_product_routing_with_plugins`]), and the engine geometry is the product Realtime
/// build ([`product_engine_config`]).
///
/// `project_dir` is the `SYNVELIS_PROJECT_DIR` value resolved by the
/// caller at the process boundary — the library never reads
/// `std::env` itself. `None` (unset) keeps the engine stub: an
/// untitled boot session has no media root to serve. Project
/// recreate (`project.new`/`project.open`) detaches the engine;
/// re-attach for the new session's media root is the deferred
/// project-switch engine wiring slice, not this root's job.
pub fn compose_product_routing(app: &mut SynvelisApp, project_dir: Option<PathBuf>) {
    compose_product_routing_with_plugins(app, project_dir, Vec::new());
}

/// [`compose_product_routing`] with an explicit caller-supplied plugin
/// registry. The factories are registered on the same composition-owned
/// host that `finish_composition` also lends to `SameInstancePluginEditorHost`;
/// no parallel host or resolver is created.
pub fn compose_product_routing_with_plugins(
    app: &mut SynvelisApp,
    project_dir: Option<PathBuf>,
    plugins: Vec<ProductPlugin>,
) {
    let Some(dir) = project_dir else {
        return;
    };
    compose_routing_engine(app, product_engine_config(dir.join("media")), plugins);
}

/// Product engine geometry — 48 kHz/stereo/256-frame Realtime build,
/// single runtime instance/epoch, generation 1. Matches the native
/// bin's composition and the headless fixture geometry so composed
/// evidence is comparable.
fn product_engine_config(media_root: PathBuf) -> SessionEngineConfig {
    SessionEngineConfig {
        media_root,
        engine: synvelis_player::lowering::EngineConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: 256,
        },
        prefetch: ruviform_media_reader::PrefetchConfig {
            block_frames: 256,
            block_count: 8,
            channels: 2,
            sample_rate: 48_000,
        },
        budget: BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        mode: BuildMode::Realtime,
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synvelis_project::{
        PluginInstanceId, PluginInstanceIdentity, PluginRef, Processor, ProjectId,
    };

    fn plugin(capability_revision: u64) -> PluginRef {
        PluginRef {
            descriptor: "org.synvelis.test.same-instance".into(),
            version: "0.1.0".into(),
            capability_revision,
        }
    }

    fn project_with_instance(processor: ProcessorId, stable_id: u64, plugin: PluginRef) -> Project {
        let mut project = Project::new(ProjectId::new(1), "same-instance-test");
        project.routing.processors.insert(
            processor,
            Processor {
                id: processor,
                name: "p".into(),
                binding: ProcessorBinding::Resolved(plugin.clone()),
                port_ids: Vec::new(),
            },
        );
        project.plugin_instances.watermark = stable_id + 1;
        project.plugin_instances.instances.insert(
            processor,
            PluginInstanceIdentity {
                id: PluginInstanceId::new(stable_id),
                plugin,
            },
        );
        project
    }

    fn endpoint(processor: ProcessorId, slot: u32, generation: u16) -> PluginStateEndpoint {
        PluginStateEndpoint {
            processor,
            handle: PluginHandle::new(slot, generation),
        }
    }

    #[test]
    fn same_instance_resolution_vends_only_the_matching_live_endpoint() {
        let processor = ProcessorId::new(7);
        let project = project_with_instance(processor, 42, plugin(0));
        let endpoints = [
            endpoint(processor, 3, 9),
            endpoint(ProcessorId::new(8), 4, 9),
        ];
        let resolved = resolve_same_instance(
            &project,
            StablePluginInstanceId::new(42),
            &endpoints,
            |handle| handle == PluginHandle::new(3, 9),
        );
        assert_eq!(
            resolved,
            PluginEditorResolution::Live(PluginHandle::new(3, 9))
        );
    }

    #[test]
    fn same_instance_resolution_unknown_id_is_unknown_instance() {
        let processor = ProcessorId::new(7);
        let project = project_with_instance(processor, 42, plugin(0));
        let endpoints = [endpoint(processor, 3, 9)];
        let resolved = resolve_same_instance(
            &project,
            StablePluginInstanceId::new(41),
            &endpoints,
            |_| true,
        );
        assert_eq!(resolved, PluginEditorResolution::UnknownInstance);
    }

    #[test]
    fn same_instance_resolution_missing_or_foreign_endpoint_is_unavailable() {
        let processor = ProcessorId::new(7);
        let project = project_with_instance(processor, 42, plugin(0));
        for endpoints in [Vec::new(), vec![endpoint(ProcessorId::new(8), 3, 9)]] {
            let resolved = resolve_same_instance(
                &project,
                StablePluginInstanceId::new(42),
                &endpoints,
                |_| true,
            );
            assert_eq!(resolved, PluginEditorResolution::Unavailable);
        }
    }

    #[test]
    fn same_instance_resolution_retired_handle_is_fail_closed() {
        let processor = ProcessorId::new(7);
        let project = project_with_instance(processor, 42, plugin(0));
        let endpoints = [endpoint(processor, 3, 9)];
        let resolved = resolve_same_instance(
            &project,
            StablePluginInstanceId::new(42),
            &endpoints,
            |_| false,
        );
        assert_eq!(resolved, PluginEditorResolution::Unavailable);
    }

    #[test]
    fn same_instance_resolution_identity_drift_is_fail_closed() {
        let processor = ProcessorId::new(7);
        let mut project = project_with_instance(processor, 42, plugin(0));
        project
            .plugin_instances
            .instances
            .get_mut(&processor)
            .expect("identity")
            .plugin
            .capability_revision = 1;
        let endpoints = [endpoint(processor, 3, 9)];
        let resolved = resolve_same_instance(
            &project,
            StablePluginInstanceId::new(42),
            &endpoints,
            |_| true,
        );
        assert_eq!(resolved, PluginEditorResolution::Unavailable);
    }
}

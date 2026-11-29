//! Production composition root for the session routing engine and
//! its control surface (PC-C4 drain slice, synvelis#101).
//!
//! [`compose_routing_engine`] is the single place the product turns
//! "plugin registry + engine geometry" into a live
//! [`SessionRoutingEngine`] attached to [`SynvelisApp`]: it builds
//! [`PluginHostProcessors`] over a fresh `PluginHost`
//! ([`PluginHostProcessors::product`]), vends the static `ParamInfo`
//! catalog each plugin declares, hands the shared catalog cell and
//! the [`PluginReportDrain`] handle to the engine/app pair, and
//! attaches the engine as the session's
//! [`EnginePort`](synvelis_workspace::EnginePort). The app and
//! the entry binaries never name `PluginHost` — the shared
//! `Rc<RefCell>` cell stays inside the player adapter.
//!
//! Project recreate (`project.new`/`project.open`) detaches the
//! engine and clears the drain registration; re-composition for the
//! new session's media root is the deferred project-switch engine
//! wiring slice (SF-03 slice 5), not this root's job.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use ruviform_plugin_core::{LifecycleState, ParamInfo, PluginFactory};
use ruviform_plugin_host::{
    AudioCounterSnapshot, FailureCause, HostError, HostNotification, OutOfProcessSpec,
    PluginHandle, PluginHost,
};

use synvelis_player::host::{BoundaryDeclaration, PluginHostProcessors, PluginReportDrain};
use synvelis_project::{
    BuildBudget, BuildMode, ProcessorId, RuntimeClockEpochRef, RuntimeInstanceId,
};

use crate::SynvelisApp;
use crate::engine::{SessionEngineConfig, SessionRoutingEngine};

/// One product plugin registration for [`compose_routing_engine`]:
/// the factory the host instantiates for `Scan`/`Instantiate` plus
/// the static [`ParamInfo`] table the composition root registers as
/// the connect-time catalog evidence (PC-C4-04 catalog vend — the
/// pinned host exposes no parameter enumeration for attached
/// instances, so the product declares it). An empty `params` table
/// vends no binds — typed rejections, never fabricated metadata.
pub struct ProductPlugin {
    /// Factory registered on the host.
    pub factory: Box<dyn PluginFactory>,
    /// Static parameter table vendored under the factory's
    /// descriptor id.
    pub params: Vec<ParamInfo>,
}

/// One product out-of-process (L1) plugin route registration for
/// [`compose_routing_engine_with_out_of_process`]. The spec is passed
/// to `PluginHost::register_out_of_process` verbatim: the composition
/// root does not reinterpret the descriptor, runner program/argv,
/// lookahead, timeout or isolation fields, and never upgrades an L1
/// route to a precision-exact claim. `params` remains the product's
/// explicit static catalog evidence for the same descriptor id.
pub struct ProductOutOfProcessPlugin {
    /// Out-of-process route registered on the host.
    pub spec: OutOfProcessSpec,
    /// Static parameter table vendored under the route descriptor id.
    pub params: Vec<ParamInfo>,
}

/// Composes and attaches the production routing engine: fresh
/// `PluginHost` + registered factories + per-plugin `ParamInfo`
/// tables → `PluginHostProcessors` → `SessionRoutingEngine` with
/// processor host, catalog cell, and report drain wired — then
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
    let processors = processors_for_routes(plugins, Vec::new(), Vec::new())
        .unwrap_or_else(|error| unreachable!("an empty L1 route table cannot fail: {error:?}"));
    finish_composition(app, config, processors)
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

fn processors_for_routes(
    plugins: Vec<ProductPlugin>,
    out_of_process: Vec<ProductOutOfProcessPlugin>,
    boundaries: Vec<(ProcessorId, BoundaryDeclaration)>,
) -> Result<PluginHostProcessors, HostError> {
    let mut param_tables = Vec::with_capacity(plugins.len() + out_of_process.len());
    let mut factories = Vec::with_capacity(plugins.len());
    for plugin in plugins {
        param_tables.push((plugin.factory.descriptor().id, plugin.params));
        factories.push(plugin.factory);
    }
    let mut specs = Vec::with_capacity(out_of_process.len());
    for plugin in out_of_process {
        param_tables.push((plugin.spec.descriptor.id, plugin.params));
        specs.push(plugin.spec);
    }
    let mut processors = PluginHostProcessors::product_with_out_of_process(factories, specs)?;
    for (plugin_id, params) in param_tables {
        processors.register_params(plugin_id, params);
    }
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
    let cell = processors.param_catalog_cell();
    let drain = processors.report_drain();
    let engine = SessionRoutingEngine::new(config);
    engine.set_processor_host(Box::new(processors));
    engine.set_param_catalog(cell);
    app.attach_routing_engine(engine.clone());
    app.set_control_report_drain(drain);
    engine
}

/// Product routing composition for the desktop bins (PC-C4 webview
/// composition, synvelis#101): attaches the session routing engine
/// for a boot project directory — `media_root` is the verified blob
/// store beside the bundle at `<dir>/media`, the plugin registry is
/// empty (real VST3/OS factories are ruviform#253, `NotRun` —
/// plugin-bound processors fail typed `PluginUnavailable`, never
/// fabricated), and the engine geometry is the product Realtime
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
    let Some(dir) = project_dir else {
        return;
    };
    compose_routing_engine(app, product_engine_config(dir.join("media")), Vec::new());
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

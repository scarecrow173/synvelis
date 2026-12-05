//! Headless gateway composition and script truth capture.
//!
//! This module is the production owner of the fixed GW-03/04/05
//! headless engine assembly and of the live registry → canonical
//! surface → [`synvelis_script::ScriptApiModel`] → bindings capture
//! derived from it. CLI boots consume the gateway-level API while
//! keeping session-store ownership in the CLI; products that need only
//! script-language truth consume [`capture_discovery_script_model`],
//! whose inputs and result do not expose gateway composition or
//! session types.
//!
//! Job/media capabilities are deliberately absent: there is no
//! production `MediaPort`/`JobPort` provider in this build, so
//! `synvelis.job.*`/`synvelis.media.*` capabilities are honestly absent
//! rather than backed by test stubs.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use synvelis_gateway::PolicyClock;
use synvelis_gateway::clock::SystemClock;
use synvelis_gateway::context::{ContextBudget, NoSelectionSource};
use synvelis_gateway::context_engine::ContextProjectionEngine;
use synvelis_gateway::gateway::Gateway;
use synvelis_gateway::grant::ResourceOracle;
use synvelis_gateway::outcome::ErrorEnvelope;
use synvelis_gateway::policy::GrantPolicy;
use synvelis_gateway::prepare::PrepareAuthorizer;
use synvelis_gateway::prepare_engine::{PrepareBudget, PrepareEngine};
use synvelis_gateway::prepare_policy::PreparePolicy;
use synvelis_gateway::proposal::ProposalStore;
use synvelis_gateway::proposal_engine::ProposalEngine;
use synvelis_gateway::proposal_policy::ProposalGate;
use synvelis_gateway::snapshot::{MemorySnapshotSource, ProjectOracle};
use synvelis_gateway::store::{InMemoryPolicyStore, PolicyStore};
use synvelis_gateway::variant::{VariantPorts, VariantQueryEngine};
use synvelis_project::{Project, ProjectId};

use crate::error::AutomationError;
use crate::registry::RegistrySnapshot;

/// Proposal TTL used by the fixed headless composition.
const PROPOSAL_TTL_MS: u64 = 60_000;
/// Approval TTL used by the fixed headless composition.
const APPROVAL_TTL_MS: u64 = 30_000;

/// Errors produced while composing the fixed discovery gateway or
/// capturing its registry/script truth.
#[derive(Debug)]
pub enum DiscoveryError {
    /// The fixed headless gateway engine assembly failed.
    GatewayComposition(Box<ErrorEnvelope>),
    /// The live gateway registry could not be captured into the
    /// automation snapshot contract.
    RegistryCapture(Box<AutomationError>),
    /// The script snapshot, canonical surface, API model, or binding
    /// generation failed.
    ScriptApi(Box<synvelis_script::ScriptApiError>),
}

impl fmt::Display for DiscoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GatewayComposition(err) => write!(f, "gateway composition failed: {err}"),
            Self::RegistryCapture(err) => write!(f, "registry capture failed: {err}"),
            Self::ScriptApi(err) => write!(f, "script API capture failed: {err}"),
        }
    }
}

impl std::error::Error for DiscoveryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::GatewayComposition(err) => Some(err.as_ref()),
            Self::RegistryCapture(err) => Some(err.as_ref()),
            Self::ScriptApi(err) => Some(err.as_ref()),
        }
    }
}

/// The script evaluation stack captured from a live gateway: the
/// script-side registry snapshot, the canonical surface spec derived
/// from it, the built API model, and its generated binding set. Every
/// `.luau` lane consumes this exact stack — never a hand-written
/// surface or a second registry.
pub struct ScriptStack {
    /// `RegistrySnapshot::capture` over the live registries.
    pub snapshot: synvelis_script::RegistrySnapshot,
    /// The canonical surface (`surface_for_snapshot`).
    pub surface: synvelis_script::ScriptSurfaceSpec,
    /// `ScriptApiModel::build(snapshot, surface)`.
    pub model: synvelis_script::ScriptApiModel,
    /// `BindingSet::generate(model)`.
    pub bindings: synvelis_script::BindingSet,
}

/// Builds the proposal store used by the fixed headless composition.
///
/// The TTLs are part of the engine assembly contract, so they live
/// with the assembly rather than in each host adapter.
#[must_use]
pub fn headless_proposal_store(clock: &Arc<dyn PolicyClock>) -> Arc<ProposalStore> {
    Arc::new(ProposalStore::new(
        clock.clone(),
        PROPOSAL_TTL_MS,
        APPROVAL_TTL_MS,
        PrepareBudget::default().max_proposals,
    ))
}

/// Installs the GW-03/04/05 engines into `gateway` over the supplied
/// seams.
#[allow(clippy::result_large_err)] // typed envelopes are the contract
fn install_engines(
    gateway: &mut Gateway,
    policy: Arc<dyn PolicyStore>,
    clock: &Arc<dyn PolicyClock>,
    source: Arc<MemorySnapshotSource>,
    proposals: &Arc<ProposalStore>,
    oracle: &Arc<dyn ResourceOracle>,
    variant_root: Option<&Path>,
) -> Result<Arc<VariantPorts>, ErrorEnvelope> {
    let ctx = Arc::new(ContextProjectionEngine::new(
        source.clone(),
        Arc::new(NoSelectionSource),
        Arc::new(GrantPolicy::new(
            policy.clone(),
            Arc::clone(clock),
            Arc::clone(oracle),
        )),
        Arc::clone(clock),
        ContextBudget::default(),
    ));
    // CB-10: one shared ports value — prepare simulates branch
    // mutations through it, the query engine decodes candidate
    // payloads through its store, and a durable boot hands the same
    // `Arc` to the commit gate's fenced variant dispatch. A project
    // boot passes its bundle root so candidate payloads and the
    // runtime-publish journal persist across restarts (synvelis#517);
    // project-less discovery passes `None`.
    let variant = Arc::new(VariantPorts::standard(variant_root));
    let prepare_policy: Arc<dyn PrepareAuthorizer> =
        Arc::new(PreparePolicy::new(policy.clone(), Arc::clone(clock)));
    let prepare = Arc::new(
        PrepareEngine::new(
            ctx.clone(),
            prepare_policy.clone(),
            PrepareBudget::default(),
            Arc::clone(proposals),
        )
        .with_variant_ports(Some(variant.clone())),
    );
    let queries = Arc::new(VariantQueryEngine::new(
        ctx.clone(),
        Some(variant.store.clone()),
    ));
    let proposal_engine = Arc::new(ProposalEngine::new(
        Arc::clone(proposals),
        source,
        policy,
        prepare_policy,
    ));
    ctx.install(gateway)?;
    prepare.install(gateway)?;
    proposal_engine.install(gateway)?;
    queries.install(gateway)?;
    Ok(variant)
}

/// Builds the fixed headless gateway with the `ProposalGate` evaluator
/// wrapping the base `GrantPolicy`.
///
/// This is the shared engine assembly for discovery and project-bound
/// headless hosts. The caller owns the policy/session durability
/// boundaries represented by its input seams.
///
/// # Errors
/// [`ErrorEnvelope`] when engine registration fails. With the fixed
/// engine set this is a composition defect, not user input.
#[allow(clippy::result_large_err)] // typed envelopes are the contract
pub fn build_headless_gateway(
    policy: Arc<dyn PolicyStore>,
    clock: &Arc<dyn PolicyClock>,
    source: Arc<MemorySnapshotSource>,
    proposals: &Arc<ProposalStore>,
    oracle: &Arc<dyn ResourceOracle>,
    variant_root: Option<&Path>,
) -> Result<(Gateway, Arc<VariantPorts>), ErrorEnvelope> {
    let mut gateway = Gateway::with_evaluator(Box::new(ProposalGate::new(
        Arc::clone(proposals),
        Box::new(GrantPolicy::new(
            policy.clone(),
            Arc::clone(clock),
            Arc::clone(oracle),
        )),
    )));
    let variant = install_engines(
        &mut gateway,
        policy,
        clock,
        source,
        proposals,
        oracle,
        variant_root,
    )?;
    Ok((gateway, variant))
}

/// Composes the fixed discovery gateway over empty in-memory seams.
///
/// The composition opens no session store and no durable file. It is
/// the single production assembly of the discovery-time live capability
/// registry used by CLI discovery boots and by products that need the
/// composition-time script API model.
///
/// # Errors
/// [`DiscoveryError::GatewayComposition`] when the fixed engine set
/// cannot be installed — a composition defect, not user input.
pub fn compose_discovery_gateway() -> Result<(Gateway, Arc<dyn PolicyClock>), DiscoveryError> {
    let clock: Arc<dyn PolicyClock> = Arc::new(SystemClock);
    let store: Arc<dyn PolicyStore> = Arc::new(InMemoryPolicyStore::new());
    let source = Arc::new(MemorySnapshotSource::new());
    let proposals = headless_proposal_store(&clock);
    let oracle: Arc<dyn ResourceOracle> =
        Arc::new(ProjectOracle::of(Project::new(ProjectId::new(0), "")));
    let (gateway, _variant) =
        build_headless_gateway(store, &clock, source, &proposals, &oracle, None)
            .map_err(|e| DiscoveryError::GatewayComposition(Box::new(e)))?;
    Ok((gateway, clock))
}

/// Captures the automation registry snapshot and the full script stack
/// (snapshot → canonical surface → model → bindings) from the live
/// gateway.
///
/// This must run composition-time, before the gateway moves into a
/// host's shared mutex. Failures are composition invariants: the fixed
/// engine set either captures cleanly or the boot is a defect.
///
/// # Errors
/// [`DiscoveryError::RegistryCapture`] or
/// [`DiscoveryError::ScriptApi`] when any stage of the canonical
/// capture pipeline fails.
pub fn capture_run_artifacts(
    gateway: &Gateway,
) -> Result<(RegistrySnapshot, ScriptStack), DiscoveryError> {
    let registry = crate::live_registry::capture(gateway)
        .map_err(|e| DiscoveryError::RegistryCapture(Box::new(e)))?;
    let snapshot =
        synvelis_script::RegistrySnapshot::capture(gateway.registry(), gateway.schemas())
            .map_err(|e| DiscoveryError::ScriptApi(Box::new(e)))?;
    let surface = crate::surface_for_snapshot(&snapshot)
        .map_err(|e| DiscoveryError::ScriptApi(Box::new(e)))?;
    let model = synvelis_script::ScriptApiModel::build(&snapshot, &surface)
        .map_err(|e| DiscoveryError::ScriptApi(Box::new(e)))?;
    let bindings = synvelis_script::BindingSet::generate(&model)
        .map_err(|e| DiscoveryError::ScriptApi(Box::new(e)))?;
    Ok((
        registry,
        ScriptStack {
            snapshot,
            surface,
            model,
            bindings,
        },
    ))
}

/// Captures the script API model from a freshly composed live
/// discovery registry.
///
/// This is the narrow app-facing production API: it returns only the
/// script/API model truth the application composition needs, opens no
/// session store, and exposes no gateway/session handles. Hosts that
/// need the gateway itself or the runtime binding set use
/// [`compose_discovery_gateway`] and [`capture_run_artifacts`] instead.
///
/// # Errors
/// [`DiscoveryError`] when fixed engine composition or canonical
/// capture fails — both are composition defects.
pub fn capture_discovery_script_model() -> Result<synvelis_script::ScriptApiModel, DiscoveryError> {
    let (gateway, _clock) = compose_discovery_gateway()?;
    let (_registry, script) = capture_run_artifacts(&gateway)?;
    Ok(script.model)
}

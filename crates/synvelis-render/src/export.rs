//! Export orchestration: snapshot → preflight → verified prepare →
//! lowered graph + fresh processors → `PreparedRender` → sequential
//! `render()` over a real io-wav encoder/muxer → reopen verify →
//! safe publish → typed outcome.

pub mod bounce;
pub mod stems;

use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use synvelis_player::error::ResolveError;
use synvelis_player::lowering::{EngineConfig, NodeContent, SkippedPlayback};
use synvelis_player::routing_lower::{
    ClipGainGraph, GainProcessor, SemanticNodeRole, SemanticOutput, StripControlGraph,
    StripProcessor, engine_format, lower_semantic_taps,
};
use synvelis_player::{PluginHostProcessors, ProcessorConnectRequest, ProcessorHost};
use synvelis_project::{
    BuildBudget, BuildMode, LOWERING_POLICY_VERSION, RoutingBuildKey, RoutingFault,
    RuntimeClockEpochRef, RuntimeInstanceId, SourceId, port_capability_generation,
    routing_fingerprint,
};

use ruviform_audio::render::{
    OutputFacts, PreparedRender, RenderError, RenderOutput, RenderSpec, RenderTransport,
    SilentFeeder, StagedCommand, TailSpec, render,
};
use ruviform_audio::typed::{
    CompilerConfig, FactoryError, GraphProcessor, InstalledInfo, NodeEvent, OfflineRenderSupport,
    PrepareOutcome,
};
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleRate};
use ruviform_audio_plugin_bridge::OfflineAttestationStatus;
use ruviform_graph::{EdgeDelay, GraphProject, NodeId, NodeSpec, PortFormat, ValidatedGraph};
use ruviform_io_file::{Durability, PublishMode, PublishOptions, SealedFile, StagedFile};
use ruviform_io_wav::WavOutputSpec;
use ruviform_media_core::{
    BlockContract, DeliveryPolicy, EngineFrame, InBlockTransportSupport, MediaTime, ScheduleBudget,
    ScheduledEvent, TransportCommand, TransportScheduler,
};
use ruviform_media_io::{Error as MediaError, ErrorKind, Muxer};

use crate::delivery::{Container, Delivery, DeliveryRecipe, DeliveryResult, WireEncoder};
use crate::error::{ExportError, PreflightError};
use crate::job::{
    CapabilityEvidence, EvidenceExportOutcome, EvidenceExportReceipt, ExportJob, ExportOutcome,
    ExportReceipt, ExportStage, stage_of,
};
use crate::offline_attestation::{
    RuntimeDigestGeometry, RuntimeDigestNode, RuntimeDigestSource, offline_node_transport_commands,
    runtime_transport_program_digest_with_mapping,
};
use crate::preflight::{canonical_of, preflight_canonical, preflight_delivery, preflight_detached};
use crate::prepare::{decode_playback, open_sources_with_frozen_evidence};
use crate::processor::{ClipRenderer, DelayProc, GainProc, OnePoleProc};
use crate::snapshot::RenderSnapshot;
use crate::spec::{
    DynPublish, DynVerify, ExportRequest, Insert, OfflineTransportEventProgram, OutputHooks,
    PluginStateEvidenceRecipe, TailPolicy,
};
use crate::verify::{VerifiedOutput, facts_evidence, reopen_check};

fn no_events(_: &ScheduledEvent<u32>, _: u64) -> Option<NodeEvent> {
    None
}

/// Completed output of [`run`] — the legacy-shaped receipt plus the
/// per-processor plugin-state evidence recipe the evidence-aware
/// entry points echo onto [`EvidenceExportReceipt`].
struct RunCompleted {
    /// The terminal receipt — identical to what the legacy `export`
    /// entry points produce for the same request.
    receipt: ExportReceipt,
    /// The evidence recipe carried beside the request (`None` on the
    /// legacy path and on evidence calls without a recipe).
    plugin_state_evidence: Option<PluginStateEvidenceRecipe>,
}

/// Non-completed terminal states of [`run`]. `Completed` is the `Ok`
/// payload, so this cannot represent a receipt.
#[derive(Debug)]
enum RunStop {
    /// A typed stage failure — no receipt, nothing published.
    Failed {
        /// Where it died.
        stage: ExportStage,
        /// The typed failure.
        error: ExportError,
    },
    /// Cooperative cancellation landed at a phase boundary.
    Cancelled {
        /// `prepare`/`process`/`drain`/`finalize`/`verify`/`publish`.
        phase: &'static str,
    },
}

impl RunStop {
    fn into_export_outcome(self) -> ExportOutcome {
        match self {
            Self::Failed { stage, error } => ExportOutcome::Failed { stage, error },
            Self::Cancelled { phase } => ExportOutcome::Cancelled { phase },
        }
    }

    fn into_evidence_outcome(self) -> EvidenceExportOutcome {
        match self {
            Self::Failed { stage, error } => EvidenceExportOutcome::Failed { stage, error },
            Self::Cancelled { phase } => EvidenceExportOutcome::Cancelled { phase },
        }
    }
}

fn export_outcome(result: Result<RunCompleted, RunStop>) -> ExportOutcome {
    match result {
        Ok(done) => ExportOutcome::Completed {
            receipt: Box::new(done.receipt),
        },
        Err(stop) => stop.into_export_outcome(),
    }
}

fn evidence_outcome(result: Result<RunCompleted, RunStop>) -> EvidenceExportOutcome {
    match result {
        Ok(done) => EvidenceExportOutcome::Completed {
            receipt: Box::new(EvidenceExportReceipt {
                export: done.receipt,
                plugin_state: done.plugin_state_evidence,
            }),
        },
        Err(stop) => stop.into_evidence_outcome(),
    }
}

fn failed(stage: ExportStage, error: impl Into<ExportError>) -> RunStop {
    RunStop::Failed {
        stage,
        error: error.into(),
    }
}

/// Runs one export against a frozen snapshot.
///
/// The render input is `snapshot` alone — live project edits cannot
/// reach it, and no processor instance is shared with any live
/// driver. All failures before publish keep an existing destination
/// byte-for-byte intact and discard the staged temp. Chain processors
/// fail closed ([`RoutingFault::PluginUnavailable`]) — use
/// [`export_with_host`] to provision them.
#[must_use]
pub fn export(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    hooks: OutputHooks,
    job: &ExportJob,
) -> ExportOutcome {
    export_outcome(run(snapshot, request, &[], None, hooks, job, None))
}

/// Explicit broadcast/quantization companion. Uses the normal frozen render,
/// dispatch, cancellation and atomic publish path. No replaceable verify gate.
#[must_use]
pub fn export_delivery(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    recipe: DeliveryRecipe,
    job: &ExportJob,
) -> DeliveryResult {
    export_delivery_inner(snapshot, request, recipe, None, job)
}

/// Measure only the final sealed PCM. A strict rejection is a Verify-stage
/// failure with a diagnostic, never a completed export.
#[must_use]
pub fn export_delivery_qc(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    recipe: DeliveryRecipe,
    qc: crate::delivery::DeliveryQc,
    job: &ExportJob,
) -> DeliveryResult {
    export_delivery_inner(snapshot, request, recipe, Some(qc), job)
}

fn export_delivery_inner(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    recipe: DeliveryRecipe,
    qc: Option<crate::delivery::DeliveryQc>,
    job: &ExportJob,
) -> DeliveryResult {
    let mut delivery = match Delivery::new(recipe, request).and_then(|d| {
        if qc.is_some_and(|policy| !policy.valid()) {
            return Err(PreflightError::InsufficientCapability {
                detail: "invalid delivery QC limits".into(),
            });
        }
        Ok(d)
    }) {
        Ok(d) => d,
        Err(e) => {
            return DeliveryResult {
                outcome: failed(ExportStage::Preflight, e).into_export_outcome(),
                evidence: None,
                measurement: None,
            };
        }
    };
    delivery.qc = qc;
    let outcome = export_outcome(run(
        snapshot,
        request,
        &[],
        None,
        OutputSetup {
            hooks: OutputHooks::default(),
            delivery: Some(delivery.clone()),
            tail_gate: None,
            authored_hold: false,
        },
        job,
        None,
    ));
    let evidence = if outcome.is_completed() {
        delivery.evidence()
    } else {
        None
    };
    DeliveryResult {
        outcome,
        evidence,
        measurement: delivery.measurement(),
    }
}

mod authored_control;
mod tail_gate;

use tail_gate::{ConnectedL1, LiveTailHost, ObservedTailCapture, TailGate};
pub use tail_gate::{L1TailExportCapture, L1TailExportError};

/// Explicit single-processor L1 master export with a live tail gate.
///
/// The actual offline host's Activated callback must collect the observation
/// in `capture` with the offline build runtime sentinel and connection
/// generation. The opaque RF owner, not those numeric tags, proves instance
/// identity. This entry never discovers a runner, accepts an output-hook
/// substitute, grants Exact-cache eligibility or changes the normal exporter.
/// It uses the normal sealed readback and only publishes after the same
/// live control owner acknowledges Stop and revalidates the full proof.
///
/// Only a Known tail, one attested L1 processor and no local inserts are
/// supported. This bounded proof expires after 60 seconds.
#[must_use]
pub fn export_master_with_l1_tail(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    event_programs: &[OfflineTransportEventProgram],
    capture: L1TailExportCapture,
    job: &ExportJob,
    host: &mut PluginHostProcessors,
) -> ExportOutcome {
    let gate = TailGate::manual(capture, host.host());
    run_guarded_master(snapshot, request, event_programs, job, gate, host)
}

/// Export a master with automatic live tail retrieval from each independently
/// attested L1 processor, on its own control instance.
///
/// The caller supplies a host with its existing independent offline
/// attestation source, not a second tail proof or intake callback. The
/// publication gate uses the same lease for retrieval, Stop and
/// revalidation. This does not grant scan/load authority, add a wire
/// operation, or make an output automatically eligible for Exact cache.
/// Requires a Known tail and no local inserts. The output's serial paths
/// add declared tails; parallel paths take their maximum. PDC is separate.
/// The manual [`export_master_with_l1_tail`] remains single-processor only.
#[must_use]
pub fn export_master_with_observed_l1_tail(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    event_programs: &[OfflineTransportEventProgram],
    job: &ExportJob,
    host: &mut PluginHostProcessors,
) -> ExportOutcome {
    let capture = ObservedTailCapture::default();
    let gate = TailGate::observed(capture.clone(), host.host());
    let mut host = LiveTailHost {
        inner: host,
        capture,
    };
    run_guarded_master(snapshot, request, event_programs, job, gate, &mut host)
}

/// Deliberately limit a master export's audible tail to an explicit
/// `Estimated(n)` request. Unlike the strict Known-tail entry, this may
/// truncate even an unbounded or unobservable extension. No fallback from
/// the strict entry invokes this function. Its normal reopen-verified file
/// receipt is explicitly Estimated, never proof of the entire tail or
/// automatic Exact-cache eligibility. The independent offline attestation
/// must cover the actual estimated span; same-owner/state and terminal
/// freshness checks still apply.
#[must_use]
pub fn export_master_with_explicit_l1_tail_limit(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    event_programs: &[OfflineTransportEventProgram],
    job: &ExportJob,
    host: &mut PluginHostProcessors,
) -> ExportOutcome {
    let capture = ObservedTailCapture::default();
    let gate = TailGate::observed_limit(capture.clone(), host.host());
    let mut host = LiveTailHost {
        inner: host,
        capture,
    };
    run_guarded_master(snapshot, request, event_programs, job, gate, &mut host)
}

fn run_guarded_master(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    event_programs: &[OfflineTransportEventProgram],
    job: &ExportJob,
    gate: TailGate,
    host: &mut dyn ProcessorHost,
) -> ExportOutcome {
    if !gate.accepts_request(request.tail) || !request.inserts.is_empty() {
        return failed(
            ExportStage::Preflight,
            ExportError::L1Tail(L1TailExportError::UnsupportedShape),
        )
        .into_export_outcome();
    }
    let setup = OutputSetup {
        hooks: OutputHooks::default(),
        delivery: None,
        tail_gate: Some(gate),
        authored_hold: false,
    };
    export_outcome(run(
        snapshot,
        request,
        event_programs,
        None,
        setup,
        job,
        Some(host),
    ))
}

struct OutputSetup {
    hooks: OutputHooks,
    delivery: Option<Delivery>,
    tail_gate: Option<TailGate>,
    authored_hold: bool,
}
impl From<OutputHooks> for OutputSetup {
    fn from(hooks: OutputHooks) -> Self {
        Self {
            hooks,
            delivery: None,
            tail_gate: None,
            authored_hold: false,
        }
    }
}

/// [`export`] with a [`ProcessorHost`] for semantic chain processors —
/// the same provisioning boundary the realtime routing engine uses,
/// always in [`BuildMode::Offline`]. Compiles bounded authored sample-and-hold
/// sources on their absolute project grid. Unsupported control combinations
/// and mismatched offline attestations fail rather than publishing a file
/// with missing control.
#[must_use]
pub fn export_with_host(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    hooks: OutputHooks,
    job: &ExportJob,
    host: &mut dyn ProcessorHost,
) -> ExportOutcome {
    export_outcome(run(
        snapshot,
        request,
        &[],
        None,
        OutputSetup {
            authored_hold: true,
            ..hooks.into()
        },
        job,
        Some(host),
    ))
}

/// [`export_with_host`] with explicit node-scoped offline transport
/// event programs.
///
/// Programs are passed beside [`ExportRequest`] rather than hidden in
/// the frozen project snapshot or a type-erased installer callback.
/// Keeping them a companion input preserves source compatibility for
/// existing `ExportRequest` construction while making every target
/// scope and `TransportPlan` explicit at the render boundary. When the
/// slice is empty, this explicit-program entry does not generate any plan.
/// Use [`export_with_host`] for the supported authored sample-and-hold path.
///
/// Every targeted node must lower to a semantic chain processor and
/// expose the existing plugin control seam. Installation and the
/// render start seek/play requests are completed before the first
/// render callback; invalid programs, install rejection and seek/play
/// staging inconsistency fail closed before output is produced.
#[must_use]
pub fn export_with_host_and_event_programs(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    event_programs: &[OfflineTransportEventProgram],
    hooks: OutputHooks,
    job: &ExportJob,
    host: &mut dyn ProcessorHost,
) -> ExportOutcome {
    export_outcome(run(
        snapshot,
        request,
        event_programs,
        None,
        hooks,
        job,
        Some(host),
    ))
}

/// Evidence-aware [`export`]: the same frozen snapshot, request,
/// hooks and job, plus a per-processor plugin-state evidence recipe
/// carried beside [`ExportRequest`] — the same companion-input shape
/// [`export_with_host_and_event_programs`] uses for transport
/// programs, so `ExportRequest`'s public fields stay frozen.
///
/// `plugin_state` and [`ExportRequest::plugin_state`] are mutually
/// exclusive: combining the evidence recipe with the legacy aggregate
/// recipe is a preflight failure, never a merged claim. `None` makes
/// no plugin-state claim, exactly like the legacy field. The
/// completed receipt is [`EvidenceExportReceipt`] — the legacy
/// [`ExportReceipt`] view plus the evidence recipe verbatim.
///
/// Node-scoped transport event programs need a [`ProcessorHost`] to
/// install onto — use
/// [`export_with_host_and_plugin_state_evidence`] for that pairing.
#[must_use]
pub fn export_with_plugin_state_evidence(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    plugin_state: Option<PluginStateEvidenceRecipe>,
    hooks: OutputHooks,
    job: &ExportJob,
) -> EvidenceExportOutcome {
    evidence_outcome(run(snapshot, request, &[], plugin_state, hooks, job, None))
}

/// [`export_with_plugin_state_evidence`] with a [`ProcessorHost`] for
/// semantic chain processors — the same provisioning boundary
/// [`export_with_host`] uses, always in [`BuildMode::Offline`].
#[must_use]
pub fn export_with_host_and_plugin_state_evidence(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    plugin_state: Option<PluginStateEvidenceRecipe>,
    event_programs: &[OfflineTransportEventProgram],
    hooks: OutputHooks,
    job: &ExportJob,
    host: &mut dyn ProcessorHost,
) -> EvidenceExportOutcome {
    evidence_outcome(run(
        snapshot,
        request,
        event_programs,
        plugin_state,
        hooks,
        job,
        Some(host),
    ))
}

/// Fixed lowering bounds for the offline path — the realtime engine
/// takes caller budgets; an export has no caller budget channel, so
/// the offline lowering gets generous fixed ceilings that still fail
/// closed on pathological graphs.
const LOWER_MAX_NODES: usize = 1 << 16;
const LOWER_MAX_CONNECTIONS: usize = 1 << 17;
/// The offline build's single plan generation — a stateless export
/// has no generation lineage; `1` is its first and only generation.
const OFFLINE_GENERATION: u64 = 1;
const OFFLINE_EXPORT_RUNTIME: RuntimeInstanceId = RuntimeInstanceId(0);

fn graph_failure(detail: impl Into<String>) -> RunStop {
    failed(
        ExportStage::Compile,
        ExportError::Graph {
            detail: detail.into(),
        },
    )
}

// Match the compiler's PDC path lengths, not its delay-line allocation.
// Playback renderers (not yet constructed) and graph boundaries have zero latency.
fn decode_latency(
    graph: &ValidatedGraph,
    pending: &BTreeMap<NodeId, Box<dyn GraphProcessor>>,
    max_delay_frames: u32,
) -> Result<u64, RunStop> {
    let spec = graph.spec();
    let mut parents: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    for edge in spec.connections() {
        let port = spec
            .port(edge.to().port)
            .ok_or_else(|| graph_failure("decode budget edge has no destination port"))?;
        if !matches!(port.format(), PortFormat::Audio(_)) {
            continue;
        }
        if edge.delay() != EdgeDelay::Zero {
            return Err(graph_failure(
                "decode budget does not support delayed audio edges",
            ));
        }
        parents
            .entry(port.owner())
            .or_default()
            .push(edge.from().node);
    }

    let mut accumulated = BTreeMap::new();
    let mut total = 0;
    for node in graph.mapping().node_order() {
        let mut upstream_max = 0;
        for parent in parents.get(node).into_iter().flatten() {
            let latency = accumulated.get(parent).ok_or_else(|| {
                graph_failure(format!(
                    "decode budget has no upstream latency for {parent}"
                ))
            })?;
            upstream_max = upstream_max.max(*latency);
        }
        let own = pending.get(node).map_or(0, |p| p.latency());
        let path = u64::from(own) + upstream_max;
        if path > u64::from(max_delay_frames) {
            return Err(graph_failure(format!(
                "decode budget graph latency {path} exceeds compiler limit {max_delay_frames}"
            )));
        }
        accumulated.insert(*node, path);
        total = total.max(path);
    }
    Ok(total)
}

enum Target {
    Master(Box<OutputSetup>),
    Stems(stems::Targets),
    Bounce(bounce::TargetTap),
}

enum Completed {
    Master(Box<RunCompleted>),
    Stems(stems::Delivery),
    Bounce(Box<bounce::SealedBounceAudio>),
    #[cfg(test)]
    Measured {
        capture: bounce::CapturedTap,
        latency: u64,
    },
}

fn run(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    event_programs: &[OfflineTransportEventProgram],
    plugin_state_evidence: Option<PluginStateEvidenceRecipe>,
    setup: impl Into<OutputSetup>,
    job: &ExportJob,
    host: Option<&mut dyn ProcessorHost>,
) -> Result<RunCompleted, RunStop> {
    match dispatch(
        snapshot,
        request,
        event_programs,
        plugin_state_evidence,
        Target::Master(Box::new(setup.into())),
        job,
        host,
    )? {
        Completed::Master(result) => Ok(*result),
        _ => Err(graph_failure("master dispatch returned a tap receipt")),
    }
}

#[expect(clippy::too_many_lines, reason = "one orchestration pass")]
fn dispatch(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    event_programs: &[OfflineTransportEventProgram],
    plugin_state_evidence: Option<PluginStateEvidenceRecipe>,
    mode: Target,
    job: &ExportJob,
    mut host: Option<&mut dyn ProcessorHost>,
) -> Result<Completed, RunStop> {
    // ---- preflight (static) ----------------------------------------
    let recipe = match &mode {
        Target::Master(setup) => setup
            .delivery
            .as_ref()
            .map_or_else(DeliveryRecipe::default, |d| d.recipe.clone()),
        Target::Stems(_) | Target::Bounce(_) => DeliveryRecipe::default(),
    };
    let options = recipe
        .broadcast
        .options()
        .map_err(|e| failed(ExportStage::Preflight, e))?;
    if matches!(&mode, Target::Bounce(_)) {
        preflight_detached(snapshot, request)
    } else {
        preflight_delivery(snapshot, request, plugin_state_evidence.as_ref(), &recipe)
    }
    .map_err(|e| failed(ExportStage::Preflight, e))?;

    let authored = if matches!(&mode, Target::Master(setup) if setup.authored_hold) {
        Some(authored_control::AuthoredTargets::discover(
            &snapshot.project,
        )?)
    } else {
        None
    };
    // Event-program scopes are explicit render input, so reject
    // duplicate or nonexistent semantic processor nodes before any
    // decode, instance creation or output staging. Frame-base
    // consistency is checked against the connected control below.
    let mut event_program_map = BTreeMap::new();
    for program in event_programs {
        if event_program_map
            .insert(program.processor, program)
            .is_some()
        {
            return Err(failed(
                ExportStage::Preflight,
                PreflightError::InvalidTransportProgram {
                    processor: Some(program.processor),
                    detail: "duplicate offline transport program scope".into(),
                },
            ));
        }
        if !snapshot
            .project
            .routing
            .processors
            .contains_key(&program.processor)
        {
            return Err(failed(
                ExportStage::Preflight,
                PreflightError::InvalidTransportProgram {
                    processor: Some(program.processor),
                    detail: "program scope is absent from the frozen routing snapshot".into(),
                },
            ));
        }
    }

    // ---- verified prepare ------------------------------------------
    // An unsupported codec is a *preflight* refusal — the codec is a
    // known source fact the request cannot satisfy — not a prepare
    // corruption. `Cancelled` is an outcome, not a failure.
    let (mut opened, frozen_sources) =
        open_sources_with_frozen_evidence(&snapshot.project, &snapshot.media_root, &job.cancel)
            .map_err(|e| match e {
                ResolveError::Cancelled => RunStop::Cancelled { phase: "prepare" },
                ResolveError::UnsupportedCodec { source_id, detail } => failed(
                    ExportStage::Preflight,
                    PreflightError::UnsupportedCodec { source_id, detail },
                ),
                e => failed(ExportStage::Prepare, e),
            })?;
    preflight_canonical(snapshot, request, &opened)
        .map_err(|e| failed(ExportStage::Preflight, e))?;

    // ---- semantic lowering (BuildMode::Offline) ----------------------
    // The semantic graph runs at the project's declared port channel
    // geometry — `request.engine.channels` is the *output tap* count,
    // bridged only by the explicit channel map on the sink edge (an
    // explicit output declaration, never an implicit downmix).
    let engine = request.engine;
    let Some(port_channels) = snapshot.project.routing.port_channel_count() else {
        return Err(failed(
            ExportStage::Preflight,
            PreflightError::RoutingLowering {
                fault: RoutingFault::UnsupportedFormatOrTimeMap,
                detail: "routing ports declare mixed or no channel counts".into(),
            },
        ));
    };
    let Ok(graph_channels) = u16::try_from(port_channels) else {
        return Err(failed(
            ExportStage::Preflight,
            PreflightError::RoutingLowering {
                fault: RoutingFault::UnsupportedFormatOrTimeMap,
                detail: format!("port channel count {port_channels} out of range"),
            },
        ));
    };
    let lower_engine = EngineConfig {
        channels: graph_channels,
        ..engine
    };
    let graph_format = engine_format(&lower_engine);
    let sink_format = AudioFormat {
        layout: if engine.channels == 1 {
            ChannelLayout::Mono
        } else {
            ChannelLayout::Stereo
        },
        ..graph_format
    };
    // A stateless export has no engine/source-format generation
    // lineage — `0` is the honest sentinel; coherence evidence lives
    // in `project_revision` + `routing_fingerprint` +
    // `capability_generation`, all computed from the frozen snapshot.
    let key = RoutingBuildKey {
        project_id: snapshot.project.project_id,
        project_revision: snapshot.ids.live_revision,
        routing_fingerprint: routing_fingerprint(&snapshot.project),
        capability_generation: port_capability_generation(&snapshot.project),
        engine_config_generation: 0,
        source_format_generation: 0,
        lowering_policy_version: LOWERING_POLICY_VERSION,
        build_mode: BuildMode::Offline,
        device_clock_epoch: RuntimeClockEpochRef(0),
        runtime_instance: OFFLINE_EXPORT_RUNTIME,
    };
    let budget = BuildBudget {
        max_nodes: LOWER_MAX_NODES,
        max_connections: LOWER_MAX_CONNECTIONS,
        max_frames: usize::try_from(request.max_block).unwrap_or(usize::MAX),
    };
    let strips = match &mode {
        Target::Master(_) => Vec::new(),
        Target::Stems(set) => set.strips(),
        Target::Bounce(tap) => vec![tap.strip],
    };
    let (lowered, tap_ports) = lower_semantic_taps(
        &snapshot.project,
        &|id: SourceId| canonical_of(&opened, id),
        &lower_engine,
        &key,
        OFFLINE_GENERATION,
        &budget,
        (
            SemanticOutput {
                insert_count: request.inserts.len(),
                format: Some(sink_format),
            },
            &strips,
        ),
    )
    .map_err(|e| {
        failed(
            ExportStage::Preflight,
            PreflightError::RoutingLowering {
                fault: e.fault(),
                detail: format!("{e:?}"),
            },
        )
    })?;
    if let Target::Bounce(tap) = &mode {
        tap.check_lowered(&lowered, &tap_ports)?;
    }
    // Every skip is explicit: `Muted`, `CompSilence` and
    // `SupersededByComp` are intentional silence — anything else is a
    // refused render, never a silent drop. `MidiClip` refuses too:
    // a MIDI clip is content the audio render cannot produce —
    // dropping it silently would masquerade as an empty render.
    for skipped in &lowered.skipped {
        match skipped {
            SkippedPlayback::Muted { .. }
            | SkippedPlayback::CompSilence { .. }
            | SkippedPlayback::SupersededByComp { .. }
            | SkippedPlayback::ReplacedByFreeze { .. } => {}
            SkippedPlayback::FrozenUnavailable { .. } => {
                return Err(failed(
                    ExportStage::Preflight,
                    PreflightError::RoutingLowering {
                        fault: RoutingFault::MissingSource,
                        detail: format!("{skipped:?}"),
                    },
                ));
            }
            SkippedPlayback::RateMismatch { clip_id, .. }
            | SkippedPlayback::UnresolvableAnchor { clip_id }
            | SkippedPlayback::MissingSource { clip_id, .. }
            | SkippedPlayback::MidiClip { clip_id, .. }
            | SkippedPlayback::UnsupportedSmpteSmf { clip_id }
            | SkippedPlayback::UnsupportedMapping { clip_id }
            | SkippedPlayback::ClipGainUnavailable { clip_id } => {
                return Err(failed(
                    ExportStage::Preflight,
                    PreflightError::UnrenderableClip {
                        clip_id: *clip_id,
                        reason: format!("{skipped:?}"),
                    },
                ));
            }
            SkippedPlayback::CompProjection { comp_id, .. }
            | SkippedPlayback::CompSegment { comp_id, .. }
            | SkippedPlayback::CompOverlap { comp_id, .. } => {
                return Err(failed(
                    ExportStage::Preflight,
                    PreflightError::UnrenderableComp {
                        comp_id: *comp_id,
                        detail: format!("{skipped:?}"),
                    },
                ));
            }
        }
    }
    // Zero playback nodes — an all-muted or clip-free export — is a
    // refusal, not a silently empty file.
    if lowered.playbacks.is_empty() {
        return Err(failed(
            ExportStage::Preflight,
            PreflightError::NothingToRender,
        ));
    }
    let tail = request.tail.unwrap_or(TailPolicy::None);
    let play_pos = request.range_start.saturating_sub(request.preroll);
    let mut pending: BTreeMap<NodeId, Box<dyn GraphProcessor>> = BTreeMap::new();

    let clip_gain_faults = Arc::new(AtomicU64::new(0));
    let clip_gains = ClipGainGraph::prepare(
        &snapshot.project,
        EngineConfig {
            block_frames: usize::try_from(request.max_block.max(1)).unwrap_or(usize::MAX),
            ..lower_engine
        },
        &lowered.playbacks,
        Arc::clone(&clip_gain_faults),
    )
    .map_err(|error| {
        failed(
            ExportStage::Preflight,
            PreflightError::RoutingLowering {
                fault: RoutingFault::UnsupportedFormatOrTimeMap,
                detail: format!("clip gain: {error}"),
            },
        )
    })?;
    let strip_faults = Arc::new(AtomicU64::new(0));
    let strip_controls = StripControlGraph::prepare(
        &snapshot.project,
        EngineConfig {
            block_frames: usize::try_from(request.max_block.max(1)).unwrap_or(usize::MAX),
            // Strip geometry is the semantic graph, not the selected WAV sink.
            ..lower_engine
        },
        lowered.node_roles.values().filter_map(|role| match role {
            SemanticNodeRole::StripFader { strip, .. } => Some(*strip),
            _ => None,
        }),
        Arc::clone(&strip_faults),
    )
    .map_err(|error| {
        failed(
            ExportStage::Preflight,
            PreflightError::RoutingLowering {
                fault: RoutingFault::UnsupportedFormatOrTimeMap,
                detail: format!("strip control: {error}"),
            },
        )
    })?;

    // Semantic graph nodes the lowering emitted beyond playbacks:
    // strip faders, send gains and chain processors. Fader/gain
    // stages are deterministic Synvelis processors; chain processors
    // go through the same [`ProcessorHost`] boundary the realtime
    // engine uses — absent a host they fail closed, never bypassed.
    // `held` retains every connection's lease/control/state halves
    // until the render completes — dropping a lease early would tear
    // the plugin instance down mid-render.
    let mut held = Vec::new();
    let block = request.max_block.max(1);
    for (node, role) in &lowered.node_roles {
        if job.cancel.is_cancelled() {
            return Err(RunStop::Cancelled { phase: "prepare" });
        }
        match role {
            SemanticNodeRole::Playback(_) => {}
            SemanticNodeRole::StripFader { strip, gains } => {
                pending.insert(
                    *node,
                    Box::new(StripProcessor::offline(
                        *gains,
                        strip_controls.as_ref(),
                        *strip,
                        play_pos,
                    )),
                );
            }
            SemanticNodeRole::SendGain { gain, .. } => {
                pending.insert(*node, Box::new(GainProcessor::new(*gain)));
            }
            SemanticNodeRole::ChainProcessor { processor } => {
                let Some(host) = host.as_deref_mut() else {
                    return Err(failed(
                        ExportStage::Preflight,
                        PreflightError::RoutingLowering {
                            fault: RoutingFault::PluginUnavailable,
                            detail: format!("chain processor {processor} needs a ProcessorHost"),
                        },
                    ));
                };
                let Some(semantic) = snapshot.project.routing.processors.get(processor) else {
                    return Err(failed(
                        ExportStage::Preflight,
                        PreflightError::RoutingLowering {
                            fault: RoutingFault::InvalidRouting,
                            detail: format!("chain processor {processor} missing from model"),
                        },
                    ));
                };
                let mut ports = Vec::with_capacity(semantic.port_ids.len());
                for port_id in &semantic.port_ids {
                    let Some(port) = snapshot.project.routing.ports.get(port_id) else {
                        return Err(failed(
                            ExportStage::Preflight,
                            PreflightError::RoutingLowering {
                                fault: RoutingFault::PortUnresolved,
                                detail: format!(
                                    "chain processor {processor} port {port_id} unresolved"
                                ),
                            },
                        ));
                    };
                    ports.push(port.clone());
                }
                let state = snapshot
                    .project
                    .plugin_instances
                    .instances
                    .get(processor)
                    .and_then(|owner| owner.authored_state.as_ref());
                let attested = host
                    .connect_with_offline_attestation_and_preset_state(
                        ProcessorConnectRequest {
                            processor: semantic.clone(),
                            ports,
                            mode: BuildMode::Offline,
                            generation: OFFLINE_GENERATION,
                            node: *node,
                            port_format: graph_format,
                            max_frames: block,
                        },
                        state,
                    )
                    .map_err(|e| {
                        failed(
                            ExportStage::Preflight,
                            PreflightError::RoutingLowering {
                                fault: e.fault(),
                                detail: format!("{e:?}"),
                            },
                        )
                    })?;
                let offline_attestation = attested.offline_attestation;
                let connection = attested.connection;
                // Offline builds accept only certified-exact instances —
                // `Unknown`/`Declared` are never treated as verified.
                if connection.processor.offline_support() != OfflineRenderSupport::Verified {
                    return Err(failed(
                        ExportStage::Preflight,
                        PreflightError::RoutingLowering {
                            fault: RoutingFault::OfflineCapabilityMismatch,
                            detail: format!(
                                "chain processor {processor} is not OfflineRenderSupport::Verified"
                            ),
                        },
                    ));
                }
                // A real plugin connection (the host halves that can drive
                // control/state) must carry the scoped attestation whose
                // measurement made it `Verified`. Static in-memory test
                // processors have no such halves and remain unattested.
                let requires_attestation =
                    connection.control.is_some() || connection.state_handle.is_some();
                if requires_attestation {
                    let Some(attestation) = offline_attestation.as_ref() else {
                        return Err(failed(
                            ExportStage::Preflight,
                            PreflightError::OfflineAttestationMissing {
                                processor: *processor,
                                detail:
                                    "plugin control/state connection carries no scoped attestation"
                                        .into(),
                            },
                        ));
                    };
                    if attestation.status() != OfflineAttestationStatus::Verified {
                        return Err(failed(
                            ExportStage::Preflight,
                            PreflightError::OfflineAttestationScope {
                                processor: *processor,
                                detail: format!(
                                    "attestation status is {:?}, not Verified",
                                    attestation.status()
                                ),
                            },
                        ));
                    }
                    let synvelis_project::ProcessorBinding::Resolved(plugin) = &semantic.binding
                    else {
                        return Err(failed(
                            ExportStage::Preflight,
                            PreflightError::OfflineAttestationScope {
                                processor: *processor,
                                detail: "attested connection is not a resolved plugin binding"
                                    .into(),
                            },
                        ));
                    };
                    let scope = attestation.scope();
                    // The guard's Known or Estimated authority depends on
                    // both the typed scope AND the exact runtime digest.
                    // A digest for this span cannot repair a different
                    // scope tail claim supplied beside it.
                    let expected_tail = match tail {
                        TailPolicy::None => TailSpec::None,
                        TailPolicy::Known(n) => TailSpec::Known(n),
                        TailPolicy::Estimated(n) => TailSpec::Estimated(n),
                    };
                    if matches!(&mode, Target::Master(setup) if setup.tail_gate.is_some())
                        && scope.tail != expected_tail
                    {
                        return Err(failed(
                            ExportStage::Preflight,
                            PreflightError::OfflineAttestationScope {
                                processor: *processor,
                                detail: "attested tail classification/length differs from the guarded request".into(),
                            },
                        ));
                    }
                    if scope.plugin_id != plugin.descriptor
                        || scope.plugin_version != plugin.version
                    {
                        return Err(failed(
                            ExportStage::Preflight,
                            PreflightError::OfflineAttestationScope {
                                processor: *processor,
                                detail: format!(
                                    "attestation plugin {}@{} does not match binding {}@{}",
                                    scope.plugin_id,
                                    scope.plugin_version,
                                    plugin.descriptor,
                                    plugin.version
                                ),
                            },
                        ));
                    }
                    if scope.port_format != graph_format {
                        return Err(failed(
                            ExportStage::Preflight,
                            PreflightError::OfflineAttestationScope {
                                processor: *processor,
                                detail: format!(
                                    "attestation port format {:?} does not match graph format {:?}",
                                    scope.port_format, graph_format
                                ),
                            },
                        ));
                    }
                }
                let synvelis_player::ProcessorConnection {
                    processor: instance,
                    lease,
                    control,
                    state_handle,
                } = connection;
                pending.insert(*node, instance);
                held.push((
                    *processor,
                    lease,
                    control,
                    state_handle,
                    offline_attestation,
                ));
            }
        }
    }
    for (insert, spec) in lowered.inserts.iter().zip(request.inserts.iter()) {
        // Insert nodes run at the *graph* format inside the semantic
        // graph — channel state must match the node's port format,
        // which is the project geometry, not the output tap count.
        let channels = usize::from(graph_channels);
        let proc: Box<dyn GraphProcessor> = match *spec {
            Insert::Gain { gain_db } => Box::new(GainProc::new(gain_db)),
            Insert::OnePole { a, latency } => Box::new(OnePoleProc::new(a, latency, channels)),
            Insert::Delay { frames } => Box::new(DelayProc::new(frames, channels)),
        };
        pending.insert(insert.node_id, proc);
    }
    // ---- validate + size the decode window ---------------------------
    let mut graph_project = GraphProject::new();
    graph_project.prepare(lowered.spec.clone()).map_err(|e| {
        failed(
            ExportStage::Compile,
            ExportError::Graph {
                detail: format!("{e}"),
            },
        )
    })?;
    let validated = graph_project
        .published()
        .expect("prepare just published")
        .graph();
    let config = CompilerConfig {
        max_frames: usize::try_from(block).unwrap_or(usize::MAX),
        ..CompilerConfig::default()
    };
    let budget_latency = decode_latency(validated, &pending, config.max_delay_frames)?;
    let invalid_geometry = || {
        failed(
            ExportStage::Preflight,
            PreflightError::InvalidRange {
                detail: "render drive including tail and graph latency exceeds signed frame range"
                    .into(),
            },
        )
    };
    let play_pos_i64 = i64::try_from(play_pos).map_err(|_| invalid_geometry())?;
    let drive_end = request
        .range_end
        .checked_add(tail.frames())
        .and_then(|end| end.checked_add(budget_latency))
        .filter(|end| i64::try_from(*end).is_ok())
        .ok_or_else(invalid_geometry)?;

    let mut digest_sources = Vec::new();
    for binding in &lowered.playbacks {
        let opened_src = opened.get_mut(&binding.source_id).ok_or_else(|| {
            let error = match binding.content {
                NodeContent::Clip(clip_id) => PreflightError::MissingSource {
                    clip_id,
                    source_id: binding.source_id,
                },
                NodeContent::FrozenTrack(track) => PreflightError::RoutingLowering {
                    fault: RoutingFault::MissingSource,
                    detail: format!(
                        "frozen track {track} references missing source {}",
                        binding.source_id
                    ),
                },
                content => PreflightError::UnrenderableComp {
                    comp_id: content.comp_id().expect("comp content carries a comp id"),
                    detail: format!(
                        "{content:?} references missing source {}",
                        binding.source_id
                    ),
                },
            };
            failed(ExportStage::Prepare, error)
        })?;
        let decoded = decode_playback(opened_src, binding, play_pos..drive_end, &job.cancel)
            .map_err(|e| match e {
                ResolveError::Cancelled => RunStop::Cancelled { phase: "prepare" },
                e => failed(ExportStage::Prepare, e),
            })?;
        digest_sources.push(RuntimeDigestSource {
            source_id: binding.source_id,
            content_digest: opened_src.digest.clone(),
            canonical: binding.canonical,
            window: binding.window,
            decode_range: play_pos..drive_end,
        });
        pending.insert(
            binding.node_id,
            Box::new(
                ClipRenderer::new(
                    decoded.planes,
                    decoded.base,
                    binding.window,
                    binding.fade,
                    play_pos_i64,
                    request.clip_support,
                )
                .with_loop(binding.loop_window)
                .with_clip_gain(
                    clip_gains
                        .as_ref()
                        .and_then(|graph| graph.stage(binding.content)),
                ),
            ),
        );
    }

    // ---- compile + validate the decode budget ------------------------
    let mut factory = |node: &NodeSpec,
                       _existing: Option<&InstalledInfo>|
     -> Result<PrepareOutcome, FactoryError> {
        pending
            .remove(&node.id())
            .map_or(Ok(PrepareOutcome::Boundary), |p| Ok(PrepareOutcome::New(p)))
    };
    let mut prepared = PreparedRender::compile(validated, &mut factory, config, 64, 64)
        .map_err(|e| failed(ExportStage::Compile, e))?;
    let node_support = prepared.capabilities().clone();
    let total_latency = prepared.total_latency();
    if total_latency != budget_latency {
        return Err(graph_failure(format!(
            "compiled graph latency {total_latency} differs from decode budget latency {budget_latency}"
        )));
    }
    if let Some(controls) = strip_controls {
        controls
            .bind_compiled_time(&lowered, prepared.plan())
            .map_err(|error| {
                failed(
                    ExportStage::Preflight,
                    PreflightError::RoutingLowering {
                        fault: RoutingFault::UnsupportedFormatOrTimeMap,
                        detail: format!("strip control timing: {error}"),
                    },
                )
            })?;
    }

    // Bind authored controls only to connected offline runtime nodes. Retain
    // their validated dispatchers through render and sealed-output verification.
    let mut authored_installs = BTreeMap::new();
    if let Some(authored) = authored {
        for processor in authored.processors() {
            if !held.iter().any(|(id, ..)| *id == processor) {
                return Err(failed(
                    ExportStage::Preflight,
                    PreflightError::InvalidTransportProgram {
                        processor: Some(processor),
                        detail: "authored hold did not lower to an offline chain processor".into(),
                    },
                ));
            }
        }
        let nodes: BTreeMap<_, _> = lowered
            .node_roles
            .iter()
            .filter_map(|(node, role)| match role {
                SemanticNodeRole::ChainProcessor { processor } => Some((*processor, *node)),
                _ => None,
            })
            .collect();
        for (processor, _, control, handle, attestation) in &mut held {
            if !authored.contains(*processor) {
                continue;
            }
            let fail = |detail| {
                failed(
                    ExportStage::Preflight,
                    PreflightError::TransportProgramInstall {
                        processor: *processor,
                        detail,
                    },
                )
            };
            let control = control
                .take()
                .ok_or_else(|| fail("authored hold has no attached control".into()))?;
            let endpoint = handle
                .and_then(|handle| host.as_deref()?.parameter_snapshot_endpoint(handle))
                .ok_or_else(|| fail("authored hold has no attached parameter registry".into()))?;
            let enumeration = endpoint
                .query()
                .map_err(|e| fail(format!("authored hold registry: {e:?}")))?;
            let attestation = attestation
                .as_ref()
                .ok_or_else(|| fail("authored hold lacks offline attestation".into()))?;
            let installed = authored.install(
                &snapshot.project,
                *processor,
                nodes[processor],
                control,
                enumeration,
                attestation,
                OFFLINE_GENERATION,
                engine.sample_rate,
                block,
                play_pos..drive_end,
                &job.cancel,
            )?;
            authored_installs.insert(*processor, installed);
        }
    }

    // ---- install explicit offline event programs ----------------------
    // Installation is deliberately after compile and before the first
    // render callback: only successfully provisioned, capability-
    // verified nodes receive control traffic. The control objects are
    // non-RT staging halves, so a failed push is known synchronously
    // and the export can refuse before touching the destination.
    for processor in event_program_map.keys() {
        if !held
            .iter()
            .any(|(held_processor, ..)| held_processor == processor)
        {
            return Err(failed(
                ExportStage::Preflight,
                PreflightError::InvalidTransportProgram {
                    processor: Some(*processor),
                    detail: "program scope did not lower to a chain-processor node".into(),
                },
            ));
        }
    }
    for (processor, _, control, _, _) in &mut held {
        let Some(program) = event_program_map.get(processor) else {
            continue;
        };
        let Some(control) = control.as_mut() else {
            return Err(failed(
                ExportStage::Preflight,
                PreflightError::TransportProgramInstall {
                    processor: *processor,
                    detail: "host supplied no plugin control seam for the targeted node".into(),
                },
            ));
        };
        if program.plan.frame_base != control.frame_base() {
            return Err(failed(
                ExportStage::Preflight,
                PreflightError::InvalidTransportProgram {
                    processor: Some(*processor),
                    detail: format!(
                        "plan frame base {:?} does not match control frame base {:?}",
                        program.plan.frame_base,
                        control.frame_base()
                    ),
                },
            ));
        }
        let control_base = control.frame_base();
        control
            .install_plan(Arc::clone(&program.plan), 0)
            .map_err(|e| {
                failed(
                    ExportStage::Preflight,
                    PreflightError::TransportProgramInstall {
                        processor: *processor,
                        detail: format!("{e:?}"),
                    },
                )
            })?;
        if play_pos > 0 {
            control
                .request(
                    TransportCommand::Seek(MediaTime::new(play_pos_i64, control_base)),
                    0,
                )
                .map_err(|e| {
                    failed(
                        ExportStage::Preflight,
                        PreflightError::TransportProgramSeekPlay {
                            processor: *processor,
                            detail: format!("seek request rejected: {e:?}"),
                        },
                    )
                })?;
        }
        control.request(TransportCommand::Play, 0).map_err(|e| {
            failed(
                ExportStage::Preflight,
                PreflightError::TransportProgramSeekPlay {
                    processor: *processor,
                    detail: format!("play request rejected: {e:?}"),
                },
            )
        })?;
    }

    // ---- transport + render geometry ----------------------------------
    let rate = SampleRate::new(engine.sample_rate).map_err(|_| {
        failed(
            ExportStage::Preflight,
            PreflightError::InvalidRange {
                detail: "engine rate must be non-zero".into(),
            },
        )
    })?;
    let base = rate.time_base();
    let mut transport = RenderTransport::<u32> {
        scheduler: TransportScheduler::new(
            base,
            BlockContract::new(1, block, InBlockTransportSupport::Unknown),
            DeliveryPolicy::Exact,
            ScheduleBudget::default(),
        ),
        commands: Vec::new(),
        plans: Vec::new(),
    };
    let epoch = transport.scheduler.epoch();
    if play_pos > 0 {
        transport.commands.push(StagedCommand {
            command: TransportCommand::Seek(MediaTime::new(play_pos_i64, base)),
            due: EngineFrame::new(epoch, 0),
        });
    }
    transport.commands.push(StagedCommand {
        command: TransportCommand::Play,
        due: EngineFrame::new(epoch, 0),
    });
    // Emitted position = position − total_latency ∈ [start, end+tail);
    // the job covers positions [play_pos, end+tail+latency).
    let job_end = drive_end - play_pos;
    let layout = if engine.channels == 1 {
        ChannelLayout::Mono
    } else {
        ChannelLayout::Stereo
    };
    let spec = RenderSpec {
        sample_rate: rate,
        layout,
        output_port: lowered.device_in,
        range_start: request.range_start,
        range_end: request.range_end,
        tail: match tail {
            TailPolicy::None => TailSpec::None,
            TailPolicy::Known(n) => TailSpec::Known(n),
            TailPolicy::Estimated(n) => TailSpec::Estimated(n),
        },
        job_start: 0,
        job_end,
        callback_chunk: block,
    };

    // ---- scoped attestation runtime-digest gate ------------------------
    // This is the last non-RT gate before the first render callback. The
    // digest inputs are the values staged above and the exact decode/render
    // geometry below — never the digest already present in the attestation.
    let digest_geometry = RuntimeDigestGeometry {
        sample_rate: engine.sample_rate,
        graph_channels,
        output_layout: layout,
        range_start: request.range_start,
        range_end: request.range_end,
        tail,
        preroll: request.preroll,
        max_block: block,
        play_pos,
        job_start: spec.job_start,
        job_end: spec.job_end,
        total_latency,
        wire_format: format!("{:?}", request.wire_format),
    };
    for (processor, _, control, _, attestation) in &held {
        let Some(attestation) = attestation else {
            continue;
        };
        let authored_install = authored_installs.get(processor);
        let Some(frame_base) = authored_install
            .map(|installed| installed.dispatch.frame_base())
            .or_else(|| {
                control
                    .as_ref()
                    .map(ruviform_audio_plugin_bridge::PluginNodeControl::frame_base)
            })
        else {
            return Err(failed(
                ExportStage::Preflight,
                PreflightError::OfflineAttestationScope {
                    processor: *processor,
                    detail: "attested node has no control frame base".into(),
                },
            ));
        };
        let commands = offline_node_transport_commands(play_pos, frame_base);
        let node = RuntimeDigestNode {
            processor: *processor,
            frame_base,
            commands: &commands,
            plan: authored_install
                .map(|installed| installed.plan.as_ref())
                .or_else(|| {
                    event_program_map
                        .get(processor)
                        .map(|program| program.plan.as_ref())
                }),
        };
        let actual = runtime_transport_program_digest_with_mapping(
            &digest_geometry,
            &node,
            digest_sources
                .iter()
                .zip(lowered.playbacks.iter().map(|binding| binding.loop_window)),
        );
        if !attestation.runtime_transport_program_matches(&actual) {
            return Err(failed(
                ExportStage::Preflight,
                PreflightError::OfflineTransportDigestMismatch {
                    processor: *processor,
                    expected: attestation.scope().transport_program_sha256.clone(),
                    actual,
                },
            ));
        }
    }

    let armed_tail = match &mode {
        Target::Master(setup) if setup.tail_gate.is_some() && !setup.authored_hold => {
            let gate = setup.tail_gate.as_ref().expect("checked above");
            let refuse = |error| failed(ExportStage::Preflight, ExportError::L1Tail(error));
            let nodes = lowered
                .node_roles
                .iter()
                .filter_map(|(node, role)| match role {
                    SemanticNodeRole::ChainProcessor { processor } => Some((*processor, *node)),
                    _ => None,
                })
                .collect::<BTreeMap<_, _>>();
            let mut connections = Vec::with_capacity(held.len());
            for (processor, _, _, handle, attestation) in &held {
                let (Some(handle), Some(attestation)) = (handle, attestation) else {
                    return Err(refuse(L1TailExportError::UnsupportedShape));
                };
                let Some(synvelis_project::ProcessorBinding::Resolved(plugin)) = snapshot
                    .project
                    .routing
                    .processors
                    .get(processor)
                    .map(|entry| &entry.binding)
                else {
                    return Err(refuse(L1TailExportError::BindingMismatch));
                };
                let node = *nodes
                    .get(processor)
                    .ok_or_else(|| refuse(L1TailExportError::BindingMismatch))?;
                connections.push((
                    node,
                    ConnectedL1 {
                        runtime: key.runtime_instance,
                        generation: OFFLINE_GENERATION,
                        processor: *processor,
                        handle: *handle,
                        plugin,
                        format: graph_format,
                        attestation,
                    },
                ));
            }
            Some(
                gate.admit(&connections, validated, lowered.device_in, tail.frames())
                    .map_err(refuse)?,
            )
        }
        _ => None,
    };

    // ---- staged output + verify/publish --------------------------------
    let OutputSetup {
        hooks, delivery, ..
    } = match mode {
        Target::Master(setup) => *setup,
        Target::Stems(set) => {
            return stems::deliver(
                set,
                prepared,
                &spec,
                &tap_ports,
                request,
                job,
                frozen_sources,
            )
            .map(Completed::Stems);
        }
        Target::Bounce(tap) => {
            // Test-local DSP is not an exact-restored hosted plugin. Exercise this same
            // preparation, resolved source-map check, PDC and capture; never mint an
            // adoptable receipt for the diagnostic or ship an opt-in bypass to callers.
            #[cfg(test)]
            if tap.measure_only {
                let latency = prepared.total_latency();
                return bounce::capture_tap(&tap, prepared, &spec, &tap_ports, request, job)
                    .map(|capture| Completed::Measured { capture, latency });
            }
            return bounce::seal_tap(snapshot, &tap, prepared, &spec, &tap_ports, request, job)
                .map(Box::new)
                .map(Completed::Bounce);
        }
    };
    let OutputHooks {
        wrap_sink,
        verify,
        publish,
        expect_pcm,
    } = hooks;
    let verified_slot = Arc::new(Mutex::new(None::<VerifiedOutput>));
    let slot = Arc::clone(&verified_slot);
    let custom_verify = verify.is_some();
    let readback = delivery.clone();
    let verify_fn: DynVerify = verify.unwrap_or_else(|| {
        Box::new(move |sealed, facts| {
            let observed = if let Some(d) = readback {
                d.verify(sealed, facts)?
            } else {
                reopen_check(sealed, facts, expect_pcm.as_deref())?
            };
            *slot
                .lock()
                .map_err(|_| MediaError::from_kind(ErrorKind::Io))? = Some(observed);
            Ok(())
        })
    });
    let publish_fn: DynPublish =
        publish.unwrap_or_else(|| Box::new(SealedFile::publish) as DynPublish);
    let info = WavOutputSpec {
        sample_rate: rate,
        layout,
        sample_format: request.wire_format,
    }
    .stream_info();
    let encoder = ruviform_io_wav::make_encoder(&info).map_err(|e| {
        failed(
            ExportStage::Preflight,
            PreflightError::InsufficientCapability {
                detail: format!("wav encoder rejected output shape: {e}"),
            },
        )
    })?;
    let encoder: Box<dyn ruviform_media_io::Encoder> = if let Some(d) = delivery {
        Box::new(WireEncoder::new(encoder, d, request))
    } else {
        Box::new(encoder)
    };
    let muxer_info = info.clone();
    let make_muxer: crate::spec::DynMuxerCtor = match wrap_sink {
        Some(wrap) => Box::new(move |staged: &mut StagedFile| {
            ruviform_io_wav::WavMuxer::with_options(
                wrap(staged),
                std::slice::from_ref(&muxer_info),
                options,
            )
            .map(|m| Box::new(m) as Box<dyn Muxer + '_>)
        }),
        None => Box::new(move |staged: &mut StagedFile| {
            ruviform_io_wav::WavMuxer::with_options(
                staged,
                std::slice::from_ref(&muxer_info),
                options,
            )
            .map(|m| Box::new(m) as Box<dyn Muxer + '_>)
        }),
    };
    let staged = StagedFile::create(&request.destination).map_err(|e| {
        failed(
            ExportStage::Preflight,
            ExportError::Io {
                detail: format!("staged output create: {e}"),
            },
        )
    })?;
    let mut tail_failure = None;
    let mut authored_failure = None;
    let mut strip_control_failure = None;
    // RF calls this synchronously after the last processed block and sealing.
    // The public guarded entry has no replacement verify/publish hook.
    let verify_before_publish = |sealed: &mut SealedFile, facts: &OutputFacts| {
        let faulty_blocks = strip_faults.load(Ordering::Relaxed);
        if faulty_blocks != 0 {
            strip_control_failure = Some(ExportError::Graph {
                detail: format!("unrepresentable strip control in {faulty_blocks} blocks"),
            });
            return Err(MediaError::from_kind(ErrorKind::InvalidData));
        }
        let faulty_clip_blocks = clip_gain_faults.load(Ordering::Relaxed);
        if faulty_clip_blocks != 0 {
            strip_control_failure = Some(ExportError::Graph {
                detail: format!("unrepresentable clip gain in {faulty_clip_blocks} blocks"),
            });
            return Err(MediaError::from_kind(ErrorKind::InvalidData));
        }
        for (&processor, install) in &mut authored_installs {
            if let Err(detail) = install.verify() {
                authored_failure = Some(ExportError::AuthoredControl { processor, detail });
                return Err(MediaError::from_kind(ErrorKind::InvalidData));
            }
        }
        verify_fn(sealed, facts)?;
        if let Some(armed) = armed_tail
            && let Err(error) = armed.verify()
        {
            tail_failure = Some(error);
            return Err(MediaError::from_kind(ErrorKind::InvalidData));
        }
        Ok(())
    };
    let output = RenderOutput {
        staged,
        make_muxer,
        encoder,
        // `replace_existing` maps to the publish mode; the old
        // `sync_before_publish: true` contract is `Durability::FileSync`
        // — staged content is synced before the atomic publish, the
        // directory entry itself is not additionally synced.
        publish_options: PublishOptions::new(
            if request.replace_existing {
                PublishMode::Replace
            } else {
                PublishMode::CreateNew
            },
            Durability::FileSync,
        ),
        verify: Some(verify_before_publish),
        publish: publish_fn,
    };

    // ---- sequential drive ------------------------------------------------
    let mut feeder = SilentFeeder;
    let caps = ruviform_io_wav::wav_capabilities();
    match render(
        &mut prepared,
        &mut transport,
        &spec,
        &mut feeder,
        output,
        &job.progress,
        &job.cancel,
        &mut no_events,
    ) {
        Ok(render_receipt) => {
            let verified = verified_slot
                .lock()
                .ok()
                .and_then(|v| v.clone())
                .unwrap_or_else(|| {
                    facts_evidence(
                        usize::from(engine.channels),
                        rate.get(),
                        render_receipt.frames_emitted,
                    )
                });
            debug_assert!(
                verified.reopened || custom_verify,
                "default verify always reopens"
            );
            let tail_evidence = render_receipt.tail_evidence;
            Ok(Completed::Master(Box::new(RunCompleted {
                receipt: ExportReceipt {
                    render: render_receipt,
                    snapshot: snapshot.ids.clone(),
                    source_map: lowered.source_map,
                    capability: CapabilityEvidence {
                        wav_sample_formats: caps
                            .sample_formats
                            .iter()
                            .map(|f| format!("{f:?}"))
                            .collect(),
                        node_support,
                        total_latency,
                        tail_evidence,
                        wav_rf64: recipe.broadcast.container == Container::Rf64,
                        wav_custom_layouts: caps.custom_layouts,
                    },
                    verified,
                    plugin_state: request.plugin_state.clone(),
                    frozen_sources,
                },
                plugin_state_evidence,
            })))
        }
        Err(RenderError::Cancelled { phase }) => Err(RunStop::Cancelled { phase }),
        Err(e) => {
            if let Some(error) = strip_control_failure {
                Err(failed(ExportStage::Verify, error))
            } else if let Some(error) = authored_failure {
                Err(failed(ExportStage::Verify, error))
            } else if let Some(error) = tail_failure {
                Err(failed(ExportStage::Verify, ExportError::L1Tail(error)))
            } else {
                Err(failed(stage_of(&e), e))
            }
        }
    }
}

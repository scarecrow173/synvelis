//! Session-layer routing engine — the [`EnginePort`] implementation
//! that connects [`ProjectSession`](synvelis_workspace::ProjectSession)
//! to [`RoutingEngine`] (SF-03 slice 5).
//!
//! [`SessionRoutingEngine`] is a cloneable handle over shared inner
//! state so both the session (as `Box<dyn EnginePort>`) and headless
//! callers/tests can observe the same engine. On every committed
//! project revision it:
//!
//! 1. counts the notification (`graph_builds`/`last_built_revision`),
//! 2. plans playbacks via [`plan_playbacks`] with a per-build
//!    `canonical_of` probe cache backed by
//!    [`resolver::canonical_format`],
//! 3. prepares one [`PreparedClip`] per playback in plan order,
//! 4. drives `RoutingEngine::prepare` → `publish` with a fresh
//!    [`RoutingCompileRequest`].
//!
//! All activation/last-good/stale/equivalence semantics stay inside
//! `RoutingEngine` — this adapter only supplies honest inputs and
//! records adapter-side clip resolution failures in
//! [`SessionRoutingEngine::last_prepare_error`] without touching the
//! engine's live plan.
//!
//! RCP selection (`synvelis_workspace::rcp_selection`) is
//! intentionally not consumed on this path (synvelis#514): the
//! adapter receives only `(&Project, ProjectRevision)` via
//! [`EnginePort`], has no production supply for `SelectionInputs`
//! (plugin evidence, environment facts, render candidates), and the
//! selection-driven engine build is identical to the direct
//! `prepare`/`publish` driven here. Selection remains a caller-driven
//! decision layer until its input supply chain and a live
//! `ExecutionSelection` consumer exist.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use ruviform_audio::typed::{ProcessError, SharedStatusSnapshot};
use ruviform_audio_core::{AudioFormat, NonFiniteBlockReport};
use ruviform_media_core::{
    EngineFrame, MediaDuration, MediaRange, MediaTime, MidiEvent, ScheduleCorrelationToken,
    TimeBase, TransportCommand, TransportSpan,
};
use ruviform_media_reader::PrefetchConfig;

use synvelis_player::driver::{DriverState, PlayReport, PumpPolicy};
use synvelis_player::freeze_wav::{
    FrozenPlaybackEvidence, FrozenPlaybackReady, prepare_frozen_playback,
    verify_frozen_history_transition,
};
use synvelis_player::host::ProcessorHost;
use synvelis_player::lowering::{EngineConfig, NodeContent, plan_midi_clips, plan_playbacks};
use synvelis_player::plugin_state::PluginStateEndpoint;
use synvelis_player::probe_trace::{ProbeTraceBridge, ProbeTraceControlBridge};
use synvelis_player::process_boundary::{BoundaryPoint, ProcessBoundaryPlan};
use synvelis_player::resolver::{self, PreparedClip};
use synvelis_player::routing_control::{
    BoundaryStageError, RoutingControlDispatch, RoutingControlPlane, ScheduledAutomationControl,
    ScheduledControlBatch, ScheduledControlBatchItem, ScheduledPlanInstallControl,
    ScheduledPlanInstallEvidence, ScheduledTransportControl,
};
use synvelis_player::routing_engine::{
    ObservedBlock, PreparedRouting, RoutingDeps, RoutingEngine, RoutingPrecommitError,
    RoutingPrepare, RoutingRt,
};
use synvelis_player::routing_lower::{LiveInputBinding, SemanticInput};
use synvelis_player::{
    DispatchCycle, DrainPassReport, FastControlOutcome, FastControlWrite, ParamCatalog,
    ParamNoticeDrainReport, PluginReportDrain, ProbeRequestError, ReportDrainReport, SurfaceReport,
    TerminalNonFiniteStats, TickReport, compile_midi_events_for_clip, instrument_node_for_clip,
};
use synvelis_player::{PortId, ProcessorControl};
use synvelis_project::controller::ProjectBaselineIdentity;
use synvelis_project::trace::ProbeObservation;
use synvelis_project::{
    BeatPoint, BuildBudget, BuildMode, ClipId, ControlTrace, MidiCompSelection, MidiControllerLane,
    MidiControllerLanes, ParameterTargetId, ProbeCaptureSegment, ProbeMode, ProbeObservationUpdate,
    ProbePortError, ProbeSubscriptionKey, ProbeTracePort, ProcessorId, Project, ProjectRevision,
    RoutingActivationReceipt, RoutingBuildRequestId, RoutingCompileRequest, RoutingFault,
    RoutingReconcileReport, RoutingSourceMap, RuntimeClockEpochRef, RuntimeInstanceId,
    SemanticProbeBinding, SourceId, TickTimeMapping, TrackId, compile_midi_comp,
};
use synvelis_workspace::EnginePort;

/// Static configuration for a [`SessionRoutingEngine`]. One adapter
/// instance is bound to one media root and one engine geometry; a
/// project switch or geometry change means a new adapter (and a new
/// `RoutingEngine`, so generations never leak across projects).
#[derive(Clone, Debug)]
pub struct SessionEngineConfig {
    /// Root of the verified media blob store (`blob_path` layout).
    pub media_root: PathBuf,
    /// Engine geometry — must match the `RoutingEngine`'s
    /// `EngineConfig` and the `PrefetchConfig` channel/rate layout.
    pub engine: EngineConfig,
    /// Prefetch tuning for every prepared playback.
    pub prefetch: PrefetchConfig,
    /// Compile resource ceiling carried on every request.
    pub budget: BuildBudget,
    /// Build mode stamped on every request.
    pub mode: BuildMode,
    /// Runtime instance this engine serves — requests under any other
    /// instance are rejected by the engine.
    pub runtime_instance: RuntimeInstanceId,
    /// Device clock epoch this engine serves.
    pub device_clock_epoch: RuntimeClockEpochRef,
    /// Engine geometry generation reported in the build key.
    /// Bump (via a new adapter) whenever geometry changes.
    pub engine_config_generation: u64,
}

/// Adapter-side preparation failure — the engine was *not* called,
/// so its receipt/live plan are untouched (last-good preserved).
/// Engine-level faults are reported through the engine's own
/// [`RoutingActivationReceipt`], not here.
#[derive(Clone, Debug)]
pub enum SessionEngineError {
    /// A playback's source could not be resolved into a
    /// [`PreparedClip`] after playback planning succeeded (e.g. the
    /// verified blob vanished between probe and prepare).
    ClipResolve {
        /// The playback's source.
        source_id: SourceId,
        /// The resolver's typed failure, rendered.
        error: String,
    },
}

impl std::fmt::Display for SessionEngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ClipResolve { source_id, error } => {
                write!(f, "clip source {source_id} failed to resolve: {error}")
            }
        }
    }
}

impl std::error::Error for SessionEngineError {}

/// Last non-RT frozen-source preparation outcome, distinct from graph
/// activation. In particular verified bytes do not certify publication.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrozenReadiness {
    /// Exact immutable bytes verified; absent originals are separately listed.
    Verified(FrozenPlaybackEvidence),
    /// The requested frozen source was not verified for playback.
    Unavailable {
        /// Derived source named by the project.
        source_id: SourceId,
        /// Rendered typed preparation error.
        error: String,
    },
}

/// The manual engine's frame cursor is independent of each attachment's
/// node-local process windows, which restart at zero on activation.
#[derive(Clone, Copy)]
pub(crate) struct StoppedPresetOwner {
    pub endpoint: PluginStateEndpoint,
    pub cursor: u64,
}

/// Failure of the finite preset publication lane. The old
/// engine and Project remain live for every returned rejection.
#[derive(Debug)]
pub(crate) enum PresetPublicationError {
    Boundary(&'static str),
    Clip(SessionEngineError),
    Routing(RoutingPrecommitError<synvelis_project::Error>),
    /// The candidate was rejected, but the old authority could not be
    /// revalidated. Keep the original rejection and fail closed.
    PriorAuthorityUnverified {
        cause: Box<Self>,
    },
}

impl std::fmt::Display for PresetPublicationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Boundary(reason) => write!(f, "preset publication boundary: {reason}"),
            Self::Clip(error) => std::fmt::Display::fmt(error, f),
            Self::Routing(error) => std::fmt::Display::fmt(error, f),
            Self::PriorAuthorityUnverified { cause } => {
                write!(
                    f,
                    "prior preset authority could not be revalidated: {cause}"
                )
            }
        }
    }
}

impl std::error::Error for PresetPublicationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::PriorAuthorityUnverified { cause } => Some(cause.as_ref()),
            _ => None,
        }
    }
}

/// TIM-02 clip→node delivery outcome (synvelis#623) — the honest
/// record of where one compiled clip's events landed on the
/// attached control surface.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum MidiClipDelivery {
    /// The clip never compiled — `error` carries the reason;
    /// nothing was deliverable.
    NotCompiled,
    /// No instrument node resolved: missing lane/strip/chain link
    /// or an empty processor chain under the chain-head instrument
    /// convention (`instrument_node_for_clip`).
    Unresolved,
    /// Installed as the resolved node's staged clip content —
    /// merged into every plan the node mints.
    Staged(ProcessorId),
    /// Resolution succeeded but staging refused — the rendered
    /// [`synvelis_player::MidiStageError`] (no vended control node,
    /// stale surface, boundary refusal) or the absence of an
    /// attached control surface.
    Failed {
        /// The resolved delivery target.
        processor: ProcessorId,
        /// The rendered refusal.
        error: String,
    },
}

/// TIM-02 clip→MIDI compile evidence (synvelis#126) — one entry per
/// MIDI clip the plan pass resolved, recording whether the comp
/// oracle (`compile_midi_comp`) and the wire compiler
/// (`compile_midi_events_for_clip`) accepted it, plus the instrument-node
/// delivery outcome the routing seam reported (synvelis#623).
#[derive(Clone, Debug)]
pub struct MidiClipEvidence {
    /// The clip the region was lowered from.
    pub clip_id: ClipId,
    /// The MIDI source the clip reads.
    pub source_id: SourceId,
    /// Engine-frame `(frame, MidiEvent)` pairs when the clip
    /// compiled; empty when `error` is `Some`.
    pub events: Vec<(i64, MidiEvent)>,
    /// Rendered typed rejection from the comp oracle or the wire
    /// compiler — `None` on success.
    pub error: Option<String>,
    /// Where the compiled events landed — [`MidiClipDelivery`].
    pub delivery: MidiClipDelivery,
}

pub use crate::smpte_delivery::{SmpteClipDelivery, SmpteClipEvidence, SmpteUnsupported};

/// One transport intent the app-owned application seam converts and
/// stages. Beat-domain positions are converted inside
/// [`SessionRoutingEngine::control_apply_transport`] through the
/// project's tempo map and the attached surface's verified frame base;
/// callers never pre-convert them.
#[derive(Copy, Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TransportApplicationCommand {
    /// Start or resume transport at the current position.
    Play,
    /// Pause transport at the current position.
    Pause,
    /// Stop transport.
    Stop,
    /// Seek to a beat-domain project position.
    Seek(BeatPoint),
    /// Install the half-open beat-domain loop range `[start, end)`.
    SetLoop {
        /// Loop start in project beats.
        start: BeatPoint,
        /// Loop end in project beats.
        end: BeatPoint,
    },
    /// Clear the active loop range.
    ClearLoop,
}

/// Which beat input one conversion evidence record describes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransportConversionRole {
    /// [`TransportApplicationCommand::Seek`] position.
    Seek,
    /// Loop range start.
    LoopStart,
    /// Loop range end.
    LoopEnd,
    /// Automation evaluation instant.
    Automation,
}

/// Exact evidence for one beat→media conversion performed by the
/// transport application seam. `media` is expressed in the attached
/// control surface's verified frame base.
#[derive(Copy, Clone, Debug)]
pub struct TransportConversionEvidence {
    /// What the converted position feeds.
    pub role: TransportConversionRole,
    /// Canonical beat-domain input.
    pub beat: BeatPoint,
    /// Media-frame result under the project's tempo map.
    pub media: MediaTime,
}

/// The public window-relative apply coordinate for scheduled transport
/// commands. The half-open upcoming window is `[0, window_frames)`;
/// absolute engine frames and clock epochs remain evidence outputs,
/// never reusable caller inputs.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowSchedule {
    /// Offset in frames from the next observed window head.
    pub offset_frames: u32,
}

impl WindowSchedule {
    /// Constructs a window-relative schedule coordinate.
    #[must_use]
    pub const fn new(offset_frames: u32) -> Self {
        Self { offset_frames }
    }
}

/// The canonical window-head coordinate. Existing
/// [`SessionRoutingEngine::control_apply_transport`] remains the legacy
/// head-only path rather than becoming a wrapper in this slice.
pub const WINDOW_HEAD: WindowSchedule = WindowSchedule::new(0);

/// One transport command plus its window-relative apply coordinate.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScheduledTransportApplicationCommand {
    /// Beat-domain public transport intent.
    pub command: TransportApplicationCommand,
    /// Apply coordinate relative to the next observed window head.
    pub schedule: WindowSchedule,
}

/// Future automation evaluation input reserved by the TIM-03 design.
/// S1 recognizes but rejects it explicitly; it is never silently ignored.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScheduledAutomationApplication {
    /// Beat-domain evaluation instant.
    pub position: BeatPoint,
    /// Apply coordinate relative to the next observed window head.
    pub schedule: WindowSchedule,
}

/// One scheduled application item in semantic caller batch order.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ScheduledTransportApplicationItem {
    /// Transport command.
    Transport(ScheduledTransportApplicationCommand),
    /// Automation evaluation and parameter-plan install.
    Automation(ScheduledAutomationApplication),
    /// Musical-source refresh install.
    MusicalPlanInstall(WindowSchedule),
    /// Replacement plan install carrying the currently staged clip MIDI.
    MidiPlanInstall(WindowSchedule),
}

/// Scheduled transport application request. `items` is the canonical
/// caller-ordered form; the separate legacy fields remain as the S1
/// compatibility form and must not be combined with `items`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScheduledTransportApplicationRequest {
    /// Commands and plan installs in semantic caller batch order.
    pub items: Vec<ScheduledTransportApplicationItem>,
    /// Commands in semantic caller batch order.
    pub commands: Vec<ScheduledTransportApplicationCommand>,
    /// Future scheduled automation evaluation input.
    pub automation: Option<ScheduledAutomationApplication>,
    /// Future window-relative musical-plan install coordinate.
    pub musical_plan_install: Option<WindowSchedule>,
    /// Window-relative install coordinate for a replacement plan carrying
    /// the currently staged clip MIDI.
    pub midi_plan_install: Option<WindowSchedule>,
}

/// Which optional scheduled request field is not implemented by the
/// active scheduled-control slice. S2 implements automation, musical
/// plan install, and MIDI plan install; this enum remains so future
/// genuinely out-of-scope fields fail closed rather than being ignored.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ScheduledUnsupportedField {
    /// Scheduled automation evaluation.
    Automation,
    /// Scheduled musical plan install.
    MusicalPlanInstall,
}

/// Correlation-bearing staging evidence for one scheduled command.
/// This is enqueue/staging evidence, not proof of application; terminal
/// upstream receipts or typed rejections decide the outcome.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScheduledCommandEvidence {
    /// Public window-relative coordinate supplied by the caller.
    pub schedule: WindowSchedule,
    /// Absolute epoch-scoped frame materialized by the control surface.
    /// It is diagnostic evidence and must not be fed back as input.
    pub absolute_apply: EngineFrame,
    /// Converted transport command staged upstream.
    pub command: TransportCommand,
    /// Consumer-minted non-zero correlation token echoed by upstream.
    pub correlation: ScheduleCorrelationToken,
}

/// Typed evidence from one commands-only scheduled transport call.
#[derive(Clone, Debug)]
pub struct ScheduledTransportApplicationReport {
    /// Processor whose boundary session accepted the atomic group.
    pub processor: ProcessorId,
    /// Control-surface routing generation.
    pub generation: u64,
    /// Predicted node-cursor start of the upcoming window.
    pub call_start: EngineFrame,
    /// Upcoming window length in frames.
    pub window_frames: u32,
    /// Verified attach-time frame base used for every conversion.
    pub frame_base: TimeBase,
    /// Tempo-map snapshot revision used for conversion.
    pub tempo_revision: u64,
    /// Unique beat→media conversions performed by this call.
    pub conversions: Vec<TransportConversionEvidence>,
    /// Loop-wrap points derived for this exact window before staging.
    pub loop_wraps: Vec<BoundaryPoint>,
    /// Atomic staged command evidence in caller batch order.
    pub commands: Vec<ScheduledCommandEvidence>,
    /// Atomic staged plan-install evidence in caller batch order.
    pub installs: Vec<ScheduledPlanInstallEvidence>,
    /// The boundary oracle plan that authorized staging.
    pub plan: ProcessBoundaryPlan,
}

/// Typed evidence from one transport application call.
#[derive(Clone, Debug)]
pub struct TransportApplicationReport {
    /// Processor whose boundary session accepted the window.
    pub processor: ProcessorId,
    /// Control-surface routing generation.
    pub generation: u64,
    /// Node-cursor frame the upcoming window starts at.
    pub call_start: EngineFrame,
    /// Upcoming window length in frames.
    pub window_frames: u32,
    /// Verified attach-time frame base used for every conversion.
    pub frame_base: TimeBase,
    /// Tempo-map snapshot revision used for conversion.
    pub tempo_revision: u64,
    /// Unique beat→media conversions performed by this call.
    pub conversions: Vec<TransportConversionEvidence>,
    /// Loop-wrap points derived for this exact window before staging.
    pub loop_wraps: Vec<BoundaryPoint>,
    /// Converted transport commands in staged order; all dues are `0`.
    pub commands: Vec<TransportCommand>,
    /// The boundary oracle plan that authorized staging.
    pub plan: ProcessBoundaryPlan,
    /// Automation tick evidence when an automation instant was requested.
    pub automation: Option<TickReport>,
}

/// Why transport application refused before or during staging.
#[derive(Debug)]
#[non_exhaustive]
pub enum TransportApplicationError {
    /// No control surface is attached.
    NoControlSurface,
    /// The attached surface has no verified frame base.
    NoFrameBase,
    /// No successfully processed block has established the node-cursor
    /// window series yet.
    NoObservedWindow,
    /// The project's persisted tempo map failed to compile.
    TempoMap(String),
    /// A beat position could not be represented in the verified frame base.
    PositionUnrepresentable {
        /// What the position feeds.
        role: TransportConversionRole,
        /// Canonical beat-domain input.
        beat: BeatPoint,
    },
    /// A loop end was not after its start in the converted media domain.
    InvalidLoopRange {
        /// Converted loop start in frame ticks.
        start: i64,
        /// Converted loop end in frame ticks.
        end: i64,
    },
    /// The scheduled request contained no commands or installs.
    EmptyBatch,
    /// Canonical caller-ordered `items` were combined with legacy
    /// compatibility fields, so no single semantic order exists.
    ConflictingScheduledFields,
    /// A request field outside the S1 commands-only implementation was
    /// present. It is rejected explicitly rather than silently ignored.
    UnsupportedScheduledField {
        /// The unimplemented field.
        field: ScheduledUnsupportedField,
    },
    /// A window-relative apply offset lies outside the half-open
    /// window; the seam rejects rather than clamping it.
    ScheduleOutOfWindow {
        /// Zero-based command index in caller order.
        item: usize,
        /// Requested offset.
        offset_frames: u32,
        /// Upcoming window length.
        window_frames: u32,
    },
    /// Restart-aware clock/window evidence required for absolute-frame
    /// materialization was unavailable.
    ScheduleWindowUnavailable,
    /// Loop-wrap derivation was refused before staging.
    LoopWraps(BoundaryStageError),
    /// Boundary-oracle staging was refused.
    Boundary(BoundaryStageError),
}

impl std::fmt::Display for TransportApplicationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoControlSurface => write!(f, "no control surface attached"),
            Self::NoFrameBase => write!(f, "control surface has no verified frame base"),
            Self::NoObservedWindow => write!(f, "no observed node-cursor window yet"),
            Self::TempoMap(error) => write!(f, "tempo map compile failed: {error}"),
            Self::PositionUnrepresentable { role, beat } => {
                write!(
                    f,
                    "{role:?} beat {beat} is not representable in the frame base"
                )
            }
            Self::InvalidLoopRange { start, end } => {
                write!(f, "loop end {end} is not after start {start}")
            }
            Self::EmptyBatch => write!(f, "scheduled transport batch is empty"),
            Self::ConflictingScheduledFields => write!(
                f,
                "scheduled items cannot be combined with legacy request fields"
            ),
            Self::UnsupportedScheduledField { field } => {
                write!(
                    f,
                    "scheduled transport field {field:?} is not implemented by this control slice"
                )
            }
            Self::ScheduleOutOfWindow {
                item,
                offset_frames,
                window_frames,
            } => write!(
                f,
                "scheduled command {item} offset {offset_frames} is outside window of {window_frames} frames"
            ),
            Self::ScheduleWindowUnavailable => {
                write!(f, "restart-aware scheduled window evidence unavailable")
            }
            Self::LoopWraps(error) => write!(f, "loop-wrap derivation refused: {error}"),
            Self::Boundary(error) => write!(f, "boundary staging refused: {error}"),
        }
    }
}

impl std::error::Error for TransportApplicationError {}

struct TransportApplicationConversion {
    commands: Vec<TransportCommand>,
    evidence: Vec<TransportConversionEvidence>,
    automation: Vec<MediaTime>,
}

/// Shared engine state behind the cloneable [`SessionRoutingEngine`]
/// handle.
struct Inner<B> {
    /// The [`ProbeTraceBridge`] owns the [`RoutingEngine`] plus the
    /// node-keyed trace adapters — the probe/trace port the session
    /// layer drains through (SF-04 slice 4). Engine lifecycle calls
    /// go through `bridge.engine()`/`engine_mut()`; probe lifecycle
    /// and drain go through the port impl so session correlation and
    /// drain ownership stay single-sourced.
    bridge: B,
    config: SessionEngineConfig,
    /// Monotonic request id — one per revision notification that
    /// reaches `prepare`.
    next_request_id: u64,
    graph_builds: u64,
    last_built_revision: ProjectRevision,
    /// Baseline/revision whose routing was actually published or proved
    /// equivalent. Failed build notifications never grant preset authority.
    published_baseline: Option<(ProjectBaselineIdentity, ProjectRevision)>,
    /// Canonical formats consulted by the last build, keyed by source.
    source_formats: BTreeMap<SourceId, AudioFormat>,
    /// Generation counter bumped whenever the consulted canonical
    /// format set changes.
    source_format_generation: u64,
    last_prepare_error: Option<SessionEngineError>,
    /// Verification results for the requested revision, not last-good activation.
    frozen_readiness: BTreeMap<TrackId, FrozenReadiness>,
    /// PC-C4-04: the owned control surface for the live published
    /// generation — attach/sync driven inside `rebuild`, tick /
    /// fast-control / observation driven through the `control_*`
    /// accessors. `None` before the first successful publish or after
    /// an attach/sync failure (see `last_control_error`).
    dispatch: Option<RoutingControlDispatch>,
    /// Rendered [`synvelis_player::ControlDispatchError`] from the
    /// most recent attach/sync failure — cleared on the next
    /// successful reconcile.
    last_control_error: Option<String>,
    /// PC-C4-04 catalog vend: the shared cell a
    /// [`synvelis_player::PluginHostProcessors`] accumulates its
    /// connect-time `ParamInfo` evidence into
    /// ([`synvelis_player::PluginHostProcessors::param_catalog_cell`]).
    /// Read live at every control-surface attach/sync so binds always
    /// see the latest vendored catalog. `None` means an honestly empty
    /// catalog — plugin-capable targets fail their binds typed, never
    /// fabricated.
    param_catalog: Option<Rc<RefCell<ParamCatalog>>>,
    /// PC-C4 observe-engine-wiring: merged per-block
    /// [`DispatchCycle`]s the `run` observer produced — one entry per
    /// processed block, drained by
    /// [`SessionRoutingEngine::control_drain_observations`] for the
    /// app's `feed_control_cycle` pass. Buffering (rather than
    /// feeding inside the observer) keeps the engine handle's
    /// `RefCell` borrow scoped to the run and lets the app own the
    /// feed cadence.
    pending_observe_cycles: Vec<DispatchCycle>,
    /// TIM-02: the last build's MIDI-clip compile evidence — the
    /// plan→compile result per MIDI-source clip (delivery unwired).
    midi_evidence: Vec<MidiClipEvidence>,
    smpte_bundle: Option<crate::smpte_delivery::SmpteBundleRead>,
    smpte_evidence: Vec<SmpteClipEvidence>,
    /// Last node-cursor window reported by `run_observed`. Transport
    /// application derives the next physical window from this observed
    /// series; it never substitutes the engine cursor.
    last_observed_window: Option<ObservedBlock>,
    /// Declared live audio inputs for subsequent builds — each lowers
    /// to a processor-less `NodeKind::Source` boundary the callback
    /// side feeds through `RoutingRt::input_writer`. Set through
    /// [`SessionRoutingEngine::set_live_inputs`]; applies to the next
    /// revision rebuild (a changed set defeats `NoRebuild`
    /// equivalence, so the following prepare always rebuilds).
    inputs: Vec<SemanticInput>,
}

impl<B> Inner<B> {
    // Reconciliation and the equivalent-plan shortcut consult the engine's
    // shared preset status. Let dispatch revoke a failed owner first, even
    // when a project edit reaches us before the next UI pump.
    fn refresh_preset_owner(&mut self) {
        if let Some(dispatch) = &mut self.dispatch {
            let _ = dispatch.preset_activation();
        }
    }
}

/// Control-plane operations the session adapter needs from either
/// the legacy unified routing engine bridge or the split control
/// bridge. The trait is visible for the generic session type bound;
/// production callers use the concrete session wrapper methods, never
/// a type-erased engine.
pub trait SessionRoutingBackend {
    /// Only the manual pump owns its driver's clock. A split control
    /// half cannot stop or reposition the callback.
    fn on_transport_stopped(&mut self) {}
    /// Latest activation receipt.
    fn receipt(&self) -> Option<RoutingActivationReceipt>;
    /// Point-in-time RT status snapshot.
    fn rt_status(&self) -> SharedStatusSnapshot;
    /// Latest published source map.
    fn source_map(&self) -> Option<RoutingSourceMap>;
    /// Published device-input boundary port.
    fn device_input(&self) -> Option<PortId>;
    /// Published live-input boundary bindings in declaration order.
    fn input_bindings(&self) -> &[LiveInputBinding];
    /// Drains terminal-output non-finite event records.
    fn drain_non_finite_events(&mut self) -> Vec<NonFiniteBlockReport>;
    /// Reads cumulative terminal-output non-finite counters.
    fn non_finite_stats(&self) -> TerminalNonFiniteStats;
    /// Reads the terminal boundary output-frame cursor.
    fn non_finite_output_frames(&self) -> u64;
    /// Vends one generation-scoped processor control.
    fn take_processor_control(
        &mut self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<ProcessorControl>;
    /// Vends plugin-state endpoints for one generation.
    fn plugin_state_handles(&self, generation: u64) -> Vec<PluginStateEndpoint>;
    /// Declares a probe cursor-series discontinuity.
    ///
    /// # Errors
    /// Returns the probe broker error.
    fn declare_probe_discontinuity(&mut self) -> Result<(), ProbeRequestError>;
    /// Pumps non-RT prefetch producers.
    fn pump_prefetch(&mut self) -> usize;
    /// Polls callback-observed activation evidence.
    fn poll_activation(&mut self) -> Option<RoutingActivationReceipt>;
    /// Drains non-RT retirement collectors.
    fn collect(&mut self) -> usize;
    /// Prepares one compile request.
    ///
    /// # Errors
    /// Returns the routing activation fault.
    fn prepare(
        &mut self,
        request: &RoutingCompileRequest,
        project: &Project,
        revision: ProjectRevision,
        deps: RoutingDeps<'_>,
    ) -> Result<RoutingPrepare, RoutingFault>;
    /// Publishes one prepared routing plan.
    ///
    /// # Errors
    /// Returns the routing activation fault.
    fn publish(
        &mut self,
        prepared: PreparedRouting,
        project: &Project,
        revision: ProjectRevision,
    ) -> Result<RoutingActivationReceipt, RoutingFault>;
    /// Reconciles publication evidence against a project snapshot.
    fn reconcile(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        engine_config_generation: u64,
        source_format_generation: u64,
    ) -> RoutingReconcileReport;
    /// Replaces the processor host used by future builds.
    fn set_processor_host(&mut self, host: Box<dyn ProcessorHost>);
    /// Returns the narrow control-plane adapter used by routing control dispatch.
    fn control_plane(&mut self) -> &mut dyn RoutingControlPlane;
}

impl SessionRoutingBackend for ProbeTraceBridge {
    fn on_transport_stopped(&mut self) {
        self.engine_mut().stop();
    }

    fn receipt(&self) -> Option<RoutingActivationReceipt> {
        self.engine().receipt().cloned()
    }
    fn rt_status(&self) -> SharedStatusSnapshot {
        self.engine().rt_status()
    }
    fn source_map(&self) -> Option<RoutingSourceMap> {
        self.engine().source_map().cloned()
    }
    fn device_input(&self) -> Option<PortId> {
        self.engine().device_input()
    }
    fn input_bindings(&self) -> &[LiveInputBinding] {
        self.engine().input_bindings()
    }
    fn drain_non_finite_events(&mut self) -> Vec<NonFiniteBlockReport> {
        self.engine_mut().drain_non_finite_events()
    }
    fn non_finite_stats(&self) -> TerminalNonFiniteStats {
        self.engine().non_finite_stats()
    }
    fn non_finite_output_frames(&self) -> u64 {
        self.engine().non_finite_output_frames()
    }
    fn take_processor_control(
        &mut self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<ProcessorControl> {
        self.engine_mut()
            .take_processor_control(generation, processor)
    }
    fn plugin_state_handles(&self, generation: u64) -> Vec<PluginStateEndpoint> {
        self.engine().plugin_state_handles(generation)
    }
    fn declare_probe_discontinuity(&mut self) -> Result<(), ProbeRequestError> {
        self.engine_mut().declare_probe_discontinuity()
    }
    fn pump_prefetch(&mut self) -> usize {
        self.engine_mut().pump_prefetch()
    }
    fn poll_activation(&mut self) -> Option<RoutingActivationReceipt> {
        self.engine_mut().poll_activation().cloned()
    }
    fn collect(&mut self) -> usize {
        self.engine_mut().collect()
    }
    fn prepare(
        &mut self,
        request: &RoutingCompileRequest,
        project: &Project,
        revision: ProjectRevision,
        deps: RoutingDeps<'_>,
    ) -> Result<RoutingPrepare, RoutingFault> {
        self.engine_mut().prepare(request, project, revision, deps)
    }
    fn publish(
        &mut self,
        prepared: PreparedRouting,
        project: &Project,
        revision: ProjectRevision,
    ) -> Result<RoutingActivationReceipt, RoutingFault> {
        self.engine_mut().publish(prepared, project, revision)
    }
    fn reconcile(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        engine_config_generation: u64,
        source_format_generation: u64,
    ) -> RoutingReconcileReport {
        self.engine_mut().reconcile(
            project,
            revision,
            engine_config_generation,
            source_format_generation,
        )
    }
    fn set_processor_host(&mut self, host: Box<dyn ProcessorHost>) {
        self.engine_mut().set_processor_host(host);
    }
    fn control_plane(&mut self) -> &mut dyn RoutingControlPlane {
        self.engine_mut()
    }
}

impl SessionRoutingBackend for ProbeTraceControlBridge {
    fn receipt(&self) -> Option<RoutingActivationReceipt> {
        self.control().receipt().cloned()
    }
    fn rt_status(&self) -> SharedStatusSnapshot {
        self.control().rt_status()
    }
    fn source_map(&self) -> Option<RoutingSourceMap> {
        self.control().source_map().cloned()
    }
    fn device_input(&self) -> Option<PortId> {
        self.control().device_input()
    }
    fn input_bindings(&self) -> &[LiveInputBinding] {
        self.control().input_bindings()
    }
    fn drain_non_finite_events(&mut self) -> Vec<NonFiniteBlockReport> {
        self.control_mut().drain_non_finite_events()
    }
    fn non_finite_stats(&self) -> TerminalNonFiniteStats {
        self.control().non_finite_stats()
    }
    fn non_finite_output_frames(&self) -> u64 {
        self.control().non_finite_output_frames()
    }
    fn take_processor_control(
        &mut self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<ProcessorControl> {
        self.control_mut()
            .take_processor_control(generation, processor)
    }
    fn plugin_state_handles(&self, generation: u64) -> Vec<PluginStateEndpoint> {
        self.control().plugin_state_handles(generation)
    }
    fn declare_probe_discontinuity(&mut self) -> Result<(), ProbeRequestError> {
        self.control_mut().declare_probe_discontinuity()
    }
    fn pump_prefetch(&mut self) -> usize {
        self.control_mut().pump_prefetch()
    }
    fn poll_activation(&mut self) -> Option<RoutingActivationReceipt> {
        self.control_mut().poll_activation().cloned()
    }
    fn collect(&mut self) -> usize {
        self.control_mut().collect()
    }
    fn prepare(
        &mut self,
        request: &RoutingCompileRequest,
        project: &Project,
        revision: ProjectRevision,
        deps: RoutingDeps<'_>,
    ) -> Result<RoutingPrepare, RoutingFault> {
        self.control_mut().prepare(request, project, revision, deps)
    }
    fn publish(
        &mut self,
        prepared: PreparedRouting,
        project: &Project,
        revision: ProjectRevision,
    ) -> Result<RoutingActivationReceipt, RoutingFault> {
        self.control_mut().publish(prepared, project, revision)
    }
    fn reconcile(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        engine_config_generation: u64,
        source_format_generation: u64,
    ) -> RoutingReconcileReport {
        self.control_mut().reconcile(
            project,
            revision,
            engine_config_generation,
            source_format_generation,
        )
    }
    fn set_processor_host(&mut self, host: Box<dyn ProcessorHost>) {
        self.control_mut().set_processor_host(host);
    }
    fn control_plane(&mut self) -> &mut dyn RoutingControlPlane {
        self.control_mut()
    }
}

fn new_inner<B>(bridge: B, config: SessionEngineConfig) -> Inner<B> {
    Inner {
        bridge,
        config,
        next_request_id: 1,
        graph_builds: 0,
        last_built_revision: ProjectRevision::default(),
        published_baseline: None,
        source_formats: BTreeMap::new(),
        source_format_generation: 0,
        last_prepare_error: None,
        frozen_readiness: BTreeMap::new(),
        dispatch: None,
        last_control_error: None,
        param_catalog: None,
        pending_observe_cycles: Vec::new(),
        midi_evidence: Vec::new(),
        smpte_bundle: None,
        smpte_evidence: Vec::new(),
        last_observed_window: None,
        inputs: Vec::new(),
    }
}

/// Composite probe/trace port over the two disjoint owners inside
/// [`Inner`]: the bridge owns probe lifecycle/drain evidence, while the
/// control surface owns the `DispatchTraceAdapter`s that can honestly
/// record target traces. This split is the composition-root integration
/// point — no adapter ownership is duplicated and no probe observation
/// is recorded through a second parameter path.
struct SessionProbeTracePort<'a> {
    bridge: &'a mut dyn ProbeTracePort,
    dispatch: Option<&'a mut RoutingControlDispatch>,
}

impl ProbeTracePort for SessionProbeTracePort<'_> {
    fn probe_request(
        &mut self,
        project: &Project,
        key: ProbeSubscriptionKey,
        mode: ProbeMode,
    ) -> Result<(), ProbePortError> {
        self.bridge.probe_request(project, key, mode)
    }

    fn probe_set_mode(
        &mut self,
        key: ProbeSubscriptionKey,
        mode: ProbeMode,
    ) -> Result<(), ProbePortError> {
        self.bridge.probe_set_mode(key, mode)
    }

    fn probe_capture(
        &mut self,
        key: ProbeSubscriptionKey,
        max_frames: u64,
    ) -> Result<(), ProbePortError> {
        self.bridge.probe_capture(key, max_frames)
    }

    fn probe_stop_capture(&mut self, key: ProbeSubscriptionKey) -> Result<(), ProbePortError> {
        self.bridge.probe_stop_capture(key)
    }

    fn probe_remove(&mut self, key: ProbeSubscriptionKey) -> Result<(), ProbePortError> {
        self.bridge.probe_remove(key)
    }

    fn probe_drain(&mut self) -> Vec<ProbeObservationUpdate> {
        self.bridge.probe_drain()
    }

    fn probe_bindings(&self) -> &BTreeMap<ProbeSubscriptionKey, SemanticProbeBinding> {
        self.bridge.probe_bindings()
    }

    fn probe_segments(&self) -> &[ProbeCaptureSegment] {
        self.bridge.probe_segments()
    }

    fn record_probe(&mut self, target: ParameterTargetId, observation: ProbeObservation) -> bool {
        let Some(dispatch) = self.dispatch.as_deref_mut() else {
            return false;
        };
        dispatch.record_probe(target, observation)
    }

    fn trace(&self, target: ParameterTargetId) -> Option<&ControlTrace> {
        self.dispatch.as_deref()?.trace(target)
    }

    fn traces(&self) -> Vec<(ParameterTargetId, ControlTrace)> {
        self.dispatch
            .as_deref()
            .map_or_else(Vec::new, synvelis_player::RoutingControlDispatch::traces)
    }
}

/// The session-facing routing engine: an [`EnginePort`] that drives a
/// [`RoutingEngine`] through the `ProcessorHost` boundary on every
/// committed project revision. Clone the handle freely — all clones
/// share one engine.
pub struct SessionRoutingEngine<B = ProbeTraceBridge> {
    inner: Rc<RefCell<Inner<B>>>,
}

impl<B> Clone for SessionRoutingEngine<B> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

/// Non-RT session routing control half after the RT ownership split.
///
/// This is the same session control surface as the legacy engine —
/// revision notification, compile/publish/prefetch/reconcile,
/// activation evidence, probe lifecycle and control-surface ownership —
/// but it has no caller-driven `run` method and owns no RT runtime.
pub type SessionRoutingControl = SessionRoutingEngine<ProbeTraceControlBridge>;

/// Callback-owned session RT half.
///
/// The only owned state is the S1 [`RoutingRt`]. Project, session,
/// merge/journal state, mutexes and blocking I/O are intentionally not
/// representable here. Move this value to the single audio callback
/// thread or owner that pumps it.
pub struct SessionRoutingCallback {
    rt: RoutingRt,
}

impl SessionRoutingCallback {
    /// Processes one callback block through the owned RT half.
    ///
    /// # Errors
    /// [`ProcessError`] from the runtime.
    pub fn process(&mut self, frames: usize) -> Result<(), ProcessError> {
        self.rt.process(frames)
    }

    /// Mutable access to the narrowly scoped S1 RT half for boundary
    /// input/output wiring. This exposes no control-plane or project
    /// ownership — only the upstream `input_writer`/`process`/
    /// `output_reader` surface is reachable through it.
    pub fn rt(&mut self) -> &mut RoutingRt {
        &mut self.rt
    }
}

/// The two ownership halves returned by the split session adapter.
pub struct SessionRoutingSplit {
    /// Non-RT control owner. Cloning this handle shares the same
    /// control state with the attached session, as with the legacy
    /// adapter.
    pub control: SessionRoutingControl,
    /// Single-owner callback pump. Move it to the callback thread;
    /// do not clone or share it across threads.
    pub callback: SessionRoutingCallback,
}

fn note_preset_publication<B: SessionRoutingBackend>(
    inner: &mut Inner<B>,
    candidate: &Project,
    next_revision: ProjectRevision,
    owner: &ProjectBaselineIdentity,
) {
    // The generation-scoped controls were installed with publication.
    inner.graph_builds += 1;
    inner.last_built_revision = next_revision;
    inner.published_baseline = Some((owner.clone(), next_revision));
    inner.last_prepare_error = None;
    inner.midi_evidence = compile_midi_clip_evidence(candidate, &inner.config.engine);
    inner.smpte_evidence = crate::smpte_delivery::not_reconciled(candidate);
    inner.pending_observe_cycles.clear();
    inner.last_observed_window = None;
    stage_midi_delivery(inner, candidate, Some(owner));
}

// Resolve media once against the active format pins. Both preparation
// paths lower with exactly those formats and independent clip producers.
fn preset_inputs<B>(
    inner: &mut Inner<B>,
    candidate: &Project,
    next_revision: ProjectRevision,
) -> Result<(RoutingCompileRequest, Vec<PreparedClip>), PresetPublicationError> {
    let cache: RefCell<BTreeMap<SourceId, Option<AudioFormat>>> = RefCell::new(BTreeMap::new());
    let media_root = inner.config.media_root.clone();
    let canonical_of = |source_id: SourceId| -> Option<AudioFormat> {
        let mut cache = cache.borrow_mut();
        *cache
            .entry(source_id)
            .or_insert_with(|| resolver::canonical_format(candidate, source_id, &media_root).ok())
    };
    let canonical_of: &dyn Fn(SourceId) -> Option<AudioFormat> = &canonical_of;
    let (plans, skipped) = plan_playbacks(candidate, canonical_of, &inner.config.engine);
    // The split owner retains the running consumers. Every clip must
    // resolve directly so the Player can match each source and window.
    if !skipped.is_empty()
        || plans.len() != candidate.clips.len()
        || plans.iter().any(|plan| {
            !matches!(&plan.content, NodeContent::Clip(_))
                || plan.loop_window.is_some()
                || plan.fade.is_some()
        })
    {
        return Err(PresetPublicationError::Boundary(
            "every preset playback must be a directly playable non-looping audio clip",
        ));
    }
    let consulted: BTreeMap<SourceId, AudioFormat> = cache
        .borrow()
        .iter()
        .filter_map(|(source_id, format)| format.map(|format| (*source_id, format)))
        .collect();
    if consulted != inner.source_formats {
        return Err(PresetPublicationError::Boundary(
            "source format pin changed",
        ));
    }
    let clips = plans
        .iter()
        .map(|plan| {
            resolver::prepare(
                candidate,
                plan.source_id,
                &media_root,
                &inner.config.prefetch,
            )
            .map_err(|error| {
                PresetPublicationError::Clip(SessionEngineError::ClipResolve {
                    source_id: plan.source_id,
                    error: error.to_string(),
                })
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let request = RoutingCompileRequest {
        request_id: RoutingBuildRequestId(inner.next_request_id),
        expected_project_revision: next_revision,
        mode: inner.config.mode,
        resource_budget: inner.config.budget,
        runtime_instance: inner.config.runtime_instance,
        device_clock_epoch: inner.config.device_clock_epoch,
    };
    inner.next_request_id =
        inner
            .next_request_id
            .checked_add(1)
            .ok_or(PresetPublicationError::Boundary(
                "routing request identity exhausted",
            ))?;
    Ok((request, clips))
}

impl SessionRoutingEngine<ProbeTraceControlBridge> {
    #[cfg(test)]
    pub(crate) fn preset_serviced_frames(&self) -> std::sync::Arc<std::sync::atomic::AtomicU64> {
        self.inner
            .borrow()
            .bridge
            .control()
            .preset_serviced_frames_for_test()
    }

    pub(crate) fn check_split_preset_graph(
        &self,
        controller: &synvelis_project::ProjectController,
        generation: u64,
        previous: PluginStateEndpoint,
        candidate: &Project,
        host: &Rc<RefCell<ruviform_plugin_host::PluginHost>>,
    ) -> Result<u64, PresetPublicationError> {
        self.with_split_preset(
            controller.live(),
            controller.live_revision(),
            &controller.baseline_identity(),
            generation,
            previous,
            candidate,
            |control, dispatch, request, deps| {
                control
                    .check_split_preset(dispatch, request, candidate, deps, previous, host)
                    .map_err(RoutingPrecommitError::Routing)
            },
        )
    }

    pub(crate) fn publish_split_preset(
        &self,
        session: &mut synvelis_workspace::ProjectSession,
        generation: u64,
        previous: PluginStateEndpoint,
        candidate: &Project,
        host: &Rc<RefCell<ruviform_plugin_host::PluginHost>>,
        commit: impl FnOnce(
            &mut synvelis_workspace::ProjectSession,
        ) -> Result<(), synvelis_project::Error>,
    ) -> Result<RoutingActivationReceipt, PresetPublicationError> {
        let owner = session.controller().baseline_identity();
        let receipt = self.with_split_preset(
            &session.project().clone(),
            session.revision(),
            &owner,
            generation,
            previous,
            candidate,
            |control, dispatch, request, deps| {
                control.publish_split_preset(
                    dispatch,
                    request,
                    candidate,
                    deps,
                    previous,
                    host,
                    || commit(session),
                )
            },
        )?;
        note_preset_publication(
            &mut self.inner.borrow_mut(),
            candidate,
            session.revision(),
            &owner,
        );
        Ok(receipt)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The side-effect-free check and publication use identical pins"
    )]
    fn with_split_preset<T>(
        &self,
        current: &Project,
        revision: ProjectRevision,
        owner: &ProjectBaselineIdentity,
        generation: u64,
        previous: PluginStateEndpoint,
        candidate: &Project,
        operation: impl FnOnce(
            &mut synvelis_player::routing_engine::RoutingControl,
            &mut RoutingControlDispatch,
            &RoutingCompileRequest,
            RoutingDeps<'_>,
        ) -> Result<T, RoutingPrecommitError<synvelis_project::Error>>,
    ) -> Result<T, PresetPublicationError> {
        let next = ProjectRevision(revision.0.checked_add(1).ok_or(
            PresetPublicationError::Boundary("preset revision exhausted"),
        )?);
        validate_preset_project_pair(current, revision, previous.processor, candidate, next)?;
        let mut inner = self.inner.borrow_mut();
        let inner = &mut *inner;
        if inner.last_control_error.is_some()
            || inner.last_prepare_error.is_some()
            || !inner.inputs.is_empty()
            || !inner
                .published_baseline
                .as_ref()
                .is_some_and(|(baseline, accepted)| baseline == owner && *accepted == revision)
            || !inner.bridge.source_map().is_some_and(|map| {
                map.generation == generation
                    && map.project_id == current.project_id
                    && map.project_revision == revision
                    && map.build_key.routing_fingerprint
                        == synvelis_project::routing_fingerprint(current)
                    && map.build_key.source_format_generation == inner.source_format_generation
                    && map.build_key.engine_config_generation
                        == inner.config.engine_config_generation
            })
        {
            return Err(PresetPublicationError::Boundary(
                "split preset graph changed",
            ));
        }
        let (request, clips) = preset_inputs(inner, candidate, next)?;
        let dispatch = inner
            .dispatch
            .as_mut()
            .ok_or(PresetPublicationError::Boundary(
                "no split preset control surface",
            ))?;
        let deps = RoutingDeps {
            canonical_of: &|id| inner.source_formats.get(&id).copied(),
            clips,
            inputs: Vec::new(),
            engine_config_generation: inner.config.engine_config_generation,
            source_format_generation: inner.source_format_generation,
        };
        let catalog_before = inner
            .param_catalog
            .as_ref()
            .map(|cell| (Rc::clone(cell), cell.borrow().clone()));
        let result = operation(inner.bridge.control_mut(), dispatch, &request, deps);
        if let Some((cell, prior)) = catalog_before {
            *cell.borrow_mut() = prior;
        }
        result.map_err(PresetPublicationError::Routing)
    }

    pub(crate) fn controller_device_clock(
        &self,
    ) -> Option<synvelis_player::routing_engine::DeviceReservationClock> {
        self.inner
            .borrow()
            .bridge
            .control()
            .device_reservation_clock()
    }

    // Only a successful publication for this loaded session may supply
    // controller timing. Last-good audio can outlive a failed rebuild.
    fn controller_publication(
        &self,
        owner: &ProjectBaselineIdentity,
        revision: ProjectRevision,
    ) -> Option<std::cell::Ref<'_, Inner<ProbeTraceControlBridge>>> {
        let inner = self.inner.borrow();
        let (published, built) = inner.published_baseline.as_ref()?;
        if published != owner || *built != revision || inner.last_prepare_error.is_some() {
            return None;
        }
        Some(inner)
    }

    pub(crate) fn controller_reservation_frames(
        &self,
        clock: &crate::controller_input::ControllerClockWitness,
        revision: ProjectRevision,
        generation: u64,
    ) -> Option<u32> {
        self.controller_publication(&clock.baseline, revision)?
            .bridge
            .control()
            .device_reservation_frames(generation, clock.now)
    }

    pub(crate) fn controller_callback(
        &self,
        owner: &ProjectBaselineIdentity,
        revision: ProjectRevision,
    ) -> Option<synvelis_player::routing_engine::ObservedCallback> {
        let inner = self.controller_publication(owner, revision)?;
        let observed = inner.bridge.control().observed_input_callback()?;
        (observed.key.project_revision == revision).then_some(observed)
    }

    pub(crate) fn controller_block_frames(&self) -> usize {
        self.inner.borrow().config.engine.block_frames
    }

    /// Called only by the single-process handoff after verifying the RT
    /// cursor. The legacy run loop owns its own observation cadence.
    pub(crate) fn observe_controller_block(
        &self,
        callback: &synvelis_player::routing_engine::ObservedCallback,
    ) {
        let mut inner = self.inner.borrow_mut();
        inner.last_observed_window = Some(callback.block);
        if let Some(cycles) = inner
            .dispatch
            .as_mut()
            .and_then(|dispatch| dispatch.observe_controller_block(callback))
        {
            inner
                .pending_observe_cycles
                .push(merge_observed_cycles(cycles));
        }
    }

    /// Creates a split session routing adapter. Construction first
    /// builds the same probe/trace bridge as the legacy adapter, then
    /// consumes it through the S1 ownership split so adapters, routes
    /// and coverage evidence remain on the control half unchanged.
    #[must_use]
    pub fn new_split(config: SessionEngineConfig) -> SessionRoutingSplit {
        let engine = RoutingEngine::new(
            config.engine,
            config.runtime_instance,
            config.device_clock_epoch,
        );
        let bridge = ProbeTraceBridge::new(engine, BTreeMap::new());
        let (control_bridge, rt) = bridge.split_rt_ownership();
        let control = Self {
            inner: Rc::new(RefCell::new(new_inner(control_bridge, config))),
        };
        SessionRoutingSplit {
            control,
            callback: SessionRoutingCallback { rt },
        }
    }
}

impl SessionRoutingEngine<ProbeTraceBridge> {
    pub(crate) fn controller_device_clock(
        &self,
    ) -> Option<synvelis_player::routing_engine::DeviceReservationClock> {
        self.inner
            .borrow()
            .bridge
            .engine()
            .device_reservation_clock()
    }

    /// Creates an engine bound to `config`'s media root, geometry,
    /// instance and epoch. The processor host defaults to
    /// `StaticProcessorHost`; swap it with
    /// [`SessionRoutingEngine::set_processor_host`] before the first
    /// build that needs real plugins.
    #[must_use]
    pub fn new(config: SessionEngineConfig) -> Self {
        let engine = RoutingEngine::new(
            config.engine,
            config.runtime_instance,
            config.device_clock_epoch,
        );
        Self {
            inner: Rc::new(RefCell::new(Inner {
                bridge: ProbeTraceBridge::new(engine, BTreeMap::new()),
                config,
                next_request_id: 1,
                graph_builds: 0,
                last_built_revision: ProjectRevision::default(),
                published_baseline: None,
                source_formats: BTreeMap::new(),
                source_format_generation: 0,
                last_prepare_error: None,
                frozen_readiness: BTreeMap::new(),
                dispatch: None,
                last_control_error: None,
                param_catalog: None,
                pending_observe_cycles: Vec::new(),
                midi_evidence: Vec::new(),
                smpte_bundle: None,
                smpte_evidence: Vec::new(),
                last_observed_window: None,
                inputs: Vec::new(),
            })),
        }
    }

    /// File export and non-Processing qualification still require the origin.
    pub(crate) fn stopped_at_origin(&self) -> bool {
        let inner = self.inner.borrow();
        let engine = inner.bridge.engine();
        engine.state() == DriverState::Stopped && engine.cursor() == 0
    }

    // One shared old-generation/Project ownership gate: used before the
    // capture hook and again before the graph transaction.
    fn check_preset_owner_boundary(
        inner: &mut Inner<ProbeTraceBridge>,
        current: &Project,
        revision: ProjectRevision,
        owner: &ProjectBaselineIdentity,
        prior_generation: u64,
        processor: ProcessorId,
    ) -> Result<PluginStateEndpoint, PresetPublicationError> {
        let targeted = RoutingControlDispatch::supports_stopped_targeted_preset(current, processor);
        // Unlike split playback, the single-processor manual path seeks
        // fresh decoders to the stopped cursor. Keep its one-clip limit.
        if !targeted && current.clips.len() > 1 {
            return Err(PresetPublicationError::Boundary(
                "stopped single-processor preset adoption supports at most one clip",
            ));
        }
        if prior_generation == 0
            || inner.bridge.rt_status().active_generation != prior_generation
            || inner.bridge.engine().state() != DriverState::Stopped
            || (targeted && inner.bridge.engine().cursor() != 0)
            || inner.config.mode != BuildMode::Realtime
            || !inner.inputs.is_empty()
            || !inner.bridge.input_bindings().is_empty()
            || !inner
                .published_baseline
                .as_ref()
                .is_some_and(|(baseline, accepted)| baseline == owner && *accepted == revision)
        {
            return Err(PresetPublicationError::Boundary(
                "stopped manual owner, live generation and accepted baseline required",
            ));
        }
        let Some(map) = inner.bridge.source_map() else {
            return Err(PresetPublicationError::Boundary("no published source map"));
        };
        if map.generation != prior_generation
            || map.project_id != current.project_id
            || map.build_key.routing_fingerprint != synvelis_project::routing_fingerprint(current)
        {
            return Err(PresetPublicationError::Boundary(
                "published graph pin changed",
            ));
        }
        if inner.last_control_error.is_some()
            || !inner.dispatch.as_ref().is_some_and(|dispatch| {
                if targeted {
                    dispatch.is_quiescent_for_targeted_preset(prior_generation, processor)
                } else {
                    dispatch.is_quiescent_for_preset(prior_generation, processor)
                }
            })
        {
            return Err(PresetPublicationError::Boundary(
                "target control surface has pending dispatch or transport state",
            ));
        }
        let previous = inner.bridge.plugin_state_handles(prior_generation);
        if previous.len() != if targeted { 2 } else { 1 } {
            return Err(PresetPublicationError::Boundary(
                "exact selected live plugin state endpoints required",
            ));
        }
        let mut endpoints = previous
            .iter()
            .filter(|endpoint| endpoint.processor == processor);
        let Some(endpoint) = endpoints.next() else {
            return Err(PresetPublicationError::Boundary(
                "selected live plugin owner missing",
            ));
        };
        if endpoints.next().is_some() {
            return Err(PresetPublicationError::Boundary(
                "live plugin owner changed",
            ));
        }

        // Reconcile the current committed snapshot before constructing a
        // prospective build. This may record a typed diagnostic, but cannot
        // change the old published graph.
        let report = inner.bridge.engine_mut().reconcile(
            current,
            revision,
            inner.config.engine_config_generation,
            inner.source_format_generation,
        );
        if !report.mismatches.is_empty() {
            return Err(PresetPublicationError::Boundary(
                "current graph no longer reconciles with Project or runtime",
            ));
        }

        Ok(*endpoint)
    }

    /// Before a Processing-state read can be requested, prove the exact
    /// stopped manual owner without modifying the plugin or consuming its
    /// observation reports. The owner must perform the ordinary control
    /// drain first, then compare this independent evidence with the
    /// host-proved capture watermark.
    pub(crate) fn quiescent_preset_capture_evidence(
        &self,
        current: &Project,
        revision: ProjectRevision,
        owner: &ProjectBaselineIdentity,
        prior_generation: u64,
        processor: ProcessorId,
        handle: ruviform_plugin_host::PluginHandle,
    ) -> Result<
        (
            StoppedPresetOwner,
            synvelis_player::routing_control::QuiescentPresetControlEvidence,
        ),
        PresetPublicationError,
    > {
        let targeted = RoutingControlDispatch::supports_stopped_targeted_preset(current, processor);
        if !targeted {
            validate_preset_project_scope(current, processor)?;
        }
        let mut inner = self.inner.borrow_mut();
        let endpoint = Self::check_preset_owner_boundary(
            &mut inner,
            current,
            revision,
            owner,
            prior_generation,
            processor,
        )?;
        if endpoint.handle != handle
            || inner
                .bridge
                .engine()
                .checkpoint_active_publication(
                    prior_generation,
                    RoutingBuildRequestId(inner.next_request_id),
                )
                .is_none()
        {
            return Err(PresetPublicationError::Boundary(
                "capture must belong to the exact prior Active publication",
            ));
        }
        let active = observed_active_generation(&inner.bridge.rt_status());
        let control = inner
            .dispatch
            .as_mut()
            .and_then(|dispatch| {
                if targeted {
                    dispatch.quiescent_targeted_preset_control_evidence(
                        prior_generation,
                        active,
                        processor,
                    )
                } else {
                    dispatch.quiescent_preset_control_evidence(prior_generation, active, processor)
                }
            })
            .ok_or(PresetPublicationError::Boundary(
                "current attach has missing, failed or incomplete process/control observations",
            ))?;
        let cursor = inner.bridge.engine().cursor();
        if cursor != 0 && !control.window_confirmed {
            return Err(PresetPublicationError::Boundary(
                "the stopped transport has an unobserved process window",
            ));
        }
        Ok((StoppedPresetOwner { endpoint, cursor }, control))
    }

    /// Publishes one prepared preset Project image without first committing
    /// the Project or replacing any of the old live graph fields.
    ///
    /// Only the manual, stopped, cursor-pinned lane is supported. The
    /// caller separately proves the workspace transport is stopped, its
    /// captured state and prepared history token are still valid, and that
    /// no out-of-band dispatcher can enqueue work. The callback must commit
    /// through the prepared history path without notifying this engine
    /// recursively. It may fail with its original typed Project error.
    ///
    /// The candidate controls must bind before the Project commit.
    /// Success is Published evidence only. Observe the next block for Active.
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "Keep the owner pins, preparation, reserved precommit, and postcommit side-effect order in one auditable finite transaction"
    )]
    pub(crate) fn publish_prepared_preset(
        &self,
        current: &Project,
        revision: ProjectRevision,
        owner: &ProjectBaselineIdentity,
        prior_generation: u64,
        previous: StoppedPresetOwner,
        candidate: &Project,
        next_revision: ProjectRevision,
        host: &Rc<RefCell<ruviform_plugin_host::PluginHost>>,
        parameters: &ruviform_plugin_core::ParameterSnapshot,
        precommit: impl FnOnce() -> Result<(), synvelis_project::Error>,
    ) -> Result<RoutingActivationReceipt, PresetPublicationError> {
        let processor = previous.endpoint.processor;
        validate_preset_project_pair(current, revision, processor, candidate, next_revision)?;
        let mut inner = self.inner.borrow_mut();
        let inner = &mut *inner;
        let endpoint = Self::check_preset_owner_boundary(
            inner,
            current,
            revision,
            owner,
            prior_generation,
            processor,
        )?;

        if endpoint.handle != previous.endpoint.handle
            || inner.bridge.engine().cursor() != previous.cursor
        {
            return Err(PresetPublicationError::Boundary(
                "captured preset owner changed",
            ));
        }
        let (request, clips) = preset_inputs(inner, candidate, next_revision)?;
        let canonical_of = &|id| inner.source_formats.get(&id).copied();
        let deps = RoutingDeps {
            canonical_of,
            clips,
            inputs: Vec::new(),
            engine_config_generation: inner.config.engine_config_generation,
            source_format_generation: inner.source_format_generation,
        };

        // The shared compatibility catalog is updated by the host during
        // connect. The single non-RT manual owner preserves it on rejection;
        // the real endpoint's authoritative parameter metadata is independently
        // qualified by the pre-start host connect contract.
        let catalog_before = inner
            .param_catalog
            .as_ref()
            .map(|cell| (Rc::clone(cell), cell.borrow().clone()));
        let checkpoint = inner
            .bridge
            .engine()
            .checkpoint_active_publication(prior_generation, request.request_id)
            .ok_or(PresetPublicationError::Boundary(
                "prior graph did not have a verified active publication receipt",
            ))?;
        let publication = (|| {
            let prepared = match inner
                .bridge
                .engine_mut()
                .prepare(&request, candidate, next_revision, deps)
                .map_err(|fault| {
                    PresetPublicationError::Routing(RoutingPrecommitError::Routing(fault))
                })? {
                RoutingPrepare::Built(prepared) => prepared,
                RoutingPrepare::Equivalent(_) => {
                    return Err(PresetPublicationError::Boundary(
                        "preset image must produce a new execution generation",
                    ));
                }
            };
            inner
                .dispatch
                .as_mut()
                .ok_or(PresetPublicationError::Boundary(
                    "no preset control surface",
                ))?
                .publish_stopped_preset(
                    inner.bridge.engine_mut(),
                    *prepared,
                    candidate,
                    next_revision,
                    endpoint,
                    host,
                    parameters,
                    precommit,
                )
                .map_err(PresetPublicationError::Routing)
        })();
        let receipt = match publication {
            Ok(receipt) => receipt,
            Err(error) => {
                if let Some((cell, prior)) = catalog_before {
                    *cell.borrow_mut() = prior;
                }
                let retained = inner.bridge.plugin_state_handles(prior_generation);
                let target_unchanged = matches!(
                    retained.as_slice(),
                    [live] if live.processor == endpoint.processor && live.handle == endpoint.handle
                );
                let dispatch_unchanged = inner.last_control_error.is_none()
                    && inner.dispatch.as_ref().is_some_and(|dispatch| {
                        dispatch.is_quiescent_for_preset(prior_generation, processor)
                    });
                if !target_unchanged
                    || !dispatch_unchanged
                    || !inner.bridge.engine_mut().restore_active_publication(
                        checkpoint,
                        current,
                        revision,
                        inner.config.engine_config_generation,
                        inner.source_format_generation,
                    )
                {
                    return Err(PresetPublicationError::PriorAuthorityUnverified {
                        cause: Box::new(error),
                    });
                }
                return Err(error);
            }
        };

        note_preset_publication(inner, candidate, next_revision, owner);
        Ok(receipt)
    }

    /// Runs `blocks` blocks of engine geometry — RT pumping plus
    /// activation observation. `Active` receipt evidence appears only
    /// after the published generation is observed here; a successful
    /// publish alone never reports activation.
    ///
    /// Each processed block also drives the attached control
    /// surface's [`synvelis_player::RoutingControlDispatch::
    /// observe_block`] with the engine-reported node-cursor window
    /// (PC-C4 observe-engine-wiring): the merged per-node
    /// [`DispatchCycle`] is buffered for
    /// [`Self::control_drain_observations`]. No surface, a stale
    /// surface generation, or a pre-activation window observes
    /// nothing — fail-closed, nothing fabricated.
    ///
    /// SF-PROBE-07 loop leg: when a block's observed window
    /// contained a loop wrap or a `SetLoop`/`ClearLoop` apply
    /// ([`synvelis_player::RoutingControlDispatch::
    /// observed_loop_discontinuity`]), the run declares a probe
    /// cursor-series discontinuity before the next block — the
    /// epoch cut lands per block, never deferred to the run's end,
    /// so post-discontinuity evidence can never keep the old epoch
    /// (fail-open). Declaration is best-effort like `seek`'s bump:
    /// on `CommandChannelFull` the broker epoch still advances and
    /// the deck catches up on the next delivered clock mark — the
    /// broker/deck divergence stays observable via
    /// `probe_time_context`, never silently aligned. The engine
    /// cursor, master PCM and seek state are untouched.
    ///
    /// # Errors
    /// [`ProcessError`] from the runtime.
    pub fn run(&self, blocks: usize, policy: PumpPolicy) -> Result<PlayReport, ProcessError> {
        const TARGETED_WINDOW_ERROR: &str =
            "retained target: actual physical control window not verified";
        let mut inner = self.inner.borrow_mut();
        // Reborrow as `&mut Inner` so `dispatch`/`bridge`/
        // `pending_observe_cycles` split into disjoint field borrows:
        // the engine runs while the control surface observes each
        // block's window inside the same scope — `observe_block`
        // only drains the node's report channel, never the host cell.
        let inner = &mut *inner;
        let mut dispatch = inner.dispatch.as_mut();
        let mut observed: Vec<DispatchCycle> = Vec::new();
        let channels = usize::from(inner.config.engine.channels);
        let block_frames = inner.config.engine.block_frames;
        let mut pcm: Vec<Vec<f32>> = vec![Vec::with_capacity(blocks * block_frames); channels];
        let PumpPolicy::Every(n) = policy;
        let mut frames = 0_u64;
        let mut failure = None;
        // One `run_observed(1)` per block: the per-call observe
        // index restarts at 0, so `Every(1)`/`Every(0)` reproduces
        // `run(N, Every(n))`'s `index % n` pump cadence exactly —
        // the `MonitorEngine::run` emulation precedent. A single
        // N-block call could not declare per block: the observe
        // closure runs while `inner.bridge` is borrowed, and a
        // run-end declaration would leave every post-wrap block
        // stamped with the pre-wrap epoch.
        for index in 0..blocks as u64 {
            let block_policy = if n > 0 && index % n == 0 {
                PumpPolicy::Every(1)
            } else {
                PumpPolicy::Every(0)
            };
            let mut discontinuity = false;
            let mut last_window = None;
            let step = inner
                .bridge
                .engine_mut()
                .run_observed(1, block_policy, &mut |window| {
                    last_window = Some(window);
                    let Some(dispatch) = dispatch.as_mut() else {
                        return;
                    };
                    let Some(nodes) = dispatch.observe_block_frames(
                        window.generation,
                        window.call_start_frame,
                        window.call_frames,
                    ) else {
                        return;
                    };
                    discontinuity = dispatch.observed_loop_discontinuity();
                    observed.push(merge_observed_cycles(nodes));
                });
            if discontinuity {
                let _ = inner.bridge.engine_mut().declare_probe_discontinuity();
            }
            match step {
                Ok(report) => {
                    if let Some(window) = last_window {
                        inner.last_observed_window = Some(window);
                    }
                    for (out, channel_pcm) in pcm.iter_mut().zip(report.pcm.iter()) {
                        out.extend_from_slice(channel_pcm);
                    }
                    frames += report.frames;
                }
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }
        inner.pending_observe_cycles.append(&mut observed);
        if dispatch
            .as_ref()
            .is_some_and(|d| d.targeted_control_unverified())
        {
            inner.last_control_error = Some(TARGETED_WINDOW_ERROR.into());
        } else if inner.last_control_error.as_deref() == Some(TARGETED_WINDOW_ERROR) {
            inner.last_control_error = None;
        }
        if let Some(error) = failure {
            return Err(error);
        }
        let mut crc = 0_u64;
        for channel in &pcm {
            for sample in channel {
                crc = crc
                    .wrapping_mul(31)
                    .wrapping_add(u64::from(sample.to_bits()));
            }
        }
        Ok(PlayReport { pcm, crc, frames })
    }

    /// Scoped mutable access to the probe/trace port — the
    /// [`ProbeTraceBridge`] that owns this engine (SF-04 slice 4).
    /// `f` runs with `&mut` access; the port's contract reads return
    /// references into shared state, so they cannot escape the scope
    /// — gather owned data inside `f`. This is the composition
    /// root's supply path for [`ControlSession`](synvelis_workspace::ControlSession)'s
    /// per-call `&mut dyn ProbeTracePort` parameters and for
    /// adapter/route registration ([`ProbeTraceBridge::insert_adapter`],
    /// [`ProbeTraceBridge::route_target`]). Do not call engine
    /// lifecycle methods (`run`, `on_project_revision`, …) inside
    /// `f` — they re-borrow the same `RefCell` and would panic.
    pub fn with_probe_bridge<R>(&self, f: impl FnOnce(&mut ProbeTraceBridge) -> R) -> R {
        f(&mut self.inner.borrow_mut().bridge)
    }
}

impl<B: SessionRoutingBackend + ProbeTracePort> SessionRoutingEngine<B> {
    /// Replaces the processor host used by *future* builds — same
    /// semantics as [`RoutingEngine::set_processor_host`].
    pub fn set_processor_host(&self, host: Box<dyn ProcessorHost>) {
        self.inner.borrow_mut().bridge.set_processor_host(host);
    }

    pub(crate) fn bind_smpte_playback(
        &self,
        bundle: Option<crate::smpte_delivery::SmpteBundleRead>,
    ) {
        let mut inner = self.inner.borrow_mut();
        inner.smpte_bundle = bundle;
        inner.smpte_evidence.clear();
    }

    /// Installs the shared catalog cell the control surface reads at
    /// every attach/sync (PC-C4-04). Pass the cell a
    /// [`synvelis_player::PluginHostProcessors`] vends through
    /// [`synvelis_player::PluginHostProcessors::param_catalog_cell`]
    /// *before* boxing the host into
    /// [`SessionRoutingEngine::set_processor_host`] — the `Rc` keeps
    /// the live accumulated catalog reachable across generations.
    /// `None` (the default) means an honestly empty catalog.
    pub fn set_param_catalog(&self, cell: Rc<RefCell<ParamCatalog>>) {
        self.inner.borrow_mut().param_catalog = Some(cell);
    }

    /// Drains the [`DispatchCycle`]s the per-block `observe_block`
    /// drive buffered during [`Self::run`] — one merged cycle per
    /// processed block, in processing order. The app feeds each
    /// through `feed_control_cycle` (`Reported`-only reaches the
    /// workspace plugin-report channel). Empty when no engine-driven
    /// observation ran. Non-RT only.
    #[must_use]
    pub fn control_drain_observations(&self) -> Vec<DispatchCycle> {
        std::mem::take(&mut self.inner.borrow_mut().pending_observe_cycles)
    }

    /// Declares a probe cursor-series discontinuity that does not
    /// move the engine cursor — see
    /// [`RoutingEngine::declare_probe_discontinuity`]. The session
    /// layer owns no transport of its own, so this is a straight
    /// passthrough for composition roots that learn of a
    /// discontinuity out-of-band (loop/restart transport contracts,
    /// device re-anchor notifications).
    ///
    /// # Errors
    /// [`ProbeRequestError::Broker`] on `CommandChannelFull`.
    pub fn declare_probe_discontinuity(&self) -> Result<(), ProbeRequestError> {
        self.inner.borrow_mut().bridge.declare_probe_discontinuity()
    }

    /// Pumps non-RT prefetch producers once. In the split adapter this
    /// is explicitly control-plane work; the callback owner never calls
    /// it. Returns the number of producer pump operations performed.
    #[must_use]
    pub fn pump_prefetch(&self) -> usize {
        self.inner.borrow_mut().bridge.pump_prefetch()
    }

    /// Polls RT-observed activation evidence on the non-RT control
    /// owner. Returns the updated receipt when one exists.
    #[must_use]
    pub fn poll_activation(&self) -> Option<RoutingActivationReceipt> {
        let mut inner = self.inner.borrow_mut();
        let generation = inner.bridge.rt_status().active_generation;
        if let Some(dispatch) = inner.dispatch.as_mut() {
            dispatch.sample_preset_output(generation);
        }
        let receipt = inner.bridge.poll_activation()?;
        if let Some(dispatch) = inner.dispatch.as_mut() {
            dispatch.observe_preset_activation(&receipt);
        }
        Some(receipt)
    }

    /// Drains deferred retirement work on the non-RT control owner.
    /// Returns the number of retired objects collected.
    #[must_use]
    pub fn collect(&self) -> usize {
        self.inner.borrow_mut().bridge.collect()
    }

    /// Scoped access to the composite probe/trace port. Use this for
    /// every workspace `ProbeTracePort` call: lifecycle and drain stay
    /// in the bridge, while `record_probe`/`trace` resolve into the
    /// control surface's real dispatch adapters.
    ///
    /// Do not call engine lifecycle methods inside `f` — they re-borrow
    /// the same `RefCell` and would panic.
    pub fn with_probe_port<R>(&self, f: impl FnOnce(&mut dyn ProbeTracePort) -> R) -> R {
        let mut borrowed = self.inner.borrow_mut();
        let inner = &mut *borrowed;
        let mut port = SessionProbeTracePort {
            bridge: &mut inner.bridge,
            dispatch: inner.dispatch.as_mut(),
        };
        f(&mut port)
    }

    /// The latest activation receipt — `None` before the first
    /// `prepare`. Cloned out of the shared state.
    #[must_use]
    pub fn receipt(&self) -> Option<RoutingActivationReceipt> {
        self.inner.borrow().bridge.receipt()
    }

    /// Point-in-time RT status snapshot.
    #[must_use]
    pub fn rt_status(&self) -> SharedStatusSnapshot {
        self.inner.borrow().bridge.rt_status()
    }

    /// The latest published plan's source map — `None` before the
    /// first successful publish.
    #[must_use]
    pub fn source_map(&self) -> Option<RoutingSourceMap> {
        self.inner.borrow().bridge.source_map()
    }

    /// The published device-input boundary port, when the active plan
    /// exposes one. This is boundary metadata only; the port remains
    /// owned by the callback-side runtime.
    #[must_use]
    pub fn device_input(&self) -> Option<PortId> {
        self.inner.borrow().bridge.device_input()
    }

    /// Declared live audio inputs for subsequent builds — each lowers
    /// to a processor-less `NodeKind::Source` boundary the callback
    /// side feeds through
    /// [`synvelis_player::routing_input::RoutingInputDriver`]. The
    /// declaration applies to the next revision rebuild; a changed
    /// set defeats `NoRebuild` equivalence, so the following prepare
    /// always rebuilds. Pair with a revision notification for
    /// immediate effect.
    pub fn set_live_inputs(&self, inputs: Vec<SemanticInput>) {
        self.inner.borrow_mut().inputs = inputs;
    }

    /// The published plan's live-input boundary bindings in
    /// declaration order — the ports the callback owner feeds. Empty
    /// before the first publish or when no inputs are declared.
    /// Runtime IDs are generation-scoped: re-read after every publish
    /// before rebinding the callback driver.
    #[must_use]
    pub fn input_bindings(&self) -> Vec<LiveInputBinding> {
        self.inner.borrow().bridge.input_bindings().to_vec()
    }

    /// Drains pending terminal-output non-finite event records from the
    /// routing engine's bounded RT → non-RT rings. See
    /// [`synvelis_player::routing_engine::RoutingEngine::drain_non_finite_events`]
    /// for ordering and drop semantics.
    #[allow(clippy::must_use_candidate)]
    pub fn drain_non_finite_events(&self) -> Vec<NonFiniteBlockReport> {
        self.inner.borrow_mut().bridge.drain_non_finite_events()
    }

    /// Reads cumulative terminal-output non-finite counters.
    #[must_use]
    pub fn non_finite_stats(&self) -> TerminalNonFiniteStats {
        self.inner.borrow().bridge.non_finite_stats()
    }

    /// Reads the terminal boundary output-frame cursor. See
    /// [`synvelis_player::routing_engine::RoutingEngine::non_finite_output_frames`].
    #[must_use]
    pub fn non_finite_output_frames(&self) -> u64 {
        self.inner.borrow().bridge.non_finite_output_frames()
    }

    /// Reconciles the published plan's build key against the live
    /// committed snapshot and the adapter's tracked generations.
    #[must_use]
    pub fn reconcile(
        &self,
        project: &Project,
        revision: ProjectRevision,
    ) -> RoutingReconcileReport {
        let mut inner = self.inner.borrow_mut();
        inner.refresh_preset_owner();
        let engine_config_generation = inner.config.engine_config_generation;
        let source_format_generation = inner.source_format_generation;
        inner.bridge.reconcile(
            project,
            revision,
            engine_config_generation,
            source_format_generation,
        )
    }

    /// Live semantic probe bindings — requested *and* RT-confirmed
    /// resolve states together; keeping the distinction is the
    /// caller's job (SF-05 status display, synvelis#108).
    #[must_use]
    pub fn probe_bindings(&self) -> Vec<SemanticProbeBinding> {
        self.inner
            .borrow()
            .bridge
            .probe_bindings()
            .values()
            .cloned()
            .collect()
    }

    /// Vends the published generation's processor control handle —
    /// see [`RoutingEngine::take_processor_control`].
    #[must_use]
    pub fn take_processor_control(
        &self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<ProcessorControl> {
        self.inner
            .borrow_mut()
            .bridge
            .take_processor_control(generation, processor)
    }

    /// Vends the plugin-state endpoints of a published `generation`
    /// — the `(processor, PluginHandle)` pairs
    /// [`synvelis_player::RoutingControlDispatch::drain_output_reports`]
    /// consumes (PC-C4-04). Read-only copy vend; stale handles fail
    /// closed inside the host.
    #[must_use]
    pub fn plugin_state_handles(&self, generation: u64) -> Vec<PluginStateEndpoint> {
        self.inner.borrow().bridge.plugin_state_handles(generation)
    }

    /// The most recent adapter-side clip resolution failure —
    /// `Some` only when a build could not assemble `deps.clips` and
    /// the engine was left untouched. Cleared at the start of every
    /// revision notification.
    #[must_use]
    pub fn last_prepare_error(&self) -> Option<SessionEngineError> {
        self.inner.borrow().last_prepare_error.clone()
    }

    /// Geometry of the actually attached non-RT engine; used by Track Freeze.
    pub(crate) fn freeze_engine_config(&self) -> EngineConfig {
        self.inner.borrow().config.engine
    }

    /// One selected track's last preparation result, without cloning other tracks.
    pub(crate) fn track_frozen_readiness(&self, track: TrackId) -> Option<FrozenReadiness> {
        self.inner.borrow().frozen_readiness.get(&track).cloned()
    }

    /// The last attempted revision's frozen-source readiness. A failed build
    /// does not turn the retained last-good graph into the requested graph.
    #[must_use]
    pub fn frozen_readiness(&self) -> BTreeMap<TrackId, FrozenReadiness> {
        self.inner.borrow().frozen_readiness.clone()
    }

    /// TIM-02 (synvelis#126/#623): the last build's MIDI-clip
    /// evidence — per MIDI-source clip, the engine-frame wire
    /// events it compiled to or the typed rejection, plus the
    /// instrument-node delivery outcome the routing seam reported.
    /// This is the adapter's honest record: `Staged` means the
    /// events reached the node's control channel, not that audio
    /// was verified on a real plugin.
    #[must_use]
    pub fn midi_clip_evidence(&self) -> Vec<MidiClipEvidence> {
        self.inner.borrow().midi_evidence.clone()
    }

    pub(crate) fn smpte_clip_status(
        &self,
        clip: ClipId,
        revision: ProjectRevision,
    ) -> Option<SmpteClipDelivery> {
        let inner = self.inner.borrow();
        if inner.last_built_revision != revision {
            return None;
        }
        inner
            .smpte_evidence
            .iter()
            .find(|evidence| evidence.clip_id == clip)
            .map(|evidence| evidence.delivery.clone())
    }

    /// Outcome of each absolute SMPTE clip in the last revision rebuild.
    /// Staged means transport plan installation, not audio or an ABI pass.
    #[must_use]
    pub fn smpte_clip_evidence(&self) -> Vec<SmpteClipEvidence> {
        self.inner.borrow().smpte_evidence.clone()
    }

    /// The attached control surface's evidence report — `None`
    /// before the first publish or after an attach/sync failure.
    #[must_use]
    pub fn control_report(&self) -> Option<SurfaceReport> {
        self.inner
            .borrow()
            .dispatch
            .as_ref()
            .and_then(|dispatch| dispatch.report().cloned())
    }

    /// The control surface's routing plan generation — `None` when
    /// no surface is attached.
    #[must_use]
    pub fn control_generation(&self) -> Option<u64> {
        self.inner.borrow().dispatch.as_ref()?.generation()
    }

    /// Non-RT audio evidence for this processor and generation. An ordinary
    /// graph (including reopen) can be Active before any L1 output is due.
    /// Its activation describes routing, never plugin render success.
    #[must_use]
    pub fn preset_audio_readiness(
        &self,
        generation: u64,
        processor: ProcessorId,
    ) -> Option<synvelis_player::PresetAudioReadiness> {
        let mut inner = self.inner.borrow_mut();
        if inner.bridge.rt_status().active_generation != generation {
            return None;
        }
        inner
            .dispatch
            .as_mut()?
            .preset_audio_readiness(generation, processor)
    }

    /// Actual RT-reserved device timeline for the independent controller
    /// input port. This does not depend on a plugin node or a transport
    /// cursor. Sampling the observed activation before and after the
    /// shared terminal frame counter prevents pairing different plans.
    pub(crate) fn controller_clock_witness(
        &self,
        baseline: ProjectBaselineIdentity,
    ) -> Option<crate::controller_input::ControllerClockWitness> {
        self.controller_clock_witness_with_generation(baseline)
            .map(|(clock, _)| clock)
    }

    /// Pair the same bracketing current device observation with the
    /// actual active plan generation for read-only controller feedback.
    pub(crate) fn controller_clock_witness_with_generation(
        &self,
        baseline: ProjectBaselineIdentity,
    ) -> Option<(crate::controller_input::ControllerClockWitness, u64)> {
        let inner = self.inner.borrow();
        let before = observed_active_generation(&inner.bridge.rt_status())?;
        let frame = inner.bridge.non_finite_output_frames();
        let after = observed_active_generation(&inner.bridge.rt_status())?;
        if before != after || frame == 0 {
            return None;
        }
        let device_epoch = inner.config.device_clock_epoch;
        Some((
            crate::controller_input::ControllerClockWitness {
                baseline,
                runtime: inner.config.runtime_instance,
                geometry: inner.config.engine_config_generation,
                max_callback_frames: u32::try_from(inner.config.engine.block_frames).ok()?,
                device_epoch,
                now: EngineFrame::new(
                    ruviform_media_core::ClockEpochId::new(device_epoch.0),
                    frame,
                ),
                frame_base: TimeBase::sample_rate(inner.config.engine.sample_rate).ok()?,
            },
            before,
        ))
    }

    /// Node-cursor time from an actual block of the currently attached generation.
    pub(crate) fn observed_live_input_clock(
        &self,
        handle: synvelis_player::LiveMidiInputHandle,
    ) -> Option<(EngineFrame, u32)> {
        let inner = self.inner.borrow();
        let dispatch = inner.dispatch.as_ref()?;
        let observed = inner.last_observed_window?;
        if dispatch.clock_epoch_diverged()
            || observed.generation != handle.generation()
            || dispatch.generation() != Some(observed.generation)
            || observed_active_generation(&inner.bridge.rt_status()) != Some(observed.generation)
        {
            return None;
        }
        let epoch = dispatch.clock_epoch(handle.processor())?;
        let next_frame = observed
            .call_start_frame
            .checked_add(u64::from(observed.call_frames))?;
        Some((
            EngineFrame::new(epoch, next_frame),
            inner.config.engine.sample_rate,
        ))
    }

    /// The most recent attach/sync failure rendered — `None` after a
    /// successful reconcile or before the first publish.
    #[must_use]
    pub fn last_control_error(&self) -> Option<String> {
        self.inner.borrow().last_control_error.clone()
    }

    fn convert_transport_application_inputs(
        project: &Project,
        frame_base: TimeBase,
        commands: &[TransportApplicationCommand],
        automation_positions: &[BeatPoint],
    ) -> Result<TransportApplicationConversion, TransportApplicationError> {
        let tempo = project
            .tempo_map
            .compile()
            .map_err(|error| TransportApplicationError::TempoMap(error.to_string()))?;
        let mut conversions = Vec::new();
        let mut converted_cache: BTreeMap<(i64, u32), MediaTime> = BTreeMap::new();
        let mut convert = |beat: BeatPoint,
                           role: TransportConversionRole|
         -> Result<MediaTime, TransportApplicationError> {
            let key = (beat.num(), beat.den());
            if let Some(media) = converted_cache.get(&key) {
                return Ok(*media);
            }
            let media = tempo
                .beat_to_media(beat.to_beat(), frame_base)
                .map_err(|_| TransportApplicationError::PositionUnrepresentable { role, beat })?;
            converted_cache.insert(key, media);
            conversions.push(TransportConversionEvidence { role, beat, media });
            Ok(media)
        };

        let mut staged = Vec::with_capacity(commands.len());
        for command in commands {
            let converted = match *command {
                TransportApplicationCommand::Play => TransportCommand::Play,
                TransportApplicationCommand::Pause => TransportCommand::Pause,
                TransportApplicationCommand::Stop => TransportCommand::Stop,
                TransportApplicationCommand::Seek(beat) => {
                    TransportCommand::Seek(convert(beat, TransportConversionRole::Seek)?)
                }
                TransportApplicationCommand::SetLoop { start, end } => {
                    let start_media = convert(start, TransportConversionRole::LoopStart)?;
                    let end_media = convert(end, TransportConversionRole::LoopEnd)?;
                    if end_media.value() <= start_media.value() {
                        return Err(TransportApplicationError::InvalidLoopRange {
                            start: start_media.value(),
                            end: end_media.value(),
                        });
                    }
                    TransportCommand::SetLoop(MediaRange::new(
                        start_media,
                        MediaDuration::new(end_media.value() - start_media.value(), frame_base),
                    ))
                }
                TransportApplicationCommand::ClearLoop => TransportCommand::ClearLoop,
            };
            staged.push(converted);
        }
        let mut automation_media = Vec::with_capacity(automation_positions.len());
        for beat in automation_positions {
            automation_media.push(convert(*beat, TransportConversionRole::Automation)?);
        }
        Ok(TransportApplicationConversion {
            commands: staged,
            evidence: conversions,
            automation: automation_media,
        })
    }

    /// Applies transport intent through the processor's TIM-03
    /// boundary session for the next observed node-cursor window.
    ///
    /// This is the app-owned conversion boundary: every beat-domain
    /// input is converted here through the project's persisted tempo
    /// map into the attached control surface's verified frame base,
    /// with one final conversion per distinct beat value. Callers pass
    /// no media positions and no frame base. The physical window comes
    /// from the engine-reported [`ObservedBlock`] series (never the
    /// engine cursor), loop-wrap points come from
    /// [`RoutingControlDispatch::boundary_loop_wraps`] for that exact
    /// window before staging, and commands stage only through
    /// [`RoutingControlDispatch::boundary_stage_window`] at due `0`.
    ///
    /// `automation_position`, when present, is converted in the same
    /// batch and fed to the existing low-level [`Self::control_tick`]
    /// together with its beat original, so the pair denotes one
    /// instant. `control_tick` remains the lower-level automation /
    /// queued-fast-control primitive; this method is the transport
    /// owner that supplies its position consistently rather than a
    /// second automation evaluator.
    ///
    /// # Errors
    /// [`TransportApplicationError`] for missing surface/window
    /// evidence, conversion failure, invalid loop ranges, loop-wrap
    /// derivation refusal, inactive generations, missing boundary
    /// sessions, or oracle/session rejection.
    pub fn control_apply_transport(
        &self,
        project: &Project,
        processor: ProcessorId,
        commands: &[TransportApplicationCommand],
        automation_position: Option<BeatPoint>,
    ) -> Result<TransportApplicationReport, TransportApplicationError> {
        let mut inner = self.inner.borrow_mut();
        let inner = &mut *inner;
        let Some(dispatch) = inner.dispatch.as_mut() else {
            return Err(TransportApplicationError::NoControlSurface);
        };
        // Transport conversion consumes the project's current tempo map;
        // retry any pending musical refresh first so newly converted
        // commands never combine with a silently stale live plan.
        dispatch.sync_musical_transport(project);
        let frame_base = dispatch
            .frame_base()
            .ok_or(TransportApplicationError::NoFrameBase)?;
        let observed = inner
            .last_observed_window
            .ok_or(TransportApplicationError::NoObservedWindow)?;
        let window_frames = u32::try_from(inner.config.engine.block_frames)
            .map_err(|_| TransportApplicationError::ScheduleWindowUnavailable)?;
        let next_head = observed
            .call_start_frame
            .saturating_add(u64::from(observed.call_frames));
        let conversion = Self::convert_transport_application_inputs(
            project,
            frame_base,
            commands,
            automation_position.as_slice(),
        )?;

        // `TransportApplicationReport` retains the legacy EngineFrame
        // evidence shape. Its epoch is not engine-minted: use the
        // surface mirror's current scheduler epoch for this node
        // (epoch 0 only when the surface has no clock evidence for it).
        let report_epoch = dispatch
            .clock_epoch(processor)
            .unwrap_or_else(|| ruviform_media_core::ClockEpochId::new(0));
        let call_start = EngineFrame::new(report_epoch, next_head);
        let loop_wraps = dispatch
            .boundary_loop_wraps_frames(processor, project, next_head, window_frames)
            .map_err(TransportApplicationError::LoopWraps)?;
        let active = observed_active_generation(&inner.bridge.rt_status());
        let staged_commands: Vec<(TransportCommand, u64)> = conversion
            .commands
            .iter()
            .copied()
            .map(|command| (command, 0))
            .collect();
        let generation = dispatch
            .generation()
            .ok_or(TransportApplicationError::NoControlSurface)?;
        let plan = dispatch
            .boundary_stage_window(
                processor,
                project,
                window_frames,
                loop_wraps.clone(),
                &staged_commands,
                active,
            )
            .map_err(TransportApplicationError::Boundary)?;
        let automation = automation_position
            .zip(conversion.automation.first().copied())
            .map(|(beat, media)| dispatch.tick(project, beat, media, active));
        Ok(TransportApplicationReport {
            processor,
            generation,
            call_start,
            window_frames,
            frame_base,
            tempo_revision: project.tempo_map.revision,
            conversions: conversion.evidence,
            loop_wraps,
            commands: conversion.commands,
            plan,
            automation,
        })
    }

    /// Applies commands-only transport intent at caller-selected
    /// offsets inside the next observed node-cursor window.
    ///
    /// This is the additive TIM-03 S1 seam. Beat-domain positions are
    /// converted once through the same project tempo-map/frame-base
    /// owner as the legacy head path, the next physical window is
    /// derived from the engine-reported [`ObservedBlock`] series, and
    /// every command must satisfy `offset_frames < window_frames`.
    /// The control surface materializes the only absolute
    /// epoch-scoped `EngineFrame`; callers can inspect it in evidence
    /// but cannot feed absolute frames back into this API.
    ///
    /// Automation, musical plan install, and MIDI plan install are
    /// implemented by the S2 scheduled-control slice. Any genuinely
    /// unsupported future request field must remain a typed
    /// [`TransportApplicationError::UnsupportedScheduledField`], never a
    /// silent ignore. Staging uses one upstream atomic scheduled control
    /// group; enqueue/oracle failure leaves mirror, ledger, and trace
    /// state untouched.
    ///
    /// # Errors
    /// [`TransportApplicationError`] for the legacy conversion/window
    /// failures plus empty batches, unsupported scheduled fields, and
    /// typed out-of-window schedule coordinates.
    #[expect(
        clippy::too_many_lines,
        reason = "legacy normalization, beat conversion, caller-order batch construction, and atomic staging form one transaction"
    )]
    pub fn control_apply_transport_scheduled(
        &self,
        project: &Project,
        processor: ProcessorId,
        request: &ScheduledTransportApplicationRequest,
    ) -> Result<ScheduledTransportApplicationReport, TransportApplicationError> {
        let mut inner = self.inner.borrow_mut();
        let inner = &mut *inner;
        let Some(dispatch) = inner.dispatch.as_mut() else {
            return Err(TransportApplicationError::NoControlSurface);
        };
        let frame_base = dispatch
            .frame_base()
            .ok_or(TransportApplicationError::NoFrameBase)?;
        let observed = inner
            .last_observed_window
            .ok_or(TransportApplicationError::NoObservedWindow)?;
        let window_frames = u32::try_from(inner.config.engine.block_frames).unwrap_or(u32::MAX);
        let legacy_used = !request.commands.is_empty()
            || request.automation.is_some()
            || request.musical_plan_install.is_some()
            || request.midi_plan_install.is_some();
        if !request.items.is_empty() && legacy_used {
            return Err(TransportApplicationError::ConflictingScheduledFields);
        }
        let mut normalized = request.items.clone();
        if normalized.is_empty() {
            normalized.extend(
                request
                    .commands
                    .iter()
                    .copied()
                    .map(ScheduledTransportApplicationItem::Transport),
            );
            if let Some(automation) = request.automation {
                normalized.push(ScheduledTransportApplicationItem::Automation(automation));
            }
            if let Some(schedule) = request.musical_plan_install {
                normalized.push(ScheduledTransportApplicationItem::MusicalPlanInstall(
                    schedule,
                ));
            }
            if let Some(schedule) = request.midi_plan_install {
                normalized.push(ScheduledTransportApplicationItem::MidiPlanInstall(schedule));
            }
        }
        if normalized.is_empty() {
            return Err(TransportApplicationError::EmptyBatch);
        }
        for (item, scheduled_item) in normalized.iter().enumerate() {
            let schedule = match *scheduled_item {
                ScheduledTransportApplicationItem::Transport(scheduled) => scheduled.schedule,
                ScheduledTransportApplicationItem::Automation(scheduled) => scheduled.schedule,
                ScheduledTransportApplicationItem::MusicalPlanInstall(schedule)
                | ScheduledTransportApplicationItem::MidiPlanInstall(schedule) => schedule,
            };
            if schedule.offset_frames >= window_frames {
                return Err(TransportApplicationError::ScheduleOutOfWindow {
                    item,
                    offset_frames: schedule.offset_frames,
                    window_frames,
                });
            }
        }
        let automation_positions: Vec<_> = normalized
            .iter()
            .filter_map(|item| match item {
                ScheduledTransportApplicationItem::Automation(automation) => {
                    Some(automation.position)
                }
                _ => None,
            })
            .collect();
        let next_head = observed
            .call_start_frame
            .checked_add(u64::from(observed.call_frames))
            .ok_or(TransportApplicationError::ScheduleWindowUnavailable)?;
        let inputs: Vec<TransportApplicationCommand> = normalized
            .iter()
            .filter_map(|item| match item {
                ScheduledTransportApplicationItem::Transport(scheduled) => Some(scheduled.command),
                _ => None,
            })
            .collect();
        let conversion = Self::convert_transport_application_inputs(
            project,
            frame_base,
            &inputs,
            &automation_positions,
        )?;
        let report_epoch = dispatch
            .clock_epoch(processor)
            .ok_or(TransportApplicationError::ScheduleWindowUnavailable)?;
        let call_start = EngineFrame::new(report_epoch, next_head);
        let loop_wraps = dispatch
            .boundary_loop_wraps_frames(processor, project, next_head, window_frames)
            .map_err(TransportApplicationError::LoopWraps)?;
        let active = observed_active_generation(&inner.bridge.rt_status());
        let generation = dispatch
            .generation()
            .ok_or(TransportApplicationError::NoControlSurface)?;
        let mut converted_commands = conversion.commands.iter().copied();
        let mut converted_automation = conversion.automation.iter().copied();
        let mut items = Vec::with_capacity(normalized.len());
        for item in &normalized {
            match *item {
                ScheduledTransportApplicationItem::Transport(scheduled) => {
                    let command = converted_commands
                        .next()
                        .ok_or(TransportApplicationError::ScheduleWindowUnavailable)?;
                    items.push(ScheduledControlBatchItem::Transport(
                        ScheduledTransportControl {
                            command,
                            offset_frames: scheduled.schedule.offset_frames,
                        },
                    ));
                }
                ScheduledTransportApplicationItem::Automation(scheduled) => {
                    let position = converted_automation.next().ok_or(
                        TransportApplicationError::UnsupportedScheduledField {
                            field: ScheduledUnsupportedField::Automation,
                        },
                    )?;
                    items.push(ScheduledControlBatchItem::Automation(
                        ScheduledAutomationControl {
                            pos: scheduled.position,
                            position,
                            offset_frames: scheduled.schedule.offset_frames,
                        },
                    ));
                }
                ScheduledTransportApplicationItem::MusicalPlanInstall(schedule) => {
                    items.push(ScheduledControlBatchItem::MusicalPlanInstall(
                        ScheduledPlanInstallControl {
                            offset_frames: schedule.offset_frames,
                        },
                    ));
                }
                ScheduledTransportApplicationItem::MidiPlanInstall(schedule) => {
                    items.push(ScheduledControlBatchItem::MidiPlanInstall(
                        ScheduledPlanInstallControl {
                            offset_frames: schedule.offset_frames,
                        },
                    ));
                }
            }
        }
        let batch = ScheduledControlBatch {
            processor,
            window_start_frame: next_head,
            window_frames,
            items,
        };
        let staged = dispatch
            .boundary_stage_window_scheduled(project, &batch, loop_wraps.clone(), active)
            .map_err(TransportApplicationError::Boundary)?;
        let commands = staged
            .commands
            .iter()
            .map(|item| ScheduledCommandEvidence {
                schedule: WindowSchedule::new(item.offset_frames),
                absolute_apply: item.absolute_apply,
                command: item.command,
                correlation: item.correlation,
            })
            .collect();
        Ok(ScheduledTransportApplicationReport {
            processor,
            generation,
            call_start,
            window_frames,
            frame_base,
            tempo_revision: project.tempo_map.revision,
            conversions: conversion.evidence,
            loop_wraps,
            commands,
            installs: staged.installs,
            plan: staged.plan,
        })
    }

    /// Drives one control tick on the attached surface: automation
    /// evaluation at `pos` (beat domain) / `position` (media domain —
    /// the same instant) plus the fast-control queue drain, gated on
    /// the RT-observed active generation. Returns `None` when no
    /// surface is attached — nothing ran, nothing fabricated.
    /// Non-RT only; call at the consumer's control cadence.
    #[must_use]
    pub fn control_tick(
        &self,
        project: &Project,
        pos: BeatPoint,
        position: MediaTime,
    ) -> Option<TickReport> {
        let mut inner = self.inner.borrow_mut();
        let active = observed_active_generation(&inner.bridge.rt_status());
        let dispatch = inner.dispatch.as_mut()?;
        Some(dispatch.tick(project, pos, position, active))
    }

    /// Submits a point-in-time fast-control write through the
    /// attached surface — delivered immediately while the surface's
    /// generation is RT-active, queued (bounded) otherwise.
    /// Returns `None` when no surface is attached. Non-RT only.
    #[must_use]
    pub fn control_fast_control(
        &self,
        project: &Project,
        write: FastControlWrite,
    ) -> Option<FastControlOutcome> {
        let mut inner = self.inner.borrow_mut();
        let active = observed_active_generation(&inner.bridge.rt_status());
        let dispatch = inner.dispatch.as_mut()?;
        Some(dispatch.fast_control(project, write, active))
    }

    /// Advances one node's dispatch ledger through one physical call
    /// window — the generation-scoped
    /// [`synvelis_player::ParamDispatch::observe_cycle`] behind the
    /// surface. `generation` must name the attached surface and
    /// `processor` a plugin-backed chain node on it — either
    /// mismatch returns `None`, fail-closed. The caller supplies the
    /// span/call window because the physical call partition lives
    /// inside the RT runtime. Non-RT only.
    #[must_use]
    pub fn control_observe_cycle(
        &self,
        processor: ProcessorId,
        generation: u64,
        span: &TransportSpan,
        call_start: EngineFrame,
        call_frames: u32,
    ) -> Option<DispatchCycle> {
        let mut inner = self.inner.borrow_mut();
        inner
            .dispatch
            .as_mut()?
            .observe_cycle(processor, generation, span, call_start, call_frames)
    }

    /// Reads the consumer-owned scheduled plan install ledger for
    /// `processor` — attribution evidence for scheduled install
    /// outcomes (`Prepared`/`Queued`/`Scheduled`/`Applied`/`Rejected`
    /// lifecycle), not event delivery evidence. `None` when no control
    /// surface is attached or the processor is not on it. Non-RT only.
    #[must_use]
    pub fn control_scheduled_install_records(
        &self,
        processor: ProcessorId,
    ) -> Option<Vec<synvelis_player::dispatch::PlanInstallRecord>> {
        self.with_control_dispatch(|dispatch| dispatch.scheduled_install_records(processor))
            .flatten()
    }

    /// The endpoint detach token for `processor` on the currently
    /// attached control surface, when the plugin backend exposes L1
    /// detach observability. The token is identity evidence only; its
    /// receipt is queried through the composition's host observer on
    /// the non-RT control plane.
    #[must_use]
    pub fn control_endpoint_detach_token(
        &self,
        processor: ProcessorId,
    ) -> Option<ruviform_audio_plugin_bridge::EndpointDetachToken> {
        self.with_control_dispatch(|dispatch| dispatch.endpoint_detach_token(processor))
            .flatten()
    }

    /// Runs one drain pass against the composition-registered
    /// [`PluginReportDrain`] (PC-C4 drain slice, synvelis#101): the
    /// attached surface's own generation names the endpoints and the
    /// routing-generation gate — the app never fabricates a
    /// generation — and the RT-observed active generation comes from
    /// `rt_status`. The pass covers output reports and process
    /// outcomes; the parameter-notice leg needs the caller's
    /// `project` and runs only through
    /// [`Self::control_drain_reports_with_project`], so this
    /// compatibility signature leaves plugin-side notices queued
    /// exactly like the pre-CTL-02 drain. The typed
    /// [`ReportDrainReport`] (including `generation_gated`/
    /// `inactive_gated` evidence) is returned verbatim for
    /// `note_control_drain`. Returns `None` when no control surface
    /// is attached. Non-RT only — the host drain may allocate.
    #[must_use]
    pub fn control_drain_reports(&self, drain: &PluginReportDrain) -> Option<ReportDrainReport> {
        let (generation, endpoints, active) = self.control_drain_scope()?;
        self.with_control_dispatch(|dispatch| drain.drain(dispatch, &endpoints, generation, active))
    }

    /// [`Self::control_drain_reports`] plus the parameter-notice leg
    /// (CTL-02 notice auto-sync): `project` feeds the notice leg's
    /// authority-change handling — the same caller-supplied project
    /// convention [`Self::control_tick`] and
    /// [`Self::control_fast_control`] use. The combined pass serves
    /// callers that want every drain leg in one call; production
    /// `ui_pump` splits the legs instead —
    /// [`Self::control_drain_param_notices`] ahead of the tick and
    /// [`Self::control_drain_reports`] behind it (synvelis#122). The
    /// legs' typed reports come back separately in
    /// [`DrainPassReport`]. Returns `None` when no control surface is
    /// attached. Non-RT only — the host drain may allocate.
    #[must_use]
    pub fn control_drain_reports_with_project(
        &self,
        drain: &PluginReportDrain,
        project: &Project,
    ) -> Option<DrainPassReport> {
        let (generation, endpoints, active) = self.control_drain_scope()?;
        self.with_control_dispatch(|dispatch| {
            drain.drain_with_project(dispatch, &endpoints, generation, active, project)
        })
    }

    /// The scope every control drain leg shares: the attached
    /// surface's own generation names the endpoints and the
    /// routing-generation gate — the app never fabricates a
    /// generation — and the RT-observed active generation comes from
    /// `rt_status`. `None` when no control surface is attached.
    fn control_drain_scope(&self) -> Option<(u64, Vec<PluginStateEndpoint>, Option<u64>)> {
        let generation = self.control_generation()?;
        let endpoints = self.plugin_state_handles(generation);
        let active = observed_active_generation(&self.rt_status());
        Some((generation, endpoints, active))
    }

    /// The parameter-notice leg alone
    /// ([`PluginReportDrain::drain_param_notices`]) against the
    /// attached surface's generation-scoped endpoints — the same
    /// generation/active-generation gating
    /// [`Self::control_drain_reports`] applies. Production `ui_pump`
    /// runs this *before* [`Self::control_tick`] so a drained
    /// `RescanRequested` invalidates parameter authority ahead of the
    /// tick's write dispatch (synvelis#122); the output-report and
    /// process-outcome legs keep their post-tick position through
    /// [`Self::drain_control_reports`]. `project` feeds the leg's
    /// authority-change handling — the same caller-supplied project
    /// convention [`Self::control_tick`] uses. Returns `None` when no
    /// control surface is attached. Non-RT only.
    #[must_use]
    pub fn control_drain_param_notices(
        &self,
        drain: &PluginReportDrain,
        project: &Project,
    ) -> Option<ParamNoticeDrainReport> {
        let (generation, endpoints, active) = self.control_drain_scope()?;
        self.with_control_dispatch(|dispatch| {
            drain.drain_param_notices(dispatch, &endpoints, generation, active, project)
        })
    }

    /// The attached surface's verified attach-time frame base — the
    /// base [`synvelis_player::FastControlWrite::position`] and
    /// automation ticks are stamped in (PC-C4-06). `None` before
    /// attach or when no processor is plugin-backed.
    #[must_use]
    pub fn control_frame_base(&self) -> Option<ruviform_media_core::TimeBase> {
        self.inner
            .borrow()
            .dispatch
            .as_ref()
            .and_then(RoutingControlDispatch::frame_base)
    }

    /// The most recent [`synvelis_player::FastControlBlock`] rendered
    /// — typed rejection detail behind a `Blocked` outcome
    /// (PC-C4-06). `None` before the first fast-control attempt or
    /// after a non-blocked outcome.
    #[must_use]
    pub fn control_last_block(&self) -> Option<String> {
        self.inner
            .borrow()
            .dispatch
            .as_ref()
            .and_then(|dispatch| dispatch.last_block())
            .map(ToString::to_string)
    }

    /// The control trace key currently tracked for `target`, cloned
    /// out of the surface. `None` means no target-linked trace evidence
    /// exists — never a fabricated key.
    #[must_use]
    pub fn control_trace_key(
        &self,
        target: ParameterTargetId,
    ) -> Option<synvelis_project::ControlTraceKey> {
        self.inner
            .borrow()
            .dispatch
            .as_ref()?
            .trace(target)
            .map(|trace| trace.key)
    }

    /// Scoped mutable access to the owned control surface — the
    /// composition root's seam for operations whose signatures name
    /// host-side types this crate does not depend on (the
    /// `drain_output_reports` host borrow closure, boundary-session
    /// staging). `f` runs with `&mut RoutingControlDispatch`; gather
    /// owned data inside `f` — references cannot escape the scope.
    /// Returns `None` when no surface is attached. Do not call engine
    /// lifecycle methods (`run`, `on_project_revision`, …) inside
    /// `f` — they re-borrow the same `RefCell` and would panic.
    pub fn with_control_dispatch<R>(
        &self,
        f: impl FnOnce(&mut RoutingControlDispatch) -> R,
    ) -> Option<R> {
        let mut inner = self.inner.borrow_mut();
        inner.dispatch.as_mut().map(f)
    }
}

/// Merges one block's per-node [`DispatchCycle`]s into a single
/// cycle — observations and receipts concatenate in node order.
/// Per-target "latest wins" already happened inside each node's
/// `observe_block` segment merge; across nodes a target is unique,
/// so concatenation loses nothing.
fn merge_observed_cycles(nodes: BTreeMap<ProcessorId, DispatchCycle>) -> DispatchCycle {
    let mut merged = DispatchCycle {
        observations: Vec::new(),
        receipts: Vec::new(),
        scheduled_control: Vec::new(),
    };
    for (_, cycle) in nodes {
        merged.observations.extend(cycle.observations);
        merged.receipts.extend(cycle.receipts);
        merged.scheduled_control.extend(cycle.scheduled_control);
    }
    merged
}

/// The RT-observed active generation as the control gates consume it:
/// `0` means "never observed" → `None` (always gated).
fn observed_active_generation(status: &SharedStatusSnapshot) -> Option<u64> {
    (status.active_generation != 0).then_some(status.active_generation)
}

impl<B: SessionRoutingBackend + ProbeTracePort> EnginePort for SessionRoutingEngine<B> {
    fn on_transport_stopped(&mut self) {
        self.inner.borrow_mut().bridge.on_transport_stopped();
    }

    fn on_project_revision(&mut self, project: &Project, revision: ProjectRevision) {
        rebuild(&mut self.inner.borrow_mut(), project, revision, None);
    }

    fn on_project_revision_for_owner(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        owner: &ProjectBaselineIdentity,
    ) {
        rebuild(&mut self.inner.borrow_mut(), project, revision, Some(owner));
    }

    fn preflight_frozen_history(
        &self,
        current: &Project,
        candidate: &Project,
    ) -> Result<(), synvelis_project::Error> {
        let inner = self.inner.borrow();
        verify_frozen_history_transition(
            current,
            candidate,
            &inner.config.media_root,
            &ruviform_exec::CancellationToken::new(),
        )
        .map_err(|error| synvelis_project::Error::IllegalTransition(error.to_string()))
    }

    fn graph_builds(&self) -> u64 {
        self.inner.borrow().graph_builds
    }

    fn last_built_revision(&self) -> ProjectRevision {
        self.inner.borrow().last_built_revision
    }
}

/// Shared sole-processor scope for stopped capture and split replacement.
fn validate_preset_project_scope(
    current: &Project,
    processor: ProcessorId,
) -> Result<(), PresetPublicationError> {
    if current.routing.processors.len() != 1
        || current.plugin_instances.instances.len() != 1
        || !current
            .routing
            .processors
            .get(&processor)
            .is_some_and(|target| {
                matches!(
                    &target.binding,
                    synvelis_project::ProcessorBinding::Resolved(_)
                )
            })
        || !current.smpte_smf_clips.is_empty()
        || !current.control.lanes.is_empty()
        || !current.control.sources.is_empty()
        || !current.control.assignments.is_empty()
        || current.clips.values().any(|clip| {
            !current.sources.contains_key(&clip.source_id)
                || !matches!(
                    &clip.playback.mapping,
                    synvelis_project::PlaybackMapping::Natural
                )
        })
    {
        return Err(PresetPublicationError::Boundary(
            "only one bound processor and static non-looping audio-only Project is supported",
        ));
    }
    Ok(())
}

/// Only a state reference change for the one currently bound processor
/// may use the first finite preset transaction. A later targeted graph
/// adoption must explicitly preserve all other runtime owners.
fn validate_preset_project_pair(
    current: &Project,
    revision: ProjectRevision,
    processor: ProcessorId,
    candidate: &Project,
    next_revision: ProjectRevision,
) -> Result<(), PresetPublicationError> {
    validate_preset_project_scope(current, processor)?;
    if revision.0.checked_add(1) != Some(next_revision.0) {
        return Err(PresetPublicationError::Boundary(
            "prospective Project revision is not the exact successor",
        ));
    }
    let prior = current.plugin_instances.instances.get(&processor).ok_or(
        PresetPublicationError::Boundary("prior stable instance missing"),
    )?;
    let after = candidate.plugin_instances.instances.get(&processor).ok_or(
        PresetPublicationError::Boundary("candidate stable instance missing"),
    )?;
    if after.authored_state.is_none() || after.authored_state == prior.authored_state {
        return Err(PresetPublicationError::Boundary(
            "distinct candidate state reference required",
        ));
    }
    let mut normalized = candidate.clone();
    normalized
        .plugin_instances
        .instances
        .get_mut(&processor)
        .ok_or(PresetPublicationError::Boundary(
            "candidate stable instance missing",
        ))?
        .authored_state
        .clone_from(&prior.authored_state);
    if &normalized != current {
        return Err(PresetPublicationError::Boundary(
            "prospective Project differs outside the target state reference",
        ));
    }
    Ok(())
}

/// One revision notification: plan → prepare clips → engine
/// prepare → publish. Every failure path is evidence, never a panic
/// and never a session error — the project commit already succeeded.
fn rebuild<B: SessionRoutingBackend + ProbeTracePort>(
    inner: &mut Inner<B>,
    project: &Project,
    revision: ProjectRevision,
    owner: Option<&ProjectBaselineIdentity>,
) {
    inner.graph_builds += 1;
    inner.last_built_revision = revision;
    inner.last_prepare_error = None;
    inner.smpte_evidence = crate::smpte_delivery::not_reconciled(project);

    // The MIDI evidence belongs to this attempted revision, even if a
    // frozen-source check prevents any audio graph preparation.
    inner.midi_evidence = compile_midi_clip_evidence(project, &inner.config.engine);
    let media_root = inner.config.media_root.clone();
    let Some(mut frozen) = prepare_frozen_inputs(inner, project) else {
        return;
    };
    let frozen_formats: BTreeMap<_, _> = frozen
        .iter()
        .map(|(&source, ready)| (source, ready.canonical()))
        .collect();

    // Per-build canonical probe cache: `canonical_of` may be consulted
    // repeatedly for the same source within one build (multiple clips
    // or comp bindings), and the cache is fresh per notification so a
    // rebuilt project always sees current media state.
    let cache: RefCell<BTreeMap<SourceId, Option<AudioFormat>>> = RefCell::new(BTreeMap::new());
    let canonical_of = |source_id: SourceId| -> Option<AudioFormat> {
        let mut cache = cache.borrow_mut();
        *cache.entry(source_id).or_insert_with(|| {
            frozen_formats
                .get(&source_id)
                .copied()
                .or_else(|| resolver::canonical_format(project, source_id, &media_root).ok())
        })
    };
    let canonical_of: &dyn Fn(SourceId) -> Option<AudioFormat> = &canonical_of;

    let (plans, _skipped) = plan_playbacks(project, canonical_of, &inner.config.engine);

    // Track the consulted canonical format set: the build key's
    // `source_format_generation` pins "the format generation this
    // build consumed" — a change in the consulted map bumps it.
    let consulted: BTreeMap<SourceId, AudioFormat> = cache
        .borrow()
        .iter()
        .filter_map(|(source_id, format)| format.map(|format| (*source_id, format)))
        .collect();
    if consulted != inner.source_formats {
        inner.source_formats = consulted;
        inner.source_format_generation += 1;
    }

    // One PreparedClip per playback plan, in plan order — the same
    // order `lower_semantic` produces inside `prepare`.
    let mut clips: Vec<PreparedClip> = Vec::with_capacity(plans.len());
    for plan in &plans {
        let prepared = if matches!(plan.content, NodeContent::FrozenTrack(_)) {
            frozen
                .remove(&plan.source_id)
                .ok_or(synvelis_player::error::ResolveError::UnresolvedSource {
                    source_id: plan.source_id,
                })
                .and_then(|ready| resolver::prepare_frozen_clip(ready, &inner.config.prefetch))
        } else {
            resolver::prepare(project, plan.source_id, &media_root, &inner.config.prefetch)
        };
        match prepared {
            Ok(prepared) => clips.push(prepared),
            Err(error) => {
                inner.last_prepare_error = Some(SessionEngineError::ClipResolve {
                    source_id: plan.source_id,
                    error: error.to_string(),
                });
                return;
            }
        }
    }

    let request = RoutingCompileRequest {
        request_id: RoutingBuildRequestId(inner.next_request_id),
        expected_project_revision: revision,
        mode: inner.config.mode,
        resource_budget: inner.config.budget,
        runtime_instance: inner.config.runtime_instance,
        device_clock_epoch: inner.config.device_clock_epoch,
    };
    inner.next_request_id += 1;

    let deps = RoutingDeps {
        canonical_of,
        clips,
        inputs: inner.inputs.clone(),
        engine_config_generation: inner.config.engine_config_generation,
        source_format_generation: inner.source_format_generation,
    };

    inner.refresh_preset_owner();
    match inner.bridge.prepare(&request, project, revision, deps) {
        Ok(RoutingPrepare::Built(prepared)) => {
            // Publish failures are already recorded on the engine's
            // activation receipt — last-good stays live either way.
            if inner.bridge.publish(*prepared, project, revision).is_ok() {
                inner.published_baseline = owner.cloned().map(|owner| (owner, revision));
            }
            sync_control_dispatch(inner, project);
            // A publish mints a new control-surface generation:
            // observation cycles buffered under the previous surface
            // are stale-generation evidence — drop them rather than
            // feeding pre-swap plugin reports as current.
            inner.pending_observe_cycles.clear();
        }
        // NoRebuild equivalence leaves the live plan untouched, and
        // prepare faults are already recorded on the engine's
        // activation receipt — neither publishes nor mutates state.
        Ok(RoutingPrepare::Equivalent(_)) => {
            inner.published_baseline = owner.cloned().map(|owner| (owner, revision));
        }
        Err(_) => {}
    }

    // TIM-03 dynamic musical transport: the committed-revision path
    // reconciles the current project-owned tempo map/revision/PPQN even
    // when routing compilation was Equivalent or failed and no new
    // control generation was published. This is the authoritative sync;
    // MIDI staging below must not be the accidental trigger.
    if let Some(dispatch) = inner.dispatch.as_mut() {
        dispatch.sync_musical_transport(project);
    }

    // TIM-02 node delivery (synvelis#623): reconcile the compiled
    // clip events with whatever control surface is current — the
    // freshly-attached generation after a `Built` publish, or the
    // still-live surface on `Equivalent` (a clip-content edit that
    // leaves routing unchanged must still restage) and on failed
    // builds (gates fail closed onto last-good or to typed
    // `Failed`/`Unresolved` evidence, never a silent skip).
    stage_midi_delivery(inner, project, owner);
}

// Prepare each active frozen binding once, before inspecting any original
// clip. Use the exact same independently verified immutable reader for the
// active graph and do not fall back to original playback when it fails.
fn prepare_frozen_inputs<B>(
    inner: &mut Inner<B>,
    project: &Project,
) -> Option<BTreeMap<SourceId, FrozenPlaybackReady>> {
    inner.frozen_readiness.clear();
    let mut ready = BTreeMap::new();
    let cancel = ruviform_exec::CancellationToken::new();
    for (&track, binding) in &project.frozen_tracks {
        let source_id = binding.artifact_source;
        let result = prepare_frozen_playback(project, binding, &inner.config.media_root, &cancel)
            .and_then(|frozen| {
                let facts = frozen.facts();
                if facts.sample_rate != inner.config.engine.sample_rate
                    || facts.channels != inner.config.engine.channels
                {
                    return Err(synvelis_player::error::ResolveError::Corrupt {
                        detail: "frozen track geometry differs from engine".into(),
                    });
                }
                Ok(frozen)
            });
        match result {
            Ok(frozen) => {
                inner
                    .frozen_readiness
                    .insert(track, FrozenReadiness::Verified(frozen.evidence().clone()));
                ready.insert(source_id, frozen);
            }
            Err(error) => {
                let error = error.to_string();
                inner.frozen_readiness.insert(
                    track,
                    FrozenReadiness::Unavailable {
                        source_id,
                        error: error.clone(),
                    },
                );
                if inner.last_prepare_error.is_none() {
                    inner.last_prepare_error =
                        Some(SessionEngineError::ClipResolve { source_id, error });
                }
            }
        }
    }
    inner.last_prepare_error.is_none().then_some(ready)
}

/// TIM-02 clip→MIDI pipeline (synvelis#126): each planned MIDI clip
/// becomes a single-region [`MidiCompSelection`] compiled by the
/// project-layer oracle and lowered to engine-frame wire events.
/// Per-clip selections keep region identity (the clip id) and
/// isolate rejections — one malformed clip never sinks the others.
/// Compile failures land as typed evidence, never a panic — the
/// project commit already succeeded.
fn compile_midi_clip_evidence(project: &Project, engine: &EngineConfig) -> Vec<MidiClipEvidence> {
    let (plans, _skipped) = plan_midi_clips(project, engine);
    let mapping = TickTimeMapping::new(&project.tempo_map).ok();
    let frame_base = TimeBase::sample_rate(engine.sample_rate);
    let mut evidence = Vec::with_capacity(plans.len());
    for plan in plans {
        let clip_id = plan.clip_id;
        let source_id = plan.region.source_id;
        let selection = MidiCompSelection {
            regions: vec![plan.region],
        };
        // Controller chase input: the source's persisted SMF
        // provenance when one exists, else an empty lane (defaults
        // chase — CC→0, pitch bend→center).
        let lanes = MidiControllerLanes {
            lanes: project
                .smf_documents
                .get(&source_id)
                .map_or_default(|document| {
                    vec![MidiControllerLane {
                        source_id,
                        events: document.controller_events(),
                    }]
                }),
        };
        let compiled = compile_midi_comp(project, &selection, &lanes)
            .map_err(|error| error.to_string())
            .and_then(|playback_plan| {
                let (Some(mapping), Ok(frame_base)) = (mapping.as_ref(), frame_base.as_ref())
                else {
                    return Err("tempo map or frame base unresolvable".to_string());
                };
                compile_midi_events_for_clip(
                    project,
                    clip_id,
                    &playback_plan,
                    mapping,
                    *frame_base,
                    0,
                )
                .map_err(|error| error.to_string())
            });
        let (events, error) = match compiled {
            Ok(events) => (events, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let delivery = if error.is_some() {
            MidiClipDelivery::NotCompiled
        } else {
            MidiClipDelivery::Unresolved
        };
        evidence.push(MidiClipEvidence {
            clip_id,
            source_id,
            events,
            error,
            delivery,
        });
    }
    evidence
}

/// TIM-02 clip→node delivery (synvelis#623): reconcile the compiled
/// clip events with the attached control surface — each clip's
/// events route to its track strip's chain-head instrument node
/// ([`instrument_node_for_clip`]), clips resolving to the same node
/// merge into one staged set (sequential per-clip installs would be
/// last-writer-wins and silently drop earlier clips), and the
/// per-clip outcome lands back on the evidence. Clips the routing
/// model cannot resolve stay `Unresolved`; clips the surface cannot
/// stage land `Failed` — never a silent skip.
fn stage_midi_delivery<B>(
    inner: &mut Inner<B>,
    project: &Project,
    owner: Option<&ProjectBaselineIdentity>,
) {
    let mut per_node: BTreeMap<ProcessorId, Vec<(i64, MidiEvent)>> = BTreeMap::new();
    let mut resolved: Vec<Option<ProcessorId>> = Vec::with_capacity(inner.midi_evidence.len());
    for evidence in &inner.midi_evidence {
        let processor = if evidence.error.is_some() {
            None
        } else {
            instrument_node_for_clip(project, evidence.clip_id)
        };
        if let Some(processor) = processor {
            per_node
                .entry(processor)
                .or_default()
                .extend(evidence.events.iter().copied());
        }
        resolved.push(processor);
    }
    let smpte = crate::smpte_delivery::prepare(
        project,
        inner.config.engine.sample_rate,
        inner.smpte_bundle.as_ref(),
        owner,
        &mut per_node,
    );
    let report = inner
        .dispatch
        .as_mut()
        .map(|dispatch| dispatch.sync_midi_plans(project, &per_node));
    inner.smpte_evidence = smpte.finish(report.as_ref());
    for (evidence, processor) in inner.midi_evidence.iter_mut().zip(resolved) {
        if evidence.error.is_some() {
            continue; // delivery stays `NotCompiled`
        }
        evidence.delivery = match processor {
            None => MidiClipDelivery::Unresolved,
            Some(processor) => match &report {
                Some(report)
                    if report.staged.contains(&processor)
                        || report.cleared.contains(&processor) =>
                {
                    // A resolved clip whose compiled event set is
                    // empty reconciles through the clear path —
                    // the node accepted it, the content was empty.
                    MidiClipDelivery::Staged(processor)
                }
                Some(report) => MidiClipDelivery::Failed {
                    processor,
                    error: report
                        .errors
                        .iter()
                        .find(|(id, _)| *id == processor)
                        .map_or_else(
                            || "processor has no control node".into(),
                            |(_, error)| error.clone(),
                        ),
                },
                None => MidiClipDelivery::Failed {
                    processor,
                    error: "no control surface attached".into(),
                },
            },
        };
    }
}

/// PC-C4-04: reconcile the owned [`RoutingControlDispatch`] with the
/// live published generation — attach on first publish, `sync` on
/// every later one (same-generation catalog/plan refresh or a
/// generation swap that vends fresh one-shot controls). Catalogs are
/// read live from the shared vend cell so binds always see the latest
/// host-vended evidence. Attach/sync failures are recorded evidence
/// (`last_control_error`), never panics — the live plan is untouched
/// either way, and a stale surface fails closed at the generation
/// gates.
fn sync_control_dispatch<B: SessionRoutingBackend>(inner: &mut Inner<B>, project: &Project) {
    let Some(generation) = inner
        .bridge
        .source_map()
        .map(|source_map| source_map.generation)
    else {
        return;
    };
    let catalogs = inner
        .param_catalog
        .as_ref()
        .map_or_default(|cell| cell.borrow().clone());
    let engine = inner.bridge.control_plane();
    let result = match inner.dispatch.as_mut() {
        Some(dispatch) => dispatch
            .sync(engine, generation, project, &catalogs)
            .map(|_| None),
        None => RoutingControlDispatch::attach(engine, generation, project, &catalogs).map(Some),
    };
    match result {
        Ok(attached) => {
            if let Some(dispatch) = attached {
                inner.dispatch = Some(dispatch);
            }
            inner.last_control_error = None;
        }
        Err(error) => {
            inner.last_control_error = Some(error.to_string());
        }
    }
}

#[cfg(test)]
pub(crate) mod preset_publication_tests {
    use super::*;
    use synvelis_project::plugin_state::InMemoryPluginStateStore;
    use synvelis_project::preset_state::{
        PluginPresetStateRef, Vst3PresetStateLayout, Vst3PresetStateTarget,
    };
    use synvelis_project::{
        Command, ContentDigest, CounterIdGenerator, PluginRef, ProcessorBinding, ProjectController,
        ProjectId, ProjectOp,
    };

    fn pair() -> (Project, Project, ProjectRevision, ProcessorId) {
        let mut controller = ProjectController::new(
            Project::new(ProjectId::new(71), "preset boundary"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let master = controller.live().routing.buses[&controller.live().routing.master].strip;
        let plugin = PluginRef {
            descriptor: "fixture".into(),
            version: "1".into(),
            capability_revision: 1,
        };
        let revision = controller
            .apply(Command {
                expected_revision: controller.live_revision(),
                op: ProjectOp::InsertProcessor {
                    strip_id: master,
                    index: 0,
                    name: "preset".into(),
                    binding: ProcessorBinding::Resolved(plugin.clone()),
                    sidechain_input: false,
                },
            })
            .unwrap();
        let current = controller.live().clone();
        let (&processor, owner) = current.plugin_instances.instances.iter().next().unwrap();
        let mut store = InMemoryPluginStateStore::new();
        let state = PluginPresetStateRef::stage(
            &mut store,
            Vst3PresetStateTarget {
                project_id: current.project_id,
                processor,
                instance: owner.id,
                plugin,
                artifact_digest: ContentDigest::sha256(b"isolated artifact"),
                class_id: [7; 16],
                layout: Vst3PresetStateLayout::Single,
            },
            b"opaque candidate state",
        )
        .unwrap();
        let mut candidate = current.clone();
        candidate
            .plugin_instances
            .instances
            .get_mut(&processor)
            .unwrap()
            .authored_state = Some(state);
        (current, candidate, revision, processor)
    }

    #[test]
    fn preset_publication_accepts_only_the_expected_state_image_and_revision() {
        let (current, candidate, revision, processor) = pair();
        let next_revision = ProjectRevision(revision.0 + 1);
        assert!(
            validate_preset_project_pair(&current, revision, processor, &candidate, next_revision)
                .is_ok()
        );

        let mut unrelated = candidate.clone();
        unrelated.name.push_str(" unwanted");
        assert!(
            validate_preset_project_pair(&current, revision, processor, &unrelated, next_revision)
                .is_err()
        );
        assert!(
            validate_preset_project_pair(&current, revision, processor, &current, next_revision)
                .is_err()
        );
        assert!(
            validate_preset_project_pair(&current, revision, processor, &candidate, revision)
                .is_err()
        );
    }
}

#[path = "engine/targeted_preset.rs"]
mod targeted_preset;

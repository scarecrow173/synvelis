//! `syn.view.*` / `syn.control.*` / `syn.viz.*` — the SV-GUI-02 op
//! surface that wires [`ControlsUi`]/[`VizUi`] to the frontend over
//! `rvf.ipc.v1`.
//!
//! Op results are minimal acks — receipts, projections, viz frames,
//! and view lifecycle pushes are `notify` events on
//! [`SynvelisApp::event_outbox`], routed by `data.channel` on the
//! frontend. The outbox is a shared `Rc<RefCell<VecDeque<Event>>>`
//! (single-threaded app) drained by the webview host loop and by
//! headless drivers identically.

#[path = "audio_branch_surface.rs"]
pub(crate) mod audio_branch_surface;
#[path = "native_smf_branch_surface.rs"]
pub(crate) mod native_smf_branch_surface;
mod recording_reservation;

use std::cell::{Cell, Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use ruviform_audio_plugin_bridge::{DispatchStage, ParamValueObservation};
use ruviform_media_core::{
    EngineFrame, LoopOccurrence, MediaTime, MediaTimestamp, PlanGeneration, SpanContext,
    TempoMapRevision, TimeBase, TransportGeneration, TransportSpan, TransportStatus,
};
use ruviform_plugin_core::{ParamValue, ParamWriteMeans};
use ruviform_plugin_host::{
    AttachMode, EditorOpError, EditorSessionError, EditorSessionEvent, EditorSessionState,
    EditorSize, PluginEditorSessions,
};
use ruviform_ui::dock::{
    DockEvent, DockTarget, MoveToken, ViewInstanceId, WindowCloseDisposition, WindowGeometry,
};
use ruviform_ui::driver::WindowSpec;
use ruviform_ui::event::HostEvent;
use ruviform_ui::ipc::{ErrorBody, Event, codes};
use ruviform_ui::native_slot::{LogicalRect, SlotGeometry, SurfaceSlotId};
use ruviform_ui::view::{MAX_METER_BINS, MAX_WAVEFORM_BINS, MeterBin, WaveformBin};
use ruviform_ui::window::WindowId;
use serde_json::{Value, json};

use synvelis_player::{
    DispatchCycle, FastControlBlockKind, FastControlDiscardReason, FastControlOutcome,
    FastControlWrite, HostParamDelivery, LatencyBasis, LatencyComponent, LatencyQuality,
    LatencyReport, LowLatencyReadiness, ParamNoticeDrainReport, ReportDrainReport,
    StablePluginInstanceId, SurfaceReport, TickReport, binding_evidence,
};
use synvelis_project::probe::{
    AcousticObservation, ClockContextRef, ProbeAlignCondition, ProbeComparisonBasis,
    ProbeComparisonGap, ProbeComparisonProvenance, ProbeComparisonQuality, ProbeComparisonRequest,
    ProbeIncomparableReason,
};
use synvelis_project::variant::{CompareError, RuntimePublishState, SessionOptions};
use synvelis_project::vcs::{RevisionSelector, VcsCancel};
use synvelis_project::{
    BranchId, BusId, ClipId, ClockEpochId, ControlEntityRef, ControlTraceKey, ExplicitChannelMap,
    LaneId, ModulationAssignmentId, MusicalTick, ParameterTargetId, Polarity, PpqnConversionPolicy,
    ProbeCaptureSegment, ProbeMode, ProbeObservation, ProbePortError, ProbeStatusReceipt,
    ProbeSubscriptionKey, ProbeTracePort, ProcessorId, Project, ProjectOp, ProjectPpqn,
    ProjectRevision, ProjectStore, RelationDirection, RoutingConnectionId, SemanticPortId,
    SemanticProbePoint, SendId, StripId, SubscriptionKind, TakeId, TickTimeMapping, TraceSlot,
    TrackId, VariantSetId, is_issuable_raw, monitoring_data,
};
use synvelis_recording::{
    ArmState, CaptureTarget, ChannelMap, HardwareDirectMonitor, HardwareDirectState, MonitorState,
    RecordingOp, SynvelisOp,
};
use synvelis_workspace::VizSourceId;
use synvelis_workspace::controls_ui::{
    CommandIntent, ControlsUi, DispatchContext, GestureCancelReason, ParamProjection,
    TRANSPORT_POSITION_TARGET, TRANSPORT_TARGET,
};
use synvelis_workspace::ppqn_ui::ppqn_policy_wire_decode;
use synvelis_workspace::script_editor::AnalyzerError;
use synvelis_workspace::state::{PpqnUi, PpqnUiError};
use synvelis_workspace::variant_diff::{
    ACTION_VARIANT_DIFF_ADOPT, AuxLayerEvidence, BranchPin, CapabilityEvidence, EvidenceState,
    SemanticEvidence, VariantDiffBranchObservations, VariantDiffDispatchError, VariantDiffEngine,
    VariantDiffInput, VariantDiffIntent, VariantDiffLayers, VariantDiffReason, VariantDiffReject,
    VariantDiffTarget, VariantDiffViewAction, VariantDiffViewState, apply_variant_diff_action,
    apply_variant_diff_view_local, decode_variant_diff_action, project_variant_diff,
    variant_diff_authority, variant_diff_context, variant_diff_spec,
};
use synvelis_workspace::viz_ui::{
    ManualMeter, ManualSpectrum, MemoryWaveform, MeterChannel, MeterPort, SpectrumPort, VizStatus,
    VizUi, VizViewEvent, WaveformAxis, WaveformPort, WaveformView, meter_master_target,
    waveform_clip_target,
};
use synvelis_workspace::{
    ArrangementRow, AutomationCatalog, AutomationUiError, CancelReason, ControlDeliveryBlockKind,
    ControlDeliveryState, ControlDeliveryStatus, ControlEdgeOutcome, ControlEdgePreview,
    ControlRelationInspectionFocus, EditingSelection, EndpointRequest, FollowSource,
    InspectionMode, LinkGroupId, PinSide, ProbeDrainReport, ProbePrincipal, ProbeTraceError,
    ProjectSession, RebasePreview, RecordingAction, RecordingDisplayState, RecordingOutcome,
    RecordingProvenance, RecordingStatusView, RelationView, RoutingGestureFixation,
    RoutingGestureOutcome, RoutingGesturePreview, RoutingPortAssessment, ScriptEditorDocument,
    ScriptEditorViewAction, ScriptEditorViewState, SemanticTarget, SignalFlowEdgeRole,
    SignalFlowEntityRef, SignalFlowInspectionFocus, SignalFlowScope, SignalFlowView,
    SignalFlowViewOptions, SignalFlowViewState, VcsDiffView, VcsEndpointView, VcsHistoryView,
    VcsSession, VcsUiError, VcsViewMode, ViewType, control_entity_parse, control_entity_tag,
    recording_status, relation_rows, signal_flow_graph, vcs_history_view, visual_fold,
    visual_move_node, visual_set_group, visual_set_link_focus, visual_set_pan, visual_set_scope,
    visual_set_zoom,
};

use crate::app::{LibraryImportBinding, SynvelisApp};
use crate::control_route::AppControlRoute;
use crate::monitoring::{MonitorSessionParams, MonitorTransportAction, MonitorUxState, TrackPatch};
use crate::plugin_dock::{
    NativeSlotProjection, NativeSlotProjectionQueue, PLUGIN_DOCK_SLOT_KEY, PluginDock,
    PluginDockError, PluginDockPlacement, PluginDockSnapshot, PluginEditorHost, session_state_mode,
    session_state_name,
};
use crate::recording::{
    RecorderError, RecorderStartParams, RecorderStreamParams, RecorderTapParams,
    commit_outcome_name, take_state_name,
};
use crate::screens::{
    DockViewInfo, InspectorRow, InspectorScreenState, MeterScreenState, MixerDeliveryRow,
    SignalFlowProbeRow, TransportScreenState, VizScreenState, WaveformScreenState, dock_view_info,
    main_view_id, main_view_instance, mixer_delivery_row_specs, mixer_gain_target,
    mixer_strip_targets, vcs_equality_str, vcs_freshness_reason, vcs_freshness_str, vcs_kind_str,
    vcs_mode_str, vcs_status_detail, vcs_status_str,
};
use crate::script_editor::{
    SCRIPT_EDITOR_TITLE, ScriptEditorCommand, decode_script_editor_command,
};

/// Outbox depth cap — receipts/projections are never silently
/// unbounded; on overflow the oldest entry drops and
/// [`SynvelisApp::ui_drops`] counts it.
const OUTBOX_CAP: usize = 4096;
/// `syn.control.targets` row cap.
const TARGET_CAP: usize = 256;
/// Total samples a `syn.viz.register_waveform` may allocate.
const MAX_WAVEFORM_SAMPLES: usize = 1_000_000;
/// Default waveform plot width when `plot_px` is omitted.
const DEFAULT_PLOT_PX: u32 = 1024;
/// Main-view waveform surface id — bound by [`SynvelisApp::
/// reconcile_viz_surfaces`] to the selected/first clip's canonical
/// `waveform:` source (synvelis#112 slice 4).
const WAVEFORM_SURFACE: &str = "main.waveform";
/// Main-view meter surface id — bound to `meter:master`.
const METER_SURFACE: &str = "main.meter";
/// Binding target used when no clip source resolves — a source id
/// with no registered port, so the surface reports `NoSource`
/// honestly instead of retaining a stale clip's data.
const WAVEFORM_UNBOUND_SOURCE: &str = "waveform:none";
/// Meter frame-history depth cap per surface — display projection
/// only; the newest frames are kept and the spec payload stays under
/// `MAX_METER_BINS` by construction.
const METER_HISTORY_CAP: usize = 256;

/// Shared notify outbox — `host.eval` drains this every tick.
pub type UiOutbox = Rc<RefCell<VecDeque<Event>>>;

/// Manually fed viz ports kept alive so `syn.viz.push_frame` /
/// `syn.viz.set_waveform_data` can drive them (test + boot fixture
/// path; real engine ports register on the same `VizUi` registry).
pub(crate) enum ManualPort {
    /// Manual meter port (push [`MeterFrame`]).
    Meter(Arc<ManualMeter>),
    /// Manual spectrum port (push [`SpectrumFrame`]).
    Spectrum(Arc<ManualSpectrum>),
}

/// Per-view registry entry — the app's view-side mirror of the
/// `ViewLink` attach/detach contract. `window` is `None` while the
/// view sits in the workspace's detached pool (dock-detached, or its
/// host window was destroyed under the `DetachViews` disposition) —
/// the entry stays so `syn.view.list` can distinguish attached from
/// pooled views.
pub(crate) struct ViewEntry {
    window: Option<String>,
}

/// In-flight dock move keyed by wire `view_id` — the op layer owns
/// the `MoveToken`; it never crosses the wire.
pub(crate) enum DockMove {
    /// `begin_transfer` issued against an existing adopted window.
    Prepared {
        /// Two-phase move token (app-private).
        token: MoveToken,
        /// Declared destination window.
        target: WindowId,
    },
    /// New-window saga: a window-creation request is in flight and
    /// the destination is not committed yet. `window` records the
    /// destination once the saga's UI-first attach lands — the only
    /// attach `syn.view.attach` permits while awaiting.
    AwaitingWindow {
        /// Window title requested for the driver spec — surfaced in
        /// `syn.window.list` pending moves for observability.
        title: String,
        /// Destination once the exception attach names it.
        window: Option<WindowId>,
    },
}

/// A driver-window creation request pushed by
/// `syn.window.dock_prepare_new_window` — the app→shell direction of
/// the new-window dock saga, shared through the same
/// `Rc<RefCell>` pattern as [`UiOutbox`]/`clock`/`quit`.
pub struct WindowRequest {
    /// Wire view id the move belongs to (`"view-{n}"`).
    pub view_id: String,
    /// Correlation id echoed in the op result.
    pub request_id: u64,
    /// Driver spec the shell creates — built app-side so the shell
    /// never invents product window parameters.
    pub spec: WindowSpec,
    /// Subscription targets the saga's exception `syn.view.attach`
    /// issues — resolved app-side at prepare time so the shell never
    /// re-derives dock metadata (registry-adopted views like VCS
    /// History carry theirs in the workspace descriptor, invisible
    /// to the shell).
    pub targets: Vec<String>,
}

/// SV-GUI-02 additions to [`SynvelisApp`] state — kept in one struct so
/// `app.rs` stays the composition shape.
pub struct UiOpsState {
    /// Controls gateway (receipts/projections/gesture lifecycle).
    pub(crate) controls: ControlsUi,
    /// Viz surface owner (bounded queries/frames/events).
    pub(crate) viz: VizUi,
    /// Shared notify outbox.
    pub(crate) outbox: UiOutbox,
    /// Attached views (`view_id` → window) — app-side registry.
    pub(crate) views: HashMap<String, ViewEntry>,
    /// Live control subscriptions `(view, target)` — the bounded set
    /// of bindings whose rows are pushed after each pump.
    pub(crate) subscriptions: HashSet<(String, String)>,
    /// Last pushed meter/spectrum frame sequence per `(view, surface)`
    /// — latest-wins push dedup.
    pub(crate) frame_seq: HashMap<(String, String), u64>,
    /// Bound viz surfaces `(view, surface)` — app-side registry for
    /// frame pushes (the `VizUi` surface map is its private state).
    pub(crate) surfaces: HashSet<(String, String)>,
    /// Meter level history per `(view, surface)` — the bounded
    /// frame-level record the `Meter` spec payload bins from
    /// (synvelis#112 slice 4). Display projection only: dropped on
    /// view detach/close and on surface rebind, never project state.
    pub(crate) meter_levels: HashMap<(String, String), VecDeque<Vec<MeterChannel>>>,
    /// Manually driven viz ports by source id.
    pub(crate) manual_ports: HashMap<String, ManualPort>,
    /// UI clock (ms) — shared cell so the driver-side shell can
    /// advance it per `Tick` while the app is sealed inside
    /// `UiRuntime`; deterministic, never wall-clock. [`SynvelisApp::
    /// set_ui_now`] and headless drivers write the same cell, and
    /// `ui_pump` re-syncs the gateway clock from it.
    pub(crate) clock: Rc<Cell<u64>>,
    /// Outbox drop counter (overflow evidence, reported in app info).
    pub(crate) ui_drops: u64,
    /// Notify sequence shared with `app_state_notify` — owned by app.
    pub(crate) notify_seq: u64,
    /// In-flight dock moves keyed by wire `view_id`.
    pub(crate) dock_moves: HashMap<String, DockMove>,
    /// Pending app→shell window-creation requests (dock new-window
    /// saga) — drained by `NativeShell`.
    pub(crate) window_requests: Rc<RefCell<VecDeque<WindowRequest>>>,
    /// Monotonic id for `dock_prepare_new_window` requests.
    pub(crate) window_request_seq: u64,
    /// Latest `syn.control.fast_control` outcome per parameter target,
    /// pinned to the surface/source-map generations it was issued for.
    /// Display evidence only — never applied truth — and removed when
    /// those generation pins no longer match the live routing surface.
    pub(crate) control_delivery_writes: BTreeMap<ParameterTargetId, ControlDeliveryWriteEvidence>,
    /// Last `ControlSession::probe_drain` report — session-scoped
    /// evidence surfaced by `syn.probe.state` (SF-04 slice 4).
    pub(crate) last_probe_drain: ProbeDrainReport,
    /// Last `RoutingControlDispatch::tick` report driven by
    /// [`SynvelisApp::ui_pump`] — control-cycle evidence (PC-C4-04).
    /// `None` when no routing engine or control surface is attached.
    pub(crate) last_control_tick: Option<TickReport>,
    /// Latest `RoutingControlDispatch::drain_output_reports` report
    /// recorded through [`SynvelisApp::note_control_drain`] — the
    /// composition-registered
    /// [`PluginReportDrain`](synvelis_player::PluginReportDrain)
    /// drives one pass per `ui_pump`/`drain_control_reports` call and
    /// lands the typed counters here for `syn.control.status`
    /// exposure (PC-C4 drain slice, synvelis#101; the PC-C4-06 seam
    /// let the composition root record externally-driven passes).
    /// `attached: false` until the first recorded drain — never
    /// fabricated; reset on engine attach and project recreate.
    pub(crate) last_control_drain: ReportDrainReport,
    /// Latest `RoutingControlDispatch::drain_param_notices` report
    /// recorded through [`SynvelisApp::drain_control_param_notices`] —
    /// the notice leg's own pass evidence, recorded ahead of the
    /// control tick so a `RescanRequested` invalidates parameter
    /// authority before write dispatch (synvelis#122). `None` until
    /// the first pass runs; reset on engine attach and project
    /// recreate.
    pub(crate) last_control_notice_drain: Option<ParamNoticeDrainReport>,
    /// View-owned PPQN selection gesture (TIM-01 UI slice,
    /// synvelis#125) — the select → preview → confirm/cancel state
    /// machine ([`PpqnUi`]) the `ppqn_*` helpers and the
    /// `syn.project.*` ops drive. `RefCell` because the `&self`
    /// publish path (`publish_project_length`) re-syncs
    /// `observe_current` against the live project PPQN — the single
    /// point that keeps the read model honest across every mutation
    /// path (ops, undo/redo, project new/open, fixture-level session
    /// applies). Display state only: the mounted spec renders its
    /// pending preview, never gesture authority.
    pub(crate) ppqn_ui: RefCell<PpqnUi>,
    /// Difference Explorer surface state (synvelis#286 CB-09) — the
    /// CB-08/CB-10 dispatch engine plus each view's last compare
    /// evidence. Pin-scoped evidence only: authority is re-derived
    /// live on every projection so drift renders as `Stale`, never
    /// as silently reused rows.
    pub(crate) variant_diff: VariantDiffUi,
    /// The app-wide editor-session registry (SV-GPUI-02, synvelis#176)
    /// — the host-wide authority minting unique
    /// `PluginEditorSessionId`s and enforcing one live session per
    /// `PluginHandle` (`SessionBusy`) across every `PluginDock` panel.
    pub(crate) plugin_sessions: PluginEditorSessions,
    /// `PluginDock` panels keyed by `ViewInstanceId` (SV-GPUI-02
    /// headless slice, synvelis#176) — each owns the
    /// `StablePluginInstanceId` → `PluginEditorSessionId` →
    /// `SurfaceSlotId` → `ViewInstanceId` wiring for one dock view.
    /// Panels are created by `syn.plugin_dock.open`/`restore` and
    /// torn down by `syn.view.close`/window loss.
    pub(crate) plugin_docks: HashMap<ViewInstanceId, PluginDock>,
    /// Injected `PluginEditorHost` seam — every editor command
    /// borrows it per call. `None` (default) reports `unavailable`
    /// honestly: no adapter means no editor, never a faked one.
    pub(crate) plugin_editor_host: Option<Box<dyn PluginEditorHost>>,
    /// Injected shared slot/lease authority (synvelis#176 S2) — the
    /// one ledger every `PluginDock` panel is lent: slot declare/
    /// lease/release/validate/geometry/visibility/busy/event-drain
    /// all go through it, so a lease always validates against the
    /// authority that minted it. `None` (default) reports
    /// `unavailable` honestly: no authority means no native slot,
    /// never a panel-private ledger.
    pub(crate) native_slot_authority: Option<crate::plugin_dock::SharedNativeSlotAuthority>,
    /// Desired driver-side native-slot bind/unbind steps emitted by
    /// the panel lifecycle. This queue is projection plumbing only;
    /// the injected authority remains the single slot/lease ledger.
    pub(crate) native_slot_projections: NativeSlotProjectionQueue,
}

/// Fast-control write evidence kept for delivery display. This records
/// the typed outcome at the generation pins it was issued for; it is not
/// command lifecycle state and never becomes applied/observed truth.
pub(crate) struct ControlDeliveryWriteEvidence {
    /// Typed fast-control outcome returned by the routing dispatch.
    pub outcome: FastControlOutcome,
    /// Detailed typed block body when the outcome was blocked.
    pub block_detail: Option<String>,
    /// Published control-surface generation at issue time.
    pub surface_generation: u64,
    /// Source-map generation at issue time, when a source map exists.
    pub source_map_generation: Option<u64>,
    /// Project revision asserted by the write.
    pub project_revision: ProjectRevision,
}

/// One Difference Explorer view's last compare — the pins the
/// evidence was computed for plus the project revision asserted at
/// compare time.
#[derive(Clone)]
pub(crate) struct VariantDiffSession {
    /// Variant set under comparison.
    pub variant_set: VariantSetId,
    /// Left pin the evidence covers.
    pub left: BranchPin,
    /// Right pin the evidence covers.
    pub right: BranchPin,
    /// Project revision asserted when the compare ran.
    pub project_revision: ProjectRevision,
    /// The evaluated CB-08→CB-09 evidence bundle.
    pub layers: VariantDiffLayers,
}

/// Per-surface Difference Explorer state — the dispatch engine and
/// each view's last compare evidence. The engine's content root
/// tracks the session bundle: rebuilt on `project.new`/`open` so
/// candidate payloads and the runtime-publish journal resolve
/// against the live project, and stored evidence never crosses
/// projects.
pub(crate) struct VariantDiffUi {
    /// Bundle root the engine's ports were built for.
    root: Option<PathBuf>,
    /// CB-08 orchestrator + gateway simulate/execute facade.
    engine: VariantDiffEngine,
    /// Per-view last compare evidence, keyed by `ViewInstanceId`.
    sessions: HashMap<ViewInstanceId, VariantDiffSession>,
    /// Last runtime-publish observation per branch, recorded from
    /// adopt receipts — the honest source for `RtActive`/`RtPending`/
    /// `RtFailed` labels; absent entries report `NotRequested`, never
    /// a fabricated `Published`.
    publish: BTreeMap<BranchId, RuntimePublishState>,
}

impl VariantDiffUi {
    fn new() -> Self {
        Self {
            root: None,
            engine: VariantDiffEngine::new(None),
            sessions: HashMap::new(),
            publish: BTreeMap::new(),
        }
    }
}

impl UiOpsState {
    /// Fresh state with contract-default timeouts.
    #[must_use]
    pub fn new() -> Self {
        Self {
            controls: ControlsUi::new(),
            viz: VizUi::new(),
            outbox: Rc::new(RefCell::new(VecDeque::new())),
            views: HashMap::new(),
            subscriptions: HashSet::new(),
            frame_seq: HashMap::new(),
            surfaces: HashSet::new(),
            meter_levels: HashMap::new(),
            manual_ports: HashMap::new(),
            clock: Rc::new(Cell::new(0)),
            ui_drops: 0,
            notify_seq: 0,
            dock_moves: HashMap::new(),
            window_requests: Rc::new(RefCell::new(VecDeque::new())),
            window_request_seq: 0,
            last_probe_drain: ProbeDrainReport::default(),
            control_delivery_writes: BTreeMap::new(),
            last_control_tick: None,
            last_control_drain: ReportDrainReport::default(),
            last_control_notice_drain: None,
            ppqn_ui: RefCell::new(PpqnUi::new(ProjectPpqn::default().0)),
            variant_diff: VariantDiffUi::new(),
            plugin_sessions: PluginEditorSessions::new(),
            plugin_docks: HashMap::new(),
            plugin_editor_host: None,
            native_slot_authority: None,
            native_slot_projections: Rc::new(RefCell::new(VecDeque::new())),
        }
    }
}

impl Default for UiOpsState {
    fn default() -> Self {
        Self::new()
    }
}

impl UiOpsState {
    /// Drops all Difference Explorer engine/session/publish state —
    /// invoked when the session bundle is replaced
    /// (`project.new`/`open`/`reload`) so stored evidence and runtime
    /// observations can never surface under a different project.
    pub(crate) fn reset_variant_diff(&mut self) {
        self.variant_diff = VariantDiffUi::new();
    }
}

fn invalid(msg: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, msg.into())
}

fn internal(msg: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::SERVICE_ERROR, msg.into())
}

fn str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, ErrorBody> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(format!("params.{key} (string) required")))
}

fn u64_param(params: &Value, key: &str) -> Result<u64, ErrorBody> {
    params
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| invalid(format!("params.{key} (u64) required")))
}

fn u32_param(params: &Value, key: &str) -> Result<u32, ErrorBody> {
    u32::try_from(u64_param(params, key)?).map_err(|_| invalid(format!("params.{key} exceeds u32")))
}

fn usize_param(params: &Value, key: &str) -> Result<usize, ErrorBody> {
    usize::try_from(u64_param(params, key)?)
        .map_err(|_| invalid(format!("params.{key} exceeds usize")))
}

fn f64_param(params: &Value, key: &str) -> Result<f64, ErrorBody> {
    params
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| invalid(format!("params.{key} (number) required")))
}

fn json_param<T: serde::de::DeserializeOwned>(params: &Value, key: &str) -> Result<T, ErrorBody> {
    params
        .get(key)
        .cloned()
        .ok_or_else(|| invalid(format!("params.{key} required")))
        .and_then(|v| serde_json::from_value(v).map_err(|e| invalid(format!("params.{key}: {e}"))))
}

fn viz_err(e: &synvelis_workspace::VizError) -> ErrorBody {
    internal(format!("viz: {e}"))
}

/// [`ErrorBody`] for a [`VariantDiffReject`] — the typed reason
/// rides `details.reason` so drivers branch on the contract, never
/// on prose.
fn variant_diff_reject_err(reject: VariantDiffReject) -> ErrorBody {
    let reason = match reject {
        VariantDiffReject::ImplicitTarget => "implicit-target",
        VariantDiffReject::StaleRevision => "stale-revision",
        VariantDiffReject::UnknownBranch => "unknown-branch",
        VariantDiffReject::StaleContext => "stale-context",
        VariantDiffReject::UnsupportedDomain => "unsupported-domain",
        VariantDiffReject::CapabilityUnavailable => "capability-unavailable",
        VariantDiffReject::AlreadyAdopted => "already-adopted",
        VariantDiffReject::SameBranch => "same-branch",
        VariantDiffReject::Malformed => "malformed",
        _ => "reject",
    };
    let mut body = invalid(format!("variant-diff reject: {reject:?}"));
    body.details = Some(json!({ "reason": reason }));
    body
}

/// [`ErrorBody`] for a CB-08 [`CompareError`] — orchestrator contract
/// failures (unknown/stale pins, scope mismatch, invalid policy) are
/// param-domain; capture/diff/store faults are service errors. The
/// typed reason rides `details.reason`.
fn variant_diff_compare_err(error: &CompareError) -> ErrorBody {
    let (reason, service) = match error {
        CompareError::UnknownSet { .. } => ("unknown-set", false),
        CompareError::UnknownBranch { .. } => ("unknown-branch", false),
        CompareError::ScopeMismatch { .. } => ("scope-mismatch", false),
        CompareError::StaleRevision { .. } => ("stale-revision", false),
        CompareError::StaleScope { .. } => ("stale-scope", false),
        CompareError::InvalidPolicy { .. } => ("invalid-policy", false),
        CompareError::Resolve(_) => ("resolve-error", true),
        CompareError::Snapshot(_) => ("snapshot-error", true),
        CompareError::Diff(_) => ("diff-error", true),
        CompareError::Project(_) => ("project-error", true),
    };
    let mut body = if service {
        internal(format!("variant-diff compare: {error}"))
    } else {
        invalid(format!("variant-diff compare: {error}"))
    };
    body.details = Some(json!({ "reason": reason }));
    body
}

/// [`ErrorBody`] for a [`VariantDiffDispatchError`] — reject codes
/// are param-domain, engine/commit failures are service errors; the
/// facade's typed detail reason rides `details.reason`.
fn variant_diff_dispatch_err(error: &VariantDiffDispatchError) -> ErrorBody {
    let body = match error {
        VariantDiffDispatchError::Reject(_) => invalid(error.to_string()),
        _ => internal(error.to_string()),
    };
    let mut body = body;
    body.details = Some(json!({ "reason": error.detail_reason() }));
    body
}

/// Honest capability split for the app-wired explorer: edit/adopt is
/// available (the CAS adopt path exists for every merged domain);
/// a missing observation is not evidence that a plugin is missing.
/// Without the plugin probe, neither exact audio nor a missing plugin
/// may be claimed (CB-UI-RCP-01).
fn variant_diff_capabilities() -> CapabilityEvidence {
    CapabilityEvidence {
        editability: EvidenceState::Available,
        exact_audition: EvidenceState::Unknown {
            reason: VariantDiffReason::EvidenceUnknown,
        },
        reasons: vec![VariantDiffReason::EvidenceUnknown],
    }
}

/// The four [`ViewType`]s the AUTX-07 automation surfaces adopt —
/// `syn.autx.visual` opens them by surface name and both autx ops
/// refuse every other kind so a stray `view_id` cannot mutate
/// non-automation state.
const AUTX_VIEW_KINDS: &[ViewType] = &[
    ViewType::ActionPalette,
    ViewType::MacroBrowser,
    ViewType::WorkflowEditor,
    ViewType::RunMonitor,
];

/// `surface` name → (view kind, window title) for
/// `syn.autx.visual{action:"open"}`.
fn autx_surface(surface: &str) -> Option<(ViewType, &'static str)> {
    Some(match surface {
        "action-palette" => (ViewType::ActionPalette, "Action Palette"),
        "macro-browser" => (ViewType::MacroBrowser, "Macro Browser"),
        "workflow-editor" => (ViewType::WorkflowEditor, "Workflow Editor"),
        "run-monitor" => (ViewType::RunMonitor, "Run Monitor"),
        _ => return None,
    })
}

/// [`AutomationUiError`] → wire [`ErrorBody`]. Request-shape and
/// resolution failures are caller-fixable params; availability,
/// staleness, and not-executable verdicts are authority-state
/// refusals — the distinction stays visible in `code` so a surface
/// can tell "fix the request" from "the catalog says no".
fn autx_err(e: &AutomationUiError) -> ErrorBody {
    match e {
        AutomationUiError::InvalidRequest { .. }
        | AutomationUiError::UnknownCapability { .. }
        | AutomationUiError::TargetMismatch { .. } => invalid(e.to_string()),
        AutomationUiError::NotExecutable { .. } | AutomationUiError::Stale { .. } => {
            ErrorBody::new(codes::UNAVAILABLE, e.to_string())
        }
    }
}

/// `syn.probe.state` trace-row cap — projections stay bounded like
/// every other UI-facing listing.
const PROBE_TRACE_CAP: usize = 64;

/// `ProbeDrainReport` → wire shape.
fn probe_drain_json(report: ProbeDrainReport) -> Value {
    json!({
        "updates": report.updates,
        "uncorrelated": report.uncorrelated,
        "recorded": report.recorded,
        "unrouted": report.unrouted,
    })
}

/// `ProbeStatusReceipt` → wire shape — the runtime evidence verbatim
/// (`clock` has no contract serde, so it projects as debug text).
fn probe_status_json(status: &ProbeStatusReceipt) -> Value {
    json!({
        "kind": status.kind,
        "generation": status.generation,
        "sample_position": status.sample_position,
        "clock": status.clock.as_ref().map(|c| format!("{c:?}")),
    })
}

/// `ProbeCaptureSegment` → wire shape — closed segments only; the
/// ledger never exposes open segments.
fn probe_segment_json(segment: &ProbeCaptureSegment) -> Value {
    json!({
        "capture_session_id": segment.capture_session_id,
        "segment_index": segment.segment_index,
        "point": segment.point,
        "active_plan_generation": segment.active_plan_generation,
        "clock_context": segment.clock_context.as_ref().map(|c| format!("{c:?}")),
        "frame_range": segment.frame_range,
        "discontinuities": &segment.discontinuities,
        "completeness": segment.completeness,
        "ended_by": segment.ended_by,
    })
}

/// `TraceSlot<ProbeObservation>` → wire shape — the slot state
/// verbatim plus the observation payload as debug text (the
/// observation vocabulary has no contract serde; `Missing`/
/// `Disabled`/`Lost`/`Measuring` stay distinguishable).
fn probe_observed_json(slot: &TraceSlot<ProbeObservation>) -> Value {
    let state = match slot {
        TraceSlot::Present(_) => "present",
        TraceSlot::Missing => "missing",
        TraceSlot::Unsupported => "unsupported",
        TraceSlot::Dropped => "dropped",
        TraceSlot::Expired => "expired",
        _ => "unknown",
    };
    json!({
        "state": state,
        "value": slot.present().map(|o| format!("{o:?}")),
    })
}

/// `ClockContextRef` → wire shape — raw domain/epoch ids. The
/// contract type carries runtime clock identity and has no serde;
/// the ids are evidence, emitted verbatim (never a guessed clock).
fn probe_clock_context_json(clock: &ClockContextRef) -> Value {
    json!({
        "domain": clock.domain.get(),
        "epoch": clock.epoch.get(),
    })
}

/// `ProbeComparisonBasis` → wire shape — the coordinate basis an
/// alignment was computed in. `#[non_exhaustive]` future variants
/// land on `"unknown"` — never guessed.
fn probe_comparison_basis_json(basis: &ProbeComparisonBasis) -> Value {
    match basis {
        ProbeComparisonBasis::SharedCursor { clock } => json!({
            "kind": "shared-cursor",
            "clock": probe_clock_context_json(clock),
        }),
        ProbeComparisonBasis::EngineFrame { epoch } => json!({
            "kind": "engine-frame",
            "epoch": epoch.get(),
        }),
        _ => json!({ "kind": "unknown" }),
    }
}

/// `ProbeAlignCondition` → wire shape — one condition keeping a
/// `Conditional` result conditional. Future variants → `"unknown"`.
fn probe_align_condition_json(condition: &ProbeAlignCondition) -> Value {
    match condition {
        ProbeAlignCondition::LatencyBounded { bound_frames } => json!({
            "kind": "latency-bounded",
            "bound_frames": bound_frames,
        }),
        ProbeAlignCondition::ProvenanceEstimated => json!({ "kind": "provenance-estimated" }),
        ProbeAlignCondition::PartialCoverage => json!({ "kind": "partial-coverage" }),
        ProbeAlignCondition::CrossGeneration => json!({ "kind": "cross-generation" }),
        ProbeAlignCondition::MixedPrecision => json!({ "kind": "mixed-precision" }),
        _ => json!({ "kind": "unknown" }),
    }
}

/// `ProbeIncomparableReason` → wire shape — every variant maps to a
/// stable `kind` tag with its payload fields verbatim (`side`
/// serializes as `"before"`/`"after"`). `#[non_exhaustive]` future
/// variants land on `"unknown"` — never guessed.
fn probe_incomparable_reason_json(reason: &ProbeIncomparableReason) -> Value {
    match reason {
        ProbeIncomparableReason::PointUnresolved { side } => {
            json!({ "kind": "point-unresolved", "side": side })
        }
        ProbeIncomparableReason::ProbeNotBound { side } => {
            json!({ "kind": "probe-not-bound", "side": side })
        }
        ProbeIncomparableReason::NoObservationData { side } => {
            json!({ "kind": "no-observation-data", "side": side })
        }
        ProbeIncomparableReason::InconsistentFormat { side } => {
            json!({ "kind": "inconsistent-format", "side": side })
        }
        ProbeIncomparableReason::UnsupportedChannelLayout { side, channels } => json!({
            "kind": "unsupported-channel-layout",
            "side": side,
            "channels": channels,
        }),
        ProbeIncomparableReason::EvidenceBudgetExceeded => {
            json!({ "kind": "evidence-budget-exceeded" })
        }
        ProbeIncomparableReason::UnknownClock => json!({ "kind": "unknown-clock" }),
        ProbeIncomparableReason::DomainMismatch => json!({ "kind": "domain-mismatch" }),
        ProbeIncomparableReason::EpochMismatch => json!({ "kind": "epoch-mismatch" }),
        ProbeIncomparableReason::SeriesMismatch => json!({ "kind": "series-mismatch" }),
        ProbeIncomparableReason::RateMismatch { a, b } => {
            json!({ "kind": "rate-mismatch", "a": a, "b": b })
        }
        ProbeIncomparableReason::FormatMismatch => json!({ "kind": "format-mismatch" }),
        ProbeIncomparableReason::LatencyUnknown => json!({ "kind": "latency-unknown" }),
        ProbeIncomparableReason::CoverageEmpty => json!({ "kind": "coverage-empty" }),
        ProbeIncomparableReason::DiscontinuityInWindow => {
            json!({ "kind": "discontinuity-in-window" })
        }
        ProbeIncomparableReason::GenerationSpan => json!({ "kind": "generation-span" }),
        ProbeIncomparableReason::AnchorMissing => json!({ "kind": "anchor-missing" }),
        ProbeIncomparableReason::AnchorRejected => json!({ "kind": "anchor-rejected" }),
        ProbeIncomparableReason::Overflow => json!({ "kind": "overflow" }),
        ProbeIncomparableReason::ErrorBudgetExceeded => {
            json!({ "kind": "error-budget-exceeded" })
        }
        ProbeIncomparableReason::EstimatedProvenance => {
            json!({ "kind": "estimated-provenance" })
        }
        _ => json!({ "kind": "unknown" }),
    }
}

/// `ProbeComparisonQuality` → wire shape — the three-valued
/// alignment verdict (`aligned`/`conditional`/`incomparable`).
fn probe_comparison_quality_json(quality: &ProbeComparisonQuality) -> Value {
    match quality {
        ProbeComparisonQuality::Aligned {
            basis,
            offset_frames,
            error_budget_frames,
        } => json!({
            "kind": "aligned",
            "basis": probe_comparison_basis_json(basis),
            "offset_frames": offset_frames,
            "error_budget_frames": error_budget_frames,
        }),
        ProbeComparisonQuality::Conditional {
            basis,
            offset_frames,
            error_budget_frames,
            conditions,
            excluded_intervals,
        } => json!({
            "kind": "conditional",
            "basis": probe_comparison_basis_json(basis),
            "offset_frames": offset_frames,
            "error_budget_frames": error_budget_frames,
            "conditions": conditions
                .iter()
                .map(probe_align_condition_json)
                .collect::<Vec<_>>(),
            "excluded_intervals": excluded_intervals,
        }),
        ProbeComparisonQuality::Incomparable { reason } => json!({
            "kind": "incomparable",
            "reason": probe_incomparable_reason_json(reason),
        }),
        _ => json!({ "kind": "unknown" }),
    }
}

/// `ProbeComparisonGap` → wire shape — `side`/`kind` are contract
/// serde (`"before"`/`"after"`, kebab-case gap kinds); `range` is
/// the serde `ProbeFrameInterval`.
fn probe_comparison_gap_json(gap: &ProbeComparisonGap) -> Value {
    json!({
        "side": gap.side,
        "range": gap.range,
        "kind": gap.kind,
    })
}

/// `ProbeComparisonProvenance` → wire shape — clock identities as
/// raw domain/epoch ids (`None` = side unresolved or mark
/// unknown), generation ranges and cursor-series facts verbatim.
fn probe_comparison_provenance_json(provenance: &ProbeComparisonProvenance) -> Value {
    json!({
        "before_clock": provenance
            .before_clock
            .as_ref()
            .map(probe_clock_context_json),
        "after_clock": provenance
            .after_clock
            .as_ref()
            .map(probe_clock_context_json),
        "before_generations": provenance.before_generations,
        "after_generations": provenance.after_generations,
        "runtime_instance": provenance.runtime_instance,
        "sample_rate": provenance.sample_rate,
    })
}

/// `AcousticObservation` → wire shape — the contract type carries
/// clock ids and has no serde, so `quality`/`basis`/`gap_mask`/
/// `provenance` map field-by-field; `before`/`after`/`interval`
/// are serde contract types and serialize verbatim.
fn probe_observation_json(observation: &AcousticObservation) -> Value {
    json!({
        "before": observation.before,
        "after": observation.after,
        "quality": probe_comparison_quality_json(&observation.quality),
        "interval": observation.interval,
        "gap_mask": observation
            .gap_mask
            .iter()
            .map(probe_comparison_gap_json)
            .collect::<Vec<_>>(),
        "provenance": probe_comparison_provenance_json(&observation.provenance),
    })
}

/// `ProbePrincipal` → wire string — `"session"` for session
/// authority, `"view-{n}"` for a logical view subscriber (the same
/// spelling `view_id` params use).
fn probe_principal_str(principal: ProbePrincipal) -> String {
    match principal {
        ProbePrincipal::Session => "session".to_string(),
        ProbePrincipal::View(inst) => format!("view-{}", inst.get()),
        other => format!("{other:?}"),
    }
}

/// `ProbeTraceError` → wire error — an unknown target is a param
/// fault; lease/owner authorization failures (`NotSubscriber`,
/// `NotCaptureOwner`) are caller faults too, never an ambiguous
/// internal error; named port rejections keep their contract
/// message; provider-internal `Failed` maps to `SERVICE_ERROR`.
fn probe_trace_err(error: &ProbeTraceError) -> ErrorBody {
    match error {
        ProbeTraceError::UnknownTarget(target) => {
            invalid(format!("unknown parameter target {target}"))
        }
        ProbeTraceError::NotSubscriber { .. } | ProbeTraceError::NotCaptureOwner { .. } => {
            invalid(format!("probe: {error}"))
        }
        ProbeTraceError::Port(ProbePortError::Failed(reason)) => {
            internal(format!("probe: {reason}"))
        }
        ProbeTraceError::Port(other) => invalid(other.to_string()),
        _ => internal("probe: unknown session error"),
    }
}

fn dock_err(e: &synvelis_workspace::WorkspaceError) -> ErrorBody {
    internal(format!("dock: {e}"))
}

// -- syn.plugin_dock.* helpers (SV176) -------------------------------------

/// Maps a [`PluginDockError`] onto the wire vocabulary — adapter
/// `Unsupported`/`HostLost` and a missing host stay honest
/// `unavailable`, caller/identity faults `invalid_params`, everything
/// else `service_error`. `Unsupported` is never rewritten as success.
fn plugin_dock_err(e: &PluginDockError) -> ErrorBody {
    use ruviform_plugin_host::{EditorOpError, EditorSessionError};
    use ruviform_ui::native_slot::SlotError;
    let code = match e {
        PluginDockError::NoEditor
        | PluginDockError::Occupied
        | PluginDockError::UnknownInstance
        | PluginDockError::Slot(SlotError::InvalidValue)
        | PluginDockError::Session(
            EditorSessionError::InvalidValue | EditorSessionError::SessionBusy,
        ) => codes::INVALID_PARAMS,
        PluginDockError::NoSlot | PluginDockError::Unavailable => codes::UNAVAILABLE,
        PluginDockError::Session(EditorSessionError::Ops(op)) | PluginDockError::Ops(op) => {
            match op {
                EditorOpError::Unsupported | EditorOpError::HostLost => codes::UNAVAILABLE,
                EditorOpError::InvalidValue => codes::INVALID_PARAMS,
                _ => codes::SERVICE_ERROR,
            }
        }
        _ => codes::SERVICE_ERROR,
    };
    ErrorBody::new(code, e.to_string())
}

/// `SurfaceSlotId` → `"index:generation"` — the wire id a GUI/debug
/// console echoes back on slot ops.
fn slot_id_str(slot: SurfaceSlotId) -> String {
    format!("{}:{}", slot.index(), slot.generation())
}

/// `PluginEditorSessionId` → `"slot:generation"`.
fn session_id_str(session: ruviform_plugin_core::PluginEditorSessionId) -> String {
    format!("{}:{}", session.slot(), session.generation())
}

/// `AttachMode` → `"docked"`/`"floating"` — `floating` is named
/// explicitly so a fallback is never recorded as a dock pass.
fn attach_mode_name(mode: AttachMode) -> &'static str {
    match mode {
        AttachMode::Docked => "docked",
        AttachMode::Floating => "floating",
        _ => "unknown",
    }
}

/// Editor logical size from `width`/`height` params (default 800×600);
/// domain validation happens inside the session (`InvalidValue` →
/// `invalid_params`), so the helper only rejects non-numbers here.
fn plugin_dock_size(params: &Value) -> EditorSize {
    let opt = |key: &str| params.get(key).and_then(Value::as_f64);
    EditorSize {
        width: opt("width").unwrap_or(800.0),
        height: opt("height").unwrap_or(600.0),
    }
}

/// The `plugin.editor` slot geometry from optional `x`/`y`/
/// `scale_factor` params + the editor's logical size.
fn plugin_dock_geometry(params: &Value, size: EditorSize) -> SlotGeometry {
    SlotGeometry {
        rect: LogicalRect {
            x: params.get("x").and_then(Value::as_f64).unwrap_or(0.0),
            y: params.get("y").and_then(Value::as_f64).unwrap_or(0.0),
            width: size.width,
            height: size.height,
        },
        scale_factor: params
            .get("scale_factor")
            .and_then(Value::as_f64)
            .unwrap_or(1.0),
    }
}

/// A panel's read model as the `syn.plugin_dock.state` payload.
pub(crate) fn plugin_dock_status_json(dock: &PluginDock, sessions: &PluginEditorSessions) -> Value {
    let s = dock.status(sessions);
    let restored = dock
        .restored_logical()
        .and_then(|snapshot| serde_json::to_value(snapshot).ok());
    let logical = restored.as_ref();
    let session_state = s
        .session_state
        .as_ref()
        .map(session_state_name)
        .map_or_else(
            || logical.map_or(Value::Null, |_| Value::from("closed")),
            Value::from,
        );
    json!({
        "view_id": format!("view-{}", s.view.get()),
        "window_id": s.window.map(|w| w.to_string()),
        "slot": s.slot.map(slot_id_str),
        "slot_state": s.slot_state.map(|st| format!("{st:?}")),
        "instance": s
            .instance
            .map(|instance| json!(instance.get()))
            .or_else(|| logical.and_then(|v| v.get("instance")).cloned()),
        "session": s.session.map(session_id_str),
        "session_state": session_state,
        "mode": s
            .session_state
            .as_ref()
            .and_then(session_state_mode)
            .map(attach_mode_name),
        "placement": s
            .placement
            .map(|placement| json!(placement.as_str()))
            .or_else(|| logical.and_then(|v| v.get("placement")).cloned()),
        "visible": s
            .session_state
            .is_some_and(|st| matches!(st, EditorSessionState::Attached { .. })),
        "size": s.size.map(|size| json!({ "width": size.width, "height": size.height })).or_else(|| logical.and_then(|v| v.get("size")).cloned()),
        "restored": restored,
    })
}

/// One drained editor-session event as notify evidence — the event
/// vocabulary stays verbatim (`degraded` is never rewritten as an
/// attach pass) while ids/causes remain runtime evidence rather than
/// persisted state.
fn plugin_dock_session_event_json(event: EditorSessionEvent) -> Value {
    let (name, mode, cause) = match event {
        EditorSessionEvent::Attached { mode } => ("attached", Some(mode), None),
        EditorSessionEvent::Hidden => ("hidden", None, None),
        EditorSessionEvent::Shown { mode } => ("shown", Some(mode), None),
        EditorSessionEvent::Detached => ("detached", None, None),
        EditorSessionEvent::Reattached { mode } => ("reattached", Some(mode), None),
        EditorSessionEvent::Recovered { mode } => ("recovered", Some(mode), None),
        EditorSessionEvent::Degraded { mode } => ("degraded", Some(mode), None),
        EditorSessionEvent::Failed { cause } => ("failed", None, Some(cause)),
        EditorSessionEvent::Closed => ("closed", None, None),
        EditorSessionEvent::Terminated { cause } => ("terminated", None, Some(cause)),
        _ => ("unknown", None, None),
    };
    json!({
        "event": name,
        "mode": mode.map(attach_mode_name),
        "cause": cause.map(|c| format!("{c:?}")),
    })
}

// -- PC-C4-06 syn.control.* typed-evidence wire shapes -------------------
//
// Every shape below is a verbatim projection of the player's typed
// evidence — counters, stages, generations and rejection kinds cross
// the wire unchanged. Nothing synthesizes a plugin value, a catalog
// entry, or a report the surface did not produce.

/// `TimeBase` → wire shape — the rational verbatim; a base is never
/// reinterpreted as a sample rate.
fn time_base_json(base: TimeBase) -> Value {
    json!({
        "numerator": base.numerator(),
        "denominator": base.denominator(),
    })
}

/// `MediaTime` → wire shape — ticks plus the base they are counted
/// in; positions are never silently re-based.
fn media_time_json(time: MediaTime) -> Value {
    json!({
        "ticks": time.value(),
        "base": time_base_json(time.base()),
    })
}

/// `SurfaceReport` → wire shape — attach/bind evidence verbatim:
/// which processors hold control halves, which targets bound, and
/// every typed bind rejection.
fn surface_report_json(report: &SurfaceReport) -> Value {
    let unbound: serde_json::Map<String, Value> = report
        .unbound
        .iter()
        .map(|(target, reason)| (target.to_tagged(), json!(reason)))
        .collect();
    json!({
        "generation": report.generation,
        "controlled_processors": report
            .controlled_processors
            .iter()
            .map(|p| p.to_tagged())
            .collect::<Vec<_>>(),
        "without_control": report
            .without_control
            .iter()
            .map(|p| p.to_tagged())
            .collect::<Vec<_>>(),
        "bound_targets": report.bound_targets,
        "unbound": Value::Object(unbound),
    })
}

/// `TickReport` → wire shape — the pump-driven control-cycle
/// counters verbatim.
fn tick_report_json(report: &TickReport) -> Value {
    json!({
        "attached": report.attached,
        "generation": report.generation,
        "gated": report.gated,
        "stale": report.stale,
        "queue_delivered": report.queue_delivered,
        "queue_dropped": report.queue_dropped,
        "queue_revoked": report.queue_revoked.iter().map(|discard| {
            let write = &discard.write;
            let (reason, detail) = match &discard.reason {
                FastControlDiscardReason::PluginUnavailable => ("PluginUnavailable", None),
                FastControlDiscardReason::PresetOutputUnavailable => ("PresetOutputUnavailable", None),
                FastControlDiscardReason::ParameterAuthorityChanged(processor) =>
                    ("ParameterAuthorityChanged", Some(processor.to_tagged())),
                FastControlDiscardReason::UnboundTarget => ("UnboundTarget", None),
                FastControlDiscardReason::Lowering(error) => ("Lowering", Some(format!("{error:?}"))),
                FastControlDiscardReason::Dispatch(error) => ("Dispatch", Some(format!("{error:?}"))),
            };
            json!({
                "accepted_generation": discard.accepted_generation,
                "generation": discard.generation,
                "reason": reason,
                "detail": detail,
                "target": write.target.to_tagged(),
                "position": media_time_json(write.position),
                "value": write.value,
                // JSON numbers cannot represent a rejected non-finite value.
                "value_bits": format!("{:016x}", write.value.to_bits()),
                "means": format!("{:?}", write.means),
                "project_revision": write.project_revision.0,
                "transport_generation": write.transport_generation.map(ruviform_media_core::TransportGeneration::get),
            })
        }).collect::<Vec<_>>(),
        "queue_retained": report.queue_retained,
        "evaluated": report.evaluated,
        "eval_skipped": report.eval_skipped,
        "events": report.events,
        "nodes_dispatched": report.nodes_dispatched,
        "dispatch_errors": report.dispatch_errors,
    })
}

/// `ReportDrainReport` → wire shape — drain counters verbatim plus
/// each typed `(processor, HostError)` pair (the error renders as
/// debug text — `HostError` has no contract serde). `param_notices`
/// carries the notice leg's own pass evidence
/// ([`UiOpsState::last_control_notice_drain`]) — the leg runs ahead
/// of the control tick on a separate cadence point, so its report is
/// not a field of the output-report drain.
fn report_drain_json(
    report: &ReportDrainReport,
    param_notices: Option<&ParamNoticeDrainReport>,
) -> Value {
    let param_notices = param_notices.map(|notices| {
        json!({
            "attached": notices.attached,
            "generation": notices.generation,
            "generation_gated": notices.generation_gated,
            "inactive_gated": notices.inactive_gated,
            "drained": notices.drained,
            "unavailable": notices.unavailable,
            "failed": notices.failed,
            "notices": notices.notices,
            "rescans": notices.rescans,
            "authority_changed": notices
                .authority_changed
                .iter()
                .map(|processor| processor.to_tagged())
                .collect::<Vec<_>>(),
            "unrouted": notices.unrouted,
            "errors": notices
                .errors
                .iter()
                .map(|(processor, error)| {
                    json!({
                        "processor": processor.to_tagged(),
                        "error": format!("{error:?}"),
                    })
                })
                .collect::<Vec<_>>(),
        })
    });
    json!({
        "attached": report.attached,
        "generation": report.generation,
        "generation_gated": report.generation_gated,
        "inactive_gated": report.inactive_gated,
        "drained": report.drained,
        "unavailable": report.unavailable,
        "failed": report.failed,
        "events": report.events,
        "param_reports": report.param_reports,
        "reported": report.reported,
        "unbound_param": report.unbound_param,
        "no_pending": report.no_pending,
        "unrouted": report.unrouted,
        "errors": report
            .errors
            .iter()
            .map(|(processor, error)| {
                json!({
                    "processor": processor.to_tagged(),
                    "error": format!("{error:?}"),
                })
            })
            .collect::<Vec<_>>(),
        "param_notices": param_notices,
    })
}

/// `TransportStatus` → wire string — the scheduler status verbatim;
/// unknown future variants render `"unknown"` rather than being
/// relabeled.
fn transport_status_str(status: ruviform_media_core::TransportStatus) -> &'static str {
    match status {
        ruviform_media_core::TransportStatus::Stopped => "stopped",
        ruviform_media_core::TransportStatus::Playing => "playing",
        ruviform_media_core::TransportStatus::Paused => "paused",
        _ => "unknown",
    }
}

/// `EngineFrame` → wire shape — epoch plus raw frame, verbatim.
fn engine_frame_json(frame: EngineFrame) -> Value {
    json!({
        "epoch": frame.epoch().get(),
        "frame": frame.frame(),
    })
}

/// `TransportSpan` → wire shape — the last engine-driven
/// `observe_block` projection verbatim: window, status, position,
/// loop, and every generation axis the span context carries.
fn transport_span_json(span: &ruviform_media_core::TransportSpan) -> Value {
    json!({
        "start": engine_frame_json(span.start),
        "end": engine_frame_json(span.end),
        "status": transport_status_str(span.ctx.status),
        "position_ticks": span.ctx.position_ticks,
        "position_base": time_base_json(span.ctx.position_base),
        "loop_ticks": span.ctx.loop_ticks,
        "occurrence": span.ctx.occurrence.get(),
        "clock_epoch": span.ctx.clock_epoch.get(),
        "transport_generation": span.ctx.transport_generation.get(),
        "plan_generation": span.ctx.plan_generation.get(),
        "tempo_revision": span.ctx.tempo_revision.get(),
        "deliverable": span.deliverable,
    })
}

/// `syn.control.status`'s `observe` section — per controlled
/// processor, the [`TransportSpan`] the engine-driven `observe_block`
/// last projected (`last_observed_span`) and that span's plan
/// generation. Both are `null` for a processor never observed —
/// nothing is fabricated. No engine/surface yields empty maps.
fn observe_status_json(engine: Option<AppControlRoute<'_>>) -> Value {
    let mut last_observed_span = serde_json::Map::new();
    let mut plan_generation = serde_json::Map::new();
    if let Some(spans) = engine.and_then(|engine| {
        engine.with_dispatch(|dispatch| {
            let processors = dispatch
                .report()
                .map_or_default(|report| report.controlled_processors.clone());
            processors
                .into_iter()
                .map(|processor| (processor, dispatch.last_observed_span(processor).copied()))
                .collect::<Vec<_>>()
        })
    }) {
        for (processor, span) in spans {
            let tag = processor.to_tagged();
            if let Some(span) = span {
                plan_generation.insert(tag.clone(), json!(span.ctx.plan_generation.get()));
                last_observed_span.insert(tag, transport_span_json(&span));
            } else {
                plan_generation.insert(tag.clone(), Value::Null);
                last_observed_span.insert(tag, Value::Null);
            }
        }
    }
    json!({
        "last_observed_span": Value::Object(last_observed_span),
        "plan_generation": Value::Object(plan_generation),
    })
}

/// `FastControlBlockKind` → wire string — the `Copy` rejection kind
/// verbatim; the full typed reason stays available through
/// `syn.control.status`'s recorded block detail.
fn fast_control_block_json(kind: FastControlBlockKind) -> &'static str {
    match kind {
        FastControlBlockKind::NoSurface => "no_surface",
        FastControlBlockKind::StaleSurface => "stale_surface",
        FastControlBlockKind::QueueFull => "queue_full",
        FastControlBlockKind::UnboundTarget => "unbound_target",
        FastControlBlockKind::Lowering => "lowering",
        FastControlBlockKind::Dispatch => "dispatch",
    }
}

/// `FastControlOutcome` → wire shape — `Delivered` / `Queued{depth}`
/// / `Blocked{kind}` verbatim; a blocked write is never reported as
/// delivered or queued.
fn fast_control_outcome_json(outcome: FastControlOutcome) -> Value {
    match outcome {
        FastControlOutcome::Delivered => json!({ "outcome": "delivered" }),
        FastControlOutcome::Queued { depth } => {
            json!({ "outcome": "queued", "depth": depth })
        }
        FastControlOutcome::Blocked(kind) => {
            json!({ "outcome": "blocked", "block": fast_control_block_json(kind) })
        }
    }
}

/// One `(target, observation)` ledger row → wire shape — the stage
/// verbatim (`scheduled`/`dispatched`/`dropped`/`reported`/
/// `unavailable`), the value only where the stage carries one
/// (`Reported` is plugin-reported; `Scheduled`/`Dispatched` values
/// are host-resolved and stay labeled by their stage, never
/// relabeled as reports).
fn control_observation_json(target: ParameterTargetId, obs: &ParamValueObservation) -> Value {
    let mut row = match obs.stage {
        DispatchStage::Scheduled => json!({ "stage": "scheduled" }),
        DispatchStage::Dispatched {
            call_start,
            frame_offset,
        } => json!({
            "stage": "dispatched",
            "call_start": call_start,
            "frame_offset": frame_offset,
        }),
        DispatchStage::Dropped { reason } => {
            json!({ "stage": "dropped", "reason": format!("{reason:?}") })
        }
        DispatchStage::Reported => json!({ "stage": "reported" }),
        DispatchStage::Unavailable => json!({ "stage": "unavailable" }),
        _ => json!({ "stage": "unknown" }),
    };
    row["target"] = json!(target.to_tagged());
    row["value"] = json!(obs.value.map(ParamValue::get));
    row["position"] = media_time_json(obs.position);
    row["revision"] = json!(obs.revision);
    row
}

/// One drained [`ruviform_media_core::AppliedReceipt`] → wire shape —
/// the scheduler's own post-apply truth (`plan_generation` is how a
/// caller learns which plan generation is live, the same evidence
/// the driver's transport mirror consumes). `status` renders as its
/// variant name; rejection detail stays a typed token upstream.
fn applied_receipt_json(receipt: &ruviform_media_core::AppliedReceipt) -> Value {
    let status = match receipt.status {
        ruviform_media_core::ApplyStatus::Requested => "requested",
        ruviform_media_core::ApplyStatus::Pending => "pending",
        ruviform_media_core::ApplyStatus::Applied => "applied",
        ruviform_media_core::ApplyStatus::Rejected => "rejected",
        _ => "unknown",
    };
    json!({
        "status": status,
        "plan_generation": receipt.plan_generation.get(),
        "transport_generation": receipt.transport_generation.get(),
        "clock_epoch": receipt.clock_epoch.get(),
        "applied_frame": receipt.applied_frame.map(EngineFrame::frame),
    })
}

/// `params.means` → [`ParamWriteMeans`] — the caller's declared
/// delivery precision, passed through verbatim; means the contract
/// cannot honor (`immediate`/`per_note`) are rejected downstream as
/// typed `UnsupportedMeans`, never silently downgraded.
fn write_means_param(text: &str) -> Result<ParamWriteMeans, ErrorBody> {
    match text {
        "timed_event" => Ok(ParamWriteMeans::TimedEvent),
        "block_boundary" => Ok(ParamWriteMeans::BlockBoundary),
        "immediate" => Ok(ParamWriteMeans::Immediate),
        "per_note" => Ok(ParamWriteMeans::PerNote),
        other => Err(invalid(format!("params.means: unknown means {other}"))),
    }
}

fn i64_param(params: &Value, key: &str) -> Result<i64, ErrorBody> {
    params
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid(format!("params.{key} (integer) required")))
}

/// `syn.control.observe` wire DTOs — the caller-supplied physical
/// call window and transport span (PC-C4-06). Every field is caller
/// evidence: the op forwards the span verbatim into
/// `observe_cycle` and never invents transport context.
/// `SessionRoutingEngine::run` now drives `observe_block` per
/// processed block with engine-derived node-cursor windows (PC-C4
/// observe-engine-wiring); this op remains the explicit
/// headless/driver drive for a single named window.
#[derive(serde::Deserialize)]
struct ObserveCallParam {
    /// Clock epoch of the call-start frame.
    epoch: u64,
    /// Absolute engine frame the physical call starts at.
    frame: u64,
    /// Physical call length in frames.
    frames: u32,
}

#[derive(serde::Deserialize)]
struct ObserveFrameParam {
    /// Clock epoch of the frame.
    epoch: u64,
    /// Raw frame index inside the epoch.
    frame: u64,
}

#[derive(serde::Deserialize)]
struct ObserveBaseParam {
    /// `TimeBase` numerator.
    numerator: u32,
    /// `TimeBase` denominator.
    denominator: u32,
}

#[derive(serde::Deserialize)]
struct ObserveSpanParam {
    /// Span start frame.
    start: ObserveFrameParam,
    /// Span end frame (exclusive).
    end: ObserveFrameParam,
    /// `"stopped"` | `"playing"` | `"paused"`.
    status: String,
    /// Position at the span start, in `position_base` ticks.
    position_ticks: i64,
    /// Base of `position_ticks`.
    position_base: ObserveBaseParam,
    /// Active loop region `(start, end)` in `position_base` ticks —
    /// `null` when no loop is active.
    loop_ticks: Option<(i64, i64)>,
    /// Loop pass counter.
    occurrence: u64,
    /// Clock epoch of the span's frame series.
    clock_epoch: u64,
    /// Live transport generation for event tag matching.
    transport_generation: u64,
    /// Live plan generation for event tag matching.
    plan_generation: u64,
    /// Tempo-map revision the plan was compiled from.
    tempo_revision: u64,
    /// Whether a legal physical-call partition exists.
    deliverable: bool,
}

#[derive(serde::Deserialize)]
struct ObserveParams {
    /// Tagged `ProcessorId` of the plugin-backed chain node.
    processor: String,
    /// Routing plan generation the surface must be serving.
    generation: u64,
    /// The physical call window `[frame, frame + frames)`.
    call: ObserveCallParam,
    /// The deliverable transport span covering the call.
    span: ObserveSpanParam,
}

fn observe_frame(frame: &ObserveFrameParam) -> EngineFrame {
    EngineFrame::new(
        ruviform_media_core::ClockEpochId::new(frame.epoch),
        frame.frame,
    )
}

fn transport_status_param(text: &str) -> Result<TransportStatus, ErrorBody> {
    match text {
        "stopped" => Ok(TransportStatus::Stopped),
        "playing" => Ok(TransportStatus::Playing),
        "paused" => Ok(TransportStatus::Paused),
        other => Err(invalid(format!(
            "params.span.status: unknown status {other}"
        ))),
    }
}

fn transport_span_param(span: &ObserveSpanParam) -> Result<TransportSpan, ErrorBody> {
    let position_base = TimeBase::new(span.position_base.numerator, span.position_base.denominator)
        .map_err(|e| invalid(format!("params.span.position_base: {e}")))?;
    Ok(TransportSpan {
        start: observe_frame(&span.start),
        end: observe_frame(&span.end),
        ctx: SpanContext {
            status: transport_status_param(&span.status)?,
            position_ticks: span.position_ticks,
            position_base,
            loop_ticks: span.loop_ticks,
            occurrence: LoopOccurrence::new(span.occurrence),
            clock_epoch: ruviform_media_core::ClockEpochId::new(span.clock_epoch),
            transport_generation: TransportGeneration::new(span.transport_generation),
            plan_generation: PlanGeneration::new(span.plan_generation),
            tempo_revision: TempoMapRevision::new(span.tempo_revision),
        },
        deliverable: span.deliverable,
    })
}

/// View-scoped `syn.probe.control` actions — `subscribe` /
/// `unsubscribe` / `capture_for` / `abort_capture` (SF-05
/// slice3). Every action requires the resolved `ViewInstanceId`
/// subscriber: a probe lease is per-view ownership and must
/// never attach silently, so `None` fails closed even though
/// the dispatcher only routes here after resolving `view_id`.
/// Lease/dedup/capture-owner invariants stay in
/// `ControlSession`; this layer only translates params and
/// projects the wire result.
fn probe_control_view_scoped(
    session: &mut ProjectSession,
    port: &mut dyn ProbeTracePort,
    params: &Value,
    action: &str,
    subscriber: Option<ViewInstanceId>,
) -> Result<Value, ErrorBody> {
    let subscriber = subscriber.ok_or_else(|| invalid("params.view_id (string) required"))?;
    match action {
        "subscribe" => {
            let target = ParameterTargetId::from_tagged(str_param(params, "target")?)
                .map_err(|e| invalid(format!("params.target: {e}")))?;
            let point: SemanticProbePoint = json_param(params, "point")?;
            let kind: SubscriptionKind = json_param(params, "kind")?;
            let mode: ProbeMode = json_param(params, "mode")?;
            let key = session
                .control_with(|control, project| {
                    control.probe_subscribe(project, port, subscriber, target, point, kind, mode)
                })
                .map_err(|e| probe_trace_err(&e))?;
            let targets: Vec<String> = session
                .control()
                .probe_targets(key)
                .iter()
                .map(|t| t.to_tagged())
                .collect();
            Ok(json!({
                "key": key,
                "view_id": format!("view-{}", subscriber.get()),
                "targets": targets,
            }))
        }
        "unsubscribe" => {
            let key: ProbeSubscriptionKey = json_param(params, "key")?;
            let report = session
                .control_mut()
                .probe_unsubscribe(port, subscriber, key)
                .map_err(|e| probe_trace_err(&e))?;
            Ok(json!({
                "key": key,
                "view_id": format!("view-{}", subscriber.get()),
                "released": report.released,
                "removed": report.removed,
            }))
        }
        "capture_for" => {
            let key: ProbeSubscriptionKey = json_param(params, "key")?;
            let max_frames = u64_param(params, "max_frames")?;
            session
                .control_mut()
                .probe_capture_for(port, subscriber, key, max_frames)
                .map_err(|e| probe_trace_err(&e))?;
            let owner = session
                .control()
                .probe_capture_owner(key)
                .map(probe_principal_str);
            Ok(json!({
                "key": key,
                "view_id": format!("view-{}", subscriber.get()),
                "max_frames": max_frames,
                "owner": owner,
            }))
        }
        "abort_capture" => {
            let key: ProbeSubscriptionKey = json_param(params, "key")?;
            session
                .control_mut()
                .probe_abort_capture(port, subscriber, key)
                .map_err(|e| probe_trace_err(&e))?;
            Ok(json!({
                "key": key,
                "view_id": format!("view-{}", subscriber.get()),
            }))
        }
        _ => Err(invalid(format!("params.action: unknown action {action:?}"))),
    }
}

// -- syn.signal_flow.* helpers -------------------------------------------

/// `view_id` param — defaults to the composition root's main view.
fn sf_view_param(params: &Value) -> String {
    params
        .get("view_id")
        .and_then(Value::as_str)
        .map_or_else(main_view_id, str::to_string)
}

/// One `SignalFlowEntityRef` wire value — `{"kind": ..., "id":
/// "<tagged>"}` where kind ∈ `track|bus|strip|processor|port|
/// connection|send`.
fn sf_entity(value: &Value, path: &str) -> Result<SignalFlowEntityRef, ErrorBody> {
    let bad = |msg: &str| invalid(format!("params.{path}: {msg}"));
    let kind = value
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("kind (string) required"))?;
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("id (string) required"))?;
    macro_rules! tagged {
        ($e:expr) => {
            $e.map_err(|_| invalid(format!("params.{path}: malformed tagged id")))?
        };
    }
    Ok(match kind {
        "track" => SignalFlowEntityRef::Track(tagged!(TrackId::from_tagged(id))),
        "bus" => SignalFlowEntityRef::Bus(tagged!(BusId::from_tagged(id))),
        "strip" => SignalFlowEntityRef::Strip(tagged!(StripId::from_tagged(id))),
        "processor" => SignalFlowEntityRef::Processor(tagged!(ProcessorId::from_tagged(id))),
        "port" => SignalFlowEntityRef::Port(tagged!(SemanticPortId::from_tagged(id))),
        "connection" => {
            SignalFlowEntityRef::Connection(tagged!(RoutingConnectionId::from_tagged(id)))
        }
        "send" => SignalFlowEntityRef::Send(tagged!(SendId::from_tagged(id))),
        other => return Err(bad(&format!("unknown entity kind {other}"))),
    })
}

fn sf_entity_param(params: &Value, key: &str) -> Result<SignalFlowEntityRef, ErrorBody> {
    sf_entity(
        params
            .get(key)
            .ok_or_else(|| invalid(format!("params.{key} required")))?,
        key,
    )
}

/// An array of entity wire values → set.
fn sf_entities(value: &Value) -> Result<BTreeSet<SignalFlowEntityRef>, ErrorBody> {
    let items = value
        .as_array()
        .ok_or_else(|| invalid("expected an array of entity objects"))?;
    items.iter().map(|v| sf_entity(v, "entity")).collect()
}

/// `scope` wire value — `"overview"|"expanded"|"local"|"history"`;
/// `local` requires `params.root` (an entity object).
fn sf_scope(value: &Value, params: &Value) -> Result<SignalFlowScope, ErrorBody> {
    match value.as_str() {
        Some("overview") => Ok(SignalFlowScope::Overview),
        Some("expanded") => Ok(SignalFlowScope::Expanded),
        Some("history") => Ok(SignalFlowScope::History),
        Some("local") => Ok(SignalFlowScope::Local {
            root: sf_entity_param(params, "root")?,
        }),
        _ => Err(invalid(
            "params.scope must be overview|expanded|local|history",
        )),
    }
}

/// `roles` wire value — array of `"main"|"sidechain"|"send"|"chain"`.
fn sf_roles(value: &Value) -> Result<BTreeSet<SignalFlowEdgeRole>, ErrorBody> {
    let items = value
        .as_array()
        .ok_or_else(|| invalid("params.roles must be an array"))?;
    items
        .iter()
        .map(|v| match v.as_str() {
            Some("main") => Ok(SignalFlowEdgeRole::Main),
            Some("sidechain") => Ok(SignalFlowEdgeRole::Sidechain),
            Some("send") => Ok(SignalFlowEdgeRole::Send),
            Some("chain") => Ok(SignalFlowEdgeRole::Chain),
            _ => Err(invalid(
                "params.roles entries must be main|sidechain|send|chain",
            )),
        })
        .collect()
}

/// Read-side per-view [`SignalFlowViewState`] — `None` for
/// unparseable `view_id`s or views holding no Signal Flow state
/// (the projection then falls back to defaults, matching the
/// pre-persistence behaviour). Never adopts or mutates.
fn sf_view_state<'a>(app: &'a SynvelisApp, view: &str) -> Option<&'a SignalFlowViewState> {
    let inst = parse_view_instance(view)?;
    app.workspace().state(inst).ok()?.signal_flow.as_ref()
}

/// One tagged `SemanticPortId` wire value.
fn sf_port(value: &Value, path: &str) -> Result<SemanticPortId, ErrorBody> {
    let bad = |msg: &str| invalid(format!("params.{path}: {msg}"));
    let s = value
        .as_str()
        .ok_or_else(|| bad("tagged port id (string) required"))?;
    SemanticPortId::from_tagged(s).map_err(|_| bad("malformed tagged port id"))
}

fn sf_port_param(params: &Value, key: &str) -> Result<SemanticPortId, ErrorBody> {
    sf_port(
        params
            .get(key)
            .ok_or_else(|| invalid(format!("params.{key} required")))?,
        key,
    )
}

/// Inverse of [`sf_entity`] — one `SignalFlowEntityRef` → wire object.
fn sf_entity_json(entity: SignalFlowEntityRef) -> Value {
    let (kind, id) = match entity {
        SignalFlowEntityRef::Track(id) => ("track", id.to_tagged()),
        SignalFlowEntityRef::Bus(id) => ("bus", id.to_tagged()),
        SignalFlowEntityRef::Strip(id) => ("strip", id.to_tagged()),
        SignalFlowEntityRef::Processor(id) => ("processor", id.to_tagged()),
        SignalFlowEntityRef::Port(id) => ("port", id.to_tagged()),
        SignalFlowEntityRef::Connection(id) => ("connection", id.to_tagged()),
        SignalFlowEntityRef::Send(id) => ("send", id.to_tagged()),
    };
    json!({ "kind": kind, "id": id })
}

/// [`SignalFlowInspectionFocus`] → wire shape.
fn signal_flow_inspection_json(focus: &SignalFlowInspectionFocus) -> Value {
    let mode = match focus.mode {
        InspectionMode::Follow => "follow",
        InspectionMode::Explore => "explore",
        InspectionMode::Pinned => "pinned",
    };
    let follow_source = focus.follow_source.map(|src| match src {
        FollowSource::View(v) => json!({ "view": format!("view-{}", v.get()) }),
        FollowSource::Group(g) => json!({ "group": g.0 }),
    });
    json!({
        "target": focus.target.map(sf_entity_json),
        "mode": mode,
        "follow_source": follow_source,
        "explore_back": focus.explore_back.len(),
        "explore_fwd": focus.explore_fwd.len(),
    })
}

/// [`RoutingGestureFixation`] → wire shape.
fn routing_fixation_json(fixation: &RoutingGestureFixation) -> Value {
    json!({
        "view": format!("view-{}", fixation.view.get()),
        "source": fixation.source.to_tagged(),
        "revision": fixation.revision.0,
        "capability_generation": fixation.capability_generation,
        "window": fixation.window.map(|w| w.to_string()),
    })
}

/// [`RoutingGesturePreview`] → wire shape.
fn routing_preview_json(preview: &RoutingGesturePreview) -> Value {
    json!({
        "candidate": preview.candidate.map(SemanticPortId::to_tagged),
        "assessment": preview.assessment.as_ref().map(routing_assessment_json),
        "dropped_target": preview.dropped_target.map(SemanticPortId::to_tagged),
    })
}

/// [`RoutingPortAssessment`] → wire shape.
fn routing_assessment_json(assessment: &RoutingPortAssessment) -> Value {
    match assessment {
        RoutingPortAssessment::Compatible => json!({ "verdict": "compatible" }),
        RoutingPortAssessment::NeedsMapping {
            source_channels,
            destination_channels,
        } => json!({
            "verdict": "needs_mapping",
            "source_channels": source_channels,
            "destination_channels": destination_channels,
        }),
        RoutingPortAssessment::Prohibited { reason } => {
            json!({ "verdict": "prohibited", "reason": reason })
        }
    }
}

/// [`RoutingGestureOutcome`] → wire shape.
fn routing_outcome_json(outcome: &RoutingGestureOutcome) -> Value {
    match outcome {
        RoutingGestureOutcome::Applied { revision } => {
            json!({ "outcome": "applied", "revision": revision.0 })
        }
        RoutingGestureOutcome::Cancelled { reason } => json!({
            "outcome": "cancelled",
            "reason": serde_json::to_value(reason).unwrap_or(Value::Null),
        }),
        RoutingGestureOutcome::Stale => json!({ "outcome": "stale" }),
    }
}

// -- UI-C5 wire helpers ---------------------------------------------------

/// `CamelCase`/`SCREAMING` debug text → `kebab-case` — the enum-tag
/// vocabulary the `syn.signal_flow.*`/`syn.control.*` wire already
/// uses for types without a serde codec.
fn ui_kebab(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for (i, ch) in text.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// One `ControlEntityRef` wire value — `{"kind": "parameter"|
/// "automation-lane"|"modulation-source"|"assignment"|"controller-source"|
/// "controller-mapping", "id": "<tagged>"}` — or a bare tagged id string. Mirrors [`sf_entity`]'s
/// contract so relation rows, inspect targets and edge endpoints all
/// speak the same shape.
fn control_entity(value: &Value, path: &str) -> Result<ControlEntityRef, ErrorBody> {
    let bad = |msg: &str| invalid(format!("params.{path}: {msg}"));
    if let Some(tag) = value.as_str() {
        return control_entity_parse(tag).ok_or_else(|| bad("malformed tagged control-entity id"));
    }
    let kind = value
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("kind (string) required"))?;
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("id (string) required"))?;
    macro_rules! tagged {
        ($e:expr) => {
            $e.map_err(|_| invalid(format!("params.{path}: malformed tagged id")))?
        };
    }
    Ok(match kind {
        "parameter" => ControlEntityRef::Parameter(tagged!(ParameterTargetId::from_tagged(id))),
        "automation-lane" => ControlEntityRef::AutomationLane(tagged!(
            synvelis_project::AutomationLaneId::from_tagged(id)
        )),
        "modulation-source" => ControlEntityRef::ModulationSource(tagged!(
            synvelis_project::ModulationSourceId::from_tagged(id)
        )),
        "assignment" => ControlEntityRef::Assignment(tagged!(
            synvelis_project::ModulationAssignmentId::from_tagged(id)
        )),
        "controller-source" => ControlEntityRef::ControllerSource(tagged!(
            synvelis_project::ControllerSourceId::from_tagged(id)
        )),
        "controller-mapping" => ControlEntityRef::ControllerMapping(tagged!(
            synvelis_project::ControllerMappingId::from_tagged(id)
        )),
        other => return Err(bad(&format!("unknown entity kind {other}"))),
    })
}

fn control_entity_param(params: &Value, key: &str) -> Result<ControlEntityRef, ErrorBody> {
    control_entity(
        params
            .get(key)
            .ok_or_else(|| invalid(format!("params.{key} required")))?,
        key,
    )
}

/// Inverse of [`control_entity`] — `ControlEntityRef` → wire object.
fn control_entity_json(entity: ControlEntityRef) -> Value {
    let (kind, id) = match entity {
        ControlEntityRef::Parameter(id) => ("parameter", id.to_tagged()),
        ControlEntityRef::AutomationLane(id) => ("automation-lane", id.to_tagged()),
        ControlEntityRef::ModulationSource(id) => ("modulation-source", id.to_tagged()),
        ControlEntityRef::Assignment(id) => ("assignment", id.to_tagged()),
        ControlEntityRef::ControllerSource(id) => ("controller-source", id.to_tagged()),
        ControlEntityRef::ControllerMapping(id) => ("controller-mapping", id.to_tagged()),
    };
    json!({ "kind": kind, "id": id })
}

/// [`ControlRelationInspectionFocus`] → wire shape. `target` stays a
/// tagged string (the persisted form); `can_back`/`can_forward`
/// expose the Explore stacks' depth without leaking session state.
fn control_relation_inspection_json(focus: &ControlRelationInspectionFocus) -> Value {
    let mode = match focus.mode {
        InspectionMode::Follow => "follow",
        InspectionMode::Explore => "explore",
        InspectionMode::Pinned => "pinned",
    };
    let follow_source = focus.follow_source.map(|src| match src {
        FollowSource::View(v) => json!({ "view": format!("view-{}", v.get()) }),
        FollowSource::Group(g) => json!({ "group": g.0 }),
    });
    json!({
        "target": focus.target.clone(),
        "mode": mode,
        "follow_source": follow_source,
        "can_back": !focus.explore_back.is_empty(),
        "can_forward": !focus.explore_fwd.is_empty(),
    })
}

/// [`RelationView`] → wire shape — rows keep `source`/`target`/`kind`/
/// `state`/`assignment` verbatim; `coverage` + `project_revision` are
/// the staleness evidence.
fn relation_view_json(view: &RelationView) -> Value {
    let kind = |k| match k {
        synvelis_project::RelationKind::AutomationDrives => "automation-drives",
        synvelis_project::RelationKind::ModulationDrives => "modulation-drives",
        synvelis_project::RelationKind::DepthControlledBy => "depth-controlled-by",
        synvelis_project::RelationKind::ExternalControlDrives => "external-control-drives",
    };
    let state = |s| match s {
        synvelis_project::RelationState::Enabled => "enabled",
        synvelis_project::RelationState::Disabled => "disabled",
        synvelis_project::RelationState::Unresolved => "unresolved",
        synvelis_project::RelationState::Unsupported => "unsupported",
    };
    let coverage = match view.coverage {
        synvelis_project::RelationCoverage::Complete => "complete",
        synvelis_project::RelationCoverage::Truncated => "truncated",
        synvelis_project::RelationCoverage::Stale => "stale",
        synvelis_project::RelationCoverage::Unavailable => "unavailable",
    };
    let direction = match view.direction {
        RelationDirection::Both => "both",
        RelationDirection::Incoming => "incoming",
        RelationDirection::Outgoing => "outgoing",
    };
    json!({
        "anchor": control_entity_tag(view.anchor),
        "direction": direction,
        "project_revision": view.project_revision.0,
        "coverage": coverage,
        "rows": view.rows.iter().map(|r| json!({
            "source": control_entity_json(r.source),
            "target": control_entity_json(r.target),
            "kind": kind(r.kind),
            "state": state(r.state),
            "assignment": r.assignment.map(ModulationAssignmentId::to_tagged),
        })).collect::<Vec<_>>(),
    })
}

fn polarity_str(polarity: Polarity) -> &'static str {
    match polarity {
        Polarity::Bipolar => "bipolar",
        Polarity::Unipolar => "unipolar",
    }
}

/// The running Control Layer edge gesture as wire JSON — `null`
/// when no gesture runs on the view.
fn control_edge_state_json(state: Option<&synvelis_workspace::state::ViewState>) -> Value {
    let Some(gesture) = state.and_then(|s| s.control_edge_gesture.as_ref()) else {
        return Value::Null;
    };
    control_edge_gesture_json(gesture)
}

fn control_edge_gesture_json(gesture: &synvelis_workspace::ControlEdgeGesture) -> Value {
    let f = &gesture.fixation;
    json!({
        "fixation": {
            "view": format!("view-{}", f.view.get()),
            "source": f.source.to_tagged(),
            "target": f.target.to_tagged(),
            "revision": f.revision.0,
            "window": f.window.map(|w| w.to_string()),
        },
        "preview": {
            "depth": gesture.preview.depth,
            "polarity": polarity_str(gesture.preview.polarity),
        },
    })
}

/// [`ControlEdgeOutcome`] → wire shape.
fn control_edge_outcome_json(outcome: &ControlEdgeOutcome) -> Value {
    match outcome {
        ControlEdgeOutcome::Applied { revision } => {
            json!({ "outcome": "applied", "revision": revision.0 })
        }
        ControlEdgeOutcome::Cancelled { reason } => json!({
            "outcome": "cancelled",
            "reason": serde_json::to_value(reason).unwrap_or(Value::Null),
        }),
        ControlEdgeOutcome::Stale => json!({ "outcome": "stale" }),
    }
}

/// [`RecordingStatusView`] → wire shape (UI-C5-04). Enum tags render
/// kebab-case; complex domain payloads inside provenance keep their
/// `Debug` form under `detail` — the typed scalars (revisions, ids,
/// counts, flags) are always structured fields.
fn recording_status_json(view: &RecordingStatusView) -> Value {
    let state = match view.state {
        RecordingDisplayState::Conflict => "conflict",
        RecordingDisplayState::Prepare => "prepare",
        RecordingDisplayState::Pending => "pending",
        RecordingDisplayState::Applied => "applied",
        RecordingDisplayState::Unknown => "unknown",
    };
    let transport = match view.transport {
        synvelis_workspace::PlaybackStatus::Stopped => "stopped",
        synvelis_workspace::PlaybackStatus::Playing => "playing",
        synvelis_workspace::PlaybackStatus::Paused => "paused",
    };
    json!({
        "state": state,
        "revision": view.revision.0,
        "record_enabled": view.record_enabled,
        "transport": transport,
        "transaction": view.transaction.as_ref().map(recording_txn_json),
        "prepared": Value::Null,
        "outcome": view.outcome.as_ref().map(recording_outcome_view_json),
        "notices": view.notices.iter().map(|n| json!({
            "detail": format!("{n:?}"),
        })).collect::<Vec<_>>(),
        "notices_dropped": view.notices_dropped,
        "explanations": view.explanations.iter().map(|e| json!({
            "text": e.text,
            "provenance": recording_provenance_json(&e.provenance),
        })).collect::<Vec<_>>(),
        "actions": view.actions.iter().map(|a| match a {
            RecordingAction::Inspect => "inspect",
            RecordingAction::Retry => "retry",
            RecordingAction::ExplicitRebase => "rebase",
            RecordingAction::Abort => "abort",
        }).collect::<Vec<_>>(),
    })
}

fn recording_txn_json(tx: &synvelis_workspace::RecordingTxnView) -> Value {
    json!({
        "id": tx.id.to_string(),
        "state": ui_kebab(&format!("{:?}", tx.state)),
        "sealed": tx.sealed.map(|s| ui_kebab(&format!("{s:?}"))),
        "fixed_revision": tx.fixed_revision.0,
        "current_revision": tx.current_revision.0,
        "revision_stale": tx.revision_stale,
        "recorded_points": tx.recorded_points,
        "lanes": tx.lanes.len(),
        "fixed_targets": tx.fixed_targets.len(),
    })
}

/// [`RecordDisposition`] → wire shape — typed `kind` plus the
/// transaction id and revision, never a `Debug` dump.
fn record_disposition_json(d: &synvelis_workspace::RecordDisposition) -> Value {
    match d {
        synvelis_workspace::RecordDisposition::Committed { id, revision } => json!({
            "kind": "committed",
            "id": format!("rec-tx-{}", id.0),
            "revision": revision.map(|r| r.0),
        }),
        synvelis_workspace::RecordDisposition::Aborted { id } => json!({
            "kind": "aborted",
            "id": format!("rec-tx-{}", id.0),
        }),
    }
}

fn recording_outcome_view_json(outcome: &synvelis_workspace::RecordingOutcomeView) -> Value {
    json!({
        "disposition": record_disposition_json(&outcome.disposition),
        "receipt": outcome.receipt.map(|r| json!({
            "fingerprint": r.fingerprint,
            "revision": r.revision.0,
        })),
    })
}

/// [`RecordingProvenance`] → wire shape — `kind` tag plus the typed
/// scalar evidence each variant carries.
fn recording_provenance_json(p: &RecordingProvenance) -> Value {
    match p {
        RecordingProvenance::Transaction { id, state, sealed } => json!({
            "kind": "transaction",
            "id": id.to_string(),
            "state": ui_kebab(&format!("{state:?}")),
            "sealed": sealed.map(|s| ui_kebab(&format!("{s:?}"))),
        }),
        RecordingProvenance::RevisionDrift { fixed, current } => json!({
            "kind": "revision-drift",
            "fixed": fixed.0,
            "current": current.0,
        }),
        RecordingProvenance::Prepared {
            id,
            expected_revision,
            was_sealed,
            verdict,
        } => {
            let verdict_json = match verdict {
                synvelis_workspace::PreparedVerdict::Live => json!({ "verdict": "live" }),
                synvelis_workspace::PreparedVerdict::StaleRevision { expected, current } => json!({
                    "verdict": "stale-revision",
                    "expected": expected.0,
                    "current": current.0,
                }),
                synvelis_workspace::PreparedVerdict::Rejected(e) => json!({
                    "verdict": "rejected",
                    "error": format!("{e:?}"),
                }),
            };
            json!({
                "kind": "prepared",
                "id": id.to_string(),
                "expected_revision": expected_revision.0,
                "was_sealed": was_sealed,
                "verdict": verdict_json,
            })
        }
        RecordingProvenance::Disposition(d) => json!({
            "kind": "disposition",
            "disposition": record_disposition_json(d),
        }),
        RecordingProvenance::AppliedReceipt { id, receipt } => json!({
            "kind": "applied-receipt",
            "id": id.to_string(),
            "fingerprint": receipt.fingerprint,
            "revision": receipt.revision.0,
        }),
        RecordingProvenance::Notification(n) => json!({
            "kind": "notification",
            "detail": format!("{n:?}"),
        }),
        RecordingProvenance::Health(h) => json!({
            "kind": "health",
            "detail": format!("{h:?}"),
        }),
        RecordingProvenance::Gates {
            record_enabled,
            status,
        } => json!({
            "kind": "gates",
            "record_enabled": record_enabled,
            "status": ui_kebab(&format!("{status:?}")),
        }),
    }
}

/// [`RebasePreview`] → wire shape — the Inspect action's report.
fn rebase_preview_json(preview: &RebasePreview) -> Value {
    json!({
        "id": preview.id.to_string(),
        "fixed_revision": preview.fixed_revision.0,
        "current_revision": preview.current_revision.0,
        "sealed": preview.sealed.map(|s| ui_kebab(&format!("{s:?}"))),
        "lanes": preview.lanes.iter().map(|l| json!({
            "lane": l.lane.to_tagged(),
            "fixed_target": l.fixed_target.to_tagged(),
            "target_exists": l.target_exists,
            "lane_exists": l.lane_exists,
            "recorded_points": l.recorded_points,
            "recorded_range": l.recorded_range.map(|(a, b)| format!("{a:?}..{b:?}")),
            "overlapping_regions": l.overlapping_regions,
        })).collect::<Vec<_>>(),
    })
}

/// [`RecordingOutcome`] → wire shape.
fn recording_outcome_json(outcome: &RecordingOutcome) -> Value {
    json!({
        "id": outcome.id.to_string(),
        "applied": outcome.applied,
        "revision": outcome.revision.map(|r| r.0),
        "was_sealed": outcome.was_sealed,
    })
}

/// `"rec-tx-<n>"` or bare `"<n>"` → [`RecordingTransactionId`].
fn recording_txn_id_param(
    value: &Value,
) -> Result<synvelis_workspace::control::RecordingTransactionId, ErrorBody> {
    let text = value
        .as_str()
        .ok_or_else(|| invalid("params.id must be a string (\"rec-tx-<n>\" or \"<n>\")"))?;
    let digits = text.strip_prefix("rec-tx-").unwrap_or(text);
    let n = digits
        .parse::<u64>()
        .map_err(|_| invalid(format!("params.id malformed: {text}")))?;
    Ok(synvelis_workspace::control::RecordingTransactionId(n))
}

/// [`synvelis_workspace::control::RecordCommitError`] → `ErrorBody`
/// — the typed rejection reaches the caller verbatim in `detail`.
fn record_commit_err(e: &synvelis_workspace::control::RecordCommitError) -> ErrorBody {
    invalid(format!("recording commit rejected: {e:?}"))
}

/// Wire shape for [`SignalFlowView`] — every field verbatim; ids and
/// enums render as `Debug` strings (the wire has no semantic-id
/// codec — callers match on the debug vocabulary).
fn signal_flow_view_json(view: &SignalFlowView) -> Value {
    let opt_revision = |r: Option<ProjectRevision>| r.map(|r| r.0);
    json!({
        "project_id": view.project_id.to_tagged(),
        "project_revision": view.project_revision.0,
        "view_generation": view.view_generation,
        "coverage": format!("{:?}", view.coverage),
        "scope": format!("{:?}", view.scope),
        "nodes": view.nodes.iter().map(|node| json!({
            "id": format!("{:?}", node.id),
            "kind": format!("{:?}", node.kind),
            "label": node.label,
            "state": format!("{:?}", node.state),
            "runtime": format!("{:?}", node.runtime),
            "probe": node.probe.map(|p| format!("{p:?}")),
            "muted": node.muted,
            "soloed": node.soloed,
            "processor_count": node.processor_count,
        })).collect::<Vec<_>>(),
        "edges": view.edges.iter().map(|edge| json!({
            "id": format!("{:?}", edge.id),
            "role": format!("{:?}", edge.role),
            "source": {
                "node": format!("{:?}", edge.source.node),
                "port": edge.source.port.map(SemanticPortId::to_tagged),
                "port_role": format!("{:?}", edge.source.port_role),
            },
            "target": {
                "node": format!("{:?}", edge.target.node),
                "port": edge.target.port.map(SemanticPortId::to_tagged),
                "port_role": format!("{:?}", edge.target.port_role),
            },
            "enabled": edge.enabled,
            "tap": edge.tap.map(|t| format!("{t:?}")),
        })).collect::<Vec<_>>(),
        "status": {
            "project_revision": view.status.project_revision.0,
            "engine_attached": view.status.engine_attached,
            "activation": view.status.activation.as_ref().map(|a| format!("{a:?}")),
            "planned_generation": view.status.planned_generation,
            "published_generation": view.status.published_generation,
            "observed_active_generation": view.status.observed_active_generation,
            "last_good_generation": view.status.last_good_generation,
            "fault": view.status.fault.as_ref().map(|f| format!("{f:?}")),
            "source_map_revision": opt_revision(view.status.source_map_revision),
            "source_map_generation": view.status.source_map_generation,
            "stale": view.status.stale,
            "probes": view.status.probes.iter().map(|p| json!({
                "point": format!("{:?}", p.point),
                "state": format!("{:?}", p.state),
                "requested_mode": format!("{:?}", p.requested_mode),
                "confirmed_mode": p.confirmed_mode.map(|m| format!("{m:?}")),
                "generation": p.generation,
                "project_revision": p.project_revision.0,
            })).collect::<Vec<_>>(),
        },
    })
}

// -- syn.vcs.* helpers ---------------------------------------------------

/// `params.endpoint` wire value → [`EndpointRequest`]. Kinds:
/// `live`, `saved` (`head` optional), `staged`, `committed`
/// (`expr` optional — absent means `HEAD`), `node` (`index` into the
/// view's loaded history page).
fn vcs_endpoint_request(params: &Value) -> Result<EndpointRequest, ErrorBody> {
    let endpoint = params
        .get("endpoint")
        .ok_or_else(|| invalid("params.endpoint required"))?;
    let kind = endpoint
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("params.endpoint.kind (string) required"))?;
    Ok(match kind {
        "live" => EndpointRequest::Live,
        "saved" => EndpointRequest::Saved {
            head: endpoint
                .get("head")
                .and_then(Value::as_str)
                .map(str::to_string),
        },
        "staged" => EndpointRequest::Staged,
        "committed" => EndpointRequest::Committed {
            selector: match endpoint.get("expr").and_then(Value::as_str) {
                Some(expr) => RevisionSelector::Expr(expr.to_string()),
                None => RevisionSelector::Head,
            },
        },
        "node" => EndpointRequest::Node {
            index: usize_param(endpoint, "index")?,
        },
        other => return Err(invalid(format!("unknown endpoint kind {other}"))),
    })
}

/// [`VcsUiError`] → op error: request-shape failures are caller
/// errors; provider/snapshot/diff failures stay service errors with
/// the verbatim detail preserved.
fn vcs_ui_err(e: VcsUiError) -> ErrorBody {
    match e {
        VcsUiError::InvalidRequest { .. } | VcsUiError::LimitExceeded { .. } => {
            invalid(format!("vcs: {e}"))
        }
        other => internal(format!("vcs: {other}")),
    }
}

/// Parsed `syn.vcs.visual` state action (view lifecycle `open`/`close`
/// are handled before this enum — they manage the view itself).
enum VcsOp {
    Refresh,
    LoadMore,
    SelectNode(usize),
    Pin(PinSide, EndpointRequest),
    Compare,
    ViewMode(VcsViewMode),
    Clear,
}

fn vcs_endpoint_json(e: &VcsEndpointView) -> Value {
    json!({
        "kind": vcs_kind_str(e.kind),
        "label": e.label,
        "freshness": vcs_freshness_str(&e.freshness),
        "freshness_reason": vcs_freshness_reason(&e.freshness),
        "digest": e.digest,
    })
}

fn vcs_diff_json(d: &VcsDiffView) -> Value {
    json!({
        "key_digest": d.key_digest,
        "overall": vcs_equality_str(d.overall),
        "completeness": format!("{:?}", d.completeness),
        "summary": {
            "added": d.summary.added,
            "removed": d.summary.removed,
            "modified": d.summary.modified,
            "moved": d.summary.moved,
            "reordered": d.summary.reordered,
            "reconnected": d.summary.reconnected,
            "replaced": d.summary.replaced,
            "total": d.summary.total,
            "unresolved": d.summary.unresolved,
        },
        "changes": d.changes.iter().map(|c| json!({
            "id": c.id,
            "domain": format!("{:?}", c.domain),
            "object_kind": format!("{:?}", c.object_kind),
            "stable_id": c.stable_id,
            "kind": format!("{:?}", c.kind),
            "field_count": c.field_count,
            "has_range": c.has_range,
        })).collect::<Vec<_>>(),
        "issues": d.issues.iter().map(|i| json!({
            "kind": i.kind,
            "detail": i.detail,
        })).collect::<Vec<_>>(),
        "truncated": d.truncated,
    })
}

/// Wire shape for [`VcsHistoryView`] — enums render as their
/// kebab-case vocabulary, provider/snapshot/diff detail verbatim.
fn vcs_view_json(view: &VcsHistoryView) -> Value {
    json!({
        "project_revision": view.project_revision.0,
        "status": vcs_status_str(&view.status),
        "status_detail": vcs_status_detail(&view.status),
        "backend_attached": view.backend_attached,
        "rows": view.rows.iter().map(|r| json!({
            "commit_oid": r.commit_oid,
            "short_oid": r.short_oid,
            "parents": r.parents,
            "is_merge": r.is_merge,
            "committed_at_unix": r.committed_at_unix,
            "author": r.author,
            "message_headline": r.message_headline,
            "completeness": format!("{:?}", r.completeness),
            "selected": r.selected,
        })).collect::<Vec<_>>(),
        "next_cursor": view.next_cursor,
        "selected": view.selected,
        "selection": view.selection.as_ref().map(|s| json!({
            "before": vcs_endpoint_json(&s.before),
            "after": vcs_endpoint_json(&s.after),
            "chosen_parent": s.chosen_parent,
            "view_mode": vcs_mode_str(s.view_mode),
            "diff": s.diff.as_ref().map(vcs_diff_json),
        })),
        "new_revision_available": view.new_revision_available,
        "last_error": view.last_error,
        "repository_id": view.repository_id,
    })
}

/// `"w{n}"` → [`WindowId`]; `0`/malformed → `None`.
fn parse_window_id(s: &str) -> Option<WindowId> {
    WindowId::new(s.strip_prefix('w')?.parse().ok()?)
}

/// `"view-{n}"` → [`ViewInstanceId`]; `0`/malformed → `None`.
pub(crate) fn parse_view_instance(s: &str) -> Option<ViewInstanceId> {
    ViewInstanceId::new(s.strip_prefix("view-")?.parse().ok()?)
}

/// Player-side fast-control block kind → the workspace display
/// vocabulary. Player evidence stays upstream; this one mapping is the
/// app boundary's driver-neutral translation.
fn delivery_block_kind(kind: FastControlBlockKind) -> ControlDeliveryBlockKind {
    match kind {
        FastControlBlockKind::NoSurface => ControlDeliveryBlockKind::NoSurface,
        FastControlBlockKind::StaleSurface => ControlDeliveryBlockKind::StaleSurface,
        FastControlBlockKind::QueueFull => ControlDeliveryBlockKind::QueueFull,
        FastControlBlockKind::UnboundTarget => ControlDeliveryBlockKind::UnboundTarget,
        FastControlBlockKind::Lowering => ControlDeliveryBlockKind::Lowering,
        FastControlBlockKind::Dispatch => ControlDeliveryBlockKind::Dispatch,
    }
}

/// [`HostParamDelivery`] → driver-neutral display status, preserving
/// generation pins and never converting absence of evidence into a
/// success state.
fn host_delivery_status(
    delivery: HostParamDelivery,
    surface_generation: Option<u64>,
    active_generation: Option<u64>,
) -> ControlDeliveryStatus {
    let mut status = ControlDeliveryStatus {
        generation: surface_generation,
        active_generation,
        ..ControlDeliveryStatus::default()
    };
    match delivery {
        HostParamDelivery::Unbound => {
            status.state = ControlDeliveryState::Unbound;
        }
        HostParamDelivery::Stale { pinned, current } => {
            status.state = ControlDeliveryState::Stale;
            status.generation = Some(current);
            status.pinned_generation = Some(pinned);
        }
        HostParamDelivery::Pending { generation, active } => {
            status.state = ControlDeliveryState::Pending;
            status.generation = Some(generation);
            status.active_generation = active;
        }
        HostParamDelivery::Observed { generation } => {
            status.state = ControlDeliveryState::Observed;
            status.generation = Some(generation);
        }
    }
    status
}

/// Wire projection of a control-trace correlation key. Contract ids
/// retain their tagged serde forms; runtime generation axes are raw
/// `u64` evidence and evaluation position is raw ticks plus its base.
fn control_trace_key_json(key: &ControlTraceKey) -> Value {
    let base = key.evaluation_position.base();
    json!({
        "project_id": key.project_id,
        "parameter_target_id": key.parameter_target_id,
        "project_revision": key.project_revision.0,
        "control_plan_generation": key.control_plan_generation.get(),
        "graph_generation": key.graph_generation,
        "transport_generation": key.transport_generation.get(),
        "clock_epoch": key.clock_epoch.get(),
        "loop_occurrence": key.loop_occurrence.get(),
        "evaluation_position": {
            "value": key.evaluation_position.value(),
            "base": {
                "numerator": base.numerator(),
                "denominator": base.denominator(),
            },
        },
    })
}

/// Wire projection for a delivery status. Missing evidence stays `null`;
/// no generation, block kind, or detail is fabricated.
fn delivery_status_json(status: &ControlDeliveryStatus) -> Value {
    json!({
        "state": status.state.as_str(),
        "generation": status.generation,
        "active_generation": status.active_generation,
        "pinned_generation": status.pinned_generation,
        "queue_depth": status.queue_depth,
        "block_kind": status.block_kind.map(ControlDeliveryBlockKind::as_str),
        "detail": status.detail,
        "trace_key": status.trace_key.as_ref().map(control_trace_key_json),
    })
}

/// Detail text for one generation-pinned fast-control write. The
/// asserted project revision is correlation evidence and stays visible
/// beside any typed block detail.
fn delivery_write_detail(write: &ControlDeliveryWriteEvidence) -> String {
    let revision = format!("project_revision {}", write.project_revision.0);
    match &write.block_detail {
        Some(detail) => format!("{revision}; {detail}"),
        None => revision,
    }
}

/// Compact non-color evidence detail for Inspector/Mixer text rows.
fn delivery_detail_text(status: &ControlDeliveryStatus) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(kind) = status.block_kind {
        parts.push(format!("block {}", kind.as_str()));
    }
    if let Some(generation) = status.generation {
        parts.push(format!("generation {generation}"));
    }
    if let Some(active) = status.active_generation {
        parts.push(format!("active {active}"));
    }
    if let Some(pinned) = status.pinned_generation {
        parts.push(format!("pinned {pinned}"));
    }
    if let Some(depth) = status.queue_depth {
        parts.push(format!("queue depth {depth}"));
    }
    if let Some(detail) = &status.detail {
        parts.push(detail.clone());
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Flattens a [`ParamProjection`]'s `InspectorBreakdown` into display
/// rows — the agreed breakdown fields (evaluation, observation, mode,
/// arm, writer state, capability) plus the resolved read-only flag.
fn inspector_rows(p: &ParamProjection) -> Vec<InspectorRow> {
    let b = &p.breakdown;
    let e = &b.evaluation;
    let row = |field: &str, value: String| InspectorRow {
        field: field.to_string(),
        value,
    };
    let mut rows = vec![
        row("plain", format!("{}", e.host_plain)),
        row("normalized", format!("{}", e.host_normalized)),
        row("mode", format!("{:?}", b.mode)),
        row("arm", format!("{:?}", b.arm)),
        row("observation", format!("{:?}", b.observation)),
        row("writer", format!("{:?}", b.writer_state)),
        row("read_only", p.read_only.to_string()),
        row("capability", b.capability.is_some().to_string()),
        row("delivery", p.delivery.state.as_str().to_string()),
    ];
    if let Some(generation) = p.delivery.generation {
        rows.push(row("delivery_generation", generation.to_string()));
    }
    if let Some(active) = p.delivery.active_generation {
        rows.push(row("delivery_active_generation", active.to_string()));
    }
    if let Some(pinned) = p.delivery.pinned_generation {
        rows.push(row("delivery_pinned_generation", pinned.to_string()));
    }
    if let Some(depth) = p.delivery.queue_depth {
        rows.push(row("delivery_queue_depth", depth.to_string()));
    }
    if let Some(kind) = p.delivery.block_kind {
        rows.push(row("delivery_block_kind", kind.as_str().to_string()));
    }
    if let Some(detail) = &p.delivery.detail {
        rows.push(row("delivery_detail", detail.clone()));
    }
    rows
}

/// Tagged-id projection of a [`SemanticTarget`] — the Inspector
/// `target` string, the `syn.view.list` selection/inspection fields,
/// and the `syn.view.select` ack all share this encoding
/// (synvelis#112 slice 4).
fn semantic_target_tag(target: SemanticTarget) -> String {
    match target {
        SemanticTarget::Track(id) => id.to_tagged(),
        SemanticTarget::Lane(id) => id.to_tagged(),
        SemanticTarget::Clip(id) => id.to_tagged(),
        SemanticTarget::Source(id) => id.to_tagged(),
    }
}

/// Converts one waveform axis-unit position to frame units — `None`
/// for non-finite input so callers render a gap/zero edge rather than
/// a fabricated position. `Seconds` needs the source's declared rate;
/// callers gate on `sample_rate.is_some()` before reaching here.
fn axis_unit_to_frames(v: f64, axis: WaveformAxis, rate: u32) -> Option<f64> {
    if !v.is_finite() {
        return None;
    }
    Some(match axis {
        WaveformAxis::Frames | WaveformAxis::Samples => v,
        WaveformAxis::Seconds => v * f64::from(rate),
    })
}

/// `f64` frame position → `u64` bin edge/extent. Inputs are filtered
/// non-finite upstream and clamped non-negative here; the `as` cast
/// saturates at `u64::MAX` rather than wrapping, which is the honest
/// bound for display geometry.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn frame_edge(v: f64) -> u64 {
    v.round().max(0.0) as u64
}

/// Bin/sample index → axis units. Counts stay bounded by
/// `MAX_WAVEFORM_BINS`/the query byte cap — far under 2^53.
#[allow(clippy::cast_precision_loss)]
fn index_units(i: usize) -> f64 {
    i as f64
}

/// Projects a resolved [`WaveformView`] into per-channel
/// [`WaveformBin`]s in frame units — `Bins` map through bucket
/// geometry, `Samples` aggregate into bounded min/max/rms/count
/// groups with non-finite samples left as gaps (never zero-filled).
fn waveform_view_bins(view: &WaveformView, axis: WaveformAxis, rate: u32) -> Vec<Vec<WaveformBin>> {
    let to_frame = |v: f64| axis_unit_to_frames(v, axis, rate).map_or(0, frame_edge);
    match view {
        WaveformView::Bins {
            start,
            units_per_bucket,
            channels,
            ..
        } => channels
            .iter()
            .map(|ch| {
                ch.iter()
                    .enumerate()
                    .map(|(i, b)| {
                        let a0 = start + index_units(i) * units_per_bucket;
                        WaveformBin {
                            start: to_frame(a0),
                            end: to_frame(a0 + units_per_bucket),
                            min: b.min,
                            max: b.max,
                            rms: b.rms,
                            count: b.count,
                        }
                    })
                    .collect()
            })
            .collect(),
        WaveformView::Samples {
            start,
            units_per_sample,
            channels,
            ..
        } => {
            // Decimated raw samples aggregate into bounded bins —
            // min/max/rms/count over each contiguous group, `NaN`
            // samples stay gaps (`count` excludes them).
            let n_ch = channels.len().max(1);
            let bins_per_ch = (MAX_WAVEFORM_BINS / n_ch).max(1);
            channels
                .iter()
                .map(|ch| {
                    let n = ch.len();
                    let target = bins_per_ch.min(n.max(1));
                    let group = n.div_ceil(target).max(1);
                    let mut bins = Vec::new();
                    let mut s = 0usize;
                    while s < n {
                        let e = (s + group).min(n);
                        let mut min = f64::INFINITY;
                        let mut max = f64::NEG_INFINITY;
                        let mut sum_sq = 0.0f64;
                        let mut count = 0u64;
                        for &v in &ch[s..e] {
                            if !v.is_finite() {
                                continue;
                            }
                            min = min.min(v);
                            max = max.max(v);
                            sum_sq += v * v;
                            count += 1;
                        }
                        let (lo, hi, rms) = if count == 0 {
                            (f64::NAN, f64::NAN, f64::NAN)
                        } else {
                            // bin sample counts stay far under 2^53
                            #[allow(clippy::cast_precision_loss)]
                            let rms = (sum_sq / count as f64).sqrt();
                            (min, max, rms)
                        };
                        bins.push(WaveformBin {
                            start: to_frame(start + index_units(s) * units_per_sample),
                            end: to_frame(start + index_units(e) * units_per_sample),
                            min: lo,
                            max: hi,
                            rms,
                            count,
                        });
                        s = e;
                    }
                    bins
                })
                .collect()
        }
    }
}

/// Inspector rows for an inspected [`SemanticTarget`] — an entity
/// readout resolved against the live project (synvelis#112 slice 4).
/// A target whose entity left the project reports `state` honestly
/// rather than fabricating fields; the Arrangement seconds span only
/// appears when the read model resolved it.
fn semantic_inspector_rows(
    project: &Project,
    target: SemanticTarget,
    arrangement: &[ArrangementRow],
    smpte_playback: Option<&'static str>,
) -> Vec<InspectorRow> {
    fn row(field: &str, value: impl Into<String>) -> InspectorRow {
        InspectorRow {
            field: field.to_string(),
            value: value.into(),
        }
    }
    match target {
        SemanticTarget::Clip(id) => {
            if let Some(clip) = project.smpte_smf_clips.get(&id) {
                return vec![
                    row("kind", "absolute SMPTE clip"),
                    row("id", id.to_tagged()),
                    row("source", clip.import_id.to_tagged()),
                    row("lane", clip.lane_id.to_tagged()),
                    row("playback", smpte_playback.unwrap_or("not-observed")),
                ];
            }
            let Some(clip) = project.clips.get(&id) else {
                return vec![row("state", "clip not in project")];
            };
            let mut rows = vec![
                row("kind", "clip"),
                row("id", id.to_tagged()),
                row("source", clip.source_id.to_tagged()),
                row("lane", clip.lane_id.to_tagged()),
                row("muted", if clip.muted { "yes" } else { "no" }),
            ];
            if let Some(lane) = project.lanes.get(&clip.lane_id)
                && let Some(track) = project.tracks.get(&lane.track_id)
            {
                rows.push(row("track", track.name.clone()));
            }
            if let Some(arr) = arrangement.iter().find(|r| r.clip == id.to_tagged()) {
                let seconds =
                    |v: Option<f64>| v.map_or_else(|| "—".to_string(), |s| format!("{s:.2}"));
                rows.push(row("start_s", seconds(arr.start_seconds)));
                rows.push(row("end_s", seconds(arr.end_seconds)));
            }
            rows
        }
        SemanticTarget::Track(id) => {
            let Some(track) = project.tracks.get(&id) else {
                return vec![row("state", "track not in project")];
            };
            let clips: usize = track
                .lane_ids
                .iter()
                .filter_map(|lane_id| project.lanes.get(lane_id))
                .map(|lane| lane.clip_ids.len())
                .sum();
            vec![
                row("kind", "track"),
                row("id", id.to_tagged()),
                row("name", track.name.clone()),
                row("lanes", track.lane_ids.len().to_string()),
                row("clips", clips.to_string()),
            ]
        }
        SemanticTarget::Lane(id) => {
            let Some(lane) = project.lanes.get(&id) else {
                return vec![row("state", "lane not in project")];
            };
            let track = project
                .tracks
                .get(&lane.track_id)
                .map_or_else(|| lane.track_id.to_tagged(), |t| t.name.clone());
            vec![
                row("kind", "lane"),
                row("id", id.to_tagged()),
                row("track", track),
                row("clips", lane.clip_ids.len().to_string()),
            ]
        }
        SemanticTarget::Source(id) => {
            let Some(source) = project.sources.get(&id) else {
                return vec![row("state", "source not in project")];
            };
            vec![
                row("kind", "source"),
                row("id", id.to_tagged()),
                row("asset", source.asset_id.to_tagged()),
                row("digest", source.content_digest.clone()),
                row("state", format!("{:?}", source.state)),
            ]
        }
    }
}

/// Display string for a [`VizStatus`] — the `status` channel of the
/// `Waveform`/`Meter` spec payloads (synvelis#112 slice 4). A stale
/// *view* wins over the row status, matching the element's own
/// precedence; `detail` payloads stay visible rather than collapsed.
fn viz_status_text(status: &VizStatus, view_stale: bool) -> String {
    if view_stale {
        return "stale".to_string();
    }
    match status {
        VizStatus::Ok => "ok".to_string(),
        VizStatus::NoSource => "no source".to_string(),
        VizStatus::AwaitingData => "awaiting data".to_string(),
        VizStatus::Stale => "stale".to_string(),
        VizStatus::SourceError { detail } => format!("source error: {detail}"),
        VizStatus::Unsupported { detail } => format!("unsupported: {detail}"),
    }
}

fn projection_bind(
    view: ViewInstanceId,
    window: WindowId,
    slot: SurfaceSlotId,
) -> NativeSlotProjection {
    NativeSlotProjection::Bind {
        view,
        window,
        key: PLUGIN_DOCK_SLOT_KEY.into(),
        slot,
    }
}

fn projection_unbind(
    view: ViewInstanceId,
    window: WindowId,
    slot: SurfaceSlotId,
) -> NativeSlotProjection {
    NativeSlotProjection::Unbind {
        slot,
        view,
        window,
        key: PLUGIN_DOCK_SLOT_KEY.into(),
    }
}

fn push_projection(queue: &NativeSlotProjectionQueue, projection: NativeSlotProjection) {
    queue.borrow_mut().push_back(projection);
}

fn push_projection_transition(
    queue: &NativeSlotProjectionQueue,
    view: ViewInstanceId,
    before: Option<(WindowId, SurfaceSlotId)>,
    after: Option<(WindowId, SurfaceSlotId)>,
    force_bind: bool,
) {
    if let Some((window, slot)) = before
        && after != Some((window, slot))
    {
        push_projection(queue, projection_unbind(view, window, slot));
    }
    if (force_bind || before != after)
        && let Some((window, slot)) = after
    {
        push_projection(queue, projection_bind(view, window, slot));
    }
}

impl SynvelisApp {
    /// Shared outbox handle — cloned by the host loop before the
    /// service moves into `UiRuntime`.
    #[must_use]
    pub fn event_outbox(&self) -> UiOutbox {
        Rc::clone(&self.ui.outbox)
    }

    /// Shared window-request queue — the shell drains it for the
    /// dock new-window saga (same hand-out pattern as
    /// [`Self::event_outbox`]).
    #[must_use]
    pub fn window_requests(&self) -> Rc<RefCell<VecDeque<WindowRequest>>> {
        Rc::clone(&self.ui.window_requests)
    }

    /// Outbox drop counter — evidence for verification reports.
    #[must_use]
    pub const fn ui_drops(&self) -> u64 {
        self.ui.ui_drops
    }

    /// Shared UI-clock cell — handed to the native shell before the
    /// service moves into `UiRuntime`; the shell advances it per
    /// driver `Tick` and `ui_pump` applies it to the gateways.
    #[must_use]
    pub fn ui_clock(&self) -> Rc<Cell<u64>> {
        Rc::clone(&self.ui.clock)
    }

    /// Injects the UI clock (ms). Called by the webview host each tick
    /// and by headless drivers for deterministic timeout/stale tests.
    /// Writes the shared cell [`Self::ui_clock`] exposes.
    pub fn set_ui_now(&mut self, now_ms: u64) {
        self.ui.clock.set(now_ms);
        self.ui.controls.set_clock(now_ms);
    }

    /// Gates a read op on a live view — detached/unknown views never
    /// receive fresh truth.
    fn require_attached_view(&self, view: &str) -> Result<(), ErrorBody> {
        if self.ui.viz.is_attached(view) {
            Ok(())
        } else {
            Err(internal(format!("view {view} not attached")))
        }
    }

    fn push_notify(&mut self, channel: &str, data: Value) {
        self.ui.notify_seq += 1;
        let seq = self.ui.notify_seq;
        let mut q = self.ui.outbox.borrow_mut();
        if q.len() >= OUTBOX_CAP {
            q.pop_front();
            self.ui.ui_drops += 1;
        }
        // `Map::insert` consumes `data` — the payload is moved onto
        // the wire, never re-borrowed.
        let mut body = serde_json::Map::new();
        body.insert("channel".to_owned(), Value::from(channel));
        body.insert("data".to_owned(), data);
        q.push_back(Event::Notify {
            seq,
            data: Value::Object(body),
        });
    }

    /// The honest termination cause after a boundary close failure. A
    /// session that already landed `Failed` keeps that cause verbatim;
    /// otherwise the adapter error is mapped with the same terminal-cause
    /// vocabulary the upstream session state machine uses.
    fn plugin_dock_close_failure_cause(
        dock: &PluginDock,
        sessions: &PluginEditorSessions,
        error: &PluginDockError,
    ) -> ruviform_plugin_host::SessionFailCause {
        use ruviform_plugin_host::SessionFailCause;

        if let Some(EditorSessionState::Failed { cause }) = dock.session_state(sessions) {
            return cause;
        }
        let op = match error {
            PluginDockError::Session(EditorSessionError::Ops(op)) | PluginDockError::Ops(op) => *op,
            _ => return SessionFailCause::Internal,
        };
        match op {
            EditorOpError::Unsupported => SessionFailCause::Unsupported,
            EditorOpError::LeaseRejected => SessionFailCause::LeaseInvalid,
            EditorOpError::Timeout => SessionFailCause::Timeout,
            EditorOpError::HostLost => SessionFailCause::HostLost,
            EditorOpError::WindowLost => SessionFailCause::WindowLost,
            EditorOpError::GraphicsLost => SessionFailCause::GraphicsLost,
            EditorOpError::Plugin => SessionFailCause::PluginFailed,
            EditorOpError::Io => SessionFailCause::Transport,
            _ => SessionFailCause::Internal,
        }
    }

    /// Converges every plugin dock at a project boundary. A live
    /// session first gets the graceful-close opportunity; any adapter
    /// refusal is then converged as a termination and force-retired so
    /// session/lease/slot state cannot leak into the next project.
    /// Project operations continue after this infallible teardown —
    /// leaking old-project editor resources into the new session is
    /// worse than reporting the boundary teardown through the honest
    /// terminal session state while it is still observable.
    pub(crate) fn converge_plugin_docks_for_project_boundary(&mut self) {
        let views: Vec<ViewInstanceId> = self.ui.plugin_docks.keys().copied().collect();
        for view in views {
            let close_error = {
                let Some(dock) = self.ui.plugin_docks.get_mut(&view) else {
                    continue;
                };
                let host = self.ui.plugin_editor_host.as_deref_mut();
                dock.close(&mut self.ui.plugin_sessions, host).err()
            };
            if let Some(error) = close_error
                && let Some(dock) = self.ui.plugin_docks.get_mut(&view)
            {
                let cause =
                    Self::plugin_dock_close_failure_cause(dock, &self.ui.plugin_sessions, &error);
                dock.notify_instance_terminated(&mut self.ui.plugin_sessions, cause);
                let _ = dock.close(&mut self.ui.plugin_sessions, None);
            }
            if let Some(dock) = self.ui.plugin_docks.get_mut(&view) {
                if let Some((window, slot)) = dock.slot_binding() {
                    let queue = Rc::clone(&self.ui.native_slot_projections);
                    push_projection(&queue, projection_unbind(view, window, slot));
                }
                dock.notify_window_lost(&mut self.ui.plugin_sessions);
            }
        }
        self.ui.plugin_docks.clear();
        // Session ids and generations are process-runtime identities.
        // A project boundary mints a fresh registry so no stale
        // generation or instance binding can be observed afterwards.
        self.ui.plugin_sessions = PluginEditorSessions::new();
    }

    /// Pumps plugin editor sessions at the app-owned non-RT boundary:
    /// deadline evaluation runs once for the shared registry, then each
    /// panel drains its own event queue exactly once and publishes the
    /// state projection those events produced. Panel ops already call
    /// `ui_pump`; the shell's tick lifecycle op reaches the same seam
    /// when no op is in flight.
    fn pump_plugin_dock_sessions(&mut self) {
        self.ui.plugin_sessions.tick_all();
        let mut drained = Vec::new();
        {
            let sessions = &mut self.ui.plugin_sessions;
            for (inst, dock) in &mut self.ui.plugin_docks {
                let events = dock.drain_session_events(sessions);
                if !events.is_empty() {
                    drained.push((*inst, events));
                }
            }
        }
        for (inst, events) in drained {
            let Some(dock) = self.ui.plugin_docks.get(&inst) else {
                continue;
            };
            let panel = plugin_dock_status_json(dock, &self.ui.plugin_sessions);
            let events: Vec<Value> = events
                .into_iter()
                .map(plugin_dock_session_event_json)
                .collect();
            self.push_notify(
                "syn.plugin_dock.state",
                json!({
                    "view_id": format!("view-{}", inst.get()),
                    "events": events,
                    "panel": panel,
                }),
            );
        }
    }

    /// Pumps both UI gateways, drains receipts/events into the outbox,
    /// and pushes bound subscription rows + changed meter/spectrum
    /// frames. Called by every UI op at its tail — the outbox always
    /// carries the full consequence of the op.
    pub fn ui_pump(&mut self) {
        self.ui_pump_with_control(Self::pump_control);
    }

    pub(crate) fn ui_pump_with_control<R>(&mut self, control: impl FnOnce(&mut Self) -> R) -> R {
        if let Some(AppControlRoute::Split(split)) = self.control_route() {
            let _ = split.poll_activation();
            let _ = split.collect();
        }
        self.poll_frozen_save_jobs();
        self.poll_directory_save_as_job();
        self.drain_plugin_catalog_work();
        let now = self.ui.clock.get();
        // The shared cell is the single clock source — the shell may
        // have advanced it since the last op, so re-sync the gateway
        // here rather than trusting the `set_ui_now` writer path.
        self.ui.controls.set_clock(now);
        // `pump` would consume the wire itself — drain first so the
        // frontend sees every receipt, then `deliver` each back into
        // the owning binding (the same work `pump` performs).
        for wr in self.ui.controls.drain_wire() {
            let view = wr.view.clone();
            let target = wr.target.clone();
            let receipt = wr.receipt.clone();
            self.push_notify(
                "syn.control.receipt",
                json!({
                    "view_id": view,
                    "target": target,
                    "receipt": receipt,
                }),
            );
            self.ui.controls.deliver(&view, &target, receipt);
        }
        self.ui.viz.pump(now);
        for ev in self.ui.viz.drain_events() {
            match ev {
                VizViewEvent::Viewport { .. } | VizViewEvent::Select { .. } => {
                    self.push_notify("syn.viz.event", json!({ "event": ev }));
                }
            }
        }
        self.reconcile_mixer_subscriptions();
        self.reconcile_control_delivery();
        self.reconcile_viz_surfaces();
        self.push_subscription_rows();
        self.push_surface_frames();
        self.capture_screen_state();
        // The parameter-notice leg runs before the control pump: a
        // drained `RescanRequested` must invalidate parameter
        // authority before the tick dispatches queued fast-control or
        // automation writes, or a write queued ahead of the notice
        // would still reach the stale binding/ParamId (synvelis#122).
        // The output-report/process-outcome legs keep their post-tick
        // position — draining them ahead of the tick would let
        // `record_reported` mark entries the tick has not staged yet,
        // and every tick's fresh automation entries would shadow the
        // `Reported` stage the observation feed projects (PC-C4).
        self.drain_control_param_notices();
        self.controller_learn_view_before_read();
        self.pump_controller_inputs();
        self.controller_learn_view_after_read();
        let result = control(self);
        self.drain_control_reports();
        // TIM-02: live MIDI input の pump は non-RT cadenceでのみ行う。
        // owner は現在の control generation から handle を毎回引き直し、
        // RT callback / engine run loop からは呼ばない。
        self.pump_live_midi_inputs();
        let _ = self.drain_control_observations();
        self.drain_probe();
        self.pump_plugin_dock_sessions();
        #[cfg(feature = "native")]
        self.pump_picture_preview();
        result
    }

    fn pump_control_delivery_projection(&mut self) {
        self.reconcile_control_delivery();
        self.push_subscription_rows();
        self.push_surface_frames();
    }

    /// PC-C4-04 control-cadence drive — one
    /// [`synvelis_player::RoutingControlDispatch::tick`] per pump:
    /// automation evaluation plus the fast-control queue drain,
    /// gated inside the dispatcher on the RT-observed active
    /// generation. The session's playback supplies the honest
    /// `(beat, media)` instant pair — no engine or no attached
    /// surface means nothing runs and `last_control_tick` stays
    /// `None`; no position is ever fabricated.
    pub(crate) fn pump_control(&mut self) {
        let Some(engine) = self.control_route() else {
            self.ui.last_control_tick = None;
            return;
        };
        let session = self.workspace.session();
        let control = session.control();
        let pos = control.playback().position;
        let position = control.clock_now();
        let project = session.project();
        let report = engine.tick(project, pos, position);
        self.ui.last_control_tick = report;
    }

    /// PC-C4 drain slice — one output-report and process-outcome pass
    /// per call through the composition-registered
    /// [`synvelis_player::PluginReportDrain`]
    /// ([`synvelis_player::RoutingControlDispatch::drain_output_reports`]
    /// plus outcomes): the engine vends the attached surface's
    /// generation-scoped endpoints and the RT-observed active
    /// generation, the drain maps host reports into the dispatch
    /// ledger, and the typed [`ReportDrainReport`] lands in
    /// `last_control_drain` for `syn.control.status`. Runs once per
    /// `ui_pump` *after* [`Self::pump_control`] — reports drained
    /// ahead of the tick would misattribute plugin echoes to entries
    /// the tick has not staged yet — while the parameter-notice leg
    /// runs on its own earlier cadence point through
    /// [`Self::drain_control_param_notices`].
    /// Non-RT only, the host drain may allocate. No engine, no
    /// attached surface, or no registered drain → nothing runs and
    /// `last_control_drain` keeps its last honest value; no report is
    /// fabricated. `pub` so deterministic drivers/fixtures can run
    /// one pass outside the pump.
    pub fn drain_control_reports(&mut self) {
        let (Some(engine), Some(drain)) = (self.control_route(), self.control_report_drain.clone())
        else {
            return;
        };
        let report = engine.drain_reports(&drain);
        if let Some(report) = report {
            self.note_control_drain(report);
        }
    }

    /// CTL-02 notice auto-sync — one
    /// [`synvelis_player::RoutingControlDispatch::drain_param_notices`]
    /// pass per call through the same composition-registered
    /// [`synvelis_player::PluginReportDrain`]: a drained
    /// `RescanRequested` re-queries the node's publication so
    /// structural invalidation fails writes closed before any later
    /// enumeration (synvelis#122). Runs once per `ui_pump` *before*
    /// [`Self::pump_control`] — the notice must invalidate parameter
    /// authority ahead of the tick's queued/automation write
    /// dispatch — and explicit calls share the same cadence. The
    /// typed [`ParamNoticeDrainReport`] lands in
    /// `last_control_notice_drain` for `syn.control.status` exposure.
    /// Non-RT only, the host drain may allocate. No engine, no
    /// attached surface, or no registered drain → nothing runs and
    /// `last_control_notice_drain` keeps its last honest value; no
    /// report is fabricated. `pub` so deterministic
    /// drivers/fixtures can run one pass outside the pump.
    pub fn drain_control_param_notices(&mut self) {
        let (Some(engine), Some(drain)) = (self.control_route(), self.control_report_drain.clone())
        else {
            return;
        };
        let report = {
            let project = self.workspace.session().project();
            engine.drain_notices(&drain, project)
        };
        if let Some(report) = report {
            self.ui.last_control_notice_drain = Some(report);
        }
    }

    /// PC-C4 observe-engine-wiring — drains the per-block
    /// [`synvelis_player::RoutingControlDispatch::observe_block`]
    /// cycles [`crate::SessionRoutingEngine::run`] buffered (one merged
    /// [`DispatchCycle`] per processed block, in order) and feeds
    /// each through [`Self::feed_control_cycle`]. Returns the number
    /// of `Reported`-stage observations that crossed into the
    /// workspace plugin-report channel. Runs at the `ui_pump` tail on
    /// the same cadence as [`Self::drain_control_reports`] — the
    /// drain moves host reports into the dispatch ledger first, so a
    /// report the plugin produced during a block can surface as
    /// `Reported` on the next observed block. No engine → nothing
    /// drains. `pub` so deterministic drivers/fixtures can run one
    /// pass outside the pump.
    #[must_use]
    pub fn drain_control_observations(&mut self) -> usize {
        let Some(engine) = self.control_route() else {
            return 0;
        };
        let cycles = engine.drain_observations();
        let mut fed = 0usize;
        for cycle in cycles {
            fed += self.feed_control_cycle(&cycle);
        }
        fed
    }

    /// The last control-tick report driven by [`Self::ui_pump`] —
    /// `None` when no engine/surface is attached. Session-scoped
    /// evidence for consumers that need the gate/delivery counters.
    #[must_use]
    pub fn last_control_tick(&self) -> Option<TickReport> {
        self.ui.last_control_tick.clone()
    }

    /// The last `drain_output_reports` report driven by
    /// [`Self::ui_pump`]/[`Self::drain_control_reports`] — the typed
    /// counters `syn.control.status.drain` exposes verbatim.
    /// `Default` (`attached: false`) until the first pass runs.
    #[must_use]
    pub fn last_control_drain(&self) -> ReportDrainReport {
        self.ui.last_control_drain.clone()
    }

    /// Submits a point-in-time fast-control write through the
    /// attached routing engine's control surface (PC-C4-04) —
    /// delivered immediately while the surface's generation is
    /// RT-active, queued (bounded) otherwise. Returns `None` when no
    /// engine or surface is attached. Non-RT only.
    #[must_use]
    pub fn control_fast_control(&self, write: FastControlWrite) -> Option<FastControlOutcome> {
        let engine = self.control_route()?;
        let project = self.workspace.session().project();
        engine.fast_control(project, write)
    }

    /// PC-C4-04 observation bridge — feeds `Reported`-stage dispatch
    /// observations into the workspace control session's
    /// plugin-report channel ([`synvelis_workspace::ControlSession::
    /// feed_plugin_report`]). Only `Reported` carries a
    /// plugin-reported value: `Scheduled`/`Dispatched` values are
    /// host-resolved and `Dropped`/`Unavailable` carry none, so every
    /// other stage is skipped rather than relabeled. The stamp is
    /// `Estimated` — the report's measurement instant is
    /// backend-estimated, which keeps `observation_state` honest
    /// (`Stale`, never `Live`/`Captured` on borrowed evidence).
    ///
    /// Returns the number of observations fed; per-target feed
    /// refusals (unknown target, out-of-domain value) are skipped —
    /// the surface's own typed evidence already records why the
    /// target exists or not.
    pub fn feed_control_cycle(&mut self, cycle: &DispatchCycle) -> usize {
        let mut fed = 0usize;
        for (target, obs) in &cycle.observations {
            if obs.stage != DispatchStage::Reported {
                continue;
            }
            let Some(value) = obs.value else {
                continue;
            };
            let value = value.get();
            let stamp = MediaTimestamp::estimated(obs.position);
            self.workspace
                .session_mut()
                .control_with(|control, project| {
                    if control
                        .feed_plugin_report(project, *target, value, stamp)
                        .is_ok()
                    {
                        fed += 1;
                    }
                });
        }
        fed
    }

    /// Records the latest
    /// [`synvelis_player::RoutingControlDispatch::drain_output_reports`]
    /// report for `syn.control.status` exposure (PC-C4-06). The drain
    /// is driven through the composition-registered
    /// [`synvelis_player::PluginReportDrain`] — `ui_pump` runs one
    /// pass per cycle and [`Self::drain_control_reports`] runs an
    /// explicit pass; this stores the typed counters verbatim and
    /// never derives or fabricates a report.
    pub fn note_control_drain(&mut self, report: ReportDrainReport) {
        self.ui.last_control_drain = report;
    }

    /// SF-04 slice 4 drain hook — the *only* session path that pulls
    /// runtime probe events into `ControlTrace.observed` slots. Runs
    /// at the `ui_pump` tail whenever a routing engine is attached;
    /// `ControlSession::probe_drain` stays the single drain owner and
    /// its report lands in [`UiOpsState::last_probe_drain`] for
    /// `syn.probe.state`. No engine → no port → nothing drains and no
    /// observation is fabricated.
    fn drain_probe(&mut self) {
        let Some(engine) = self.routing_engine.clone() else {
            return;
        };
        self.ui.last_probe_drain = engine
            .with_probe_port(|port| self.workspace.session_mut().control_mut().probe_drain(port));
    }

    /// Keeps the main view's strip-toggle subscriptions in step with
    /// the project (synvelis#112 slice 3): the master strip's seeded
    /// `Mute`/`Solo` targets are discovered from the control model —
    /// never hard-coded — and subscribed on first sight. The targets
    /// are well-known and cannot be removed, so the desired set is
    /// stable for a session; view close already drops per-view subs
    /// and there is deliberately no unsubscribe path here. Runs
    /// before [`Self::push_subscription_rows`] so a freshly
    /// subscribed target's first projection row lands in the same
    /// pump.
    fn reconcile_mixer_subscriptions(&mut self) {
        let view = main_view_id();
        if self
            .ui
            .views
            .get(&view)
            .is_none_or(|entry| entry.window.is_none())
        {
            return;
        }
        let desired = mixer_strip_targets(&self.workspace.session().project().control);
        for target in [desired.mute_target, desired.solo_target, desired.pan_target]
            .into_iter()
            .flatten()
            .chain(desired.send_level_targets)
        {
            if self
                .ui
                .subscriptions
                .contains(&(view.clone(), target.clone()))
            {
                continue;
            }
            let session = self.workspace.session();
            if self.ui.controls.subscribe(session, &view, &target).is_ok() {
                self.ui.subscriptions.insert((view.clone(), target));
            }
        }
    }

    /// Keeps the main view's `syn.viz.*` surfaces bound to their
    /// canonical sources (synvelis#112 slice 4): the Arrangement
    /// waveform follows the view's primary clip selection — falling
    /// back to the first arrangement clip, then to the honest
    /// unbound source — and the Mixer meter binds `meter:master`.
    /// Compare-and-bind: a changed desired source rebinds the surface
    /// (fresh bounded query under the `syn.viz.bind` contract), an
    /// unchanged one is left alone, and a view detach drops the
    /// surfaces so the next attach rebinds. Runs before
    /// [`Self::push_surface_frames`]/[`Self::capture_screen_state`]
    /// so the same pump sees the landed rows.
    fn reconcile_viz_surfaces(&mut self) {
        let view = main_view_id();
        if self
            .ui
            .views
            .get(&view)
            .is_none_or(|entry| entry.window.is_none())
        {
            return;
        }
        let waveform_source = self
            .desired_waveform_source()
            .unwrap_or_else(|| WAVEFORM_UNBOUND_SOURCE.to_string());
        let waveform_bound = self
            .ui
            .viz
            .waveform_row(&view, WAVEFORM_SURFACE)
            .is_some_and(|row| row.source == waveform_source);
        if !waveform_bound
            && self
                .ui
                .viz
                .bind_waveform(&view, WAVEFORM_SURFACE, waveform_source, DEFAULT_PLOT_PX)
                .is_ok()
        {
            self.ui
                .surfaces
                .insert((view.clone(), WAVEFORM_SURFACE.to_string()));
        }
        let meter_source = meter_master_target();
        let meter_bound = self
            .ui
            .viz
            .meter_row(&view, METER_SURFACE)
            .is_some_and(|row| row.source == meter_source);
        if !meter_bound
            && self
                .ui
                .viz
                .bind_meter(&view, METER_SURFACE, meter_source)
                .is_ok()
        {
            self.ui
                .surfaces
                .insert((view.clone(), METER_SURFACE.to_string()));
            // A (re)bound meter surface starts a fresh level history —
            // frames from a previous binding never bleed across.
            self.ui
                .meter_levels
                .remove(&(view.clone(), METER_SURFACE.to_string()));
        }
    }

    /// The canonical `waveform:` source the Arrangement waveform
    /// should show: the view's primary clip selection first (the same
    /// `ObjectSelections` `syn.view.select` writes), then the first
    /// arrangement clip as the deterministic fallback. `None` when
    /// the project has no resolvable clip.
    fn desired_waveform_source(&self) -> Option<VizSourceId> {
        if let Ok(state) = self.workspace.state(main_view_instance())
            && let Some(SemanticTarget::Clip(clip)) = state.object_selections.primary()
        {
            return Some(waveform_clip_target(&clip));
        }
        self.arrangement_rows()
            .first()
            .and_then(|row| ClipId::from_tagged(&row.clip).ok())
            .map(|clip| waveform_clip_target(&clip))
    }

    /// Captures the main view's resolved `syn.viz.*` surface payloads
    /// into [`VizScreenState`] — the `Waveform`/`Meter` spec data the
    /// screen cell carries to `ViewHost::update` (synvelis#112
    /// slice 4). Read-only projection of `VizUi` rows plus the meter
    /// level history; never fabricates bins for an absent source.
    fn capture_viz_state(&self) -> VizScreenState {
        let view = main_view_id();
        VizScreenState {
            waveform: self.waveform_screen_state(&view, WAVEFORM_SURFACE),
            meter: self.meter_screen_state(&view, METER_SURFACE),
        }
    }

    /// Projects the bound waveform surface's `WaveformRow` into spec
    /// payload — axis-unit `WaveformView` bins/samples converted to
    /// frame units through the source meta (seconds need the
    /// declared `sample_rate`; without it the payload stays empty
    /// rather than guessing a rate).
    fn waveform_screen_state(&self, view: &str, surface: &str) -> WaveformScreenState {
        let empty = WaveformScreenState::default();
        let Some(row) = self.ui.viz.waveform_row(view, surface) else {
            return empty;
        };
        let status = viz_status_text(&row.status, row.view_stale);
        let Some(meta) = row.meta.clone() else {
            return WaveformScreenState { status, ..empty };
        };
        // Seconds-axis sources must declare their rate — converting
        // with an assumed one would fabricate frame positions.
        if meta.axis == WaveformAxis::Seconds && meta.sample_rate.is_none() {
            return WaveformScreenState { status, ..empty };
        }
        let rate = meta.sample_rate.unwrap_or(48_000);
        let mut channel_bins = row
            .view
            .as_ref()
            .map_or_else(Vec::new, |v| waveform_view_bins(v, meta.axis, rate));
        // The spec contract pins `channel_bins.len() == channels` —
        // pad/truncate to the declared channel count honestly (missing
        // channels render as empty bins, never invented data).
        channel_bins.resize(meta.channels.max(1), Vec::new());
        channel_bins.truncate(meta.channels.max(1));
        let frames = axis_unit_to_frames(meta.extent, meta.axis, rate).map_or(0, frame_edge);
        let to_frame = |v: f64| axis_unit_to_frames(v, meta.axis, rate).map_or(0, frame_edge);
        let viewport = row.span.map_or_else(
            || 0..frames.min(1),
            |span| to_frame(span.start)..to_frame(span.end).max(to_frame(span.start)),
        );
        WaveformScreenState {
            sample_rate: rate,
            channels: meta.channels.max(1),
            frames,
            viewport,
            channel_bins,
            status,
        }
    }

    /// Projects the bound meter surface's `MeterRow` plus the bounded
    /// level history into spec payload — one [`MeterBin`] per
    /// recorded frame per channel, oldest dropped first when the
    /// total would exceed `MAX_METER_BINS`.
    fn meter_screen_state(&self, view: &str, surface: &str) -> MeterScreenState {
        let empty = MeterScreenState::default();
        let Some(row) = self.ui.viz.meter_row(view, surface) else {
            return empty;
        };
        let status = if row.stale {
            "stale".to_string()
        } else {
            viz_status_text(&row.status, false)
        };
        let channels = row
            .meta
            .as_ref()
            .map_or_else(
                || row.frame.as_ref().map_or(1, |f| f.channels.len()),
                |m| m.channels,
            )
            .max(1);
        let key = (view.to_string(), surface.to_string());
        let history = self.ui.meter_levels.get(&key);
        let depth = history.map_or(0, VecDeque::len);
        // Keep the newest frames that fit the spec bound.
        let keep = (MAX_METER_BINS / channels).clamp(1, METER_HISTORY_CAP);
        let skip = depth.saturating_sub(keep);
        let shown = depth.saturating_sub(skip);
        let channel_levels: Vec<Vec<MeterBin>> = (0..channels)
            .map(|ch| {
                history.map_or_default(|hist| {
                    hist.iter()
                        .skip(skip)
                        .enumerate()
                        .map(|(i, frame_channels)| {
                            let level = frame_channels.get(ch);
                            MeterBin {
                                start: i as u64,
                                end: i as u64 + 1,
                                peak: level.map_or(f64::NAN, |l| l.peak),
                                rms: level.map_or(f64::NAN, |l| l.rms),
                                count: u64::from(
                                    level.is_some_and(|l| l.peak.is_finite() || l.rms.is_finite()),
                                ),
                            }
                        })
                        .collect()
                })
            })
            .collect();
        MeterScreenState {
            channels,
            viewport: 0..shown as u64,
            channel_levels,
            status,
        }
    }

    /// Captures the main view's display state out of the `ControlsUi`
    /// projection rows into the shared [`MainScreenState`] cell — the
    /// transport readout (`TransportRow.observed`) and the inspector
    /// breakdown (`StripRow.observed` of the first subscribed param
    /// target, target-sorted for determinism). Runs at the tail of
    /// every `ui_pump`, after subscriptions have re-projected, so the
    /// cell always mirrors the last landed truth — never a request or
    /// a preview (synvelis#112 slice 1).
    pub(crate) fn capture_screen_state(&self) {
        let view = main_view_id();
        let wants_transport =
            self.ui.subscriptions.iter().any(|(v, t)| {
                v == &view && (t == TRANSPORT_TARGET || t == TRANSPORT_POSITION_TARGET)
            });
        let mut transport = TransportScreenState::default();
        if wants_transport
            && let Some(observed) = self
                .ui
                .controls
                .transport_row(&view)
                .and_then(|row| row.observed)
        {
            // Same seconds conversion the seek's `display_value` uses —
            // beat position under the project tempo map.
            let tempo = TickTimeMapping::new(&self.workspace.session().project().tempo_map).ok();
            transport.status = Some(format!("{:?}", observed.status));
            transport.position_seconds = tempo
                .as_ref()
                .and_then(|t| t.beat_to_seconds(observed.position.to_beat()).ok());
            transport.loop_enabled = observed.loop_range.is_some();
        }
        let mut inspector = InspectorScreenState::default();
        // Entity inspection (synvelis#112 slice 4): the view's
        // `inspection_focus` target — driven by `syn.view.select` on
        // Arrangement row selection — takes precedence over the
        // parameter breakdown. Selection (`object_selections`) and
        // inspection (`inspection_focus`) stay distinct workspace
        // states; only the Inspector *display* follows the inspected
        // target. While nothing is inspected the slice-1 parameter
        // breakdown is preserved.
        let inspected = self
            .workspace
            .state(main_view_instance())
            .ok()
            .and_then(|state| state.inspection_focus.target);
        if let Some(target) = inspected {
            inspector.target = Some(semantic_target_tag(target));
            inspector.rows = semantic_inspector_rows(
                self.workspace.session().project(),
                target,
                &self.arrangement_rows(),
                if let SemanticTarget::Clip(id) = target {
                    self.smpte_clip_status(id)
                        .as_ref()
                        .map(crate::engine::SmpteClipDelivery::label)
                } else {
                    None
                },
            );
        } else {
            // Boolean strip toggles (slice 3) are mixer controls, not
            // inspector candidates. Continuous Pan/SendLevel targets remain
            // role-neutral inspector parameter rows when subscribed.
            let strip_toggles: HashSet<String> = {
                let mixer = mixer_strip_targets(&self.workspace.session().project().control);
                [mixer.mute_target, mixer.solo_target]
                    .into_iter()
                    .flatten()
                    .collect()
            };
            let mut param_targets: Vec<String> = self
                .ui
                .subscriptions
                .iter()
                .filter(|(v, t)| {
                    v == &view
                        && t != TRANSPORT_TARGET
                        && t != TRANSPORT_POSITION_TARGET
                        && !strip_toggles.contains(t)
                })
                .map(|(_, t)| t.clone())
                .collect();
            param_targets.sort();
            for target in param_targets {
                let Some(observed) = self
                    .ui
                    .controls
                    .strip_row(&view, &target)
                    .and_then(|row| row.observed)
                else {
                    continue;
                };
                inspector.target = Some(target);
                inspector.rows = inspector_rows(&observed);
                break;
            }
        }
        let signal_flow_probes = self.signal_flow_probe_rows();
        let mixer_delivery = self.mixer_delivery_rows();
        let session = self.workspace.session();
        let render_runtime =
            crate::render_availability::runtime_from_route(session, self.control_route());
        let mut screen = self.main_screen.borrow_mut();
        self.refresh_plugin_catalog_screen(&mut screen);
        screen.transport = transport;
        screen.inspector = inspector;
        screen.mixer_delivery = mixer_delivery;
        screen.signal_flow_probes = signal_flow_probes;
        crate::render_availability::update(
            &mut screen.render_availability,
            session,
            render_runtime,
        );
        screen.viz = self.capture_viz_state();
        screen.track_freeze_panel = Some(Rc::new(self.track_freeze_projection()));
    }

    /// The main view's probe subscription rows for the Signal Flow
    /// tab (SF-05 slice3) — its leases projected with the shared
    /// binding's requested mode/resolve state and the holder/capture
    /// principals verbatim. Read-only session state: empty without an
    /// engine or leases, never fabricated, and it mutates no
    /// project/DSP state.
    fn signal_flow_probe_rows(&self) -> Vec<SignalFlowProbeRow> {
        let Some(engine) = self.routing_engine.as_ref() else {
            return Vec::new();
        };
        let subscriber = main_view_instance();
        engine.with_probe_port(|port| {
            let control = self.workspace.session().control();
            control
                .probe_subscriber_keys(subscriber)
                .into_iter()
                .map(|key| {
                    let binding = port.probe_bindings().get(&key);
                    SignalFlowProbeRow {
                        point: serde_json::to_string(&key.point)
                            .unwrap_or_else(|_| format!("{key:?}")),
                        kind: format!("{:?}", key.kind),
                        mode: binding
                            .map_or_else(|| "—".to_string(), |b| format!("{:?}", b.requested_mode)),
                        state: binding
                            .map_or_else(|| "—".to_string(), |b| format!("{:?}", b.state)),
                        holders: control
                            .probe_lease_holders(key)
                            .into_iter()
                            .map(probe_principal_str)
                            .collect::<Vec<_>>()
                            .join(", "),
                        capture_owner: control
                            .probe_capture_owner(key)
                            .map_or_else(|| "—".to_string(), probe_principal_str),
                    }
                })
                .collect()
        })
    }

    /// Bound subscription rows — the projection channel. `observed`
    /// carries the upstream `StateProjection` shape (`revision` +
    /// `value` + `provenance`) so the frontend's `observe` can apply
    /// its own revision guard without a second format.
    /// Clears session-scoped delivery write/display evidence before an
    /// engine replacement. The workspace projection is re-broadcast as
    /// unknown rather than carrying the previous engine's evidence.
    pub(crate) fn clear_control_delivery_evidence(&mut self) {
        self.ui.control_delivery_writes.clear();
        let session = self.workspace.session();
        self.ui
            .controls
            .sync_param_delivery(session, BTreeMap::new());
    }

    /// Current generation pins for control-delivery display. `None`
    /// means no surface exists, so display evidence must be cleared.
    fn control_delivery_pins(&self) -> Option<(u64, Option<u64>, Option<u64>)> {
        let engine = self.control_route()?;
        Some((
            engine.generation()?,
            engine.source_map_generation(),
            engine.active_generation(),
        ))
    }

    /// Recomputes delivery display evidence and synchronizes it into
    /// the workspace projection owner. Generation-pinned write evidence
    /// that no longer belongs to the current surface is dropped; no
    /// engine/surface clears every session-scoped entry.
    fn reconcile_control_delivery(&mut self) {
        let pins = self.control_delivery_pins();
        match pins {
            Some((surface_generation, source_map_generation, _)) => {
                self.ui.control_delivery_writes.retain(|_, write| {
                    write.surface_generation == surface_generation
                        && write.source_map_generation == source_map_generation
                });
            }
            None => self.ui.control_delivery_writes.clear(),
        }
        let statuses = self.control_delivery_statuses(pins);
        let session = self.workspace.session();
        self.ui.controls.sync_param_delivery(session, statuses);
    }

    /// Delivery statuses for targets the product surface displays:
    /// explicit subscriptions plus the Mixer strip fader/toggles.
    fn control_delivery_statuses(
        &self,
        pins: Option<(u64, Option<u64>, Option<u64>)>,
    ) -> BTreeMap<ParameterTargetId, ControlDeliveryStatus> {
        let project = self.workspace.session().project();
        let mut targets = BTreeSet::new();
        for (_, target) in &self.ui.subscriptions {
            if let Ok(target) = ParameterTargetId::from_tagged(target) {
                targets.insert(target);
            }
        }
        if let Ok(gain) = ParameterTargetId::from_tagged(&mixer_gain_target()) {
            targets.insert(gain);
        }
        let mixer = mixer_strip_targets(&project.control);
        for target in [mixer.mute_target, mixer.solo_target, mixer.pan_target]
            .into_iter()
            .flatten()
            .chain(mixer.send_level_targets)
        {
            if let Ok(target) = ParameterTargetId::from_tagged(&target) {
                targets.insert(target);
            }
        }
        targets
            .into_iter()
            .filter(|target| project.control.targets.contains_key(target))
            .map(|target| (target, self.control_delivery_status(target, pins)))
            .collect()
    }

    /// Resolves one target's display status from typed host-param
    /// evidence and generation-pinned fast-control outcome evidence.
    fn control_delivery_status(
        &self,
        target: ParameterTargetId,
        pins: Option<(u64, Option<u64>, Option<u64>)>,
    ) -> ControlDeliveryStatus {
        let Some((surface_generation, source_map_generation, active_generation)) = pins else {
            return ControlDeliveryStatus::default();
        };
        let project = self.workspace.session().project();
        let host = self.control_route().and_then(|engine| {
            engine
                .with_dispatch(|dispatch| {
                    binding_evidence(
                        project,
                        dispatch,
                        source_map_generation,
                        active_generation,
                        target,
                    )
                    .ok()
                })
                .flatten()
        });
        let mut status = host.map_or_else(
            || ControlDeliveryStatus {
                generation: Some(surface_generation),
                active_generation,
                ..ControlDeliveryStatus::default()
            },
            |evidence| {
                host_delivery_status(
                    evidence.delivery(),
                    Some(surface_generation),
                    active_generation,
                )
            },
        );
        if let Some(write) = self.ui.control_delivery_writes.get(&target)
            && write.surface_generation == surface_generation
            && write.source_map_generation == source_map_generation
        {
            match write.outcome {
                FastControlOutcome::Blocked(kind) => {
                    status = ControlDeliveryStatus {
                        state: ControlDeliveryState::Blocked,
                        generation: Some(surface_generation),
                        active_generation,
                        pinned_generation: status.pinned_generation,
                        queue_depth: None,
                        block_kind: Some(delivery_block_kind(kind)),
                        detail: Some(delivery_write_detail(write)),
                        trace_key: status.trace_key,
                    };
                }
                FastControlOutcome::Queued { depth }
                    if active_generation != Some(surface_generation) =>
                {
                    status.state = ControlDeliveryState::Pending;
                    status.queue_depth = Some(depth as u64);
                    status.block_kind = None;
                    status.detail = Some(delivery_write_detail(write));
                }
                FastControlOutcome::Delivered if active_generation == Some(surface_generation) => {
                    status.state = ControlDeliveryState::Observed;
                    status.queue_depth = None;
                    status.block_kind = None;
                    status.detail = Some(delivery_write_detail(write));
                }
                _ => {}
            }
        }
        status.trace_key = self
            .control_route()
            .and_then(|engine| engine.trace_key(target));
        status
    }

    /// Mixer strip delivery rows — gain plus whichever channel toggles
    /// the project exposes. Rows remain `unknown` before projection
    /// evidence lands; silence is never displayed as success.
    fn mixer_delivery_rows(&self) -> Vec<MixerDeliveryRow> {
        let view = main_view_id();
        let mixer = mixer_strip_targets(&self.workspace.session().project().control);
        mixer_delivery_row_specs(&mixer)
            .into_iter()
            .map(|(key, label, target)| {
                let delivery = self
                    .ui
                    .controls
                    .strip_row(&view, &target)
                    .and_then(|row| row.observed)
                    .map_or_default(|projection| projection.delivery);
                MixerDeliveryRow {
                    key,
                    label,
                    target,
                    status: delivery.state.as_str().to_string(),
                    detail: delivery_detail_text(&delivery),
                }
            })
            .collect()
    }

    fn push_subscription_rows(&mut self) {
        let subs: Vec<(String, String)> = self.ui.subscriptions.iter().cloned().collect();
        let tempo = TickTimeMapping::new(&self.workspace.session().project().tempo_map).ok();
        for (view, target) in subs {
            let Some(snap) = self.ui.controls.binding(&view, &target) else {
                continue;
            };
            let kind = if target == TRANSPORT_TARGET || target == TRANSPORT_POSITION_TARGET {
                "transport"
            } else {
                "param"
            };
            // The transport seekbar's controlled value is seconds (the
            // beat position converted under the project tempo map); the
            // raw transport object stays in `observed` for other readers.
            // Param projections carry the multi-key evaluation object,
            // which `projection_value_input` cannot decode — the
            // controlled display contract is the normalized domain, so
            // the adapter emits it as a single-key `{"normalized": …}`
            // (the same unit gesture commits write back).
            let display_value = match snap.last_observed.as_ref().map(|o| &o.value) {
                Some(synvelis_workspace::controls_ui::ProjectionValue::Transport(p))
                    if target == TRANSPORT_POSITION_TARGET =>
                {
                    tempo
                        .as_ref()
                        .and_then(|t| t.beat_to_seconds(p.position.to_beat()).ok())
                        .map(Value::from)
                }
                Some(synvelis_workspace::controls_ui::ProjectionValue::Parameter(p)) => {
                    Some(json!({ "normalized": p.breakdown.evaluation.host_normalized }))
                }
                _ => None,
            };
            let observed = snap.last_observed.as_ref().map(|o| {
                let value = match &o.value {
                    synvelis_workspace::controls_ui::ProjectionValue::Parameter(p) => {
                        let e = &p.breakdown.evaluation;
                        json!({
                            "plain": e.host_plain,
                            "normalized": e.host_normalized,
                            "base": e.base,
                            "automation": e.automation,
                            "reference": e.reference,
                            "reference_source": format!("{:?}", e.reference_source),
                            "read_only": p.read_only,
                            "mode": format!("{:?}", p.breakdown.mode),
                            "arm": format!("{:?}", p.breakdown.arm),
                            "observation": format!("{:?}", p.breakdown.observation),
                            "capability": p.breakdown.capability.is_some(),
                            "delivery": delivery_status_json(&p.delivery),
                        })
                    }
                    synvelis_workspace::controls_ui::ProjectionValue::Transport(p) => {
                        json!({
                            "status": format!("{:?}", p.status),
                            "position": format!("{}", p.position),
                            "loop_range": p
                                .loop_range
                                .map(|(a, b)| format!("{a}..{b}")),
                            "record_enabled": p.record_enabled,
                            "recording_active": p.recording_active,
                        })
                    }
                };
                // `provenance` is optional on the upstream
                // `StateProjection` — absent, never null.
                let mut observed = serde_json::Map::new();
                observed.insert("revision".to_owned(), Value::from(o.revision));
                observed.insert("value".to_owned(), value);
                if let Some(p) = &o.provenance {
                    observed.insert("provenance".to_owned(), Value::from(p.clone()));
                }
                Value::Object(observed)
            });
            self.push_notify(
                "syn.control.projection",
                json!({
                    "view_id": view,
                    "target": target,
                    "row": {
                        "kind": kind,
                        "phase": snap.phase,
                        "generation": snap.generation,
                        "attached": snap.attached,
                        "subscribed": snap.subscribed,
                        "timed_out": snap.timed_out,
                        "preview": snap.preview,
                        "last_receipt": snap.last_receipt,
                        "observed": observed,
                        "display_value": display_value,
                        "observed_seq": snap.observed_seq,
                    },
                }),
            );
        }
    }

    /// Latest-wins meter/spectrum frame pushes for bound surfaces.
    fn push_surface_frames(&mut self) {
        let keys: Vec<(String, String)> = self.ui.surfaces.iter().cloned().collect();
        for (view, surface) in keys {
            let (seq, frame) = if let Some(r) = self.ui.viz.meter_row(&view, &surface) {
                (r.frame.as_ref().map(|f| f.sequence), "meter")
            } else if let Some(r) = self.ui.viz.spectrum_row(&view, &surface) {
                (r.frame.as_ref().map(|f| f.sequence), "spectrum")
            } else {
                continue;
            };
            let Some(seq) = seq else { continue };
            if self
                .ui
                .frame_seq
                .get(&(view.clone(), surface.clone()))
                .is_some_and(|&s| s >= seq)
            {
                continue;
            }
            self.ui
                .frame_seq
                .insert((view.clone(), surface.clone()), seq);
            // Meter level history feeds the `Meter` spec payload
            // (synvelis#112 slice 4) — bounded per surface, reset on
            // rebind and dropped with the view on detach/close.
            if frame == "meter"
                && let Some(channels) = self
                    .ui
                    .viz
                    .meter_row(&view, &surface)
                    .and_then(|r| r.frame)
                    .map(|f| f.channels)
            {
                let hist = self
                    .ui
                    .meter_levels
                    .entry((view.clone(), surface.clone()))
                    .or_default();
                hist.push_back(channels);
                while hist.len() > METER_HISTORY_CAP {
                    hist.pop_front();
                }
            }
            let payload = if frame == "meter" {
                self.ui
                    .viz
                    .meter_row(&view, &surface)
                    .and_then(|r| r.frame.map(|f| json!({ "frame": f })))
            } else {
                self.ui
                    .viz
                    .spectrum_row(&view, &surface)
                    .and_then(|r| r.frame.map(|f| json!({ "frame": f })))
            };
            if let Some(p) = payload {
                self.push_notify(
                    "syn.viz.frame",
                    json!({
                        "view_id": view,
                        "surface_id": surface,
                        "kind": frame,
                        "frame": p["frame"],
                    }),
                );
            }
        }
    }

    // -- syn.view.* --------------------------------------------------------

    /// UI half of a dock move — both gateways re-attach (implicit
    /// detach(dock-transfer) + generation bump) and the app registry
    /// records the new owner window. Never touches workspace state.
    fn ui_bind_view(&mut self, view: &str, window: &str) {
        let session = self.workspace.session_mut();
        self.ui.controls.attach_view(session, view, window);
        self.ui.viz.attach_view(view, window);
        self.ui.views.insert(
            view.to_string(),
            ViewEntry {
                window: Some(window.to_string()),
            },
        );
    }

    /// Dock-domain resolution for `syn.view.*`/`syn.window.dock_*`:
    /// `Ok(Some)` for the composition root's registered views
    /// ([`dock_view_info`]) *and* for any `view-{n}` the workspace
    /// registry adopted (VCS History and future spawnable surfaces —
    /// their descriptor is the metadata: kind/title verbatim, no
    /// control subscriptions), `Ok(None)` for ids outside the dock
    /// domain (legacy UI-only path), `Err` for `view-{n}`-shaped ids
    /// with neither — those must never reach "UI attached but dock
    /// unregistered".
    fn dock_domain_view(&self, view: &str) -> Result<Option<DockViewInfo>, ErrorBody> {
        let Some(inst) = parse_view_instance(view) else {
            return Ok(None);
        };
        if let Some(info) = dock_view_info(view) {
            return Ok(Some(info));
        }
        match self.workspace.registry().descriptor(inst) {
            Some(d) => Ok(Some(DockViewInfo {
                instance: inst,
                kind: d.kind,
                title: d.title.clone(),
                targets: Vec::new(),
            })),
            None => Err(invalid(format!(
                "view {view} has no dock metadata — register it in screens.rs or adopt it first"
            ))),
        }
    }

    /// Rebinds the UI side of `view` to whatever the dock currently
    /// says owns it — `Some(window)` re-attaches, `None` (detached
    /// pool) detaches. Restores UI after a failed dock move.
    fn ui_sync_view_owner(&mut self, view: &str, inst: ViewInstanceId) {
        let owner = self.workspace.dock().owner_of(inst).map(|w| w.to_string());
        let current = self.ui.views.get(view).and_then(|e| e.window.clone());
        if current == owner {
            return;
        }
        if let Some(w) = owner {
            self.ui_bind_view(view, &w);
        } else {
            let session = self.workspace.session_mut();
            self.ui
                .controls
                .detach_view(session, view, &GestureCancelReason::Unmount);
            self.ui.viz.detach_view(view);
            if let Some(e) = self.ui.views.get_mut(view) {
                e.window = None;
            }
        }
    }

    /// `syn.view.attach` — attaches `view` on `window` to both UI
    /// gateways; returns the view's live generation.
    ///
    /// Dock-domain views (`view-{n}` with registered metadata) first
    /// update the workspace dock — adopt on first attach, one-shot
    /// `move_view` afterwards — so a dock rejection never leaves a
    /// half-bound view. While a `DockMove::AwaitingWindow` saga is
    /// pending, only the destination attach is allowed and it is
    /// UI-only (the dock placement commits later).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_view_attach(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let window = str_param(params, "window_id")?.to_owned();
        let info = self.dock_domain_view(&view)?;
        if let Some(info) = &info {
            self.dock_view_attach(&view, info, &window)?;
        }
        // Both gateways handle re-attach internally (dock-transfer
        // detach + generation bump) — no pre-detach here.
        self.ui_bind_view(&view, &window);
        self.ui_pump();
        let (gen_c, gen_v) = (
            self.ui.controls.view_state(&view).map_or(0, |(_, g, _)| g),
            self.ui.viz.generation(&view).unwrap_or(0),
        );
        self.push_notify(
            "syn.view.state",
            json!({ "view_id": view, "attached": true }),
        );
        Ok(json!({
            "view_id": view,
            "generation": gen_c,
            "viz_generation": gen_v,
            "attached": true,
            // The shell mirrors this flag: dock-domain views pool on
            // detach/window-destroy instead of taking the legacy
            // close replay. Static `dock_view_info` cannot answer
            // for registry-adopted views (VCS History), so the fact
            // travels in the result.
            "dock_domain": info.is_some(),
        }))
    }

    /// Workspace half of `syn.view.attach` for dock-domain views —
    /// runs before the UI attach so a dock rejection never leaves a
    /// half-bound view.
    fn dock_view_attach(
        &mut self,
        view: &str,
        info: &DockViewInfo,
        window: &str,
    ) -> Result<(), ErrorBody> {
        let inst = info.instance;
        let win = parse_window_id(window)
            .ok_or_else(|| invalid(format!("params.window_id must be \"w{{n}}\", got {window}")))?;
        match self.ui.dock_moves.get(view) {
            Some(DockMove::AwaitingWindow {
                window: pending, ..
            }) => {
                // The saga's UI-first attach: allowed only toward the
                // destination the shell named on the window's
                // lifecycle — every other window (and any attach
                // before the destination exists) is busy-rejected.
                if *pending != Some(win) {
                    return Err(invalid(format!(
                        "view {view} has a pending dock move to a new window"
                    )));
                }
                return Ok(());
            }
            Some(DockMove::Prepared { .. }) => {
                return Err(invalid(format!("view {view} has a pending dock move")));
            }
            None => {}
        }
        if self.workspace.dock().is_transferring(inst) {
            return Err(invalid(format!("view {view} is transferring")));
        }
        if !self.workspace.registry().contains(inst) {
            self.workspace
                .adopt_view(
                    inst,
                    info.kind,
                    info.title.as_str(),
                    Some(DockTarget::Window(win)),
                )
                .map_err(|e| dock_err(&e))?;
        } else if self.workspace.dock().owner_of(inst) != Some(win) {
            self.workspace
                .move_view(inst, DockTarget::Window(win))
                .map_err(|e| dock_err(&e))?;
        }
        // SV176: an adopted/moved PluginDock panel re-materializes or
        // re-parents its surface slot on the destination now — the
        // `AwaitingWindow` early-return above skips this (its commit
        // names the real destination).
        self.plugin_dock_relocate(inst, win);
        Ok(())
    }

    /// `syn.view.detach` — contractual cancel of in-flight gestures +
    /// generation bump; project/audio/render are untouched. Dock-domain
    /// views additionally return to the workspace's detached pool.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_view_detach(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let reason = params
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("unmount");
        let reason = match reason {
            "dock-transfer" => GestureCancelReason::DockTransfer,
            "escape" => GestureCancelReason::Escape,
            "lost-focus" => GestureCancelReason::LostFocus,
            "lost-pointer-capture" => GestureCancelReason::LostPointerCapture,
            _ => GestureCancelReason::Unmount,
        };
        let info = self.dock_domain_view(&view)?;
        if let Some(info) = &info {
            self.dock_view_detach(&view, info)?;
        }
        let session = self.workspace.session_mut();
        self.ui.controls.detach_view(session, &view, &reason);
        self.ui.viz.detach_view(&view);
        self.ui.meter_levels.retain(|(v, _), _| v != &view);
        if info.is_some()
            && let Some(e) = self.ui.views.get_mut(&view)
        {
            e.window = None;
        }
        self.ui_pump();
        self.push_notify(
            "syn.view.state",
            json!({ "view_id": view, "attached": false }),
        );
        Ok(json!({ "view_id": view, "attached": false }))
    }

    /// Workspace half of `syn.view.detach` for dock-domain views —
    /// pools the view when it is docked; already-pooled and
    /// never-adopted views pass through.
    fn dock_view_detach(&mut self, view: &str, info: &DockViewInfo) -> Result<(), ErrorBody> {
        let inst = info.instance;
        if self.ui.dock_moves.contains_key(view) || self.workspace.dock().is_transferring(inst) {
            return Err(invalid(format!("view {view} has a pending dock move")));
        }
        if self.workspace.registry().contains(inst) && !self.workspace.dock().is_detached(inst) {
            self.workspace
                .detach_to_pool(inst)
                .map_err(|e| dock_err(&e))?;
        }
        self.plugin_dock_notify_detached(inst);
        Ok(())
    }

    /// `syn.view.close` — drops the view's UI state on both gateways.
    /// Dock-domain views additionally leave the workspace entirely;
    /// an in-flight dock move is aborted first ("close aborts then
    /// removes").
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_view_close(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        if let Some(info) = self.dock_domain_view(&view)? {
            // SF-05 slice3: the view's probe leases release before
            // any teardown — a port failure aborts the close with
            // the view fully intact so it can be retried.
            self.release_view_probe_leases(info.instance)?;
            self.dock_view_close(&view, &info)?;
        }
        let session = self.workspace.session_mut();
        self.ui.controls.close_view(session, &view);
        self.ui.viz.close_view(&view);
        self.ui.views.remove(&view);
        if let Some(inst) = parse_view_instance(&view) {
            self.ui.variant_diff.sessions.remove(&inst);
        }
        self.ui.subscriptions.retain(|(v, _)| v != &view);
        self.ui.frame_seq.retain(|(v, _), _| v != &view);
        self.ui.surfaces.retain(|(v, _)| v != &view);
        self.ui.meter_levels.retain(|(v, _), _| v != &view);
        self.ui_pump();
        self.push_notify(
            "syn.view.state",
            json!({ "view_id": view, "attached": false, "closed": true }),
        );
        Ok(json!({ "view_id": view, "closed": true }))
    }

    /// Releases every probe lease `inst` holds through
    /// `ControlSession::probe_release_subscriber` — the view-close
    /// counterpart of the session subscriber APIs (SF-05 slice3).
    /// Only the closing view's leases leave; a key whose last lease
    /// goes is removed port-side, and a capture the view owned
    /// retreats to session authority while other holders remain.
    /// No engine → no port → leases cannot exist → no-op. A port
    /// failure propagates so the caller aborts before dropping view
    /// state; already-processed keys stay consistent for retry.
    fn release_view_probe_leases(&mut self, inst: ViewInstanceId) -> Result<(), ErrorBody> {
        let Some(engine) = self.routing_engine.clone() else {
            return Ok(());
        };
        engine.with_probe_port(|port| -> Result<(), ErrorBody> {
            self.workspace
                .session_mut()
                .control_mut()
                .probe_release_subscriber(port, inst)
                .map_err(|e| probe_trace_err(&e))?;
            Ok(())
        })
    }

    /// Workspace half of `syn.view.close` for dock-domain views —
    /// aborts any pending dock move (releasing queued window
    /// requests), then removes the view from dock/registry/state.
    fn dock_view_close(&mut self, view: &str, info: &DockViewInfo) -> Result<(), ErrorBody> {
        let inst = info.instance;
        // SV176: a PluginDock panel leaves with its view — the editor
        // session closes first; a refused close aborts the view close
        // (same lease-release contract as the probe release above).
        if let Some(dock) = self.ui.plugin_docks.get_mut(&inst) {
            let host = self.ui.plugin_editor_host.as_deref_mut();
            let sessions = &mut self.ui.plugin_sessions;
            let binding = dock.slot_binding();
            dock.close(sessions, host)
                .map_err(|e| plugin_dock_err(&e))?;
            if let Some((window, slot)) = binding {
                let queue = Rc::clone(&self.ui.native_slot_projections);
                push_projection(&queue, projection_unbind(inst, window, slot));
            }
            dock.release_slot().map_err(|e| plugin_dock_err(&e))?;
            self.ui.plugin_docks.remove(&inst);
        }
        match self.ui.dock_moves.remove(view) {
            Some(DockMove::Prepared { token, .. }) => {
                if let Err(e) = self.workspace.abort_transfer(token)
                    && self.workspace.dock().is_transferring(inst)
                {
                    return Err(dock_err(&e));
                }
            }
            Some(DockMove::AwaitingWindow { .. }) => {
                self.ui
                    .window_requests
                    .borrow_mut()
                    .retain(|r| r.view_id != view);
            }
            None => {}
        }
        if self.workspace.registry().contains(inst) {
            self.workspace.remove_view(inst).map_err(|e| dock_err(&e))?;
            if let Some(editor) = &mut self.library_connection_editor {
                editor.forget(inst);
            }
        }
        Ok(())
    }

    /// `syn.view.list` — the view registry; `window_id`/`attached`
    /// distinguish live bindings from detached-pool entries.
    /// `selection`/`inspection` carry the view's workspace
    /// `ObjectSelections` primary target and `inspection_focus`
    /// target as tagged ids (synvelis#112 slice 4) — `null` for
    /// views outside the workspace registry or with no target.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    #[must_use]
    pub fn op_view_list(&self) -> Value {
        let views: Vec<Value> = self
            .ui
            .views
            .iter()
            .map(|(v, e)| {
                let state = parse_view_instance(v).and_then(|inst| self.workspace.state(inst).ok());
                json!({
                    "view_id": v,
                    "window_id": e.window,
                    "attached": e.window.is_some(),
                    "generation": self.ui.controls.view_state(v).map_or(0, |(_, g, _)| g),
                    "selection": state
                        .and_then(|s| s.object_selections.primary())
                        .map(semantic_target_tag),
                    "inspection": state
                        .and_then(|s| s.inspection_focus.target)
                        .map(semantic_target_tag),
                })
            })
            .collect();
        json!({ "views": views })
    }

    /// `syn.view.select` — selects Arrangement row `row` of `view_id`:
    /// resolves the row through the same [`SynvelisApp::
    /// arrangement_rows`] read model the table spec renders, writes
    /// the clip into the view's `ObjectSelections` (Clips domain) and
    /// moves the inspector focus to it (synvelis#112 slice 4). Both
    /// are view-local workspace states — project/undo/RT untouched —
    /// and the next `ui_pump` projects them into the Inspector target
    /// and the waveform binding.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid/missing params, an unattached or
    /// unregistered view, an out-of-range row, or an unresolvable
    /// clip id — nothing is partially applied (selection precedes
    /// inspection and both precede the pump).
    pub fn op_view_select(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let row = usize_param(params, "row")?;
        self.require_attached_view(&view)?;
        let inst = parse_view_instance(&view)
            .ok_or_else(|| invalid(format!("view {view} is not a workspace view")))?;
        if !self.workspace.registry().contains(inst) {
            // `project.new`/`project.open` replace the WorkspaceManager,
            // so a live view's dock adoption does not survive a project
            // load — re-adopt into the detached pool on first use, the
            // same seam `sf_view_instance` uses for per-view workspace
            // state. Dock placement itself is reconciled by the next
            // attach/move, not here.
            let info = self
                .dock_domain_view(&view)?
                .ok_or_else(|| invalid(format!("view {view} has no dock metadata")))?;
            self.workspace
                .adopt_view(inst, info.kind, info.title.as_str(), None)
                .map_err(|e| dock_err(&e))?;
        }
        let clip_tag = self
            .arrangement_rows()
            .get(row)
            .map(|r| r.clip.clone())
            .ok_or_else(|| invalid(format!("arrangement row {row} out of range")))?;
        let clip = ClipId::from_tagged(&clip_tag)
            .map_err(|e| internal(format!("arrangement clip id {clip_tag}: {e}")))?;
        let target = SemanticTarget::Clip(clip);
        self.workspace
            .select(inst, EditingSelection::single(target))
            .map_err(|e| dock_err(&e))?;
        self.workspace
            .inspect(inst, target)
            .map_err(|e| dock_err(&e))?;
        self.ui_pump();
        Ok(json!({
            "view_id": view,
            "row": row,
            "clip": clip_tag,
            "selection": semantic_target_tag(target),
            "inspection": semantic_target_tag(target),
        }))
    }

    // -- syn.window.* -------------------------------------------------------

    /// Rejects `view` when a dock move is pending for it — the
    /// `dock_moves` (app pending) and `is_transferring` (dock
    /// in-flight) locks are separate layers; both reject.
    pub(crate) fn check_dock_view_free(
        &self,
        view: &str,
        inst: ViewInstanceId,
    ) -> Result<(), ErrorBody> {
        if self.ui.dock_moves.contains_key(view) {
            return Err(invalid(format!("view {view} has a pending dock move")));
        }
        if self.workspace.dock().is_transferring(inst) {
            return Err(invalid(format!("view {view} is transferring")));
        }
        Ok(())
    }

    /// `syn.window.adopt` — idempotently registers a driver-created
    /// window with the workspace. Re-adoption with consistent
    /// params is a no-op ack; contradictory title/geometry is an
    /// error — never a silent overwrite.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or conflicting records.
    pub fn op_window_adopt(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let window = str_param(params, "window_id")?;
        let id = parse_window_id(window)
            .ok_or_else(|| invalid(format!("params.window_id must be \"w{{n}}\", got {window}")))?;
        let title = params.get("title").and_then(Value::as_str);
        let width = params
            .get("width")
            .and_then(Value::as_u64)
            .map(|v| u32::try_from(v).map_err(|_| invalid("params.width exceeds u32")))
            .transpose()?;
        let height = params
            .get("height")
            .and_then(Value::as_u64)
            .map(|v| u32::try_from(v).map_err(|_| invalid("params.height exceeds u32")))
            .transpose()?;
        let x = params
            .get("x")
            .and_then(Value::as_i64)
            .map(|v| i32::try_from(v).map_err(|_| invalid("params.x exceeds i32")))
            .transpose()?;
        let y = params
            .get("y")
            .and_then(Value::as_i64)
            .map(|v| i32::try_from(v).map_err(|_| invalid("params.y exceeds i32")))
            .transpose()?;
        if let Some(rec) = self.workspace.windows().iter().find(|w| w.id == id) {
            let g = &rec.geometry;
            let conflict = title.is_some_and(|t| t != rec.title)
                || width.is_some_and(|w| w != g.width)
                || height.is_some_and(|h| h != g.height)
                || x.is_some_and(|x| x != g.x)
                || y.is_some_and(|y| y != g.y);
            if conflict {
                return Err(invalid(format!(
                    "window {id} already adopted with different parameters"
                )));
            }
            return Ok(json!({ "window_id": id.to_string(), "adopted": true }));
        }
        self.workspace
            .adopt_window(
                id,
                title.unwrap_or("Synvelis"),
                WindowGeometry {
                    x: x.unwrap_or(0),
                    y: y.unwrap_or(0),
                    width: width.unwrap_or(1280),
                    height: height.unwrap_or(800),
                    monitor: None,
                },
            )
            .map_err(|e| dock_err(&e))?;
        Ok(json!({ "window_id": id.to_string(), "adopted": true }))
    }

    /// `syn.window.list` — the workspace's window/dock observation
    /// surface: adopted windows, docked vs detached views, and
    /// in-flight dock moves.
    #[must_use]
    pub fn op_window_list(&self) -> Value {
        let windows: Vec<Value> = self
            .workspace
            .windows()
            .iter()
            .map(|w| {
                json!({
                    "window_id": w.id.to_string(),
                    "title": w.title,
                    "geometry": {
                        "x": w.geometry.x,
                        "y": w.geometry.y,
                        "width": w.geometry.width,
                        "height": w.geometry.height,
                    },
                    "veto_close": w.veto_close,
                    "disposition": match w.disposition {
                        WindowCloseDisposition::DetachViews => "detach_views",
                        WindowCloseDisposition::ReleaseViews => "release_views",
                        WindowCloseDisposition::RelocateTo { .. } => "relocate_to",
                        _ => "unknown",
                    },
                })
            })
            .collect();
        let dock = self.workspace.dock();
        let mut docked = Vec::new();
        let mut detached = Vec::new();
        for v in dock.all_views() {
            let wire = format!("view-{}", v.get());
            match dock.owner_of(v) {
                Some(w) => docked.push(json!({ "view_id": wire, "window_id": w.to_string() })),
                None => detached.push(wire),
            }
        }
        let pending: Vec<Value> = self
            .ui
            .dock_moves
            .iter()
            .map(|(view, m)| match m {
                DockMove::Prepared { target, .. } => json!({
                    "view_id": view,
                    "state": "prepared",
                    "target": target.to_string(),
                }),
                DockMove::AwaitingWindow { title, window } => json!({
                    "view_id": view,
                    "state": "awaiting_window",
                    "title": title,
                    "window_id": window.map(|w| w.to_string()),
                }),
            })
            .collect();
        json!({
            "windows": windows,
            "docked_views": docked,
            "detached_views": detached,
            "pending_moves": pending,
        })
    }

    /// `syn.window.dock_prepare` — begins a two-phase move of `view`
    /// to an existing adopted `window` (`begin_transfer`); the token
    /// stays app-side until `syn.window.dock_commit`/`dock_abort`.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, unknown ids, or a busy view.
    pub fn op_window_dock_prepare(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let window = str_param(params, "window_id")?.to_owned();
        let info = self
            .dock_domain_view(&view)?
            .ok_or_else(|| invalid(format!("view {view} is not a dock-domain view")))?;
        let inst = info.instance;
        let win = parse_window_id(&window)
            .ok_or_else(|| invalid(format!("params.window_id must be \"w{{n}}\", got {window}")))?;
        self.check_dock_view_free(&view, inst)?;
        if !self.workspace.registry().contains(inst) {
            return Err(internal(format!(
                "view {view} is not adopted — attach it first"
            )));
        }
        if !self.workspace.dock().is_registered(win) {
            return Err(invalid(format!("window {window} is not adopted")));
        }
        let token = self
            .workspace
            .begin_transfer(inst, DockTarget::Window(win))
            .map_err(|e| dock_err(&e))?;
        self.ui
            .dock_moves
            .insert(view.clone(), DockMove::Prepared { token, target: win });
        if let Some(dock) = self.ui.plugin_docks.get_mut(&inst)
            && let Err(e) = dock.prepare_move()
        {
            tracing::warn!(view_id = %view, error = %e, "plugin dock slot busy-mark failed");
        }
        self.ui_pump();
        Ok(json!({ "view_id": view, "window_id": window, "prepared": true }))
    }

    /// `syn.window.dock_prepare_new_window` — phase 1 of the
    /// new-window saga: marks the view pending and pushes a
    /// [`WindowRequest`] the shell drains into `create_window`.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, unknown ids, or a busy view.
    pub fn op_window_dock_prepare_new_window(
        &mut self,
        params: &Value,
    ) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let title = params
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let info = self
            .dock_domain_view(&view)?
            .ok_or_else(|| invalid(format!("view {view} is not a dock-domain view")))?;
        let inst = info.instance;
        self.check_dock_view_free(&view, inst)?;
        if !self.workspace.registry().contains(inst) {
            return Err(internal(format!(
                "view {view} is not adopted — attach it first"
            )));
        }
        if self.workspace.dock().owner_of(inst).is_none() {
            return Err(invalid(format!(
                "view {view} is not docked — reattach it first"
            )));
        }
        let title = title.unwrap_or_else(|| "Synvelis".to_string());
        self.ui.window_request_seq += 1;
        let request_id = self.ui.window_request_seq;
        self.ui.dock_moves.insert(
            view.clone(),
            DockMove::AwaitingWindow {
                title: title.clone(),
                window: None,
            },
        );
        if let Some(dock) = self.ui.plugin_docks.get_mut(&inst)
            && let Err(e) = dock.prepare_move()
        {
            tracing::warn!(view_id = %view, error = %e, "plugin dock slot busy-mark failed");
        }
        self.ui
            .window_requests
            .borrow_mut()
            .push_back(WindowRequest {
                view_id: view.clone(),
                request_id,
                spec: WindowSpec {
                    title,
                    ..WindowSpec::default()
                },
                targets: info.targets.clone(),
            });
        self.ui_pump();
        Ok(json!({ "view_id": view, "pending": true, "request_id": request_id }))
    }

    /// `syn.window.dock_commit` — commits the pending move and
    /// rebinds the UI side to the destination. `Prepared` uses
    /// `commit_transfer`; `AwaitingWindow` uses the one-shot
    /// `move_view` once the saga's attach named the destination.
    ///
    /// # Errors
    /// [`ErrorBody`] when no move is pending, the destination is not
    /// ready, or the commit fails (the dock rolls back to source).
    pub fn op_window_dock_commit(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let info = self
            .dock_domain_view(&view)?
            .ok_or_else(|| invalid(format!("view {view} is not a dock-domain view")))?;
        let inst = info.instance;
        match self.ui.dock_moves.get(&view) {
            Some(DockMove::AwaitingWindow { window: None, .. }) => {
                return Err(invalid(format!(
                    "view {view} has no destination window yet"
                )));
            }
            Some(_) => {}
            None => {
                return Err(internal(format!("view {view} has no pending dock move")));
            }
        }
        let Some(entry) = self.ui.dock_moves.remove(&view) else {
            return Err(internal(format!("view {view} has no pending dock move")));
        };
        let (report, awaiting) = match entry {
            DockMove::Prepared { token, .. } => match self.workspace.commit_transfer(token) {
                Ok(report) => (report, false),
                Err(e) => {
                    self.push_notify(
                        "syn.window.state",
                        json!({ "view_id": view, "dock_move": "failed", "detail": format!("{e}") }),
                    );
                    return Err(dock_err(&e));
                }
            },
            DockMove::AwaitingWindow {
                window: Some(win), ..
            } => match self.workspace.move_view(inst, DockTarget::Window(win)) {
                Ok(report) => (report, true),
                Err(e) => {
                    self.ui_sync_view_owner(&view, inst);
                    self.push_notify(
                        "syn.window.state",
                        json!({ "view_id": view, "dock_move": "failed", "detail": format!("{e}") }),
                    );
                    return Err(dock_err(&e));
                }
            },
            DockMove::AwaitingWindow { window: None, .. } => unreachable!("checked above"),
        };
        // SV176: the view's surface slot/editor re-parent to the
        // committed owner (cross-window moves mint a fresh
        // generation-checked lease).
        self.plugin_dock_relocate(inst, report.to);
        Ok(self.publish_dock_move(&view, report, awaiting))
    }

    /// Reconcile gateways only once the owner is committed. For a native
    /// paired move the GPUI publication receipt precedes this step.
    pub(crate) fn publish_dock_move(
        &mut self,
        view: &str,
        report: ruviform_ui::MoveReport,
        awaiting: bool,
    ) -> Value {
        let to = report.to.to_string();
        // The AwaitingWindow path already bound the UI to the
        // destination via the exception attach — bind only when the
        // recorded owner differs (Prepared path, or an attach that
        // never landed).
        let bound = self.ui.views.get(view).and_then(|e| e.window.as_deref());
        if !awaiting || bound != Some(to.as_str()) {
            self.ui_bind_view(view, &to);
        }
        self.ui_pump();
        self.push_notify(
            "syn.window.state",
            json!({
                "view_id": view,
                "dock_move": "committed",
                "from": report.from.map(|w| w.to_string()),
                "to": to,
            }),
        );
        let (gen_c, gen_v) = (
            self.ui.controls.view_state(view).map_or(0, |(_, g, _)| g),
            self.ui.viz.generation(view).unwrap_or(0),
        );
        json!({
            "view_id": view,
            "committed": true,
            "from": report.from.map(|w| w.to_string()),
            "to": to,
            "generation": gen_c,
            "viz_generation": gen_v,
        })
    }

    /// `syn.window.dock_abort` — aborts the pending move; the view
    /// keeps (or returns to) its source ownership and UI binding.
    /// `AwaitingWindow` aborts also release queued window requests
    /// and restore the UI binding the exception attach may have moved.
    ///
    /// # Errors
    /// [`ErrorBody`] when no move is pending or the abort fails.
    pub fn op_window_dock_abort(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let failed = params
            .get("failed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let detail = params.get("detail").and_then(Value::as_str);
        let info = self
            .dock_domain_view(&view)?
            .ok_or_else(|| invalid(format!("view {view} is not a dock-domain view")))?;
        let inst = info.instance;
        let Some(entry) = self.ui.dock_moves.remove(&view) else {
            return Err(internal(format!("view {view} has no pending dock move")));
        };
        match entry {
            DockMove::Prepared { token, .. } => {
                if let Err(e) = self.workspace.abort_transfer(token)
                    && self.workspace.dock().is_transferring(inst)
                {
                    return Err(dock_err(&e));
                }
            }
            DockMove::AwaitingWindow { .. } => {
                self.ui
                    .window_requests
                    .borrow_mut()
                    .retain(|r| r.view_id != view);
                self.ui_sync_view_owner(&view, inst);
            }
        }
        if let Some(dock) = self.ui.plugin_docks.get_mut(&inst)
            && let Err(e) = dock.abort_move()
        {
            tracing::warn!(view_id = %view, error = %e, "plugin dock slot busy-clear failed");
        }
        self.ui_pump();
        self.push_notify(
            "syn.window.state",
            json!({
                "view_id": view,
                "dock_move": if failed { "failed" } else { "aborted" },
                "detail": detail,
            }),
        );
        let owner = self.workspace.dock().owner_of(inst).map(|w| w.to_string());
        let (gen_c, gen_v) = (
            self.ui.controls.view_state(&view).map_or(0, |(_, g, _)| g),
            self.ui.viz.generation(&view).unwrap_or(0),
        );
        Ok(json!({
            "view_id": view,
            "aborted": true,
            "owner": owner,
            "generation": gen_c,
            "viz_generation": gen_v,
        }))
    }

    /// `syn.window.dock_detach` — one-shot move of `view` into the
    /// workspace's detached pool (`detach_to_pool` + UI detach).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, unknown ids, or a busy view.
    pub fn op_window_dock_detach(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let info = self
            .dock_domain_view(&view)?
            .ok_or_else(|| invalid(format!("view {view} is not a dock-domain view")))?;
        let inst = info.instance;
        self.check_dock_view_free(&view, inst)?;
        if !self.workspace.registry().contains(inst) {
            return Err(internal(format!(
                "view {view} is not adopted — attach it first"
            )));
        }
        if !self.workspace.dock().is_detached(inst) {
            self.workspace
                .detach_to_pool(inst)
                .map_err(|e| dock_err(&e))?;
        }
        self.plugin_dock_notify_detached(inst);
        let session = self.workspace.session_mut();
        self.ui
            .controls
            .detach_view(session, &view, &GestureCancelReason::DockTransfer);
        self.ui.viz.detach_view(&view);
        if let Some(e) = self.ui.views.get_mut(&view) {
            e.window = None;
        }
        self.ui_pump();
        self.push_notify(
            "syn.window.state",
            json!({ "view_id": view, "dock_move": "detached" }),
        );
        Ok(json!({ "view_id": view, "detached": true }))
    }

    /// `syn.window.dock_reattach` — one-shot move of `view` (from the
    /// pool or another window) into `window` (`move_view` + UI
    /// attach).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, unknown ids, or a busy view.
    pub fn op_window_dock_reattach(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let window = str_param(params, "window_id")?.to_owned();
        let info = self
            .dock_domain_view(&view)?
            .ok_or_else(|| invalid(format!("view {view} is not a dock-domain view")))?;
        let inst = info.instance;
        let win = parse_window_id(&window)
            .ok_or_else(|| invalid(format!("params.window_id must be \"w{{n}}\", got {window}")))?;
        self.check_dock_view_free(&view, inst)?;
        if !self.workspace.registry().contains(inst) {
            return Err(internal(format!(
                "view {view} is not adopted — attach it first"
            )));
        }
        if !self.workspace.dock().is_registered(win) {
            return Err(invalid(format!("window {window} is not adopted")));
        }
        let from = self.workspace.dock().owner_of(inst);
        if from != Some(win) {
            self.workspace
                .move_view(inst, DockTarget::Window(win))
                .map_err(|e| dock_err(&e))?;
        }
        // SV176: re-attach re-materializes/re-parents the slot+editor
        // (a pooled view has no slot owner; a cross-window move
        // re-parents under a fresh lease).
        self.plugin_dock_relocate(inst, win);
        self.ui_bind_view(&view, &win.to_string());
        self.ui_pump();
        self.push_notify(
            "syn.window.state",
            json!({
                "view_id": view,
                "dock_move": "reattached",
                "from": from.map(|w| w.to_string()),
                "to": win.to_string(),
            }),
        );
        let (gen_c, gen_v) = (
            self.ui.controls.view_state(&view).map_or(0, |(_, g, _)| g),
            self.ui.viz.generation(&view).unwrap_or(0),
        );
        Ok(json!({
            "view_id": view,
            "reattached": true,
            "from": from.map(|w| w.to_string()),
            "to": win.to_string(),
            "generation": gen_c,
            "viz_generation": gen_v,
        }))
    }

    // -- syn.plugin_dock.* -------------------------------------------------

    /// `syn.plugin_dock.open` — adopts the view as a `PluginDock`
    /// dock view on `window`, declares its `plugin.editor` slot, and
    /// opens `instance`'s editor session under the slot's parent
    /// lease. Params: `view_id`, `window_id`, `instance` (u64 stable
    /// id), optional `mode` (`"docked"`/`"floating"`, default docked),
    /// `width`/`height` (logical, default 800×600), `x`/`y`,
    /// `scale_factor`, `title`.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid params, unadopted window, unknown
    /// instance, occupied panel, or adapter/session refusal —
    /// `unavailable` when no plugin editor host is installed.
    pub fn op_plugin_dock_open(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let window = str_param(params, "window_id")?.to_owned();
        let instance = StablePluginInstanceId::new(u64_param(params, "instance")?);
        let placement = params.get("mode").and_then(Value::as_str).map_or(
            Ok(PluginDockPlacement::Docked),
            |s| {
                PluginDockPlacement::parse(s)
                    .ok_or_else(|| invalid("params.mode must be \"docked\" or \"floating\""))
            },
        )?;
        let size = plugin_dock_size(params);
        let geometry = plugin_dock_geometry(params, size);
        let title = params
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Plugin")
            .to_owned();
        let report = self.plugin_dock_with_panel(
            &view,
            &window,
            &title,
            geometry,
            Some(instance),
            |dock, sessions, host, project| {
                dock.open_with_project(
                    sessions,
                    host,
                    project,
                    instance,
                    size,
                    placement.to_attach_mode(),
                )
            },
        )?;
        let status = self.plugin_dock_status_of(report.view)?;
        self.ui_pump();
        self.push_notify("syn.plugin_dock.state", status);
        Ok(json!({
            "view_id": view,
            "window_id": window,
            "instance": instance.get(),
            "session": session_id_str(report.session),
            "slot": slot_id_str(report.slot),
            "mode": attach_mode_name(report.mode),
            "opened": true,
        }))
    }

    /// `syn.plugin_dock.hide` — Attached → Hidden (tab inactive).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid params, missing panel/editor, or
    /// session refusal.
    pub fn op_plugin_dock_hide(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        self.plugin_dock_visibility(params, false)
    }

    /// `syn.plugin_dock.show` — Hidden → Attached (tab active).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid params, missing panel/editor, or
    /// session refusal.
    pub fn op_plugin_dock_show(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        self.plugin_dock_visibility(params, true)
    }

    /// `syn.plugin_dock.focus` — `focused` (bool) on the editor —
    /// non-fatal upstream, no session transition.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid params, missing panel/editor, or
    /// session refusal.
    pub fn op_plugin_dock_focus(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let focused = params
            .get("focused")
            .and_then(Value::as_bool)
            .ok_or_else(|| invalid("params.focused (bool) required"))?;
        let inst = self.plugin_dock_at(&view)?;
        self.plugin_dock_command(inst, |dock, sessions, host| {
            dock.set_focus(sessions, host, focused)
        })?;
        Ok(json!({ "view_id": view, "focused": focused }))
    }

    /// `syn.plugin_dock.resize` — requests editor `width`×`height`.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid params, missing panel/editor, or
    /// session refusal.
    pub fn op_plugin_dock_resize(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let size = plugin_dock_size(params);
        let inst = self.plugin_dock_at(&view)?;
        self.plugin_dock_command(inst, |dock, sessions, host| {
            dock.set_size(sessions, host, size)
        })?;
        Ok(json!({
            "view_id": view,
            "width": size.width,
            "height": size.height,
        }))
    }

    /// `syn.plugin_dock.close` — drives the editor session to `Closed`
    /// and frees the lease + instance binding; the panel stays.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid params, missing panel/editor, or a
    /// session close refusal (the binding stays `Failed` for retry).
    pub fn op_plugin_dock_close(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let inst = self.plugin_dock_at(&view)?;
        {
            let dock =
                self.ui.plugin_docks.get_mut(&inst).ok_or_else(|| {
                    internal(format!("view-{} has no plugin dock panel", inst.get()))
                })?;
            let host = self.ui.plugin_editor_host.as_deref_mut();
            dock.close(&mut self.ui.plugin_sessions, host)
                .map_err(|e| plugin_dock_err(&e))?;
        }
        let status = self.plugin_dock_status_of(inst)?;
        self.ui_pump();
        self.push_notify("syn.plugin_dock.state", status);
        Ok(json!({ "view_id": view, "closed": true }))
    }

    /// `syn.plugin_dock.save` — the PD-07 logical snapshot (instance
    /// identity + placement + size + visibility; no session/slot ids).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid params or an empty panel.
    pub fn op_plugin_dock_save(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let inst = self.plugin_dock_at(&view)?;
        let dock = self
            .ui
            .plugin_docks
            .get(&inst)
            .ok_or_else(|| internal(format!("view-{} has no plugin dock panel", inst.get())))?;
        let snapshot = dock
            .save(&self.ui.plugin_sessions)
            .map_err(|e| plugin_dock_err(&e))?;
        let snapshot = serde_json::to_value(snapshot)
            .map_err(|e| internal(format!("plugin dock snapshot serialize: {e}")))?;
        Ok(json!({ "view_id": view, "snapshot": snapshot }))
    }

    /// `syn.plugin_dock.restore` — adopts the view + declares the slot
    /// like `open`, then restores the saved editor (closing any
    /// occupying session first). Params: `view_id`, `window_id`,
    /// `snapshot` (the `syn.plugin_dock.save` payload), optional
    /// `title`.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid params, unadopted window, unknown
    /// instance, or close/open refusal.
    pub fn op_plugin_dock_restore(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let window = str_param(params, "window_id")?.to_owned();
        let snapshot: PluginDockSnapshot = json_param(params, "snapshot")?;
        let instance = StablePluginInstanceId::new(snapshot.instance);
        let size = EditorSize {
            width: snapshot.size[0],
            height: snapshot.size[1],
        };
        let geometry = plugin_dock_geometry(params, size);
        let title = params
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Plugin")
            .to_owned();
        let report = self.plugin_dock_with_panel(
            &view,
            &window,
            &title,
            geometry,
            Some(instance),
            |dock, sessions, host, project| {
                dock.restore_with_project(sessions, host, project, &snapshot)
            },
        )?;
        let status = self.plugin_dock_status_of(report.view)?;
        self.ui_pump();
        self.push_notify("syn.plugin_dock.state", status);
        Ok(json!({
            "view_id": view,
            "window_id": window,
            "instance": instance.get(),
            "session": session_id_str(report.session),
            "slot": slot_id_str(report.slot),
            "mode": attach_mode_name(report.mode),
            "restored": true,
        }))
    }

    /// `syn.plugin_dock.state` — the panel read model (view, window,
    /// slot, instance, session + their states).
    ///
    /// # Errors
    /// [`ErrorBody`] when `view_id` names no `PluginDock` panel.
    pub fn op_plugin_dock_state(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let inst = self.plugin_dock_at(&view)?;
        self.plugin_dock_status_of(inst)
    }

    /// `syn.plugin_dock.list` — every live panel's read model.
    #[must_use]
    pub fn op_plugin_dock_list(&self) -> Value {
        let mut panels: Vec<Value> = self
            .ui
            .plugin_docks
            .values()
            .map(|dock| plugin_dock_status_json(dock, &self.ui.plugin_sessions))
            .collect();
        panels.sort_by(|a, b| a["view_id"].as_str().cmp(&b["view_id"].as_str()));
        json!({ "panels": panels })
    }

    /// Shared hide/show tail — the session transition + slot mirror,
    /// then a `syn.plugin_dock.state` notify.
    fn plugin_dock_visibility(
        &mut self,
        params: &Value,
        visible: bool,
    ) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let inst = self.plugin_dock_at(&view)?;
        self.plugin_dock_command(inst, |dock, sessions, host| {
            dock.set_visibility(sessions, host, visible)
        })?;
        let status = self.plugin_dock_status_of(inst)?;
        self.ui_pump();
        self.push_notify("syn.plugin_dock.state", status);
        Ok(json!({ "view_id": view, "visible": visible }))
    }

    /// The `syn.plugin_dock.state` payload for panel `inst`.
    fn plugin_dock_status_of(&self, inst: ViewInstanceId) -> Result<Value, ErrorBody> {
        self.ui
            .plugin_docks
            .get(&inst)
            .map(|dock| plugin_dock_status_json(dock, &self.ui.plugin_sessions))
            .ok_or_else(|| internal(format!("view-{} has no plugin dock panel", inst.get())))
    }

    /// Runs a host-needed command on panel `inst` — resolves the
    /// `unavailable` refusal once and hands `f` the panel, the shared
    /// session registry, and the adapter.
    fn plugin_dock_command(
        &mut self,
        inst: ViewInstanceId,
        f: impl FnOnce(
            &mut PluginDock,
            &mut PluginEditorSessions,
            &mut crate::plugin_dock::PluginEditorHostObj,
        ) -> Result<(), PluginDockError>,
    ) -> Result<(), ErrorBody> {
        if self.ui.plugin_editor_host.is_none() {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "no plugin editor host installed — editor commands are unavailable".to_string(),
            ));
        }
        if !self.ui.plugin_docks.contains_key(&inst) {
            return Err(internal(format!(
                "view-{} has no plugin dock panel",
                inst.get()
            )));
        }
        let dock = self
            .ui
            .plugin_docks
            .get_mut(&inst)
            .ok_or_else(|| internal(format!("view-{} has no plugin dock panel", inst.get())))?;
        let host = self
            .ui
            .plugin_editor_host
            .as_deref_mut()
            .ok_or_else(|| internal("plugin editor host vanished"))?;
        let sessions = &mut self.ui.plugin_sessions;
        f(dock, sessions, host).map_err(|e| plugin_dock_err(&e))
    }

    /// `view_id` → the panel's `ViewInstanceId`, or `invalid_params`
    /// when the view has no `PluginDock` panel.
    fn plugin_dock_at(&self, view: &str) -> Result<ViewInstanceId, ErrorBody> {
        let inst = parse_view_instance(view)
            .ok_or_else(|| invalid(format!("view {view} is not a workspace view")))?;
        if !self.ui.plugin_docks.contains_key(&inst) {
            return Err(invalid(format!("view {view} has no plugin dock panel")));
        }
        Ok(inst)
    }

    /// The open/restore shared prefix: parse ids, preflight host +
    /// kind + instance-elsewhere + window adoption, adopt/attach the
    /// dock view, ensure the panel's slot on `window`, then run `f`
    /// with the panel + adapter.
    fn plugin_dock_with_panel<R>(
        &mut self,
        view: &str,
        window: &str,
        title: &str,
        geometry: SlotGeometry,
        instance: Option<StablePluginInstanceId>,
        f: impl FnOnce(
            &mut PluginDock,
            &mut PluginEditorSessions,
            &mut crate::plugin_dock::PluginEditorHostObj,
            &synvelis_project::Project,
        ) -> Result<R, PluginDockError>,
    ) -> Result<R, ErrorBody> {
        let inst = parse_view_instance(view)
            .ok_or_else(|| invalid(format!("view {view} is not a workspace view")))?;
        let win = parse_window_id(window)
            .ok_or_else(|| invalid(format!("params.window_id must be \"w{{n}}\", got {window}")))?;
        if self.ui.plugin_editor_host.is_none() {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "no plugin editor host installed — editor sessions are unavailable".to_string(),
            ));
        }
        let Some(authority) = self.ui.native_slot_authority.clone() else {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "no native slot authority installed — plugin editor slots are unavailable"
                    .to_string(),
            ));
        };
        if let Some(instance) = instance
            && let Some((other, _)) = self.ui.plugin_docks.iter().find(|(other, dock)| {
                **other != inst && dock.binding().is_some_and(|b| b.instance == instance)
            })
        {
            return Err(invalid(format!(
                "instance {} already has a live editor in view-{}",
                instance.get(),
                other.get()
            )));
        }
        if let Some(d) = self.workspace.registry().descriptor(inst)
            && d.kind != ViewType::PluginDock
        {
            return Err(invalid(format!(
                "view {view} is registered as {:?}, not a plugin dock",
                d.kind
            )));
        }
        if !self.workspace.dock().is_registered(win) {
            return Err(invalid(format!("window {window} is not adopted")));
        }
        let info = DockViewInfo {
            instance: inst,
            kind: ViewType::PluginDock,
            title: title.to_string(),
            targets: Vec::new(),
        };
        self.dock_view_attach(view, &info, window)?;
        self.ui_bind_view(view, window);
        let queue = Rc::clone(&self.ui.native_slot_projections);
        let dock = match self.ui.plugin_docks.entry(inst) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(
                PluginDock::declare(inst, win, geometry, authority)
                    .map_err(|e| plugin_dock_err(&e))?,
            ),
        };
        let before = dock.slot_binding();
        let ensure = dock.ensure_slot(&mut self.ui.plugin_sessions, win, geometry);
        let after = dock.slot_binding();
        push_projection_transition(&queue, inst, before, after, true);
        ensure.map_err(|e| plugin_dock_err(&e))?;
        let host = self
            .ui
            .plugin_editor_host
            .as_deref_mut()
            .ok_or_else(|| internal("plugin editor host vanished"))?;
        let sessions = &mut self.ui.plugin_sessions;
        let project = self.workspace.session().project();
        f(dock, sessions, host, project).map_err(|e| plugin_dock_err(&e))
    }

    /// Commit/reattach hook — migrates/re-parents the panel's slot and
    /// live session onto `to_window`. The dock move already happened,
    /// so a re-parent refusal reports via notify rather than an op
    /// error that would imply the move itself failed.
    fn plugin_dock_relocate(&mut self, inst: ViewInstanceId, to: WindowId) {
        let queue = Rc::clone(&self.ui.native_slot_projections);
        let Some(dock) = self.ui.plugin_docks.get_mut(&inst) else {
            return;
        };
        let before = dock.slot_binding();
        let host = self.ui.plugin_editor_host.as_deref_mut();
        let sessions = &mut self.ui.plugin_sessions;
        let relocated = dock.relocate(sessions, host, to);
        let after = dock.slot_binding();
        if relocated.is_ok() {
            push_projection_transition(&queue, inst, before, after, true);
        } else if let Some((window, slot)) = before {
            // A failed re-parent intentionally keeps the old slot/lease
            // alive for editor survival, but the view itself already
            // moved or remounted away from that owner. Never rebind the
            // stale region as if the failed move had succeeded; the next
            // successful attach/open projects a fresh honest bind.
            push_projection(&queue, projection_unbind(inst, window, slot));
        }
        if let Err(e) = relocated {
            tracing::warn!(view = inst.get(), error = %e, "plugin dock re-parent failed");
            let status = plugin_dock_status_json(dock, sessions);
            self.push_notify(
                "syn.plugin_dock.state",
                json!({ "relocate": "failed", "detail": e.to_string(), "panel": status }),
            );
        }
    }

    /// Detach hook — the slot's reserved region is unmounted: hide
    /// the surface + session. A session refusal is notify-honest (the
    /// detach itself already landed).
    fn plugin_dock_notify_detached(&mut self, inst: ViewInstanceId) {
        let queue = Rc::clone(&self.ui.native_slot_projections);
        let Some(dock) = self.ui.plugin_docks.get_mut(&inst) else {
            return;
        };
        if let Some((window, slot)) = dock.slot_binding() {
            push_projection(&queue, projection_unbind(inst, window, slot));
        }
        let host = self.ui.plugin_editor_host.as_deref_mut();
        let sessions = &mut self.ui.plugin_sessions;
        if let Err(e) = dock.notify_detached(sessions, host) {
            tracing::warn!(view = inst.get(), error = %e, "plugin dock detach-hide failed");
            let status = plugin_dock_status_json(dock, sessions);
            self.push_notify(
                "syn.plugin_dock.state",
                json!({ "detach": "failed", "detail": e.to_string(), "panel": status }),
            );
        }
    }

    /// `syn.window.lifecycle` — internal forwarding from
    /// `NativeShell` (the app is sealed inside `UiRuntime`; this op
    /// is the shell's only path into workspace window state). Params:
    /// `window_id`, `event` (`created`/`ready`/`resized`/`moved`/
    /// `focused`/`scale_factor`/`destroyed`) plus event payload
    /// fields. `destroyed` returns the applied `disposition` and the
    /// `views` the window held so the shell can replay the right
    /// teardown per view.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or workspace failures.
    pub fn op_window_lifecycle(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let event = str_param(params, "event")?;
        if event == "tick" {
            self.ui_pump();
            return Ok(json!({ "event": "tick", "pumped": true }));
        }
        let window = str_param(params, "window_id")?;
        let id = parse_window_id(window)
            .ok_or_else(|| invalid(format!("params.window_id must be \"w{{n}}\", got {window}")))?;
        let result = match event {
            "created" | "ready" => {
                if !self.workspace.windows().iter().any(|w| w.id == id) {
                    let i32p = |key: &str| {
                        params
                            .get(key)
                            .and_then(Value::as_i64)
                            .and_then(|v| i32::try_from(v).ok())
                    };
                    let u32p = |key: &str| {
                        params
                            .get(key)
                            .and_then(Value::as_u64)
                            .and_then(|v| u32::try_from(v).ok())
                    };
                    self.workspace
                        .adopt_window(
                            id,
                            params
                                .get("title")
                                .and_then(Value::as_str)
                                .unwrap_or("Synvelis"),
                            WindowGeometry {
                                x: i32p("x").unwrap_or(0),
                                y: i32p("y").unwrap_or(0),
                                width: u32p("width").unwrap_or(1280),
                                height: u32p("height").unwrap_or(800),
                                monitor: None,
                            },
                        )
                        .map_err(|e| dock_err(&e))?;
                }
                // A new-window saga destination names its pending
                // move here — the shell only sends `dock_view` for
                // windows it created for a `WindowRequest`, so the
                // `AwaitingWindow` exception attach can then match
                // exactly this window (and no other).
                if let Some(view) = params.get("dock_view").and_then(Value::as_str)
                    && let Some(DockMove::AwaitingWindow { window: slot, .. }) =
                        self.ui.dock_moves.get_mut(view)
                {
                    *slot = Some(id);
                }
                json!({ "window_id": window, "event": event, "adopted": true })
            }
            "resized" => {
                self.workspace
                    .on_window_event(
                        id,
                        &HostEvent::Resized {
                            width: u32_param(params, "width")?,
                            height: u32_param(params, "height")?,
                        },
                    )
                    .map_err(|e| dock_err(&e))?;
                json!({ "window_id": window, "event": event })
            }
            "moved" => {
                let i32p = |key: &str| -> Result<i32, ErrorBody> {
                    params
                        .get(key)
                        .and_then(Value::as_i64)
                        .ok_or_else(|| invalid(format!("params.{key} (i32) required")))
                        .and_then(|v| {
                            i32::try_from(v)
                                .map_err(|_| invalid(format!("params.{key} exceeds i32")))
                        })
                };
                self.workspace
                    .on_window_event(
                        id,
                        &HostEvent::Moved {
                            x: i32p("x")?,
                            y: i32p("y")?,
                        },
                    )
                    .map_err(|e| dock_err(&e))?;
                json!({ "window_id": window, "event": event })
            }
            "focused" => {
                let focused = params
                    .get("focused")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| invalid("params.focused (bool) required"))?;
                self.workspace
                    .on_window_event(id, &HostEvent::Focused(focused))
                    .map_err(|e| dock_err(&e))?;
                json!({ "window_id": window, "event": event })
            }
            "scale_factor" => {
                // DPI/IME semantics belong to the #388/#389/#114
                // slice — acknowledged, never mapped into workspace
                // layout state.
                json!({ "window_id": window, "event": event, "recorded": false })
            }
            "destroyed" => self.op_window_lifecycle_destroyed(window, id)?,
            other => return Err(invalid(format!("unknown lifecycle event {other}"))),
        };
        self.ui_pump();
        Ok(result)
    }

    /// `syn.window.lifecycle` の `destroyed` — workspace の
    /// `WindowCloseDisposition` を適用し、orphan になった pending
    /// dock move を解放した上で、保持していた view ごとに
    /// disposition 相当の UI teardown（`DetachViews`→detach、
    /// `ReleaseViews`→close）を実行する。結果には適用した
    /// disposition と対象 view 一覧を載せ、shell が view 単位の
    /// 後始末（legacy view の close replay 等）を判断できるようにする。
    fn op_window_lifecycle_destroyed(
        &mut self,
        window: &str,
        id: WindowId,
    ) -> Result<Value, ErrorBody> {
        let disposition = self
            .workspace
            .windows()
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.disposition);
        self.workspace
            .on_window_event(id, &HostEvent::Destroyed)
            .map_err(|e| dock_err(&e))?;
        let mut views = Vec::new();
        for ev in self.workspace.drain_dock_events() {
            if let DockEvent::WindowRemoved {
                window: w,
                views: vs,
            } = ev
                && w == id
            {
                views = vs.iter().map(|v| format!("view-{}", v.get())).collect();
            }
        }
        // Pending moves orphaned by the destroy: a Prepared
        // whose destination died or whose token the dock
        // already ended, and an AwaitingWindow whose recorded
        // destination died *or whose source view the destroy
        // just pooled* — release them so the view lock never
        // leaks.
        let stale: Vec<String> = self
            .ui
            .dock_moves
            .iter()
            .filter_map(|(view, m)| {
                let inst = parse_view_instance(view)?;
                let stale = match m {
                    DockMove::Prepared { target, .. } => {
                        *target == id || !self.workspace.dock().is_transferring(inst)
                    }
                    DockMove::AwaitingWindow { window, .. } => {
                        window.is_some_and(|w| w == id) || views.iter().any(|v| v == view)
                    }
                };
                stale.then(|| view.clone())
            })
            .collect();
        for view in stale {
            match self.ui.dock_moves.remove(&view) {
                Some(DockMove::Prepared { token, .. }) => {
                    let _ = self.workspace.abort_transfer(token);
                }
                Some(DockMove::AwaitingWindow { .. }) => {
                    self.ui
                        .window_requests
                        .borrow_mut()
                        .retain(|r| r.view_id != view);
                    if let Some(inst) = parse_view_instance(&view) {
                        self.ui_sync_view_owner(&view, inst);
                    }
                }
                None => {}
            }
            self.push_notify(
                "syn.window.state",
                json!({
                    "view_id": view,
                    "dock_move": "failed",
                    "detail": "window destroyed",
                }),
            );
        }
        // SV176: PluginDock panels on the destroyed window lose their
        // slot's parent before view teardown — live sessions converge
        // `Terminated{WindowLost}` (the DSP instance survives) and the
        // lease is revoked with the slot.
        for view in &views {
            if let Some(inst) = parse_view_instance(view)
                && let Some(dock) = self.ui.plugin_docks.get_mut(&inst)
            {
                if let Some((window, slot)) = dock.slot_binding() {
                    let queue = Rc::clone(&self.ui.native_slot_projections);
                    push_projection(&queue, projection_unbind(inst, window, slot));
                }
                dock.notify_window_lost(&mut self.ui.plugin_sessions);
            }
        }
        // Per-view UI teardown under the applied disposition —
        // the same ops an explicit `syn.view.detach`/`close`
        // would run, so gateway state, the app registry, and
        // subscriptions stay consistent with one authority.
        // Views with no UI-side entry have nothing to tear down.
        let release = matches!(disposition, Some(WindowCloseDisposition::ReleaseViews));
        for view in &views {
            if !self.ui.views.contains_key(view) {
                continue;
            }
            let params = json!({ "view_id": view });
            let result = if release {
                self.op_view_close(&params)
            } else {
                self.op_view_detach(&params)
            };
            if let Err(e) = result {
                tracing::warn!(view_id = %view, error = %e.message, "window-destroy view teardown failed");
            }
        }
        let disposition = if release {
            "release_views"
        } else {
            "detach_views"
        };
        Ok(json!({
            "window_id": window,
            "event": "destroyed",
            "disposition": disposition,
            "views": views,
        }))
    }

    // -- syn.project.* -----------------------------------------------------

    /// `syn.project.undo` — `ControlsUi::undo` (`ProjectSession::undo`
    /// plus a re-projection of every bound truth) on the single
    /// project session. An empty history is `undone: false`, never a
    /// fabricated success (synvelis#112 slice 2).
    ///
    /// recorder session 稼働中（`recording`/`stopped`）は拒否する
    /// — undo は snapshot 復元で per-op validation を通らず、
    /// recorder が登録した session/stream entity を巻き戻して
    /// commit を永久に不能にし得るため。
    ///
    /// # Errors
    /// [`ErrorBody`] when the session undo fails, or a recorder
    /// session is active.
    pub fn op_project_undo(&mut self) -> Result<Value, ErrorBody> {
        if self.recorder.active() {
            return Err(invalid(
                "project undo is unavailable while a recorder session is active",
            ));
        }
        if let Some(receipt) = self
            .adopt_preset_history(synvelis_project::controller::PresetHistoryDirection::Undo)
            .map_err(|error| invalid(format!("preset undo: {error:?}")))?
        {
            self.ui_pump();
            return Ok(json!({
                "undone": true,
                "preset_publication": {
                    "revision": receipt.revision.0,
                    "generation": receipt.graph.published_generation,
                    "state": "published",
                    "digest": receipt.adopted_digest.to_string(),
                },
            }));
        }
        let before_revision = self.workspace.session().revision();
        let before_runtime = crate::composition::observe_undo_redo_runtime(self);
        let session = self.workspace.session_mut();
        let undone = self
            .ui
            .controls
            .undo(session)
            .map_err(|e| internal(format!("undo: {e}")))?;
        if undone {
            let receipt = crate::composition::restore_plugin_state_after_undo_redo(
                self,
                crate::composition::ProjectEngineReattachOperation::Undo,
                before_revision,
                &before_runtime,
            );
            self.set_last_plugin_state_undo_restore(receipt);
            // The undo may have reverted a PPQN change — re-sync the
            // view-owned gesture so a stale pending selection cannot
            // arm confirm (the publish tail re-syncs too; this keeps
            // direct `op_project_undo` callers honest).
            let ppqn = self.workspace.session().project().ppqn.0;
            self.ui.ppqn_ui.borrow_mut().observe_current(ppqn);
        }
        self.ui_pump();
        Ok(json!({ "undone": undone }))
    }

    /// `syn.project.redo` — `ControlsUi::redo`, the redo counterpart
    /// of [`Self::op_project_undo`]（同じく recorder session 稼働中は
    /// 拒否）。
    ///
    /// # Errors
    /// [`ErrorBody`] when the session redo fails, or a recorder
    /// session is active.
    pub fn op_project_redo(&mut self) -> Result<Value, ErrorBody> {
        if self.recorder.active() {
            return Err(invalid(
                "project redo is unavailable while a recorder session is active",
            ));
        }
        if let Some(receipt) = self
            .adopt_preset_history(synvelis_project::controller::PresetHistoryDirection::Redo)
            .map_err(|error| invalid(format!("preset redo: {error:?}")))?
        {
            self.ui_pump();
            return Ok(json!({
                "redone": true,
                "preset_publication": {
                    "revision": receipt.revision.0,
                    "generation": receipt.graph.published_generation,
                    "state": "published",
                    "digest": receipt.adopted_digest.to_string(),
                },
            }));
        }
        let before_revision = self.workspace.session().revision();
        let before_runtime = crate::composition::observe_undo_redo_runtime(self);
        let session = self.workspace.session_mut();
        let redone = self
            .ui
            .controls
            .redo(session)
            .map_err(|e| internal(format!("redo: {e}")))?;
        if redone {
            let receipt = crate::composition::restore_plugin_state_after_undo_redo(
                self,
                crate::composition::ProjectEngineReattachOperation::Redo,
                before_revision,
                &before_runtime,
            );
            self.set_last_plugin_state_undo_restore(receipt);
            let ppqn = self.workspace.session().project().ppqn.0;
            self.ui.ppqn_ui.borrow_mut().observe_current(ppqn);
        }
        self.ui_pump();
        Ok(json!({ "redone": redone }))
    }

    // -- PPQN selection gesture (TIM-01 UI slice, synvelis#125) ---------
    //
    // The select → preview → confirm/cancel lifecycle is view-owned
    // (`PpqnUi`); these helpers drive it and mint the real
    // `syn.project.*` ops through the same paths the service
    // dispatches — no separate time model and no fake widget
    // actions. Widget intents reach them through `syn.project.ppqn`
    // (`op_project_ppqn` below); real OS window/pixel driving stays
    // the deferred external gate.

    /// The view-owned PPQN gesture read model — inspectable by views
    /// and headless drivers. Mutations go through the `ppqn_*`
    /// helpers or the `syn.project.*` ops (both re-sync it).
    pub fn ppqn_ui(&self) -> Ref<'_, PpqnUi> {
        self.ui.ppqn_ui.borrow()
    }

    /// Gesture step 1 — select `new_ppqn` under `policy`. Range is
    /// checked view-side (`1..=32767`); nothing is applied and no op
    /// is minted. Re-selecting replaces the pending candidate and
    /// discards its preview.
    ///
    /// # Errors
    /// [`PpqnUiError::OutOfRange`] when `new_ppqn` is outside the
    /// selectable range.
    pub fn ppqn_select(
        &mut self,
        new_ppqn: u32,
        policy: PpqnConversionPolicy,
    ) -> Result<(), PpqnUiError> {
        let live = self.workspace.session().project().ppqn.0;
        self.ui.ppqn_ui.borrow_mut().observe_current(live);
        self.ui.ppqn_ui.borrow_mut().select(new_ppqn, policy)
    }

    /// Gesture step 2 — run `syn.project.preview_ppqn` for the
    /// pending candidate through the real op path; the op feeds the
    /// result back into [`PpqnUi::record_preview`]. Fails when
    /// nothing is pending (select first).
    ///
    /// # Errors
    /// [`ErrorBody`] with `codes::INVALID_PARAMS` when no selection
    /// is pending, or the preview op's own rejection.
    pub fn ppqn_preview_pending(&mut self) -> Result<Value, ErrorBody> {
        let live = self.workspace.session().project().ppqn.0;
        self.ui.ppqn_ui.borrow_mut().observe_current(live);
        let params = self
            .ui
            .ppqn_ui
            .borrow()
            .preview_params()
            .ok_or_else(|| invalid("ppqn preview: no pending selection"))?;
        self.project_preview_ppqn(&params)
    }

    /// Gesture step 3a — confirm: `syn.project.set_ppqn` carrying the
    /// preview-time `expected_revision` CAS. Only possible after a
    /// preview that `applies`; a stale, mismatched, or rejected
    /// preview fails here instead of mutating.
    ///
    /// # Errors
    /// [`ErrorBody`] with `codes::INVALID_PARAMS` when no applicable
    /// preview is pending, or the `set_ppqn` op's own rejection
    /// (stale CAS, session gate, inexact sites under `exact`, …).
    pub fn ppqn_confirm(&mut self) -> Result<Value, ErrorBody> {
        let live = self.workspace.session().project().ppqn.0;
        self.ui.ppqn_ui.borrow_mut().observe_current(live);
        let confirm = self.ui.ppqn_ui.borrow().confirm_request().ok_or_else(|| {
            invalid("ppqn confirm: no applicable preview — select and preview first")
        })?;
        let params = confirm.params();
        self.project_set_ppqn(&params)
    }

    /// Gesture step 3b — cancel: drops the pending selection.
    /// Non-destructive by construction (nothing was ever applied);
    /// returns `true` when a pending selection was discarded.
    pub fn ppqn_cancel(&mut self) -> bool {
        self.ui.ppqn_ui.borrow_mut().cancel()
    }

    /// `syn.project.ppqn` — the params-carrying widget entry into the
    /// PPQN selection gesture (TIM-01 widget slice, synvelis#125).
    /// The Project tab's recommended-value Buttons mint this op via
    /// `rvf.ui.command.v1` `ppqn.select` with `{new_ppqn, policy,
    /// rounding?}`; Confirm/Cancel mint `ppqn.confirm`/`ppqn.cancel`
    /// with no payload. Params `{view_id, action}`:
    ///
    /// - `select` — `ppqn_select` + `ppqn_preview_pending` fused: the
    ///   pending candidate is recorded and its preview op runs in one
    ///   step. Returns `{view_id, selected, preview}` (`preview` is
    ///   the `syn.project.preview_ppqn` result verbatim).
    /// - `input_exact` / `input_round` — the same selection and preview
    ///   with only `{new_ppqn}` as input payload; the action fixes the
    ///   policy to `exact` or `round` with `nearest_even`.
    /// - `confirm` — `ppqn_confirm`: `syn.project.set_ppqn` carrying
    ///   the preview-time `expected_revision` CAS. Returns
    ///   `{view_id, confirmed, project}` (`project` is the
    ///   `project_info` payload after application).
    /// - `cancel` — `ppqn_cancel`. Returns `{view_id, canceled}`.
    ///
    /// Strict params — a widget spec or forged intent carrying an
    /// out-of-range `new_ppqn`, unknown `policy`/`rounding`, or wrong
    /// type is rejected (`INVALID_PARAMS`), never silently coerced.
    ///
    /// # Errors
    /// [`ErrorBody`] with `codes::INVALID_PARAMS` on malformed params,
    /// no applicable pending selection (confirm/cancel semantics
    /// enforced by [`PpqnUi`]), or the underlying op's own rejection.
    pub fn op_project_ppqn(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?;
        self.require_attached_view(view)?;
        match str_param(params, "action")? {
            action @ ("select" | "input_exact" | "input_round") => {
                let new_ppqn = u32::try_from(u64_param(params, "new_ppqn")?)
                    .map_err(|_| invalid("params.new_ppqn exceeds u32 range"))?;
                let (policy, rounding) = if action == "select" {
                    let rounding = match params.get("rounding") {
                        None | Some(Value::Null) => None,
                        Some(value) => Some(
                            value
                                .as_str()
                                .ok_or_else(|| invalid("params.rounding (string) required"))?,
                        ),
                    };
                    (str_param(params, "policy")?, rounding)
                } else {
                    if params.as_object().is_some_and(|fields| {
                        fields
                            .keys()
                            .any(|key| !matches!(key.as_str(), "view_id" | "action" | "new_ppqn"))
                    }) {
                        return Err(invalid("PPQN input action only accepts new_ppqn"));
                    }
                    if action == "input_exact" {
                        ("exact", None)
                    } else {
                        ("round", Some("nearest_even"))
                    }
                };
                let policy = ppqn_policy_wire_decode(policy, rounding)
                    .map_err(|e| invalid(format!("params: {e}")))?;
                self.ppqn_select(new_ppqn, policy)
                    .map_err(|e| invalid(format!("ppqn select: {e}")))?;
                let preview = self.ppqn_preview_pending()?;
                Ok(json!({
                    "view_id": view,
                    "selected": new_ppqn,
                    "preview": preview,
                }))
            }
            "confirm" => {
                let project = self.ppqn_confirm()?;
                Ok(json!({
                    "view_id": view,
                    "confirmed": project["ppqn"],
                    "project": project,
                }))
            }
            "cancel" => Ok(json!({
                "view_id": view,
                "canceled": self.ppqn_cancel(),
            })),
            other => Err(invalid(format!("unknown ppqn action {other}"))),
        }
    }

    // -- syn.signal_flow.* -------------------------------------------------

    /// `syn.signal_flow.view` — the headless Signal Flow projection
    /// (SF-05 slice 1, synvelis#108). Params `{view_id?, scope?,
    /// root?, roles?, collapsed?, max_nodes?, max_edges?,
    /// expected_revision?}`; anything unspecified falls back to the
    /// per-view persisted [`SignalFlowViewState::visual`] (default
    /// when the view never ran a visual op or is not dock-registered).
    /// The response is the full [`SignalFlowView`] wire shape —
    /// coverage, revisions, generations, nodes, edges, and status
    /// verbatim.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters.
    pub fn op_signal_flow_view(&self, params: &Value) -> Result<Value, ErrorBody> {
        let view = sf_view_param(params);
        let mut options =
            sf_view_state(self, &view).map_or_else(SignalFlowViewOptions::default, |sf| {
                sf.visual.view_options(
                    crate::app::SIGNAL_FLOW_MAX_NODES,
                    crate::app::SIGNAL_FLOW_MAX_EDGES,
                )
            });
        if let Some(scope) = params.get("scope") {
            options.scope = sf_scope(scope, params)?;
        }
        if let Some(roles) = params.get("roles") {
            options.roles = sf_roles(roles)?;
        }
        if let Some(collapsed) = params.get("collapsed") {
            options.collapsed = sf_entities(collapsed)?;
        }
        if params.get("max_nodes").is_some() {
            options.max_nodes = usize_param(params, "max_nodes")?;
        }
        if params.get("max_edges").is_some() {
            options.max_edges = usize_param(params, "max_edges")?;
        }
        if params.get("expected_revision").is_some() {
            options.expected_revision =
                Some(ProjectRevision(u64_param(params, "expected_revision")?));
        }
        let evidence = self.signal_flow_runtime_evidence();
        let view_result = signal_flow_graph(self.workspace.session(), &options, evidence.as_ref());
        Ok(signal_flow_view_json(&view_result))
    }

    /// `syn.signal_flow.visual` — visual-only mutation of the per-view
    /// persisted [`SignalFlowViewState::visual`] (SF-UX-02/07). The
    /// state lives in the workspace [`ViewState`] keyed by the wire
    /// `view_id`'s [`ViewInstanceId`], so `WorkspaceManager::capture`/
    /// `restore` round-trips it per view. `params.action` ∈
    /// `move_node|set_group|fold|unfold|zoom|pan|link_focus|
    /// set_scope`; the ack echoes `{ok, view, view_generation}`.
    /// Session revision, undo depth, engine graph builds, and the
    /// activation receipt are never touched — the visual state is a
    /// pure value type by construction.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unknown action, or a
    /// `view_id` that is not `"view-{n}"` shaped.
    pub fn op_signal_flow_visual(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = sf_view_param(params);
        let action = str_param(params, "action")?;
        let visual = &mut self.sf_view_state_mut(&view)?.visual;
        match action {
            "move_node" => {
                let entity = sf_entity_param(params, "entity")?;
                let x = f64_param(params, "x")?;
                let y = f64_param(params, "y")?;
                visual_move_node(visual, entity, [x, y]);
            }
            "set_group" => {
                let group = synvelis_workspace::SignalFlowVisualGroup {
                    id: u64_param(params, "group_id")?,
                    label: str_param(params, "label")?.to_string(),
                    members: sf_entities(
                        params
                            .get("members")
                            .ok_or_else(|| invalid("params.members required"))?,
                    )?,
                    collapsed: params
                        .get("collapsed")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                };
                visual_set_group(visual, group);
            }
            "fold" | "unfold" => {
                let entity = sf_entity_param(params, "entity")?;
                let folded = action == "fold"
                    && params
                        .get("folded")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                visual_fold(visual, entity, folded);
            }
            "zoom" => visual_set_zoom(visual, f64_param(params, "zoom")?),
            "pan" => {
                let x = f64_param(params, "x")?;
                let y = f64_param(params, "y")?;
                visual_set_pan(visual, [x, y]);
            }
            "link_focus" => {
                let focus = match params.get("entity") {
                    None | Some(Value::Null) => None,
                    Some(value) => Some(sf_entity(value, "entity")?),
                };
                visual_set_link_focus(visual, focus);
            }
            "set_scope" => {
                let scope = sf_scope(
                    params
                        .get("scope")
                        .ok_or_else(|| invalid("params.scope required"))?,
                    params,
                )?;
                visual_set_scope(visual, scope);
            }
            other => {
                return Err(invalid(format!(
                    "unknown signal_flow visual action {other}"
                )));
            }
        }
        Ok(json!({
            "ok": true,
            "view": view,
            "view_generation": visual.visual_revision,
        }))
    }

    /// `view_id` → dock-registered [`ViewInstanceId`] for the
    /// `syn.signal_flow.*` mutation/inspection/routing ops — the
    /// view is adopted into the workspace's detached pool on first
    /// use (kind/title from [`dock_view_info`] when the id is a
    /// composition-root view, [`ViewType::SignalFlow`] otherwise) so
    /// every per-view Signal Flow state lands in the persisted
    /// [`ViewState`] (SF-UX-07).
    fn sf_view_instance(&mut self, view: &str) -> Result<ViewInstanceId, ErrorBody> {
        let inst = parse_view_instance(view)
            .ok_or_else(|| invalid(format!("params.view_id must be \"view-{{n}}\", got {view}")))?;
        if !self.workspace.registry().contains(inst) {
            let (kind, title) = dock_view_info(view).map_or_else(
                || (ViewType::SignalFlow, view.to_string()),
                |i| (i.kind, i.title),
            );
            self.workspace
                .adopt_view(inst, kind, title.as_str(), None)
                .map_err(|e| dock_err(&e))?;
        }
        Ok(inst)
    }

    /// Mutable per-view [`SignalFlowViewState`] — adopts the view
    /// when needed, then returns (creating on first use) its
    /// workspace-owned state.
    fn sf_view_state_mut(&mut self, view: &str) -> Result<&mut SignalFlowViewState, ErrorBody> {
        let inst = self.sf_view_instance(view)?;
        Ok(self
            .workspace
            .state_mut(inst)
            .map_err(|e| dock_err(&e))?
            .signal_flow
            .get_or_insert_with(SignalFlowViewState::default))
    }

    /// `syn.signal_flow.inspection` — the view-local Signal Flow
    /// inspection focus (SF-UX-04). `params.action` ∈
    /// `inspect|set_mode|set_follow_source|back|forward`:
    ///
    /// - `inspect` takes `entity` (the `sf_entity` wire object) and
    ///   enters Explore mode, pushing the previous target onto the
    ///   session back-stack.
    /// - `set_mode` takes `mode` ∈ `follow|explore|pinned`.
    /// - `set_follow_source` takes `follow_source` — `null` clears,
    ///   `{"view": "view-{n}"}` or `{"group": <u64>}` narrows Follow.
    /// - `back`/`forward` walk the Explore history.
    ///
    /// The response echoes the resulting inspection focus. Link
    /// delivery retargets only Follow-mode focus whose source filter
    /// matches — Explore/Pinned are untouched, and the editing
    /// selection is never modified.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or an unknown action.
    pub fn op_signal_flow_inspection(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = sf_view_param(params);
        let inst = self.sf_view_instance(&view)?;
        let action = str_param(params, "action")?;
        match action {
            "inspect" => {
                let entity = sf_entity_param(params, "entity")?;
                self.workspace
                    .signal_flow_inspect(inst, entity)
                    .map_err(|e| dock_err(&e))?;
            }
            "set_mode" => {
                let mode = match str_param(params, "mode")? {
                    "follow" => InspectionMode::Follow,
                    "explore" => InspectionMode::Explore,
                    "pinned" => InspectionMode::Pinned,
                    other => {
                        return Err(invalid(format!(
                            "params.mode must be follow|explore|pinned, got {other}"
                        )));
                    }
                };
                self.workspace
                    .signal_flow_set_inspection_mode(inst, mode)
                    .map_err(|e| dock_err(&e))?;
            }
            "set_follow_source" => {
                let source = match params.get("follow_source") {
                    None | Some(Value::Null) => None,
                    Some(value) => {
                        if let Some(v) = value.get("view").and_then(Value::as_str) {
                            let view_inst = parse_view_instance(v).ok_or_else(|| {
                                invalid(format!(
                                    "params.follow_source.view must be \"view-{{n}}\", got {v}"
                                ))
                            })?;
                            Some(FollowSource::View(view_inst))
                        } else if let Some(g) = value.get("group").and_then(Value::as_u64) {
                            Some(FollowSource::Group(LinkGroupId(g)))
                        } else {
                            return Err(invalid(
                                "params.follow_source must be null|{\"view\": ...}|{\"group\": n}",
                            ));
                        }
                    }
                };
                self.workspace
                    .signal_flow_set_follow_source(inst, source)
                    .map_err(|e| dock_err(&e))?;
            }
            "back" => {
                self.workspace
                    .signal_flow_explore_back(inst)
                    .map_err(|e| dock_err(&e))?;
            }
            "forward" => {
                self.workspace
                    .signal_flow_explore_forward(inst)
                    .map_err(|e| dock_err(&e))?;
            }
            other => {
                return Err(invalid(format!(
                    "unknown signal_flow inspection action {other}"
                )));
            }
        }
        let state = self
            .workspace
            .state(inst)
            .map_err(|e| dock_err(&e))?
            .signal_flow
            .clone()
            .unwrap_or_default();
        Ok(json!({
            "ok": true,
            "view": view,
            "inspection": signal_flow_inspection_json(&state.inspection),
        }))
    }

    // Explicitly requested, bounded, read-only. Never run while hovering or
    // publish a matrix to the project engine as a side effect of inspection.
    fn probe_dropped_conversion(&self, inst: ViewInstanceId) -> Result<Value, ErrorBody> {
        let fixation = self
            .workspace
            .routing_gesture(inst)
            .ok_or_else(|| invalid("no routing gesture"))?;
        let preview = self
            .workspace
            .routing_gesture_preview(inst)
            .ok_or_else(|| invalid("no routing gesture"))?;
        let target = preview
            .dropped_target
            .ok_or_else(|| invalid("drop the target before probing"))?;
        let session = self.workspace.session();
        let project = session.project();
        if !self.workspace.routing_gesture_is_current(inst) {
            return Err(invalid("stale routing gesture; restart before probing"));
        }
        if !matches!(
            preview.assessment,
            Some(RoutingPortAssessment::NeedsMapping { .. })
        ) {
            return Err(invalid("no applicable conversion assessment"));
        }
        let endpoint = |id| {
            project
                .routing
                .ports
                .get(&id)
                .ok_or_else(|| invalid("routing port unavailable"))
        };
        let probe = synvelis_player::routing_conversion_probe::probe_strip_conversion(
            endpoint(fixation.source)?,
            endpoint(target)?,
        )
        .map_err(invalid)?;
        Ok(
            json!({"ok": true, "scope": "isolated-runtime-probe", "source": fixation.source.to_tagged(),
            "target": target.to_tagged(), "applied": false, "probe": probe}),
        )
    }

    /// `syn.signal_flow.routing` — the port-drag routing gesture
    /// (SF-UX-03). `params.action` ∈ `begin|hover|drop|probe_conversion|confirm|cancel|
    /// state`:
    ///
    /// - `begin` takes `port` (tagged `SemanticPortId`) — fixes view,
    ///   source port, project revision, port-capability generation
    ///   and window epoch.
    /// - `hover` takes `port` (tagged id, or `null` for empty canvas)
    ///   and returns the dry-run assessment — `compatible`,
    ///   `needs_mapping` (channel layouts differ; an explicit
    ///   `channel_map` is required to commit), or `prohibited`.
    /// - `drop` fixes the hovered candidate as the immutable target;
    ///   dropping on empty canvas cancels. Returns the fixed port or
    ///   `null`.
    /// - `probe_conversion` exercises a fixed, dropped internal mono/stereo pair
    ///   with signed test signals in an isolated graph; it never approves,
    ///   persists or connects the route.
    /// - `confirm` takes optional `channel_map` (`{"entries": [...]}`)
    ///   — the explicit channel-conversion consent. One atomic
    ///   `ProjectOp::Routing` commit = one undo boundary; stale
    ///   revision/capability/window outcomes return `stale` and never
    ///   retarget.
    /// - `cancel` takes optional `reason` ∈ `escape|pointer-cancel|
    ///   window-closed|target-deleted|input-scope-lost` (default
    ///   `escape`) — discards the preview, project untouched.
    /// - `state` returns the running gesture's fixation + preview.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unknown action, or a
    /// workspace refusal (no gesture, gesture already active,
    /// mid-transfer, non-stale project rejection).
    pub fn op_signal_flow_routing(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = sf_view_param(params);
        let inst = self.sf_view_instance(&view)?;
        let action = str_param(params, "action")?;
        match action {
            "begin" => {
                let port = sf_port_param(params, "port")?;
                let fixation = self
                    .workspace
                    .routing_gesture_begin(inst, port)
                    .map_err(|e| dock_err(&e))?;
                Ok(json!({
                    "ok": true,
                    "view": view,
                    "fixation": routing_fixation_json(&fixation),
                }))
            }
            "hover" => {
                let port = match params.get("port") {
                    None | Some(Value::Null) => None,
                    Some(value) => Some(sf_port(value, "port")?),
                };
                let assessment = self
                    .workspace
                    .routing_gesture_hover(inst, port)
                    .map_err(|e| dock_err(&e))?;
                Ok(json!({
                    "ok": true,
                    "view": view,
                    "assessment": assessment.as_ref().map(routing_assessment_json),
                }))
            }
            "drop" => {
                let dropped = self
                    .workspace
                    .routing_gesture_drop(inst)
                    .map_err(|e| dock_err(&e))?;
                Ok(json!({
                    "ok": true,
                    "view": view,
                    "dropped": dropped.map(SemanticPortId::to_tagged),
                }))
            }
            "probe_conversion" => self.probe_dropped_conversion(inst),
            "confirm" => {
                let channel_map = match params.get("channel_map") {
                    None | Some(Value::Null) => None,
                    Some(value) => Some(
                        serde_json::from_value::<ExplicitChannelMap>(value.clone())
                            .map_err(|e| invalid(format!("params.channel_map: {e}")))?,
                    ),
                };
                let outcome = self
                    .workspace
                    .routing_gesture_confirm(inst, channel_map.as_ref())
                    .map_err(|e| dock_err(&e))?;
                Ok(json!({
                    "ok": true,
                    "view": view,
                    "outcome": routing_outcome_json(&outcome),
                }))
            }
            "cancel" => {
                let reason = match params.get("reason").and_then(Value::as_str) {
                    None | Some("escape") => CancelReason::Escape,
                    Some("pointer-cancel") => CancelReason::PointerCancel,
                    Some("window-closed") => CancelReason::WindowClosed,
                    Some("target-deleted") => CancelReason::TargetDeleted,
                    Some("input-scope-lost") => CancelReason::InputScopeLost,
                    Some(other) => {
                        return Err(invalid(format!(
                            "params.reason must be escape|pointer-cancel|window-closed|target-deleted|input-scope-lost, got {other}"
                        )));
                    }
                };
                let outcome = self
                    .workspace
                    .routing_gesture_cancel(inst, reason)
                    .map_err(|e| dock_err(&e))?;
                Ok(json!({
                    "ok": true,
                    "view": view,
                    "outcome": routing_outcome_json(&outcome),
                }))
            }
            "state" => {
                let fixation = self.workspace.routing_gesture(inst);
                let preview = self.workspace.routing_gesture_preview(inst);
                Ok(json!({
                    "ok": true,
                    "view": view,
                    "gesture": fixation.map(|f| json!({
                        "fixation": routing_fixation_json(f),
                        "preview": preview.map(routing_preview_json),
                    })),
                }))
            }
            other => Err(invalid(format!(
                "unknown signal_flow routing action {other}"
            ))),
        }
    }

    // -- syn.vcs.* ---------------------------------------------------------

    /// `view_id` → registered [`ViewInstanceId`] for `syn.vcs.*` ops.
    /// VCS state is ensured for every spawned view; the op still
    /// requires a real dock-registered id so typos fail loudly.
    fn vcs_view_instance(&self, params: &Value) -> Result<ViewInstanceId, ErrorBody> {
        let view = str_param(params, "view_id")?;
        let inst = parse_view_instance(view)
            .ok_or_else(|| invalid(format!("params.view_id must be \"view-{{n}}\", got {view}")))?;
        if !self.workspace.registry().contains(inst) {
            return Err(invalid(format!("view {view} is not registered")));
        }
        Ok(inst)
    }

    /// The project store as a `ProjectStore` read port for Saved
    /// endpoints (`None` until `syn.project.new`/`open`).
    fn vcs_store_ref(&self) -> Option<&dyn ProjectStore> {
        self.store.as_ref().map(|s| -> &dyn ProjectStore { s })
    }

    /// `syn.vcs.view` — the headless History/A-B Visual Diff
    /// projection (VCS-04, synvelis#95). Params `{view_id}`; the
    /// response is the full [`VcsHistoryView`] wire shape — status,
    /// history rows, A/B selection, endpoint freshness, and the
    /// semantic diff verbatim. Pure read: freshness probes are the
    /// only backend touches.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters.
    pub fn op_vcs_view(&self, params: &Value) -> Result<Value, ErrorBody> {
        let view = self.vcs_view_instance(params)?;
        let ctx = VcsSession {
            backend: self.vcs_backend.as_deref(),
            controller: self.workspace.session().controller(),
            store: self.vcs_store_ref(),
            blobs: None,
        };
        Ok(vcs_view_json(&vcs_history_view(
            self.workspace.vcs(),
            view,
            &ctx,
        )))
    }

    /// `syn.vcs.visual{action:"open"}` — spawns a detached
    /// [`ViewType::VcsHistory`] view and returns its wire `view_id`.
    /// The id comes from the workspace's monotonic high-water mark
    /// (floored above the composition root's reserved
    /// `view-1`/`view-2`), so it can never collide with a late
    /// `adopt_view` and is never recycled after `close`.
    ///
    /// # Errors
    /// [`ErrorBody`] when the dock refuses the adoption.
    fn open_vcs_view(&mut self) -> Result<String, ErrorBody> {
        let next = self
            .workspace
            .view_id_watermark()
            .max(2)
            .checked_add(1)
            .ok_or_else(|| internal("vcs view id space exhausted"))?;
        let id =
            ViewInstanceId::new(next).ok_or_else(|| internal("vcs view id space exhausted"))?;
        self.workspace
            .adopt_view(id, ViewType::VcsHistory, "VCS History", None)
            .map_err(|e| dock_err(&e))?;
        Ok(format!("view-{next}"))
    }

    /// `syn.vcs.visual{action:"close"}` — removes a
    /// [`ViewType::VcsHistory`] view (dock entry, registry, per-view
    /// state, VCS state). Composition-root views are refused by kind
    /// so this op can never close `view-1`/`view-2`.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, a non-VCS view, or a
    /// workspace refusal.
    fn close_vcs_view(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        self.close_view_of_kinds(params, &[ViewType::VcsHistory], "vcs-history")
    }

    /// Shared teardown for `*.visual{action:"close"}` ops — removes a
    /// registered view whose kind is in `kinds` (composition-root
    /// views stay unreachable: the kind check refuses them). `label`
    /// names the surface family in the refusal so each op keeps its
    /// own error contract. Runs the same probe-lease release,
    /// dock/registry/state removal, and UI-side subscription cleanup
    /// `syn.view.close` performs.
    fn close_view_of_kinds(
        &mut self,
        params: &Value,
        kinds: &[ViewType],
        label: &str,
    ) -> Result<Value, ErrorBody> {
        let view_name = str_param(params, "view_id")?.to_string();
        let inst = parse_view_instance(&view_name).ok_or_else(|| {
            invalid(format!(
                "params.view_id must be \"view-{{n}}\", got {view_name}"
            ))
        })?;
        if !self.workspace.registry().contains(inst) {
            return Err(invalid(format!("view {view_name} is not registered")));
        }
        let allowed = self
            .workspace
            .registry()
            .descriptor(inst)
            .is_some_and(|d| kinds.contains(&d.kind));
        if !allowed {
            return Err(invalid(format!(
                "view {view_name} is not a closeable {label} view"
            )));
        }
        // Same probe-lease release as `syn.view.close` — a spawned
        // view can hold subscriber leases like any logical view.
        self.release_view_probe_leases(inst)?;
        self.workspace.remove_view(inst).map_err(|e| dock_err(&e))?;
        if let Some(editor) = &mut self.library_connection_editor {
            editor.forget(inst);
        }
        // View-scoped compare evidence dies with the view — an
        // orphaned session must never attach to a later view that
        // reuses the id space (e.g. after a project switch).
        self.ui.variant_diff.sessions.remove(&inst);
        // Mirror `syn.view.close`'s UI-side cleanup: a client may have
        // attached controls/subscriptions/frame state to the wire
        // `view_id` even though the view itself is headless.
        let session = self.workspace.session_mut();
        self.ui.controls.close_view(session, &view_name);
        self.ui.viz.close_view(&view_name);
        self.ui.views.remove(&view_name);
        self.ui.subscriptions.retain(|(v, _)| v != &view_name);
        self.ui.frame_seq.retain(|(v, _), _| v != &view_name);
        self.ui.surfaces.retain(|(v, _)| v != &view_name);
        self.ui_pump();
        self.push_notify(
            "syn.view.state",
            json!({ "view_id": view_name, "attached": false, "closed": true }),
        );
        Ok(json!({ "ok": true, "view_id": view_name, "closed": true }))
    }

    /// `syn.vcs.visual` — one op on a view's VCS history state
    /// (VCS-04). Lifecycle actions `open` (spawn a detached
    /// `VcsHistory` view, no `view_id`) and `close` (`view_id`,
    /// VCS-kind views only) manage the view itself; the remaining
    /// actions — `refresh|load_more|select_node|pin|compare|
    /// view_mode|clear` — mutate only the view's headless VCS state.
    /// `select_node` takes `index`, `pin` takes `side`
    /// (`before|after`) + `endpoint`, `view_mode` takes `mode`
    /// (`side_by_side|change_focus`). State acks are minimal — query
    /// [`Self::op_vcs_view`] for the projection. Every action is
    /// read-only toward project, undo, transport, engine, index, and
    /// worktree by construction (`VcsSession` holds shared refs).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or a [`VcsUiError`]
    /// failure (recorded verbatim in the view's `last_error`).
    pub fn op_vcs_visual(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let action = str_param(params, "action")?;
        // Lifecycle actions manage the view itself — they run outside
        // `with_vcs` because spawn/remove need `&mut workspace`.
        match action {
            "open" => {
                let view_id = self.open_vcs_view()?;
                return Ok(json!({ "ok": true, "view_id": view_id, "opened": true }));
            }
            "close" => return self.close_vcs_view(params),
            _ => {}
        }
        let view_name = str_param(params, "view_id")?.to_string();
        let view = self.vcs_view_instance(params)?;
        // Parse every action argument up front — param errors must
        // not depend on view/backend state.
        let op = match action {
            "refresh" => VcsOp::Refresh,
            "load_more" => VcsOp::LoadMore,
            "select_node" => VcsOp::SelectNode(usize_param(params, "index")?),
            "pin" => {
                let side = match str_param(params, "side")? {
                    "before" => PinSide::Before,
                    "after" => PinSide::After,
                    other => {
                        return Err(invalid(format!(
                            "params.side must be before|after, got {other}"
                        )));
                    }
                };
                VcsOp::Pin(side, vcs_endpoint_request(params)?)
            }
            "compare" => VcsOp::Compare,
            "view_mode" => {
                let mode = match str_param(params, "mode")? {
                    "side_by_side" => VcsViewMode::SideBySide,
                    "change_focus" => VcsViewMode::ChangeFocus,
                    other => {
                        return Err(invalid(format!(
                            "params.mode must be side_by_side|change_focus, got {other}"
                        )));
                    }
                };
                VcsOp::ViewMode(mode)
            }
            "clear" => VcsOp::Clear,
            other => return Err(invalid(format!("unknown vcs action {other}"))),
        };
        // Field-level borrows, not `self.vcs_store_ref()`: the method
        // would borrow all of `self` and collide with `with_vcs`'s
        // mutable `workspace` borrow.
        let backend = self.vcs_backend.as_deref();
        let store = self.store.as_ref().map(|s| -> &dyn ProjectStore { s });
        let cancel = VcsCancel::new();
        self.workspace
            .with_vcs(|views, session| {
                let ctx = VcsSession {
                    backend,
                    controller: session.controller(),
                    store,
                    blobs: None,
                };
                match op {
                    VcsOp::Refresh => views.refresh_history(view, &ctx, None, &cancel),
                    VcsOp::LoadMore => views.load_more_history(view, &ctx, &cancel),
                    VcsOp::SelectNode(index) => views.select_node(view, index),
                    VcsOp::Pin(side, request) => {
                        views.pin_endpoint(view, &ctx, side, &request, &cancel)
                    }
                    VcsOp::Compare => views.compare_selection(view, &ctx, &cancel),
                    VcsOp::ViewMode(mode) => {
                        views.set_view_mode(view, mode);
                        Ok(())
                    }
                    VcsOp::Clear => {
                        views.clear_selection(view);
                        Ok(())
                    }
                }
            })
            .map_err(vcs_ui_err)?;
        Ok(json!({ "ok": true, "view_id": view_name }))
    }

    // -- syn.library.* ------------------------------------------------------

    /// `view_id` → registered [`ViewInstanceId`] for `syn.library.*`
    /// ops, restricted to [`ViewType::AssetLibrary`] views — a
    /// mistyped or wrong-kind id fails loudly instead of lazily
    /// minting a model on an unrelated surface.
    pub(crate) fn library_view_instance(
        &self,
        params: &Value,
    ) -> Result<(String, ViewInstanceId), ErrorBody> {
        let view = str_param(params, "view_id")?;
        let inst = parse_view_instance(view)
            .ok_or_else(|| invalid(format!("params.view_id must be \"view-{{n}}\", got {view}")))?;
        if !self.workspace.registry().contains(inst) {
            return Err(invalid(format!("view {view} is not registered")));
        }
        let is_library = self
            .workspace
            .registry()
            .descriptor(inst)
            .is_some_and(|d| d.kind == ViewType::AssetLibrary);
        if !is_library {
            return Err(invalid(format!("view {view} is not an asset-library view")));
        }
        Ok((view.to_string(), inst))
    }

    /// [`ErrorBody`] for a `syn.library.*` op whose provider backend
    /// was never bound — typed `unavailable`, never a fabricated
    /// empty catalog.
    fn library_unavailable() -> ErrorBody {
        ErrorBody::new(
            codes::UNAVAILABLE,
            "asset library backend not bound — syn.library providers are empty",
        )
    }

    /// `syn.library.providers` — the registered provider descriptors
    /// projected to wire form. Independent of any view: the selector
    /// needs the catalog before a browser view exists. Empty list
    /// when no [`synvelis_workspace::LibraryBackend`] is bound.
    ///
    /// # Errors
    /// Never for valid params — an unbound backend is an empty list,
    /// not an error.
    pub fn op_library_providers(&self, _params: &Value) -> Result<Value, ErrorBody> {
        Ok(json!({ "providers": self.workspace.library().providers() }))
    }

    /// `syn.library.visual{action:"open"}` — spawns a detached
    /// [`ViewType::AssetLibrary`] view and returns its wire `view_id`.
    /// Same monotonic-id discipline as `open_vcs_view`.
    ///
    /// # Errors
    /// [`ErrorBody`] when the dock refuses the adoption.
    fn open_library_view(&mut self) -> Result<String, ErrorBody> {
        let next = self
            .workspace
            .view_id_watermark()
            .max(2)
            .checked_add(1)
            .ok_or_else(|| internal("library view id space exhausted"))?;
        let id =
            ViewInstanceId::new(next).ok_or_else(|| internal("library view id space exhausted"))?;
        self.workspace
            .adopt_view(id, ViewType::AssetLibrary, "Asset Library", None)
            .map_err(|e| dock_err(&e))?;
        Ok(format!("view-{next}"))
    }

    /// `syn.library.visual` — lifecycle for the Asset Library surface:
    /// `open` (no `view_id`) spawns a detached view; `close`
    /// (`view_id`) removes an `AssetLibrary`-kind view through the
    /// shared `close_view_of_kinds` teardown (dock/registry/per-view
    /// state/UI-side cleanup identical to `syn.view.close`).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or a workspace refusal.
    pub fn op_library_visual(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let action = str_param(params, "action")?;
        match action {
            "open" => {
                let view_id = self.open_library_view()?;
                Ok(json!({ "ok": true, "view_id": view_id, "opened": true }))
            }
            "close" => self.close_view_of_kinds(params, &[ViewType::AssetLibrary], "asset-library"),
            other => Err(invalid(format!("unknown library action {other}"))),
        }
    }

    /// `syn.library.view` — the full projection for one Asset Library
    /// view: registered providers, the typed [`LibraryViewState`]
    /// verbatim (coverage/search/pin/preview/import/drag/fault), and
    /// the deterministic driver-neutral [`ViewSpec`] a Fake/Mock/GPUI
    /// driver mounts unchanged. Reconciles the job ledger first — a
    /// parked import commit lands and job terminals materialize before
    /// the state is read. Provider freshness probes already happened
    /// inside the actions that filled the state.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unregistered/wrong-kind
    /// view, or an unbound library backend.
    pub fn op_library_view(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let (view_name, inst) = self.library_view_instance(params)?;
        let connection_panel = self
            .library_connection_editor
            .as_ref()
            .map(|e| e.panel(inst));
        let import = self.library_import.services();
        self.workspace
            .with_library(|views, session| -> Result<Value, ErrorBody> {
                let ports = import.map(|s| synvelis_workspace::LibraryImportPorts {
                    store: &s.store,
                    blobs: s.blobs.as_ref(),
                    publisher: s.publisher.as_ref(),
                });
                let revision_before = session.revision();
                views.reconcile_jobs(session.controller_mut(), ports.as_ref());
                if session.revision() != revision_before {
                    session.notify_committed_change();
                }
                // The spec's jobs panel is the app-owned ledger
                // snapshot — every attached window projects the same
                // `job_key`-addressed rows (ALIB-05-MW2).
                let jobs = views.jobs_snapshot();
                let model = views
                    .model_mut(inst)
                    .ok_or_else(Self::library_unavailable)?;
                let mut spec = synvelis_workspace::library_spec(model, &jobs);
                if let Some(panel) = connection_panel
                    && let ruviform_ui::view::ComponentSpec::Panel(root) = &mut spec.root
                {
                    root.children.insert(0, panel);
                }
                Ok(json!({
                    "view_id": view_name,
                    "providers": model.providers(),
                    "state": model.state(),
                    "spec": spec,
                }))
            })
    }

    /// `syn.library.jobs` — the app-owned job ledger projected to wire
    /// form: every preview/import job across every view and window,
    /// with lifecycle `queued`/`running`/`cancel-requested`/`done`
    /// plus the typed terminal (`committed-live`/`cancelled`/`failed`/
    /// `recoverable`/`stale-revision`/`preview-ready`/`preview-plan`).
    /// Reconciles first — a parked commit lands before the snapshot so
    /// the ledger never reports a commit the project has not seen.
    /// Optional `job_key` narrows the projection to one entry.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters only — the ledger itself is
    /// always available (empty list when no job ever ran).
    pub fn op_library_jobs(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let import = self.library_import.services();
        let mut jobs = self.workspace.with_library(
            |views, session| -> Result<Vec<synvelis_workspace::LibraryJobWire>, ErrorBody> {
                let ports = import.map(|s| synvelis_workspace::LibraryImportPorts {
                    store: &s.store,
                    blobs: s.blobs.as_ref(),
                    publisher: s.publisher.as_ref(),
                });
                let revision_before = session.revision();
                views.reconcile_jobs(session.controller_mut(), ports.as_ref());
                if session.revision() != revision_before {
                    session.notify_committed_change();
                }
                Ok(views.jobs_snapshot())
            },
        )?;
        if let Some(key) = params.get("job_key").and_then(Value::as_str) {
            jobs.retain(|j| j.job_key == key);
        }
        Ok(json!({ "jobs": jobs }))
    }

    /// `syn.library.imports` — `synvelis_library::inspect_imports`
    /// over the bound import services: every durable manifest row
    /// plus its project-registry `applied` state, correlated with the
    /// app-owned ledger (`job` carries the entry's wire projection —
    /// the same `import:<tagged>` key `syn.library.jobs` reports —
    /// `null` when the import never ran through this process's
    /// ledger). Reconciles first, same as `syn.library.jobs` — a
    /// parked commit lands before `applied` is computed (ALIB-05
    /// residual, synvelis#643).
    ///
    /// # Errors
    /// [`ErrorBody`] `unavailable` when no import services are bound;
    /// `service_error` on staging-root read failures.
    pub fn op_library_imports(&mut self, _params: &Value) -> Result<Value, ErrorBody> {
        let Some(import) = self.library_import.services() else {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "asset library import services not bound — import inspection unavailable",
            ));
        };
        self.workspace
            .with_library(|views, session| -> Result<Value, ErrorBody> {
                let ports = synvelis_workspace::LibraryImportPorts {
                    store: &import.store,
                    blobs: import.blobs.as_ref(),
                    publisher: import.publisher.as_ref(),
                };
                let revision_before = session.revision();
                views.reconcile_jobs(session.controller_mut(), Some(&ports));
                if session.revision() != revision_before {
                    session.notify_committed_change();
                }
                let manifest_rows =
                    synvelis_library::inspect_imports(&import.store, session.controller().live())
                        .map_err(|e| internal(format!("inspect_imports: {e}")))?;
                let ledger: std::collections::BTreeMap<String, synvelis_workspace::LibraryJobWire> =
                    views
                        .jobs_snapshot()
                        .into_iter()
                        .map(|j| (j.job_key.clone(), j))
                        .collect();
                let live_revision = session.controller().live_revision().0;
                let imports: Vec<Value> = manifest_rows
                    .into_iter()
                    .map(|row| {
                        let job_key =
                            synvelis_workspace::LibraryJobLedger::import_key(row.import_id);
                        let job = ledger.get(&job_key);
                        let job_in_flight = job
                            .is_some_and(|j| j.state != synvelis_workspace::LibraryJobState::Done);
                        let manifest_valid =
                            synvelis_library::read_import_recovery(&import.store, row.import_id)
                                .is_ok();
                        let rebase_required = manifest_valid
                            && !row.applied
                            && row.expected_project_revision.0 != live_revision;
                        json!({
                            "import_id": row.import_id.to_tagged(),
                            "stage": row.stage,
                            "content_digest": row.content_digest,
                            "byte_len": row.byte_len,
                            "expected_project_revision": row.expected_project_revision.0,
                            "applied": row.applied,
                            "publish_indeterminate": row.publish_indeterminate,
                            "job_key": job_key,
                            "job": job,
                            "recovery": {
                                "manifest_valid": manifest_valid,
                                "targeted_retry": manifest_valid && !job_in_flight,
                                "targeted_rebase": manifest_valid && !row.applied && !job_in_flight,
                                "rebase_required": rebase_required,
                                "job_in_flight": job_in_flight,
                            },
                        })
                    })
                    .collect();
                Ok(json!({ "imports": imports }))
            })
    }

    /// `syn.library.action` — one decoded [`LibraryAction`] against a
    /// view's model. Params are `{view_id, action: <tag>, ...fields}`
    /// where the action fields deserialize verbatim into the
    /// internally-tagged enum (`browse.refresh`, `entry.pin`,
    /// `preview.fetch`, `import.submit`, `drag.begin`, …). Import
    /// actions compose the injected [`LibraryImportServices`] ports
    /// and the session [`ProjectController`] — the only path that may
    /// mutate project state, always at the intent's expected revision.
    /// The ack is minimal; query [`Self::op_library_view`] for the
    /// projection.
    ///
    /// `preview.fetch`/`import.submit`/`import.retry` are jobs
    /// (ALIB-05): through `Service::call` they return
    /// `CallOutcome::Job` (ruviform owns the worker + `job` events);
    /// on this direct surface they run on an app-spawned thread and
    /// the ack carries `{job_key, queued: true}`. Either way the job
    /// lands in the app-owned ledger — `syn.library.jobs` is the
    /// cross-view projection, `import.cancel` the cooperative cancel.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unregistered/wrong-kind
    /// view, or an unbound library backend. Action-level failures are
    /// *not* op errors — they land in `state.fault`/the typed surface
    /// states so drivers can render them.
    pub fn op_library_action(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        match self.library_action_effect(params)? {
            LibraryActionEffect::Result(v) => Ok(v),
            LibraryActionEffect::Job { plan, .. } => {
                let job_key = plan.key.clone();
                let view_name = plan_view_name(params);
                let drive = synvelis_workspace::DirectJobDrive {
                    token: plan.cx.cancel.clone(),
                    ledger: plan.ledger.clone(),
                    key: job_key.clone(),
                };
                // The direct surface has no runtime to own the
                // worker — the app thread runs the same body with the
                // ledger-only drive. Terminals land on the ledger
                // either way; reconcile materializes them on read.
                let spawned = std::thread::Builder::new()
                    .name(format!("sv-lib-job-{job_key}"))
                    .spawn(move || {
                        let _ = synvelis_workspace::run_plan_job(&plan, &drive);
                    });
                match spawned {
                    Ok(_) => Ok(json!({
                        "ok": true, "view_id": view_name,
                        "job_key": job_key, "queued": true,
                    })),
                    Err(e) => Err(internal(format!("library job spawn failed: {e}"))),
                }
            }
        }
    }

    /// The `CallOutcome` variant of [`Self::op_library_action`] —
    /// `Service::call` routes `syn.library.action` here so job-shaped
    /// actions return `CallOutcome::Job` (immediate `{job,label}` ack,
    /// `job` lifecycle events, `job.cancel` support) while every other
    /// action keeps the plain `CallOutcome::Result`.
    ///
    /// # Errors
    /// [`ErrorBody`] on the same conditions as `op_library_action`.
    pub fn library_action_call(
        &mut self,
        params: &Value,
    ) -> Result<ruviform_ui::CallOutcome, ErrorBody> {
        match self.library_action_effect(params)? {
            LibraryActionEffect::Result(v) => Ok(ruviform_ui::CallOutcome::Result(v)),
            LibraryActionEffect::Job { plan, label } => Ok(ruviform_ui::CallOutcome::Job(
                ruviform_ui::JobSpec::new(label, move |ctx: &ruviform_ui::JobContext| {
                    let drive = RuntimeJobDrive {
                        ctx,
                        token: plan.cx.cancel.clone(),
                        ledger: plan.ledger.clone(),
                        key: plan.key.clone(),
                    };
                    synvelis_workspace::run_plan_job(&plan, &drive)
                }),
            )),
        }
    }

    /// Shared dispatch for `syn.library.action`: reconciles the job
    /// ledger, then produces either a synchronous result or a
    /// [`LibraryJobPlan`] the caller spawns. Job actions deduplicate
    /// by ledger key — resubmitting a live `import:<id>` answers
    /// `in-flight` instead of double-registering (one `ImportId` is
    /// never two jobs, from any view).
    #[allow(clippy::too_many_lines)] // one arm per job action — a flat dispatch table
    fn library_action_effect(&mut self, params: &Value) -> Result<LibraryActionEffect, ErrorBody> {
        use synvelis_workspace::{
            JOB_ID_BAND, LibraryJobBegin, LibraryJobCancel, LibraryJobKind, LibraryJobLedger,
            LibraryJobPlan,
        };
        let (view_name, inst) = self.library_view_instance(params)?;
        // Strip `view_id` — the enum is `deny_unknown_fields` and the
        // action payload is everything else, verbatim.
        let mut action_params = params.clone();
        if let Some(obj) = action_params.as_object_mut() {
            obj.remove("view_id");
        }
        let action: synvelis_workspace::LibraryAction =
            serde_json::from_value(action_params).map_err(|e| invalid(format!("params: {e}")))?;
        let import = self.library_import.services();
        self.workspace
            .with_library(|views, session| -> Result<LibraryActionEffect, ErrorBody> {
                let ports = import.map(|s| synvelis_workspace::LibraryImportPorts {
                    store: &s.store,
                    blobs: s.blobs.as_ref(),
                    publisher: s.publisher.as_ref(),
                });
                // Reconcile before dispatch — a parked commit lands on
                // the real controller, and cancel/job-state reads see
                // the freshest truth. Verified imports commit inside
                // `import_verified` rather than `ProjectSession::apply`,
                // so the post-commit notifications are replayed when
                // the revision moved (an idempotent replay does not).
                let ledger = views.jobs();
                // Decoded placements are still rejectable until the
                // live CAS, even after the worker reaches commit-pending.
                // Process an explicit cancel before that reconcile.
                if let synvelis_workspace::LibraryAction::ImportCancel { import_id, job_key } = &action {
                    let key = match (import_id, job_key) {
                        (Some(raw), _) => synvelis_workspace::LibraryViewModel::parse_import_id(raw)
                            .ok().map(LibraryJobLedger::import_key),
                        (None, Some(key)) => Some(key.clone()),
                        (None, None) => None,
                    };
                    if let Some(key) = key
                        && let Ok(mut l) = ledger.lock()
                    {
                        l.cancel_audio_before_reconcile(&key);
                    }
                }
                let revision_before = session.revision();
                let reconciled = views.reconcile_jobs(session.controller_mut(), ports.as_ref());
                let principal = views
                    .backend()
                    .map(|b| b.principal.clone())
                    .ok_or_else(Self::library_unavailable)?;
                let credentials = views.credentials();
                let model = views
                    .model_mut(inst)
                    .ok_or_else(Self::library_unavailable)?;
                let job_cx = move |token: synvelis_library::CancellationToken| {
                    let mut cx = synvelis_library::ProviderContext::new(principal.clone());
                    cx.credentials.clone_from(&credentials);
                    cx.cancel = token;
                    cx
                };
                let result = match &action {
                    synvelis_workspace::LibraryAction::ImportCancel { import_id, job_key } => {
                        let key = match (import_id, job_key) {
                            (Some(v), _) => {
                                match synvelis_workspace::LibraryViewModel::parse_import_id(v) {
                                    Ok(id) => Some(LibraryJobLedger::import_key(id)),
                                    Err(f) => {
                                        model.set_fault(f);
                                        None
                                    }
                                }
                            }
                            (None, Some(k)) => Some(k.clone()),
                            (None, None) => {
                                model.set_fault(synvelis_workspace::LibraryFault::new(
                                    synvelis_workspace::LibraryReason::Malformed,
                                    None,
                                    "import.cancel requires import_id or job_key",
                                ));
                                None
                            }
                        };
                        match key {
                            None => LibraryActionEffect::Result(
                                json!({ "ok": true, "view_id": view_name }),
                            ),
                            Some(key) => match ledger.lock().map(|mut l| l.request_cancel(&key)) {
                                Ok(LibraryJobCancel::Requested) => LibraryActionEffect::Result(
                                    json!({"ok": true, "view_id": view_name, "job_key": key,
                                           "status": "cancel-requested"}),
                                ),
                                Ok(LibraryJobCancel::Terminal(terminal)) => {
                                    LibraryActionEffect::Result(
                                        json!({"ok": true, "view_id": view_name, "job_key": key,
                                               "status": "terminal", "terminal": terminal}),
                                    )
                                }
                                Ok(LibraryJobCancel::Unknown) => LibraryActionEffect::Result(
                                    json!({"ok": true, "view_id": view_name, "job_key": key,
                                           "status": "unknown-job"}),
                                ),
                                Err(_) => return Err(internal("library job ledger lock poisoned")),
                            },
                        }
                    }
                    synvelis_workspace::LibraryAction::PreviewCancel {} => {
                        // The ledger owns the job token — cancel it for
                        // this view's preview key; the model arm keeps
                        // the surface's own typed Cancelled for direct
                        // model use.
                        let key = LibraryJobLedger::preview_key(inst);
                        if let Ok(mut l) = ledger.lock() {
                            let _ = l.request_cancel(&key);
                        }
                        model.apply(&action, ports.as_ref(), Some(session.controller_mut()));
                        LibraryActionEffect::Result(json!({ "ok": true, "view_id": view_name }))
                    }
                    synvelis_workspace::LibraryAction::PreviewFetch {
                        locator,
                        allow_full_object,
                    } => {
                        let key = LibraryJobLedger::preview_key(inst);
                        match ledger.lock().map(|mut l| {
                            l.begin(key.clone(), LibraryJobKind::PreviewFetch, inst, None, None)
                        }) {
                            Ok(LibraryJobBegin::InFlight) => LibraryActionEffect::Result(
                                json!({"ok": true, "view_id": view_name, "job_key": key,
                                       "status": "in-flight"}),
                            ),
                            Ok(LibraryJobBegin::Spawn { token, epoch }) => {
                                if let Ok((provider, asset)) =
                                    model.prepare_preview_at(locator, &key, epoch)
                                {
                                    LibraryActionEffect::Job {
                                        plan: Box::new(LibraryJobPlan {
                                            key: key.clone(),
                                            kind: LibraryJobKind::PreviewFetch,
                                            view: inst,
                                            provider,
                                            cx: job_cx(token),
                                            ledger: ledger.clone(),
                                            intent: None,
                                            store: None,
                                            blobs: None,
                                            publisher: None,
                                            project: None,
                                            live_revision: 0,
                                            id_seed: 0,
                                            asset: Some(asset),
                                            allow_full_object: *allow_full_object,
                                        }),
                                        label: "syn.library.preview.fetch",
                                    }
                                } else {
                                    if let Ok(mut l) = ledger.lock() {
                                        l.abort(&key);
                                    }
                                    LibraryActionEffect::Result(
                                        json!({ "ok": true, "view_id": view_name }),
                                    )
                                }
                            }
                            Err(_) => return Err(internal("library job ledger lock poisoned")),
                        }
                    }
                    synvelis_workspace::LibraryAction::ImportRebase { import_id, .. } => {
                        let in_flight = if let Ok(target) =
                            synvelis_workspace::LibraryViewModel::parse_import_id(import_id)
                        {
                            let key = LibraryJobLedger::import_key(target);
                            let live = match ledger.lock() {
                                Ok(l) => l.is_in_flight(&key),
                                Err(_) => {
                                    return Err(internal("library job ledger lock poisoned"));
                                }
                            };
                            Some((key, live))
                        } else {
                            None
                        };
                        if let Some((key, true)) = in_flight {
                            LibraryActionEffect::Result(
                                json!({"ok": true, "view_id": view_name, "job_key": key,
                                       "status": "in-flight"}),
                            )
                        } else {
                            model.apply(&action, ports.as_ref(), Some(session.controller_mut()));
                            LibraryActionEffect::Result(json!({ "ok": true, "view_id": view_name }))
                        }
                    }
                    synvelis_workspace::LibraryAction::ImportSubmit { .. }
                    | synvelis_workspace::LibraryAction::ImportRetry { .. } => 'admit: {
                        use synvelis_workspace::{LibraryAction, LibraryViewModel};
                        let rejected = || LibraryActionEffect::Result(
                            json!({"ok": true, "view_id": view_name})
                        );
                        let Some(services) = import else {
                            model.apply(&action, None, Some(session.controller_mut()));
                            break 'admit rejected();
                        };
                        let raw_id = match &action {
                            LibraryAction::ImportSubmit { import_id, .. } => Some(import_id),
                            LibraryAction::ImportRetry { import_id } => import_id.as_ref(),
                            _ => unreachable!("only submit and retry enter import admission"),
                        };
                        let id = if let Some(raw) = raw_id {
                            match LibraryViewModel::parse_import_id(raw) {
                                Ok(id) => id,
                                Err(fault) => {
                                    model.set_fault(fault);
                                    break 'admit rejected();
                                }
                            }
                        } else if let Some(pending) = model.pending_import_id() {
                            pending
                        } else {
                            model.apply(&action, ports.as_ref(), Some(session.controller_mut()));
                            break 'admit rejected();
                        };
                        let key = LibraryJobLedger::import_key(id);
                        let in_flight = || LibraryActionEffect::Result(
                            json!({"ok": true, "view_id": view_name, "job_key": key, "status": "in-flight"})
                        );
                        let lock = || ledger.lock().map_err(|_| internal("library job ledger lock poisoned"));
                        // Recovery owns an earlier attempt, unlike a fresh submit.
                        // Keep its historical invalidation contract: if the durable
                        // manifest/provider cannot be recovered, remove the obsolete
                        // recovery job rather than advertising it as still retryable.
                        let recovery_token = if matches!(&action, LibraryAction::ImportRetry { .. }) {
                            match lock()?.begin(key.clone(), LibraryJobKind::ImportRetry, inst, Some(id.to_tagged()), None) {
                                LibraryJobBegin::Spawn { token, .. } => Some(token),
                                LibraryJobBegin::InFlight => break 'admit in_flight(),
                            }
                        } else {
                            if lock()?.is_in_flight(&key) {
                                break 'admit in_flight();
                            }
                            None
                        };
                        // Do not hold the ledger lock during provider or manifest I/O.
                        let (kind, label, allow_full_object, prepared) = match &action {
                            LibraryAction::ImportSubmit {
                                import_id, locator, expected_project_revision, allow_full_object, target,
                            } => (
                                LibraryJobKind::ImportSubmit, "syn.library.import.submit", *allow_full_object,
                                model.prepare_import_job(import_id, locator, *expected_project_revision,
                                    *allow_full_object, target.as_deref(), session.revision().0, &key),
                            ),
                            LibraryAction::ImportRetry { import_id } => (
                                LibraryJobKind::ImportRetry, "syn.library.import.retry", false,
                                model.prepare_import_retry(&key, import_id.as_ref(), ports.as_ref()),
                            ),
                            _ => unreachable!("only submit and retry enter import admission"),
                        };
                        let Ok((provider, intent)) = prepared else {
                            if recovery_token.is_some() {
                                lock()?.abort(&key);
                            }
                            break 'admit rejected();
                        };
                        let (token, seed) = {
                            let mut ledger = lock()?;
                            let token = if let Some(token) = recovery_token {
                                ledger.set_intent(&key, intent.clone());
                                token
                            } else {
                                match ledger.begin(key.clone(), kind, inst, Some(id.to_tagged()), Some(intent.clone())) {
                                    LibraryJobBegin::Spawn { token, .. } => token,
                                    LibraryJobBegin::InFlight => break 'admit in_flight(),
                                }
                            };
                            if intent.target.is_some() {
                                ledger.set_audio_baseline(&key, session.controller().baseline_identity());
                            }
                            (token, ledger.alloc_band(session.controller().peek_raw_id()))
                        };
                        // Keep the scratch job's existing disjoint reservation; never
                        // draw IDs for a rejected request or a duplicate in-flight job.
                        while session.controller().peek_raw_id() <= seed + JOB_ID_BAND {
                            let _ = session.controller_mut().draw_raw_id();
                        }
                        LibraryActionEffect::Job {
                            plan: Box::new(LibraryJobPlan {
                                key, kind, view: inst, provider, cx: job_cx(token),
                                ledger: ledger.clone(), intent: Some(intent),
                                store: Some(services.store.clone()), blobs: Some(services.blobs.clone()),
                                publisher: Some(services.publisher.clone()),
                                project: Some(session.controller().live().clone()),
                                live_revision: session.revision().0, id_seed: seed,
                                asset: None, allow_full_object,
                            }),
                            label,
                        }
                    }
                    _ => {
                        model.apply(&action, ports.as_ref(), Some(session.controller_mut()));
                        LibraryActionEffect::Result(json!({ "ok": true, "view_id": view_name }))
                    }
                };
                if session.revision() != revision_before || reconciled {
                    session.notify_committed_change();
                }
                Ok(result)
            })
    }

    pub(crate) fn op_script_editor_visual(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        match str_param(params, "action")? {
            "open" => {
                let name = str_param(params, "name")?;
                let language = str_param(params, "language")?;
                let text = str_param(params, "text")?;
                if name.trim().is_empty() || language.trim().is_empty() {
                    return Err(invalid("Script Editor name and language must not be empty"));
                }
                let cursor = match params.get("cursor") {
                    None | Some(Value::Null) => None,
                    Some(value) => Some(
                        value
                            .as_u64()
                            .and_then(|offset| usize::try_from(offset).ok())
                            .filter(|&offset| text.is_char_boundary(offset))
                            .ok_or_else(|| {
                                invalid("params.cursor must be a UTF-8 byte boundary")
                            })?,
                    ),
                };
                let next = self
                    .workspace
                    .view_id_watermark()
                    .max(2)
                    .checked_add(1)
                    .and_then(ViewInstanceId::new)
                    .ok_or_else(|| internal("script editor view id space exhausted"))?;
                self.workspace
                    .adopt_view(next, ViewType::ScriptEditor, SCRIPT_EDITOR_TITLE, None)
                    .map_err(|e| dock_err(&e))?;
                self.workspace.states_mut().ensure(next).script_editor =
                    Some(ScriptEditorViewState::default());
                self.script_editor_documents.insert(
                    next,
                    ScriptEditorDocument::open(
                        name,
                        language,
                        text,
                        cursor,
                        self.script_editor_authority.as_ref(),
                    ),
                );
                Ok(json!({ "view_id": format!("view-{}", next.get()) }))
            }
            "close" => {
                let view = str_param(params, "view_id")?;
                let is_editor = self.dock_domain_view(view)?.is_some_and(|info| {
                    info.kind == ViewType::ScriptEditor
                        && view == format!("view-{}", info.instance.get())
                });
                if !is_editor {
                    return Err(invalid(format!("view {view} is not a Script Editor")));
                }
                self.op_view_close(params)
            }
            other => Err(invalid(format!(
                "unknown script editor visual action {other}"
            ))),
        }
    }

    pub(crate) fn op_script_editor_action(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?;
        let id = parse_view_instance(view)
            .ok_or_else(|| invalid("params.view_id must be \"view-{n}\""))?;
        let document = self
            .script_editor_documents
            .get_mut(&id)
            .ok_or_else(|| invalid(format!("view {view} is not an open Script Editor")))?;
        let target = str_param(params, "target")?;
        let action = str_param(params, "action")?;
        let command =
            decode_script_editor_command(target, action, &params["params"]).ok_or_else(|| {
                invalid(format!(
                    "unknown or malformed script editor command {target}/{action}"
                ))
            })?;
        let state = self
            .workspace
            .states_mut()
            .get_mut(id)
            .and_then(|state| state.script_editor.as_mut())
            .ok_or_else(|| internal("Script Editor view state missing"))?;
        match command {
            ScriptEditorCommand::ViewLocal(action) => {
                let valid = match action {
                    ScriptEditorViewAction::SelectDiagnostic { index } => {
                        index < document.diagnostics().len()
                    }
                    ScriptEditorViewAction::SelectCompletion { index } => {
                        index < document.completions().len()
                    }
                    ScriptEditorViewAction::SelectApi { index } => {
                        state.show_api && index < document.api().len()
                    }
                    ScriptEditorViewAction::ToggleApi => true,
                };
                if !valid {
                    return Err(invalid("script editor row is not visible"));
                }
                state.apply(&action);
            }
            ScriptEditorCommand::CommitSource {
                document_id,
                base_revision,
                text,
                head,
                ..
            } => {
                if document_id != view
                    || base_revision != document.revision().0
                    || base_revision == u64::MAX
                {
                    return Err(invalid(
                        "Script source commit refers to a stale view or revision.",
                    ));
                }
                if text == document.text() {
                    return Err(invalid("Script source commit has no change."));
                }
                document.edit(text);
                document.set_cursor_byte_offset(head);
                state.selected_diagnostic = None;
                state.selected_completion = None;
            }
            ScriptEditorCommand::Analyze => {
                state.selected_diagnostic = None;
                state.selected_completion = None;
                document
                    .analyze(self.script_editor_authority.as_ref())
                    .map_err(|error| {
                        let code = match error {
                            AnalyzerError::Unavailable => codes::UNAVAILABLE,
                            AnalyzerError::InvalidRequest { .. } => codes::INVALID_PARAMS,
                            _ => codes::SERVICE_ERROR,
                        };
                        let mut body = ErrorBody::new(code, error.to_string());
                        body.details = Some(json!({
                            "status": document.status().label(),
                            "analyzer_status": document.status().label(),
                            "detail": document.status().detail(),
                        }));
                        body
                    })?;
            }
        }
        Ok(json!({
            "view_id": view,
            "status": "applied",
            "analyzer_status": document.status().label(),
            "state": state,
        }))
    }

    // -- syn.autx.* ---------------------------------------------------------

    /// `syn.autx.visual` — lifecycle for the four AUTX-07 automation
    /// surfaces (synvelis#266 SV266-NR-05). `open` takes `surface`
    /// (`action-palette|macro-browser|workflow-editor|run-monitor`),
    /// adopts a detached view of the matching [`ViewType`], and
    /// returns its wire `view_id` — the same spawn contract as
    /// `syn.vcs.visual{action:"open"}`. `close` takes `view_id` and
    /// removes any of the four automation kinds (composition-root
    /// views stay unreachable — the kind check refuses them).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unknown surface, or a
    /// workspace refusal.
    pub fn op_autx_visual(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        match str_param(params, "action")? {
            "open" => {
                let surface = str_param(params, "surface")?;
                let (kind, title) = autx_surface(surface).ok_or_else(|| {
                    invalid(format!(
                        "params.surface must be action-palette|macro-browser|workflow-editor|run-monitor, got {surface}"
                    ))
                })?;
                let view_id = self.open_autx_view(kind, title)?;
                Ok(json!({ "ok": true, "view_id": view_id, "opened": true }))
            }
            "close" => self.close_autx_view(params),
            other => Err(invalid(format!("unknown autx visual action {other}"))),
        }
    }

    /// Spawns one detached automation view — same monotonic-id mint
    /// as [`Self::open_vcs_view`]: the workspace high-water mark
    /// floored above the composition root's reserved ids, adopted
    /// into the detached pool, never recycled after `close`.
    fn open_autx_view(&mut self, kind: ViewType, title: &'static str) -> Result<String, ErrorBody> {
        let next = self
            .workspace
            .view_id_watermark()
            .max(2)
            .checked_add(1)
            .ok_or_else(|| internal("autx view id space exhausted"))?;
        let id =
            ViewInstanceId::new(next).ok_or_else(|| internal("autx view id space exhausted"))?;
        self.workspace
            .adopt_view(id, kind, title, None)
            .map_err(|e| dock_err(&e))?;
        Ok(format!("view-{next}"))
    }

    /// `syn.autx.visual{action:"close"}` — removes an automation
    /// surface view. Shares the spawned-view teardown with
    /// [`Self::close_vcs_view`] through [`Self::close_view_of_kinds`].
    fn close_autx_view(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        self.close_view_of_kinds(params, AUTX_VIEW_KINDS, "automation")
    }

    /// `syn.autx.catalog` — the authority-pushed automation catalog
    /// (synvelis#266 SV266-NR-05). `params` *is* the catalog document
    /// — `{"seq": n, "capabilities": [{"descriptor", "grant"?}],
    /// "macros": [...]}` — parsed strictly by
    /// [`AutomationCatalog::from_json`]; a malformed push rejects
    /// whole and leaves the previous catalog untouched. Until the
    /// live adapter lands (#264) this op is the only producer —
    /// tests and composition roots inject the document directly.
    ///
    /// # Errors
    /// [`ErrorBody`] on a malformed catalog document.
    pub fn op_autx_catalog(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let catalog = AutomationCatalog::from_json(params).map_err(|e| autx_err(&e))?;
        let result = json!({
            "ok": true,
            "seq": catalog.seq(),
            "capabilities": catalog.capability_count(),
            "macros": catalog.preset_count(),
        });
        self.automation_catalog = Some(catalog);
        Ok(result)
    }

    /// `syn.autx.action` — one decoded `autx.*` surface command
    /// (synvelis#266 SV266-NR-05). Params `{view_id, target, action,
    /// params?}` mirror the view-command triple the shell forwards;
    /// `decode_automation_command` is the single classification table
    /// — unknown targets/actions and malformed params reject typed,
    /// never guessed.
    ///
    /// `ViewLocal` commands mutate only the view's persisted
    /// `ViewState.automation`; `Request` commands lower through the
    /// pushed [`AutomationCatalog`] (absent → typed `unavailable`,
    /// never fake data) and return the wire request documents in
    /// `requests` for the caller's gateway lane; `CancelSelectedRun`
    /// resolves the monitor-selected run to its operation and lowers
    /// the same way. The updated automation view state rides every
    /// result as `state`.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unknown/malformed
    /// command, a missing catalog, or a lowering refusal.
    pub fn op_autx_action(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let (inst, _kind) = self.autx_view_instance(params)?;
        let view = str_param(params, "view_id")?.to_owned();
        let target = str_param(params, "target")?;
        let action = str_param(params, "action")?;
        let action_params = params.get("params").cloned().unwrap_or_else(|| json!({}));
        let command = crate::automation::decode_automation_command(target, action, &action_params)
            .ok_or_else(|| {
                invalid(format!(
                    "unknown or malformed autx command {target}/{action}"
                ))
            })?;
        let (kind, requests) = match command {
            crate::automation::AutomationCommand::ViewLocal(action) => {
                self.apply_autx_view_local(inst, &action)?;
                ("view-local", Vec::new())
            }
            crate::automation::AutomationCommand::Request(action) => {
                let requests = self.lower_autx_requests(inst, &action)?;
                ("request", requests)
            }
            crate::automation::AutomationCommand::CancelSelectedRun => {
                let requests = self.cancel_autx_selected_run(inst)?;
                ("request", requests)
            }
        };
        Ok(json!({
            "ok": true,
            "view_id": view,
            "kind": kind,
            "requests": requests,
            "state": self.autx_view_state_json(inst),
        }))
    }

    /// `view_id` → registered automation [`ViewInstanceId`] — the op
    /// refuses non-`autx.*` surfaces so a mistyped `view_id` fails
    /// loudly instead of mutating another view's state.
    fn autx_view_instance(&self, params: &Value) -> Result<(ViewInstanceId, ViewType), ErrorBody> {
        let view = str_param(params, "view_id")?;
        let inst = parse_view_instance(view)
            .ok_or_else(|| invalid(format!("params.view_id must be \"view-{{n}}\", got {view}")))?;
        let kind = self
            .workspace
            .registry()
            .descriptor(inst)
            .ok_or_else(|| invalid(format!("view {view} is not registered")))?
            .kind;
        if !AUTX_VIEW_KINDS.contains(&kind) {
            return Err(invalid(format!("view {view} is not an automation surface")));
        }
        Ok((inst, kind))
    }

    /// The pushed catalog or a typed `unavailable` — an absent
    /// catalog is an honest empty state, never fake rows.
    fn autx_catalog(&self) -> Result<&AutomationCatalog, ErrorBody> {
        self.automation_catalog.as_ref().ok_or_else(|| {
            ErrorBody::new(
                codes::UNAVAILABLE,
                "automation catalog has not been pushed — syn.autx.catalog first".to_string(),
            )
        })
    }

    /// Mutable access to the view's persisted automation state —
    /// created on first touch so a fresh view's first select lands.
    fn autx_state_mut(
        &mut self,
        inst: ViewInstanceId,
    ) -> Result<&mut synvelis_workspace::AutomationViewState, ErrorBody> {
        let state = self
            .workspace
            .state_mut(inst)
            .map_err(|e| invalid(format!("view state: {e}")))?;
        Ok(state
            .automation
            .get_or_insert_with(synvelis_workspace::AutomationViewState::default))
    }

    /// The view's persisted automation state as wire JSON (`null`
    /// before first touch).
    fn autx_view_state_json(&self, inst: ViewInstanceId) -> Value {
        self.workspace
            .state(inst)
            .ok()
            .and_then(|s| s.automation.as_ref())
            .map_or(Value::Null, |a| json!(a))
    }

    /// Applies a `ViewLocal` [`AutomationViewAction`] to the view's
    /// `ViewState.automation` — the only state these commands may
    /// touch. Catalog-gated mutations (`MacroSelect`,
    /// `CaptureTarget`) resolve through the pushed catalog so a row
    /// index becomes the stable preset id / frozen target the display
    /// layer reads back; `RunSelect` cannot resolve a run id without
    /// a monitor projection and rejects typed rather than storing a
    /// dangling index.
    fn apply_autx_view_local(
        &mut self,
        inst: ViewInstanceId,
        action: &synvelis_workspace::AutomationViewAction,
    ) -> Result<(), ErrorBody> {
        use synvelis_workspace::AutomationViewAction as A;
        match action {
            A::PaletteSelect { row } => {
                self.autx_state_mut(inst)?.palette_selected = Some(*row);
            }
            A::PaletteCategory { index } => {
                let state = self.autx_state_mut(inst)?;
                state.palette_category = Some(*index);
                // Row indices re-base under the new domain filter —
                // a stale index would point at a different capability.
                state.palette_selected = None;
            }
            A::WorkflowSelect { index } => {
                self.autx_state_mut(inst)?.workflow_step = Some(*index);
            }
            A::MacroSelect { index } => {
                let preset = self
                    .autx_catalog()?
                    .preset_at(*index)
                    .ok_or_else(|| invalid(format!("macro preset row {index} outside catalog")))?;
                let id = preset.id.clone();
                self.autx_state_mut(inst)?.macro_selected = Some(id);
            }
            A::CaptureTarget { capability, target } => {
                let project = self.autx_project_tag();
                let captured = self
                    .autx_catalog()?
                    .capture(capability, target.clone(), &project)
                    .map_err(|e| autx_err(&e))?;
                let state = self.autx_state_mut(inst)?;
                state.palette_target = Some(captured);
                state.palette_outcome = Some("captured".to_string());
            }
            A::RunSelect { .. } => {
                return Err(ErrorBody::new(
                    codes::UNAVAILABLE,
                    "no run monitor projection has been pushed — run selection cannot resolve a run id"
                        .to_string(),
                ));
            }
            other => {
                return Err(internal(format!(
                    "non-view-local automation action reached view-local apply: {other:?}"
                )));
            }
        }
        Ok(())
    }

    /// Lowers a `Request` [`AutomationViewAction`] through the pushed
    /// catalog — the GUI→wire conversion stays in
    /// `synvelis-workspace`; the app only mints the correlation id and
    /// picks the consistency document. Preview-class actions read
    /// `latest`; mutations pin `expected-revision` at the live
    /// revision so a stale confirm fails at bind, not silently.
    fn lower_autx_requests(
        &mut self,
        inst: ViewInstanceId,
        action: &synvelis_workspace::AutomationViewAction,
    ) -> Result<Vec<Value>, ErrorBody> {
        use synvelis_workspace::AutomationViewAction as A;
        // Mint before borrowing the catalog — `autx_catalog` holds an
        // immutable `&self` for the lowering call.
        self.autx_request_seq += 1;
        let request_id = format!("autx-{}", self.autx_request_seq);
        let catalog = self.autx_catalog()?;
        let project = self.autx_project_tag();
        let revision = self.workspace.session().revision().0;
        let consistency = match action {
            A::Preview { .. } | A::MacroPreview { .. } => json!({ "kind": "latest" }),
            _ => json!({ "kind": "expected-revision", "revision": revision }),
        };
        let requests = catalog
            .lower(action, &project, &request_id, &consistency)
            .map_err(|e| autx_err(&e))?;
        // Palette outcome bookkeeping — the detail readout surfaces
        // the last request-class result verbatim.
        let outcome = match action {
            A::Preview { .. } => Some("preview"),
            A::Submit { .. } => Some("submitted"),
            _ => None,
        };
        if let Some(label) = outcome
            && let Ok(state) = self.workspace.state_mut(inst)
            && let Some(automation) = state.automation.as_mut()
        {
            automation.palette_outcome = Some(format!("{label}: {} request(s)", requests.len()));
        }
        Ok(requests)
    }

    /// `autx.run cancel` — resolves the view-local selection to the
    /// published monitor row's operation id, then lowers
    /// [`AutomationViewAction::JobCancel`] like every other request.
    /// Request ≠ confirmed: the lowered request only asks; the
    /// monitor's `CancelLink` axis reports the authority's verdict.
    fn cancel_autx_selected_run(&mut self, inst: ViewInstanceId) -> Result<Vec<Value>, ErrorBody> {
        let selected = self
            .workspace
            .state(inst)
            .ok()
            .and_then(|s| s.automation.as_ref())
            .and_then(|a| a.run_selected.clone())
            .ok_or_else(|| {
                ErrorBody::new(
                    codes::INVALID_PARAMS,
                    "no run selected — autx.run select first".to_string(),
                )
            })?;
        let operation = {
            let screens = self.automation_screens.borrow();
            screens.get(&inst).and_then(|p| match &p.state {
                crate::automation::AutomationScreenState::Run(run) => run
                    .monitor
                    .as_ref()
                    .and_then(|m| m.rows.iter().find(|row| row.run == selected))
                    .and_then(|row| row.operation.clone()),
                _ => None,
            })
        }
        .ok_or_else(|| {
            ErrorBody::new(
                codes::UNAVAILABLE,
                format!("run {selected} has no cancellable operation in the published monitor"),
            )
        })?;
        self.lower_autx_requests(
            inst,
            &synvelis_workspace::AutomationViewAction::JobCancel { operation },
        )
    }

    /// The tagged project id automation requests bind to — the same
    /// value `capture_target`'s contract check compares against.
    fn autx_project_tag(&self) -> String {
        self.workspace.session().project().project_id.to_tagged()
    }

    // -- syn.variant-diff.* ------------------------------------------------

    /// `view_id` → registered [`ViewInstanceId`] for
    /// `syn.variant-diff.*` ops, restricted to
    /// [`ViewType::VariantDiff`] views — a mistyped or wrong-kind id
    /// fails loudly instead of lazily minting state on an unrelated
    /// surface.
    fn variant_diff_view_instance(
        &self,
        params: &Value,
    ) -> Result<(String, ViewInstanceId), ErrorBody> {
        let view_name = str_param(params, "view_id")?.to_string();
        let inst = parse_view_instance(&view_name).ok_or_else(|| {
            invalid(format!(
                "params.view_id must be \"view-{{n}}\", got {view_name}"
            ))
        })?;
        if !self.workspace.registry().contains(inst) {
            return Err(invalid(format!("view {view_name} is not registered")));
        }
        let allowed = self
            .workspace
            .registry()
            .descriptor(inst)
            .is_some_and(|d| d.kind == ViewType::VariantDiff);
        if !allowed {
            return Err(invalid(format!(
                "view {view_name} is not a variant-diff view"
            )));
        }
        Ok((view_name, inst))
    }

    /// Host-observed branch facts for [`variant_diff_authority`] —
    /// edit sessions are not tracked app-side (honest "not
    /// observed"), publish state comes from adopt receipts recorded
    /// in [`VariantDiffUi::publish`].
    fn variant_diff_observations(&self) -> VariantDiffBranchObservations {
        VariantDiffBranchObservations {
            editing: BTreeMap::new(),
            publish: self.ui.variant_diff.publish.clone(),
        }
    }

    /// The view's persisted [`VariantDiffViewState`] — `None` until
    /// first touch (a fresh view has no target/selection yet).
    fn variant_diff_view_state(
        &self,
        inst: ViewInstanceId,
    ) -> Result<Option<&VariantDiffViewState>, ErrorBody> {
        Ok(self
            .workspace
            .state(inst)
            .map_err(|e| invalid(format!("view state: {e}")))?
            .variant_diff
            .as_ref())
    }

    /// The view's persisted compare target — `None` until `set-target`
    /// or a successful `compare` records one.
    fn variant_diff_target(
        &self,
        inst: ViewInstanceId,
    ) -> Result<Option<VariantDiffTarget>, ErrorBody> {
        Ok(self
            .variant_diff_view_state(inst)?
            .and_then(|s| s.target.clone()))
    }

    /// Builds the [`VariantDiffInput`] for one view's `.view`
    /// projection — authority and context are re-derived from *live*
    /// project state on every call, and stored evidence is attached
    /// only when the session's pins still equal the context pins (a
    /// `set-target` elsewhere never borrows another target's rows).
    /// Fails closed (`UNAVAILABLE`) when the view has no compare
    /// target — a fresh view honestly has nothing to compare.
    fn variant_diff_input(&self, inst: ViewInstanceId) -> Result<VariantDiffInput, ErrorBody> {
        let Some(target) = self.variant_diff_target(inst)? else {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "variant-diff view has no compare target — set-target or compare first".to_string(),
            ));
        };
        self.variant_diff_input_for(inst, target.variant_set, target.left, target.right)
    }

    /// The variant set owning `branch` — `BranchId`s come from the
    /// project's single id generator, so at most one set can contain
    /// a pin. Used to resolve the authority scope for authority-bound
    /// actions on a view that has no persisted target yet (explicit
    /// pins carry identity, never ambient selection).
    fn variant_diff_set_for_branch(&self, branch: BranchId) -> Result<VariantSetId, ErrorBody> {
        self.workspace
            .session()
            .project()
            .variant_sets
            .iter()
            .find(|(_, set)| set.branches.contains_key(&branch))
            .map(|(id, _)| *id)
            .ok_or_else(|| invalid(format!("variant-diff: unknown branch {branch}")))
    }

    /// Builds the [`VariantDiffInput`] for the `.action` path. The
    /// persisted target wins when present — authority intents mint
    /// only against the *displayed* context, so a drifted target
    /// rejects `StaleContext` honestly. On a targetless view the
    /// action's own explicit pins supply the context: `compare`
    /// compares its left/right; adopt actions compare the adopted
    /// branch against the pinned target (exactly what the adopt
    /// decision is about). View-local actions never reach this —
    /// they apply through [`apply_variant_diff_view_local`].
    fn variant_diff_action_input(
        &self,
        inst: ViewInstanceId,
        action: &VariantDiffViewAction,
    ) -> Result<VariantDiffInput, ErrorBody> {
        let persisted = self.variant_diff_target(inst)?;
        let (variant_set, left, right) = match (persisted, action) {
            (Some(t), _) => (t.variant_set, t.left, t.right),
            (None, VariantDiffViewAction::Compare { left, right }) => (
                self.variant_diff_set_for_branch(left.branch)?,
                left.clone(),
                right.clone(),
            ),
            (
                None,
                VariantDiffViewAction::AdoptPreview { target }
                | VariantDiffViewAction::Adopt { target },
            ) => {
                let set = self.variant_diff_set_for_branch(target.branch)?;
                let session = self.workspace.session();
                let controller = session.controller();
                let observations = self.variant_diff_observations();
                let authority = variant_diff_authority(
                    controller.live(),
                    set,
                    controller.live_revision(),
                    &observations,
                )
                .map_err(|e| invalid(format!("variant-diff authority: {e}")))?;
                let adopted = authority.adopted;
                let adopted_pin = authority
                    .branches
                    .get(&adopted)
                    .map(|b| BranchPin {
                        branch: adopted,
                        revision: b.revision,
                    })
                    .ok_or_else(|| invalid("variant-diff authority missing adopted branch"))?;
                (set, adopted_pin, target.clone())
            }
            (None, _) => {
                return Err(ErrorBody::new(
                    codes::UNAVAILABLE,
                    "variant-diff view has no compare target".to_string(),
                ));
            }
        };
        self.variant_diff_input_for(inst, variant_set, left, right)
    }

    /// Assembles [`VariantDiffInput`] for explicit context pins —
    /// authority and context are re-derived from *live* project state
    /// on every call, and stored evidence is attached only when the
    /// session's pins still equal the context pins.
    fn variant_diff_input_for(
        &self,
        inst: ViewInstanceId,
        variant_set: VariantSetId,
        left: BranchPin,
        right: BranchPin,
    ) -> Result<VariantDiffInput, ErrorBody> {
        let session = self.workspace.session();
        let controller = session.controller();
        let live = controller.live();
        let live_rev = controller.live_revision();
        let observations = self.variant_diff_observations();
        let compare_session = self.ui.variant_diff.sessions.get(&inst);
        let (context_rev, layers) = match compare_session {
            Some(s) if s.variant_set == variant_set && s.left == left && s.right == right => {
                (s.project_revision, Some(&s.layers))
            }
            _ => (live_rev, None),
        };
        let authority = variant_diff_authority(live, variant_set, live_rev, &observations)
            .map_err(|e| invalid(format!("variant-diff authority: {e}")))?;
        let context = variant_diff_context(live, variant_set, left, right, context_rev)
            .map_err(|e| invalid(format!("variant-diff context: {e}")))?;
        let (semantic, signal, perceptual) = match layers {
            Some(l) => (l.semantic.clone(), l.signal.clone(), l.perceptual.clone()),
            None => (
                SemanticEvidence {
                    state: EvidenceState::default(),
                    diff: None,
                },
                AuxLayerEvidence::default(),
                AuxLayerEvidence::default(),
            ),
        };
        Ok(VariantDiffInput {
            context,
            authority,
            semantic,
            signal,
            perceptual,
            capabilities: variant_diff_capabilities(),
        })
    }

    /// Runs a local host-only native SMF candidate action; no gateway
    /// operation or grant is registered for this method.
    ///
    /// # Errors
    /// Stale owner or revision, invalid clip/branch or note proof,
    /// unavailable project bundle, or a branch-store failure.
    pub fn native_smf_candidate(
        &mut self,
        owner: &synvelis_project::controller::ProjectBaselineIdentity,
        expected_revision: synvelis_project::ProjectRevision,
        command: &synvelis_workspace::variant_diff::NativeSmfCandidateCommand,
    ) -> Result<synvelis_workspace::variant_diff::NativeSmfCandidateReceipt, ErrorBody> {
        let session = self.workspace.session();
        if !owner.matches(session.controller()) || expected_revision != session.revision() {
            return Err(invalid(
                "native SMF candidate belongs to an old project revision",
            ));
        }
        if self.bundle_path.is_none() {
            return Err(invalid(
                "native SMF candidate requires a selected project bundle",
            ));
        }
        self.variant_diff_ensure_engine();
        let session = self.workspace.session_mut();
        let receipt = self
            .ui
            .variant_diff
            .engine
            .native_smf_candidate(session.controller_mut(), owner, expected_revision, command)
            .map_err(|error| variant_diff_dispatch_err(&error))?;
        // These commands change branch metadata/candidate bytes only.
        // Live clip playback is restaged by the existing Adopt/Undo/Redo
        // path, not by inspecting or editing a candidate.
        Ok(receipt)
    }

    /// Rebuilds the dispatch engine when the session bundle root
    /// changed (`project.new`/`open`/`reload`) — candidate payloads
    /// and the runtime-publish journal must resolve against the live
    /// project's store, and stored evidence never crosses projects.
    fn variant_diff_ensure_engine(&mut self) {
        let root = self.bundle_path.as_ref().map(PathBuf::from);
        let vd = &mut self.ui.variant_diff;
        if vd.root != root {
            vd.engine = VariantDiffEngine::new(root.as_deref());
            vd.root = root;
            vd.sessions.clear();
            vd.publish.clear();
        }
    }

    /// `syn.variant-diff.visual` — lifecycle for Difference Explorer
    /// views: `open` (optional `target` seed — a serialized
    /// [`VariantDiffTarget`]) and `close` (`view_id`, VariantDiff-kind
    /// views only through the shared `close_view_of_kinds` teardown).
    /// Same monotonic-id discipline as [`Self::open_vcs_view`].
    fn open_variant_diff_view(&mut self, params: &Value) -> Result<String, ErrorBody> {
        let next = self
            .workspace
            .view_id_watermark()
            .max(2)
            .checked_add(1)
            .ok_or_else(|| internal("variant-diff view id space exhausted"))?;
        let id = ViewInstanceId::new(next)
            .ok_or_else(|| internal("variant-diff view id space exhausted"))?;
        self.workspace
            .adopt_view(id, ViewType::VariantDiff, "Difference Explorer", None)
            .map_err(|e| dock_err(&e))?;
        if let Some(target) = params.get("target") {
            let target: VariantDiffTarget = serde_json::from_value(target.clone())
                .map_err(|e| invalid(format!("params.target: {e}")))?;
            self.workspace
                .state_mut(id)
                .map_err(|e| invalid(format!("view state: {e}")))?
                .variant_diff
                .get_or_insert_with(VariantDiffViewState::default)
                .target = Some(target);
        }
        Ok(format!("view-{next}"))
    }

    /// `syn.variant-diff.visual` — `open`/`close` lifecycle for
    /// Difference Explorer views. `open` accepts an optional `target`
    /// (`VariantDiffTarget` JSON) seeding the view's persisted compare
    /// target — the explicit entry point hosts use to start a pinned
    /// compare (CB-UX-01).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or a workspace refusal.
    pub fn op_variant_diff_visual(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        match str_param(params, "action")? {
            "open" => {
                let view_id = self.open_variant_diff_view(params)?;
                Ok(json!({ "ok": true, "view_id": view_id, "opened": true }))
            }
            "close" => self.close_view_of_kinds(params, &[ViewType::VariantDiff], "variant-diff"),
            other => Err(invalid(format!(
                "unknown variant-diff visual action {other}"
            ))),
        }
    }

    /// `syn.variant-diff.view` — the full projection for one
    /// Difference Explorer view: the persisted
    /// [`VariantDiffViewState`] verbatim plus the deterministic
    /// driver-neutral [`ViewSpec`] a Fake/Mock/GPUI driver mounts
    /// unchanged. Pure read — authority/context are re-derived from
    /// live project state on every call so drift renders as `Stale`,
    /// never as silently reused evidence.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unregistered/
    /// wrong-kind view, an unbound compare target, or authority
    /// resolution failure.
    pub fn op_variant_diff_view(&self, params: &Value) -> Result<Value, ErrorBody> {
        let (view_name, inst) = self.variant_diff_view_instance(params)?;
        let input = self.variant_diff_input(inst)?;
        let state = self
            .variant_diff_view_state(inst)?
            .cloned()
            .unwrap_or_default();
        let view = project_variant_diff(&input, &state);
        let spec = variant_diff_spec(&view, &state);
        let spec_json = serde_json::to_value(&spec)
            .map_err(|e| internal(format!("variant-diff spec encode: {e}")))?;
        Ok(json!({
            "view_id": view_name,
            "state": state,
            "spec": spec_json,
        }))
    }

    /// `syn.variant-diff.action` — one decoded Difference Explorer
    /// action against a view. Params `{view_id, action, ...fields}`
    /// where `action` is the CB-09 wire name (`select`, `audition`,
    /// `set-target`, `compare`, `adopt-preview`, `adopt`) and the
    /// remaining fields decode verbatim through
    /// [`decode_variant_diff_action`].
    ///
    /// View-local actions mutate only the persisted
    /// [`VariantDiffViewState`]; authority-bound actions are validated
    /// by [`apply_variant_diff_action`] against *live* authority and
    /// the minted [`VariantDiffIntent`] is dispatched here:
    /// `compare` runs the CB-08 orchestrator through
    /// [`VariantDiffEngine::compare`] and stores the pin-scoped
    /// evidence on the view; `adopt-preview` runs the gateway
    /// simulate path; `adopt` requires an explicit `approval` ticket
    /// param — the host's user-confirmation token, never minted
    /// here — and runs the CAS commit path. Adopt receipts feed the
    /// runtime-publish observation map so `RtActive`/`RtPending`/
    /// `RtFailed` labels stay honest (CB-UX-02).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unregistered/
    /// wrong-kind view, a typed [`VariantDiffReject`], or a dispatch
    /// failure — the typed reason rides `details.reason`.
    pub fn op_variant_diff_action(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let (view_name, inst) = self.variant_diff_view_instance(params)?;
        let action_name = str_param(params, "action")?;
        // The adopt commit path needs the host's explicit approval
        // token up front — parsed before the action payload is
        // stripped so a missing ticket fails before any validation.
        let approval = if action_name == ACTION_VARIANT_DIFF_ADOPT {
            Some(str_param(params, "approval")?.to_string())
        } else {
            None
        };
        // Strip the envelope keys — the remainder is the action's
        // param object verbatim (`deny_unknown_fields` contracts).
        let mut action_params = params.clone();
        if let Some(obj) = action_params.as_object_mut() {
            obj.remove("view_id");
            obj.remove("action");
            obj.remove("approval");
        }
        let action = decode_variant_diff_action(action_name, Some(&action_params))
            .map_err(variant_diff_reject_err)?;
        let mut next_state = self
            .variant_diff_view_state(inst)?
            .cloned()
            .unwrap_or_default();
        // Once a pair is displayed, reject a delayed audition from an
        // older revision. No command is sent to the adoption path.
        if matches!(
            action,
            VariantDiffViewAction::SetAudition { branch: Some(_) }
        ) && next_state.target.is_some()
        {
            let input = self.variant_diff_input(inst)?;
            let shown = project_variant_diff(&input, &next_state);
            apply_variant_diff_action(&mut next_state, &shown, &input.authority, &action)
                .map_err(variant_diff_reject_err)?;
        }
        // Other view-local actions never consult authority — the workspace's
        // view-local subset applies them directly (`set-target` is the
        // bootstrap action on a fresh view; no projection exists yet).
        if apply_variant_diff_view_local(&mut next_state, &action) {
            self.workspace
                .state_mut(inst)
                .map_err(|e| invalid(format!("view state: {e}")))?
                .variant_diff = Some(next_state);
            return Ok(json!({ "ok": true, "view_id": view_name }));
        }
        // Authority-bound actions: projection inputs resolve against
        // the persisted target when present, else the action's own
        // explicit pins — apply validates against what the user sees.
        let input = self.variant_diff_action_input(inst, &action)?;
        let view = project_variant_diff(&input, &next_state);
        let authority = input.authority.clone();
        let intent = apply_variant_diff_action(&mut next_state, &view, &authority, &action)
            .map_err(variant_diff_reject_err)?;
        // Persist view-local mutations first — a failed dispatch
        // never rolls back a selection the user already made.
        self.workspace
            .state_mut(inst)
            .map_err(|e| invalid(format!("view state: {e}")))?
            .variant_diff = Some(next_state);

        self.variant_diff_run_intent(inst, &view_name, &authority, intent, approval)
    }

    /// Dispatches one minted [`VariantDiffIntent`] — `compare`
    /// through the CB-08 orchestrator (evidence stored pin-scoped on
    /// the view), `adopt-preview` through gateway simulate, `adopt`
    /// through the CAS commit path with the host's explicit approval
    /// ticket. Returns the action ack (`ok`/`view_id` plus
    /// `preview`/`receipt` evidence where the intent produced it).
    fn variant_diff_run_intent(
        &mut self,
        inst: ViewInstanceId,
        view_name: &str,
        authority: &synvelis_workspace::CompareAuthority,
        intent: Option<VariantDiffIntent>,
        approval: Option<String>,
    ) -> Result<Value, ErrorBody> {
        let mut ack = json!({ "ok": true, "view_id": view_name });
        match intent {
            None => {}
            Some(VariantDiffIntent::Compare { left, right }) => {
                self.variant_diff_run_compare(inst, authority, left, right)?;
            }
            Some(intent @ VariantDiffIntent::AdoptPreview { .. }) => {
                self.variant_diff_ensure_engine();
                let live = self.workspace.session().controller().live();
                let preview = self
                    .ui
                    .variant_diff
                    .engine
                    .adopt_preview(live, authority, &intent)
                    .map_err(|e| variant_diff_dispatch_err(&e))?;
                let adopted = preview
                    .variant_sets
                    .get(&authority.variant_set)
                    .map(|s| s.adopted);
                ack["preview"] = json!({ "adopted": adopted });
            }
            Some(intent @ VariantDiffIntent::Adopt { .. }) => {
                let receipt = self.variant_diff_run_adopt(authority, &intent, approval)?;
                ack["receipt"] = receipt;
            }
            Some(_) => return Err(internal("unhandled variant-diff intent")),
        }
        Ok(ack)
    }

    /// `compare` dispatch — runs the CB-08 orchestrator through the
    /// facade, stores the pin-scoped evidence on the view, and
    /// records the compared pins as the persisted semantic target
    /// (survives dock/window moves, CB-UX-05).
    fn variant_diff_run_compare(
        &mut self,
        inst: ViewInstanceId,
        authority: &synvelis_workspace::CompareAuthority,
        left: BranchPin,
        right: BranchPin,
    ) -> Result<(), ErrorBody> {
        self.variant_diff_ensure_engine();
        let variant_set = authority.variant_set;
        let session = self.workspace.session();
        let controller = session.controller();
        let layers = self
            .ui
            .variant_diff
            .engine
            .compare(
                controller.live(),
                variant_set,
                &left,
                &right,
                controller.live_revision(),
                &SessionOptions::default(),
                None,
            )
            .map_err(|e| variant_diff_compare_err(&e))?;
        // The compared pins become the view's persisted semantic
        // target — re-validated on every projection.
        if let Some(state) = self
            .workspace
            .state_mut(inst)
            .map_err(|e| invalid(format!("view state: {e}")))?
            .variant_diff
            .as_mut()
        {
            let target = VariantDiffTarget {
                variant_set,
                left: left.clone(),
                right: right.clone(),
            };
            let _ =
                apply_variant_diff_view_local(state, &VariantDiffViewAction::SetTarget { target });
        }
        self.ui.variant_diff.sessions.insert(
            inst,
            VariantDiffSession {
                variant_set,
                left,
                right,
                project_revision: authority.project_revision,
                layers,
            },
        );
        Ok(())
    }

    /// `adopt` dispatch — the CAS commit path. `approval` is the
    /// host's explicit user-confirmation token, required up front.
    /// Post-commit: the session notifies only when the revision
    /// moved (a `NoChange` adopt must not replay engine rebuilds),
    /// and the receipt's runtime-publish evidence feeds the honest
    /// branch labels — absent/undecodable receipts leave the
    /// observation untouched, never fabricated.
    fn variant_diff_run_adopt(
        &mut self,
        authority: &synvelis_workspace::CompareAuthority,
        intent: &VariantDiffIntent,
        approval: Option<String>,
    ) -> Result<Value, ErrorBody> {
        self.variant_diff_ensure_engine();
        let approval = approval
            .filter(|a| !a.trim().is_empty())
            .ok_or_else(|| invalid("params.approval required for adopt"))?;
        let receipt = {
            let engine = &self.ui.variant_diff.engine;
            let session = self.workspace.session_mut();
            let revision_before = session.revision();
            let receipt = engine
                .adopt(session.controller_mut(), authority, intent, &approval)
                .map_err(|e| variant_diff_dispatch_err(&e))?;
            if session.revision() != revision_before {
                session.notify_committed_change();
            }
            receipt
        };
        if let Some(state) = receipt.pointer("/runtime/state")
            && let Ok(publish) = serde_json::from_value::<RuntimePublishState>(state.clone())
            && let VariantDiffIntent::Adopt { target, .. } = intent
        {
            self.ui.variant_diff.publish.insert(target.branch, publish);
        }
        Ok(receipt)
    }

    // -- syn.control.* -----------------------------------------------------

    /// `syn.control.dispatch` — routes `params.intent` +
    /// `params.ctx` into [`ControlsUi`]; result is queue-ack only,
    /// receipts arrive on `syn.control.receipt`.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_control_dispatch(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let intent: CommandIntent = json_param(params, "intent")?;
        let ctx: DispatchContext = json_param(params, "ctx")?;
        // A scrub commit is a seek boundary, not a new adjacent picture.
        // Retire in-flight and displayed cut evidence before dispatch.
        if intent.target() == TRANSPORT_POSITION_TARGET
            && matches!(intent, CommandIntent::Commit { .. })
        {
            self.clear_picture_cut_review();
        }
        let session = self.workspace.session_mut();
        self.ui.controls.dispatch(session, intent, ctx);
        self.ui_pump();
        Ok(json!({ "accepted": true }))
    }

    /// `syn.control.subscribe` — binds `(view, target)` and pushes the
    /// initial projection row via `syn.control.projection`.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_control_subscribe(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let target = str_param(params, "target")?.to_owned();
        {
            let session = self.workspace.session();
            self.ui
                .controls
                .subscribe(session, &view, &target)
                .map_err(|e| internal(format!("subscribe: {e}")))?;
        }
        self.ui.subscriptions.insert((view, target));
        self.ui_pump();
        Ok(json!({ "subscribed": true }))
    }

    /// `syn.control.unsubscribe` — drops the subscription row pushes.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_control_unsubscribe(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let target = str_param(params, "target")?.to_owned();
        self.ui.controls.unsubscribe(&view, &target);
        self.ui.subscriptions.remove(&(view, target));
        Ok(json!({ "subscribed": false }))
    }

    /// `syn.control.targets` — bounded bindable-target listing.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    #[must_use]
    pub fn op_control_targets(&self) -> Value {
        let mut targets: Vec<Value> = vec![
            json!({ "target": TRANSPORT_TARGET, "kind": "transport" }),
            json!({ "target": TRANSPORT_POSITION_TARGET, "kind": "transport" }),
        ];
        // `control.targets` is id-ordered, so the well-known bootstrap
        // fader (synvelis#185) sorts last — cap only *issued* targets
        // or a large project would silently drop the one row every
        // consumer needs.
        let ctl = &self.workspace.session().project().control;
        let issued = ctl
            .targets
            .iter()
            .filter(|(id, _)| is_issuable_raw(id.raw()))
            .take(TARGET_CAP);
        let structural = ctl
            .targets
            .iter()
            .filter(|(id, _)| !is_issuable_raw(id.raw()));
        for (id, t) in issued.chain(structural) {
            targets.push(json!({
                "target": id.to_tagged(),
                "kind": "param",
                "read_only": t.is_readonly(),
            }));
        }
        json!({ "targets": targets })
    }

    /// `syn.control.fast_control` — submits a point-in-time
    /// fast-control write through the attached routing engine's
    /// control surface (PC-C4-06). Delivered immediately while the
    /// surface's generation is RT-active, queued (bounded) otherwise,
    /// `Blocked` with a typed kind on refusal — the outcome is the
    /// player's [`FastControlOutcome`] verbatim plus the recorded
    /// [`synvelis_player::FastControlBlock`] detail on blocks.
    ///
    /// `params.target` is the tagged `ParameterTargetId`,
    /// `params.value` the normalized host value, `params.means` the
    /// declared delivery precision (`"timed_event"` |
    /// `"block_boundary"` | `"immediate"` | `"per_note"` — unsupported
    /// means fail typed downstream, never silently downgraded),
    /// `params.position_frames` the delivery position in engine frames
    /// counted in the surface's verified frame base (see
    /// `syn.control.status`'s `frame_base`), and
    /// `params.project_revision` the revision the intent was authored
    /// against (correlation evidence only).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or no attached control
    /// surface.
    pub fn op_control_fast_control(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let target = ParameterTargetId::from_tagged(str_param(params, "target")?)
            .map_err(|e| invalid(format!("params.target: {e}")))?;
        let value = f64_param(params, "value")?;
        let means = write_means_param(str_param(params, "means")?)?;
        let position_frames = i64_param(params, "position_frames")?;
        let project_revision = ProjectRevision(u64_param(params, "project_revision")?);
        let frame_base = self
            .control_route()
            .and_then(AppControlRoute::frame_base)
            .ok_or_else(|| internal("no control surface attached"))?;
        let write = FastControlWrite {
            target,
            value,
            means,
            position: MediaTime::new(position_frames, frame_base),
            project_revision,
            transport_generation: None,
        };
        self.ui_pump();
        let outcome = self
            .control_fast_control(write)
            .ok_or_else(|| internal("no control surface attached"))?;
        let block_detail = if matches!(outcome, FastControlOutcome::Blocked(_)) {
            self.control_route().and_then(AppControlRoute::last_block)
        } else {
            None
        };
        let mut row = fast_control_outcome_json(outcome);
        if let Some(detail) = &block_detail {
            row["block_detail"] = json!(detail);
        }
        let pins = self.control_route().and_then(|engine| {
            engine
                .generation()
                .map(|generation| (generation, engine.source_map_generation()))
        });
        if let Some((surface_generation, source_map_generation)) = pins {
            self.ui.control_delivery_writes.insert(
                target,
                ControlDeliveryWriteEvidence {
                    outcome,
                    block_detail,
                    surface_generation,
                    source_map_generation,
                    project_revision,
                },
            );
        }
        self.pump_control_delivery_projection();
        Ok(row)
    }

    /// `syn.control.status` — the control surface's typed-evidence
    /// snapshot (PC-C4-06): attach/bind report, last pump-driven tick
    /// report, the composition root's last recorded drain report,
    /// the surface generation, the RT-observed active generation
    /// (`null` = never observed — always gated), the verified frame
    /// base, and the last attach/sync error. Every field is `null`
    /// (or the drain's honest `attached: false` default) when no
    /// engine/surface exists — nothing is fabricated.
    #[must_use]
    pub fn op_control_status(&self) -> Value {
        let engine = self.control_route();
        let surface = engine.and_then(AppControlRoute::report);
        let generation = engine.and_then(AppControlRoute::generation);
        let frame_base = engine.and_then(AppControlRoute::frame_base);
        let active_generation = engine.and_then(AppControlRoute::active_generation);
        let last_error = engine.and_then(AppControlRoute::last_error);
        json!({
            "engine": engine.is_some(),
            "generation": generation,
            "active_generation": active_generation,
            "frame_base": frame_base.map_or(Value::Null, time_base_json),
            "last_error": last_error,
            "surface": surface
                .as_ref()
                .map_or(Value::Null, surface_report_json),
            "tick": self
                .ui
                .last_control_tick
                .as_ref()
                .map_or(Value::Null, tick_report_json),
            "drain": report_drain_json(
                &self.ui.last_control_drain,
                self.ui.last_control_notice_drain.as_ref(),
            ),
            "observe": observe_status_json(engine),
        })
    }

    /// `syn.control.observe` — advances one plugin node's dispatch
    /// ledger through one caller-supplied physical call window and
    /// feeds the cycle into the workspace control session (PC-C4-06).
    /// Returns the per-target observations verbatim — stage, value,
    /// position, ledger revision — plus the receipts this call
    /// drained and `fed`, the number of `Reported`-stage observations
    /// that crossed into `ControlSession::feed_plugin_report`. Only
    /// `Reported` feeds; `Scheduled`/`Dispatched` stay host-resolved
    /// on the wire and never reach the plugin-report channel.
    /// Scheduler receipts are drain-once: `SessionRoutingEngine::run`'s
    /// engine-driven `observe_block` consumes the node's report
    /// channel per processed block, so after engine-driven
    /// observation this call's `receipts` honestly reports only what
    /// accumulated since the last observed block — applied-generation
    /// evidence lives on the drained observation cycles
    /// (`control_drain_observations`).
    ///
    /// `params.processor` is the tagged `ProcessorId`,
    /// `params.generation` must name the attached surface (a stale
    /// generation fails closed before any observation runs),
    /// `params.call` is the physical call window
    /// (`{epoch, frame, frames}`) and `params.span` the deliverable
    /// [`TransportSpan`] covering it — both caller evidence, never
    /// defaulted. `SessionRoutingEngine::run` already drives
    /// `observe_block` per processed block with engine-derived
    /// node-cursor windows (PC-C4 observe-engine-wiring); this op is
    /// the explicit single-window drive for headless/driver callers.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, no routing engine/control
    /// surface, a generation mismatch, or a processor with no control
    /// node on the surface.
    pub fn op_control_observe(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        if matches!(self.control_route(), Some(AppControlRoute::Split(_))) {
            return Err(ErrorBody::new(
                codes::UNAVAILABLE,
                "split explicit observation requires verified physical node-call window",
            ));
        }
        let request: ObserveParams =
            serde_json::from_value(params.clone()).map_err(|e| invalid(format!("params: {e}")))?;
        let processor = ProcessorId::from_tagged(&request.processor)
            .map_err(|e| invalid(format!("params.processor: {e}")))?;
        let span = transport_span_param(&request.span)?;
        let engine = self
            .routing_engine
            .clone()
            .ok_or_else(|| internal("no routing engine attached"))?;
        let surface_generation = engine
            .control_generation()
            .ok_or_else(|| internal("no control surface attached"))?;
        if request.generation != surface_generation {
            return Err(internal(format!(
                "params.generation {} does not match the attached surface generation {surface_generation}",
                request.generation
            )));
        }
        let call_start = EngineFrame::new(
            ruviform_media_core::ClockEpochId::new(request.call.epoch),
            request.call.frame,
        );
        let cycle = engine
            .control_observe_cycle(
                processor,
                request.generation,
                &span,
                call_start,
                request.call.frames,
            )
            .ok_or_else(|| {
                internal(format!(
                    "params.processor {} has no control node on generation {}",
                    request.processor, request.generation
                ))
            })?;
        let fed = self.feed_control_cycle(&cycle);
        let observations: Vec<Value> = cycle
            .observations
            .iter()
            .map(|(target, obs)| control_observation_json(*target, obs))
            .collect();
        let receipts: Vec<Value> = cycle.receipts.iter().map(applied_receipt_json).collect();
        self.ui_pump();
        Ok(json!({
            "observations": observations,
            "receipts": receipts,
            "fed": fed,
        }))
    }

    // -- syn.control.relation / syn.control.edge / syn.recording.* (UI-C5) --

    /// `syn.control.relation` — the per-view Control Relation
    /// inspection surface (UI-C5-01/03). `params.view_id` is the
    /// wire view id (`"view-{n}"`); `params.action` ∈
    /// `view|inspect|set_mode|set_follow_source|back|forward`:
    ///
    /// - `view` is read-only: returns the view's inspection focus
    ///   plus the [`synvelis_workspace::RelationView`] of its anchor
    ///   (or of `params.anchor`, a tagged control-entity id, when
    ///   given — a stateless preview that never moves the focus).
    /// - `inspect` takes `entity` (tagged id) — enters Explore mode,
    ///   pushes the previous anchor onto the back-stack. Observation
    ///   only: editing selection, `inspection_focus`, project and
    ///   undo are never touched (inspect ≠ edit).
    /// - `set_mode` takes `mode` ∈ `follow|explore|pinned`;
    ///   `set_follow_source` takes `follow_source` — `null` clears,
    ///   `{"view": "view-{n}"}` or `{"group": <u64>}` narrows Follow.
    /// - `back`/`forward` walk the Explore history — "元画面へ戻る".
    ///
    /// The response always echoes the resulting inspection focus and
    /// a fresh relation view at the live revision — `coverage` and
    /// `project_revision` are verbatim so staleness is displayed,
    /// never hidden. Link events carry `SemanticTarget`, which has
    /// no `ControlEntityRef` mapping, so a Follow-mode anchor is
    /// stable under link/multi-selection/dock churn rather than
    /// silently retargeted.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unknown action, an
    /// unparseable entity tag, or an unregistered view.
    pub fn op_control_relation(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = sf_view_param(params);
        let inst = self.sf_view_instance(&view)?;
        let action = str_param(params, "action")?;
        match action {
            "inspect" => {
                let entity = control_entity_param(params, "entity")?;
                self.workspace
                    .control_relation_inspect(inst, entity)
                    .map_err(|e| dock_err(&e))?;
            }
            "set_mode" => {
                let mode = match str_param(params, "mode")? {
                    "follow" => InspectionMode::Follow,
                    "explore" => InspectionMode::Explore,
                    "pinned" => InspectionMode::Pinned,
                    other => {
                        return Err(invalid(format!(
                            "params.mode must be follow|explore|pinned, got {other}"
                        )));
                    }
                };
                self.workspace
                    .control_relation_set_inspection_mode(inst, mode)
                    .map_err(|e| dock_err(&e))?;
            }
            "set_follow_source" => {
                let source = match params.get("follow_source") {
                    None | Some(Value::Null) => None,
                    Some(value) => {
                        if let Some(v) = value.get("view").and_then(Value::as_str) {
                            let view_inst = parse_view_instance(v).ok_or_else(|| {
                                invalid(format!(
                                    "params.follow_source.view must be \"view-{{n}}\", got {v}"
                                ))
                            })?;
                            Some(FollowSource::View(view_inst))
                        } else if let Some(g) = value.get("group").and_then(Value::as_u64) {
                            Some(FollowSource::Group(LinkGroupId(g)))
                        } else {
                            return Err(invalid(
                                "params.follow_source must be null|{\"view\": ...}|{\"group\": n}",
                            ));
                        }
                    }
                };
                self.workspace
                    .control_relation_set_follow_source(inst, source)
                    .map_err(|e| dock_err(&e))?;
            }
            "back" => {
                self.workspace
                    .control_relation_explore_back(inst)
                    .map_err(|e| dock_err(&e))?;
            }
            "forward" => {
                self.workspace
                    .control_relation_explore_forward(inst)
                    .map_err(|e| dock_err(&e))?;
            }
            "view" => {}
            other => {
                return Err(invalid(format!("unknown control_relation action {other}")));
            }
        }
        // Read-only query anchor: `params.anchor` is honored only for
        // `view` (a stateless preview); every other action re-queries
        // the focus anchor so the response always describes the
        // focus the caller just moved.
        let anchor = match (action, params.get("anchor")) {
            ("view", Some(value)) if !value.is_null() => Some(control_entity(value, "anchor")?),
            _ => None,
        };
        let focus = self
            .workspace
            .control_relation_state(inst)
            .map_or_default(|s| s.inspection.clone());
        let query_anchor = anchor.or_else(|| focus.target_entity());
        let relation = query_anchor.map(|entity| {
            relation_view_json(&relation_rows(
                self.workspace.session(),
                entity,
                RelationDirection::Both,
            ))
        });
        Ok(json!({
            "ok": true,
            "view": view,
            "inspection": control_relation_inspection_json(&focus),
            "relation": relation,
        }))
    }

    /// `syn.control.edge` — the Control Layer edge gesture
    /// (UI-C5-02). `params.view_id` + `params.action` ∈
    /// `begin|preview|commit|cancel|state`:
    ///
    /// - `begin` takes `source`/`target` tagged control-entity ids —
    ///   must be `mod-source-…` → `param-…`. Fixes view, both typed
    ///   endpoint ids, project revision (CAS) and window epoch.
    ///   This is *not* an Audio Routing gesture: it drives
    ///   [`WorkspaceManager::control_edge_begin`], a different state
    ///   slot and commit op (`AddModulationAssignment`) than
    ///   `syn.signal_flow.routing`.
    /// - `preview` takes optional `depth` (default `1.0`) and
    ///   `polarity` (`"bipolar"` default | `"unipolar"`) — replaces
    ///   the whole preview value; the project is never touched, so
    ///   no undo boundary can appear.
    /// - `commit` applies one `AddModulationAssignment` at the
    ///   fixated revision — `{"result": "applied", "revision"}` or
    ///   `{"result": "stale"}` on moved revision/window epoch; never
    ///   retargets.
    /// - `cancel` takes optional `reason` ∈ `escape|pointer-cancel|
    ///   window-closed|target-deleted|input-scope-lost` — discards
    ///   the preview, project untouched.
    /// - `state` returns the running gesture's fixation + preview.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unknown action,
    /// non-connect endpoints, or a workspace refusal (gesture
    /// already active, mid-transfer, non-stale project rejection).
    pub fn op_control_edge(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = sf_view_param(params);
        let inst = self.sf_view_instance(&view)?;
        let action = str_param(params, "action")?;
        match action {
            "begin" => {
                let source = control_entity_param(params, "source")?;
                let target = control_entity_param(params, "target")?;
                let (
                    ControlEntityRef::ModulationSource(source),
                    ControlEntityRef::Parameter(target),
                ) = (source, target)
                else {
                    return Err(invalid(
                        "control edge requires mod-source-… -> param-… endpoints",
                    ));
                };
                self.workspace
                    .control_edge_begin(
                        inst,
                        ControlEntityRef::ModulationSource(source),
                        ControlEntityRef::Parameter(target),
                    )
                    .map_err(|e| dock_err(&e))?;
                Ok(json!({
                    "ok": true,
                    "view": view,
                    "gesture": control_edge_state_json(self.workspace.state(inst).ok()),
                }))
            }
            "preview" => {
                let depth = params
                    .get("depth")
                    .map(|v| {
                        v.as_f64()
                            .filter(|d| d.is_finite())
                            .ok_or_else(|| invalid("params.depth must be a finite number"))
                    })
                    .transpose()?
                    .unwrap_or(1.0);
                let polarity = match params.get("polarity").and_then(Value::as_str) {
                    None | Some("bipolar") => Polarity::Bipolar,
                    Some("unipolar") => Polarity::Unipolar,
                    Some(other) => {
                        return Err(invalid(format!(
                            "params.polarity must be bipolar|unipolar, got {other}"
                        )));
                    }
                };
                self.workspace
                    .control_edge_preview(inst, ControlEdgePreview { depth, polarity })
                    .map_err(|e| dock_err(&e))?;
                Ok(json!({
                    "ok": true,
                    "view": view,
                    "preview": { "depth": depth, "polarity": polarity_str(polarity) },
                }))
            }
            "commit" => {
                let outcome = self
                    .workspace
                    .control_edge_commit(inst)
                    .map_err(|e| dock_err(&e))?;
                self.ui_pump();
                Ok(json!({
                    "ok": true,
                    "view": view,
                    "outcome": control_edge_outcome_json(&outcome),
                }))
            }
            "cancel" => {
                let reason = match params.get("reason").and_then(Value::as_str) {
                    None | Some("escape") => CancelReason::Escape,
                    Some("pointer-cancel") => CancelReason::PointerCancel,
                    Some("window-closed") => CancelReason::WindowClosed,
                    Some("target-deleted") => CancelReason::TargetDeleted,
                    Some("input-scope-lost") => CancelReason::InputScopeLost,
                    Some(other) => {
                        return Err(invalid(format!(
                            "params.reason must be escape|pointer-cancel|window-closed|target-deleted|input-scope-lost, got {other}"
                        )));
                    }
                };
                let outcome = self
                    .workspace
                    .control_edge_cancel(inst, reason)
                    .map_err(|e| dock_err(&e))?;
                Ok(json!({
                    "ok": true,
                    "view": view,
                    "outcome": control_edge_outcome_json(&outcome),
                }))
            }
            "state" => Ok(json!({
                "ok": true,
                "view": view,
                "gesture": control_edge_state_json(self.workspace.state(inst).ok()),
            })),
            other => Err(invalid(format!("unknown control_edge action {other}"))),
        }
    }

    /// `syn.recording.status` — the UI-C5-04 recording status read
    /// model ([`synvelis_workspace::recording_status`]) as JSON:
    /// display state (`conflict|prepare|pending|applied|unknown`),
    /// live revision, the open transaction's verbatim evidence, the
    /// last disposition, the bounded notice tail, explanation rows
    /// whose `provenance` carries typed domain values, and the legal
    /// actions for the state. Pure read — no session mutation.
    ///
    /// `Prepare` is unreachable through this op by design: the
    /// prepared payload is caller-held evidence the session cannot
    /// observe (see `recording_status` module docs); the state is
    /// still explained for callers that hold one.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters (none accepted today).
    pub fn op_recording_status(&self, _params: &Value) -> Result<Value, ErrorBody> {
        Ok(recording_status_json(&recording_status(
            self.workspace.session(),
        )))
    }

    /// `syn.recording.action` — the explicit user actions behind the
    /// recording status surface (UI-C5-04). `params.action` ∈
    /// `inspect|retry|rebase|abort`:
    ///
    /// - `inspect` → `control_record_rebase_preview` — reports what
    ///   an explicit rebase would write; never merges.
    /// - `retry` → `control_record_commit` — the idempotent
    ///   prepare→apply→finish path; `AlreadyApplied`/`Conflict`/
    ///   `Rejected` surface as typed errors, never silent
    ///   double-writes.
    /// - `rebase` → `control_record_approve_rebase` — explicit
    ///   approval after Inspect; optional `params.id`
    ///   (`"rec-tx-<n>"` or bare `<n>`) selects the transaction,
    ///   defaulting to the open one. Re-pins the fixed revision,
    ///   keeps the seal, never automatic.
    /// - `abort` → `control_record_abort` — discards the open
    ///   transaction; nothing is applied.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unknown action, or a
    /// [`synvelis_workspace::control::RecordCommitError`] mapped
    /// verbatim into the error detail.
    pub fn op_recording_action(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let action = str_param(params, "action")?;
        match action {
            "inspect" => {
                let preview = self
                    .workspace
                    .session()
                    .control_record_rebase_preview()
                    .map_err(|e| record_commit_err(&e))?;
                Ok(json!({
                    "ok": true,
                    "action": "inspect",
                    "preview": rebase_preview_json(&preview),
                }))
            }
            "retry" => {
                let outcome = self
                    .workspace
                    .session_mut()
                    .control_record_commit()
                    .map_err(|e| record_commit_err(&e))?;
                self.ui_pump();
                Ok(json!({
                    "ok": true,
                    "action": "retry",
                    "outcome": recording_outcome_json(&outcome),
                }))
            }
            "rebase" => {
                let id = match params.get("id") {
                    None | Some(Value::Null) => self
                        .workspace
                        .session()
                        .control()
                        .recording()
                        .map(|tx| tx.id)
                        .ok_or_else(|| invalid("no open recording transaction to rebase"))?,
                    Some(value) => recording_txn_id_param(value)?,
                };
                self.workspace
                    .session_mut()
                    .control_record_approve_rebase(id)
                    .map_err(|e| record_commit_err(&e))?;
                self.ui_pump();
                Ok(json!({
                    "ok": true,
                    "action": "rebase",
                    "id": id.to_string(),
                }))
            }
            "abort" => {
                self.workspace.session_mut().control_record_abort();
                self.ui_pump();
                Ok(json!({ "ok": true, "action": "abort" }))
            }
            other => Err(invalid(format!("unknown recording action {other}"))),
        }
    }

    // -- syn.monitoring.* -----------------------------------------------------

    /// `syn.monitoring.set` — session-scope の track monitor 宣言を
    /// patch 更新または clear する（synvelis#117 RCD-03 slice）。
    ///
    /// `params.track`（tagged `TrackId`）は必須。`params.clear ==
    /// true` で宣言を削除する。それ以外は patch:
    ///
    /// - `lane`: tagged `LaneId` で lane 指定、`null` で自動解決へ
    ///   戻す（key 自体が無ければ変更なし）。
    /// - `arm`: `"off"`|`"on"`。
    /// - `monitor`: `"off"`|`"auto"`|`"on"`。
    /// - `binding`: `{"channels": [u32, …]}` — channel→input 写像。
    /// - `input_output_ready`: bool — 入力 Binding + Output
    ///   Capability の検証済みフラグ（未検証を真としない）。
    /// - `hardware_direct`: `{"state": "unknown"|"user_reported"|
    ///   "device_controlled", "observed_active": bool|null}` — 外部
    ///   観測の verbatim 注入。`Unknown` は制御可能と偽らない。
    ///
    /// authored 宣言部（`lane`/`arm`/`monitor`/`binding`）は
    /// `ProjectOp` として `ProjectController` に write-through
    /// され、undo・Save/Reload の対象になる。
    /// `input_output_ready`/`hardware_direct` は session 観測値
    /// であり永続化しない。存在しない track、またはその track
    /// に属さない lane は `INVALID_PARAMS`。
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or unknown track/lane.
    pub fn op_monitoring_set(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let track = TrackId::from_tagged(str_param(params, "track")?)
            .map_err(|e| invalid(format!("params.track: {e}")))?;
        let clear = match params.get("clear") {
            None | Some(Value::Null) => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| invalid("params.clear (bool) required"))?,
        };
        if clear {
            let (had_decl, had_overlay) = {
                let project = self.workspace.session().project();
                (
                    project.monitoring.tracks.contains_key(&track),
                    self.monitoring.track_sessions.contains_key(&track),
                )
            };
            if !had_decl && !had_overlay {
                return Ok(json!({ "track": track.to_tagged(), "cleared": false }));
            }
            if had_decl {
                let session = self.workspace.session_mut();
                let revision = session.revision();
                session
                    .apply(ProjectOp::ClearTrackMonitor { track }, revision)
                    .map_err(|e| invalid(format!("syn.monitoring.set clear: {e}")))?;
            }
            let overlay_cleared = self.monitoring.clear_track_session(track);
            return Ok(json!({
                "track": track.to_tagged(),
                "cleared": had_decl || overlay_cleared,
            }));
        }
        let patch = monitoring_track_patch(params)?;
        if patch.mix.is_some() {
            self.monitoring
                .require_no_session("monitor mix")
                .map_err(invalid)?;
        }

        // authored 宣言部を project decl に畳み、変化があれば
        // `SetTrackMonitor` で write-through する（同一値の patch
        // は revision を消費しない）。session 観測 field は
        // overlay にのみ書く。
        let merged = {
            let project = self.workspace.session().project();
            MonitorUxState::merged_decl(project, track, &patch)
        };
        if let Some(decl) = merged {
            let unchanged = self
                .workspace
                .session()
                .project()
                .monitoring
                .tracks
                .get(&track)
                == Some(&decl);
            if !unchanged {
                let session = self.workspace.session_mut();
                let revision = session.revision();
                session
                    .apply(ProjectOp::SetTrackMonitor { track, decl }, revision)
                    .map_err(|e| invalid(format!("syn.monitoring.set: {e}")))?;
            }
        }
        let project = self.workspace.session().project();
        self.monitoring
            .set_track_session(project, track, &patch)
            .map_err(invalid)?;
        Ok(json!({ "track": track.to_tagged(), "set": true }))
    }

    /// `syn.monitoring.punch` — punch in/out マークの設定・解除
    /// （project tick、半開 `[in, out)`）。session active 中は
    /// 変更不可（gate は開始時に確定済み — session 層の制約で
    /// あり project op 自体は制約を持たない）。
    ///
    /// punch マークは authored 宣言として `ProjectOp::
    /// SetPunchMarks` で project に write-through され、undo・
    /// Save/Reload の対象になる。
    ///
    /// `params.action`:
    /// - `"set"` — `punch_in`/`punch_out`（tick、省略は `null` 扱い）
    ///   で両端をまとめて置き換える。
    /// - `"in"` / `"out"` — `params.tick` で片側だけ設定。
    /// - `"clear"` — 両端を解除（gate は Normal に戻る）。
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or an active session.
    pub fn op_monitoring_punch(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let action = str_param(params, "action")?;
        let current = self.workspace.session().project().monitoring.punch;
        let next = match action {
            "set" => monitoring_data::PunchMarks {
                punch_in: opt_tick_param(params, "punch_in")?,
                punch_out: opt_tick_param(params, "punch_out")?,
            },
            "in" | "out" => {
                let tick = tick_param(params, "tick")?;
                let mut marks = current;
                if action == "in" {
                    marks.punch_in = Some(tick);
                } else {
                    marks.punch_out = Some(tick);
                }
                marks
            }
            "clear" => monitoring_data::PunchMarks::default(),
            _ => {
                return Err(invalid(format!("params.action: unknown action {action:?}")));
            }
        };
        self.monitoring
            .require_no_session("punch marks")
            .map_err(invalid)?;
        if next != current {
            let session = self.workspace.session_mut();
            let revision = session.revision();
            session
                .apply(
                    ProjectOp::SetPunchMarks {
                        punch_in: next.punch_in,
                        punch_out: next.punch_out,
                    },
                    revision,
                )
                .map_err(|e| invalid(format!("syn.monitoring.punch: {e}")))?;
        }
        Ok(json!({ "action": action }))
    }

    /// `syn.monitoring.transport` — monitor session の transport を
    /// 動かす。`params.action` は `"play"`|`"pause"`|`"stop"`|
    /// `"seek"`（seek は `params.position` の project tick 必須）。
    ///
    /// session が無い場合は `INVALID_PARAMS`。project transport
    /// （`syn.transport.set`）とは独立 — monitor session の
    /// 再生位相のみを動かし、project 側の状態は変更しない。
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or no active session.
    pub fn op_monitoring_transport(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let action = str_param(params, "action")?;
        let mapped = match action {
            "play" => MonitorTransportAction::Play,
            "pause" => MonitorTransportAction::Pause,
            "stop" => MonitorTransportAction::Stop,
            "seek" => MonitorTransportAction::Seek,
            _ => {
                return Err(invalid(format!("params.action: unknown action {action:?}")));
            }
        };
        let position = if mapped == MonitorTransportAction::Seek {
            Some(tick_param(params, "position")?)
        } else {
            None
        };
        self.monitoring
            .transport(mapped, position)
            .map_err(invalid)?;
        Ok(json!({ "action": action }))
    }

    /// `syn.monitoring.session` — monitor session の start/stop。
    ///
    /// `"start"` は宣言 track から `RecordingRequest` を組み立て
    /// `synvelis-recording::preflight` で plan を確定する
    /// （app 側で gate/tick 意味論を再実装しない）。params:
    /// `transport_start`/`stop`（tick、必須）、`sample_rate`
    /// （u32、必須）、`clock_epoch`（tagged、省略時は project の
    /// 最小 epoch）、`max_block_frames`（u32、省略時は既定）。
    /// session-scope 宣言（gate は開始時に plan へ凍結）:
    /// `loop_start`/`loop_end`（tick、対で指定 — `GateSpec::Loop`/
    /// `PunchInLoop`。punch は authored `project.monitoring.punch`
    /// を使う）、`count_in_start`/`count_in_end`・
    /// `pre_roll_start`/`pre_roll_end`（tick、対で指定 —
    /// `transport_start` 以前の session 開始前 transport 位相。
    /// gate は構造上開かない）。
    /// `metronome` (optional bool, default false) enables cues during
    /// playback. A declared count-in always requests cues for its own
    /// interval. Neither request can sound without a negotiated monitor
    /// sink; `syn.monitoring.state.cue_output` reports that boundary.
    ///
    /// `"stop"` は session を破棄する（宣言・punch・latency 注入は
    /// 保持）。session の start/stop は project revision・capture・
    /// writer・file bytes を一切変更しない。
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, preflight failure,
    /// missing clock epoch/track/lane, or an already-active session.
    pub fn op_monitoring_session(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let action = str_param(params, "action")?;
        match action {
            "start" => {
                let transport_start = tick_param(params, "transport_start")?;
                let stop = tick_param(params, "stop")?;
                let sample_rate = u32_param(params, "sample_rate")?;
                let clock_epoch = match params.get("clock_epoch") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(
                        ClockEpochId::from_tagged(
                            v.as_str()
                                .ok_or_else(|| invalid("params.clock_epoch (tagged string)"))?,
                        )
                        .map_err(|e| invalid(format!("params.clock_epoch: {e}")))?,
                    ),
                };
                let max_block_frames = params
                    .get("max_block_frames")
                    .map(|v| {
                        v.as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .ok_or_else(|| invalid("params.max_block_frames (u32) required"))
                    })
                    .transpose()?;
                let metronome = params
                    .get("metronome")
                    .map(|value| {
                        value
                            .as_bool()
                            .ok_or_else(|| invalid("params.metronome (bool) required"))
                    })
                    .transpose()?
                    .unwrap_or(false);
                let request = MonitorSessionParams {
                    transport_start,
                    stop,
                    loop_marks: opt_tick_range(params, "loop")?,
                    count_in: opt_tick_range(params, "count_in")?,
                    pre_roll: opt_tick_range(params, "pre_roll")?,
                    clock_epoch,
                    sample_rate,
                    max_block_frames,
                };
                let project = self.workspace.session().project();
                self.monitoring
                    .start_session(project, request)
                    .map_err(invalid)?;
                if let Some(session) = &mut self.monitoring.session {
                    session.cue_metronome = metronome;
                }
                Ok(json!({ "action": "start", "active": true }))
            }
            "stop" => {
                self.monitoring.stop_session();
                Ok(json!({ "action": "stop", "active": false }))
            }
            _ => Err(invalid(format!("params.action: unknown action {action:?}"))),
        }
    }

    /// `syn.monitoring.latency` — latency 報告・low-latency
    /// readiness・tone-difference の注入点（実 device 層が値を
    /// 提供するまでの headless 注入）。全 field 省略可で、
    /// 指定した field のみ更新する。
    ///
    /// - `report`: `LatencyReport` 全体を置き換える
    ///   （`round_trip`/`input`/`output` は component object または
    ///   `null`、`reported` は component 配列、`reported_verified`
    ///   は bool）。component は `{"frames": u64, "quality":
    ///   "unknown"|"estimated"|"reported"|"measured", "basis":
    ///   "callback_reported"|"device_timestamp"|
    ///   "round_trip_measured", "clock_epoch": u64|null}`。
    /// - `readiness`: `{"prepared","input_ready","output_ready"}`
    ///   （全て bool 必須）。
    /// - `tone_difference`: bool。
    ///
    /// 解決投影は `syn.monitoring.state` の `latency` が
    /// `LatencyReport::resolve`/`prepare_low_latency` の結果を
    /// verbatim に返す。
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters.
    pub fn op_monitoring_latency(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let report = match params.get("report") {
            None | Some(Value::Null) => None,
            Some(v) => Some(latency_report_param(v)?),
        };
        let readiness = match params.get("readiness") {
            None | Some(Value::Null) => None,
            Some(v) => Some(latency_readiness_param(v)?),
        };
        let tone_difference = match params.get("tone_difference") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_bool()
                    .ok_or_else(|| invalid("params.tone_difference (bool) required"))?,
            ),
        };
        self.monitoring
            .set_latency(report, readiness, tone_difference);
        Ok(json!({ "updated": true }))
    }

    /// `syn.monitoring.state` — Arm/Monitor/Punch/session/latency の
    /// 完全な読み取り投影。route は `synvelis-recording::decide`、
    /// segments は `MonitorProbe`、latency は
    /// `LatencyReport::resolve`/`prepare_low_latency` の結果のみを
    /// 返し、session 無しでは route/segment を捏造しない
    /// （`session.active == false`・空 segments・明示的な
    /// unavailable 値）。
    #[must_use]
    pub fn op_monitoring_state(&self) -> Value {
        self.monitoring.state(self.workspace.session().project())
    }

    // -- syn.recorder.* ------------------------------------------------------

    /// `syn.recorder.start` — recorder session 開始
    /// （synvelis#114 SV-GUI-05 Option B）。`preflight` →
    /// `InputSession::open`/`add`（注入 device）→ project
    /// session/stream 登録 → `StagingArea`/`StreamWriter` →
    /// stream start までを一括で行う。device は
    /// `SynvelisApp::set_recorder_devices` で注入されたもののみを
    /// 使い、実 device 列挙は本 op の責務外。
    ///
    /// `params`:
    /// - `name`（string、省略可）— session 表示名。
    /// - `transport_start`/`stop`（tick、必須）。
    /// - `loop_start`/`loop_end`（tick 対、省略可）— session-scope
    ///   loop 宣言。`loop_start` は `transport_start` 以降必須
    ///   （session frame が負になる宣言は start 時に拒否）。
    /// - `clock_epoch`（tagged string、省略時は project 最小 epoch）。
    /// - `sample_rate`（u32、必須）・`max_block_frames`（u32、省略可）。
    /// - `staging_root`（string、必須）— `StagingArea::create` の root。
    /// - `targets`（array、必須）— `{"lane": tagged, "channels": u32}`。
    /// - `streams`（array、必須）— `{"device"?: usize, "channels": u32,
    ///   "taps": [{"stream_index": u16, "channel_map": [u32],
    ///   "arm"?: "on"|"off", "monitor"?: "off"|"auto"|"on"}]}`。
    ///   `arm` 省略時は `"on"`、`monitor` 省略時は `"off"`。
    ///
    /// armed tap は `targets[stream_index]` を必須とし、その
    /// `channels` は `channel_map` 長と一致する必要がある
    /// （`RecorderOwner::start` が typed に検証する）。
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, preflight/bind/staging/
    /// writer/device failures, or an already-active session.
    pub fn op_recorder_start(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        self.recorder_start_aligned(params, false)
    }

    /// Explicit Sound-on-Sound playback layer selection. Capture monitoring
    /// remains independent. One canonical mono/stereo non-loop capture
    /// creates a distinct playback lane only at commit.
    /// # Errors
    /// Unselected local bundle, invalid selection or recorder failure.
    pub fn op_recorder_layer_start(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        if !matches!(
            &self.library_import,
            crate::app::LibraryImportBinding::LocalBundle(Some(_))
        ) {
            return Err(RecorderError::Spec(
                "layered recording requires an explicitly selected local bundle".into(),
            )
            .into_body());
        }
        self.recorder_start_aligned(params, true)
    }

    fn recorder_start_params(params: &Value) -> Result<RecorderStartParams, ErrorBody> {
        Ok(RecorderStartParams {
            name: params
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned),
            transport_start: tick_param(params, "transport_start")?,
            stop: tick_param(params, "stop")?,
            loop_marks: opt_tick_range(params, "loop")?,
            clock_epoch: opt_clock_epoch_param(params)?,
            sample_rate: u32_param(params, "sample_rate")?,
            max_block_frames: opt_u32_param(params, "max_block_frames")?,
            staging_root: PathBuf::from(str_param(params, "staging_root")?),
            targets: recorder_targets_param(params)?,
            streams: recorder_streams_param(params)?,
        })
    }

    /// Explicit per-recording Punch Handle selection. Missing/zero handles
    /// use the unchanged ordinary capture path; nonzero retention requires
    /// an explicitly selected bundle, explicit consent and a PCM bound.
    /// # Errors
    /// Invalid consent, capture/format/window/budget or selected bundle.
    pub fn op_recorder_handles_start(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        use synvelis_recording::punch_handles::HandleRequest;
        let handles = params
            .get("handles")
            .map(|value| serde_json::from_value::<HandleRequest>(value.clone()))
            .transpose()
            .map_err(|e| RecorderError::Spec(e.to_string()).into_body())?
            .unwrap_or_default();
        if handles.pre_frames == 0 && handles.post_frames == 0 {
            return self.op_recorder_start(params);
        }
        if !matches!(
            &self.library_import,
            LibraryImportBinding::LocalBundle(Some(_))
        ) {
            return Err(RecorderError::Spec(
                "explicit Punch handles require a selected local recording bundle".into(),
            )
            .into_body());
        }
        let request = Self::recorder_start_params(params)?;
        let outcome = self
            .recorder
            .start_punch_handles(self.workspace.session_mut(), &request, handles)
            .map_err(RecorderError::into_body)?;
        Ok(
            json!({"action":"start","mode":"punch_handles","session_id":outcome.session_id.to_tagged(),
            "active":true,"phase":"recording"}),
        )
    }

    /// Explicitly select captured Punch handle frames and their placement in
    /// one reversible Project edit. No source bytes or implicit placement
    /// are rewritten.
    /// # Errors
    /// Unknown receipt/clip, unavailable frames or inconsistent placement.
    pub fn op_recorder_handles_select(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let op = serde_json::from_value::<
            synvelis_project::punch_handle_data::SelectPunchHandleRange,
        >(params.clone())
        .map_err(|e| RecorderError::Spec(e.to_string()).into_body())?;
        let session = self.workspace.session_mut();
        let expected = session.revision();
        let clip_id = op.clip_id;
        let revision = session
            .apply(op, expected)
            .map_err(|e| RecorderError::Project(e.to_string()).into_body())?;
        Ok(
            json!({"action":"select","mode":"punch_handles","clip_id":clip_id.to_tagged(),"revision":revision.0}),
        )
    }

    fn recorder_start_aligned(
        &mut self,
        params: &Value,
        layered: bool,
    ) -> Result<Value, ErrorBody> {
        // The held actual selected root is cancellation authority only.
        // Ordinary recording remains available even on hosts without
        // a supported directory identity observation.
        let retirement_bundle = if matches!(
            &self.library_import,
            LibraryImportBinding::LocalBundle(Some(_))
        ) {
            self.bundle_path
                .as_deref()
                .and_then(|path| ruviform_io_file::rooted::RootedDir::open(Path::new(path)).ok())
        } else {
            None
        };
        let request = Self::recorder_start_params(params)?;
        let outcome = if layered {
            self.recorder
                .start_layered(self.workspace.session_mut(), request)
        } else {
            self.recorder.start(self.workspace.session_mut(), request)
        }
        .map_err(RecorderError::into_body)?;
        self.recorder.bind_retirement_bundle(retirement_bundle);
        let mut status = json!({
            "action": "start",
            "session_id": outcome.session_id.to_tagged(),
            "active": true,
            "phase": "recording",
        });
        if layered {
            status["mode"] = json!("layered");
        }
        Ok(status)
    }

    /// `syn.recorder.pump` — device callback が積んだ work queue を
    /// drain し engine → writer へ流す非 RT pump。戻り値の
    /// `faulted` は `FaultLatch` が立っているか（capture fault は
    /// fail-stop — faulted 後も pump は継続可能だが marker 記録・
    /// commit 時の扱いは `synvelis-recording` の契約どおり）。
    ///
    /// # Errors
    /// [`ErrorBody`] on no active session or wrong phase.
    pub fn op_recorder_pump(&mut self, _params: &Value) -> Result<Value, ErrorBody> {
        let faulted = self.recorder.pump().map_err(RecorderError::into_body)?;
        Ok(json!({ "action": "pump", "faulted": faulted }))
    }

    /// `syn.recorder.stop` — 全入力 stream を停止し、capture-fault
    /// があれば marker を記録した上で checkpoint → finalize
    /// （`finish_all`）まで進める。位相は `stopped` になり、
    /// project session は `Open` のまま `syn.recorder.commit` を
    /// 待つ。staging 上の finalized media は commit まで disk に残る。
    ///
    /// # Errors
    /// [`ErrorBody`] on no active session, wrong phase, or
    /// stop/checkpoint/finalize failure.
    pub fn op_recorder_stop(&mut self, _params: &Value) -> Result<Value, ErrorBody> {
        let outcome = self.recorder.stop().map_err(RecorderError::into_body)?;
        Ok(json!({
            "action": "stop",
            "streams": outcome.streams,
            "finalized": outcome.finalized,
            "phase": "stopped",
        }))
    }

    /// `syn.recorder.commit` — `CloseSession` 適用後に
    /// `commit_session` で finalized media を project へ commit する
    /// （内部で `CommitRecording` を `ProjectController::apply`）。
    /// commit 成功で session は破棄され、project には Finalized
    /// session/pass/stream/segment/take/source/clip が残る。
    /// commit 失敗時は session を `stopped` のまま保持し retry 可能。
    ///
    /// # Errors
    /// [`ErrorBody`] on no active session, wrong phase, or
    /// CloseSession/commit failure.
    pub fn op_recorder_commit(&mut self, _params: &Value) -> Result<Value, ErrorBody> {
        if self.recorder.is_native() {
            return self.recorder_native_commit();
        }

        let punch = self.recorder.is_punch_handles();
        let report = match &self.library_import {
            LibraryImportBinding::LocalBundle(Some(ports)) => {
                let selected = self.bundle_path.as_deref().ok_or_else(|| {
                    RecorderError::Io("selected local recording bundle is unavailable".into())
                        .into_body()
                })?;
                if punch {
                    self.recorder.commit_punch_local_bundle(
                        self.workspace.session_mut(),
                        Path::new(selected),
                        ports.store.media_root(),
                    )
                } else {
                    self.recorder.commit_local_bundle(
                        self.workspace.session_mut(),
                        Path::new(selected),
                        ports.store.media_root(),
                    )
                }
            }
            _ if punch => Err(RecorderError::Spec(
                "explicit Punch Handle adoption requires selected local media".into(),
            )),
            _ => self.recorder.commit(self.workspace.session_mut()),
        }
        .map_err(RecorderError::into_body)?;
        let mut status = json!({
            "action": "commit",
            "session_id": report.session_id.to_tagged(),
            "content_hash": report.content_hash,
            "outcome": commit_outcome_name(&report.outcome),
            "sources_committed": report.sources_committed,
            "takes_committed": report.takes_committed,
            "clips_committed": report.clips_committed,
            "recoverable": report.recoverable.len(),
        });
        if punch {
            status["mode"] = json!("punch_handles");
        }
        Ok(status)
    }

    /// `syn.recorder.discard` — 稼働 session を commit せず破棄する。
    /// Recording 中なら stream を停止し、project session には
    /// best-effort で `CloseSession` を適用する（staging file は
    /// recovery 対象として disk に残る）。`session_closed` は
    /// session が closed 状態に到達したか（既に `Closed`/
    /// `Finalized` の場合も true）。
    ///
    /// # Errors
    /// [`ErrorBody`] on no active session.
    pub fn op_recorder_discard(&mut self, _params: &Value) -> Result<Value, ErrorBody> {
        let native = self.recorder.is_native();
        let punch = self.recorder.is_punch_handles();

        let closed = self
            .recorder
            .discard(self.workspace.session_mut())
            .map_err(RecorderError::into_body)?;
        if native || punch {
            return Ok(
                json!({"action":"discard","mode":if native {"native_only"} else {"punch_handles"},"session_closed":closed,"active":false,"raw_retained":true}),
            );
        }
        Ok(json!({
            "action": "discard",
            "session_closed": closed,
            "active": false,
        }))
    }

    /// `syn.recorder.status` — recorder owner の投影
    /// （`state`/`active`/`session_id`/`name`/`sample_rate`/
    /// `staging_root`/`devices`/`fault_bits`）。
    #[must_use]
    pub fn op_recorder_status(&self) -> Value {
        self.recorder.status_json()
    }

    /// `syn.recorder.mark_take_verified` — take を Verified に遷移
    /// させる（`RecordingOp::MarkTakeVerified` を project に apply）。
    /// take の属する session は `Open`/`Closed` である必要がある
    /// （`Finalized` session の take は domain が拒否する）。
    ///
    /// `params.take_id`（tagged string、必須）。
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid/missing `take_id`, unknown take, or
    /// illegal session state.
    pub fn op_recorder_mark_take_verified(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let take_id = TakeId::from_tagged(str_param(params, "take_id")?)
            .map_err(|e| invalid(format!("params.take_id: {e}")))?;
        let session = self.workspace.session_mut();
        let revision = session.revision();
        session
            .apply(
                SynvelisOp::Recording(RecordingOp::MarkTakeVerified { take_id }),
                revision,
            )
            .map_err(|e| invalid(format!("syn.recorder.mark_take_verified: {e}")))?;
        let state = session
            .project()
            .recording
            .takes
            .get(&take_id)
            .map(|t| take_state_name(t.state));
        Ok(json!({
            "action": "mark_take_verified",
            "take_id": take_id.to_tagged(),
            "state": state,
        }))
    }

    // -- syn.probe.* ---------------------------------------------------------

    /// `syn.probe.control` — semantic probe lifecycle (SF-04 slice 4,
    /// view-scoped subscriber actions SF-05 slice3). `action` selects
    /// the operation:
    ///
    /// Session authority (no `view_id`, `ProbePrincipal::Session`):
    ///
    /// - `"request"` — `params.target` (tagged `ParameterTargetId`),
    ///   `params.point` (serde `SemanticProbePoint`), `params.kind`
    ///   (serde `SubscriptionKind`), `params.mode` (serde `ProbeMode`)
    ///   → `ControlSession::probe_request`; returns the minted
    ///   `key` (pass it back verbatim to the other actions) and the
    ///   session-correlated `targets`.
    /// - `"set_mode"` — `params.key` + `params.mode`.
    /// - `"capture"` — `params.key` + `params.max_frames` (u64).
    /// - `"stop_capture"` / `"remove"` — `params.key` only.
    ///
    /// View-scoped (`params.view_id` = `"view-{n}"` required, resolved
    /// through [`Self::sf_view_instance`] to a stable
    /// `ViewInstanceId`; leases follow the logical view, not a
    /// window):
    ///
    /// - `"subscribe"` — `params.view_id` + `target`/`point`/`kind`/
    ///   `mode` → `ControlSession::probe_subscribe`; dedups to the
    ///   shared `(session, point, kind)` key — the provider is
    ///   called only when the key has no live lease.
    /// - `"unsubscribe"` — `params.view_id` + `params.key` →
    ///   `probe_unsubscribe`; releases only that view's lease.
    /// - `"capture_for"` — `params.view_id` + `params.key` +
    ///   `params.max_frames` → `probe_capture_for`; lease-holding
    ///   views only, owner recorded as `ProbePrincipal::View`.
    /// - `"abort_capture"` — `params.view_id` + `params.key` →
    ///   `probe_abort_capture`; recorded owner only.
    ///
    /// Every action goes through `ControlSession`'s probe surface
    /// with the attached engine's `ProbeTraceBridge` as the per-call
    /// port — the session stays the single correlation/drain owner.
    /// Fails closed with `SERVICE_ERROR` when no routing engine is
    /// attached; it never fabricates a binding or observation.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters, an unknown action, a
    /// missing routing engine, or a session/port rejection
    /// (`NotSubscriber`/`NotCaptureOwner` map to `INVALID_PARAMS`).
    pub fn op_probe_control(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let action = str_param(params, "action")?;
        // Validate the action before the engine check — a malformed
        // request is a param fault regardless of attachment state.
        if !matches!(
            action,
            "request"
                | "set_mode"
                | "capture"
                | "stop_capture"
                | "remove"
                | "subscribe"
                | "unsubscribe"
                | "capture_for"
                | "abort_capture"
        ) {
            return Err(invalid(format!("params.action: unknown action {action:?}")));
        }
        // View-scoped actions resolve their subscriber up front —
        // adoption mutates the workspace registry, so it must precede
        // the session borrow inside the bridge closure. `view_id` is
        // required (no implicit main-view default): a probe lease is
        // per-view ownership and must never attach silently.
        let subscriber = if matches!(
            action,
            "subscribe" | "unsubscribe" | "capture_for" | "abort_capture"
        ) {
            Some(self.sf_view_instance(str_param(params, "view_id")?)?)
        } else {
            None
        };
        let engine = self
            .routing_engine
            .clone()
            .ok_or_else(|| internal("no routing engine attached"))?;
        let result = engine.with_probe_port(|port| -> Result<Value, ErrorBody> {
            let session = self.workspace.session_mut();
            match action {
                "request" => {
                    let target = ParameterTargetId::from_tagged(str_param(params, "target")?)
                        .map_err(|e| invalid(format!("params.target: {e}")))?;
                    let point: SemanticProbePoint = json_param(params, "point")?;
                    let kind: SubscriptionKind = json_param(params, "kind")?;
                    let mode: ProbeMode = json_param(params, "mode")?;
                    let key = session
                        .control_with(|control, project| {
                            control.probe_request(project, port, target, point, kind, mode)
                        })
                        .map_err(|e| probe_trace_err(&e))?;
                    let targets: Vec<String> = session
                        .control()
                        .probe_targets(key)
                        .iter()
                        .map(|t| t.to_tagged())
                        .collect();
                    Ok(json!({ "key": key, "targets": targets }))
                }
                "set_mode" => {
                    let key: ProbeSubscriptionKey = json_param(params, "key")?;
                    let mode: ProbeMode = json_param(params, "mode")?;
                    session
                        .control_mut()
                        .probe_set_mode(port, key, mode)
                        .map_err(|e| probe_trace_err(&e))?;
                    Ok(json!({ "key": key, "mode": mode }))
                }
                "capture" => {
                    let key: ProbeSubscriptionKey = json_param(params, "key")?;
                    let max_frames = u64_param(params, "max_frames")?;
                    session
                        .control_mut()
                        .probe_capture(port, key, max_frames)
                        .map_err(|e| probe_trace_err(&e))?;
                    Ok(json!({ "key": key, "max_frames": max_frames }))
                }
                "stop_capture" => {
                    let key: ProbeSubscriptionKey = json_param(params, "key")?;
                    session
                        .control_mut()
                        .probe_stop_capture(port, key)
                        .map_err(|e| probe_trace_err(&e))?;
                    Ok(json!({ "key": key }))
                }
                "remove" => {
                    let key: ProbeSubscriptionKey = json_param(params, "key")?;
                    session
                        .control_mut()
                        .probe_remove(port, key)
                        .map_err(|e| probe_trace_err(&e))?;
                    Ok(json!({ "key": key, "removed": true }))
                }
                _ => probe_control_view_scoped(session, port, params, action, subscriber),
            }
        })?;
        self.ui_pump();
        Ok(result)
    }

    /// `syn.probe.state` — probe projection (SF-04 slice 4, lease
    /// ownership SF-05 slice3): binding ledger (requested vs
    /// RT-confirmed mode and resolve state kept distinct — pending
    /// is never shown as observed) with per-key lease `holders` and
    /// `capture_owner`, the view→keys `subscribers` map, closed
    /// capture segments, the last drain report, and routed
    /// `observed` trace slots. Read-only: it never drains. With no
    /// routing engine attached it reports `engine_attached:false`
    /// and empty collections rather than erroring, so consumers can
    /// render the honest unavailable state.
    #[must_use]
    pub fn op_probe_state(&self) -> Value {
        let Some(engine) = self.routing_engine.as_ref() else {
            return json!({
                "engine_attached": false,
                "bindings": [],
                "subscribers": [],
                "segments": [],
                "drain": probe_drain_json(ProbeDrainReport::default()),
                "traces": [],
            });
        };
        let drain = self.ui.last_probe_drain;
        engine.with_probe_port(|port| {
            let control = self.workspace.session().control();
            let bindings: Vec<Value> = port
                .probe_bindings()
                .iter()
                .map(|(key, binding)| {
                    json!({
                        "key": key,
                        "targets": control
                            .probe_targets(*key)
                            .iter()
                            .map(|t| t.to_tagged())
                            .collect::<Vec<_>>(),
                        "point": binding.point,
                        "project_revision": binding.project_revision,
                        "active_plan_generation": binding.active_plan_generation,
                        "runtime_probe_id": binding.runtime_probe_id,
                        "requested_mode": binding.requested_mode,
                        "confirmed_mode": binding.confirmed_mode,
                        "state": binding.state,
                        "last_status": binding.last_status.as_ref().map(probe_status_json),
                        "holders": control
                            .probe_lease_holders(*key)
                            .into_iter()
                            .map(probe_principal_str)
                            .collect::<Vec<_>>(),
                        "capture_owner": control
                            .probe_capture_owner(*key)
                            .map(probe_principal_str),
                    })
                })
                .collect();
            // View→keys subscriber map: every leased key has a live
            // binding, so unioning `View` holders across the binding
            // ledger covers every subscriber. `probe_subscriber_keys`
            // reads the session's `by_view` reverse index.
            let mut subscriber_views = BTreeSet::new();
            for key in port.probe_bindings().keys() {
                for holder in control.probe_lease_holders(*key) {
                    if let ProbePrincipal::View(inst) = holder {
                        subscriber_views.insert(inst);
                    }
                }
            }
            let subscribers: Vec<Value> = subscriber_views
                .into_iter()
                .map(|inst| {
                    json!({
                        "view_id": format!("view-{}", inst.get()),
                        "keys": control.probe_subscriber_keys(inst),
                    })
                })
                .collect();
            let segments: Vec<Value> = port
                .probe_segments()
                .iter()
                .map(probe_segment_json)
                .collect();
            let traces: Vec<Value> = port
                .traces()
                .into_iter()
                .take(PROBE_TRACE_CAP)
                .map(|(target, trace)| {
                    json!({
                        "target": target.to_tagged(),
                        "key": control_trace_key_json(&trace.key),
                        "observed": probe_observed_json(&trace.observed),
                    })
                })
                .collect();
            json!({
                "engine_attached": true,
                "bindings": bindings,
                "subscribers": subscribers,
                "segments": segments,
                "drain": probe_drain_json(drain),
                "traces": traces,
            })
        })
    }

    /// `syn.probe.compare` — SF-PROBE-07 multi-probe alignment
    /// comparison over the wire (SF-04 slice 10).
    /// `params.request` is the serde [`ProbeComparisonRequest`]
    /// verbatim — `before`/`after` semantic points, optional
    /// `observed_range`, `alignment_policy`, `metric_set`,
    /// `max_bytes`. The result is the [`AcousticObservation`] mapped
    /// field-by-field to JSON (`quality`/`basis`/`gap_mask`/
    /// `provenance` — the contract type carries clock ids and has
    /// no serde).
    ///
    /// Read-only like [`Self::op_probe_state`]: the comparison runs
    /// over the coverage evidence retained by the last `ui_pump`
    /// drain — the op never drains and never mutates, so stale or
    /// missing evidence degrades to an honest `incomparable`/
    /// `conditional`, never a fabricated `aligned`. With no routing
    /// engine attached it reports `engine_attached:false` +
    /// `observation:null` rather than erroring, so consumers can
    /// render the honest unavailable state.
    ///
    /// # Errors
    /// [`ErrorBody`] on a malformed `params.request`
    /// (`INVALID_PARAMS`) — validated before the engine check, the
    /// same ordering `syn.probe.control` applies to its action.
    pub fn op_probe_compare(&self, params: &Value) -> Result<Value, ErrorBody> {
        let request: ProbeComparisonRequest = json_param(params, "request")?;
        let Some(engine) = self.routing_engine.as_ref() else {
            return Ok(json!({
                "engine_attached": false,
                "observation": Value::Null,
            }));
        };
        let observation = engine.with_probe_bridge(|bridge| bridge.compare_probes(&request));
        Ok(json!({
            "engine_attached": true,
            "observation": probe_observation_json(&observation),
        }))
    }

    // -- syn.viz.* ---------------------------------------------------------

    /// `syn.viz.bind` — binds `surface` on `view` to `source`
    /// (`params.kind`: "waveform" | "meter" | "spectrum").
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_viz_bind(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let surface = str_param(params, "surface_id")?.to_owned();
        let source: VizSourceId = str_param(params, "source")?.to_owned();
        let kind = str_param(params, "kind")?.to_owned();
        match kind.as_str() {
            "waveform" => {
                let px = params
                    .get("plot_px")
                    .and_then(Value::as_u64)
                    .map_or(Ok(DEFAULT_PLOT_PX), |v| {
                        u32::try_from(v).map_err(|_| invalid("params.plot_px exceeds u32"))
                    })?;
                self.ui
                    .viz
                    .bind_waveform(&view, &surface, source, px)
                    .map_err(|e| viz_err(&e))?;
            }
            "meter" => self
                .ui
                .viz
                .bind_meter(&view, &surface, source)
                .map_err(|e| viz_err(&e))?,
            "spectrum" => self
                .ui
                .viz
                .bind_spectrum(&view, &surface, source)
                .map_err(|e| viz_err(&e))?,
            other => return Err(invalid(format!("unknown viz kind {other}"))),
        }
        self.ui.surfaces.insert((view, surface));
        self.ui_pump();
        Ok(json!({ "bound": true }))
    }

    /// `syn.viz.meta` — bounded surface row (status/meta/span/cache).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_viz_meta(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?;
        let surface = str_param(params, "surface_id")?;
        self.require_attached_view(view)?;
        if let Some(r) = self.ui.viz.waveform_row(view, surface) {
            return Ok(json!({
                "kind": "waveform", "source": r.source,
                "status": r.status, "meta": r.meta, "span": r.span,
                "plot_px": r.plot_px, "view_stale": r.view_stale,
                "cache_entries": r.cache_entries, "cache_bytes": r.cache_bytes,
            }));
        }
        if let Some(r) = self.ui.viz.meter_row(view, surface) {
            return Ok(json!({
                "kind": "meter", "source": r.source, "status": r.status,
                "meta": r.meta, "scale": r.scale, "stale": r.stale,
                "dropped": r.dropped, "has_frame": r.frame.is_some(),
            }));
        }
        if let Some(r) = self.ui.viz.spectrum_row(view, surface) {
            return Ok(json!({
                "kind": "spectrum", "source": r.source, "status": r.status,
                "meta": r.meta, "scale": r.scale, "stale": r.stale,
                "dropped": r.dropped, "has_frame": r.frame.is_some(),
            }));
        }
        Err(internal(format!("unknown surface {surface} on {view}")))
    }

    /// `syn.viz.query` — one bounded waveform window query:
    /// `start`/`end` (seconds), `buckets` (plot px), `max_bytes` cap on
    /// the returned view.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_viz_query(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let surface = str_param(params, "surface_id")?.to_owned();
        self.require_attached_view(&view)?;
        let start = f64_param(params, "start")?;
        let end = f64_param(params, "end")?;
        let buckets = u32_param(params, "buckets")?;
        let max_bytes = params.get("max_bytes").and_then(Value::as_u64).map_or(
            Ok(synvelis_workspace::viz_ui::DEFAULT_MAX_QUERY_BYTES),
            |v| usize::try_from(v).map_err(|_| invalid("params.max_bytes exceeds usize")),
        )?;
        self.ui
            .viz
            .set_span(&view, &surface, start, end)
            .map_err(|e| viz_err(&e))?;
        self.ui
            .viz
            .set_plot_px(&view, &surface, buckets)
            .map_err(|e| viz_err(&e))?;
        self.ui.viz.ensure_waveform(&view, &surface);
        let row = self
            .ui
            .viz
            .waveform_row(&view, &surface)
            .ok_or_else(|| internal(format!("unknown surface {surface} on {view}")))?;
        let bytes = row
            .view
            .as_ref()
            .map_or(0, synvelis_workspace::WaveformView::byte_len);
        if bytes > max_bytes {
            return Err(internal(format!(
                "over-budget: view {bytes}B > max {max_bytes}B"
            )));
        }
        self.ui_pump();
        Ok(json!({
            "view": row.view,
            "status": row.status,
            "stale": row.view_stale,
            "source": row.source,
            "bytes": bytes,
        }))
    }

    /// `syn.viz.viewport` — pan (`d`) or zoom (`factor`, `at`).
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_viz_viewport(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let surface = str_param(params, "surface_id")?.to_owned();
        if let Some(d) = params.get("d").and_then(Value::as_f64) {
            self.ui
                .viz
                .pan(&view, &surface, d)
                .map_err(|e| viz_err(&e))?;
        }
        if let Some(f) = params.get("factor").and_then(Value::as_f64) {
            let at = params.get("at").and_then(Value::as_f64).unwrap_or(0.0);
            self.ui
                .viz
                .zoom(&view, &surface, f, at)
                .map_err(|e| viz_err(&e))?;
        }
        if let (Some(s), Some(e)) = (
            params.get("start").and_then(Value::as_f64),
            params.get("end").and_then(Value::as_f64),
        ) {
            self.ui
                .viz
                .set_span(&view, &surface, s, e)
                .map_err(|e| viz_err(&e))?;
        }
        self.ui_pump();
        Ok(json!({ "applied": true }))
    }

    /// `syn.viz.select` — forwards a selection range.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_viz_select(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?.to_owned();
        let surface = str_param(params, "surface_id")?.to_owned();
        let start = f64_param(params, "start")?;
        let end = f64_param(params, "end")?;
        self.ui
            .viz
            .select(&view, &surface, start, end)
            .map_err(|e| viz_err(&e))?;
        self.ui_pump();
        Ok(json!({ "selected": true }))
    }

    /// `syn.viz.snapshot` — latest-complete meter/spectrum frame row.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_viz_snapshot(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let view = str_param(params, "view_id")?;
        let surface = str_param(params, "surface_id")?;
        self.require_attached_view(view)?;
        if let Some(r) = self.ui.viz.meter_row(view, surface) {
            return Ok(json!({
                "kind": "meter", "frame": r.frame, "stale": r.stale,
                "dropped": r.dropped, "status": r.status,
            }));
        }
        if let Some(r) = self.ui.viz.spectrum_row(view, surface) {
            return Ok(json!({
                "kind": "spectrum", "frame": r.frame, "stale": r.stale,
                "dropped": r.dropped, "status": r.status,
            }));
        }
        Err(internal(format!("no snapshot surface {surface} on {view}")))
    }

    /// `syn.viz.register` — registers a manually-driven port
    /// (`kind`: "meter" | "spectrum" | "waveform") so headless tests and
    /// the boot UI have a real source path; engine-owned ports register
    /// on the same registry later.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_viz_register(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let source = str_param(params, "source")?.to_owned();
        match str_param(params, "kind")? {
            "meter" => {
                let channels = usize_param(params, "channels")?;
                let port = Arc::new(ManualMeter::new(source.clone(), channels));
                self.ui
                    .viz
                    .register_meter(&source, port.clone() as Arc<dyn MeterPort>);
                self.ui.manual_ports.insert(source, ManualPort::Meter(port));
            }
            "spectrum" => {
                let bins = usize_param(params, "bins")?;
                let first = f64_param(params, "first_hz")?;
                let step = f64_param(params, "step_hz")?;
                let port = Arc::new(ManualSpectrum::new(source.clone(), bins, first, step));
                self.ui
                    .viz
                    .register_spectrum(&source, port.clone() as Arc<dyn SpectrumPort>);
                self.ui
                    .manual_ports
                    .insert(source, ManualPort::Spectrum(port));
            }
            "waveform" => {
                let rate = u32_param(params, "rate")?;
                let channels: Vec<Vec<f64>> = json_param(params, "channels")?;
                let total: usize = channels.iter().map(Vec::len).sum();
                if total > MAX_WAVEFORM_SAMPLES {
                    return Err(invalid(format!(
                        "channels exceed {MAX_WAVEFORM_SAMPLES} total samples"
                    )));
                }
                let port = Arc::new(MemoryWaveform::new(
                    source.clone(),
                    rate,
                    synvelis_workspace::viz_ui::WaveformAxis::Seconds,
                    &channels,
                ));
                self.ui
                    .viz
                    .register_waveform(&source, port as Arc<dyn WaveformPort>);
            }
            other => return Err(invalid(format!("unknown port kind {other}"))),
        }
        Ok(json!({ "registered": true }))
    }

    /// `syn.viz.push_frame` — pushes one `MeterFrame`/`SpectrumFrame`
    /// into a registered manual port.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_viz_push_frame(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let source = str_param(params, "source")?;
        match self.ui.manual_ports.get(source) {
            Some(ManualPort::Meter(p)) => {
                let frame: synvelis_workspace::MeterFrame = json_param(params, "frame")?;
                p.push(frame);
            }
            Some(ManualPort::Spectrum(p)) => {
                let frame: synvelis_workspace::SpectrumFrame = json_param(params, "frame")?;
                p.push(frame);
            }
            None => return Err(invalid(format!("no manual port {source}"))),
        }
        self.ui_pump();
        Ok(json!({ "pushed": true }))
    }

    /// `syn.viz.source_changed` — marks a source revision-changed; the
    /// next query/frame resolves stale by contract.
    ///
    /// # Errors
    /// [`ErrorBody`] on invalid parameters or gateway refusal.
    pub fn op_viz_source_changed(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let source = str_param(params, "source")?;
        self.ui.viz.notify_source_changed(source);
        self.ui_pump();
        Ok(json!({ "changed": true }))
    }
}

// -- syn.monitoring.* param helpers ------------------------------------------

/// `syn.monitoring.set` の params を [`TrackPatch`] へ写す。
/// key 無しの field は patch に含めない（`Some` の field のみ
/// 更新する patch 意味論）。
fn monitoring_track_patch(params: &Value) -> Result<TrackPatch, ErrorBody> {
    let mut patch = TrackPatch::default();
    if let Some(lane) = params.get("lane") {
        patch.lane = Some(match lane {
            Value::Null => None,
            v => Some(
                LaneId::from_tagged(
                    v.as_str()
                        .ok_or_else(|| invalid("params.lane (tagged string|null)"))?,
                )
                .map_err(|e| invalid(format!("params.lane: {e}")))?,
            ),
        });
    }
    if let Some(arm) = params.get("arm") {
        patch.arm = Some(arm_state_param(
            arm.as_str().ok_or_else(|| invalid("params.arm (string)"))?,
        )?);
    }
    if let Some(monitor) = params.get("monitor") {
        patch.monitor = Some(monitor_state_param(
            monitor
                .as_str()
                .ok_or_else(|| invalid("params.monitor (string)"))?,
        )?);
    }
    if let Some(mix) = params.get("mix") {
        use synvelis_recording::monitor::MonitorMixMode;
        patch.mix = Some(match mix.as_str() {
            Some("exclusive") => MonitorMixMode::Exclusive,
            Some("sound_on_sound") => MonitorMixMode::SoundOnSound,
            _ => return Err(invalid("params.mix (exclusive|sound_on_sound)")),
        });
    }
    if let Some(binding) = params.get("binding") {
        let channels = binding
            .get("channels")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("params.binding.channels (array) required"))?;
        let channels: Vec<u32> = channels
            .iter()
            .map(|c| {
                c.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| invalid("params.binding.channels[] (u32) required"))
            })
            .collect::<Result<_, _>>()?;
        patch.channel_map = Some(
            ChannelMap::new(channels)
                .map_err(|e| invalid(format!("params.binding.channels: {e}")))?,
        );
    }
    if let Some(ready) = params.get("input_output_ready") {
        patch.input_output_ready = Some(
            ready
                .as_bool()
                .ok_or_else(|| invalid("params.input_output_ready (bool) required"))?,
        );
    }
    if let Some(hw) = params.get("hardware_direct") {
        let state = hw_state_param(
            hw.get("state")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("params.hardware_direct.state (string) required"))?,
        )?;
        let observed_active = match hw.get("observed_active") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_bool()
                    .ok_or_else(|| invalid("params.hardware_direct.observed_active (bool|null)"))?,
            ),
        };
        patch.hardware_direct = Some(HardwareDirectMonitor {
            state,
            observed_active,
        });
    }
    Ok(patch)
}

/// `params.<key>` を project tick（`MusicalTick`、負値可）として読む。
fn tick_param(params: &Value, key: &str) -> Result<MusicalTick, ErrorBody> {
    params
        .get(key)
        .and_then(Value::as_i64)
        .map(MusicalTick::new)
        .ok_or_else(|| invalid(format!("params.{key} (tick) required")))
}

/// `params.<key>` を省略可の project tick として読む
/// （key 無し・`null` は `None`）。
fn opt_tick_param(params: &Value, key: &str) -> Result<Option<MusicalTick>, ErrorBody> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_i64()
            .map(|t| Some(MusicalTick::new(t)))
            .ok_or_else(|| invalid(format!("params.{key} (tick) required"))),
    }
}

/// `params.<prefix>_start`/`params.<prefix>_end` を対の tick 区間
/// `[start, end)` として読む。両方無し・`null` は `None`、
/// 片方のみの指定は `Err`（対でなければ宣言として不完全）。
fn opt_tick_range(
    params: &Value,
    prefix: &str,
) -> Result<Option<(MusicalTick, MusicalTick)>, ErrorBody> {
    let start = opt_tick_param(params, &format!("{prefix}_start"))?;
    let end = opt_tick_param(params, &format!("{prefix}_end"))?;
    match (start, end) {
        (Some(start), Some(end)) => Ok(Some((start, end))),
        (None, None) => Ok(None),
        _ => Err(invalid(format!(
            "params.{prefix}_start and params.{prefix}_end must be declared together"
        ))),
    }
}

fn arm_state_param(s: &str) -> Result<ArmState, ErrorBody> {
    match s {
        "off" => Ok(ArmState::Off),
        "on" => Ok(ArmState::On),
        _ => Err(invalid(format!("arm: unknown state {s:?}"))),
    }
}

fn monitor_state_param(s: &str) -> Result<MonitorState, ErrorBody> {
    match s {
        "off" => Ok(MonitorState::Off),
        "auto" => Ok(MonitorState::Auto),
        "on" => Ok(MonitorState::On),
        _ => Err(invalid(format!("monitor: unknown mode {s:?}"))),
    }
}

/// `params.clock_epoch` を省略可の tagged id として読む
/// （key 無し・`null` は `None`）。
fn opt_clock_epoch_param(params: &Value) -> Result<Option<ClockEpochId>, ErrorBody> {
    match params.get("clock_epoch") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let id = ClockEpochId::from_tagged(
                v.as_str()
                    .ok_or_else(|| invalid("params.clock_epoch (tagged string)"))?,
            )
            .map_err(|e| invalid(format!("params.clock_epoch: {e}")))?;
            Ok(Some(id))
        }
    }
}

/// `params.<key>` を省略可の u32 として読む（key 無し・`null` は `None`）。
fn opt_u32_param(params: &Value, key: &str) -> Result<Option<u32>, ErrorBody> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| invalid(format!("params.{key} (u32) required"))),
    }
}

/// `params.targets[]` — `{"lane": tagged LaneId, "channels": u32}` の
/// 配列。index 順が `stream_index` の参照順になる。
fn recorder_targets_param(params: &Value) -> Result<Vec<CaptureTarget>, ErrorBody> {
    let arr = params
        .get("targets")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("params.targets (array) required"))?;
    arr.iter()
        .enumerate()
        .map(|(i, t)| {
            let lane = LaneId::from_tagged(
                t.get("lane")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid(format!("params.targets[{i}].lane (tagged string)")))?,
            )
            .map_err(|e| invalid(format!("params.targets[{i}].lane: {e}")))?;
            let channels = t
                .get("channels")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| invalid(format!("params.targets[{i}].channels (u32) required")))?;
            Ok(CaptureTarget {
                lane_id: lane,
                channels,
            })
        })
        .collect()
}

/// `params.streams[]` — `{"device"?: usize, "channels": u32,
/// "taps": [{"stream_index": u16, "channel_map": [u32],
/// "arm"?: "on"|"off", "monitor"?: "off"|"auto"|"on"}]}`。
/// `device` 省略時は `0`（注入 device 列の先頭）、`arm` 省略時は
/// `"on"`、`monitor` 省略時は `"off"`。
fn recorder_streams_param(params: &Value) -> Result<Vec<RecorderStreamParams>, ErrorBody> {
    let arr = params
        .get("streams")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("params.streams (array) required"))?;
    arr.iter()
        .enumerate()
        .map(|(i, s)| {
            let device = match s.get("device") {
                None | Some(Value::Null) => 0,
                Some(v) => usize::try_from(
                    v.as_u64()
                        .ok_or_else(|| invalid(format!("params.streams[{i}].device (usize)")))?,
                )
                .map_err(|_| invalid(format!("params.streams[{i}].device exceeds usize")))?,
            };
            let channels = s
                .get("channels")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| invalid(format!("params.streams[{i}].channels (u32) required")))?;
            let taps = s
                .get("taps")
                .and_then(Value::as_array)
                .ok_or_else(|| invalid(format!("params.streams[{i}].taps (array) required")))?;
            let taps = taps
                .iter()
                .enumerate()
                .map(|(j, t)| {
                    let prefix = format!("params.streams[{i}].taps[{j}]");
                    let stream_index = t
                        .get("stream_index")
                        .and_then(Value::as_u64)
                        .and_then(|n| u16::try_from(n).ok())
                        .ok_or_else(|| invalid(format!("{prefix}.stream_index (u16) required")))?;
                    let map_arr = t
                        .get("channel_map")
                        .and_then(Value::as_array)
                        .ok_or_else(|| invalid(format!("{prefix}.channel_map (array) required")))?;
                    let channel_map = map_arr
                        .iter()
                        .enumerate()
                        .map(|(k, c)| {
                            c.as_u64()
                                .and_then(|n| u32::try_from(n).ok())
                                .ok_or_else(|| invalid(format!("{prefix}.channel_map[{k}] (u32)")))
                        })
                        .collect::<Result<Vec<u32>, ErrorBody>>()?;
                    let arm = match t.get("arm") {
                        None | Some(Value::Null) => ArmState::On,
                        Some(v) => arm_state_param(
                            v.as_str()
                                .ok_or_else(|| invalid(format!("{prefix}.arm (string)")))?,
                        )?,
                    };
                    let monitor = match t.get("monitor") {
                        None | Some(Value::Null) => MonitorState::Off,
                        Some(v) => monitor_state_param(
                            v.as_str()
                                .ok_or_else(|| invalid(format!("{prefix}.monitor (string)")))?,
                        )?,
                    };
                    Ok(RecorderTapParams {
                        stream_index,
                        channel_map,
                        arm,
                        monitor,
                    })
                })
                .collect::<Result<Vec<RecorderTapParams>, ErrorBody>>()?;
            Ok(RecorderStreamParams {
                device,
                channels,
                taps,
            })
        })
        .collect()
}

fn hw_state_param(s: &str) -> Result<HardwareDirectState, ErrorBody> {
    match s {
        "unknown" => Ok(HardwareDirectState::Unknown),
        "user_reported" => Ok(HardwareDirectState::UserReported),
        "device_controlled" => Ok(HardwareDirectState::DeviceControlled),
        _ => Err(invalid(format!("hardware_direct.state: unknown {s:?}"))),
    }
}

fn latency_quality_param(s: &str) -> Result<LatencyQuality, ErrorBody> {
    match s {
        "unknown" => Ok(LatencyQuality::Unknown),
        "estimated" => Ok(LatencyQuality::Estimated),
        "reported" => Ok(LatencyQuality::Reported),
        "measured" => Ok(LatencyQuality::Measured),
        _ => Err(invalid(format!("latency quality: unknown {s:?}"))),
    }
}

fn latency_basis_param(s: &str) -> Result<LatencyBasis, ErrorBody> {
    match s {
        "callback_reported" => Ok(LatencyBasis::CallbackReported),
        "device_timestamp" => Ok(LatencyBasis::DeviceTimestamp),
        "round_trip_measured" => Ok(LatencyBasis::RoundTripMeasured),
        _ => Err(invalid(format!("latency basis: unknown {s:?}"))),
    }
}

/// `LatencyComponent` 1 件分の wire object を読む。
/// `clock_epoch` は ruviform の device epoch 生値（u64）。
fn latency_component_param(v: &Value) -> Result<LatencyComponent, ErrorBody> {
    let frames = v
        .get("frames")
        .and_then(Value::as_u64)
        .ok_or_else(|| invalid("latency component.frames (u64) required"))?;
    let quality = latency_quality_param(
        v.get("quality")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("latency component.quality (string) required"))?,
    )?;
    let basis = latency_basis_param(
        v.get("basis")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("latency component.basis (string) required"))?,
    )?;
    let clock_epoch = match v.get("clock_epoch") {
        None | Some(Value::Null) => None,
        Some(e) => Some(ruviform_media_core::ClockEpochId::new(
            e.as_u64()
                .ok_or_else(|| invalid("latency component.clock_epoch (u64)"))?,
        )),
    };
    Ok(LatencyComponent {
        frames,
        quality,
        basis,
        clock_epoch,
    })
}

/// `params.report` の wire object を `LatencyReport` へ写す
/// （report 全体の置き換え — 部分 patch ではない）。
fn latency_report_param(v: &Value) -> Result<LatencyReport, ErrorBody> {
    let component = |key: &str| -> Result<Option<LatencyComponent>, ErrorBody> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(c) => latency_component_param(c).map(Some),
        }
    };
    let reported = match v.get("reported") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(latency_component_param)
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(invalid("params.report.reported (array)")),
    };
    Ok(LatencyReport {
        round_trip: component("round_trip")?,
        input: component("input")?,
        output: component("output")?,
        reported,
        reported_verified: match v.get("reported_verified") {
            None | Some(Value::Null) => false,
            Some(b) => b
                .as_bool()
                .ok_or_else(|| invalid("params.report.reported_verified (bool)"))?,
        },
    })
}

/// `params.readiness` の wire object を `LowLatencyReadiness` へ写す。
fn latency_readiness_param(v: &Value) -> Result<LowLatencyReadiness, ErrorBody> {
    let flag = |key: &str| -> Result<bool, ErrorBody> {
        v.get(key)
            .and_then(Value::as_bool)
            .ok_or_else(|| invalid(format!("params.readiness.{key} (bool) required")))
    };
    Ok(LowLatencyReadiness {
        prepared: flag("prepared")?,
        input_ready: flag("input_ready")?,
        output_ready: flag("output_ready")?,
    })
}

// ── library job plumbing (ALIB-05) ──────────────────────────────────

/// What one `syn.library.action` produced: a synchronous result, or a
/// [`synvelis_workspace::LibraryJobPlan`] the caller spawns — through
/// `CallOutcome::Job` on the runtime surface or an app thread on the
/// direct `op_*` surface.
enum LibraryActionEffect {
    /// Ran synchronously — the wire result verbatim.
    Result(Value),
    /// Job prepared — `label` is the `JobSpec` label for the runtime
    /// path.
    Job {
        plan: Box<synvelis_workspace::LibraryJobPlan>,
        label: &'static str,
    },
}

/// The `view_id` string for acks — `library_view_instance` already
/// validated it; this re-reads the raw param for the spawn-side ack.
fn plan_view_name(params: &Value) -> &str {
    params.get("view_id").and_then(Value::as_str).unwrap_or("")
}

/// The runtime-side [`synvelis_workspace::LibraryJobDrive`] — reports
/// `progress_detail` through the [`ruviform_ui::JobContext`] (the
/// runtime coalesces them latest-wins into `job` events) AND records
/// the same progress in the app-owned ledger. Cancel observation is
/// OR-ed over both sources: the ruviform token (`job.cancel`,
/// `cancel_window_jobs`) and the ledger token (`import.cancel`).
struct RuntimeJobDrive<'a> {
    ctx: &'a ruviform_ui::JobContext,
    token: synvelis_library::CancellationToken,
    ledger: std::sync::Arc<std::sync::Mutex<synvelis_workspace::LibraryJobLedger>>,
    key: String,
}

impl synvelis_workspace::LibraryJobDrive for RuntimeJobDrive<'_> {
    fn is_cancelled(&self) -> bool {
        self.ctx.is_cancelled() || self.token.is_cancelled()
    }

    fn report(&self, done: u64, total: u64, detail: &str) {
        self.ctx.progress_detail(done, total, detail);
        if let Ok(mut l) = self.ledger.lock() {
            l.report(&self.key, done, total, detail);
        }
    }

    fn runtime_job(&self) -> Option<u64> {
        Some(self.ctx.job_id())
    }
}

//! `synvelis-workspace` — headless Workspace foundation (Synvelis WS-A,
//! issue #36) plus the agreed editing model (ED-A, issues #11/#38).
//!
//! Owns the multi-window/multi-view workspace model on top of
//! `ruviform-ui`'s dock/window contracts and delegates all project
//! mutations to the single `synvelis-project` `ProjectController`.
//! The editing model — per-domain object selection, time selection,
//! lane scope, tool resolution, gesture fixation/preview, snap and
//! linked-context separation — lives in the `selection`, `tool`,
//! `snap`, `gesture` and `edit` modules.
//!
//! Everything here is non-RT and GUI-agnostic: windows are driven
//! through the [`ruviform_ui::window::WindowHandle`] port (a fake host
//! is provided for tests), so no OS window, webview, GPU or IME is
//! touched.

pub mod action_catalog;
pub mod arrangement_ui;
pub mod automation_ui;
pub mod command;
pub mod control;
pub mod control_edge;
pub mod controls_ui;
pub mod edit;
pub mod error;
pub mod focus;
pub mod gateway_ui;
pub mod gesture;
pub mod host;
pub mod job_system;
pub mod keymap;
pub mod library_ui;
pub mod link;
pub mod persist;
pub mod picture_cuts;
pub mod ppqn_ui;
pub mod preset;
pub mod probe_trace;
pub mod rcp_selection;
pub mod recording_status;
pub mod relation_ui;
pub mod render_dispatch;
pub mod render_ui;
pub mod routing_gesture;
pub mod script_editor;
pub mod selection;
pub mod session;
pub mod signal_flow_ui;
pub mod silence;
pub mod snap;
pub mod state;
pub mod tool;
pub mod variant_diff;
pub mod vcs_commit;
pub mod vcs_ui;
pub mod view;
pub mod viz_ui;
pub mod workspace;

pub use action_catalog::{
    ActionCatalog, ActionCatalogError, ActionEntry, ActionFilter, ActionPresentation, ActionStatus,
    ExecutorState, SchemaConsistency, VisibilityHint,
};
pub use arrangement_ui::{ArrangementRow, arrangement_rows};
pub use automation_ui::{
    ActionCatalogView, ActionRow, AutomationCatalog, AutomationUiError, AutomationViewAction,
    AutomationViewState, CapturedTarget, ExplicitTarget, GrantState, JobObservation,
    MacroBrowserView, MacroInputView, MacroPresetView, MacroStepView, MonitorStatus,
    PlanValidation, RunMonitorView, RunObservation, RunRow, WorkflowPlanView, WorkflowStepKind,
    WorkflowStepView, automation_requests, capture_target, catalog_row, effect_tag,
    macro_step_requests, permission_tag, project_action_catalog, project_action_row,
    project_job_status, project_macro_preset, project_run_monitor, project_workflow_plan,
    resolve_capability, resource_kind_tag, target_contract_summary,
};
pub use command::{CommandContext, CommandKind, CommandOutcome};
pub use control::{
    APPLIED_REGISTRY_CAP, AppliedRecord, AssignmentView, AutomationLaneView, AutomationMode,
    AutomationRecordEvent, ControlDeliveryBlockKind, ControlDeliveryState, ControlDeliveryStatus,
    ControlGesture, ControlGestureFixation, ControlObservation, ControlSession,
    DEFAULT_TOUCH_RETURN_MS, GestureEnd, InspectorBreakdown, LoopPassId, Lowered, ObservationData,
    ObservationState, PlaybackState, PlaybackStatus, PreparedRecordingCommit, RECORD_DELIVERY_CAP,
    RECORD_DRAIN_BUDGET, RECORD_EVENT_QUEUE_CAP, RECORD_GAP_CAP, RECORD_HEALTH_CAP,
    RECORD_NOTIFY_CAP, RECORD_POINT_BUDGET, RECORD_REJECT_CAP, RebaseLaneReport, RebasePreview,
    RecordBudgets, RecordCommitError, RecordDisposition, RecordDrainReport, RecordGap,
    RecordHealthSummary, RecordNotification, RecordPushError, RecordRejectKind, RecordRejection,
    RecordTargetHealth, RecordingOutcome, RecordingTransaction, RecordingTransactionId,
    RecordingTxnState, ResolvedRecordGap, SealReason, TouchReturn, TransportEffect,
    WRITER_CLOSE_CAP, WriteArm, WriterCloseReason, WriterClosure, WriterState,
};
pub use control_edge::{
    ControlEdgeFixation, ControlEdgeGesture, ControlEdgeOutcome, ControlEdgePreview,
};
pub use controls_ui::{
    BindingSnapshot, CommandIntent, CommandPhase, CommandReceipt, ControlValue, ControlsUi,
    DispatchContext, GestureCancelReason, IntentKind, ParamProjection, ProjectionValue,
    ReceiptStatus, StateProjection, StripRow, TRANSPORT_POSITION_TARGET, TRANSPORT_TARGET,
    TransportProjection, TransportRow, UiDiagnostics, WireReceipt,
};
pub use edit::CommitEffect;
pub use error::WorkspaceError;
pub use focus::{FocusState, InputContext};
pub use gateway_ui::{
    AiFeature, AiPanelView, AiSwitches, ApplyMode, ApplyReport, ApprovalSurface, BudgetExplanation,
    CommandRow, CommitVerdict, ConnectionRow, EffectRow, EngineApplyState, ExpiryExplanation,
    GatewayUi, GatewayUiDeps, GatewayUiError, GrantExplanation, GrantRow, JobRow, LinkedEffect,
    MidiNoteRow, OperationRow, OwnerExplanation, Revocation, RevocationReport, ScopeExplanation,
    SurfaceDecision, SwitchRow, TaskRow, capture_scope, explain_grant,
};
pub use gesture::{CancelReason, Gesture, GestureFixation, GestureOutcome, GesturePreview};
pub use host::FakeWindowHost;
pub use keymap::{
    BindRejection, Binding, Key, KeyChord, KeyOutcome, KeyStroke, Keymap, LogicalModifiers,
    MenuCoverage, MenuSurface, OsFamily, PhysicalModifiers, menu_coverage,
};
pub use link::{LinkEvent, LinkGroupId, LinkGroupManager};
pub use persist::{WORKSPACE_SCHEMA, WorkspaceSnapshot};
pub use ppqn_ui::{
    PpqnConfirm, PpqnPending, PpqnPhase, PpqnPreviewView, PpqnUi, PpqnUiError, RECOMMENDED_PPQN,
    SMF_EXPORT_NOTE, SnapGridEffect, ppqn_policy_name, ppqn_policy_wire, ppqn_rounding_name,
};
pub use preset::{
    PRESET_SCHEMA, PresetDock, PresetFocus, PresetGeometry, PresetLink, PresetReport, PresetView,
    PresetViewState, PresetWindow, WorkspacePreset,
};
pub use probe_trace::{ProbeDrainReport, ProbePrincipal, ProbeReleaseReport, ProbeTraceError};
pub use rcp_selection::{
    PlanDrive, ProcessorPluginEvidence, SelectionBuildError, SelectionInputs, SelectionPlanDrive,
    SelectionResolution, SemanticRenderCandidate, SemanticRenderCoverage, drive_selection_plan,
    resolve_selection,
};
pub use render_ui::{
    ACTION_RENDER_ATTACH, ACTION_RENDER_CANCEL, ACTION_RENDER_INSPECT, ACTION_RENDER_PLAN,
    ACTION_RENDER_PUBLISH, ACTION_RENDER_REMOTE, ACTION_RENDER_REQUEST, ACTION_RENDER_RETRY,
    ACTION_RENDER_VERIFY, BoundaryCandidateView, BoundaryDiffRow, BoundaryResolutionKind,
    BoundarySideView, BranchDiffInput, BranchDiffView, BranchSideInput, ChangedParameterRow,
    CommitView, CompletenessGapView, CompletenessView, Editability, Executability, JobControlOp,
    JobFailureView, JobReceiptView, NodeRenderEvidence, PlaybackQuality, PolicyFieldView,
    ReasonCategory, RenderActionCandidate, RenderActionKind, RenderCommand, RenderJobPin,
    RenderJobView, RenderNodePresentation, RenderPolicyView, RenderReason, RenderRequestPreview,
    RenderSelectionView, RenderSurface, RenderUiError, RenderValidity, RenderViewAction,
    RenderViewState, RuntimeState, SelectionPins, SemanticChange, SemanticDiffRow, SnapshotPinView,
    SubstitutionView, TriggerProvider, TriggerRow, apply_render_view_action, completion_label,
    content_digest_prefix, digest_prefix_str, entry_surface_label, intent_label,
    job_control_allowed, job_purpose_label, job_state_label, playback_quality_of,
    policy_field_label, policy_layer_label, project_branch_diff, project_render_job,
    project_render_node, project_render_policy, project_render_request, project_selection,
    reason_of_eligibility, reason_of_gap, reason_of_job_failure, reason_of_lookup,
    reason_of_unknown, reason_of_unresolved, reason_of_unsupported, reason_of_verdict,
    recipe_key_prefix, render_action_requires_grant, render_job_candidates, render_job_command,
    render_policy_draft_patch, render_request_candidates, render_request_report,
    render_validity_of, render_validity_of_lookup, scope_label, selection_verdict_label,
    trigger_label,
};
// Authority vocabulary the render surfaces decode/display — re-exported
// so app/CLI surfaces never need a direct `synvelis-render` dependency
// for policy enums (single vocabulary, RCP-UX-02/03).
pub use library_ui::{
    BrowseEntryWire, DirectJobDrive, DragUiState, ImportTargetWire, ImportUiState, JOB_ID_BAND,
    LibraryAction, LibraryBackend, LibraryFault, LibraryImportPorts, LibraryJob, LibraryJobBegin,
    LibraryJobCancel, LibraryJobDrive, LibraryJobKind, LibraryJobLedger, LibraryJobPlan,
    LibraryJobProgress, LibraryJobRestore, LibraryJobState, LibraryJobTerminal, LibraryJobWire,
    LibraryReason, LibraryViewModel, LibraryViewState, LibraryViews, PinUiState, PreviewUiState,
    ProviderWire, StatWire, library_spec, run_plan_job,
};
pub use recording_status::{
    PreparedCommitView, PreparedVerdict, RECORDING_STATUS_NOTICE_TAIL, RecordingAction,
    RecordingDisplayState, RecordingExplanation, RecordingLaneView, RecordingOutcomeView,
    RecordingProvenance, RecordingStatusOptions, RecordingStatusView, RecordingTxnView,
    recording_status, recording_status_with,
};
pub use relation_ui::{
    ControlRelationInspectionFocus, ControlRelationViewState, RELATION_VIEW_INCLUDE_DISABLED,
    RELATION_VIEW_MAX_DEPTH, RELATION_VIEW_MAX_EDGES, RelationNav, RelationRow, RelationView,
    RelationViewOptions, control_entity_parse, control_entity_tag, relation_rows,
    relation_rows_with,
};
pub use routing_gesture::{
    RoutingGesture, RoutingGestureFixation, RoutingGestureOutcome, RoutingGesturePreview,
    RoutingPortAssessment, routing_connection_kind, routing_gesture_intent,
};
pub use script_editor::{
    AnalysisTicket, DefinitionPins, ScriptAnalyzerStatus, ScriptApiRow, ScriptCompletionRow,
    ScriptDiagnosticRow, ScriptEditorDocument, ScriptEditorError, ScriptEditorView,
    ScriptEditorViewAction, ScriptEditorViewState, project_script_api,
};
pub use selection::{
    EditBinding, EditTimeDomain, EditTimePoint, LaneScope, ObjectSelections, SelectionDomain,
    TimeSelection,
};
pub use session::{EnginePort, EngineStub, ProjectSession, TransportState};
pub use signal_flow_ui::{
    SignalFlowCoverage, SignalFlowEdge, SignalFlowEdgeId, SignalFlowEdgeRole, SignalFlowEndpoint,
    SignalFlowEntityRef, SignalFlowInspectionFocus, SignalFlowLayer, SignalFlowNode,
    SignalFlowNodeId, SignalFlowNodeKind, SignalFlowNodeRuntime, SignalFlowNodeState,
    SignalFlowProbeStatus, SignalFlowRuntimeEvidence, SignalFlowScope, SignalFlowStatus,
    SignalFlowView, SignalFlowViewOptions, SignalFlowViewState, SignalFlowVisualGroup,
    SignalFlowVisualState, signal_flow_entity_from_semantic, signal_flow_graph,
    signal_flow_graph_with, visual_fold, visual_move_node, visual_set_group, visual_set_link_focus,
    visual_set_pan, visual_set_scope, visual_set_zoom,
};
pub use snap::{
    GridConfig, SnapCandidate, SnapConfig, SnapEnvironment, SnapSource, SnapUnit, SnapWinner,
    resolve_snap,
};
pub use state::{
    EditingSelection, FollowSource, InspectionFocus, InspectionMode, LinkedContext, SemanticTarget,
    ViewState, ViewStateRegistry, Viewport,
};
pub use synvelis_render::policy::{CompletionRequirement, PolicyPatch, RenderScope, RenderTrigger};
pub use tool::{
    EditOperation, HandleKind, HitCandidate, HitProbe, HitZone, Tool, ToolResolution, resolve_tool,
};
pub use variant_diff::{
    ACTION_VARIANT_DIFF_ADOPT, ACTION_VARIANT_DIFF_ADOPT_PREVIEW, ACTION_VARIANT_DIFF_AUDITION,
    ACTION_VARIANT_DIFF_COMPARE, ACTION_VARIANT_DIFF_SELECT, ACTION_VARIANT_DIFF_SET_TARGET,
    ActionCandidate, AlignmentState, AuxLayerEvidence, AuxSection, BranchAuthority, BranchLabel,
    BranchPin, BranchView, CapabilityEvidence, CapabilityView, CompareAuthority, CompareContext,
    CompareSide, ContextState, DiffFieldRow, DiffRow, EvidenceOrigin, EvidenceRow, EvidenceState,
    IssueRow, MAX_AUX_ROWS, MAX_CONTENT_ROWS, MAX_FIELDS_PER_ROW, MAX_ISSUE_ROWS,
    SemanticDiffEvidence, SemanticEvidence, SemanticSection, VARIANT_DIFF_TARGET,
    VariantDiffActionKind, VariantDiffDomain, VariantDiffInput, VariantDiffIntent,
    VariantDiffReason, VariantDiffReject, VariantDiffTarget, VariantDiffView,
    VariantDiffViewAction, VariantDiffViewState, apply_variant_diff_action,
    decode_variant_diff_action, project_variant_diff, variant_diff_spec,
};
pub use vcs_ui::{
    EndpointFreshness, EndpointKind, EndpointPin, EndpointRequest, HistorySelection,
    MAX_DIFF_CHANGES, MAX_DIFF_ISSUES, MAX_HISTORY_NODES, PinSide, PinnedEndpoint, VcsDiffView,
    VcsEndpointView, VcsEquality, VcsHistoryRow, VcsHistoryState, VcsHistoryView, VcsHistoryViews,
    VcsIssueRow, VcsSelectionView, VcsSession, VcsUiError, VcsViewMode, VcsViewStatus,
    endpoint_freshness, vcs_endpoint_view, vcs_history_view,
};
pub use view::{HeadlessView, ViewDescriptor, ViewFactory, ViewRegistry, ViewType};
pub use viz_ui::{
    DEFAULT_CACHE_BUDGET, DEFAULT_MAX_QUERY_BYTES, DEFAULT_STALE_AFTER_MS, FreqScale, MAX_BUCKETS,
    MAX_EVENTS, ManualMeter, ManualSpectrum, ManualWaveform, MemoryWaveform, MeterChannel,
    MeterFrame, MeterMeta, MeterPort, MeterRow, MeterScale, OverlayMarker, OverlayState,
    QueryErrorKind, QueryId, QueryOutcome, QueryPayload, QueryReply, SourceRevision,
    SpectrumBinsAxis, SpectrumFrame, SpectrumMeta, SpectrumPort, SpectrumRow, SpectrumScale,
    SubrangeWaveform, SurfaceId, TimeRange, TimelineAxis, TimelineItem, TimelinePayload,
    TimelineRow, ViewportQuery, ViewportTrigger, VizDiagnostics, VizError, VizQueryError,
    VizSourceId, VizStatus, VizStyleInput, VizUi, VizViewEvent, WaveformAxis, WaveformBucket,
    WaveformMeta, WaveformPort, WaveformQuery, WaveformRow, WaveformView, meter_master_target,
    meter_track_target, spectrum_probe_target, waveform_clip_target, waveform_source_target,
};
pub use workspace::{PointerOutcome, WindowRecord, WorkspaceManager};

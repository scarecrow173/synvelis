//! `synvelis-project`: the Synvelis project aggregate and its single
//! writer, [`ProjectController`].
//!
//! Owns every persisted value type (stable IDs, time types, ranges,
//! tempo map snapshot, project entities, recording registry POD data),
//! the [`Operation`]/[`Command`] contract, revision/undo semantics, and
//! the [`ProjectStore`] persistence port. Recording-domain *behavior*
//! (ops, transition rules, registration validation) lives in
//! `synvelis-recording`, which depends on this crate — never the reverse.

#![warn(missing_docs)]

pub mod apply;
pub mod comp;
pub mod control;
pub mod controller;
pub mod cue;
pub mod diff;
pub mod error;
pub mod freeze_wav;
pub mod grouped_comp;
pub mod host_param;
pub mod id;
pub mod merge;
pub mod midi;
pub mod midi_comp;
pub(crate) mod migration;
pub mod monitoring_data;
pub mod native_derivation_data;
pub mod native_recording_data;
pub mod ops;
pub mod picture;
pub mod placement;
pub mod plugin_instance;
pub mod plugin_state;
pub mod ppqn;
pub mod preset_state;
pub mod probe;
pub mod probe_trace;
pub mod project;
pub mod punch_handle_data;
pub mod range;
pub mod recipe_eligibility;
pub mod recorded_midi;
pub mod recording_data;
pub mod relation;
pub mod render_input;
pub mod restore;
pub mod routing;
pub mod routing_build;
pub mod routing_tx;
pub mod smf;
pub mod snapshot;
pub mod spot;
pub mod store;
pub mod tempo;
pub mod time;
pub mod trace;
pub mod track_freeze;
pub mod variant;
pub mod vcs;

pub use apply::{
    ApplyApproval, ApplyChangeIntent, ApplyEffects, ApplyError, ApplyJournal, ApplyJournalError,
    ApplyJournalRecord, ApplyJournalState, ApplyOutcome, ApplyReceipt, ApplySources,
    ApplyUntouchedEffects, ChangeSetSource, DirectoryApplyJournal, InMemoryApplyJournal,
    PluginAvailability, ResolvedChangeSet, apply_selected, target_fingerprint,
};
pub use comp::{
    Comp, CompCandidateRef, CompOp, CompProvenance, CompRegion, CompRegistry, CompTransition,
    EditorDisplayTarget, EditorEditingTarget, EffectiveComp, EffectiveSegment, EffectiveTransition,
    FadeShape, SourceBinding, SourceVersionRef, TakeGroup, project_comp,
};
pub use control::{
    AutomationConflict, AutomationCurveView, AutomationLane, AutomationPoint, AutomationRegion,
    AutomationTimeScope, BeatPoint, BeatRange, ConflictPolicy, Contribution, ControlEvaluation,
    ControlGraph, ControlModel, ControlOwner, ControlPosition, ControllerCcAddress,
    ControllerMapping, ControllerMappingSpec, ControllerRange, ControllerSource,
    ControllerTakeover, ControllerValueMode, CurveFeature, CurveFeatureKind, CurveQuality,
    CurveQuery, EvalPlan, EvalScratch, Interpolation, LfoShape, MASTER_FADER_RAW,
    ModulationAssignment, ModulationSource, ParamMapping, ParameterRole, ParameterTarget, Polarity,
    ReferenceSource, STRIP_CHANNEL_ROLES, SourceKind, TargetCapability, Transform, ValueKind,
    ViewBin, automation_view, cut_range_points, detect_conflicts, dispatch_check, evaluate_control,
    evaluate_control_at, lane_value, lower_event, modulation_allowed, quantize_value,
    resolve_scope_pos, validate_control_binding, validate_control_owner,
};
pub use controller::{
    Command, FrozenSaveInput, FrozenSaveSnapshot, Operation, ProjectController, ProjectRevision,
    SavedState,
};
pub use error::Error;
pub use grouped_comp::{ActivateGroupedComp, GroupedCompMedia, GroupedCompMember};
pub use host_param::{
    PluginParameterInstanceBinding, SemanticPluginBinding, plugin_instance_binding,
    plugin_parameter_instance_binding, semantic_plugin_binding, send_level_target_id,
    strip_channel_target_id,
};
pub use id::{
    AssetId, AutomationLaneId, BranchId, BusId, CaptureSegmentId, CaptureStreamId, ChainId, ClipId,
    ClockEpochId, CompId, CompRegionId, CompTransitionId, ControllerMappingId, ControllerSourceId,
    CounterIdGenerator, CueId, IdGenerator, ImportId, LaneId, MidiCompRegionId,
    ModulationAssignmentId, ModulationSourceId, NoteId, ParameterTargetId, ProcessorId, ProjectId,
    RecordingPassId, RecordingSessionId, RoutingConnectionId, SemanticPortId, SendId,
    SmpteSmfImportId, SourceId, StripId, TakeGroupId, TakeId, TrackId, VariantSetId,
};
pub use midi::{MidiDivision, MidiNote, MidiSource};
pub use midi_comp::{
    MidiCompSelection, MidiControllerEvent, MidiControllerKind, MidiControllerLane,
    MidiControllerLanes, MidiPhraseRegion, MidiPlanAction, MidiPlanEvent, MidiPlaybackPlan,
    MidiRegionReport, compile_midi_comp,
};
pub use monitoring_data::{
    ArmState, MonitorChannelMap, MonitorState, MonitoringData, PunchMarks, TrackMonitorDecl,
};
pub use ops::ProjectOp;
pub use placement::{
    ClipExtent, ClipPlacement, ClipPlayback, PlaybackMapping, ResolvedClip, StretchRatio,
    TimeAnchor,
};
pub use plugin_instance::{PluginInstanceId, PluginInstanceIdentities, PluginInstanceIdentity};
pub use plugin_state::{
    CaptureMode, CaptureObservation, DirectoryPluginStateStore, InMemoryPluginStateStore,
    PLUGIN_STATE_SCHEMA_VERSION, PluginStateBinding, PluginStateCapture, PluginStateCaptureError,
    PluginStateError, PluginStateEvidence, PluginStateExternalDependencyEvidence,
    PluginStateExternalDependencyNonExact, PluginStateFailureKind, PluginStateManifest,
    PluginStateOrderingKey, PluginStateOutcome, PluginStatePort, PluginStateQualitySummary,
    PluginStateReceipt, PluginStateRecord, PluginStateRestoreOutcome, PluginStateRestoreReceipt,
    PluginStateRestoreRecord, PluginStateRestoreRequest, PluginStateSaveRequest,
    PluginStateSession, PluginStateStore, PluginStateStoreError, StateCaptureQuality,
    StateQualityPolicy, digest_hex, is_manifest_name, parse_plugin_state_manifest,
    plugin_state_manifest_name,
};
pub use ppqn::{
    PPQN_MAX, PPQN_MIN, PpqnChangePreview, PpqnConversionPolicy, PpqnPreviewSite, ppqn_in_range,
    preview_ppqn,
};
pub use probe::{
    CaptureCompleteness, CaptureSegmentEnd, CaptureSessionId, ClockContextRef, ObservationGap,
    ObservationGapKind, ProbeCaptureSegment, ProbeFrameInterval, ProbeMode, ProbePointResolution,
    ProbeResolveState, ProbeStatusKind, ProbeStatusReceipt, ProbeStopReason, ProbeSubscriptionKey,
    ProbeUnobservedReason, ProjectSessionId, RuntimeProbeId, SemanticProbeBinding,
    SemanticProbePoint, SemanticSignalEntityRef, SignalBoundary, SubscriptionKind,
    resolve_probe_point,
};
pub use probe_trace::{ProbeObservationUpdate, ProbePortError, ProbeTracePort};
pub use project::{
    AppliedImport, AppliedRecordingCommit, Asset, Clip, Lane, Note, Project, ProjectDomain,
    ProjectRange, RecordingRegistry, Source, SourceState, Track,
};
pub use range::{MediaSpan, MidiRange, MusicalRange, Range, SessionRange, SourceRange};
pub use recipe_eligibility::{
    ExternalAssetEligibilityEntry, ExternalAssetExactEvidence, ExternalAssetRecipeEligibility,
    ExternalAssetRecipeUnknown, ExternalAssetRecipeUnsupported, PluginExternalAssetKind,
    PluginExternalAssetPin, PluginExternalAssetPinEvidence, PluginExternalAssetPinInput,
    PluginExternalAssetRef, PluginStateExactEvidence, PluginStateRecipeEligibility,
    PluginStateRecipeUnknown, PluginStateRecipeUnsupported, RecipeEligibilityAssessment,
    RecipeEligibilityBlocker, RecipeEligibilityInput, RecipeEligibilityInputError,
    RecipeExactEvidence, assess_recipe_eligibility,
};
pub use recording_data::{
    CaptureSegment, CaptureStream, ClockEpoch, RecordingPass, RecordingSession, SessionState, Take,
    TakeState,
};
pub use relation::{
    ControlEntityRef, ControlRelation, RelationCoverage, RelationDirection, RelationIndex,
    RelationKind, RelationQuery, RelationReply, RelationState,
};
pub use render_input::{
    BranchRenderPin, RENDER_INPUT_SCHEMA_VERSION, RenderBranchTarget, RenderInputError,
    ResolvedRenderProject, all_semantic_objects, canonical_entity_bytes, canonical_entity_digest,
    canonical_entity_value, canonical_fingerprint, canonical_fingerprint_except,
    resolve_render_project,
};
pub use restore::{
    DirSyncEvidence, MissingAssetsPolicy, RestoreAssetReport, RestoreBlobSource,
    RestoreBranchContentReport, RestoreBranchContentSource, RestoreCopyEffects, RestoreEffects,
    RestoreError, RestoreGitEffects, RestoreOutcome, RestorePluginReport, RestorePluginStateSource,
    RestorePorts, RestoreReceipt, RestoreRequest, RestoreSourceEffects, RestoreStorageProbe,
    StableIdReport, restore_as_copy,
};
pub use routing::{
    Bus, BusKind, ChannelStrip, ConnectionKind, ExplicitChannelMap, PluginRef, PortBinding,
    PortDirection, PortOwner, PortRole, Processor, ProcessorBinding, ProcessorChain,
    RoutingConnection, RoutingModel, SemanticPort, SendConfig, SendMuteFollow, SendTap,
    SignalDomain, StripOwner, WELL_KNOWN_BASE, is_issuable_raw,
};
pub use routing_build::{
    AvailabilityReason, BuildBudget, BuildMode, ExecutionEquivalence, LOWERING_POLICY_VERSION,
    MappingResolution, NotLoweredReason, PlaybackContentRef, PlaybackOverlapSide,
    RoutingActivationReceipt, RoutingActivationState, RoutingBuildKey, RoutingBuildRequestId,
    RoutingCompileRequest, RoutingFault, RoutingFingerprint, RoutingPlaybackRef,
    RoutingReconcileMismatch, RoutingReconcileReport, RoutingSourceMap, RuntimeClockEpochRef,
    RuntimeInstanceId, SemanticNodeRef, UnsupportedReason, routing_fingerprint,
};
pub use routing_tx::{
    BusRef, ConnectionRef, ExplicitConversionPolicy, PortRef, RoutingEdit, RoutingEditError,
    RoutingEditIntent, RoutingPlan, RoutingReceipt, SendGainSpec, SendRef, StripRef, TempBusId,
    TempConnectionId, TempSendId, port_capability_generation, preflight as routing_preflight,
};
pub use smf::{
    SmfChunk, SmfConversionReport, SmfDocument, SmfError, SmfEvent, SmfEventKind, SmfExportOptions,
    SmfFile, SmfFormat, SmfNoteSpec, SmfRational, SmfSourceProvenance, SmfTrack,
    SmfUnsupportedEvent, export_smf, parse_smf,
};
pub use snapshot::{
    AssetAvailabilityManifest, AssetResolution, BlobProbe, BlobRead, ContentDigest, ContentStatus,
    FixedSnapshotLocator, ImmutableSnapshot, IndexGeneration, OpaqueStateRef, OpaqueStateStatus,
    ReadOnlyProjectProjection, SnapshotCancel, SnapshotCompleteness, SnapshotError,
    SnapshotIdentity, SnapshotLimits, SnapshotLocator, SnapshotOrigin, SnapshotResolver,
    SnapshotValidation, VcsBytesPort, VcsFileRead, VcsLocator, VcsPortError,
};
pub use store::{
    DirectoryBundleStore, InMemoryStore, ProjectStore, SCHEMA_VERSION, SnapshotEnvelope,
    head_revision, snapshot_name, snapshot_revision,
};
pub use tempo::{
    ProjectPpqn, SignatureDto, TempoEventDto, TempoMapData, TempoMapRef, TickTimeMapping,
};
pub use time::{
    MediaDuration, MediaTimeValue, MidiTick, MusicalDuration, MusicalTick, ProjectTime,
    SessionFrame, SourceFrame,
};
pub use trace::{
    ActivePlan, AppliedStageReceipt, ConfiguredEvidence, ControlTrace, ControlTraceKey,
    DispatchDropReason, DispatchEvidence, FailedPlanAttempt, FreshnessContext, MeasuredValue,
    ObservationFreshness, PlanActivationState, PluginReportedEvidence, PreparedEvidence,
    ProbeObservation, ReceiptEvidence, ScheduledReceipt, StaleReason, TraceSlot, UnavailableReason,
};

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
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_audio_core::SampleRate;
use ruviform_plugin_core::{
    GuiSize, LifecycleState, ParamInfo, ParamNotice, ParameterEnumerationStatus, ParentSlotLease,
    PluginEditorSessionId, PluginFactory, PluginProvenance, ProcessConfig, StateCaptureMode,
    StateCaptureOutcome, wire,
};
use ruviform_plugin_host::{
    AttachMode, AudioCounterSnapshot, EditorCapabilities, EditorOpError, EditorSessionOps,
    EditorSize, FailureCause, HostCommand, HostError, HostNotification, HostReply, L1EditorOps,
    LeaseRedeemer, OutOfProcessSpec, PluginHandle, PluginHost, ReportDrain,
    Support as EditorSupport,
};

use synvelis_player::host::{
    AttestedProcessorConnection, BoundaryDeclaration, CertifiedProcessRange,
    CertifiedRangeActivations, PluginHostProcessors, PluginParameterSnapshotEndpoint,
    PluginReportDrain,
};
use synvelis_player::process_boundary::BoundarySessionSpec;
use synvelis_player::{
    LiveMidiInputRegistry, ProcessorConnectError, ProcessorConnectRequest, ProcessorConnection,
    ProcessorHost,
};
use synvelis_project::{
    BuildBudget, BuildMode, ContentDigest, PluginStateStore, ProbeTracePort, ProcessorBinding,
    ProcessorId, Project, ProjectRevision, RoutingActivationState, RuntimeClockEpochRef,
    RuntimeInstanceId,
};
use synvelis_workspace::EnginePort;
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

    fn connect_with_preset_state(
        &mut self,
        request: ProcessorConnectRequest,
        state: Option<&synvelis_project::preset_state::PluginPresetStateRef>,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        let processor = request.processor.id;
        let mut connection = self.inner.connect_with_preset_state(request, state)?;
        self.publish_anchor(processor, &mut connection)?;
        Ok(connection)
    }

    fn connect_with_offline_attestation_and_preset_state(
        &mut self,
        request: ProcessorConnectRequest,
        state: Option<&synvelis_project::preset_state::PluginPresetStateRef>,
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        let processor = request.processor.id;
        let mut attested = self
            .inner
            .connect_with_offline_attestation_and_preset_state(request, state)?;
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

/// One rebuildable plugin composition input set. The process boundary
/// owns construction; library composition consumes it without reading
/// environment variables or scanning implicit locations.
pub struct ProductPluginComposition {
    /// In-process factories registered on the composition-owned host.
    pub plugins: Vec<ProductPlugin>,
    /// Typed out-of-process route registrations.
    pub out_of_process: Vec<ProductOutOfProcessPlugin>,
    /// TIM-03 boundary declarations keyed by semantic processor.
    pub boundaries: Vec<(ProcessorId, BoundaryDeclaration)>,
}

impl ProductPluginComposition {
    /// An empty registry: plugin-bound processors remain typed
    /// unavailable/unbound rather than fabricated.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            plugins: Vec::new(),
            out_of_process: Vec::new(),
            boundaries: Vec::new(),
        }
    }

    /// In-process factories only.
    #[must_use]
    pub fn in_process(plugins: Vec<ProductPlugin>) -> Self {
        Self {
            plugins,
            out_of_process: Vec::new(),
            boundaries: Vec::new(),
        }
    }

    fn registration_count(&self) -> usize {
        self.plugins.len() + self.out_of_process.len()
    }
}

thread_local! {
    static RESTORE_COVERAGE_EXTRA_PROCESSORS: RefCell<Vec<ProcessorId>> = const { RefCell::new(Vec::new()) };
}

/// Arms a thread-scoped coverage-only restore fault for headless oracle
/// tests. The next product composition on this thread consumes the arm;
/// production code never infers it from the environment.
#[doc(hidden)]
pub fn arm_restore_coverage_extra_processor_for_fault_test(processor: ProcessorId) {
    RESTORE_COVERAGE_EXTRA_PROCESSORS.with(|processors| processors.borrow_mut().push(processor));
}

fn take_restore_coverage_extra_processors_for_fault_test() -> Vec<ProcessorId> {
    RESTORE_COVERAGE_EXTRA_PROCESSORS.with(|processors| processors.borrow_mut().drain(..).collect())
}

/// Registry rebuild failure reported across the composition boundary.
/// Receipts expose only the typed failure kind and never copy artifact
/// paths into wire fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProductPluginRegistryRebuildError {
    detail: String,
}

impl ProductPluginRegistryRebuildError {
    /// Creates a rebuild error with diagnostic detail.
    #[must_use]
    pub fn new(detail: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for ProductPluginRegistryRebuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for ProductPluginRegistryRebuildError {}

/// Rebuildable production routing policy injected by the process
/// boundary. The closure must be callable once per composition and must
/// return fresh factories/routes every time: `ProductPlugin` owns
/// non-cloneable trait objects, so reuse across a project switch is not
/// valid.
#[derive(Clone)]
pub struct ProductRoutingReattachPolicy {
    rebuild: Rc<dyn Fn() -> Result<ProductPluginComposition, ProductPluginRegistryRebuildError>>,
}

impl ProductRoutingReattachPolicy {
    /// Creates a policy from a rebuild closure.
    pub fn new(
        rebuild: impl Fn() -> Result<ProductPluginComposition, ProductPluginRegistryRebuildError>
        + 'static,
    ) -> Self {
        Self {
            rebuild: Rc::new(rebuild),
        }
    }

    /// Compatibility policy for the webview/headless empty registry.
    #[must_use]
    pub fn empty() -> Self {
        Self::new(|| Ok(ProductPluginComposition::empty()))
    }

    fn rebuild_plugins(
        &self,
    ) -> Result<ProductPluginComposition, ProductPluginRegistryRebuildError> {
        (self.rebuild)()
    }
}

/// Boot-time product routing composition failure.
#[derive(Debug)]
#[non_exhaustive]
pub enum ProductRoutingCompositionError {
    /// The rebuildable registry policy failed.
    RegistryRebuild(ProductPluginRegistryRebuildError),
    /// Host route registration failed before any engine attach.
    Composition(ruviform_plugin_host::HostError),
}

impl std::fmt::Display for ProductRoutingCompositionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RegistryRebuild(error) => write!(f, "plugin registry rebuild failed: {error}"),
            Self::Composition(error) => write!(f, "routing composition failed: {error}"),
        }
    }
}

impl std::error::Error for ProductRoutingCompositionError {}

/// Project operation a re-attach receipt describes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineReattachOperation {
    /// Initial application boot composition.
    Boot,
    /// `syn.project.new`.
    New,
    /// `syn.project.open`.
    Open,
    /// `syn.project.reload` through the open path.
    Reload,
    /// `syn.project.undo` runtime continuity orchestration.
    Undo,
    /// `syn.project.redo` runtime continuity orchestration.
    Redo,
}

/// Runtime re-attach outcome. Project operation success is represented
/// outside this receipt and must not be collapsed into this value.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineReattachOutcome {
    /// Engine and pairings installed, and catch-up publish succeeded.
    Attached,
    /// Engine and pairings installed, but catch-up publish did not
    /// reach publication.
    Degraded,
    /// No new engine or pairing was installed.
    NotAttached,
}

/// Registry rebuild outcome for one re-attach attempt.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineRegistryRebuildOutcome {
    /// Rebuild was not reached.
    NotAttempted,
    /// Rebuild succeeded with zero registered plugin routes.
    Empty,
    /// Rebuild succeeded with at least one registered plugin route.
    Rebuilt,
    /// Rebuild failed before composition.
    Failed,
}

/// Media-root availability evaluated for one re-attach attempt.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineMediaRootState {
    /// Media-root evaluation was not reached.
    NotEvaluated,
    /// The media root is absent or is an existing directory.
    Available,
    /// The media-root path exists as a non-directory or cannot be inspected.
    Unavailable,
}

/// Catch-up publish state for the project revision current at re-attach.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineRevisionPublishState {
    /// Publish was not reached because re-attach failed earlier.
    NotAttempted,
    /// The receipt records non-RT publication or later RT activation.
    Published,
    /// The project was presented to the fresh engine but no publish receipt
    /// resulted. A no-op cannot be assumed for a fresh engine.
    NotPublished,
    /// Prepare/publish failed with typed engine evidence.
    Failed,
}

/// Endpoint evidence for the generation current at receipt creation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineEndpointState {
    /// No engine is attached.
    Unavailable,
    /// No generation has published yet.
    NotPublished,
    /// A generation is published but RT activation has not been observed.
    PublishedInactive,
    /// The generation has been observed active by the RT side.
    Active,
}

/// Typed reason a re-attach is not fully attached.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineReattachFailureReason {
    /// The rebuildable registry policy failed.
    RegistryRebuildFailed,
    /// The new project media root is unavailable.
    MediaRootUnavailable,
    /// Host/engine composition failed before attach.
    CompositionFailed,
    /// The engine attached but the current project revision did not publish.
    InitialRevisionPublishFailed,
}

/// Installation state of one composition pairing.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEnginePairingState {
    /// The pairing is installed on the newly attached engine/host.
    Installed,
    /// The pairing is not installed.
    NotInstalled,
}

/// Selection verdict for saved plugin-state bytes at a fresh attach.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreSelection {
    /// Selection was not reached.
    NotAttempted,
    /// Selection does not apply to this operation/project shape.
    NotApplicable,
    /// One immutable manifest was selected.
    Selected,
    /// No immutable candidates were visible.
    NoCandidates,
    /// No visible manifest correlated with the opened revision/head.
    NoCorrelatedManifest,
    /// The visible candidate set was invalid, ambiguous, or unordered.
    InvalidOrAmbiguous,
    /// Store scanning or selection failed before a verdict could be proven.
    Failed,
}

/// Admission verdict before lifecycle execution.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreAdmission {
    /// Admission was not reached.
    NotAttempted,
    /// Admission does not apply because selection produced no manifest.
    NotApplicable,
    /// Restore plans were prepared under the production Standard policy.
    StandardPlanned,
    /// Manifest parsing/schema validation failed.
    ManifestInvalid,
    /// Store access failed while loading or planning the manifest.
    StoreFailed,
}

/// Lifecycle execution verdict for selected records.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreExecution {
    /// Execution was not reached.
    NotAttempted,
    /// No record required lifecycle execution.
    NotApplicable,
    /// Every executable record completed the lifecycle sequence with
    /// current parameter enumeration.
    Applied,
    /// At least one record applied, while another was skipped, degraded,
    /// unavailable, or failed.
    Partial,
    /// At least one record reached execution but none applied.
    Failed,
    /// Records executed but parameter enumeration evidence is degraded.
    Degraded,
}

/// Overall attach-time plugin-state restore verdict.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreVerdict {
    /// No saved state applied because the operation/project legitimately
    /// has no applicable saved manifest.
    NoOp,
    /// Saved state was selected but legitimately not applicable.
    Skipped,
    /// All executable captured records were applied with current parameter
    /// enumeration. This is not `Exact` or `BitExact` evidence.
    Restored,
    /// Some records applied or parameter enumeration degraded.
    Degraded,
    /// Saved state continuity failed; nothing may be represented as exact.
    Failed,
    /// Artifact, endpoint, or composition prerequisites are unavailable.
    Unavailable,
    /// No restore attempt was reached.
    NotAttempted,
}

/// Typed reason for a non-restored state-restore receipt.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreFailureReason {
    /// A new unsaved project has no saved-state target.
    NewProjectNoSavedState,
    /// Undo/redo target content is positively unsaved.
    UndoRedoTargetUnsaved,
    /// Undo/redo target content has no usable captured manifest.
    UndoRedoTargetNotCaptured,
    /// Undo/redo target manifest correlation is ambiguous.
    UndoRedoManifestAmbiguous,
    /// Undo/redo target manifest correlation cannot be proven.
    UndoRedoManifestUnknown,
    /// Provenance-selected manifest bytes or metadata failed validation.
    UndoRedoProvenanceInvalid,
    /// Endpoint/handle evidence did not prove runtime instance recreation.
    RecreationUnproven,
    /// Endpoint/handle evidence proved no runtime instance recreation.
    NoRecreation,
    /// The project has no processors.
    NoProjectProcessors,
    /// The project has no saved-state directory target.
    NoSavedStateTarget,
    /// No immutable manifest candidates exist.
    NoCandidates,
    /// No manifest correlates with the opened revision/head.
    NoCorrelatedManifest,
    /// Every processor has an authored preset ref restored by the
    /// pre-start connection path; legacy manifest hooks are not invoked.
    AuthoredPresetStateAttached,
    /// The selected manifest has no captured records that may be applied.
    NoRestorableRecords,
    /// Candidate validation, ambiguity, duplicate ordering, or missing total ordering.
    SelectionInvalid,
    /// Manifest parsing/schema validation failed.
    ManifestInvalid,
    /// Store scan/read/planning failed.
    StoreFailed,
    /// A referenced state blob is absent.
    BlobMissing,
    /// A referenced state blob failed integrity verification.
    BlobCorrupt,
    /// The registry has no plugin artifact route.
    ArtifactUnavailable,
    /// No active endpoint binding exists for the project.
    EndpointUnavailable,
    /// Endpoint generation or stable identity does not admit restore.
    BindingUnavailable,
    /// Lifecycle execution failed or left a plugin stopped.
    LifecycleFailed,
    /// At least one executable record applied while another did not.
    PartialRestore,
    /// Parameter enumeration was not current after restore.
    ParameterEnumerationDegraded,
    /// Endpoint/project coverage mismatch was observed while binding.
    CoverageMismatch,
    /// At least one applied record was captured below exact-eligible quality.
    CaptureQualityDegraded,
    /// Re-attach composition failed before restore could be considered.
    CompositionUnavailable,
}

/// Rollback evidence for lifecycle execution.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreRollback {
    /// No rollback was needed because no plugin mutation was attempted.
    NotNeeded,
    /// The product does not retain pre-restore plugin bytes and cannot
    /// roll back a partial mutation. Never read this as atomic success.
    Unavailable,
}

/// Atomicity evidence for lifecycle execution.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreAtomicity {
    /// No lifecycle mutation was attempted.
    NotApplicable,
    /// Multi-processor restore is not atomic and rollback is unavailable.
    NonAtomicRollbackUnavailable,
}

/// Parameter enumeration evidence after restore.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreParameterEnumeration {
    /// Enumeration was not reached.
    NotAttempted,
    /// The post-restore scan was current.
    Current,
    /// The scan was invalidated by the control surface.
    Invalidated,
    /// The plugin/control surface does not support enumeration evidence.
    Unsupported,
    /// Enumeration state is unknown.
    Unknown,
    /// Re-enumeration failed before typed status was available.
    Failed,
}

/// Lifecycle stage at which restore execution stopped.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreLifecycleStage {
    /// Lifecycle execution was not attempted.
    NotAttempted,
    /// `stop_processing` failed.
    StopProcessing,
    /// `deactivate` failed.
    Deactivate,
    /// State byte restore failed.
    RestoreState,
    /// Parameter draining failed.
    DrainParameters,
    /// Parameter re-enumeration failed.
    ReenumerateParameters,
    /// `activate` failed.
    Activate,
    /// `start_processing` failed.
    StartProcessing,
    /// The ordered sequence completed.
    Completed,
}

/// Outcome for one planned manifest record.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreRecordOutcome {
    /// Verified bytes completed restore lifecycle execution.
    Applied,
    /// Admission/planning supplied a typed pre-execution outcome.
    PreExecutionSkipped,
    /// No active endpoint existed for the processor.
    EndpointUnavailable,
    /// Lifecycle execution failed.
    Failed,
}

/// Exact endpoint admission rejection observed before lifecycle mutation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreEndpointRejection {
    /// The endpoint list supplied to execution had no entry for the processor.
    EndpointAbsent,
    /// The control surface belongs to a different generation.
    ControlGenerationMismatch,
}

/// Additive exact cause evidence for a non-restored or degraded receipt.
/// Rows preserve measured per-record causes; a top-level reason never
/// replaces this stream.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProjectEngineStateRestoreFailureCause {
    /// Project-side admission/planning rejected the record.
    PreExecution {
        /// Semantic processor.
        processor_id: ProcessorId,
        /// Exact typed pre-execution outcome.
        outcome: synvelis_project::PluginStateRestoreOutcome,
    },
    /// Endpoint admission rejected the record before lifecycle mutation.
    EndpointRejected {
        /// Semantic processor.
        processor_id: ProcessorId,
        /// Exact endpoint admission rejection.
        rejection: ProjectEngineStateRestoreEndpointRejection,
    },
    /// Lifecycle execution stopped at a typed stage.
    LifecycleFailed {
        /// Semantic processor.
        processor_id: ProcessorId,
        /// Stage at which execution stopped.
        stage: ProjectEngineStateRestoreLifecycleStage,
    },
    /// Bytes applied but post-restore enumeration was not current.
    ParameterEnumerationDegraded {
        /// Semantic processor.
        processor_id: ProcessorId,
        /// Measured enumeration state.
        status: ProjectEngineStateRestoreParameterEnumeration,
    },
    /// Bytes applied from a capture below exact-eligible quality.
    CaptureQualityDegraded {
        /// Semantic processor.
        processor_id: ProcessorId,
        /// Achieved capture quality persisted with the record.
        quality: synvelis_project::StateCaptureQuality,
    },
    /// Endpoint/project coverage mismatch observed while binding.
    CoverageMismatch {
        /// Exact measured coverage issue.
        issue: PluginStateCoverageIssue,
    },
    /// A live project processor has no manifest state coverage.
    MissingLiveState {
        /// Semantic processor missing from the selected manifest.
        processor_id: ProcessorId,
    },
}

/// Honest per-record execution receipt. `Applied` means byte application
/// lifecycle completed, not exactness, RT activation, or `BitExact`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ProjectEngineStateRestoreRecordReceipt {
    /// Semantic processor.
    pub processor_id: ProcessorId,
    /// Record-level outcome.
    pub outcome: ProjectEngineStateRestoreRecordOutcome,
    /// Lifecycle stop/completion stage.
    pub lifecycle_stage: ProjectEngineStateRestoreLifecycleStage,
    /// Post-restore parameter enumeration evidence.
    pub parameter_enumeration: ProjectEngineStateRestoreParameterEnumeration,
    /// Pre-execution typed outcome when planning skipped the record.
    pub pre_execution: Option<synvelis_project::PluginStateRestoreOutcome>,
    /// Endpoint admission rejection when one was observed before lifecycle mutation.
    pub endpoint_rejection: Option<ProjectEngineStateRestoreEndpointRejection>,
    /// Achieved capture quality persisted with the record. `None` means
    /// no captured-byte quality exists; it never means exact quality.
    pub capture_quality: Option<synvelis_project::StateCaptureQuality>,
    /// Whether rollback evidence exists.
    pub rollback: ProjectEngineStateRestoreRollback,
    /// Number of parameter notices drained after byte restore.
    pub parameter_notice_count: usize,
}

/// Additive attach-time plugin-state restore receipt. This receipt is
/// internal/headless evidence only: it is not a stable wire/API shape,
/// and it never means capture quality, exactness, RT activation, render
/// reproducibility, or `BitExact`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ProjectEngineStateRestoreReceipt {
    /// Operation that triggered the fresh attach.
    pub operation: ProjectEngineReattachOperation,
    /// Overall verdict.
    pub verdict: ProjectEngineStateRestoreVerdict,
    /// Manifest selection verdict.
    pub selection: ProjectEngineStateRestoreSelection,
    /// Admission/planning verdict.
    pub admission: ProjectEngineStateRestoreAdmission,
    /// Lifecycle execution verdict.
    pub execution: ProjectEngineStateRestoreExecution,
    /// Atomicity/rollback reality.
    pub atomicity: ProjectEngineStateRestoreAtomicity,
    /// Selected immutable manifest object name.
    pub manifest_name: Option<String>,
    /// Selected manifest content digest.
    pub manifest_digest: Option<ContentDigest>,
    /// Selected ordering key when present.
    pub ordering_key: Option<u64>,
    /// Active generation used for execution.
    pub generation: Option<u64>,
    /// Per-record execution receipts.
    pub records: Vec<ProjectEngineStateRestoreRecordReceipt>,
    /// Live project processors absent from the selected manifest.
    pub missing_states: Vec<ProcessorId>,
    /// Coverage mismatches observed while binding endpoints.
    pub coverage_issue_count: usize,
    /// Measured coverage mismatch stream.
    pub coverage_issues: Vec<PluginStateCoverageIssue>,
    /// Typed non-restored reason.
    pub failure_reason: Option<ProjectEngineStateRestoreFailureReason>,
    /// Additive exact cause summary derived from measured records.
    pub failure_causes: Vec<ProjectEngineStateRestoreFailureCause>,
}

impl ProjectEngineStateRestoreReceipt {
    /// Receipt for a restore that composition never reached.
    #[must_use]
    pub fn not_attempted(operation: ProjectEngineReattachOperation) -> Self {
        Self {
            operation,
            verdict: ProjectEngineStateRestoreVerdict::NotAttempted,
            selection: ProjectEngineStateRestoreSelection::NotAttempted,
            admission: ProjectEngineStateRestoreAdmission::NotAttempted,
            execution: ProjectEngineStateRestoreExecution::NotAttempted,
            atomicity: ProjectEngineStateRestoreAtomicity::NotApplicable,
            manifest_name: None,
            manifest_digest: None,
            ordering_key: None,
            generation: None,
            records: Vec::new(),
            missing_states: Vec::new(),
            coverage_issue_count: 0,
            coverage_issues: Vec::new(),
            failure_reason: Some(ProjectEngineStateRestoreFailureReason::CompositionUnavailable),
            failure_causes: Vec::new(),
        }
    }
}

/// Additive project-switch re-attach receipt. It records wiring facts
/// only: capture composition readiness never means state capture,
/// restore, save quality, `Exact`, or `BitExact` success.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ProjectEngineReattachReceipt {
    /// Operation that triggered the re-attach.
    pub operation: ProjectEngineReattachOperation,
    /// Runtime re-attach outcome.
    pub outcome: ProjectEngineReattachOutcome,
    /// Registry rebuild outcome.
    pub registry_rebuild: ProjectEngineRegistryRebuildOutcome,
    /// Media-root availability. Paths are deliberately absent.
    pub media_root: ProjectEngineMediaRootState,
    /// Whether the new routing engine is attached to the new session.
    pub engine_attached: bool,
    /// Catch-up publish state for the current project revision.
    pub revision_publish: ProjectEngineRevisionPublishState,
    /// Published/active generation when one exists.
    pub generation: Option<u64>,
    /// Endpoint state for the current generation.
    pub endpoint_state: ProjectEngineEndpointState,
    /// Number of plugin-state endpoints vended for that generation.
    pub endpoint_count: usize,
    /// Whether the composition-owned report drain pairing is installed.
    pub report_drain: ProjectEnginePairingState,
    /// Whether capture composition over the same host is installed.
    pub capture_composition: ProjectEnginePairingState,
    /// Whether the same-instance editor host pairing is installed.
    pub plugin_editor_host: ProjectEnginePairingState,
    /// Typed failure reason when not fully attached.
    pub failure_reason: Option<ProjectEngineReattachFailureReason>,
    /// Attach-time plugin-state restore evidence. This is additive and
    /// independent from endpoint rebind/catch-up publish success.
    pub state_restore: ProjectEngineStateRestoreReceipt,
}

impl ProjectEngineReattachReceipt {
    fn failed(
        app: &SynvelisApp,
        operation: ProjectEngineReattachOperation,
        registry_rebuild: ProjectEngineRegistryRebuildOutcome,
        media_root: ProjectEngineMediaRootState,
        failure_reason: ProjectEngineReattachFailureReason,
    ) -> Self {
        Self {
            operation,
            outcome: ProjectEngineReattachOutcome::NotAttached,
            registry_rebuild,
            media_root,
            engine_attached: false,
            revision_publish: ProjectEngineRevisionPublishState::NotAttempted,
            generation: None,
            endpoint_state: ProjectEngineEndpointState::Unavailable,
            endpoint_count: 0,
            report_drain: pairing_state(app.control_report_drain.is_some()),
            capture_composition: pairing_state(app.plugin_state_capture.is_some()),
            plugin_editor_host: pairing_state(app.composition_plugin_editor_host_installed()),
            failure_reason: Some(failure_reason),
            state_restore: ProjectEngineStateRestoreReceipt::not_attempted(operation),
        }
    }
}

/// Host handle identity evidence for one plugin-state endpoint. The
/// slot/generation pair is evidence only; it never identifies the semantic
/// plugin or proves state exactness by itself.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ProjectUndoRedoEndpointIdentity {
    /// Host handle slot.
    pub handle_slot: u32,
    /// Host handle generation.
    pub handle_generation: u16,
}

/// Endpoint transition observed for one semantic processor across undo/redo.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ProjectUndoRedoEndpointTransition {
    /// Semantic processor.
    pub processor_id: ProcessorId,
    /// Endpoint identity before the content operation, when one was published.
    pub before: Option<ProjectUndoRedoEndpointIdentity>,
    /// Endpoint identity after engine revision publication, when one exists.
    pub after: Option<ProjectUndoRedoEndpointIdentity>,
}

/// Runtime recreation evidence classification for undo/redo. Generation
/// advancement alone is deliberately not recreation evidence.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProjectUndoRedoRecreationEvidence {
    /// At least one target processor gained a new endpoint/handle or re-entered
    /// the live project through the undo/redo content transition.
    RecreationObserved,
    /// Every target processor kept the same endpoint handle identity.
    NoRecreationObserved,
    /// Endpoint evidence required for the decision is absent or incomplete.
    Unproven {
        /// Human-readable evidence boundary.
        detail: String,
    },
}

/// Point-in-time runtime evidence used by the undo/redo orchestration.
#[derive(Clone)]
pub(crate) struct UndoRedoRuntimeObservation {
    /// Live project processor set.
    pub(crate) project_processors: Vec<ProcessorId>,
    /// Published/active routing generation used for endpoint evidence.
    pub(crate) generation: Option<u64>,
    /// Endpoint identity by semantic processor.
    pub(crate) endpoints: BTreeMap<ProcessorId, ProjectUndoRedoEndpointIdentity>,
}

/// Additive undo/redo runtime continuity receipt. This is internal/headless
/// evidence only: it is not a stable wire/API shape and never means capture
/// exactness, RT activation, atomic rollback, or `BitExact`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ProjectUndoRedoStateRestoreReceipt {
    /// Undo/redo event kind.
    pub operation: ProjectEngineReattachOperation,
    /// Live revision before the content operation.
    pub before_revision: ProjectRevision,
    /// Live revision after the content operation and engine notification.
    pub after_revision: ProjectRevision,
    /// Project content outcome. Runtime restoration never rolls this back.
    pub content_outcome: &'static str,
    /// Runtime generation before the operation when endpoint evidence existed.
    pub before_generation: Option<u64>,
    /// Runtime generation after engine publication when endpoint evidence exists.
    pub after_generation: Option<u64>,
    /// Recreation classification derived from project/endpoint/handle evidence.
    pub recreation: ProjectUndoRedoRecreationEvidence,
    /// Measured endpoint transitions for target processors.
    pub endpoint_transitions: Vec<ProjectUndoRedoEndpointTransition>,
    /// Lifecycle-neutral restore evidence. Per-record execution and typed
    /// failure causes remain in this nested receipt.
    pub state_restore: ProjectEngineStateRestoreReceipt,
}

fn endpoint_identity(endpoint: PluginStateEndpoint) -> ProjectUndoRedoEndpointIdentity {
    ProjectUndoRedoEndpointIdentity {
        handle_slot: endpoint.handle.slot(),
        handle_generation: endpoint.handle.generation(),
    }
}

/// Captures endpoint/handle evidence before or after an undo/redo content
/// operation. This is control-plane evidence only; it does not claim OS audio
/// driver quiescence.
pub(crate) fn observe_undo_redo_runtime(app: &SynvelisApp) -> UndoRedoRuntimeObservation {
    let project_processors = app
        .workspace
        .session()
        .project()
        .routing
        .processors
        .keys()
        .copied()
        .collect();
    let generation = app.routing_engine.as_ref().and_then(|engine| {
        let receipt = engine.receipt()?;
        let (RoutingActivationState::Published { generation, .. }
        | RoutingActivationState::Active { generation, .. }) = receipt.state
        else {
            return None;
        };
        Some(generation)
    });
    let endpoints = app
        .routing_engine
        .as_ref()
        .and_then(|engine| generation.map(|generation| engine.plugin_state_handles(generation)))
        .unwrap_or_default()
        .into_iter()
        .map(|endpoint| (endpoint.processor, endpoint_identity(endpoint)))
        .collect();
    UndoRedoRuntimeObservation {
        project_processors,
        generation,
        endpoints,
    }
}

fn undo_redo_endpoint_transitions(
    before: &UndoRedoRuntimeObservation,
    after: &UndoRedoRuntimeObservation,
) -> Vec<ProjectUndoRedoEndpointTransition> {
    after
        .project_processors
        .iter()
        .copied()
        .map(|processor_id| ProjectUndoRedoEndpointTransition {
            processor_id,
            before: before.endpoints.get(&processor_id).copied(),
            after: after.endpoints.get(&processor_id).copied(),
        })
        .collect()
}

fn classify_undo_redo_recreation(
    before: &UndoRedoRuntimeObservation,
    transitions: &[ProjectUndoRedoEndpointTransition],
) -> ProjectUndoRedoRecreationEvidence {
    if transitions.is_empty() {
        return ProjectUndoRedoRecreationEvidence::NoRecreationObserved;
    }
    if transitions
        .iter()
        .any(|transition| transition.after.is_none())
    {
        return ProjectUndoRedoRecreationEvidence::Unproven {
            detail: "target processor has no post-operation endpoint".to_string(),
        };
    }
    let recreated = transitions.iter().any(|transition| {
        !before.project_processors.contains(&transition.processor_id)
            || transition.before.is_none()
            || transition.before != transition.after
    });
    if recreated {
        ProjectUndoRedoRecreationEvidence::RecreationObserved
    } else {
        ProjectUndoRedoRecreationEvidence::NoRecreationObserved
    }
}

trait PublishedPluginStateEndpoints {
    fn active_plugin_state_endpoints(&self) -> Option<(u64, Vec<PluginStateEndpoint>)>;
    fn attach_plugin_state_endpoints(&self) -> Option<(u64, Vec<PluginStateEndpoint>)>;
    fn control_generation(&self) -> Option<u64>;
    fn reenumerate_parameters(
        &self,
        project: &Project,
        processor: ProcessorId,
    ) -> Option<Result<ParameterEnumerationStatus, HostError>>;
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

    fn attach_plugin_state_endpoints(&self) -> Option<(u64, Vec<PluginStateEndpoint>)> {
        let receipt = self.receipt()?;
        let (RoutingActivationState::Published { generation, .. }
        | RoutingActivationState::Active { generation, .. }) = receipt.state
        else {
            return None;
        };
        Some((generation, self.plugin_state_handles(generation)))
    }

    fn control_generation(&self) -> Option<u64> {
        SessionRoutingEngine::control_generation(self)
    }

    fn reenumerate_parameters(
        &self,
        project: &Project,
        processor: ProcessorId,
    ) -> Option<Result<ParameterEnumerationStatus, HostError>> {
        self.with_control_dispatch(|dispatch| dispatch.reenumerate_parameters(project, processor))
    }
}

/// Coverage mismatch observed while binding one active generation for
/// plugin-state capture. These are wiring facts, not capture successes.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginStateCoverageIssue {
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
    /// Endpoints vended for `generation`.
    pub(crate) endpoints: Vec<PluginStateEndpoint>,
}

/// Production capture composition over the same host and routing control
/// generation that the app attached. Never a parallel host.
pub(crate) struct PluginStateCaptureComposition {
    host: Rc<RefCell<PluginHost>>,
    endpoints: Rc<dyn PublishedPluginStateEndpoints>,
    geometry: EngineConfig,
    certified_ranges: CertifiedRangeActivations,
    restore_coverage_extra_processors: Vec<ProcessorId>,
    /// Exact already-registered L1 routes for isolated preset candidates.
    /// No preset file or caller-supplied executable can add to this map.
    preset_candidate_routes: BTreeMap<String, OutOfProcessSpec>,
}

type RestoreLifecycleResult<T> = Result<T, (ProjectEngineStateRestoreLifecycleStage, HostError)>;

impl PluginStateCaptureComposition {
    fn new<B: SessionRoutingBackend + ProbeTracePort + 'static>(
        host: Rc<RefCell<PluginHost>>,
        engine: SessionRoutingEngine<B>,
        geometry: EngineConfig,
        certified_ranges: CertifiedRangeActivations,
    ) -> Self {
        Self {
            host,
            endpoints: Rc::new(engine),
            geometry,
            certified_ranges,
            restore_coverage_extra_processors: Vec::new(),
            preset_candidate_routes: BTreeMap::new(),
        }
    }

    fn arm_restore_coverage_extra_processors(&mut self, processors: Vec<ProcessorId>) {
        self.restore_coverage_extra_processors = processors;
    }

    /// Builds a fresh generation-scoped port for `project`, or `None` when
    /// no active routing generation exists.
    pub(crate) fn bind_for_project(&self, project: &Project) -> Option<PluginStateCaptureBinding> {
        let (generation, endpoints) = self.endpoints.active_plugin_state_endpoints()?;
        Some(self.bind_with_endpoints(project, generation, endpoints))
    }

    /// Non-RT only. The manual pump cannot add work while the owner is
    /// here. Sending a synchronous command before the last L1 reply
    /// can reject that completion or time out the command channel.
    /// Counters can only veto a read. They never qualify the result.
    pub(crate) fn wait_for_audio_completion(&self, endpoint: PluginStateEndpoint) -> bool {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(5);
        while self
            .host
            .borrow()
            .audio_counters(endpoint.handle)
            .is_some_and(|audio| audio.completed_blocks != audio.submitted_blocks)
        {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    /// Returns an already-registered route, forced to a separate child.
    pub(crate) fn preset_candidate_route(&self, descriptor: &str) -> Option<OutOfProcessSpec> {
        self.preset_candidate_routes
            .get(descriptor)
            .map(dedicated_preset_route)
    }

    /// Same composition-owned host; for the transaction's final readback
    /// after the engine holds exclusive control, never another host.
    pub(crate) fn preset_host(&self) -> Rc<RefCell<PluginHost>> {
        Rc::clone(&self.host)
    }

    fn preset_endpoint_is_active(&self, generation: u64, endpoint: PluginStateEndpoint) -> bool {
        self.endpoints
            .active_plugin_state_endpoints()
            .is_some_and(|(current, endpoints)| {
                current == generation
                    && endpoints.iter().any(|live| {
                        live.processor == endpoint.processor && live.handle == endpoint.handle
                    })
            })
    }

    /// Reads the current state without stopping processing or mutating
    /// any plugin. The caller must already hold a stable non-RT boundary.
    pub(crate) fn preset_target_lifecycle(
        &self,
        generation: u64,
        endpoint: PluginStateEndpoint,
    ) -> Result<LifecycleState, HostError> {
        if !self.preset_endpoint_is_active(generation, endpoint) {
            return Err(HostError::InvalidHandle);
        }
        self.host
            .borrow()
            .lifecycle_state(endpoint.handle)
            .ok_or(HostError::InvalidHandle)
    }

    /// Reads the existing authoritative parameter snapshot, never
    /// reenumerating or changing a live instance during preparation.
    pub(crate) fn preset_target_parameters(
        &self,
        generation: u64,
        endpoint: PluginStateEndpoint,
    ) -> Result<ParameterEnumerationStatus, HostError> {
        if !self.preset_endpoint_is_active(generation, endpoint) {
            return Err(HostError::InvalidHandle);
        }
        match self
            .host
            .borrow_mut()
            .execute(HostCommand::GetParameterSnapshot {
                handle: endpoint.handle,
            })? {
            HostReply::ParameterSnapshot { status } => Ok(status),
            _ => Err(HostError::PluginFailed),
        }
    }

    /// Reads provenance for an exact endpoint of the still-active generation.
    /// This queries an already hosted instance and never creates one.
    pub(crate) fn preset_target_provenance(
        &self,
        generation: u64,
        endpoint: PluginStateEndpoint,
    ) -> Result<Box<PluginProvenance>, HostError> {
        if !self.preset_endpoint_is_active(generation, endpoint) {
            return Err(HostError::InvalidHandle);
        }
        let HostReply::Provenance { provenance } =
            self.host
                .borrow_mut()
                .execute(HostCommand::QueryProvenance {
                    handle: endpoint.handle,
                })?
        else {
            return Err(HostError::PluginFailed);
        };
        Ok(provenance)
    }

    /// Builds a fresh generation-scoped port for attach-time restore.
    /// Unlike save capture, this accepts a published-but-not-yet-RT-active
    /// generation: endpoint existence is routing evidence, while RT
    /// activation remains separately reported by the re-attach receipt.
    pub(crate) fn bind_for_restore(&self, project: &Project) -> Option<PluginStateCaptureBinding> {
        let (generation, endpoints) = self.endpoints.attach_plugin_state_endpoints()?;
        Some(self.bind_with_endpoints(project, generation, endpoints))
    }

    fn bind_with_endpoints(
        &self,
        project: &Project,
        generation: u64,
        endpoints: Vec<PluginStateEndpoint>,
    ) -> PluginStateCaptureBinding {
        let mut endpoints = endpoints;
        if !self.restore_coverage_extra_processors.is_empty()
            && let Some(template) = endpoints.first().copied()
        {
            for processor in &self.restore_coverage_extra_processors {
                if !endpoints
                    .iter()
                    .any(|endpoint| endpoint.processor == *processor)
                {
                    endpoints.push(PluginStateEndpoint {
                        processor: *processor,
                        handle: template.handle,
                    });
                }
            }
        }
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

        PluginStateCaptureBinding {
            port,
            generation,
            coverage_issues,
            endpoints,
        }
    }

    /// Executes one lifecycle-neutral restore plan against the active
    /// endpoints. This method owns the non-RT lifecycle sequence:
    /// stop, deactivate, byte restore, parameter notice drain,
    /// control-surface re-enumeration, activate, and start. It never
    /// calls the compatibility direct-port restore seam and never claims
    /// atomicity: once a plugin has been stopped, a later failure leaves
    /// typed stopped/partial evidence rather than fabricating rollback.
    pub(crate) fn execute_restore_plan(
        &self,
        project: &Project,
        generation: u64,
        endpoints: &[PluginStateEndpoint],
        plan: &synvelis_project::plugin_state::PluginStateRestorePlan,
    ) -> Vec<ProjectEngineStateRestoreRecordReceipt> {
        plan.records
            .iter()
            .map(|record| self.execute_restore_record(project, generation, endpoints, record))
            .collect()
    }

    fn stop_apply_and_drain(
        &self,
        handle: PluginHandle,
        state_bytes: Vec<u8>,
    ) -> RestoreLifecycleResult<usize> {
        let mut host = self.host.borrow_mut();
        host.execute(HostCommand::StopProcessing { handle })
            .map_err(|error| {
                (
                    ProjectEngineStateRestoreLifecycleStage::StopProcessing,
                    error,
                )
            })?;
        host.execute(HostCommand::Deactivate { handle })
            .map_err(|error| (ProjectEngineStateRestoreLifecycleStage::Deactivate, error))?;
        host.execute(HostCommand::RestoreState {
            handle,
            bytes: state_bytes,
        })
        .map_err(|error| (ProjectEngineStateRestoreLifecycleStage::RestoreState, error))?;
        let mut notices = Vec::new();
        match host.drain_param_notices(handle, &mut notices) {
            Ok(ReportDrain::Drained) => Ok(notices.len()),
            Ok(_) => Err((
                ProjectEngineStateRestoreLifecycleStage::DrainParameters,
                HostError::Unsupported,
            )),
            Err(error) => Err((
                ProjectEngineStateRestoreLifecycleStage::DrainParameters,
                error,
            )),
        }
    }

    fn reenumerate_after_restore(
        &self,
        project: &Project,
        processor: ProcessorId,
    ) -> RestoreLifecycleResult<ProjectEngineStateRestoreParameterEnumeration> {
        let status = match self.endpoints.reenumerate_parameters(project, processor) {
            Some(Ok(status)) => status,
            Some(Err(HostError::Unsupported)) => ParameterEnumerationStatus::Unsupported,
            Some(Err(error)) => {
                return Err((
                    ProjectEngineStateRestoreLifecycleStage::ReenumerateParameters,
                    error,
                ));
            }
            None => {
                return Err((
                    ProjectEngineStateRestoreLifecycleStage::ReenumerateParameters,
                    HostError::InvalidHandle,
                ));
            }
        };
        Ok(match status {
            ParameterEnumerationStatus::Current(_) => {
                ProjectEngineStateRestoreParameterEnumeration::Current
            }
            ParameterEnumerationStatus::Invalidated { .. } => {
                ProjectEngineStateRestoreParameterEnumeration::Invalidated
            }
            ParameterEnumerationStatus::Unsupported => {
                ProjectEngineStateRestoreParameterEnumeration::Unsupported
            }
            ParameterEnumerationStatus::Unknown => {
                ProjectEngineStateRestoreParameterEnumeration::Unknown
            }
            _ => ProjectEngineStateRestoreParameterEnumeration::Unknown,
        })
    }

    fn reactivate_after_restore(
        &self,
        generation: u64,
        endpoint: PluginStateEndpoint,
        project: &Project,
        config: ProcessConfig,
    ) -> RestoreLifecycleResult<()> {
        if self.restore_process_config(generation, endpoint, project) != Some(config) {
            return Err((
                ProjectEngineStateRestoreLifecycleStage::Activate,
                HostError::InvalidHandle,
            ));
        }
        let handle = endpoint.handle;
        let mut host = self.host.borrow_mut();
        host.execute(HostCommand::Activate { handle, config })
            .map_err(|error| (ProjectEngineStateRestoreLifecycleStage::Activate, error))?;
        host.execute(HostCommand::StartProcessing { handle })
            .map_err(|error| {
                (
                    ProjectEngineStateRestoreLifecycleStage::StartProcessing,
                    error,
                )
            })
            .map(|_| ())
    }

    fn restore_process_config(
        &self,
        generation: u64,
        endpoint: PluginStateEndpoint,
        project: &Project,
    ) -> Option<ProcessConfig> {
        restored_config(
            &self.certified_ranges,
            &mut self.host.borrow_mut(),
            self.geometry,
            generation,
            endpoint,
            project,
        )
        .ok()
    }

    fn execute_restore_record(
        &self,
        project: &Project,
        generation: u64,
        endpoints: &[PluginStateEndpoint],
        record: &synvelis_project::plugin_state::PluginStateRestorePlanRecord,
    ) -> ProjectEngineStateRestoreRecordReceipt {
        use synvelis_project::plugin_state::PluginStateRestorePlanAction;

        let not_attempted =
            |outcome, pre_execution, endpoint_rejection| ProjectEngineStateRestoreRecordReceipt {
                processor_id: record.processor_id,
                outcome,
                lifecycle_stage: ProjectEngineStateRestoreLifecycleStage::NotAttempted,
                parameter_enumeration: ProjectEngineStateRestoreParameterEnumeration::NotAttempted,
                pre_execution,
                endpoint_rejection,
                capture_quality: record.capture_quality,
                rollback: ProjectEngineStateRestoreRollback::NotNeeded,
                parameter_notice_count: 0,
            };
        let state_bytes = match &record.action {
            PluginStateRestorePlanAction::Skip { outcome } => {
                return not_attempted(
                    ProjectEngineStateRestoreRecordOutcome::PreExecutionSkipped,
                    Some(outcome.clone()),
                    None,
                );
            }
            PluginStateRestorePlanAction::Apply { bytes } => bytes.clone(),
        };
        let Some(endpoint) = endpoints
            .iter()
            .copied()
            .find(|endpoint| endpoint.processor == record.processor_id)
        else {
            return not_attempted(
                ProjectEngineStateRestoreRecordOutcome::EndpointUnavailable,
                None,
                Some(ProjectEngineStateRestoreEndpointRejection::EndpointAbsent),
            );
        };
        if self.endpoints.control_generation() != Some(generation) {
            return not_attempted(
                ProjectEngineStateRestoreRecordOutcome::EndpointUnavailable,
                None,
                Some(ProjectEngineStateRestoreEndpointRejection::ControlGenerationMismatch),
            );
        }
        let Some(config) = self.restore_process_config(generation, endpoint, project) else {
            return not_attempted(ProjectEngineStateRestoreRecordOutcome::Failed, None, None);
        };

        let handle = endpoint.handle;
        let execution =
            self.stop_apply_and_drain(handle, state_bytes)
                .and_then(|parameter_notice_count| {
                    self.reenumerate_after_restore(project, endpoint.processor)
                        .and_then(|parameter_enumeration| {
                            self.reactivate_after_restore(generation, endpoint, project, config)
                                .map(|()| (parameter_notice_count, parameter_enumeration))
                        })
                });

        match execution {
            Ok((parameter_notice_count, parameter_enumeration)) => {
                ProjectEngineStateRestoreRecordReceipt {
                    processor_id: record.processor_id,
                    outcome: ProjectEngineStateRestoreRecordOutcome::Applied,
                    lifecycle_stage: ProjectEngineStateRestoreLifecycleStage::Completed,
                    parameter_enumeration,
                    pre_execution: None,
                    endpoint_rejection: None,
                    capture_quality: record.capture_quality,
                    rollback: ProjectEngineStateRestoreRollback::Unavailable,
                    parameter_notice_count,
                }
            }
            Err((failure_stage, _error)) => ProjectEngineStateRestoreRecordReceipt {
                processor_id: record.processor_id,
                outcome: ProjectEngineStateRestoreRecordOutcome::Failed,
                lifecycle_stage: failure_stage,
                parameter_enumeration: if matches!(
                    failure_stage,
                    ProjectEngineStateRestoreLifecycleStage::ReenumerateParameters
                        | ProjectEngineStateRestoreLifecycleStage::Activate
                        | ProjectEngineStateRestoreLifecycleStage::StartProcessing
                ) {
                    ProjectEngineStateRestoreParameterEnumeration::Failed
                } else {
                    ProjectEngineStateRestoreParameterEnumeration::NotAttempted
                },
                pre_execution: None,
                endpoint_rejection: None,
                capture_quality: record.capture_quality,
                rollback: if matches!(
                    failure_stage,
                    ProjectEngineStateRestoreLifecycleStage::StopProcessing
                ) {
                    ProjectEngineStateRestoreRollback::NotNeeded
                } else {
                    ProjectEngineStateRestoreRollback::Unavailable
                },
                parameter_notice_count: 0,
            },
        }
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
    compose_split_routing_engine_with_plugins(
        app,
        config,
        ProductPluginComposition::in_process(plugins),
    )
}

/// Attach split ownership with the same explicit L1 routes, host snapshots
/// and process-boundary declarations as the unsplit product composition.
///
/// # Errors
/// Returns the host registration error before replacing the attachment.
pub fn compose_split_routing_engine_with_plugins(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    plugins: ProductPluginComposition,
) -> Result<SessionRoutingSplit, HostError> {
    let processors =
        processors_for_routes(plugins.plugins, plugins.out_of_process, plugins.boundaries)?;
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

/// Production composition for a mixed L0/L1 registry plus explicit
/// live MIDI input subscriptions (TIM-02, synvelis#126) — the form the
/// virtual-first OS-endpoint acceptance case requires: a real ABI
/// instrument hosted out-of-process (L1) with a caller-supplied live
/// input subscription wired onto its semantic processor. Subscription
/// `InputConfig`s are projected onto [`PluginHostProcessors`] before
/// the first attach and the app-side owner receives the
/// generation-scoped registry clone and backend ownership, exactly as
/// [`compose_routing_engine_with_live_inputs`] does for the in-process
/// form. The composition root neither enumerates nor opens OS ports.
///
/// # Errors
///
/// [`HostError`] from `PluginHost::register_out_of_process`.
pub fn compose_routing_engine_with_out_of_process_and_live_inputs(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    plugins: Vec<ProductPlugin>,
    out_of_process: Vec<ProductOutOfProcessPlugin>,
    live_inputs: LiveMidiInputSubscriptions,
) -> Result<SessionRoutingEngine, HostError> {
    let processors = processors_for_routes(plugins, out_of_process, Vec::new())?;
    Ok(finish_composition_with_live_inputs(
        app,
        config,
        processors,
        live_inputs,
    ))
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
    fn instance_lifecycle_reader(
        &self,
        instance: PluginHandle,
    ) -> Option<Box<dyn Fn() -> LifecycleState>> {
        // The reader is an owned per-mint snapshot, not a retained borrow
        // of the host or a destructive read of its notification queue.
        L1EditorOps::new(&mut self.host.borrow_mut(), self.instance)
            .instance_lifecycle_reader(instance)
    }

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
        // Float is an unowned L1 window. Validate the logical slot lease,
        // but never transmit its native parent as a floating owner.
        let parent = if mode == AttachMode::Floating {
            ruviform_plugin_core::ParentLease::new(0, 0)
        } else {
            parent
        };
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
        HostError::InvalidHandle | HostError::Failed | HostError::CommandTimeout => {
            EditorOpError::HostLost
        }
        HostError::WindowLost => EditorOpError::WindowLost,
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
pub struct StatefulRoutingComposition(
    ObservedRoutingComposition,
    EngineConfig,
    CertifiedRangeActivations,
);

fn restored_config(
    ranges: &CertifiedRangeActivations,
    host: &mut PluginHost,
    geometry: EngineConfig,
    generation: u64,
    endpoint: PluginStateEndpoint,
    project: &Project,
) -> Result<ProcessConfig, HostError> {
    let plugin = project
        .routing
        .processors
        .get(&endpoint.processor)
        .and_then(|p| match &p.binding {
            ProcessorBinding::Resolved(r) => Some(r),
            ProcessorBinding::Unresolved { .. } => None,
        });
    if let Some(config) = ranges
        .recheck(
            generation,
            endpoint.processor,
            endpoint.handle,
            plugin,
            host,
        )
        .map_err(|_| HostError::InvalidHandle)?
    {
        return Ok(config);
    }
    let rate = SampleRate::new(geometry.sample_rate).map_err(|_| HostError::InvalidValue)?;
    let frames = u32::try_from(geometry.block_frames).map_err(|_| HostError::InvalidValue)?;
    ProcessConfig::new(rate, 1, frames).map_err(|_| HostError::InvalidValue)
}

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
        let config = restored_config(
            &self.2,
            &mut self.observer().host.borrow_mut(),
            self.1,
            generation,
            endpoint,
            project,
        )?;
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
        if restored_config(&self.2, &mut host, self.1, generation, endpoint, project)? != config {
            return Err(HostError::InvalidHandle);
        }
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
    let failure_observer = PluginHostFailureObserver::new(processors.host.host());
    let report_drain = processors.host.report_drain();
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
    .map(|observed| {
        StatefulRoutingComposition(observed, geometry, CertifiedRangeActivations::default())
    })
}

/// Composes a real L1 host with processor-scoped, measured physical ranges.
/// Unregistered processors retain their existing geometry. Scope/ABI/build
/// mismatches refuse the registered connection, including on reactivation.
/// Registration does not grant consent or promote timing precision.
///
/// # Errors
/// Returns a host route error or rejects duplicate processor registrations.
pub fn compose_routing_engine_with_certified_process_ranges(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    plugins: Vec<ProductPlugin>,
    out_of_process: Vec<ProductOutOfProcessPlugin>,
    ranges: Vec<(ProcessorId, BoundaryDeclaration, CertifiedProcessRange)>,
) -> Result<StatefulRoutingComposition, HostError> {
    let mut processors = processors_for_routes(plugins, out_of_process, Vec::new())?;
    let mut seen = std::collections::BTreeSet::new();
    for (id, declaration, range) in ranges {
        if !seen.insert(id) {
            return Err(HostError::InvalidValue);
        }
        processors
            .host
            .register_certified_process_range(id, declaration, range);
    }
    let geometry = config.engine;
    let activations = processors.host.certified_range_activations();
    let failure_observer = PluginHostFailureObserver::new(processors.host.host());
    let report_drain = processors.host.report_drain();
    let engine = finish_composition(app, config, processors);
    Ok(StatefulRoutingComposition(
        ObservedRoutingComposition {
            engine,
            failure_observer,
            report_drain,
        },
        geometry,
        activations,
    ))
}

struct RoutedProcessors {
    host: PluginHostProcessors,
    preset_candidate_routes: BTreeMap<String, OutOfProcessSpec>,
}

pub(crate) fn dedicated_preset_route(spec: &OutOfProcessSpec) -> OutOfProcessSpec {
    OutOfProcessSpec {
        descriptor: spec.descriptor,
        program: spec.program.clone(),
        args: spec.args.clone(),
        lookahead_blocks: spec.lookahead_blocks,
        spawn_timeout: spec.spawn_timeout,
        command_timeout: spec.command_timeout,
        isolation: ruviform_plugin_host::OutOfProcessIsolation::Dedicated,
    }
}

fn processors_for_routes(
    plugins: Vec<ProductPlugin>,
    out_of_process: Vec<ProductOutOfProcessPlugin>,
    boundaries: Vec<(ProcessorId, BoundaryDeclaration)>,
) -> Result<RoutedProcessors, HostError> {
    let preset_candidate_routes = out_of_process
        .iter()
        .map(|plugin| {
            (
                plugin.spec.descriptor.id.to_owned(),
                dedicated_preset_route(&plugin.spec),
            )
        })
        .collect();
    let factories = plugins.into_iter().map(|plugin| plugin.factory);
    let specs = out_of_process.into_iter().map(|plugin| plugin.spec);
    let mut processors = PluginHostProcessors::product_with_out_of_process(factories, specs)?;
    for (processor, declaration) in boundaries {
        processors.register_boundary(processor, declaration);
    }
    Ok(RoutedProcessors {
        host: processors,
        preset_candidate_routes,
    })
}

fn finish_composition(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    processors: RoutedProcessors,
) -> SessionRoutingEngine {
    finish_composition_with_live_inputs(app, config, processors, BTreeMap::new())
}

fn finish_composition_with_live_inputs(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    routed: RoutedProcessors,
    live_inputs: LiveMidiInputSubscriptions,
) -> SessionRoutingEngine {
    let RoutedProcessors {
        host: mut processors,
        preset_candidate_routes,
    } = routed;
    if let Some(bundle) = app.store.as_ref() {
        processors.set_preset_state_store(Rc::new(bundle.plugin_state_read_view()));
    }
    for (&processor, input) in &live_inputs {
        processors.register_input(processor, input.config());
    }
    let registry = processors.live_input_registry();
    let anchors = live_inputs
        .iter()
        .map(|(&processor, input)| (processor, input.anchor()))
        .collect::<BTreeMap<_, _>>();
    let owner = LiveMidiInputOwner::new(registry, live_inputs);
    let geometry = config.engine;
    let certified_ranges = processors.certified_range_activations();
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
    let mut capture = PluginStateCaptureComposition::new(
        host.clone(),
        engine.clone(),
        geometry,
        certified_ranges,
    );
    capture.preset_candidate_routes = preset_candidate_routes;
    app.set_plugin_state_capture(capture);
    app.set_composition_plugin_editor_host(Box::new(SameInstancePluginEditorHost::new(
        host,
        engine.clone(),
    )));
    engine
}

fn finish_split_composition(
    app: &mut SynvelisApp,
    config: SessionEngineConfig,
    routed: RoutedProcessors,
) -> SessionRoutingSplit {
    let RoutedProcessors {
        host: mut processors,
        preset_candidate_routes,
    } = routed;
    if let Some(bundle) = app.store.as_ref() {
        processors.set_preset_state_store(Rc::new(bundle.plugin_state_read_view()));
    }
    let geometry = config.engine;
    let certified_ranges = processors.certified_range_activations();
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
    let mut capture = PluginStateCaptureComposition::new(
        host.clone(),
        split.control.clone(),
        geometry,
        certified_ranges,
    );
    capture.preset_candidate_routes = preset_candidate_routes;
    app.set_plugin_state_capture(capture);
    app.set_composition_plugin_editor_host(Box::new(SameInstancePluginEditorHost::new(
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
    let result = compose_product_routing_with_policy(
        app,
        project_dir,
        ProductRoutingReattachPolicy::empty(),
    );
    debug_assert!(
        result.is_ok(),
        "the empty product routing registry cannot fail boot composition"
    );
}

/// [`compose_product_routing`] with an explicit caller-supplied plugin
/// registry. This is the one-shot compatibility composition path: it
/// does not install a re-attach policy because owned factories cannot
/// be cloned for a later project switch. New production callers should
/// use [`compose_product_routing_with_policy`].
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

/// Production composition with a rebuildable process-boundary policy.
/// The policy is installed before the boot composition attempt so a
/// later project switch can rebuild the registry even when the boot
/// project directory is absent. Calling the rebuild closure once here
/// also preserves the native binary's fail-closed artifact validation:
/// malformed or unloadable explicit registry input is not deferred
/// until the first project switch.
///
/// # Errors
/// [`ProductRoutingCompositionError`] when registry rebuilding or host
/// route registration fails. No partial engine pairing is installed on
/// failure.
pub fn compose_product_routing_with_policy(
    app: &mut SynvelisApp,
    project_dir: Option<PathBuf>,
    policy: ProductRoutingReattachPolicy,
) -> Result<(), ProductRoutingCompositionError> {
    let composition = policy
        .rebuild_plugins()
        .map_err(ProductRoutingCompositionError::RegistryRebuild)?;
    app.set_product_routing_reattach_policy(policy);
    let Some(dir) = project_dir else {
        return Ok(());
    };
    let registry_rebuild = if composition.registration_count() == 0 {
        ProjectEngineRegistryRebuildOutcome::Empty
    } else {
        ProjectEngineRegistryRebuildOutcome::Rebuilt
    };
    let mut engine = compose_product_engine(app, dir.join("media"), composition)?;
    // Boot projects are opened before composition in the native bin, so
    // no later project operation remains to trigger restore. Publish
    // only when the already-loaded project actually contains processors;
    // the empty boot-session contract remains unpublished until the
    // first session revision.
    if !app
        .workspace()
        .session()
        .project()
        .routing
        .processors
        .is_empty()
    {
        let session = app.workspace().session();
        engine.on_project_revision_for_owner(
            session.project(),
            session.revision(),
            &session.controller().baseline_identity(),
        );
    }
    let state_restore =
        restore_plugin_state_at_attach(app, ProjectEngineReattachOperation::Boot, registry_rebuild);
    app.set_last_plugin_state_restore(state_restore);
    Ok(())
}

fn compose_product_engine(
    app: &mut SynvelisApp,
    media_root: PathBuf,
    composition: ProductPluginComposition,
) -> Result<SessionRoutingEngine, ProductRoutingCompositionError> {
    let ProductPluginComposition {
        plugins,
        out_of_process,
        boundaries,
    } = composition;
    let engine = compose_routing_engine_with_out_of_process_and_boundaries(
        app,
        product_engine_config(media_root),
        plugins,
        out_of_process,
        boundaries,
    )
    .map_err(ProductRoutingCompositionError::Composition)?;
    let restore_coverage_extra_processors = take_restore_coverage_extra_processors_for_fault_test();
    if !restore_coverage_extra_processors.is_empty()
        && let Some(capture) = app.plugin_state_capture.as_mut()
    {
        capture.arm_restore_coverage_extra_processors(restore_coverage_extra_processors);
    }
    Ok(engine)
}

fn product_media_root_available(media_root: &Path) -> bool {
    match std::fs::metadata(media_root) {
        Ok(metadata) => metadata.is_dir(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

fn pairing_state(installed: bool) -> ProjectEnginePairingState {
    if installed {
        ProjectEnginePairingState::Installed
    } else {
        ProjectEnginePairingState::NotInstalled
    }
}

fn state_restore_base(
    operation: ProjectEngineReattachOperation,
) -> ProjectEngineStateRestoreReceipt {
    ProjectEngineStateRestoreReceipt {
        operation,
        verdict: ProjectEngineStateRestoreVerdict::NotAttempted,
        selection: ProjectEngineStateRestoreSelection::NotAttempted,
        admission: ProjectEngineStateRestoreAdmission::NotAttempted,
        execution: ProjectEngineStateRestoreExecution::NotAttempted,
        atomicity: ProjectEngineStateRestoreAtomicity::NotApplicable,
        manifest_name: None,
        manifest_digest: None,
        ordering_key: None,
        generation: None,
        records: Vec::new(),
        missing_states: Vec::new(),
        coverage_issue_count: 0,
        coverage_issues: Vec::new(),
        failure_reason: None,
        failure_causes: Vec::new(),
    }
}

fn finish_state_restore(
    mut receipt: ProjectEngineStateRestoreReceipt,
    verdict: ProjectEngineStateRestoreVerdict,
    selection: ProjectEngineStateRestoreSelection,
    admission: ProjectEngineStateRestoreAdmission,
    execution: ProjectEngineStateRestoreExecution,
    reason: ProjectEngineStateRestoreFailureReason,
) -> ProjectEngineStateRestoreReceipt {
    receipt.verdict = verdict;
    receipt.selection = selection;
    receipt.admission = admission;
    receipt.execution = execution;
    receipt.failure_reason = Some(reason);
    receipt
}

fn pre_execution_failure_reason(
    outcome: &synvelis_project::PluginStateRestoreOutcome,
) -> Option<ProjectEngineStateRestoreFailureReason> {
    use synvelis_project::plugin_state::{PluginStateFailureKind, PluginStateRestoreOutcome};

    match outcome {
        PluginStateRestoreOutcome::NeedsRebind { .. } => {
            Some(ProjectEngineStateRestoreFailureReason::BindingUnavailable)
        }
        PluginStateRestoreOutcome::Failed {
            kind: PluginStateFailureKind::Missing,
        } => Some(ProjectEngineStateRestoreFailureReason::BlobMissing),
        PluginStateRestoreOutcome::Failed {
            kind: PluginStateFailureKind::Corrupt,
        } => Some(ProjectEngineStateRestoreFailureReason::BlobCorrupt),
        PluginStateRestoreOutcome::StoreFailed { .. } => {
            Some(ProjectEngineStateRestoreFailureReason::StoreFailed)
        }
        _ => None,
    }
}

fn exact_pre_execution_failure_reason(
    records: &[ProjectEngineStateRestoreRecordReceipt],
) -> Option<ProjectEngineStateRestoreFailureReason> {
    let mut reasons = records
        .iter()
        .filter_map(|record| record.pre_execution.as_ref())
        .filter_map(pre_execution_failure_reason)
        .collect::<Vec<_>>();
    reasons.sort_unstable_by_key(|reason| match reason {
        ProjectEngineStateRestoreFailureReason::StoreFailed => 0,
        ProjectEngineStateRestoreFailureReason::BindingUnavailable => 1,
        ProjectEngineStateRestoreFailureReason::BlobCorrupt => 2,
        ProjectEngineStateRestoreFailureReason::BlobMissing => 3,
        _ => 4,
    });
    reasons.dedup();
    reasons.first().copied()
}

fn failure_causes_for_records(
    records: &[ProjectEngineStateRestoreRecordReceipt],
    missing_states: &[ProcessorId],
    coverage_issues: &[PluginStateCoverageIssue],
) -> Vec<ProjectEngineStateRestoreFailureCause> {
    let mut causes = Vec::new();
    for record in records {
        if let Some(outcome) = &record.pre_execution {
            causes.push(ProjectEngineStateRestoreFailureCause::PreExecution {
                processor_id: record.processor_id,
                outcome: outcome.clone(),
            });
        }
        if let Some(rejection) = record.endpoint_rejection {
            causes.push(ProjectEngineStateRestoreFailureCause::EndpointRejected {
                processor_id: record.processor_id,
                rejection,
            });
        }
        if record.outcome == ProjectEngineStateRestoreRecordOutcome::Failed {
            causes.push(ProjectEngineStateRestoreFailureCause::LifecycleFailed {
                processor_id: record.processor_id,
                stage: record.lifecycle_stage,
            });
        }
        if record.outcome == ProjectEngineStateRestoreRecordOutcome::Applied {
            if record.parameter_enumeration
                != ProjectEngineStateRestoreParameterEnumeration::Current
            {
                causes.push(
                    ProjectEngineStateRestoreFailureCause::ParameterEnumerationDegraded {
                        processor_id: record.processor_id,
                        status: record.parameter_enumeration,
                    },
                );
            }
            if let Some(quality) = record
                .capture_quality
                .filter(|quality| !quality.exact_eligible())
            {
                causes.push(
                    ProjectEngineStateRestoreFailureCause::CaptureQualityDegraded {
                        processor_id: record.processor_id,
                        quality,
                    },
                );
            }
        }
    }
    causes.extend(
        coverage_issues
            .iter()
            .cloned()
            .map(|issue| ProjectEngineStateRestoreFailureCause::CoverageMismatch { issue }),
    );
    causes.extend(missing_states.iter().copied().map(|processor_id| {
        ProjectEngineStateRestoreFailureCause::MissingLiveState { processor_id }
    }));
    causes
}

/// Applies the single authoritative record-to-top-level aggregation rule.
/// Exact per-record causes remain available in `failure_causes`; a
/// homogeneous pre-execution exact cause is mirrored to top-level
/// `failure_reason` instead of collapsing to a generic store failure.
fn finalize_state_restore_execution(
    mut receipt: ProjectEngineStateRestoreReceipt,
    records: Vec<ProjectEngineStateRestoreRecordReceipt>,
) -> ProjectEngineStateRestoreReceipt {
    use synvelis_project::plugin_state::PluginStateRestoreOutcome;

    let applied = records
        .iter()
        .filter(|record| record.outcome == ProjectEngineStateRestoreRecordOutcome::Applied)
        .count();
    let lifecycle_failed = records
        .iter()
        .filter(|record| record.outcome == ProjectEngineStateRestoreRecordOutcome::Failed)
        .count();
    let endpoint_unavailable = records
        .iter()
        .filter(|record| {
            record.outcome == ProjectEngineStateRestoreRecordOutcome::EndpointUnavailable
        })
        .count();
    let pre_execution_failed = records.iter().any(|record| {
        matches!(
            record.pre_execution,
            Some(PluginStateRestoreOutcome::Failed { .. })
        ) || matches!(
            record.pre_execution,
            Some(PluginStateRestoreOutcome::StoreFailed { .. })
        ) || matches!(
            record.pre_execution,
            Some(PluginStateRestoreOutcome::NeedsRebind { .. })
        )
    });
    let pre_execution_not_captured = records.iter().any(|record| {
        matches!(
            record.pre_execution,
            Some(PluginStateRestoreOutcome::NotCaptured)
        )
    });
    let pre_execution_skipped = records.iter().any(|record| {
        record.outcome == ProjectEngineStateRestoreRecordOutcome::PreExecutionSkipped
    });
    let capture_quality_degraded = records.iter().any(|record| {
        record.outcome == ProjectEngineStateRestoreRecordOutcome::Applied
            && record
                .capture_quality
                .is_some_and(|quality| !quality.exact_eligible())
    });
    let parameter_degraded = records.iter().any(|record| {
        record.outcome == ProjectEngineStateRestoreRecordOutcome::Applied
            && record.parameter_enumeration
                != ProjectEngineStateRestoreParameterEnumeration::Current
    });
    let coverage_degraded = !receipt.coverage_issues.is_empty();
    let incomplete = lifecycle_failed > 0
        || endpoint_unavailable > 0
        || pre_execution_skipped
        || !receipt.missing_states.is_empty();
    receipt.failure_causes =
        failure_causes_for_records(&records, &receipt.missing_states, &receipt.coverage_issues);
    receipt.records = records;

    if pre_execution_failed && applied == 0 {
        receipt.verdict = ProjectEngineStateRestoreVerdict::Failed;
        receipt.execution = ProjectEngineStateRestoreExecution::NotApplicable;
        receipt.failure_reason = exact_pre_execution_failure_reason(&receipt.records)
            .or(Some(ProjectEngineStateRestoreFailureReason::StoreFailed));
    } else if lifecycle_failed > 0 && applied == 0 {
        receipt.verdict = ProjectEngineStateRestoreVerdict::Failed;
        receipt.execution = ProjectEngineStateRestoreExecution::Failed;
        receipt.failure_reason = Some(ProjectEngineStateRestoreFailureReason::LifecycleFailed);
    } else if endpoint_unavailable > 0 && applied == 0 {
        receipt.verdict = ProjectEngineStateRestoreVerdict::Unavailable;
        receipt.execution = ProjectEngineStateRestoreExecution::Failed;
        receipt.failure_reason = Some(ProjectEngineStateRestoreFailureReason::EndpointUnavailable);
    } else if applied == 0 {
        receipt.verdict = if pre_execution_not_captured {
            ProjectEngineStateRestoreVerdict::Failed
        } else {
            ProjectEngineStateRestoreVerdict::Skipped
        };
        receipt.execution = ProjectEngineStateRestoreExecution::NotApplicable;
        receipt.failure_reason = Some(ProjectEngineStateRestoreFailureReason::NoRestorableRecords);
    } else if incomplete || coverage_degraded || parameter_degraded || capture_quality_degraded {
        receipt.verdict = ProjectEngineStateRestoreVerdict::Degraded;
        receipt.execution = if incomplete {
            ProjectEngineStateRestoreExecution::Partial
        } else {
            ProjectEngineStateRestoreExecution::Degraded
        };
        receipt.failure_reason = Some(if incomplete {
            ProjectEngineStateRestoreFailureReason::PartialRestore
        } else if coverage_degraded {
            ProjectEngineStateRestoreFailureReason::CoverageMismatch
        } else if capture_quality_degraded {
            ProjectEngineStateRestoreFailureReason::CaptureQualityDegraded
        } else {
            ProjectEngineStateRestoreFailureReason::ParameterEnumerationDegraded
        });
    } else {
        receipt.verdict = ProjectEngineStateRestoreVerdict::Restored;
        receipt.execution = ProjectEngineStateRestoreExecution::Applied;
        receipt.failure_reason = None;
    }
    receipt
}

// The pre-start state has already been checked against the reference.
// Exact-correlated Save manifests still own later opaque GUI changes:
// only remove a record whose verified bytes are exactly the same state,
// never a newer different payload or a corrupt/unavailable record.
fn remove_duplicate_authored_restore_records(
    project: &Project,
    plan: &mut synvelis_project::plugin_state::PluginStateRestorePlan,
) {
    use synvelis_project::plugin_state::PluginStateRestorePlanAction;
    let authored = |processor: ProcessorId| {
        project
            .plugin_instances
            .instances
            .get(&processor)
            .and_then(|owner| owner.authored_state.as_ref())
    };
    plan.records.retain(|record| {
        !matches!(
            (&record.action, authored(record.processor_id)),
            (PluginStateRestorePlanAction::Apply { bytes }, Some(reference))
                if reference.digest() == ContentDigest::sha256(bytes)
        )
    });
    plan.missing_states
        .retain(|processor| authored(*processor).is_none());
}

fn authored_only_restore_receipt(
    app: &SynvelisApp,
    mut base: ProjectEngineStateRestoreReceipt,
) -> Option<ProjectEngineStateRestoreReceipt> {
    let project = app.workspace.session().project();
    if project.routing.processors.is_empty()
        || !project.routing.processors.keys().all(|processor| {
            project
                .plugin_instances
                .instances
                .get(processor)
                .is_some_and(|owner| owner.authored_state.is_some())
        })
    {
        return None;
    }
    let binding = app
        .plugin_state_capture
        .as_ref()
        .and_then(|capture| capture.bind_for_restore(project));
    // A published connection is evidence that the new pre-start path
    // succeeded, not that RT has acknowledged the plan. No duplicate
    // lifecycle call is needed for this identical state.
    let attached = binding.is_some_and(|binding| {
        base.generation = Some(binding.generation);
        base.coverage_issue_count = binding.coverage_issues.len();
        base.coverage_issues = binding.coverage_issues;
        base.coverage_issue_count == 0
            && binding.endpoints.len() == project.routing.processors.len()
    });
    let selection = if base.selection == ProjectEngineStateRestoreSelection::Selected {
        base.selection
    } else {
        ProjectEngineStateRestoreSelection::NotApplicable
    };
    let admission = if base.admission == ProjectEngineStateRestoreAdmission::StandardPlanned {
        base.admission
    } else {
        ProjectEngineStateRestoreAdmission::NotApplicable
    };
    Some(finish_state_restore(
        base,
        if attached {
            ProjectEngineStateRestoreVerdict::NoOp
        } else {
            ProjectEngineStateRestoreVerdict::Unavailable
        },
        selection,
        admission,
        ProjectEngineStateRestoreExecution::NotApplicable,
        if attached {
            ProjectEngineStateRestoreFailureReason::AuthoredPresetStateAttached
        } else {
            ProjectEngineStateRestoreFailureReason::EndpointUnavailable
        },
    ))
}

/// Runs attach-time plugin-state restore for the current freshly
/// attached generation. This is composition/app-boundary orchestration
/// only: manifest correlation and admission remain in
/// `synvelis-project`, while lifecycle execution remains in the
/// composition-owned capture/endpoint pairing. The production policy is
/// `Standard`, matching the existing production save surface; no
/// user-facing Strict/Standard surface is added here.
#[allow(clippy::too_many_lines)] // attach orchestration の verdict 集計を一責務境界へ線形化する
pub(crate) fn restore_plugin_state_at_attach(
    app: &mut SynvelisApp,
    operation: ProjectEngineReattachOperation,
    registry_rebuild: ProjectEngineRegistryRebuildOutcome,
) -> ProjectEngineStateRestoreReceipt {
    use synvelis_project::plugin_state::{
        PluginStateSession, StateQualityPolicy, select_correlated_plugin_state_manifest,
    };

    let base = state_restore_base(operation);
    if operation == ProjectEngineReattachOperation::New {
        return finish_state_restore(
            base,
            ProjectEngineStateRestoreVerdict::NoOp,
            ProjectEngineStateRestoreSelection::NotApplicable,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotApplicable,
            ProjectEngineStateRestoreFailureReason::NewProjectNoSavedState,
        );
    }

    let session = app.workspace.session();
    let project = session.project();
    if project.routing.processors.is_empty() {
        return finish_state_restore(
            base,
            ProjectEngineStateRestoreVerdict::NoOp,
            ProjectEngineStateRestoreSelection::NotApplicable,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotApplicable,
            ProjectEngineStateRestoreFailureReason::NoProjectProcessors,
        );
    }
    let Some(saved) = session.controller().saved().cloned() else {
        return finish_state_restore(
            base,
            ProjectEngineStateRestoreVerdict::Skipped,
            ProjectEngineStateRestoreSelection::NotApplicable,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotApplicable,
            ProjectEngineStateRestoreFailureReason::NoSavedStateTarget,
        );
    };

    let Some(bundle_store) = app.store.as_ref() else {
        return finish_state_restore(
            base,
            ProjectEngineStateRestoreVerdict::Failed,
            ProjectEngineStateRestoreSelection::Failed,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::StoreFailed,
        );
    };
    let state_root = app
        .bundle_path
        .as_ref()
        .map(|path| Path::new(path).join("plugin-state"));
    if !state_root.as_ref().is_some_and(|path| path.is_dir()) {
        return finish_state_restore(
            base,
            ProjectEngineStateRestoreVerdict::Skipped,
            ProjectEngineStateRestoreSelection::NoCandidates,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotApplicable,
            ProjectEngineStateRestoreFailureReason::NoCandidates,
        );
    }
    let plugin_store = match bundle_store.plugin_state_store() {
        Ok(store) => store,
        Err(_error) => {
            return finish_state_restore(
                base,
                ProjectEngineStateRestoreVerdict::Failed,
                ProjectEngineStateRestoreSelection::Failed,
                ProjectEngineStateRestoreAdmission::NotAttempted,
                ProjectEngineStateRestoreExecution::NotAttempted,
                ProjectEngineStateRestoreFailureReason::StoreFailed,
            );
        }
    };
    let names = match plugin_store.manifest_names() {
        Ok(names) => names,
        Err(_error) => {
            return finish_state_restore(
                base,
                ProjectEngineStateRestoreVerdict::Failed,
                ProjectEngineStateRestoreSelection::Failed,
                ProjectEngineStateRestoreAdmission::NotAttempted,
                ProjectEngineStateRestoreExecution::NotAttempted,
                ProjectEngineStateRestoreFailureReason::StoreFailed,
            );
        }
    };
    let mut candidates = Vec::with_capacity(names.len());
    for name in names {
        match plugin_store.read_manifest(&name) {
            Ok(bytes) => candidates.push((name, bytes)),
            Err(_error) => {
                return finish_state_restore(
                    base,
                    ProjectEngineStateRestoreVerdict::Failed,
                    ProjectEngineStateRestoreSelection::Failed,
                    ProjectEngineStateRestoreAdmission::NotAttempted,
                    ProjectEngineStateRestoreExecution::NotAttempted,
                    ProjectEngineStateRestoreFailureReason::StoreFailed,
                );
            }
        }
    }
    if candidates.is_empty() {
        if let Some(receipt) = authored_only_restore_receipt(app, base.clone()) {
            return receipt;
        }
        return finish_state_restore(
            base,
            ProjectEngineStateRestoreVerdict::Skipped,
            ProjectEngineStateRestoreSelection::NoCandidates,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotApplicable,
            ProjectEngineStateRestoreFailureReason::NoCandidates,
        );
    }

    let selection = match select_correlated_plugin_state_manifest(
        &candidates,
        project.project_id,
        saved.revision.0,
        Some(saved.head.as_str()),
    ) {
        Ok(selection) => selection,
        Err(error) => {
            let no_correlated = matches!(
                error.kind,
                synvelis_project::plugin_state::PluginStateManifestSelectionFailureKind::NoCandidates
                    | synvelis_project::plugin_state::PluginStateManifestSelectionFailureKind::NoCorrelatedManifest
            );
            if no_correlated && let Some(receipt) = authored_only_restore_receipt(app, base.clone())
            {
                return receipt;
            }
            return finish_state_restore(
                base,
                if no_correlated {
                    ProjectEngineStateRestoreVerdict::Skipped
                } else {
                    ProjectEngineStateRestoreVerdict::Failed
                },
                if no_correlated {
                    ProjectEngineStateRestoreSelection::NoCorrelatedManifest
                } else {
                    ProjectEngineStateRestoreSelection::InvalidOrAmbiguous
                },
                ProjectEngineStateRestoreAdmission::NotApplicable,
                ProjectEngineStateRestoreExecution::NotAttempted,
                if no_correlated {
                    ProjectEngineStateRestoreFailureReason::NoCorrelatedManifest
                } else {
                    ProjectEngineStateRestoreFailureReason::SelectionInvalid
                },
            );
        }
    };

    let mut receipt = base;
    receipt.selection = ProjectEngineStateRestoreSelection::Selected;
    receipt.manifest_name = Some(selection.name.clone());
    receipt.manifest_digest = Some(synvelis_project::ContentDigest::sha256(&selection.bytes));
    receipt.ordering_key = selection
        .manifest
        .ordering_key
        .map(|key| key.sequence().get());

    if registry_rebuild == ProjectEngineRegistryRebuildOutcome::Empty {
        return finish_state_restore(
            receipt,
            ProjectEngineStateRestoreVerdict::Unavailable,
            ProjectEngineStateRestoreSelection::Selected,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::ArtifactUnavailable,
        );
    }
    let Some(capture) = app.plugin_state_capture.as_ref() else {
        return finish_state_restore(
            receipt,
            ProjectEngineStateRestoreVerdict::Unavailable,
            ProjectEngineStateRestoreSelection::Selected,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::EndpointUnavailable,
        );
    };
    let Some(binding) = capture.bind_for_restore(project) else {
        return finish_state_restore(
            receipt,
            ProjectEngineStateRestoreVerdict::Unavailable,
            ProjectEngineStateRestoreSelection::Selected,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::EndpointUnavailable,
        );
    };
    receipt.generation = Some(binding.generation);
    receipt.coverage_issue_count = binding.coverage_issues.len();
    receipt.coverage_issues.clone_from(&binding.coverage_issues);
    if binding.endpoints.is_empty() {
        return finish_state_restore(
            receipt,
            ProjectEngineStateRestoreVerdict::Unavailable,
            ProjectEngineStateRestoreSelection::Selected,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::EndpointUnavailable,
        );
    }

    let generation = binding.generation;
    let endpoints = binding.endpoints.clone();
    let request = synvelis_project::PluginStateRestoreRequest {
        manifest: Some(selection.name.clone()),
        project,
    };
    let mut state_session = PluginStateSession::new(binding.port, plugin_store);
    let mut plan =
        match state_session.prepare_restore_with_policy(&request, StateQualityPolicy::Standard) {
            Ok(plan) => plan,
            Err(synvelis_project::PluginStateError::Manifest(_)) => {
                return finish_state_restore(
                    receipt,
                    ProjectEngineStateRestoreVerdict::Failed,
                    ProjectEngineStateRestoreSelection::Selected,
                    ProjectEngineStateRestoreAdmission::ManifestInvalid,
                    ProjectEngineStateRestoreExecution::NotAttempted,
                    ProjectEngineStateRestoreFailureReason::ManifestInvalid,
                );
            }
            Err(_error) => {
                return finish_state_restore(
                    receipt,
                    ProjectEngineStateRestoreVerdict::Failed,
                    ProjectEngineStateRestoreSelection::Selected,
                    ProjectEngineStateRestoreAdmission::StoreFailed,
                    ProjectEngineStateRestoreExecution::NotAttempted,
                    ProjectEngineStateRestoreFailureReason::StoreFailed,
                );
            }
        };
    remove_duplicate_authored_restore_records(project, &mut plan);
    receipt.admission = ProjectEngineStateRestoreAdmission::StandardPlanned;
    receipt.missing_states.clone_from(&plan.missing_states);
    if plan.records.is_empty()
        && plan.missing_states.is_empty()
        && let Some(attached) = authored_only_restore_receipt(app, receipt.clone())
    {
        return attached;
    }
    let records = capture.execute_restore_plan(project, generation, &endpoints, &plan);
    receipt.atomicity = if records.iter().any(|record| {
        record.lifecycle_stage != ProjectEngineStateRestoreLifecycleStage::NotAttempted
    }) {
        ProjectEngineStateRestoreAtomicity::NonAtomicRollbackUnavailable
    } else {
        ProjectEngineStateRestoreAtomicity::NotApplicable
    };

    finalize_state_restore_execution(receipt, records)
}

struct UndoRedoRuntimeFacts {
    operation: ProjectEngineReattachOperation,
    before_revision: ProjectRevision,
    after_revision: ProjectRevision,
    before: UndoRedoRuntimeObservation,
    after: UndoRedoRuntimeObservation,
    recreation: ProjectUndoRedoRecreationEvidence,
    endpoint_transitions: Vec<ProjectUndoRedoEndpointTransition>,
}

fn undo_redo_state_restore(
    facts: UndoRedoRuntimeFacts,
    state_restore: ProjectEngineStateRestoreReceipt,
) -> ProjectUndoRedoStateRestoreReceipt {
    ProjectUndoRedoStateRestoreReceipt {
        operation: facts.operation,
        before_revision: facts.before_revision,
        after_revision: facts.after_revision,
        content_outcome: "applied",
        before_generation: facts.before.generation,
        after_generation: facts.after.generation,
        recreation: facts.recreation,
        endpoint_transitions: facts.endpoint_transitions,
        state_restore,
    }
}

/// Runs production undo/redo runtime re-apply orchestration after the
/// content operation and engine revision publication, before UI pumping.
///
/// This path is intentionally fail-closed: it uses the restored target
/// content's live provenance, never `controller.saved()` as a fallback,
/// applies bytes only when endpoint/handle evidence proves recreation, and
/// reuses the same lifecycle-neutral plan/executor/finalizer as attach-time
/// restore. It claims only caller-driven control-plane ordering and
/// published-generation restoration; it does not claim OS audio driver
/// quiescence, RT activation, atomic rollback, or capture exactness.
#[allow(clippy::too_many_lines)] // provenance/recreation/executor 分岐を一責務境界へ線形化する
pub(crate) fn restore_plugin_state_after_undo_redo(
    app: &mut SynvelisApp,
    operation: ProjectEngineReattachOperation,
    before_revision: ProjectRevision,
    before: &UndoRedoRuntimeObservation,
) -> ProjectUndoRedoStateRestoreReceipt {
    use synvelis_project::controller::history_provenance::ManifestCorrelation;
    use synvelis_project::plugin_state::{
        PluginStateSession, StateQualityPolicy, parse_plugin_state_manifest,
        plugin_state_manifest_name,
    };

    let after_revision = app.workspace.session().revision();
    let after = observe_undo_redo_runtime(app);
    let endpoint_transitions = undo_redo_endpoint_transitions(before, &after);
    let recreation = classify_undo_redo_recreation(before, &endpoint_transitions);
    let facts = UndoRedoRuntimeFacts {
        operation,
        before_revision,
        after_revision,
        before: before.clone(),
        after: after.clone(),
        recreation: recreation.clone(),
        endpoint_transitions: endpoint_transitions.clone(),
    };
    let mut base = state_restore_base(operation);
    macro_rules! finish {
        ($verdict:expr, $selection:expr, $admission:expr, $execution:expr, $reason:expr) => {
            return undo_redo_state_restore(
                facts,
                finish_state_restore(base, $verdict, $selection, $admission, $execution, $reason),
            )
        };
    }

    if after.project_processors.is_empty() {
        finish!(
            ProjectEngineStateRestoreVerdict::NoOp,
            ProjectEngineStateRestoreSelection::NotApplicable,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotApplicable,
            ProjectEngineStateRestoreFailureReason::NoProjectProcessors
        );
    }
    if recreation == ProjectUndoRedoRecreationEvidence::NoRecreationObserved {
        finish!(
            ProjectEngineStateRestoreVerdict::NoOp,
            ProjectEngineStateRestoreSelection::NotApplicable,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotApplicable,
            ProjectEngineStateRestoreFailureReason::NoRecreation
        );
    }
    if matches!(
        recreation,
        ProjectUndoRedoRecreationEvidence::Unproven { .. }
    ) {
        finish!(
            ProjectEngineStateRestoreVerdict::Failed,
            ProjectEngineStateRestoreSelection::NotApplicable,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::RecreationUnproven
        );
    }

    let session = app.workspace.session();
    let project = session.project();
    let provenance = session.live_content_provenance();
    let (manifest_name, expected_digest) = match provenance.manifest_correlation() {
        ManifestCorrelation::Unsaved => finish!(
            ProjectEngineStateRestoreVerdict::Skipped,
            ProjectEngineStateRestoreSelection::NotApplicable,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotApplicable,
            ProjectEngineStateRestoreFailureReason::UndoRedoTargetUnsaved
        ),
        ManifestCorrelation::NotCaptured { .. } => finish!(
            ProjectEngineStateRestoreVerdict::Skipped,
            ProjectEngineStateRestoreSelection::NoCorrelatedManifest,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotApplicable,
            ProjectEngineStateRestoreFailureReason::UndoRedoTargetNotCaptured
        ),
        ManifestCorrelation::Ambiguous { .. } => finish!(
            ProjectEngineStateRestoreVerdict::Failed,
            ProjectEngineStateRestoreSelection::InvalidOrAmbiguous,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::UndoRedoManifestAmbiguous
        ),
        ManifestCorrelation::Unknown { .. } => finish!(
            ProjectEngineStateRestoreVerdict::Failed,
            ProjectEngineStateRestoreSelection::Failed,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::UndoRedoManifestUnknown
        ),
        ManifestCorrelation::Selected {
            manifest_name,
            manifest_digest,
        } => (manifest_name.clone(), *manifest_digest),
    };
    let Some(saved) = provenance.saved_state() else {
        finish!(
            ProjectEngineStateRestoreVerdict::Failed,
            ProjectEngineStateRestoreSelection::Failed,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::UndoRedoProvenanceInvalid
        );
    };

    let Some(bundle_store) = app.store.as_ref() else {
        finish!(
            ProjectEngineStateRestoreVerdict::Failed,
            ProjectEngineStateRestoreSelection::Failed,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::StoreFailed
        );
    };
    let state_root = app
        .bundle_path
        .as_ref()
        .map(|path| Path::new(path).join("plugin-state"));
    if !state_root.as_ref().is_some_and(|path| path.is_dir()) {
        finish!(
            ProjectEngineStateRestoreVerdict::Failed,
            ProjectEngineStateRestoreSelection::NoCandidates,
            ProjectEngineStateRestoreAdmission::NotApplicable,
            ProjectEngineStateRestoreExecution::NotApplicable,
            ProjectEngineStateRestoreFailureReason::NoCandidates
        );
    }
    let plugin_store = match bundle_store.plugin_state_store() {
        Ok(store) => store,
        Err(_error) => finish!(
            ProjectEngineStateRestoreVerdict::Failed,
            ProjectEngineStateRestoreSelection::Failed,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::StoreFailed
        ),
    };
    let bytes = match plugin_store.read_manifest(&manifest_name) {
        Ok(bytes) => bytes,
        Err(_error) => finish!(
            ProjectEngineStateRestoreVerdict::Failed,
            ProjectEngineStateRestoreSelection::Failed,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::StoreFailed
        ),
    };
    base.selection = ProjectEngineStateRestoreSelection::Selected;
    base.manifest_name = Some(manifest_name.clone());
    base.manifest_digest = Some(ContentDigest::sha256(&bytes));
    let provenance_invalid = plugin_state_manifest_name(&bytes) != manifest_name
        || ContentDigest::sha256(&bytes) != expected_digest;
    let parsed = parse_plugin_state_manifest(&bytes).ok();
    let metadata_matches = parsed.as_ref().is_some_and(|manifest| {
        manifest.schema_version == synvelis_project::PLUGIN_STATE_SCHEMA_VERSION
            && manifest.project_id == project.project_id
            && manifest.project_revision == saved.revision.0
            && manifest.project_head.as_deref() == Some(saved.head.as_str())
    });
    if provenance_invalid || !metadata_matches {
        finish!(
            ProjectEngineStateRestoreVerdict::Failed,
            ProjectEngineStateRestoreSelection::Selected,
            ProjectEngineStateRestoreAdmission::ManifestInvalid,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::UndoRedoProvenanceInvalid
        );
    }
    if let Some(manifest) = parsed.as_ref() {
        base.ordering_key = manifest.ordering_key.map(|key| key.sequence().get());
    }

    let Some(capture) = app.plugin_state_capture.as_ref() else {
        finish!(
            ProjectEngineStateRestoreVerdict::Unavailable,
            ProjectEngineStateRestoreSelection::Selected,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::EndpointUnavailable
        );
    };
    let Some(binding) = capture.bind_for_restore(project) else {
        finish!(
            ProjectEngineStateRestoreVerdict::Unavailable,
            ProjectEngineStateRestoreSelection::Selected,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::EndpointUnavailable
        );
    };
    base.generation = Some(binding.generation);
    base.coverage_issue_count = binding.coverage_issues.len();
    base.coverage_issues.clone_from(&binding.coverage_issues);
    if binding.endpoints.is_empty() {
        finish!(
            ProjectEngineStateRestoreVerdict::Unavailable,
            ProjectEngineStateRestoreSelection::Selected,
            ProjectEngineStateRestoreAdmission::NotAttempted,
            ProjectEngineStateRestoreExecution::NotAttempted,
            ProjectEngineStateRestoreFailureReason::EndpointUnavailable
        );
    }

    let generation = binding.generation;
    let endpoints = binding.endpoints.clone();
    let request = synvelis_project::PluginStateRestoreRequest {
        manifest: Some(manifest_name),
        project,
    };
    let mut state_session = PluginStateSession::new(binding.port, plugin_store);
    let mut plan =
        match state_session.prepare_restore_with_policy(&request, StateQualityPolicy::Standard) {
            Ok(plan) => plan,
            Err(synvelis_project::PluginStateError::Manifest(_)) => finish!(
                ProjectEngineStateRestoreVerdict::Failed,
                ProjectEngineStateRestoreSelection::Selected,
                ProjectEngineStateRestoreAdmission::ManifestInvalid,
                ProjectEngineStateRestoreExecution::NotAttempted,
                ProjectEngineStateRestoreFailureReason::ManifestInvalid
            ),
            Err(_error) => finish!(
                ProjectEngineStateRestoreVerdict::Failed,
                ProjectEngineStateRestoreSelection::Selected,
                ProjectEngineStateRestoreAdmission::StoreFailed,
                ProjectEngineStateRestoreExecution::NotAttempted,
                ProjectEngineStateRestoreFailureReason::StoreFailed
            ),
        };
    remove_duplicate_authored_restore_records(project, &mut plan);
    base.admission = ProjectEngineStateRestoreAdmission::StandardPlanned;
    base.missing_states.clone_from(&plan.missing_states);
    if plan.records.is_empty()
        && plan.missing_states.is_empty()
        && let Some(attached) = authored_only_restore_receipt(app, base.clone())
    {
        return undo_redo_state_restore(facts, attached);
    }
    let records = capture.execute_restore_plan(project, generation, &endpoints, &plan);
    base.atomicity = if records.iter().any(|record| {
        record.lifecycle_stage != ProjectEngineStateRestoreLifecycleStage::NotAttempted
    }) {
        ProjectEngineStateRestoreAtomicity::NonAtomicRollbackUnavailable
    } else {
        ProjectEngineStateRestoreAtomicity::NotApplicable
    };
    let state_restore = finalize_state_restore_execution(base, records);
    undo_redo_state_restore(facts, state_restore)
}

/// Re-attaches production routing after `project.new`/`project.open`
/// when the process boundary installed a rebuildable policy. This is
/// the single orchestration point for project-switch recomposition; the
/// app operation owns project/store replacement and this composition
/// root owns runtime pairing. A missing policy means the caller used a
/// one-shot/test composition and receives no fabricated receipt.
#[must_use]
#[allow(clippy::too_many_lines)] // rebuild/attach/state-restore receipt integration を一責務境界へ線形化する
pub fn reattach_product_routing_after_project_switch(
    app: &mut SynvelisApp,
    operation: ProjectEngineReattachOperation,
) -> Option<ProjectEngineReattachReceipt> {
    let policy = app.product_routing_reattach_policy()?;
    let Ok(composition) = policy.rebuild_plugins() else {
        return Some(ProjectEngineReattachReceipt::failed(
            app,
            operation,
            ProjectEngineRegistryRebuildOutcome::Failed,
            ProjectEngineMediaRootState::NotEvaluated,
            ProjectEngineReattachFailureReason::RegistryRebuildFailed,
        ));
    };
    let registry_rebuild = if composition.registration_count() == 0 {
        ProjectEngineRegistryRebuildOutcome::Empty
    } else {
        ProjectEngineRegistryRebuildOutcome::Rebuilt
    };
    let Some(bundle_path) = app.bundle_path.clone() else {
        return Some(ProjectEngineReattachReceipt::failed(
            app,
            operation,
            registry_rebuild,
            ProjectEngineMediaRootState::Unavailable,
            ProjectEngineReattachFailureReason::MediaRootUnavailable,
        ));
    };
    let media_root = PathBuf::from(bundle_path).join("media");
    if !product_media_root_available(&media_root) {
        return Some(ProjectEngineReattachReceipt::failed(
            app,
            operation,
            registry_rebuild,
            ProjectEngineMediaRootState::Unavailable,
            ProjectEngineReattachFailureReason::MediaRootUnavailable,
        ));
    }
    let Ok(mut engine) = compose_product_engine(app, media_root, composition) else {
        return Some(ProjectEngineReattachReceipt::failed(
            app,
            operation,
            registry_rebuild,
            ProjectEngineMediaRootState::Available,
            ProjectEngineReattachFailureReason::CompositionFailed,
        ));
    };

    // Catch-up publication is required because a freshly constructed
    // engine has no publish history: revision equality cannot become a
    // semantic no-op here. Publish remains non-RT evidence; endpoint
    // state below never upgrades it to Active without RT observation.
    {
        let session = app.workspace().session();
        engine.on_project_revision_for_owner(
            session.project(),
            session.revision(),
            &session.controller().baseline_identity(),
        );
    }
    let state_restore = restore_plugin_state_at_attach(app, operation, registry_rebuild);
    app.set_last_plugin_state_restore(state_restore.clone());

    let activation = engine.receipt();
    let (generation, endpoint_state) = activation.as_ref().map_or(
        (None, ProjectEngineEndpointState::NotPublished),
        |receipt| match &receipt.state {
            RoutingActivationState::Published { generation, .. } => (
                Some(*generation),
                ProjectEngineEndpointState::PublishedInactive,
            ),
            RoutingActivationState::Active { generation, .. } => {
                (Some(*generation), ProjectEngineEndpointState::Active)
            }
            _ => (None, ProjectEngineEndpointState::NotPublished),
        },
    );
    let endpoint_count = generation.map_or(0, |generation| {
        engine.plugin_state_handles(generation).len()
    });
    let revision_publish = match activation.as_ref().map(|receipt| &receipt.state) {
        Some(RoutingActivationState::Published { .. } | RoutingActivationState::Active { .. }) => {
            ProjectEngineRevisionPublishState::Published
        }
        Some(RoutingActivationState::Failed { .. } | RoutingActivationState::Blocked { .. }) => {
            ProjectEngineRevisionPublishState::Failed
        }
        _ if engine.last_prepare_error().is_some() => ProjectEngineRevisionPublishState::Failed,
        _ => ProjectEngineRevisionPublishState::NotPublished,
    };
    let publish_failed = matches!(
        revision_publish,
        ProjectEngineRevisionPublishState::Failed | ProjectEngineRevisionPublishState::NotPublished
    );
    Some(ProjectEngineReattachReceipt {
        operation,
        outcome: if publish_failed {
            ProjectEngineReattachOutcome::Degraded
        } else {
            ProjectEngineReattachOutcome::Attached
        },
        registry_rebuild,
        media_root: ProjectEngineMediaRootState::Available,
        engine_attached: true,
        revision_publish,
        generation,
        endpoint_state,
        endpoint_count,
        report_drain: pairing_state(app.control_report_drain.is_some()),
        capture_composition: pairing_state(app.plugin_state_capture.is_some()),
        plugin_editor_host: pairing_state(app.composition_plugin_editor_host_installed()),
        failure_reason: publish_failed
            .then_some(ProjectEngineReattachFailureReason::InitialRevisionPublishFailed),
        state_restore,
    })
}

static NEXT_PRODUCT_RUNTIME_INSTANCE: AtomicU64 = AtomicU64::new(1);

/// Product engine geometry — 48 kHz/stereo/256-frame Realtime build,
/// fresh process-local runtime instance, fixed epoch/config generation. Matches the native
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
        runtime_instance: RuntimeInstanceId(
            NEXT_PRODUCT_RUNTIME_INSTANCE.fetch_add(1, Ordering::Relaxed),
        ),
        device_clock_epoch: RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruviform_audio_core::ChannelLayout;
    use ruviform_plugin_core::{
        BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventList,
        Plugin, PluginDescriptor, PluginProcessor, PrepareError, ProcessContext, ProcessResult,
        TransportInfo, erase,
    };
    use synvelis_project::{
        PluginInstanceId, PluginInstanceIdentity, PluginRef, Processor, ProjectId,
    };

    #[test]
    fn sdk_v20_editor_errors_preserve_terminal_attribution() {
        assert_eq!(
            map_host_error(HostError::CommandTimeout),
            EditorOpError::HostLost
        );
        assert_eq!(
            map_host_error(HostError::WindowLost),
            EditorOpError::WindowLost
        );
        assert_eq!(map_host_error(HostError::Ipc), EditorOpError::Io);
        assert_eq!(
            map_host_error(HostError::PluginFailed),
            EditorOpError::Plugin
        );

        let ops = SharedHostEditorOps {
            host: Rc::new(RefCell::new(PluginHost::new())),
            instance: PluginHandle::new(0, 1),
            redeem: Box::new(|_| Err(EditorOpError::LeaseRejected)),
            opened_capabilities: None,
        };
        assert!(ops.instance_lifecycle_reader(ops.instance).is_none());
        assert!(
            ops.instance_lifecycle_reader(PluginHandle::new(0, 2))
                .is_none()
        );
    }

    fn instantiate_editor_fixture(host: &Rc<RefCell<PluginHost>>, id: &str) -> PluginHandle {
        let mut host = host.borrow_mut();
        let HostReply::Instantiated { handle } = host
            .execute(HostCommand::Instantiate {
                plugin_id: id.into(),
            })
            .expect("same-SDK L1 instantiate")
        else {
            panic!("expected minted instance");
        };
        host.execute(HostCommand::Initialize { handle }).unwrap();
        handle
    }

    fn open_shared_host_fixture_editor(
        host: &Rc<RefCell<PluginHost>>,
        handle: PluginHandle,
        sessions: &mut ruviform_plugin_host::PluginEditorSessions,
    ) -> PluginEditorSessionId {
        let session_id = sessions.begin_session(handle).unwrap();
        let mut ops =
            crate::plugin_dock::bridge_editor_ops_for_test(Box::new(SharedHostEditorOps {
                host: Rc::clone(host),
                instance: handle,
                // Logical ownership is checked; no fake token is passed
                // through to a floating HWND.
                redeem: Box::new(|_| Ok(ruviform_plugin_core::ParentLease::new(1, 0xFEED))),
                opened_capabilities: None,
            }));
        assert!(
            ops.instance_lifecycle_reader(PluginHandle::new(
                handle.slot(),
                handle.generation().wrapping_add(1)
            ))
            .is_none()
        );
        let session = sessions.session_mut(session_id).unwrap();
        session
            .open(
                &mut ops,
                &ParentSlotLease::new(1),
                EditorSize {
                    width: 320.0,
                    height: 240.0,
                },
                AttachMode::Floating,
            )
            .unwrap();
        assert_eq!(
            session.drain_events(),
            [ruviform_plugin_host::EditorSessionEvent::Attached {
                mode: AttachMode::Floating
            }]
        );
        session_id
    }

    fn test_real_shared_lifecycle_reader(spec: OutOfProcessSpec) {
        use ruviform_plugin_host::{
            EditorSessionEvent, EditorSessionState, PluginEditorSessions, SessionFailCause,
        };
        use std::time::{Duration, Instant};

        let id = spec.descriptor.id;
        let host = Rc::new(RefCell::new(PluginHost::new()));
        host.borrow_mut().register_out_of_process(spec).unwrap();
        let handle = instantiate_editor_fixture(&host, id);
        let sibling = instantiate_editor_fixture(&host, id);
        let mut sessions = PluginEditorSessions::new();
        let session_id = open_shared_host_fixture_editor(&host, handle, &mut sessions);
        let sibling_id = open_shared_host_fixture_editor(&host, sibling, &mut sessions);

        // Kill the *actual* child. Simulate another observer consuming
        // its queue event before the product's driver tick/drain.
        host.borrow_mut().kill_child(handle).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let notification = host.borrow_mut().try_recv_notification();
            if matches!(notification, Some(HostNotification::InstanceFailed { handle: lost, .. }) if lost == handle)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "actual child exit notification missing"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        sessions.tick_all();
        let session = sessions.session_mut(session_id).unwrap();
        assert_eq!(
            session.drain_events(),
            [EditorSessionEvent::Terminated {
                cause: SessionFailCause::HostLost
            }]
        );
        assert_eq!(session.state(), EditorSessionState::Closed);
        assert_eq!(session.drain_events(), [] as [EditorSessionEvent; 0]);
        assert_eq!(sessions.session_for_instance(handle), None);
        assert_eq!(
            host.borrow().lifecycle_state(sibling),
            Some(LifecycleState::Initialized)
        );
        assert_eq!(
            sessions.session_mut(sibling_id).unwrap().state(),
            EditorSessionState::Attached {
                mode: AttachMode::Floating
            }
        );
        let mut sibling_ops =
            crate::plugin_dock::bridge_editor_ops_for_test(Box::new(SharedHostEditorOps {
                host: Rc::clone(&host),
                instance: sibling,
                redeem: Box::new(|_| Err(EditorOpError::LeaseRejected)),
                opened_capabilities: None,
            }));
        sessions
            .session_mut(sibling_id)
            .unwrap()
            .close(&mut sibling_ops)
            .unwrap();
        assert_eq!(
            sessions.session_mut(sibling_id).unwrap().drain_events(),
            [EditorSessionEvent::Closed]
        );
        for h in [handle, sibling] {
            host.borrow_mut()
                .execute(HostCommand::Destroy { handle: h })
                .unwrap();
        }
    }

    #[test]
    #[ignore = "requires the same-lock Ruviform l1-test-worker executable"]
    fn sdk_v20_worker_editor_session_observes_child_death() {
        let descriptor = PluginDescriptor {
            id: "org.ruviform.test.l1-test-worker",
            name: "L1 Test Worker",
            vendor: "Ruviform",
            version: "0.1.0",
            features: &[],
        };
        let mut spec = OutOfProcessSpec::new(
            descriptor,
            std::env::var_os("SYNVELIS_RF_L1_TEST_WORKER").expect("same-lock worker path"),
        );
        spec.args.push("--gui-capable".into());
        spec.isolation = ruviform_plugin_host::OutOfProcessIsolation::Dedicated;
        test_real_shared_lifecycle_reader(spec);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the same-lock Ruviform native GUI fixture runner"]
    fn sdk_v20_native_editor_session_observes_child_death() {
        let descriptor = PluginDescriptor {
            id: "dev.ruviform.mock.gui",
            name: "Gui",
            vendor: "Ruviform",
            version: "1.0.0",
            features: &["test-fixture"],
        };
        let mut spec = OutOfProcessSpec::new(
            descriptor,
            std::env::var_os("SYNVELIS_RF_NATIVE_GUI_RUNNER")
                .expect("same-lock native runner path"),
        );
        spec.isolation = ruviform_plugin_host::OutOfProcessIsolation::Dedicated;
        test_real_shared_lifecycle_reader(spec);
    }

    fn plugin(capability_revision: u64) -> PluginRef {
        PluginRef {
            descriptor: "org.synvelis.test.same-instance".into(),
            version: "0.1.0".into(),
            capability_revision,
        }
    }

    fn insert_project_instance(
        project: &mut Project,
        processor: ProcessorId,
        stable_id: u64,
        plugin: PluginRef,
    ) {
        project.routing.processors.insert(
            processor,
            Processor {
                id: processor,
                name: "p".into(),
                binding: ProcessorBinding::Resolved(plugin.clone()),
                port_ids: Vec::new(),
            },
        );
        project.plugin_instances.watermark = project.plugin_instances.watermark.max(stable_id + 1);
        project.plugin_instances.instances.insert(
            processor,
            PluginInstanceIdentity {
                id: PluginInstanceId::new(stable_id),
                plugin,
                authored_state: None,
            },
        );
    }

    fn project_with_instance(processor: ProcessorId, stable_id: u64, plugin: PluginRef) -> Project {
        let mut project = Project::new(ProjectId::new(1), "same-instance-test");
        insert_project_instance(&mut project, processor, stable_id, plugin);
        project
    }

    #[test]
    fn authored_prestart_state_does_not_hide_newer_exact_save_or_corruption() {
        use synvelis_project::plugin_state::{
            InMemoryPluginStateStore, PluginStateExternalDependencyEvidence,
            PluginStateFailureKind, PluginStateRestoreOutcome, PluginStateRestorePlan,
            PluginStateRestorePlanAction, PluginStateRestorePlanRecord, StateCaptureQuality,
        };
        use synvelis_project::preset_state::{
            PluginPresetStateRef, Vst3PresetStateLayout, Vst3PresetStateTarget,
        };
        let ids = [1, 2, 3, 4, 5, 6].map(ProcessorId::new);
        let [
            duplicate,
            later,
            corrupt,
            authored_missing,
            legacy_missing,
            legacy,
        ] = ids;
        let mut project = Project::new(ProjectId::new(1), "restore precedence");
        let mut store = InMemoryPluginStateStore::new();
        for (index, processor) in ids.into_iter().enumerate() {
            insert_project_instance(
                &mut project,
                processor,
                100 + u64::try_from(index).unwrap(),
                plugin(0),
            );
            if index < 4 {
                let owner = project
                    .plugin_instances
                    .instances
                    .get_mut(&processor)
                    .unwrap();
                owner.authored_state = Some(
                    PluginPresetStateRef::stage(
                        &mut store,
                        Vst3PresetStateTarget {
                            project_id: project.project_id,
                            processor,
                            instance: owner.id,
                            plugin: owner.plugin.clone(),
                            artifact_digest: ContentDigest::sha256(b"artifact"),
                            class_id: [2; 16],
                            layout: Vst3PresetStateLayout::Single,
                        },
                        b"original bytes",
                    )
                    .unwrap(),
                );
            }
        }
        let record = |processor_id, action| PluginStateRestorePlanRecord {
            processor_id,
            action,
            external_dependencies: PluginStateExternalDependencyEvidence::Unknown,
            capture_quality: Some(StateCaptureQuality::Quiescent),
        };
        let payload = |bytes: &[u8]| PluginStateRestorePlanAction::Apply {
            bytes: bytes.to_vec(),
        };
        let mut plan = PluginStateRestorePlan {
            manifest_name: "correlated exact head".into(),
            manifest_digest: ContentDigest::sha256(b"manifest"),
            records: vec![
                record(duplicate, payload(b"original bytes")),
                record(later, payload(b"newer saved bytes")),
                record(
                    corrupt,
                    PluginStateRestorePlanAction::Skip {
                        outcome: PluginStateRestoreOutcome::Failed {
                            kind: PluginStateFailureKind::Corrupt,
                        },
                    },
                ),
                record(legacy, payload(b"original bytes")),
            ],
            missing_states: vec![authored_missing, legacy_missing],
        };
        let expected = plan.records[1..].to_vec();
        remove_duplicate_authored_restore_records(&project, &mut plan);
        assert_eq!(plan.records, expected);
        assert_eq!(plan.missing_states, [legacy_missing]);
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

    struct MockPublishedPluginStateEndpoints {
        generation: u64,
        control_generation: u64,
        endpoints: Vec<PluginStateEndpoint>,
        enumeration: Option<Result<ParameterEnumerationStatus, HostError>>,
    }

    impl PublishedPluginStateEndpoints for MockPublishedPluginStateEndpoints {
        fn active_plugin_state_endpoints(&self) -> Option<(u64, Vec<PluginStateEndpoint>)> {
            Some((self.generation, self.endpoints.clone()))
        }

        fn attach_plugin_state_endpoints(&self) -> Option<(u64, Vec<PluginStateEndpoint>)> {
            Some((self.generation, self.endpoints.clone()))
        }

        fn control_generation(&self) -> Option<u64> {
            Some(self.control_generation)
        }

        fn reenumerate_parameters(
            &self,
            _project: &Project,
            _processor: ProcessorId,
        ) -> Option<Result<ParameterEnumerationStatus, HostError>> {
            self.enumeration.clone()
        }
    }

    fn capture_with_mock_endpoints(
        generation: u64,
        control_generation: u64,
        endpoints: Vec<PluginStateEndpoint>,
    ) -> PluginStateCaptureComposition {
        capture_with_mock_endpoints_status(
            generation,
            control_generation,
            endpoints,
            ParameterEnumerationStatus::Unsupported,
        )
    }

    fn capture_with_mock_endpoints_status(
        generation: u64,
        control_generation: u64,
        endpoints: Vec<PluginStateEndpoint>,
        enumeration_status: ParameterEnumerationStatus,
    ) -> PluginStateCaptureComposition {
        capture_with_mock_endpoints_result(
            generation,
            control_generation,
            endpoints,
            Some(Ok(enumeration_status)),
        )
    }

    fn capture_with_mock_endpoints_result(
        generation: u64,
        control_generation: u64,
        endpoints: Vec<PluginStateEndpoint>,
        enumeration: Option<Result<ParameterEnumerationStatus, HostError>>,
    ) -> PluginStateCaptureComposition {
        PluginStateCaptureComposition {
            host: Rc::new(RefCell::new(PluginHost::new())),
            endpoints: Rc::new(MockPublishedPluginStateEndpoints {
                generation,
                control_generation,
                endpoints,
                enumeration,
            }),
            certified_ranges: CertifiedRangeActivations::default(),
            geometry: synvelis_player::lowering::EngineConfig {
                sample_rate: 48_000,
                channels: 2,
                block_frames: 256,
            },
            restore_coverage_extra_processors: Vec::new(),
            preset_candidate_routes: BTreeMap::new(),
        }
    }

    const UNIT_STATE_BUSES: [BusDescriptor; 2] = [
        BusDescriptor {
            direction: BusDirection::Input,
            layout: ChannelLayout::Stereo,
            name: "In",
            role: BusRole::Main,
            enabled: true,
        },
        BusDescriptor {
            direction: BusDirection::Output,
            layout: ChannelLayout::Stereo,
            name: "Out",
            role: BusRole::Main,
            enabled: true,
        },
    ];

    struct UnitStatePlugin {
        restored: Rc<RefCell<Vec<Vec<u8>>>>,
    }

    impl PluginProcessor for UnitStatePlugin {
        fn prepare(
            &mut self,
            _config: &ProcessConfig,
            _context: &mut ProcessContext,
        ) -> Result<(), PrepareError> {
            Ok(())
        }

        fn process<I, O>(
            &mut self,
            _inputs: &[I],
            _outputs: &mut [O],
            _events: EventList<'_>,
            _transport: Option<TransportInfo>,
            _context: &mut ProcessContext,
        ) -> ProcessResult
        where
            I: BufferView,
            O: BufferViewMut,
        {
            ProcessResult::CONTINUE
        }
    }

    impl Plugin for UnitStatePlugin {
        fn descriptor(&self) -> PluginDescriptor {
            PluginDescriptor {
                id: "org.synvelis.test.composition-state",
                name: "composition-state",
                vendor: "Synvelis",
                version: "0.1.0",
                features: &[],
            }
        }

        fn params(&self) -> &[ParamInfo] {
            &[]
        }

        fn buses(&self) -> Option<&[BusDescriptor]> {
            Some(&UNIT_STATE_BUSES)
        }

        fn restore_state(&mut self, state: &[u8]) -> Result<(), HostError> {
            self.restored.borrow_mut().push(state.to_vec());
            Ok(())
        }

        fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
            Ok(b"unit-state".to_vec())
        }
    }

    struct UnitStateFactory {
        restored: Rc<RefCell<Vec<Vec<u8>>>>,
    }

    impl PluginFactory for UnitStateFactory {
        fn descriptor(&self) -> PluginDescriptor {
            PluginDescriptor {
                id: "org.synvelis.test.composition-state",
                name: "composition-state",
                vendor: "Synvelis",
                version: "0.1.0",
                features: &[],
            }
        }

        fn create(&self) -> Box<dyn ErasedPlugin> {
            erase(UnitStatePlugin {
                restored: Rc::clone(&self.restored),
            })
        }
    }

    type ProcessingStateInstance = (
        Rc<RefCell<PluginHost>>,
        PluginHandle,
        Rc<RefCell<Vec<Vec<u8>>>>,
    );

    fn host_with_processing_state_instance() -> ProcessingStateInstance {
        let restored = Rc::new(RefCell::new(Vec::new()));
        let mut host = PluginHost::new();
        host.register_factory(Box::new(UnitStateFactory {
            restored: Rc::clone(&restored),
        }));
        let handle = match host.execute(HostCommand::Instantiate {
            plugin_id: "org.synvelis.test.composition-state".into(),
        }) {
            Ok(HostReply::Instantiated { handle }) => handle,
            other => panic!("instantiate failed: {other:?}"),
        };
        for command in [
            HostCommand::Initialize { handle },
            HostCommand::Activate {
                handle,
                config: ProcessConfig::new(SampleRate::new(48_000).unwrap(), 1, 64).unwrap(),
            },
            HostCommand::StartProcessing { handle },
        ] {
            match host.execute(command) {
                Ok(HostReply::Ok) => {}
                other => panic!("host lifecycle command failed: {other:?}"),
            }
        }
        (Rc::new(RefCell::new(host)), handle, restored)
    }

    fn restore_plan_record(
        processor: ProcessorId,
        bytes: Vec<u8>,
    ) -> synvelis_project::plugin_state::PluginStateRestorePlanRecord {
        synvelis_project::plugin_state::PluginStateRestorePlanRecord {
            processor_id: processor,
            action: synvelis_project::plugin_state::PluginStateRestorePlanAction::Apply { bytes },
            external_dependencies:
                synvelis_project::plugin_state::PluginStateExternalDependencyEvidence::Unknown,
            capture_quality: Some(synvelis_project::StateCaptureQuality::Coordinated),
        }
    }

    fn restore_plan(
        records: Vec<synvelis_project::plugin_state::PluginStateRestorePlanRecord>,
    ) -> synvelis_project::plugin_state::PluginStateRestorePlan {
        synvelis_project::plugin_state::PluginStateRestorePlan {
            manifest_name: "composition-unit-restore-plan".into(),
            manifest_digest: ContentDigest::sha256(b"composition-unit-restore-plan"),
            records,
            missing_states: Vec::new(),
        }
    }

    #[test]
    fn restore_endpoint_absence_is_typed_unavailable_before_lifecycle() {
        let processor = ProcessorId::new(7);
        let project = project_with_instance(processor, 42, plugin(0));
        let (host, handle, restored) = host_with_processing_state_instance();
        let endpoints = vec![PluginStateEndpoint { processor, handle }];
        let plan = restore_plan(vec![restore_plan_record(processor, b"state".to_vec())]);
        let mut absent = capture_with_mock_endpoints(9, 9, Vec::new());
        absent.host = Rc::clone(&host);

        let records = absent.execute_restore_plan(&project, 9, &[], &plan);

        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(
            record.outcome,
            ProjectEngineStateRestoreRecordOutcome::EndpointUnavailable
        );
        assert_eq!(
            record.lifecycle_stage,
            ProjectEngineStateRestoreLifecycleStage::NotAttempted
        );
        assert_eq!(
            record.parameter_enumeration,
            ProjectEngineStateRestoreParameterEnumeration::NotAttempted
        );
        assert_eq!(
            record.endpoint_rejection,
            Some(ProjectEngineStateRestoreEndpointRejection::EndpointAbsent)
        );
        assert!(
            restored.borrow().is_empty(),
            "endpoint-absent bytes reached the independent restore hook log: {:?}",
            restored.borrow()
        );

        let mut available = capture_with_mock_endpoints(9, 9, endpoints.clone());
        available.host = host;
        let control = available.execute_restore_plan(&project, 9, &endpoints, &plan);
        assert_eq!(
            control[0].lifecycle_stage,
            ProjectEngineStateRestoreLifecycleStage::Completed
        );
        assert_eq!(
            restored.borrow().as_slice(),
            &[b"state".to_vec()],
            "positive control must prove the independent byte log is live"
        );
    }

    #[test]
    fn multi_record_endpoint_partial_applies_only_available_bytes() {
        let applied_processor = ProcessorId::new(7);
        let unavailable_processor = ProcessorId::new(8);
        let mut project = project_with_instance(applied_processor, 42, plugin(0));
        insert_project_instance(&mut project, unavailable_processor, 43, plugin(0));
        let (host, handle, restored) = host_with_processing_state_instance();
        let endpoints = vec![PluginStateEndpoint {
            processor: applied_processor,
            handle,
        }];
        let plan = restore_plan(vec![
            restore_plan_record(applied_processor, b"applied-state".to_vec()),
            restore_plan_record(unavailable_processor, b"unavailable-state".to_vec()),
        ]);
        let mut capture = capture_with_mock_endpoints(9, 9, endpoints.clone());
        capture.host = host;

        let records = capture.execute_restore_plan(&project, 9, &endpoints, &plan);

        assert_eq!(records.len(), 2);
        assert_eq!(
            records[0].outcome,
            ProjectEngineStateRestoreRecordOutcome::Applied
        );
        assert_eq!(
            records[0].lifecycle_stage,
            ProjectEngineStateRestoreLifecycleStage::Completed
        );
        assert_eq!(
            records[1].outcome,
            ProjectEngineStateRestoreRecordOutcome::EndpointUnavailable
        );
        assert_eq!(
            records[1].lifecycle_stage,
            ProjectEngineStateRestoreLifecycleStage::NotAttempted
        );
        assert_eq!(
            records[1].endpoint_rejection,
            Some(ProjectEngineStateRestoreEndpointRejection::EndpointAbsent)
        );
        assert_eq!(
            restored.borrow().as_slice(),
            &[b"applied-state".to_vec()],
            "independent byte log must contain only the endpoint-available record: {:?}",
            restored.borrow()
        );
        assert!(
            !restored.borrow().contains(&b"unavailable-state".to_vec()),
            "endpoint-unavailable bytes reached a restore hook: {:?}",
            restored.borrow()
        );

        let receipt = finalize_state_restore_execution(
            ProjectEngineStateRestoreReceipt::not_attempted(ProjectEngineReattachOperation::Reload),
            records,
        );
        assert_eq!(receipt.verdict, ProjectEngineStateRestoreVerdict::Degraded);
        assert_eq!(
            receipt.execution,
            ProjectEngineStateRestoreExecution::Partial
        );
        assert_eq!(
            receipt.failure_reason,
            Some(ProjectEngineStateRestoreFailureReason::PartialRestore)
        );
        assert_ne!(receipt.verdict, ProjectEngineStateRestoreVerdict::Restored);
        assert!(
            receipt.failure_causes.iter().any(|cause| matches!(
                cause,
                ProjectEngineStateRestoreFailureCause::EndpointRejected {
                    processor_id,
                    rejection: ProjectEngineStateRestoreEndpointRejection::EndpointAbsent,
                } if *processor_id == unavailable_processor
            )),
            "endpoint-unavailable exact cause missing: {:?}",
            receipt.failure_causes
        );
    }

    #[test]
    fn stale_control_generation_blocks_bytes_before_lifecycle() {
        let processor = ProcessorId::new(7);
        let project = project_with_instance(processor, 42, plugin(0));
        let (host, handle, restored) = host_with_processing_state_instance();
        let endpoints = vec![PluginStateEndpoint { processor, handle }];
        let mut stale = capture_with_mock_endpoints(9, 10, endpoints.clone());
        stale.host = Rc::clone(&host);
        let record = stale.execute_restore_record(
            &project,
            9,
            &endpoints,
            &restore_plan_record(processor, b"state".to_vec()),
        );

        assert_eq!(
            record.outcome,
            ProjectEngineStateRestoreRecordOutcome::EndpointUnavailable
        );
        assert_eq!(
            record.lifecycle_stage,
            ProjectEngineStateRestoreLifecycleStage::NotAttempted
        );
        assert_eq!(
            record.endpoint_rejection,
            Some(ProjectEngineStateRestoreEndpointRejection::ControlGenerationMismatch)
        );
        assert!(restored.borrow().is_empty());

        let mut matching = capture_with_mock_endpoints(9, 9, endpoints.clone());
        matching.host = host;
        let control = matching.execute_restore_record(
            &project,
            9,
            &endpoints,
            &restore_plan_record(processor, b"state".to_vec()),
        );
        assert_eq!(
            control.lifecycle_stage,
            ProjectEngineStateRestoreLifecycleStage::Completed
        );
        assert_eq!(restored.borrow().as_slice(), &[b"state".to_vec()]);
    }

    #[test]
    fn non_current_post_restore_enumeration_applies_bytes_but_is_degraded() {
        let processor = ProcessorId::new(7);
        let project = project_with_instance(processor, 42, plugin(0));
        let (host, handle, restored) = host_with_processing_state_instance();
        let endpoints = vec![PluginStateEndpoint { processor, handle }];
        let mut capture = capture_with_mock_endpoints_status(
            9,
            9,
            endpoints.clone(),
            ParameterEnumerationStatus::Unsupported,
        );
        capture.host = host;

        let record = capture.execute_restore_record(
            &project,
            9,
            &endpoints,
            &restore_plan_record(processor, b"state".to_vec()),
        );

        assert_eq!(
            record.outcome,
            ProjectEngineStateRestoreRecordOutcome::Applied
        );
        assert_eq!(
            record.lifecycle_stage,
            ProjectEngineStateRestoreLifecycleStage::Completed
        );
        assert_eq!(
            record.parameter_enumeration,
            ProjectEngineStateRestoreParameterEnumeration::Unsupported
        );
        assert_eq!(restored.borrow().as_slice(), &[b"state".to_vec()]);

        let receipt = finalize_state_restore_execution(
            ProjectEngineStateRestoreReceipt::not_attempted(ProjectEngineReattachOperation::Reload),
            vec![record],
        );
        assert_eq!(receipt.verdict, ProjectEngineStateRestoreVerdict::Degraded);
        assert_eq!(
            receipt.execution,
            ProjectEngineStateRestoreExecution::Degraded
        );
        assert_eq!(
            receipt.failure_reason,
            Some(ProjectEngineStateRestoreFailureReason::ParameterEnumerationDegraded)
        );
        assert!(
            receipt.failure_causes.iter().any(|cause| matches!(
                cause,
                ProjectEngineStateRestoreFailureCause::ParameterEnumerationDegraded {
                    status: ProjectEngineStateRestoreParameterEnumeration::Unsupported,
                    ..
                }
            )),
            "parameter degradation cause missing: {:?}",
            receipt.failure_causes
        );
    }

    fn published_enumeration_statuses() -> (
        ParameterEnumerationStatus,
        ParameterEnumerationStatus,
        ParameterEnumerationStatus,
    ) {
        use ruviform_plugin_core::{ParameterGenerationTracker, ParameterInvalidationReason};

        let mut tracker = ParameterGenerationTracker::new();
        tracker
            .publish(Vec::new())
            .expect("empty valid publication");
        let current = tracker.status().clone();
        tracker.invalidate_structural(ParameterInvalidationReason::StructuralChange);
        let invalidated = tracker.status().clone();
        let unknown = ParameterGenerationTracker::new().status().clone();
        (current, invalidated, unknown)
    }

    type MockEnumerationExecution = (
        ProjectEngineStateRestoreRecordReceipt,
        Rc<RefCell<Vec<Vec<u8>>>>,
        Rc<RefCell<PluginHost>>,
        PluginHandle,
    );

    fn execute_mock_enumeration_case(
        enumeration: Option<Result<ParameterEnumerationStatus, HostError>>,
    ) -> MockEnumerationExecution {
        let processor = ProcessorId::new(7);
        let project = project_with_instance(processor, 42, plugin(0));
        let (host, handle, restored) = host_with_processing_state_instance();
        let endpoints = vec![PluginStateEndpoint { processor, handle }];
        let mut capture = capture_with_mock_endpoints_result(9, 9, endpoints.clone(), enumeration);
        capture.host = Rc::clone(&host);
        let record = capture.execute_restore_record(
            &project,
            9,
            &endpoints,
            &restore_plan_record(processor, b"state".to_vec()),
        );
        (record, restored, host, handle)
    }

    #[test]
    fn invalidated_post_restore_enumeration_applies_bytes_but_is_degraded() {
        let (_current, invalidated, _unknown) = published_enumeration_statuses();
        let (record, restored, _host, _handle) =
            execute_mock_enumeration_case(Some(Ok(invalidated)));

        assert_eq!(
            record.outcome,
            ProjectEngineStateRestoreRecordOutcome::Applied
        );
        assert_eq!(
            record.parameter_enumeration,
            ProjectEngineStateRestoreParameterEnumeration::Invalidated
        );
        assert_eq!(restored.borrow().as_slice(), &[b"state".to_vec()]);
        let receipt = finalize_state_restore_execution(
            ProjectEngineStateRestoreReceipt::not_attempted(ProjectEngineReattachOperation::Reload),
            vec![record],
        );
        assert_eq!(receipt.verdict, ProjectEngineStateRestoreVerdict::Degraded);
        assert_eq!(
            receipt.failure_reason,
            Some(ProjectEngineStateRestoreFailureReason::ParameterEnumerationDegraded)
        );
    }

    #[test]
    fn unknown_post_restore_enumeration_applies_bytes_but_is_degraded() {
        let (_current, _invalidated, unknown) = published_enumeration_statuses();
        let (record, restored, _host, _handle) = execute_mock_enumeration_case(Some(Ok(unknown)));

        assert_eq!(
            record.outcome,
            ProjectEngineStateRestoreRecordOutcome::Applied
        );
        assert_eq!(
            record.parameter_enumeration,
            ProjectEngineStateRestoreParameterEnumeration::Unknown
        );
        assert_eq!(restored.borrow().as_slice(), &[b"state".to_vec()]);
        let receipt = finalize_state_restore_execution(
            ProjectEngineStateRestoreReceipt::not_attempted(ProjectEngineReattachOperation::Reload),
            vec![record],
        );
        assert_eq!(receipt.verdict, ProjectEngineStateRestoreVerdict::Degraded);
        assert_eq!(
            receipt.failure_reason,
            Some(ProjectEngineStateRestoreFailureReason::ParameterEnumerationDegraded)
        );
    }

    #[test]
    fn current_post_restore_enumeration_positive_control_is_not_degraded() {
        let (current, _invalidated, _unknown) = published_enumeration_statuses();
        let (record, restored, _host, _handle) = execute_mock_enumeration_case(Some(Ok(current)));

        assert_eq!(
            record.outcome,
            ProjectEngineStateRestoreRecordOutcome::Applied
        );
        assert_eq!(
            record.parameter_enumeration,
            ProjectEngineStateRestoreParameterEnumeration::Current
        );
        assert_eq!(restored.borrow().as_slice(), &[b"state".to_vec()]);
        let receipt = finalize_state_restore_execution(
            ProjectEngineStateRestoreReceipt::not_attempted(ProjectEngineReattachOperation::Reload),
            vec![record],
        );
        assert_eq!(receipt.verdict, ProjectEngineStateRestoreVerdict::Restored);
        assert_eq!(
            receipt.execution,
            ProjectEngineStateRestoreExecution::Applied
        );
        assert_eq!(receipt.failure_reason, None);
    }

    #[test]
    fn reenumerate_error_is_failed_enumeration_and_blocks_reactivation() {
        let (record, restored, host, handle) =
            execute_mock_enumeration_case(Some(Err(HostError::PluginFailed)));

        assert_eq!(
            record.outcome,
            ProjectEngineStateRestoreRecordOutcome::Failed
        );
        assert_eq!(
            record.lifecycle_stage,
            ProjectEngineStateRestoreLifecycleStage::ReenumerateParameters
        );
        assert_eq!(
            record.parameter_enumeration,
            ProjectEngineStateRestoreParameterEnumeration::Failed
        );
        assert_eq!(
            record.rollback,
            ProjectEngineStateRestoreRollback::Unavailable
        );
        assert_eq!(restored.borrow().as_slice(), &[b"state".to_vec()]);
        assert_eq!(
            host.borrow().lifecycle_state(handle),
            Some(LifecycleState::Initialized),
            "re-enumerate failure must stop before activate/start"
        );
    }

    fn record_receipt_with_pre_execution(
        outcome: synvelis_project::PluginStateRestoreOutcome,
    ) -> ProjectEngineStateRestoreRecordReceipt {
        ProjectEngineStateRestoreRecordReceipt {
            processor_id: ProcessorId::new(7),
            outcome: ProjectEngineStateRestoreRecordOutcome::PreExecutionSkipped,
            lifecycle_stage: ProjectEngineStateRestoreLifecycleStage::NotAttempted,
            parameter_enumeration: ProjectEngineStateRestoreParameterEnumeration::NotAttempted,
            pre_execution: Some(outcome),
            endpoint_rejection: None,
            capture_quality: None,
            rollback: ProjectEngineStateRestoreRollback::NotNeeded,
            parameter_notice_count: 0,
        }
    }

    #[test]
    fn pre_execution_exact_causes_map_to_distinct_top_level_reasons() {
        use synvelis_project::plugin_state::{
            PluginStateFailureKind, PluginStateRebindReason, PluginStateRestoreOutcome,
            PluginStateStoreOperation,
        };

        let cases = [
            (
                PluginStateRestoreOutcome::NeedsRebind {
                    reason: PluginStateRebindReason::VersionMismatch,
                },
                ProjectEngineStateRestoreFailureReason::BindingUnavailable,
            ),
            (
                PluginStateRestoreOutcome::Failed {
                    kind: PluginStateFailureKind::Missing,
                },
                ProjectEngineStateRestoreFailureReason::BlobMissing,
            ),
            (
                PluginStateRestoreOutcome::Failed {
                    kind: PluginStateFailureKind::Corrupt,
                },
                ProjectEngineStateRestoreFailureReason::BlobCorrupt,
            ),
            (
                PluginStateRestoreOutcome::StoreFailed {
                    operation: PluginStateStoreOperation::BlobRead,
                    kind: PluginStateFailureKind::PermissionDenied,
                },
                ProjectEngineStateRestoreFailureReason::StoreFailed,
            ),
        ];
        for (outcome, expected) in cases {
            let receipt = record_receipt_with_pre_execution(outcome);
            assert_eq!(
                exact_pre_execution_failure_reason(&[receipt]),
                Some(expected)
            );
        }
    }
}

#[cfg(test)]
mod preset_candidate_tests;

//! [`SynvelisApp`] — the product composition root.
//!
//! One `SynvelisApp` owns the one canonical `WorkspaceManager` →
//! `ProjectSession` → `ProjectController` chain plus the runtime-owner
//! slots (audio runtime, recorder, observability). Windows, frontends,
//! and headless callers never get their own project/session/engine —
//! they all reach this single instance through [`crate::AppService`].
//!
//! Per SV-GUI-01 scope the audio-runtime and recorder slots are
//! *declared* (so the composition shape is fixed and later issues
//! attach real runtimes without restructuring) but report
//! `unavailable` — the shell must surface that honestly instead of
//! implying playback/recording exists.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ruviform_io_file::{
    Durability, FileErrorKind, PublishEffect, PublishFailureKind, PublishMode, PublishOptions,
    StagedFile,
};
use ruviform_media_core::Rounding;
use ruviform_observability::logging::{HealthSnapshot, LoggingHealth, SinkDegraded};
use ruviform_observability::source::{
    CounterDescriptor, CounterSource, MetricSource, ObservationScope, ObservationUnit,
    ReportingHint,
};
use ruviform_observability::{Counter, counter};
use ruviform_ui::BackendReport;
use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::ipc::{ErrorBody, codes};
use ruviform_ui::view::{AttachEpoch, AttachEpochAllocator};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use synvelis_library::{CredentialResolver, GitVcsConfig, GitVcsProvider};
use synvelis_project::controller::history_provenance::{
    ManifestCandidate, ManifestScanEvidence, PluginStateProvenanceAnnotation,
    PluginStateSaveEvidence, ProvenanceAnnotationOutcome,
};
use synvelis_project::plugin_state::{
    PluginStateError, PluginStateStoreError, PluginStateStoreOperation,
};
use synvelis_project::vcs::{
    ProjectPath, VcsError, VcsHistoryAdapter, VcsHistoryBackend, VcsReadProvider,
};
use synvelis_project::{
    CaptureMode, ContentDigest, ControlEntityRef, CounterIdGenerator, DirectoryBundleStore,
    ParameterTargetId, PluginStateQualitySummary, PluginStateReceipt, PluginStateRecord,
    PluginStateSaveRequest, PluginStateSession, PpqnChangePreview, PpqnConversionPolicy,
    PpqnPreviewSite, Project, ProjectController, ProjectId, ProjectOp, ProjectRevision,
    ProjectStore, RelationDirection, SavedState, SmfError, SmfExportOptions, SmfFormat, SourceId,
    StateQualityPolicy, export_smf, parse_smf, preview_ppqn,
};
use synvelis_workspace::{
    ProjectSession, SignalFlowRuntimeEvidence, SignalFlowView, SignalFlowViewOptions, VcsSession,
    ViewType, WorkspaceManager, signal_flow_graph, vcs_history_view,
};

use crate::composition::{
    PluginStateCaptureComposition, PluginStateCoverageIssue, ProjectEngineStateRestoreReceipt,
    ProjectUndoRedoStateRestoreReceipt,
};
use crate::control_route::AppControlRoute;
use crate::engine::{SessionRoutingControl, SessionRoutingEngine};
use crate::error::AppError;
use crate::host::ShellWindowHost;
use crate::logging::InstallState;
use crate::midi_input::{LiveMidiInputOwner, LiveMidiInputPumpReport, LiveMidiInputStatus};
use crate::plugin_dock::{PluginDock, PluginDockSnapshot, PluginEditorHost};
use crate::revision::HOST_REVISION;
use crate::screens::{
    MainScreenState, RelationScreenState, SignalFlowScreenState, VcsScreenState,
    mixer_strip_targets,
};
use crate::ui_ops::UiOpsState;

#[path = "directory_backup.rs"]
mod directory_backup;
#[path = "random_hold_recipe.rs"]
mod random_hold_recipe;
#[path = "smpte_import.rs"]
pub(crate) mod smpte_import;

/// Crate version baked at build time — the app revision reported to
/// the frontend.
const APP_REVISION: &str = env!("CARGO_PKG_VERSION");

/// Placeholder `ProjectId` for the boot project — replaced on
/// `project.new`/`project.open`; identity inside a loaded project is
/// whatever the store snapshot carries.
const BOOT_PROJECT_ID: u128 = 0;

/// Node/edge bounds for the app's Signal Flow projection — larger
/// than the read model's own defaults so ordinary projects display
/// untruncated; overflow still reports `Truncated` honestly.
pub(crate) const SIGNAL_FLOW_MAX_NODES: usize = 256;
pub(crate) const SIGNAL_FLOW_MAX_EDGES: usize = 512;

/// Media rate of the seconds axis the project length is measured on.
/// Only resolves clip spans to whole frames; the seconds value does not
/// depend on it for musical clips.
pub(crate) const SEEK_MEDIA_RATE: u32 = 48_000;

/// The VCS-facing project file inside a project bundle — a single
/// file holding the canonical [`synvelis_project::SnapshotEnvelope`]
/// bytes the store's HEAD names. The `syn.vcs.*` committed/staged
/// endpoints resolve this repo-relative path through the bound
/// [`VcsHistoryBackend`]; it is refreshed on every save/open so it
/// can never lag the saved HEAD (VCS-04 backend wiring, synvelis#95).
pub(crate) const VCS_PROJECT_FILE: &str = "main.json";

/// Bundle sidecar carrying the PD-07 logical plugin-dock panel state —
/// the same HEAD-and-sidecar point-in-time pattern as `library-jobs.json`.
pub(crate) const PLUGIN_DOCKS_SIDECAR: &str = "plugin-docks.json";
const PLUGIN_DOCKS_FORMAT: &str = "synvelis-plugin-docks/1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginDockSidecarEntry {
    view_id: String,
    snapshot: PluginDockSnapshot,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PluginDocksSidecar {
    format: String,
    project_id: String,
    panels: Vec<PluginDockSidecarEntry>,
}

// ── TIM-04 plugin-state save receipt (synvelis#128 slice A) ──────────
//
// The app keeps one typed receipt for the most recent `syn.project.save`
// plugin-state attempt and serializes it verbatim into the
// `plugin_state` field of `project_info`. `saved = true` remains the
// project-snapshot fact only; nothing here upgrades BestEffort,
// Unsupported or failure outcomes into exactness.

/// Top-level status of one plugin-state save attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum PluginStateSaveStatus {
    /// A manifest was published (possibly with degraded/unsupported/
    /// failed records under `Standard` — read the summary).
    Published,
    /// No capture was possible; nothing was published.
    NotCaptured,
    /// Capture or publish failed; the project save itself already
    /// succeeded and is not undone.
    Failed,
    /// The `Strict` quality gate rejected the save before any publish.
    QualityRejected,
}

/// Typed reason a save attempt never reached capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum PluginStateNotCapturedReason {
    /// No live capture-capable composition is installed.
    CompositionUnavailable,
    /// A composition is installed but no active routing generation exists.
    GenerationInactive,
    /// The project has no routing processors to capture.
    ProcessorsEmpty,
    /// A stopped manual owner still has an unanswered L1 process call.
    ProcessPending,
}

/// Failure class of a plugin-state save attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum PluginStateSaveFailureKind {
    /// Store publish failure (including unreconciled indeterminate
    /// publishes whose readback succeeded in proving non-publish).
    Store,
    /// A publish effect was indeterminate and the reconciling readback
    /// itself failed — neither success nor proven non-publish.
    Readback,
    /// Manifest serialization/integrity failure.
    Manifest,
}

/// Typed failure evidence of one save attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct PluginStateSaveFailure {
    kind: PluginStateSaveFailureKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    operation: Option<PluginStateStoreOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    readback_operation: Option<PluginStateStoreOperation>,
    detail: String,
}

/// The app-owned receipt for the most recent plugin-state save attempt.
/// Serialized verbatim into `project_info.plugin_state`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct PluginStateSaveReport {
    status: PluginStateSaveStatus,
    policy: StateQualityPolicy,
    project_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project_head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manifest_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manifest_digest: Option<ContentDigest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    summary: Option<PluginStateQualitySummary>,
    records: Vec<PluginStateRecord>,
    reconciled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    not_captured_reason: Option<PluginStateNotCapturedReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failure: Option<PluginStateSaveFailure>,
    coverage_issues: Vec<PluginStateCoverageIssue>,
}

impl PluginStateSaveReport {
    fn base(saved: &SavedState, status: PluginStateSaveStatus) -> Self {
        Self {
            status,
            policy: StateQualityPolicy::Standard,
            project_revision: saved.revision.0,
            project_head: Some(saved.head.clone()),
            capture_generation: None,
            manifest_name: None,
            manifest_digest: None,
            summary: None,
            records: Vec::new(),
            reconciled: false,
            not_captured_reason: None,
            failure: None,
            coverage_issues: Vec::new(),
        }
    }

    fn not_captured(saved: &SavedState, reason: PluginStateNotCapturedReason) -> Self {
        let mut report = Self::base(saved, PluginStateSaveStatus::NotCaptured);
        report.not_captured_reason = Some(reason);
        report
    }

    fn published(
        receipt: PluginStateReceipt,
        generation: u64,
        coverage_issues: Vec<PluginStateCoverageIssue>,
        saved: &SavedState,
    ) -> Self {
        let mut report = Self::base(saved, PluginStateSaveStatus::Published);
        report.capture_generation = Some(generation);
        report.manifest_name = receipt.manifest_name;
        report.manifest_digest = receipt.manifest_digest;
        report.summary = Some(receipt.summary);
        report.records = receipt.records;
        report.reconciled = receipt.reconciled;
        report.coverage_issues = coverage_issues;
        report
    }

    fn failed(
        saved: &SavedState,
        generation: Option<u64>,
        coverage_issues: Vec<PluginStateCoverageIssue>,
        error: &PluginStateError,
    ) -> Self {
        if let PluginStateError::QualityRejected { summary } = error {
            let mut report = Self::base(saved, PluginStateSaveStatus::QualityRejected);
            report.capture_generation = generation;
            report.summary = Some(summary.clone());
            report.coverage_issues = coverage_issues;
            return report;
        }
        let mut report = Self::base(saved, PluginStateSaveStatus::Failed);
        report.capture_generation = generation;
        report.failure = Some(plugin_state_save_failure(error));
        report.coverage_issues = coverage_issues;
        report
    }
}

fn plugin_state_store_operation(
    error: &PluginStateStoreError,
) -> Option<PluginStateStoreOperation> {
    match error {
        PluginStateStoreError::NotPublished { operation }
        | PluginStateStoreError::Indeterminate { operation }
        | PluginStateStoreError::PermissionDenied { operation, .. } => Some(*operation),
        PluginStateStoreError::NotFound | PluginStateStoreError::Failed(_) => None,
    }
}

fn plugin_state_save_failure(error: &PluginStateError) -> PluginStateSaveFailure {
    match error {
        PluginStateError::Store(store_error) => PluginStateSaveFailure {
            kind: PluginStateSaveFailureKind::Store,
            operation: plugin_state_store_operation(store_error),
            readback_operation: None,
            detail: store_error.to_string(),
        },
        PluginStateError::ReadbackFailed {
            publish_error,
            readback_error,
        } => PluginStateSaveFailure {
            kind: PluginStateSaveFailureKind::Readback,
            operation: plugin_state_store_operation(publish_error),
            readback_operation: plugin_state_store_operation(readback_error),
            detail: error.to_string(),
        },
        PluginStateError::Manifest(detail) => PluginStateSaveFailure {
            kind: PluginStateSaveFailureKind::Manifest,
            operation: None,
            readback_operation: None,
            detail: detail.clone(),
        },
        other => PluginStateSaveFailure {
            kind: PluginStateSaveFailureKind::Store,
            operation: None,
            readback_operation: None,
            detail: other.to_string(),
        },
    }
}

/// Audio-runtime owner slot.
///
/// Declared so the composition root has a single place the engine
/// attaches to; SV-GUI-01 does not wire an engine — `attached()` is
/// always `false` and the capability report says `unavailable`.
#[derive(Debug, Default)]
pub struct AudioRuntimeSlot {
    _private: (),
}

impl AudioRuntimeSlot {
    /// Whether a real engine is attached (never in SV-GUI-01).
    #[must_use]
    pub const fn attached(&self) -> bool {
        false
    }

    /// Status line for the capability report.
    #[must_use]
    pub const fn status(&self) -> &'static str {
        "unavailable"
    }
}

/// Recorder session owner — the `syn.recorder.*` lifecycle state
/// (synvelis#114 SV-GUI-05 Option B). Defined in
/// [`crate::recording::RecorderOwner`]; re-exported here under the
/// historical `RecorderSlot` name so the public path
/// `synvelis_app::RecorderSlot` stays stable.
pub use crate::recording::RecorderOwner as RecorderSlot;

/// Process-wide observability owner — counters the service layer
/// increments plus the OBS-02 source catalog describing them; the
/// shell reads both via `syn.app.info`.
///
/// The catalog holds canonical `MetricSource` values so the sources
/// can be handed to an `ObservationRegistrar` unchanged once the
/// upstream collector (ruviform#289) lands — Synvelis keeps no
/// registrar of its own.
#[derive(Debug)]
pub struct ObservabilityOwner {
    intents: Counter,
    intent_errors: Counter,
    sources: Vec<MetricSource>,
    logging_state: InstallState,
    logging_health: Option<LoggingHealth>,
    logging_degraded: Vec<SinkDegraded>,
}

impl ObservabilityOwner {
    /// Zeroed counters with their source descriptors registered in the
    /// process-scope catalog.
    #[must_use]
    pub fn new() -> Self {
        let (intents, intents_reader) = counter();
        let (intent_errors, intent_errors_reader) = counter();
        let sources = [
            ("synvelis.app.intents", intents_reader),
            ("synvelis.app.intent_errors", intent_errors_reader),
        ]
        .into_iter()
        .map(|(key, reader)| {
            MetricSource::from(CounterSource {
                descriptor: CounterDescriptor {
                    key,
                    unit: ObservationUnit::Count,
                    reporting: ReportingHint::SnapshotOnly,
                },
                scope: ObservationScope::Process,
                reader,
            })
        })
        .collect();
        Self {
            intents,
            intent_errors,
            sources,
            logging_state: InstallState::Off,
            logging_health: None,
            logging_degraded: Vec::new(),
        }
    }

    /// Records one handled `syn.*` intent.
    pub fn record_intent(&self) {
        self.intents.increment();
    }

    /// Records one failed `syn.*` intent.
    pub fn record_intent_error(&self) {
        self.intent_errors.increment();
    }

    /// Snapshot for `syn.app.info` reporting.
    #[must_use]
    pub fn counters(&self) -> (u64, u64) {
        (self.intents.read(), self.intent_errors.read())
    }

    /// The OBS-02 source catalog — descriptors + readers ready for
    /// `ObservationRegistrar` registration (ruviform#289).
    #[must_use]
    pub fn sources(&self) -> &[MetricSource] {
        &self.sources
    }

    /// Connects the process-level logging install outcome so
    /// `syn.app.info` can report it. `health` is `None` when logging is
    /// off or when the install call lost an already-installed race.
    pub fn attach_logging(
        &mut self,
        state: InstallState,
        health: Option<LoggingHealth>,
        degraded: Vec<SinkDegraded>,
    ) {
        self.logging_state = state;
        self.logging_health = health;
        self.logging_degraded = degraded;
    }

    /// Non-recursive snapshot of the installed sinks — `None` when no
    /// logging health handle is attached.
    #[must_use]
    pub fn logging_snapshot(&self) -> Option<HealthSnapshot> {
        self.logging_health.as_ref().map(LoggingHealth::snapshot)
    }

    /// The reported install state for `syn.app.info`.
    #[must_use]
    pub const fn logging_state(&self) -> InstallState {
        self.logging_state
    }

    /// Best-effort sinks that failed at build time.
    #[must_use]
    pub fn logging_degraded(&self) -> &[SinkDegraded] {
        &self.logging_degraded
    }
}

impl Default for ObservabilityOwner {
    fn default() -> Self {
        Self::new()
    }
}

/// The product application composition root.
///
/// Single-threaded by design — owned by the `synvelis` binary's
/// `run` closure (UI thread) or by a headless `UiRuntime` driver in
/// tests/CLI.
pub struct SynvelisApp {
    plugin_catalog: crate::plugin_catalog::PluginCatalog,
    plugin_catalog_screen: crate::plugin_catalog::screen::ScreenCache,
    pub(crate) plugin_scan: crate::plugin_catalog::service::PluginScanRuntime,
    /// `pub(crate)` so `ui_ops` can borrow the session disjoint from
    /// the `ui` gateway state (method accessors would borrow all of
    /// `self`).
    pub(crate) workspace: WorkspaceManager<ShellWindowHost>,
    #[cfg(feature = "native")]
    pub(crate) picture_preview: crate::picture_preview::Preview,
    pub(crate) picture_cut_surface: RefCell<crate::picture_cut_surface::PictureCutSurface>,
    pub(crate) picture_cut_inbox: crate::picture_cut_surface::Inbox,
    pub(crate) random_hold_screen: RefCell<crate::random_hold_screen::Screen>,
    pub(crate) random_hold_inbox: crate::random_hold_screen::Inbox,
    pub(crate) track_freeze_screen: RefCell<crate::freeze_track_screen::Screen>,
    pub(crate) track_freeze_inbox: crate::freeze_track_screen::Inbox,
    pub(crate) clip_gain_screen: RefCell<crate::clip_gain_screen::Screen>,
    pub(crate) clip_gain_inbox: crate::clip_gain_screen::Inbox,
    pub(crate) controller_learn_screen: RefCell<crate::controller_screen::learn::Screen>,
    pub(crate) controller_learn_inbox: crate::controller_screen::learn::Inbox,
    pub(crate) native_branch_surface: RefCell<crate::ui_ops::native_smf_branch_surface::Surface>,
    pub(crate) native_branch_inbox: crate::ui_ops::native_smf_branch_surface::Inbox,
    pub(crate) audio_branch_surface: RefCell<crate::ui_ops::audio_branch_surface::Surface>,
    pub(crate) audio_branch_inbox: crate::ui_ops::audio_branch_surface::Inbox,
    /// Private mounted VCS History action, never a separate IPC operation.
    pub(crate) vcs_mounted_inbox: crate::vcs_mounted_screen::Inbox,
    pub(crate) script_editor_authority:
        Option<synvelis_workspace::script_editor::ScriptEditorAuthority>,
    pub(crate) script_editor_documents:
        BTreeMap<ViewInstanceId, synvelis_workspace::ScriptEditorDocument>,
    pub(crate) script_editor_screens: crate::script_editor::ScriptEditorScreens,
    /// `pub(crate)` so `ui_ops` can compose Saved-endpoint reads
    /// without borrowing all of `self`.
    pub(crate) store: Option<DirectoryBundleStore>,
    pub(crate) frozen_saves: crate::frozen_save::FrozenSaves,
    directory_save_as: directory_backup::save_as::DirectorySaveAs,
    audio: AudioRuntimeSlot,
    /// Recorder session owner (`syn.recorder.*` の lifecycle 状態)。
    /// `pub(crate)` so `ui_ops` can drive the ops disjoint from
    /// `workspace`.
    pub(crate) recorder: crate::recording::RecorderOwner,
    observability: ObservabilityOwner,
    backend: BackendReport,
    /// Shared quit flag — `syn.app.quit` sets it from inside the
    /// registered `Service` (which the `UiRuntime` owns and the host
    /// loop cannot reach back into), and the host loop drains it to
    /// call `HostHandle::request_close`.
    quit: Arc<AtomicBool>,
    /// SV-GUI-02 UI op state — `ControlsUi`/`VizUi` gateways, notify
    /// outbox, view/subscription/surface registries, UI clock.
    pub(crate) ui: UiOpsState,
    /// Session-owned `AttachEpoch` allocator (RF387) behind a shared
    /// cell — the same pattern as `quit`/`outbox`/`ui_clock`: the
    /// composition root takes a handle *before* the app seals into
    /// `AppService`/`UiRuntime`, so a `ViewHost` recreated mid-session
    /// still mints from the one allocator (a second allocator would
    /// restart the sequence and re-open the stale-receipt collision).
    /// Minted epochs are runtime guards only — the persisted identity
    /// is the `ViewInstanceId`, never the epoch.
    attach_epochs: Rc<RefCell<AttachEpochAllocator>>,
    /// Bundle the session was created or opened from — `reload` reopens it.
    /// `pub(crate)` so `ui_ops` can root the Difference Explorer's
    /// variant content store at the live bundle (synvelis#286 CB-09).
    pub(crate) bundle_path: Option<String>,
    /// Cloneable handle to the attached [`SessionRoutingEngine`] — the
    /// session owns one boxed `EnginePort`; this handle lets the app
    /// compose engine evidence (receipt/source map/probe bindings)
    /// for Signal Flow status without touching the session (SF-05).
    /// `None` until [`Self::attach_routing_engine`]; cleared when the
    /// session is recreated by `project.new`/`project.open`.
    /// `pub(crate)` so `ui_ops` can reach the probe bridge for the
    /// `syn.probe.*` ops and the `ui_pump` drain hook (SF-04 slice 4).
    pub(crate) routing_engine: Option<SessionRoutingEngine>,
    // Shares the existing split session control half; does not own or
    // operate the callback. Exactly one control route may be attached.
    split_routing_control: Option<SessionRoutingControl>,
    /// Rebuildable production routing policy injected by the process
    /// boundary. `None` means the app was composed through a one-shot
    /// test/legacy path; project switches then expose no fabricated
    /// re-attach receipt.
    pub(crate) product_routing_reattach_policy:
        Option<crate::composition::ProductRoutingReattachPolicy>,
    /// Explicit live MIDI input subscriptions paired with the current
    /// engine/host generation (TIM-02). Cleared whenever the engine or
    /// project session is replaced so a stale backend is never pumped
    /// against a retired input channel.
    pub(crate) live_midi_inputs: LiveMidiInputOwner,
    pub(crate) controller_input: crate::controller_input::ControllerInputApp,
    pub(crate) external_clock: crate::external_clock::ExternalClock,
    /// Composition-registered plugin→host report drain handle
    /// (PC-C4 drain slice, synvelis#101) — `ui_pump` and
    /// [`Self::drain_control_reports`] drive one
    /// `drain_output_reports` pass per call through it. `None` until
    /// [`Self::set_control_report_drain`]; cleared with
    /// `routing_engine` on project recreate so a stale host cell is
    /// never drained. `pub(crate)` so `ui_ops` can reach it.
    pub(crate) control_report_drain: Option<synvelis_player::PluginReportDrain>,
    /// Composition-installed capture composition over the same
    /// `PluginHost` cell the attached engine uses (TIM-04 save-path
    /// wiring, synvelis#128). Cleared with `routing_engine` on project
    /// recreate or engine swap — a stale composition is never bound
    /// against a new generation.
    pub(crate) plugin_state_capture: Option<PluginStateCaptureComposition>,
    /// Whether the currently installed [`PluginEditorHost`] is the
    /// composition-owned same-instance adapter paired with the current
    /// engine/host. Independently injected test or driver adapters are
    /// not treated as routing-generation pairings.
    pub(crate) composition_plugin_editor_host: bool,
    /// Typed receipt of the most recent `syn.project.save` plugin-state
    /// attempt in this process. Surfaced verbatim in `project_info`;
    /// `None` until the first save of this session.
    last_plugin_state_save: Option<PluginStateSaveReport>,
    /// Typed receipt of the most recent attach-time plugin-state restore
    /// in this process. Surfaced verbatim in `project_info`; `None`
    /// means no fresh attach restore receipt exists.
    last_plugin_state_restore: Option<ProjectEngineStateRestoreReceipt>,
    /// Additive undo/redo runtime continuity evidence. Internal/headless
    /// evidence only; not a stable wire contract.
    last_plugin_state_undo_restore: Option<ProjectUndoRedoStateRestoreReceipt>,
    /// Last published main-screen display state — shared with the
    /// composition root, refreshed after every service op (project
    /// length + arrangement rows here) and every UI pump
    /// (transport/inspector capture in `ui_ops`). The native lane
    /// polls it and pushes changes into the mounted spec through
    /// `update_view`.
    pub(crate) main_screen: Rc<RefCell<MainScreenState>>,
    /// VCS history backend the `syn.vcs.*` ops compose into
    /// [`synvelis_workspace::VcsSession`] (VCS-04, synvelis#95).
    /// `None` reports `NoBackend` — Live/Saved endpoints still
    /// resolve. Bound per project root by
    /// [`Self::bind_vcs_backend`] on every `project.new`/`open` —
    /// a backend detected for a previous project root is never kept.
    /// `pub(crate)` so `ui_ops` can compose the `VcsSession` context
    /// disjoint from `workspace`.
    pub(crate) vcs_backend: Option<Arc<dyn VcsHistoryBackend>>,
    /// Last published VCS History screen state per adopted
    /// [`ViewType::VcsHistory`] view — the VCS counterpart of
    /// [`Self::main_screen`], refreshed by the same post-op publish
    /// hook (`publish_project_length`, which the service tail runs
    /// after every op) so Live-endpoint freshness — derived from the
    /// project revision — stays honest. The native lane polls it and
    /// pushes `history_screen_spec` rebuilds into mounted VCS view
    /// windows through `update_view`.
    pub(crate) vcs_screens: Rc<RefCell<BTreeMap<ViewInstanceId, VcsScreenState>>>,
    /// RCD-03 Arm/Monitoring UX state (synvelis#117 slice) —
    /// session-scope monitor declarations, the active monitor
    /// session (preflight-frozen plan + transport/punch marks) and
    /// the latency injection point. Never persisted; reset when the
    /// project session is recreated. `pub(crate)` so `ui_ops` can
    /// drive the `syn.monitoring.*` ops.
    pub(crate) monitoring: crate::monitoring::MonitorUxState,
    /// AUTX-07 (synvelis#266) authority-pushed automation catalog —
    /// the opaque [`synvelis_workspace::AutomationCatalog`] the
    /// `syn.autx.catalog` op installs and the palette/macro
    /// projections plus request lowering read. `None` until an
    /// authority pushes one: the surfaces render their honest
    /// empty states and request actions reject typed. Held opaquely
    /// — `synvelis-app` never names `synvelis-gateway` types (AC-05).
    pub(crate) automation_catalog: Option<synvelis_workspace::AutomationCatalog>,
    /// Monotonic mint for `autx.*` lowering request ids — correlation
    /// only; the Gateway assigns the authoritative operation id.
    pub(crate) autx_request_seq: u64,
    /// Last published automation screen state per adopted automation
    /// view (`ViewType::{ActionPalette,MacroBrowser,WorkflowEditor,
    /// RunMonitor}`), keyed by `ViewInstanceId` — the AUTX counterpart
    /// of [`Self::vcs_screens`]. Refreshed by the same post-op publish
    /// hook so view-local `autx.*` mutations and catalog pushes both
    /// reach mounted specs. Entries carry a publish `rev` stamp —
    /// the projection types have no `PartialEq`, so the composition
    /// root's push loop compares stamps.
    pub(crate) automation_screens:
        Rc<RefCell<BTreeMap<ViewInstanceId, crate::automation::AutomationScreenPublish>>>,
    /// Publish counter stamped into every
    /// [`crate::automation::AutomationScreenPublish`] — `Cell` because
    /// [`Self::publish_automation_screens`] runs under `&self`.
    pub(crate) autx_publish_rev: Cell<u64>,
    /// Scope of library staging and blob operations. Browse/stat/pin/preview
    /// still use the independent, host-level provider registry.
    pub(crate) library_import: LibraryImportBinding,
    /// Binds wire edit bases to the actual loaded controller, not to
    /// Project IDs and revisions that cloned snapshots may share.
    smpte_placement_scope: smpte_import::SmptePlacementScope,
    random_hold_owner: random_hold_recipe::HoldRecipeOwner,
    /// The provider registry + principal bound via
    /// [`Self::set_library_backend`], retained so
    /// `project.new`/`project.open`/`project.reload` — which replace
    /// the whole [`WorkspaceManager`] — can rebind it onto the fresh
    /// workspace's [`synvelis_workspace::LibraryViews`]. Without this
    /// every library op silently degrades to `unavailable` after any
    /// project switch.
    pub(crate) library_backend: Option<synvelis_workspace::LibraryBackend>,
    pub(crate) library_connection_editor: Option<crate::library_connection_editor::Editor>,
    library_initial_provider: Option<synvelis_library::ProviderId>,
    library_startup_warning: Option<&'static str>,
    /// App-owned credential resolver shared into non-realtime Asset
    /// Library provider contexts. The `Arc` is cloned into workspace
    /// views/job contexts; no secret is retained by the app itself.
    pub(crate) credential_resolver: Option<Arc<dyn CredentialResolver>>,
}

/// The explicit import-side ports for an embedding or fixture — real
/// stores or controlled doubles. Native bundle-following composition does
/// not take caller-supplied ports.
#[derive(Clone)]
pub struct LibraryImportServices {
    /// Durable import manifest/staging store.
    pub store: synvelis_library::ImportStore,
    /// Project blob store read port.
    pub blobs: Arc<dyn synvelis_library::ProjectBlobStore>,
    /// Blob publisher write port.
    pub publisher: Arc<dyn synvelis_library::BlobPublisher>,
}

pub(crate) enum LibraryImportBinding {
    Explicit(Option<LibraryImportServices>),
    LocalBundle(Option<LibraryImportServices>),
}

impl LibraryImportBinding {
    pub(crate) const fn services(&self) -> Option<&LibraryImportServices> {
        match self {
            Self::Explicit(services) | Self::LocalBundle(services) => services.as_ref(),
        }
    }

    fn ensure_idle(&self) -> Result<(), AppError> {
        // The App is the only persistent owner of this concrete publisher.
        // A queued plan or its nested writer pins another Arc through all
        // import I/O; cancellation and ledger state do not prove quiescence.
        // Service-thread mutation prevents admitting a new plan during the
        // swap. Refuse every switch while pinned, even to a different path.
        if let Self::LocalBundle(Some(ports)) = self
            && Arc::strong_count(&ports.publisher) > 1
        {
            return Err(AppError::LibraryImportBusy);
        }
        Ok(())
    }

    fn for_bundle(&self, root: &std::path::Path) -> Self {
        match self {
            Self::Explicit(ports) => Self::Explicit(ports.clone()),
            Self::LocalBundle(_) => {
                let store =
                    synvelis_library::ImportStore::new(root.join("staging"), root.join("media"));
                let blobs = Arc::new(synvelis_library::LocalBlobDir::new(store.blob_dir()));
                Self::LocalBundle(Some(LibraryImportServices {
                    store,
                    blobs,
                    publisher: Arc::new(synvelis_library::StagedBlobPublisher),
                }))
            }
        }
    }
}

impl SynvelisApp {
    /// Read the catalog without touching the live host.
    #[must_use]
    pub const fn plugin_catalog(&self) -> &crate::plugin_catalog::PluginCatalog {
        &self.plugin_catalog
    }

    /// Catalog control for trusted Rust integrations, never an IPC receipt sink.
    #[must_use]
    pub const fn plugin_catalog_mut(&mut self) -> &mut crate::plugin_catalog::PluginCatalog {
        self.plugin_catalog_screen.invalidate();
        &mut self.plugin_catalog
    }

    pub(crate) fn refresh_plugin_catalog_screen(&self, screen: &mut MainScreenState) {
        self.plugin_catalog_screen.refresh(
            &mut screen.plugin_catalog_panel,
            &self.plugin_catalog,
            std::time::Instant::now(),
        );
    }

    /// Composes the app around a fresh untitled project; `backend` is
    /// the probed `WebView` report the shell surfaces as capability
    /// information (`BackendReport` is backend-agnostic — headless
    /// callers may pass a synthetic one).
    #[must_use]
    pub fn new(backend: BackendReport) -> Self {
        Self {
            plugin_catalog: crate::plugin_catalog::PluginCatalog::default(),
            plugin_catalog_screen: crate::plugin_catalog::screen::ScreenCache::default(),
            plugin_scan: crate::plugin_catalog::service::PluginScanRuntime::default(),
            workspace: WorkspaceManager::new(
                ShellWindowHost::new(),
                Self::fresh_session("untitled"),
            ),
            #[cfg(feature = "native")]
            picture_preview: crate::picture_preview::Preview::default(),
            picture_cut_surface: RefCell::default(),
            picture_cut_inbox: Rc::default(),
            random_hold_screen: RefCell::default(),
            random_hold_inbox: Rc::default(),
            track_freeze_screen: RefCell::default(),
            track_freeze_inbox: Rc::default(),
            clip_gain_screen: RefCell::default(),
            clip_gain_inbox: Rc::default(),
            controller_learn_screen: RefCell::default(),
            controller_learn_inbox: Rc::default(),
            native_branch_surface: RefCell::default(),
            native_branch_inbox: Rc::default(),
            audio_branch_surface: RefCell::default(),
            audio_branch_inbox: Rc::default(),
            vcs_mounted_inbox: Rc::default(),
            store: None,
            frozen_saves: crate::frozen_save::FrozenSaves::default(),
            directory_save_as: directory_backup::save_as::DirectorySaveAs::default(),
            audio: AudioRuntimeSlot::default(),
            recorder: crate::recording::RecorderOwner::default(),
            observability: ObservabilityOwner::new(),
            backend,
            quit: Arc::new(AtomicBool::new(false)),
            ui: UiOpsState::new(),
            attach_epochs: Rc::new(RefCell::new(AttachEpochAllocator::new())),
            bundle_path: None,
            routing_engine: None,
            split_routing_control: None,
            product_routing_reattach_policy: None,
            live_midi_inputs: LiveMidiInputOwner::default(),
            controller_input: crate::controller_input::ControllerInputApp::default(),
            external_clock: crate::external_clock::ExternalClock::default(),
            control_report_drain: None,
            plugin_state_capture: None,
            composition_plugin_editor_host: false,
            last_plugin_state_save: None,
            last_plugin_state_restore: None,
            last_plugin_state_undo_restore: None,
            main_screen: Rc::new(RefCell::new(MainScreenState::default())),
            vcs_backend: None,
            vcs_screens: Rc::new(RefCell::new(BTreeMap::new())),
            script_editor_authority: None,
            script_editor_documents: BTreeMap::new(),
            script_editor_screens: Rc::default(),
            monitoring: crate::monitoring::MonitorUxState::default(),
            automation_catalog: None,
            autx_request_seq: 0,
            automation_screens: Rc::new(RefCell::new(BTreeMap::new())),
            autx_publish_rev: Cell::new(0),
            library_import: LibraryImportBinding::Explicit(None),
            smpte_placement_scope: smpte_import::SmptePlacementScope::default(),
            random_hold_owner: random_hold_recipe::HoldRecipeOwner::default(),
            library_backend: None,
            library_connection_editor: None,
            library_initial_provider: None,
            library_startup_warning: None,
            credential_resolver: None,
        }
    }

    /// Creates an App whose local import ports follow its successfully selected
    /// directory bundle. An untitled session has no import destination.
    ///
    /// Unlike [`Self::new`], this composition never uses explicitly injected
    /// import ports or an independently supplied media path.
    #[must_use]
    pub fn new_with_local_bundle_imports(backend: BackendReport) -> Self {
        let mut app = Self::new(backend);
        app.library_import = LibraryImportBinding::LocalBundle(None);
        app
    }

    /// Binds the provider registry + principal every lazily-created
    /// Asset Library view model shares (ALIB-UX-H, synvelis#89). Pass
    /// an [`Arc`](std::sync::Arc) registry so tests/composition roots
    /// keep a handle on the same providers the app drives — the
    /// `synvelis#91` real-provider wiring lands here. The binding is
    /// retained and re-applied whenever the workspace is rebuilt by
    /// `project.new`/`open`/`reload`.
    pub fn set_library_backend(&mut self, backend: synvelis_workspace::LibraryBackend) {
        self.workspace.library_mut().set_backend(backend.clone());
        self.workspace
            .library_mut()
            .set_credentials(self.credential_resolver.clone());
        self.library_backend = Some(backend);
    }

    /// Set the saved selection for newly materialized views only. This does
    /// not issue any browse, pin, fetch, or import request.
    pub fn set_library_startup_preferences(
        &mut self,
        id: Option<synvelis_library::ProviderId>,
        warning: Option<&'static str>,
    ) {
        self.library_startup_warning = warning;
        self.library_initial_provider = id;
        self.workspace
            .library_mut()
            .set_startup_preferences(id, warning);
    }

    /// Retains the app-owned credential resolver and attaches it to the
    /// current Asset Library views. Project rebuilds re-apply this same
    /// resolver through [`Self::bind_library_backend`].
    ///
    /// A resolver *replacement* may carry different credentials, so the
    /// bound backend's catalog cache conservatively retires the
    /// principal's entries (ALIB-CACHE-UX-1, synvelis#89): the cache
    /// bumps its credential epoch — every key computed under the old
    /// epoch misses — and drops the principal's indexes, so the next
    /// browse/search re-walks the provider instead of serving data
    /// fetched under the previous credentials. No deep equality: an
    /// `Arc<dyn CredentialResolver>` has no value comparison, and
    /// over-invalidating a same-value replacement costs one re-walk.
    /// Note the cache's epoch is in-memory — credentials changed while
    /// the app was closed are invisible until a provider denial or a
    /// new resolver lands (OS-store versioning is synvelis#91 scope).
    pub fn set_credential_resolver(&mut self, resolver: Arc<dyn CredentialResolver>) {
        self.credential_resolver = Some(resolver);
        self.workspace
            .library_mut()
            .set_credentials(self.credential_resolver.clone());
        if let Some(backend) = &self.library_backend
            && let Some(cache) = &backend.cache
        {
            // Infallible today; a future fallible store reports through
            // CacheError — the next browse still fails typed there.
            let _ = cache.credentials_changed(&backend.principal);
        }
    }

    /// Rebinds the retained [`Self::library_backend`] onto the current
    /// workspace — called after `project.new`/`open` replace the
    /// [`WorkspaceManager`], mirroring [`Self::bind_vcs_backend`].
    fn bind_library_backend(&mut self) {
        if let Some(editor) = &mut self.library_connection_editor {
            editor.clear_views();
        }
        self.workspace
            .library_mut()
            .set_startup_preferences(self.library_initial_provider, self.library_startup_warning);
        if let Some(backend) = &self.library_backend {
            self.workspace.library_mut().set_backend(backend.clone());
        }
        self.workspace
            .library_mut()
            .set_credentials(self.credential_resolver.clone());
    }

    /// Supplies the read-only Script API model and analyzer registry before
    /// composing the UI service; never grants script execution authority.
    #[must_use]
    pub fn with_script_editor_authority(
        mut self,
        authority: synvelis_workspace::script_editor::ScriptEditorAuthority,
    ) -> Self {
        self.script_editor_authority = Some(authority);
        self
    }

    pub(crate) fn publish_script_editor_screens(&mut self, refresh: bool) {
        self.script_editor_documents.retain(|&id, _| {
            self.workspace
                .registry()
                .descriptor(id)
                .is_some_and(|descriptor| descriptor.kind == ViewType::ScriptEditor)
        });
        let mut screens = self.script_editor_screens.borrow_mut();
        screens.retain(|id, _| self.script_editor_documents.contains_key(id));
        if !refresh {
            return;
        }
        for (&id, document) in &self.script_editor_documents {
            let state = crate::script_editor::ScriptEditorScreenState {
                document_id: format!("view-{}", id.get()),
                editor: Some(document.view()),
                view: self
                    .workspace
                    .states()
                    .get(id)
                    .and_then(|state| state.script_editor.clone())
                    .unwrap_or_default(),
            };
            if screens.get(&id).is_none_or(|current| **current != state) {
                screens.insert(id, Rc::new(state));
            }
        }
    }

    /// Injects verified-import backends into an App constructed by [`Self::new`].
    /// Explicit embedding intentionally retains these ports across project switches.
    /// Calls on [`Self::new_with_local_bundle_imports`] leave its bundle-owned
    /// ports unchanged.
    pub fn set_library_import(&mut self, services: LibraryImportServices) {
        if let LibraryImportBinding::Explicit(ports) = &mut self.library_import {
            *ports = Some(services);
        } else {
            tracing::warn!("explicit import ports cannot replace bundle-owned import ports");
        }
    }

    /// Injects the VCS history backend `syn.vcs.*` ops use (VCS-04).
    /// Pass an `Arc` so tests/composition roots can keep a handle on
    /// the same provider the app drives.
    pub fn set_vcs_backend(&mut self, backend: Arc<dyn VcsHistoryBackend>) {
        self.vcs_backend = Some(backend);
    }

    /// The injected VCS history backend, when present.
    #[must_use]
    pub fn vcs_backend(&self) -> Option<&dyn VcsHistoryBackend> {
        self.vcs_backend.as_deref()
    }

    /// Rebinds the production VCS history backend for the project
    /// bundle at `bundle_path` (VCS-04 backend wiring, synvelis#95).
    ///
    /// Detects the git workspace containing the bundle, opens a
    /// [`GitVcsProvider`] bound to the bundle directory as
    /// `project_root`, and adapts it into the
    /// [`VcsHistoryBackend`] the `syn.vcs.*` ops consume. The
    /// committed/staged endpoints resolve
    /// `<project_root>/main.json` — the project file
    /// [`Self::refresh_project_file`] keeps in lockstep with the
    /// saved HEAD.
    ///
    /// Every call re-detects: a non-repository bundle, a detection
    /// failure, or a provider/bind error clears `vcs_backend` to
    /// `None` so ops report `NoBackend` honestly — a backend minted
    /// for a different project root is never kept. Binding is
    /// infallible by contract; failures are logged, never propagated
    /// (a missing VCS is a degraded mode, not a project error).
    fn bind_vcs_backend(&mut self, bundle_path: &str) {
        self.vcs_backend = None;
        let detected = (|| -> Result<Arc<dyn VcsHistoryBackend>, VcsError> {
            let root = ProjectPath::new(bundle_path)?;
            let info = GitVcsProvider::detect_workspace(&root)?;
            let provider = GitVcsProvider::open(&GitVcsConfig::new(bundle_path))?;
            let project_file = if info.project_root.is_empty() {
                VCS_PROJECT_FILE.to_owned()
            } else {
                format!("{}/{VCS_PROJECT_FILE}", info.project_root)
            };
            let adapter = VcsHistoryAdapter::new(provider, &info, project_file)?;
            let backend: Arc<dyn VcsHistoryBackend> = Arc::new(adapter);
            Ok(backend)
        })();
        match detected {
            Ok(backend) => self.vcs_backend = Some(backend),
            Err(error) => {
                tracing::warn!(error = %error, "vcs backend bind failed — syn.vcs.* reports no-backend");
            }
        }
    }

    /// Rewrites `<bundle>/main.json` with the exact bytes the store's
    /// HEAD names (VCS-04 backend wiring). Called after every
    /// successful `project.new`/`open`/`save` so the VCS-facing
    /// project file can never lag the saved HEAD — a stale file would
    /// let committed endpoints resolve pre-save content and fake
    /// equality against the Saved endpoint.
    ///
    /// # Errors
    /// [`AppError::Store`] on store read or publish failures.
    fn refresh_project_file(store: &dyn ProjectStore, bundle_path: &str) -> Result<(), AppError> {
        let Some(head) = store.head().map_err(|e| AppError::store(e.to_string()))? else {
            return Ok(());
        };
        let bytes = store
            .read_snapshot(&head)
            .map_err(|e| AppError::store(e.to_string()))?;
        let dir = Path::new(bundle_path);
        let tmp = dir.join(format!("{VCS_PROJECT_FILE}.tmp"));
        let target = dir.join(VCS_PROJECT_FILE);
        fs::write(&tmp, &bytes)
            .map_err(|e| AppError::store(format!("write {}: {e}", tmp.display())))?;
        fs::rename(&tmp, &target)
            .map_err(|e| AppError::store(format!("publish {}: {e}", target.display())))?;
        Ok(())
    }

    /// The shared session `AttachEpoch` allocator — take a handle
    /// before the app seals (same extraction pattern as
    /// [`Self::quit_flag`]/[`crate::ui_ops::UiOpsState::event_outbox`]).
    /// Exactly one allocator exists per session, so every `ViewHost`
    /// — the first mount *and* any mid-session recreation — mints
    /// disjoint command-id namespaces.
    #[must_use]
    pub fn attach_epoch_allocator(&self) -> Rc<RefCell<AttachEpochAllocator>> {
        Rc::clone(&self.attach_epochs)
    }

    /// Mints the `AttachEpoch` for a `ViewHost` this session is
    /// creating (RF387). Convenience wrapper over the shared
    /// allocator — the sequence is monotone, so a host recreated for
    /// the same logical view mints commands in a disjoint namespace
    /// and stale receipts addressed to a dead host can never land on
    /// the live one.
    #[must_use]
    pub fn mint_attach_epoch(&self) -> AttachEpoch {
        self.attach_epochs.borrow_mut().mint()
    }

    /// The live project length in seconds — the Seek range source.
    #[must_use]
    pub fn project_length_seconds(&self) -> f64 {
        synvelis_workspace::viz_ui::project_length_seconds(
            self.workspace.session(),
            SEEK_MEDIA_RATE,
        )
    }

    /// The Arrangement table rows for the live project — the
    /// track/lane/clip read model behind the Arrangement tab
    /// (synvelis#112 slice 2).
    #[must_use]
    pub fn arrangement_rows(&self) -> Vec<synvelis_workspace::ArrangementRow> {
        synvelis_workspace::arrangement_rows(self.workspace.session(), SEEK_MEDIA_RATE)
    }

    /// The subscribed parameter's control-relation neighborhood — the
    /// data behind the Inspector's relation table (synvelis#102
    /// UI-C5-01). `None` until the UI pump's inspector capture has
    /// recorded a target (or the tagged id fails to parse) — no
    /// anchor means no query ran, which is not the same as "zero
    /// relations".
    #[must_use]
    pub fn relation_rows(&self) -> Option<synvelis_workspace::RelationView> {
        Self::relation_view(
            self.workspace.session(),
            self.main_screen.borrow().inspector.target.as_deref(),
        )
    }

    /// Resolves the inspector's subscribed parameter target (tagged
    /// id) into a [`ControlEntityRef::Parameter`] anchor and queries
    /// its relation neighborhood in both directions. Shared by
    /// [`Self::relation_rows`] and the `publish_project_length`
    /// refresh so both paths resolve the anchor identically — the
    /// accessor reflects the live project while the published cell
    /// reflects the last refresh point.
    fn relation_view(
        session: &ProjectSession,
        anchor: Option<&str>,
    ) -> Option<synvelis_workspace::RelationView> {
        let anchor = anchor?;
        let entity = ControlEntityRef::Parameter(ParameterTargetId::from_tagged(anchor).ok()?);
        Some(synvelis_workspace::relation_rows(
            session,
            entity,
            RelationDirection::Both,
        ))
    }

    /// Shared main-screen state cell. Taken before the app seals; the
    /// service refreshes the project-derived fields (length +
    /// arrangement rows) after every op and the UI pump refreshes the
    /// transport/inspector fields.
    #[must_use]
    pub fn main_screen_cell(&self) -> Rc<RefCell<MainScreenState>> {
        self.publish_project_length();
        Rc::clone(&self.main_screen)
    }

    /// Publishes the live project-derived screen state — project
    /// length (Seek range source), Arrangement rows, and the
    /// subscribed parameter's relation rows — into the shared cell.
    /// Called after every service op (the `AppService` call tail) and
    /// at cell hand-out; the transport/inspector fields of the same
    /// cell are refreshed by the UI pump's screen-state capture
    /// (`ui_ops`), not here. The name predates the arrangement rows;
    /// renaming is deferred to the next `service.rs` touch
    /// (synvelis#112 slice 2).
    pub fn publish_project_length(&self) {
        let mut screen = self.main_screen.borrow_mut();
        self.refresh_plugin_catalog_screen(&mut screen);
        screen.project_length_seconds = self.project_length_seconds();
        screen.arrangement_rows = self.arrangement_rows();
        screen.picture_cut_review = self.picture_cut_projection();
        screen.random_hold_entries = self.random_hold_projection();
        screen.native_smf_branches = self.native_branch_projection();
        screen.audio_branches = self.audio_branch_projection();
        screen.track_freeze_panel = Some(Rc::new(self.track_freeze_projection()));
        screen.clip_gain_panel = Some(Rc::new(self.clip_gain_projection()));
        let anchor = screen.inspector.target.clone();
        screen.controller_map = Some(Rc::new(self.controller_map_projection()));
        screen.controller_inspector = self
            .controller_inspector_projection(anchor.as_deref())
            .map(Rc::new);
        screen.relations = Self::relation_view(self.workspace.session(), anchor.as_deref())
            .map_or_else(RelationScreenState::default, RelationScreenState::from_view);
        let evidence = self.signal_flow_runtime_evidence();
        screen.signal_flow = SignalFlowScreenState::from_view(
            self.signal_flow_with_evidence(&crate::screens::main_view_id(), evidence.as_ref()),
        );
        let active_generation = self
            .control_route()
            .and_then(AppControlRoute::active_generation)
            .unwrap_or(0);
        let session = self.workspace.session();
        let runtime = evidence.as_ref().map_or(
            crate::render_availability::Runtime::Unverified,
            |evidence| {
                crate::render_availability::runtime(
                    session,
                    evidence.receipt.as_ref(),
                    evidence.source_map.as_ref(),
                    active_generation,
                )
            },
        );
        crate::render_availability::update(&mut screen.render_availability, session, runtime);
        screen.mixer = mixer_strip_targets(&self.workspace.session().project().control);
        let live_ppqn = self.workspace.session().project().ppqn.0;
        // Re-sync the view-owned PPQN gesture against the live
        // project — the single point that keeps it honest across
        // every mutation path (ops, undo/redo, project new/open,
        // fixture-level session applies). A changed PPQN invalidates
        // any pending selection: its preview ran against the old
        // grid.
        self.ui.ppqn_ui.borrow_mut().observe_current(live_ppqn);
        let revision = self.workspace.session().revision().0;
        let gesture = self.ui.ppqn_ui.borrow();
        let (pending_new_ppqn, pending_policy) = gesture.pending().map_or((None, None), |p| {
            let (policy, _) = synvelis_workspace::state::ppqn_policy_wire(p.policy);
            (Some(p.new_ppqn), Some(policy))
        });
        screen.ppqn = crate::screens::PpqnScreenState {
            current_ppqn: live_ppqn,
            pending_new_ppqn,
            pending_policy,
            // Only a pending gesture's preview renders — the surface
            // exists to arm confirm, and the revision guard drops a
            // report any project mutation has already staled (the
            // confirm's `expected_revision` CAS would reject it
            // honestly anyway).
            preview: gesture
                .pending()
                .and_then(|pending| pending.preview.clone())
                .filter(|p| p.project_revision == revision),
        };
        self.publish_vcs_screens();
        self.publish_automation_screens();
    }

    /// Shared automation screen-state cell map — one
    /// [`crate::automation::AutomationScreenState`] per registered
    /// automation view, keyed by its adopted [`ViewInstanceId`]. Same
    /// hand-out contract as [`Self::vcs_screen_cell`]: publishes
    /// first, then returns the shared handle the composition root
    /// keeps across the app seal.
    #[must_use]
    pub fn automation_screen_cell(
        &self,
    ) -> Rc<RefCell<BTreeMap<ViewInstanceId, crate::automation::AutomationScreenPublish>>> {
        self.publish_automation_screens();
        Rc::clone(&self.automation_screens)
    }

    /// Projects every registered automation view into its
    /// [`crate::automation::AutomationScreenState`] and stores it in
    /// [`Self::automation_screens`] — closed views drop out,
    /// non-automation registry entries are ignored. Runs inside
    /// [`Self::publish_project_length`] so `autx.*` view-local
    /// mutations, catalog pushes, and project replacements that
    /// re-render all refresh the mounted specs. The pushed catalog
    /// supplies the palette/macro projections; workflow plans and run
    /// monitors have no producer yet (the live adapter is #264), so
    /// those surfaces publish their honest empty states.
    fn publish_automation_screens(&self) {
        use crate::automation::AutomationScreenState as S;
        use synvelis_workspace::ViewType as V;
        let autx_ids: Vec<ViewInstanceId> = self
            .workspace
            .registry()
            .ids()
            .into_iter()
            .filter(|inst| {
                self.workspace
                    .registry()
                    .descriptor(*inst)
                    .is_some_and(|d| {
                        matches!(
                            d.kind,
                            V::ActionPalette | V::MacroBrowser | V::WorkflowEditor | V::RunMonitor
                        )
                    })
            })
            .collect();
        let rev = self.autx_publish_rev.get().wrapping_add(1);
        self.autx_publish_rev.set(rev);
        let mut screens = self.automation_screens.borrow_mut();
        screens.retain(|inst, _| autx_ids.contains(inst));
        for inst in autx_ids {
            let kind = self.workspace.registry().descriptor(inst).map(|d| d.kind);
            let view_state = self
                .workspace
                .state(inst)
                .ok()
                .and_then(|s| s.automation.clone())
                .unwrap_or_default();
            let screen = match kind {
                Some(V::ActionPalette) => S::Palette(crate::automation::ActionPaletteScreenState {
                    catalog: self
                        .automation_catalog
                        .as_ref()
                        .map(|c| c.action_catalog(&view_state.palette_query)),
                    view: view_state,
                }),
                Some(V::MacroBrowser) => S::Macro(crate::automation::MacroBrowserScreenState {
                    catalog: self
                        .automation_catalog
                        .as_ref()
                        .map(synvelis_workspace::AutomationCatalog::macro_browser),
                    view: view_state,
                }),
                Some(V::WorkflowEditor) => {
                    S::Workflow(crate::automation::WorkflowEditorScreenState {
                        plan: None,
                        view: view_state,
                    })
                }
                Some(V::RunMonitor) => S::Run(crate::automation::RunMonitorScreenState {
                    monitor: None,
                    view: view_state,
                }),
                _ => continue,
            };
            screens.insert(
                inst,
                crate::automation::AutomationScreenPublish { rev, state: screen },
            );
        }
    }

    /// Shared VCS History screen-state cell map — one
    /// [`VcsScreenState`] per registered [`ViewType::VcsHistory`]
    /// view, keyed by its adopted [`ViewInstanceId`]. Same hand-out
    /// contract as [`Self::main_screen_cell`]: publishes first, then
    /// returns the shared handle the composition root keeps across
    /// the app seal.
    #[must_use]
    pub fn vcs_screen_cell(&self) -> Rc<RefCell<BTreeMap<ViewInstanceId, VcsScreenState>>> {
        self.publish_vcs_screens();
        Rc::clone(&self.vcs_screens)
    }

    /// Projects every registered [`ViewType::VcsHistory`] view into
    /// [`VcsScreenState`] and stores it in [`Self::vcs_screens`] —
    /// closed views drop out, non-VCS registry entries are ignored.
    /// Runs inside [`Self::publish_project_length`] (the post-op
    /// publish hook the service tail calls after every op) so VCS
    /// ops *and* project mutations that stale Live endpoints both
    /// refresh the mounted specs. Pure read: `vcs_history_view`'s
    /// freshness probes are the only backend touches.
    fn publish_vcs_screens(&self) {
        let vcs_ids: Vec<ViewInstanceId> = self
            .workspace
            .registry()
            .ids()
            .into_iter()
            .filter(|inst| {
                self.workspace
                    .registry()
                    .descriptor(*inst)
                    .is_some_and(|d| d.kind == ViewType::VcsHistory)
            })
            .collect();
        let ctx = VcsSession {
            backend: self.vcs_backend.as_deref(),
            controller: self.workspace.session().controller(),
            store: self.store.as_ref().map(|s| -> &dyn ProjectStore { s }),
            blobs: None,
        };
        let mut screens = self.vcs_screens.borrow_mut();
        screens.retain(|inst, _| vcs_ids.contains(inst));
        for inst in vcs_ids {
            let view = vcs_history_view(self.workspace.vcs(), inst, &ctx);
            let mounted =
                self.workspace.vcs().get(inst).and_then(|state| {
                    crate::vcs_mounted_screen::MountedHistory::project(state, &ctx)
                });
            screens.insert(inst, VcsScreenState::from_mounted(view, mounted));
        }
    }

    fn fresh_session(name: &str) -> ProjectSession {
        ProjectSession::new(ProjectController::new(
            Project::new(ProjectId::new(BOOT_PROJECT_ID), name),
            Box::new(CounterIdGenerator::new(1)),
        ))
    }

    /// The workspace manager (project session reachable through it).
    #[must_use]
    pub const fn workspace(&self) -> &WorkspaceManager<ShellWindowHost> {
        &self.workspace
    }

    /// Mutable workspace manager. Drivers must detach the monitor output
    /// before replacing or moving the entire workspace or its session through
    /// this raw access, where the App cannot observe the ownership transfer.
    #[must_use]
    pub const fn workspace_mut(&mut self) -> &mut WorkspaceManager<ShellWindowHost> {
        &mut self.workspace
    }

    /// Installs the rebuildable production routing policy supplied by
    /// the process boundary. Composition owns when this is called; app
    /// code only stores the policy for the authoritative re-attach root.
    pub(crate) fn set_product_routing_reattach_policy(
        &mut self,
        policy: crate::composition::ProductRoutingReattachPolicy,
    ) {
        self.product_routing_reattach_policy = Some(policy);
    }

    /// Cloneable handle to the installed re-attach policy.
    pub(crate) fn product_routing_reattach_policy(
        &self,
    ) -> Option<crate::composition::ProductRoutingReattachPolicy> {
        self.product_routing_reattach_policy.clone()
    }

    /// Attaches a [`SessionRoutingEngine`] to the current project
    /// session's [`EnginePort`](synvelis_workspace::EnginePort) —
    /// the headless session→routing connection (SF-03 slice 5).
    /// `project_new`/`project_open` recreate the session and detach
    /// the engine; re-attach afterwards with a config matching the
    /// new project's media root. An engine swap invalidates the
    /// registered [`PluginReportDrain`](synvelis_player::PluginReportDrain)
    /// pairing and its recorded evidence — the new engine's
    /// processor host may wrap a different `PluginHost` cell, so the
    /// composition root must re-register a paired drain
    /// ([`Self::set_control_report_drain`]; `compose_routing_engine`
    /// does, after attach).
    pub fn attach_routing_engine(&mut self, engine: SessionRoutingEngine) {
        engine.bind_smpte_playback(self.smpte_playback_binding());
        self.routing_engine = Some(engine.clone());
        self.split_routing_control = None;
        self.controller_input
            .attach_legacy(self.workspace.session_mut(), engine.clone());
        self.live_midi_inputs.clear();
        self.external_clock.clear();
        self.control_report_drain = None;
        self.plugin_state_capture = None;
        self.clear_composition_plugin_editor_host();
        self.ui.last_control_drain = synvelis_player::ReportDrainReport::default();
        self.ui.last_control_notice_drain = None;
        self.ui.last_control_tick = None;
        self.ui.control_delivery_writes.clear();
        self.workspace.session_mut().set_engine(Box::new(engine));
    }

    /// Attaches the non-RT control half of a split routing adapter to
    /// the current session.
    ///
    /// The legacy caller-driven engine handle is cleared. Non-RT control
    /// cadence uses the attached control half; caller-driven callback
    /// and probe conveniences remain separate. Session revision notifications
    /// and the returned control handle share the same state.
    pub fn attach_split_routing_control(&mut self, control: SessionRoutingControl) {
        control.bind_smpte_playback(self.smpte_playback_binding());
        self.routing_engine = None;
        self.split_routing_control = Some(control.clone());
        self.controller_input
            .attach_split(self.workspace.session_mut(), control.clone());
        self.live_midi_inputs.clear();
        self.external_clock.clear();
        self.control_report_drain = None;
        self.plugin_state_capture = None;
        self.clear_composition_plugin_editor_host();
        self.ui.last_control_drain = synvelis_player::ReportDrainReport::default();
        self.ui.last_control_notice_drain = None;
        self.ui.last_control_tick = None;
        self.ui.control_delivery_writes.clear();
        self.workspace.session_mut().set_engine(Box::new(control));
    }

    /// Current mutually exclusive non-RT control route. Both variants
    /// share the same control surface with the actual session engine.
    pub(crate) fn control_route(&self) -> Option<AppControlRoute<'_>> {
        match (&self.routing_engine, &self.split_routing_control) {
            (Some(engine), None) => Some(AppControlRoute::Legacy(engine)),
            (None, Some(control)) => Some(AppControlRoute::Split(control)),
            _ => None,
        }
    }

    /// engine/host compositionと対になった live-input ownerを install
    /// する。attach自身に clear されないよう、
    /// [`Self::attach_routing_engine`] の後に呼ぶ。
    pub(crate) fn install_live_midi_inputs(&mut self, owner: LiveMidiInputOwner) {
        if self.external_clock.routed_handle().is_some() {
            self.external_clock.clear();
        }
        if !owner.is_empty() {
            self.controller_input
                .clear_grants(self.workspace.session_mut());
        }
        self.live_midi_inputs = owner;
    }

    /// 現在の control generationで non-RT live-input pumpを 1回行う。
    /// ownerは呼び出しごとに generation-scoped handleを引き直す。この
    /// methodは `ui_pump` から駆動し、audio callbackや engine run loop
    /// に入れてはいけない。
    pub fn pump_live_midi_inputs(&mut self) -> LiveMidiInputPumpReport {
        self.revalidate_midi_stage();
        let generation = self
            .routing_engine
            .as_ref()
            .and_then(SessionRoutingEngine::control_generation);
        let clock = self
            .validate_routed_external_clock()
            .map(|(handle, now)| (handle, now, &mut self.external_clock));
        self.live_midi_inputs.pump_with_clock(generation, clock)
    }

    /// subscribed processor 1件の copyable live-input status。
    #[must_use]
    pub fn live_midi_input_status(
        &self,
        processor: synvelis_project::ProcessorId,
    ) -> Option<LiveMidiInputStatus> {
        self.live_midi_inputs.status(processor)
    }

    /// appが所有する explicit live-input subscription数。
    #[must_use]
    pub fn live_midi_input_subscription_count(&self) -> usize {
        self.live_midi_inputs.subscription_count()
    }

    /// generation/processor pairに対する live-input handle evidence。
    #[must_use]
    pub fn live_midi_input_handle(
        &self,
        generation: u64,
        processor: synvelis_project::ProcessorId,
    ) -> Option<synvelis_player::LiveMidiInputHandle> {
        self.live_midi_inputs.handle(generation, processor)
    }

    /// appが backend ownershipを保持したまま registry の stale-generation
    /// fail-closed契約を deterministic に検査する test専用入口。
    #[doc(hidden)]
    pub fn pump_live_midi_input_handle_for_test(
        &mut self,
        processor: synvelis_project::ProcessorId,
        handle: synvelis_player::LiveMidiInputHandle,
    ) -> Result<ruviform_audio_plugin_bridge::PumpStats, synvelis_player::LiveMidiInputError> {
        self.live_midi_inputs
            .pump_handle_for_test(processor, handle)
    }

    /// Registers the composition root's plugin→host report drain —
    /// `ui_pump` and [`Self::drain_control_reports`] drive one
    /// `drain_output_reports` pass per call through it (PC-C4 drain
    /// slice, synvelis#101). The handle wraps the same shared
    /// `PluginHost` cell the attached engine's processor host vends;
    /// pairing them is the composition root's job
    /// (`compose_routing_engine`). Cleared on project recreate with
    /// `routing_engine`.
    pub fn set_control_report_drain(&mut self, drain: synvelis_player::PluginReportDrain) {
        self.control_report_drain = Some(drain);
    }

    /// Installs the composition-owned plugin-state capture composition
    /// (TIM-04 save-path wiring, synvelis#128). Must be called after the
    /// engine attach it pairs with — the attach clears any previous
    /// composition so a stale host cell is never bound.
    pub(crate) fn set_plugin_state_capture(&mut self, capture: PluginStateCaptureComposition) {
        self.plugin_state_capture = Some(capture);
    }

    /// Records the most recent attach-time restore receipt. This is
    /// additive evidence only and never upgrades project operation or
    /// re-attach success into state exactness.
    pub(crate) fn set_last_plugin_state_restore(
        &mut self,
        receipt: ProjectEngineStateRestoreReceipt,
    ) {
        self.last_plugin_state_restore = Some(receipt);
    }

    // The transactional preset path already restored the candidate
    // before publication; a legacy restore receipt would be stale.
    pub(crate) fn clear_prior_plugin_state_restore(&mut self) {
        self.last_plugin_state_restore = None;
        self.last_plugin_state_undo_restore = None;
    }

    /// Records the most recent undo/redo runtime continuity receipt.
    pub(crate) fn set_last_plugin_state_undo_restore(
        &mut self,
        receipt: ProjectUndoRedoStateRestoreReceipt,
    ) {
        self.last_plugin_state_restore = Some(receipt.state_restore.clone());
        self.last_plugin_state_undo_restore = Some(receipt);
    }

    /// Installs the [`PluginEditorHost`] seam the `syn.plugin_dock.*`
    /// ops borrow per command (SV-GPUI-02 headless slice,
    /// synvelis#176): the adapter resolves stable instance identities
    /// to live host handles and lends an `EditorSessionOps`
    /// implementation per call, redeeming opaque parent leases through
    /// the shared slot authority. `None` (the default) reports
    /// `unavailable` honestly — no adapter means no editor, never a
    /// faked one.
    pub fn set_plugin_editor_host(&mut self, host: Box<dyn PluginEditorHost>) {
        self.composition_plugin_editor_host = false;
        self.ui.plugin_editor_host = Some(host);
    }

    /// Installs the composition-owned same-instance editor adapter and
    /// marks it as paired with the current engine/host generation.
    pub(crate) fn set_composition_plugin_editor_host(&mut self, host: Box<dyn PluginEditorHost>) {
        self.composition_plugin_editor_host = true;
        self.ui.plugin_editor_host = Some(host);
    }

    /// Whether the installed editor host is the composition-owned
    /// generation pairing rather than an independently injected adapter.
    #[must_use]
    pub(crate) const fn composition_plugin_editor_host_installed(&self) -> bool {
        self.composition_plugin_editor_host && self.ui.plugin_editor_host.is_some()
    }

    /// Removes the installed plugin editor host. Composition roots use
    /// this when the host owner shuts down before the app shell; project
    /// boundary convergence then records host loss honestly instead of
    /// borrowing a stale adapter.
    pub fn clear_plugin_editor_host(&mut self) {
        self.composition_plugin_editor_host = false;
        self.ui.plugin_editor_host = None;
    }

    fn clear_composition_plugin_editor_host(&mut self) {
        if self.composition_plugin_editor_host {
            self.clear_plugin_editor_host();
        }
    }

    /// Installs the shared [`NativeSlotAuthority`](crate::plugin_dock::NativeSlotAuthority)
    /// every `PluginDock` panel is lent (synvelis#176 S2): one
    /// slot/lease ledger for the whole app — the driver's canonical
    /// surface ledger in production, a test fixture in headless lanes.
    /// Panels created afterwards clone the same handle, so a lease is
    /// always validated by the authority that minted it. `None` (the
    /// default) makes `syn.plugin_dock.open`/`restore` report
    /// `unavailable` honestly — no authority means no native slot,
    /// never a panel-private ledger.
    pub fn set_native_slot_authority(
        &mut self,
        authority: crate::plugin_dock::SharedNativeSlotAuthority,
    ) {
        self.ui.native_slot_authority = Some(authority);
    }

    /// Installs the GPUI driver's canonical shared surface as the app's
    /// single native-slot authority and returns the shared handle. The
    /// normal and uitest composition roots both use this seam; callers
    /// must pass [`ruviform_ui_gpui::GpuiDriver::surface`] rather than a
    /// freshly constructed adapter so binding validation and panel
    /// lifecycle share one ledger.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn install_gpui_native_slot_authority(
        &mut self,
        surface: ruviform_ui_gpui::SharedSurface,
    ) -> crate::plugin_dock::SharedNativeSlotAuthority {
        let authority: crate::plugin_dock::SharedNativeSlotAuthority =
            Rc::new(RefCell::new(surface));
        self.set_native_slot_authority(Rc::clone(&authority));
        authority
    }

    /// A clone of the installed shared slot authority handle, when
    /// the composition root installed one — tests and the composition
    /// root inspect/validate through the same ledger the panels use.
    #[must_use]
    pub fn native_slot_authority(&self) -> Option<crate::plugin_dock::SharedNativeSlotAuthority> {
        self.ui.native_slot_authority.clone()
    }

    /// Shared native-slot projection queue the composition root drains
    /// into the driver's bind/unbind port. The queue is app→driver
    /// projection plumbing only; slot/lease truth remains the injected
    /// canonical authority.
    #[must_use]
    pub fn native_slot_projections(&self) -> crate::plugin_dock::NativeSlotProjectionQueue {
        Rc::clone(&self.ui.native_slot_projections)
    }

    /// The `PluginDock` panel record for a wire `view_id`, when the
    /// view hosts one — slot/session/instance wiring and the upstream
    /// state machine for tests and the debug console.
    #[must_use]
    pub fn plugin_dock_panel(&self, view_id: &str) -> Option<&PluginDock> {
        crate::ui_ops::parse_view_instance(view_id).and_then(|inst| self.ui.plugin_docks.get(&inst))
    }

    /// The `syn.plugin_dock.state` read model for `view_id`, when the
    /// view hosts a `PluginDock` panel — tests and the debug console
    /// read the same projection the op returns.
    #[must_use]
    pub fn plugin_dock_state(&self, view_id: &str) -> Option<serde_json::Value> {
        crate::ui_ops::parse_view_instance(view_id)
            .and_then(|inst| self.ui.plugin_docks.get(&inst))
            .map(|dock| crate::ui_ops::plugin_dock_status_json(dock, &self.ui.plugin_sessions))
    }

    /// Deterministic headless-test access to the live session bound to
    /// `view_id`. This seam is intentionally narrow but not part of the
    /// product op surface: integration fixtures use it to install a
    /// manual deadline clock or to reproduce an asynchronous driver
    /// completion, then return to the authoritative `ui_pump` path.
    #[doc(hidden)]
    pub fn with_plugin_editor_session_for_test<R>(
        &mut self,
        view_id: &str,
        f: impl FnOnce(&mut ruviform_plugin_host::PluginEditorSession) -> R,
    ) -> Option<R> {
        let inst = crate::ui_ops::parse_view_instance(view_id)?;
        let session = self.ui.plugin_docks.get(&inst)?.binding()?.session;
        self.ui.plugin_sessions.session_mut(session).map(f)
    }

    /// The Signal Flow projection for `view` — the per-view persisted
    /// [`synvelis_workspace::SignalFlowVisualState`] inside the
    /// workspace [`ViewState`] (default when the view never ran a
    /// visual op or is not dock-registered) supplies
    /// scope/role/collapse options; engine evidence is composed from
    /// the attached [`SessionRoutingEngine`] when present (SF-05
    /// slice 1, synvelis#108). Read-only: no session/project/engine
    /// state is touched.
    #[must_use]
    pub fn signal_flow_view(&self, view: &str) -> SignalFlowView {
        let evidence = self.signal_flow_runtime_evidence();
        self.signal_flow_with_evidence(view, evidence.as_ref())
    }

    fn signal_flow_with_evidence(
        &self,
        view: &str,
        evidence: Option<&SignalFlowRuntimeEvidence>,
    ) -> SignalFlowView {
        let options = crate::ui_ops::parse_view_instance(view)
            .and_then(|inst| self.workspace.state(inst).ok())
            .and_then(|state| state.signal_flow.as_ref())
            .map_or_else(SignalFlowViewOptions::default, |sf| {
                sf.visual
                    .view_options(SIGNAL_FLOW_MAX_NODES, SIGNAL_FLOW_MAX_EDGES)
            });
        signal_flow_graph(self.workspace.session(), &options, evidence)
    }

    /// Engine-side evidence snapshot for one Signal Flow query from
    /// the currently attached legacy or split control owner.
    /// No owner means `engine_attached = false` in the projection.
    pub(crate) fn signal_flow_runtime_evidence(&self) -> Option<SignalFlowRuntimeEvidence> {
        let (receipt, source_map, probes) = match self.control_route()? {
            AppControlRoute::Legacy(engine) => (
                engine.receipt(),
                engine.source_map(),
                engine.probe_bindings(),
            ),
            AppControlRoute::Split(control) => (
                control.receipt(),
                control.source_map(),
                control.probe_bindings(),
            ),
        };
        Some(SignalFlowRuntimeEvidence {
            receipt,
            source_map,
            probes,
        })
    }

    /// The probed `WebView` backend report.
    #[must_use]
    pub const fn backend(&self) -> &BackendReport {
        &self.backend
    }

    /// The observability owner.
    #[must_use]
    pub const fn observability(&self) -> &ObservabilityOwner {
        &self.observability
    }

    /// Connects the process-level logging install outcome (SYN-OBS-01)
    /// so `syn.app.info` reports it. Called once by the process entry
    /// point after `install` — never installs a subscriber itself.
    pub fn attach_logging(
        &mut self,
        state: InstallState,
        health: Option<LoggingHealth>,
        degraded: Vec<SinkDegraded>,
    ) {
        self.observability.attach_logging(state, health, degraded);
    }

    /// Marks quit requested; the host loop observes
    /// [`Self::quit_flag`]/[`Self::take_quit`] and calls
    /// `HostHandle::request_close`.
    pub fn request_quit(&mut self) {
        tracing::info!("syn.app.quit requested");
        self.quit.store(true, Ordering::Release);
    }

    /// A clone of the shared quit flag — handed to the host loop
    /// before the service moves into `UiRuntime`.
    #[must_use]
    pub fn quit_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.quit)
    }

    /// Returns and clears the quit flag.
    pub fn take_quit(&mut self) -> bool {
        self.quit.swap(false, Ordering::AcqRel)
    }

    /// Creates a new project at `path` (directory bundle), saves the
    /// initial revision, and resets the workspace/session around it.
    ///
    /// # Errors
    /// [`AppError::Store`] on bundle-creation or save failures;
    /// [`AppError::LibraryImportBusy`] while current native imports still own the ports.
    pub fn project_new(&mut self, path: &str, name: Option<&str>) -> Result<Value, AppError> {
        self.project_new_with_ppqn(path, name, None)
    }

    /// `syn.project.new` with an optional initial PPQN — the wire
    /// `params.ppqn` (`1..=32767`; `None` keeps the 960 default).
    ///
    /// The value goes through [`ProjectOp::SetProjectPpqn`] before
    /// the initial save so the selectable-range validation and the
    /// `ppqn`/tempo-map invariant stay authoritative in
    /// `synvelis-project` — this method never duplicates them. The
    /// fresh project is empty, so the conversion is always exact;
    /// `Exact` is the strictest policy and needs no rounding param.
    ///
    /// # Errors
    /// [`AppError::Store`] on bundle-creation, PPQN, or save failures;
    /// [`AppError::LibraryImportBusy`] while current native imports still own the ports.
    pub fn project_new_with_ppqn(
        &mut self,
        path: &str,
        name: Option<&str>,
        ppqn: Option<u32>,
    ) -> Result<Value, AppError> {
        // Non-RT boundary; paths stay out of event fields (sensitive-data
        // rule — the adapter never inspects field content).
        let result = self.project_new_inner(path, name, ppqn);
        match &result {
            Ok(_) => tracing::info!("syn.project.new completed"),
            Err(error) => {
                tracing::warn!(error = %error, "syn.project.new failed");
            }
        }
        result
    }

    fn persist_plugin_docks(
        project_id: String,
        panels: Vec<PluginDockSidecarEntry>,
        store: &mut dyn ProjectStore,
    ) -> Result<(), AppError> {
        let payload = PluginDocksSidecar {
            format: PLUGIN_DOCKS_FORMAT.to_string(),
            project_id,
            panels,
        };
        let bytes = serde_json::to_vec(&payload)
            .map_err(|e| AppError::store(format!("{PLUGIN_DOCKS_SIDECAR}: {e}")))?;
        store
            .save_sidecar(PLUGIN_DOCKS_SIDECAR, &bytes)
            .map_err(|e| AppError::store(e.to_string()))
    }

    pub(crate) fn freeze_plugin_docks(&self) -> Result<PluginDocksSidecar, AppError> {
        let mut panels = self
            .ui
            .plugin_docks
            .iter()
            .map(|(view, dock)| {
                let snapshot = dock
                    .save(&self.ui.plugin_sessions)
                    .map_err(|_| AppError::store("plugin docks cannot be frozen"))?;
                Ok(PluginDockSidecarEntry {
                    view_id: format!("view-{}", view.get()),
                    snapshot,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        panels.sort_by(|a, b| a.view_id.cmp(&b.view_id));
        Ok(PluginDocksSidecar {
            format: PLUGIN_DOCKS_FORMAT.to_owned(),
            project_id: self.workspace.session().project().project_id.to_tagged(),
            panels,
        })
    }

    fn plugin_dock_sidecar_entries(&self) -> Vec<PluginDockSidecarEntry> {
        let mut rows: Vec<_> = self
            .ui
            .plugin_docks
            .iter()
            .filter_map(|(view, dock)| {
                dock.save(&self.ui.plugin_sessions)
                    .ok()
                    .map(|snapshot| PluginDockSidecarEntry {
                        view_id: format!("view-{}", view.get()),
                        snapshot,
                    })
            })
            .collect();
        rows.sort_by(|a, b| a.view_id.cmp(&b.view_id));
        rows
    }

    /// Restores PD-07 logical panels from the bundle sidecar. Runtime
    /// session/slot/lease/window identities are never re-injected: a
    /// restored panel is a closed logical panel until an explicit
    /// open/restore command mints fresh runtime identities.
    fn read_plugin_docks_sidecar(
        store: &dyn ProjectStore,
    ) -> Result<Option<PluginDocksSidecar>, AppError> {
        let Some(bytes) = store
            .read_sidecar(PLUGIN_DOCKS_SIDECAR)
            .map_err(|e| AppError::store(e.to_string()))?
        else {
            return Ok(None);
        };
        let sidecar: PluginDocksSidecar = serde_json::from_slice(&bytes)
            .map_err(|e| AppError::store(format!("{PLUGIN_DOCKS_SIDECAR}: {e}")))?;
        if sidecar.format != PLUGIN_DOCKS_FORMAT {
            return Err(AppError::store(format!(
                "{PLUGIN_DOCKS_SIDECAR}: unsupported format {}",
                sidecar.format
            )));
        }
        Ok(Some(sidecar))
    }

    fn restore_plugin_docks(&mut self, sidecar: PluginDocksSidecar) -> Value {
        if sidecar.project_id != self.workspace.session().project().project_id.to_tagged() {
            tracing::warn!("plugin dock sidecar names a different project — not restored");
            return json!({ "restored": 0, "rejected": [] });
        }
        let mut restored = 0usize;
        let mut rejected = Vec::new();
        for entry in sidecar.panels {
            let Some(view) = crate::ui_ops::parse_view_instance(&entry.view_id) else {
                rejected.push(json!({ "view_id": entry.view_id, "reason": "invalid_view_id" }));
                continue;
            };
            let instance = synvelis_player::StablePluginInstanceId::new(entry.snapshot.instance);
            let host_has_instance = self.ui.plugin_editor_host.as_mut().is_some_and(|host| {
                matches!(
                    host.resolve_in_project(self.workspace.session().project(), instance),
                    crate::plugin_dock::PluginEditorResolution::Live(_)
                )
            });
            if !host_has_instance {
                rejected.push(json!({
                    "view_id": entry.view_id,
                    "instance": entry.snapshot.instance,
                    "reason": "unknown_instance",
                }));
                continue;
            }
            let Some(authority) = self.ui.native_slot_authority.clone() else {
                rejected.push(json!({ "view_id": entry.view_id, "reason": "unavailable" }));
                continue;
            };
            self.ui.plugin_docks.insert(
                view,
                PluginDock::declare_restored_logical(view, authority, entry.snapshot),
            );
            restored += 1;
        }
        json!({ "restored": restored, "rejected": rejected })
    }

    /// Refuses native bundle changes while the current importer still owns
    /// write ports, including before a host reserves a new directory.
    pub(crate) fn ensure_project_import_idle(&self) -> Result<(), AppError> {
        self.library_import.ensure_idle()
    }

    fn prepare_project_bundle(
        &self,
        path: &str,
    ) -> Result<(DirectoryBundleStore, LibraryImportBinding), AppError> {
        let root = std::path::Path::new(path);
        // Check writer quiescence before mkdir, load, sidecar reads, or saving
        // the candidate. Both store and local ports derive from the one selection.
        self.ensure_project_import_idle()?;
        let imports = self.library_import.for_bundle(root);
        let store =
            DirectoryBundleStore::create(root).map_err(|e| AppError::store(e.to_string()))?;
        Ok((store, imports))
    }

    fn project_new_inner(
        &mut self,
        path: &str,
        name: Option<&str>,
        ppqn: Option<u32>,
    ) -> Result<Value, AppError> {
        let mut workspace = WorkspaceManager::new(
            self.workspace.host.fresh_for_project(),
            Self::fresh_session(name.unwrap_or("untitled")),
        );
        // The PPQN is applied before the bundle is created so an
        // out-of-range value fails without leaving a stray directory.
        if let Some(ppqn) = ppqn {
            let session = workspace.session_mut();
            let old_ppqn = session.project().ppqn.0;
            if ppqn != old_ppqn {
                let revision = session.revision();
                session
                    .apply(
                        ProjectOp::SetProjectPpqn {
                            old_ppqn,
                            new_ppqn: ppqn,
                            policy: PpqnConversionPolicy::Exact,
                        },
                        revision,
                    )
                    .map_err(|e| AppError::store(format!("syn.project.new ppqn: {e}")))?;
            }
        }
        let (mut store, imports) = self.prepare_project_bundle(path)?;
        workspace
            .session_mut()
            .save_snapshot(&mut store)
            .map_err(|e| AppError::store(e.to_string()))?;
        // The ledger sidecar is written before the workspace swap so a
        // reused bundle dir never keeps a foreign project's job rows —
        // the fresh workspace's (empty) ledger is the honest record.
        Self::persist_library_jobs(&workspace, &mut store)?;
        Self::persist_plugin_docks(
            workspace.session().project().project_id.to_tagged(),
            Vec::new(),
            &mut store,
        )?;
        Self::refresh_project_file(&store, path)?;
        self.converge_plugin_docks_for_project_boundary();
        self.script_editor_documents.clear();
        self.clear_picture_cut_review();
        self.workspace = workspace;
        // Different bundles can carry the same project ID and revision.
        self.main_screen.borrow_mut().render_availability = None;
        self.frozen_saves.retire_current_owner();
        self.directory_save_as.retire_current_owner();
        self.store = Some(store);
        self.bundle_path = Some(path.to_string());
        self.library_import = imports;
        self.routing_engine = None;
        self.split_routing_control = None;
        self.controller_input.clear(self.workspace.session_mut());
        self.live_midi_inputs.clear();
        self.external_clock.clear();
        self.control_report_drain = None;
        self.plugin_state_capture = None;
        self.clear_composition_plugin_editor_host();
        self.last_plugin_state_save = None;
        self.last_plugin_state_restore = None;
        self.last_plugin_state_undo_restore = None;
        // Drain evidence is session-scoped — a report recorded
        // against the destroyed engine's surface must never surface
        // beside `engine: false` on `syn.control.status`.
        self.ui.last_control_drain = synvelis_player::ReportDrainReport::default();
        self.ui.last_control_notice_drain = None;
        // A PPQN preview ran against the previous project — never
        // carry it into the new session. `committed` clears any
        // pending selection even when the new project's PPQN equals
        // the old one (its preview described a different project).
        let fresh_ppqn = self.workspace.session().project().ppqn.0;
        self.ui.ppqn_ui.borrow_mut().committed(fresh_ppqn);
        // authored monitor 宣言・punch は `project.monitoring` を
        // read-through するため新 project の空状態がそのまま
        // 反映される。ここで reset するのは session 観測値のみ。
        self.monitoring = crate::monitoring::MonitorUxState::default();
        // 稼働 recorder session は旧 project の session/stream ID を
        // 参照するため破棄する（注入 device は host resource として
        // 保持される）。
        self.recorder.reset();
        // Difference Explorer の engine/session/publish 観測は
        // 旧 project の pin・receipt に紐づくため破棄する —
        // view id 空間も新 workspace で再採番される。
        self.ui.reset_variant_diff();
        self.bind_vcs_backend(path);
        self.bind_library_backend();
        let reattach = crate::composition::reattach_product_routing_after_project_switch(
            self,
            crate::composition::ProjectEngineReattachOperation::New,
        );
        let mut info = self.project_info();
        if let Some(reattach) = reattach
            && let Ok(value) = serde_json::to_value(reattach)
        {
            info["engine_reattach"] = value;
        }
        Ok(info)
    }

    /// Opens the project bundle at `path` — loads `HEAD` and rebuilds
    /// the workspace/session around the loaded project.
    ///
    /// # Errors
    /// [`AppError::Store`] when the bundle is missing, empty, or fails to load;
    /// [`AppError::LibraryImportBusy`] while current native imports still own the ports.
    pub fn project_open(&mut self, path: &str) -> Result<Value, AppError> {
        let result = self.project_open_inner(path);
        match &result {
            Ok(_) => tracing::info!("syn.project.open completed"),
            Err(error) => {
                tracing::warn!(error = %error, "syn.project.open failed");
            }
        }
        result
    }

    fn project_open_inner(&mut self, path: &str) -> Result<Value, AppError> {
        self.project_open_inner_with_operation(
            path,
            crate::composition::ProjectEngineReattachOperation::Open,
        )
    }

    fn project_open_inner_with_operation(
        &mut self,
        path: &str,
        reattach_operation: crate::composition::ProjectEngineReattachOperation,
    ) -> Result<Value, AppError> {
        self.project_open_inner_with_authority(path, reattach_operation, |_| Ok(()))
    }

    pub(crate) fn project_open_inner_with_authority(
        &mut self,
        path: &str,
        reattach_operation: crate::composition::ProjectEngineReattachOperation,
        validate_candidate: impl FnOnce(&ProjectController) -> Result<(), AppError>,
    ) -> Result<Value, AppError> {
        let (store, imports) = self.prepare_project_bundle(path)?;
        let session = Self::fresh_session("loading");
        let mut workspace = WorkspaceManager::new(self.workspace.host.fresh_for_project(), session);
        workspace
            .session_mut()
            .controller_mut()
            .load(&store)
            .map_err(|e| AppError::store(e.to_string()))?;
        // Validate the candidate before changing the active session or
        // closing any of its plugin editors.
        Self::restore_library_jobs(&workspace, &store, imports.services())?;
        let dock_sidecar = Self::read_plugin_docks_sidecar(&store)?;
        validate_candidate(workspace.session().controller())?;
        Self::refresh_project_file(&store, path)?;
        self.converge_plugin_docks_for_project_boundary();
        self.script_editor_documents.clear();
        self.clear_picture_cut_review();
        self.workspace = workspace;
        // Different bundles can carry the same project ID and revision.
        self.main_screen.borrow_mut().render_availability = None;
        self.frozen_saves.retire_current_owner();
        self.directory_save_as.retire_current_owner();
        self.store = Some(store);
        self.bundle_path = Some(path.to_string());
        self.library_import = imports;
        self.routing_engine = None;
        self.split_routing_control = None;
        self.controller_input.clear(self.workspace.session_mut());
        self.live_midi_inputs.clear();
        self.external_clock.clear();
        self.control_report_drain = None;
        self.plugin_state_capture = None;
        self.clear_composition_plugin_editor_host();
        self.last_plugin_state_save = None;
        self.last_plugin_state_restore = None;
        self.last_plugin_state_undo_restore = None;
        // Same session-scoped evidence rule as `project_new_inner`.
        self.ui.last_control_drain = synvelis_player::ReportDrainReport::default();
        self.ui.last_control_notice_drain = None;
        // Same stale-gesture rule as `project_new_inner`.
        let fresh_ppqn = self.workspace.session().project().ppqn.0;
        self.ui.ppqn_ui.borrow_mut().committed(fresh_ppqn);
        // authored monitor 宣言・punch は load 済み `project.monitoring`
        // から read-through で再水和される。ここで reset するのは
        // session 観測値（稼働 session・latency 注入・観測 overlay）
        // のみ — これらは永続化対象外。
        self.monitoring = crate::monitoring::MonitorUxState::default();
        // `project_new_inner` と同じく稼働 recorder session を破棄
        // する（注入 device は保持）。
        self.recorder.reset();
        // `project_new_inner` と同じく variant-diff の engine/
        // session/publish 観測を破棄する。
        self.ui.reset_variant_diff();
        self.bind_vcs_backend(path);
        self.bind_library_backend();
        let reattach = crate::composition::reattach_product_routing_after_project_switch(
            self,
            reattach_operation,
        );
        let plugin_docks = dock_sidecar.map_or_else(
            || json!({ "restored": 0, "rejected": [] }),
            |sidecar| self.restore_plugin_docks(sidecar),
        );
        let mut info = self.project_info();
        info["plugin_docks"] = plugin_docks;
        if let Some(reattach) = reattach
            && let Ok(value) = serde_json::to_value(reattach)
        {
            info["engine_reattach"] = value;
        }
        Ok(info)
    }

    /// Reopens the bundle this session was created or opened from,
    /// discarding unsaved edits.
    ///
    /// # Errors
    /// [`AppError::Store`] when no bundle was opened yet or the reopen fails;
    /// [`AppError::LibraryImportBusy`] while current native imports still own the ports.
    pub fn project_reload(&mut self) -> Result<Value, AppError> {
        let path = self
            .bundle_path
            .clone()
            .ok_or_else(|| AppError::store("no project store — use syn.project.new/open first"))?;
        self.project_open_inner_with_operation(
            &path,
            crate::composition::ProjectEngineReattachOperation::Reload,
        )
    }

    /// Saves the live project to the currently open bundle.
    ///
    /// # Errors
    /// [`AppError::Store`] when no project was opened/created yet or
    /// the write fails.
    pub fn project_save(&mut self) -> Result<Value, AppError> {
        let result = self.project_save_inner();
        match &result {
            Ok(_) => tracing::info!("syn.project.save completed"),
            Err(error) => {
                tracing::warn!(error = %error, "syn.project.save failed");
            }
        }
        result
    }

    fn project_save_inner(&mut self) -> Result<Value, AppError> {
        let dock_rows = self.plugin_dock_sidecar_entries();
        let bundle_path = self
            .bundle_path
            .clone()
            .ok_or_else(|| AppError::store("no project store — use syn.project.new/open first"))?;
        let saved_state = {
            let store = self.store.as_mut().ok_or_else(|| {
                AppError::store("no project store — use syn.project.new/open first")
            })?;
            let saved_state = self
                .workspace
                .session_mut()
                .save_snapshot(store)
                .map_err(|e| AppError::store(e.to_string()))?;
            // The ledger sidecar rides the same save: HEAD and
            // `library-jobs.json` describe one point in time, and an
            // in-flight job is persisted as in-flight (recovery assigns
            // the typed terminal at open).
            Self::persist_library_jobs(&self.workspace, store)?;
            Self::persist_plugin_docks(
                self.workspace.session().project().project_id.to_tagged(),
                dock_rows,
                store,
            )?;
            Self::refresh_project_file(store, &bundle_path)?;
            saved_state
        };
        // TIM-04 (synvelis#128 slice A): plugin-state capture runs only
        // after the project snapshot, both sidecars and the VCS-facing
        // project file all landed, so a manifest can never claim a head
        // the project save did not publish. A capture/publish failure
        // here does not undo the project save — the typed receipt keeps
        // the two outcomes separate.
        let report = self.capture_plugin_state_for_save(&saved_state);
        self.annotate_undo_history_provenance(&report);
        self.last_plugin_state_save = Some(report);
        Ok(self.project_info())
    }

    /// Collects plugin-state manifest objects read-only for provenance
    /// correlation. The app performs no selection here; malformed or
    /// ambiguous candidates are interpreted by the project controller's
    /// authoritative fail-closed correlation boundary.
    fn scan_plugin_state_manifests(&self) -> ManifestScanEvidence {
        if self.store.is_none() {
            return ManifestScanEvidence::Failed {
                detail: "no project store for plugin-state scan".to_string(),
            };
        }
        let Some(bundle_path) = self.bundle_path.as_ref() else {
            return ManifestScanEvidence::Failed {
                detail: "no bundle path for plugin-state scan".to_string(),
            };
        };
        let state_root = Path::new(bundle_path).join("plugin-state");
        match fs::metadata(&state_root) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return ManifestScanEvidence::Failed {
                    detail: "plugin-state path exists but is not a directory".to_string(),
                };
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return ManifestScanEvidence::Complete {
                    candidates: Vec::new(),
                };
            }
            Err(error) => {
                return ManifestScanEvidence::Failed {
                    detail: format!("stat plugin-state root: {error}"),
                };
            }
        }
        let manifests_dir = state_root.join("manifests");
        let entries = match fs::read_dir(&manifests_dir) {
            Ok(entries) => entries,
            Err(error) => {
                return ManifestScanEvidence::Failed {
                    detail: format!("list manifests: {error}"),
                };
            }
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    return ManifestScanEvidence::Failed {
                        detail: format!("list manifests entry: {error}"),
                    };
                }
            };
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    return ManifestScanEvidence::Failed {
                        detail: format!("stat manifest entry: {error}"),
                    };
                }
            };
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if synvelis_project::plugin_state::is_manifest_name(name) {
                names.push(name.to_owned());
            }
        }
        names.sort_unstable();
        let mut candidates = Vec::with_capacity(names.len());
        for name in names {
            match fs::read(manifests_dir.join(&name)) {
                Ok(bytes) => candidates.push(ManifestCandidate { name, bytes }),
                Err(error) => {
                    return ManifestScanEvidence::Failed {
                        detail: format!("read manifest {name}: {error}"),
                    };
                }
            }
        }
        ManifestScanEvidence::Complete { candidates }
    }

    /// Feeds one production save's plugin-state outcome into controller
    /// provenance. This never changes the project-save receipt and never
    /// upgrades correlation into capture exactness or runtime restoration.
    fn annotate_undo_history_provenance(&mut self, report: &PluginStateSaveReport) {
        let (outcome, scan_required) = match report.status {
            PluginStateSaveStatus::Published => (
                PluginStateSaveEvidence::Published {
                    manifest_name: report.manifest_name.clone(),
                    manifest_digest: report.manifest_digest,
                },
                true,
            ),
            PluginStateSaveStatus::NotCaptured => (PluginStateSaveEvidence::NotCaptured, true),
            PluginStateSaveStatus::Failed => {
                (PluginStateSaveEvidence::CaptureOrPublishFailed, true)
            }
            PluginStateSaveStatus::QualityRejected => {
                (PluginStateSaveEvidence::QualityRejected, true)
            }
        };
        let scan = if scan_required {
            self.scan_plugin_state_manifests()
        } else {
            ManifestScanEvidence::NotRequired
        };
        let Some(project_head) = report.project_head.clone() else {
            tracing::warn!("plugin-state provenance annotation missing project head");
            return;
        };
        let annotation = PluginStateProvenanceAnnotation {
            project_revision: ProjectRevision(report.project_revision),
            project_head,
            outcome,
            scan,
        };
        let result = self
            .workspace
            .session_mut()
            .annotate_plugin_state_provenance(&annotation);
        if result == ProvenanceAnnotationOutcome::StaleTarget {
            tracing::warn!(
                project_revision = report.project_revision,
                "plugin-state provenance annotation targeted stale saved state"
            );
        }
    }

    /// Runs the plugin-state save for the just-landed project head.
    ///
    /// Control-plane only — never called from an RT callback. Uses the
    /// composition-owned capture composition when one is installed;
    /// capture/publish meaning stays in `synvelis-project`'s
    /// [`PluginStateSession`], this method only supplies the production
    /// wiring (live project, active generation endpoints, bundle store)
    /// and the honest typed receipt.
    fn capture_plugin_state_for_save(&self, saved: &SavedState) -> PluginStateSaveReport {
        let project = self.workspace.session().project();
        if project.routing.processors.is_empty() {
            return PluginStateSaveReport::not_captured(
                saved,
                PluginStateNotCapturedReason::ProcessorsEmpty,
            );
        }
        let Some(capture) = self.plugin_state_capture.as_ref() else {
            return PluginStateSaveReport::not_captured(
                saved,
                PluginStateNotCapturedReason::CompositionUnavailable,
            );
        };
        let Some(binding) = capture.bind_for_project(project) else {
            return PluginStateSaveReport::not_captured(
                saved,
                PluginStateNotCapturedReason::GenerationInactive,
            );
        };
        let generation = binding.generation;
        let coverage_issues = binding.coverage_issues;
        // A normal Save can immediately precede a preset operation. Do
        // not let its BestEffort read invalidate the stopped attachment's
        // last completion. The Project snapshot has already landed.
        let session = self.workspace.session();
        if self.routing_engine.is_some()
            && !session.transport().playing
            && session.control().playback().status == synvelis_workspace::PlaybackStatus::Stopped
            && project.routing.processors.len() == 1
            && let [endpoint] = binding.endpoints.as_slice()
            && !capture.wait_for_audio_completion(*endpoint)
        {
            let mut report = PluginStateSaveReport::not_captured(
                saved,
                PluginStateNotCapturedReason::ProcessPending,
            );
            report.capture_generation = Some(generation);
            report.coverage_issues = coverage_issues;
            return report;
        }
        let Some(bundle_store) = self.store.as_ref() else {
            let mut report = PluginStateSaveReport::base(saved, PluginStateSaveStatus::Failed);
            report.capture_generation = Some(generation);
            report.failure = Some(PluginStateSaveFailure {
                kind: PluginStateSaveFailureKind::Store,
                operation: None,
                readback_operation: None,
                detail: "no project store for plugin-state persistence".to_string(),
            });
            report.coverage_issues = coverage_issues;
            return report;
        };
        let store = match bundle_store.plugin_state_store() {
            Ok(store) => store,
            Err(error) => {
                let mut report = PluginStateSaveReport::base(saved, PluginStateSaveStatus::Failed);
                report.capture_generation = Some(generation);
                report.failure = Some(PluginStateSaveFailure {
                    kind: PluginStateSaveFailureKind::Store,
                    operation: None,
                    readback_operation: None,
                    detail: error.to_string(),
                });
                report.coverage_issues = coverage_issues;
                return report;
            }
        };
        let stored_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or_else(|_| "0".to_string(), |d| d.as_secs().to_string());
        let mut session = PluginStateSession::new(binding.port, store);
        let request = PluginStateSaveRequest {
            project,
            project_revision: saved.revision.0,
            project_head: Some(saved.head.clone()),
            // `BestEffort` is the permissive request floor: the port still
            // records the stronger observed quality verbatim, so nothing
            // is under- or over-reported.
            mode: CaptureMode::BestEffort,
            policy: StateQualityPolicy::Standard,
            stored_at,
        };
        match session.save(&request) {
            Ok(receipt) => {
                PluginStateSaveReport::published(receipt, generation, coverage_issues, saved)
            }
            Err(error) => {
                PluginStateSaveReport::failed(saved, Some(generation), coverage_issues, &error)
            }
        }
    }

    pub(crate) fn clear_frozen_save_plugin_report(&mut self) {
        // A report attached to the previous HEAD must not appear as
        // evidence for a new frozen HEAD, which never captures live state.
        self.last_plugin_state_save = None;
    }

    /// Current project summary for `syn.project.info` / save-open
    /// replies.
    #[must_use]
    pub fn project_info(&self) -> Value {
        let project = self.workspace.session().controller().live();
        let mut info = json!({
            "name": project.name,
            "project_id": project.project_id.to_tagged(),
            "revision": self.workspace.session().controller().live_revision().0,
            "ppqn": project.ppqn.0,
            "saved": self.workspace.session().controller().saved().is_some(),
            "store": self.store.is_some(),
        });
        // TIM-04 (synvelis#128 slice A): additive receipt surface. The
        // field is absent before the first save of this session — an
        // absent field never implies exact state.
        if let Some(report) = &self.last_plugin_state_save
            && let Ok(value) = serde_json::to_value(report)
        {
            info["plugin_state"] = value;
        }
        if let Some(receipt) = &self.last_plugin_state_restore
            && let Ok(value) = serde_json::to_value(receipt)
        {
            info["plugin_state_restore"] = value;
        }
        if let Some(receipt) = &self.last_plugin_state_undo_restore
            && let Ok(value) = serde_json::to_value(receipt)
        {
            info["plugin_state_undo_restore"] = value;
        }
        info
    }

    /// `syn.project.set_ppqn` — changes the project PPQN through
    /// [`ProjectOp::SetProjectPpqn`] (TIM-01 app slice, synvelis#125).
    ///
    /// The app layer owns the wire mapping and the session
    /// preconditions the project layer cannot see: transport stopped,
    /// no open recording transaction (merge-commit in flight), and
    /// automation record disabled. The `old_ppqn` CAS, the
    /// `expected_revision` CAS, the `1..=32767` range, and musical
    /// re-projection stay authoritative in `synvelis-project` — this
    /// method never duplicates them.
    ///
    /// # Errors
    /// [`ErrorBody`] with `codes::INVALID_PARAMS` on malformed params,
    /// a violated precondition, or a project-layer rejection — the
    /// message carries the reason either way.
    pub fn project_set_ppqn(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let old_ppqn = ppqn_param(params, "old_ppqn")?;
        let new_ppqn = ppqn_param(params, "new_ppqn")?;
        let policy = ppqn_policy(params)?;
        let expected_revision = expected_revision_param(self.workspace.session(), params)?;
        project_mutation_gate(self.workspace.session(), "changing project ppqn")?;
        self.workspace
            .session_mut()
            .apply(
                ProjectOp::SetProjectPpqn {
                    old_ppqn,
                    new_ppqn,
                    policy,
                },
                expected_revision,
            )
            .map_err(|e| invalid_params(format!("syn.project.set_ppqn: {e}")))?;
        // The committed change consumes any pending PPQN gesture —
        // the preview it armed described the pre-change grid, and a
        // gesture for a different candidate is stale by definition.
        let applied = self.workspace.session().project().ppqn.0;
        self.ui.ppqn_ui.borrow_mut().committed(applied);
        Ok(self.project_info())
    }

    /// `syn.project.preview_ppqn` — non-destructive dry-run of a
    /// PPQN change (TIM-01 preview slice, synvelis#125).
    ///
    /// Read-only by contract: no session gate applies — transport,
    /// recording, and automation state cannot be affected by a
    /// preview, so the op answers even while `syn.project.set_ppqn`
    /// would be rejected. The project-layer [`preview_ppqn`] walks
    /// the same site enumeration the mutating re-projection runs,
    /// so the report can never drift from what the command would
    /// do.
    ///
    /// # Errors
    /// [`ErrorBody`] with `codes::INVALID_PARAMS` on malformed params
    /// or an out-of-range `new_ppqn`.
    pub fn project_preview_ppqn(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let new_ppqn = ppqn_param(params, "new_ppqn")?;
        let policy = ppqn_policy(params)?;
        let preview = preview_ppqn(self.workspace.session().project(), new_ppqn, policy)
            .map_err(|e| invalid_params(format!("syn.project.preview_ppqn: {e}")))?;
        // Feed the view-owned gesture: a preview matching the pending
        // candidate arms confirm; a foreign or mismatched one leaves
        // the selection untouched, and a bare preview (no pending
        // selection) records nothing. Re-sync first so a mutation
        // that bypassed the gesture cannot leave `current_ppqn`
        // stale enough to reject an honest preview.
        let revision = self.workspace.session().revision().0;
        let live_ppqn = self.workspace.session().project().ppqn.0;
        self.ui.ppqn_ui.borrow_mut().observe_current(live_ppqn);
        let _ = self
            .ui
            .ppqn_ui
            .borrow_mut()
            .record_preview(&preview, revision);
        Ok(ppqn_preview_json(&preview))
    }

    /// `syn.project.import_smf` — imports a Standard MIDI File as a
    /// new MIDI source through [`ProjectOp::ImportMidiSmf`] (TIM-02
    /// app slice, synvelis#126).
    ///
    /// The app layer owns the wire mapping (`params.path` → file
    /// bytes → [`parse_smf`] → session apply) and the session
    /// preconditions shared with the other mutating project ops.
    /// Document validation and source/note identity minting stay in
    /// `synvelis-project`; SMF boundary failures (malformed /
    /// unsupported / overflow) and file IO failures arrive as typed
    /// [`ErrorBody`]s — the kind rides in `details`, never a silent
    /// partial import.
    /// Format 2 is not a DAW import format. Native SMF diagnostics
    /// can inspect independent sequences but cannot create project sources.
    ///
    /// # Errors
    /// [`ErrorBody`] with `codes::INVALID_PARAMS` on malformed params,
    /// a violated precondition, an SMF parse rejection, or a
    /// project-layer rejection; `codes::SERVICE_ERROR` when the file
    /// cannot be read.
    ///
    /// # Panics
    /// When a successful `ImportMidiSmf` apply mints no new source —
    /// an op-contract violation, unreachable by contract.
    pub fn project_import_smf(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let path = string_param(params, "path")?;
        let expected_revision = expected_revision_param(self.workspace.session(), params)?;
        project_mutation_gate(self.workspace.session(), "importing an SMF file")?;
        let bytes = fs::read(path).map_err(|e| smf_io_body("read", path, &e))?;
        let document = parse_smf(&bytes).map_err(|e| smf_error_body(&e))?;
        let summary = json!({
            "format": document.format,
            "division": document.division,
            "tracks": document.tracks.len(),
            "controllers": document.controller_events().len(),
            "bytes": bytes.len(),
        });
        let existing: std::collections::BTreeSet<SourceId> = self
            .workspace
            .session()
            .project()
            .midi_sources
            .keys()
            .copied()
            .collect();
        let revision = self
            .workspace
            .session_mut()
            .apply(ProjectOp::ImportMidiSmf { document }, expected_revision)
            .map_err(|e| invalid_params(format!("syn.project.import_smf: {e}")))?;
        let project = self.workspace.session().project();
        let source_id = project
            .midi_sources
            .keys()
            .find(|id| !existing.contains(id))
            .copied()
            .expect("ImportMidiSmf mints exactly one source");
        let notes = project
            .midi_sources
            .get(&source_id)
            .map_or(0, |source| source.notes.len());
        Ok(json!({
            "source_id": source_id.to_tagged(),
            "path": path,
            "notes": notes,
            "revision": revision.0,
            "import": summary,
        }))
    }

    /// Author one clip's native SMF Note On velocity using a proof captured
    /// on the current project owner. The session stages a single normal
    /// project commit/Undo and refreshes the existing MIDI playback path.
    /// This method is for the local application, not a new gateway grant.
    ///
    /// # Errors
    /// An old loaded owner, stale revision, invalid edit target, or the
    /// current transport/recording state forbids the project mutation.
    pub fn set_smf_clip_note_velocity(
        &mut self,
        owner: &synvelis_project::controller::ProjectBaselineIdentity,
        expected_revision: ProjectRevision,
        clip_id: synvelis_project::ClipId,
        target: synvelis_project::smf::SmfClipNoteVelocityTarget,
        velocity: u8,
    ) -> Result<ProjectRevision, ErrorBody> {
        let session = self.workspace.session();
        if !owner.matches(session.controller()) {
            return Err(invalid_params(
                "SMF note edit belongs to a stale project owner",
            ));
        }
        project_mutation_gate(session, "editing an SMF clip note")?;
        self.workspace
            .session_mut()
            .apply(
                ProjectOp::SetSmfClipNoteVelocity {
                    clip_id,
                    target,
                    velocity,
                },
                expected_revision,
            )
            .map_err(|e| invalid_params(format!("SMF clip velocity: {e}")))
    }

    /// `syn.project.export_smf` — exports one MIDI source to an SMF
    /// file through [`export_smf`] (TIM-02 app slice, synvelis#126).
    ///
    /// Read-only on the project: no mutation gate applies — the
    /// source/document is only read. The SMF is atomically published
    /// at a new destination; an existing file is never replaced.
    /// `params.format` (`"format0"`/
    /// `"format1"`) and `params.division` (PPQN `1..=32767`) are
    /// optional; omitted values default to the source's provenance
    /// document (or the source's own division / Format 0 when none
    /// exists). The reply carries the full
    /// [`synvelis_project::SmfConversionReport`] so rounding error
    /// is never silently dropped.
    ///
    /// # Errors
    /// [`ErrorBody`] with `codes::INVALID_PARAMS` on malformed params
    /// or an [`SmfError`] rejection (`NotFound`/`Unsupported`/
    /// `Malformed`/`Overflow` — the kind rides in `details`);
    /// `codes::SERVICE_ERROR` when publication fails, including an
    /// occupied destination (`io_error.kind = "AlreadyExists"`).
    pub fn project_export_smf(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let source_id = SourceId::from_tagged(string_param(params, "source_id")?)
            .map_err(|e| invalid_params(format!("params.source_id: {e}")))?;
        let path = string_param(params, "path")?;
        let project = self.workspace.session().project();
        // Unknown source is `NotFound` — checked before the default
        // resolution so a missing source never degrades to a
        // misleading division-0 rejection.
        if !project.midi_sources.contains_key(&source_id) {
            return Err(smf_error_body(&SmfError::NotFound(format!(
                "midi source {source_id}"
            ))));
        }
        let (default_division, default_format) = project.smf_documents.get(&source_id).map_or_else(
            || {
                (
                    project
                        .midi_sources
                        .get(&source_id)
                        .map_or(0, |source| source.division.ticks_per_quarter()),
                    SmfFormat::Format0,
                )
            },
            |doc| (doc.division, doc.format),
        );
        let division = optional_u32_param(params, "division")?.unwrap_or(default_division);
        let format = match params.get("format") {
            None | Some(Value::Null) => default_format,
            Some(v) => match v
                .as_str()
                .ok_or_else(|| invalid_params("params.format (string) required"))?
            {
                "format0" => SmfFormat::Format0,
                "format1" => SmfFormat::Format1,
                other => {
                    return Err(invalid_params(format!(
                        "params.format: unknown format {other:?} (format0|format1)"
                    )));
                }
            },
        };
        let file = export_smf(project, &source_id, &SmfExportOptions { format, division })
            .map_err(|e| smf_error_body(&e))?;
        publish_new_smf(Path::new(path), &file.bytes)
            .map_err(|e| smf_io_body("write", path, &e))?;
        let report = &file.report;
        Ok(json!({
            "source_id": source_id.to_tagged(),
            "path": path,
            "format": format,
            "division": division,
            "bytes": file.bytes.len(),
            "report": {
                "event_count": report.event_count,
                "exact_count": report.exact_count,
                "rounded_count": report.rounded_count,
                "max_error": { "num": report.max_error.num, "den": report.max_error.den },
                "unsupported_events": report.unsupported_events,
            },
        }))
    }

    /// Recording-state projection for `syn.recording.info` — the
    /// persisted `Project.recording` entities plus recorder status
    /// (synvelis#115 RCD-01 headless slice; read-only).
    #[must_use]
    pub fn recording_info(&self) -> Value {
        crate::recording::recording_info(self.workspace.session(), &self.recorder)
    }

    /// Guard reasons for the window-close decision
    /// (`syn.window.close_guard`). App-global by contract: the
    /// project/session is shared by every window, so the reasons
    /// never depend on which window asks — the shell composes them
    /// with window topology and applies them only to the last live
    /// window's close.
    #[must_use]
    pub fn close_veto_reasons(&self) -> Vec<&'static str> {
        let mut reasons = Vec::new();
        let session = self.workspace.session();
        let controller = session.controller();
        let live = controller.live_revision();
        let dirty = match controller.saved() {
            Some(saved) => live != saved.revision,
            // Never saved: only edits past revision 0 are unsaved
            // work — a fresh boot project carries nothing to lose.
            None => live.0 > 0,
        };
        if dirty {
            reasons.push("unsaved_changes");
        }
        if session.control().recording().is_some() {
            reasons.push("recording_active");
        }
        if self.recorder.active() {
            reasons.push("recorder_active");
        }
        reasons
    }

    /// Injects the input devices `syn.recorder.*` binds at
    /// `syn.recorder.start` — the device-enumeration seam
    /// (synvelis#114 SV-GUI-05 Option B). Real `DeviceEnumerator`
    /// wiring is a later slice; headless callers inject fake
    /// `Device`s here. Devices are host resources, not project
    /// state — they survive `project.new`/`open` session resets.
    pub fn set_recorder_devices(
        &mut self,
        devices: Vec<Box<dyn ruviform_audio_core::device::Device>>,
    ) {
        self.recorder.set_devices(devices);
    }

    /// Sets transport playing/stopped through the session.
    pub fn transport_set(&mut self, playing: bool) {
        self.workspace.session_mut().set_playing(playing);
    }

    /// Workspace mount-point summary for `syn.workspace.mount`.
    ///
    /// The shell window is host-owned (created from `HostConfig`, not
    /// through `WorkspaceManager`), so it is reported separately from
    /// the manager's tracked windows — which are honestly `[]` until
    /// views mount in SV-GUI-02.
    #[must_use]
    pub fn workspace_info(&self) -> Value {
        let windows: Vec<Value> = self
            .workspace
            .windows()
            .iter()
            .map(|w| json!({ "id": w.id.get(), "title": w.title }))
            .collect();
        json!({
            "shell_window": self.workspace.host.window().get(),
            "windows": windows,
            "views": 0,
            "mounted": true,
        })
    }

    /// Application info for `syn.app.info`.
    #[must_use]
    pub fn app_info(&self) -> Value {
        let (intents, intent_errors) = self.observability.counters();
        json!({
            "name": "synvelis",
            "version": APP_REVISION,
            "host_revision": HOST_REVISION,
            "ipc": ruviform_ui::ipc::SCHEMA_VERSION,
            "backend": {
                "name": self.backend.name,
                "version": self.backend.version,
                "state": format!("{:?}", self.backend.state),
                "notes": self.backend.notes,
            },
            "counters": { "intents": intents, "intent_errors": intent_errors },
            "logging": self.logging_info(),
        })
    }

    /// Logging section for `syn.app.info` — the process-level install
    /// state plus a bounded point-in-time sink snapshot. Never reaches
    /// the logging pipeline itself (the health handle is non-recursive).
    fn logging_info(&self) -> Value {
        let sinks: Vec<Value> = self
            .observability
            .logging_snapshot()
            .map_or_default(|snapshot| {
                snapshot
                    .sinks
                    .iter()
                    .map(|sink| {
                        json!({
                            "sink_index": sink.sink_index,
                            "kind": sink.kind.to_string(),
                            "state": sink.state.to_string(),
                            "events_written": sink.events_written,
                            "dropped_queue_full": sink.dropped_queue_full,
                            "partial_writes": sink.partial_writes,
                            "write_failures": sink.write_failures,
                            "flush_failures": sink.flush_failures,
                            "channel_disconnected": sink.channel_disconnected,
                            "shutdown_abandoned": sink.shutdown_abandoned,
                        })
                    })
                    .collect()
            });
        let degraded: Vec<Value> = self
            .observability
            .logging_degraded()
            .iter()
            .map(|entry| {
                json!({
                    "sink_index": entry.sink_index,
                    "kind": entry.kind.to_string(),
                    "reason": entry.reason,
                })
            })
            .collect();
        json!({
            "state": self.observability.logging_state().as_str(),
            "sinks": sinks,
            "degraded": degraded,
        })
    }

    /// `syn.app.capabilities` の `recorder` 節 — command 面は
    /// `syn.recorder.*` として利用可能だが、実際に録音を開始できるのは
    /// 入力 device が注入されている場合のみ。device 未注入は
    /// `unavailable` + reason で正直に報告し、session owner の
    /// 実態（`status`/`active`/`devices`）をそのまま投影する。
    fn recorder_capabilities(&self) -> Value {
        let devices = self.recorder.device_count();
        if devices == 0 {
            json!({
                "state": "unavailable",
                "reason": "no recorder input device injected",
                "status": self.recorder.status(),
                "active": self.recorder.active(),
                "devices": 0,
            })
        } else {
            json!({
                "state": "available",
                "status": self.recorder.status(),
                "active": self.recorder.active(),
                "devices": devices,
            })
        }
    }

    /// `syn.app.capabilities` の `midi` 節 (TIM-02, synvelis#126) —
    /// headless の `syn.project.import_smf`/`export_smf` op 面は
    /// `available`。OS backend は ruviform `ruviform-midi-device`
    /// (ruviform#253) の OS 別状態を正直に投影する: Windows は
    /// `WinMM` backend 実装済みだが実 port 検証は外部 gate
    /// (`not_run`)、macOS/Linux は backend 未実装で
    /// `unsupported`。SMPTE division は synvelis#129、MIDI 2.0 は
    /// synvelis#130/ruviform#317 で deferred。Format 2 は DAW の
    /// 取り込み・配置・再生では非対応（読み取り専用診断とは別）。
    /// clip→MIDI は clip→plan→wire event の compile まで headless;
    /// instrument node への配送 seam は別 gate。
    fn midi_capabilities(&self) -> Value {
        let subscriptions = self.live_midi_input_subscription_count();
        let live_input = if subscriptions == 0 {
            json!({
                "state": "unavailable",
                "reason": "no explicit live MIDI input subscription composed",
                "subscriptions": 0,
                "pump": "non_rt_ui_pump",
                "backend": "caller_supplied",
                "os_backend": "not_run",
            })
        } else {
            json!({
                "state": "available",
                "subscriptions": subscriptions,
                "pump": "non_rt_ui_pump",
                "backend": "caller_supplied",
                "os_backend": "not_run",
            })
        };
        json!({
            "smf": {
                "state": "available",
                "ops": ["syn.project.import_smf", "syn.project.export_smf"],
                "formats": ["format0", "format1"],
                "division": "ppqn 1..=32767",
            },
            "backend": {
                "windows": {
                    "state": "implemented",
                    "backend": "winmm",
                    "real_port": "not_run",
                    "reason": "ruviform-midi-device (ruviform#253); real-port verification is an external gate",
                },
                "macos": {
                    "state": "unsupported",
                    "reason": "no OS backend implemented (ruviform#253)",
                },
                "linux": {
                    "state": "unsupported",
                    "reason": "no OS backend implemented (ruviform#253)",
                },
            },
            "smpte_original": {
                "state": if matches!(&self.library_import, LibraryImportBinding::LocalBundle(Some(_))) {
                    "available"
                } else {
                    "unavailable"
                },
                "op": "syn.project.import_smpte_smf",
                "inspect_op": "syn.project.inspect_smpte_smf",
                "relocate_op": "syn.project.relocate_smpte_smf",
                "export_original_op": "syn.project.export_smpte_original",
                "formats": ["format0", "format1"],
                "arrangement_clip": false,
                "playable": false,
            },
            "smpte_lane_clip": {
                "state": if matches!(&self.library_import, LibraryImportBinding::LocalBundle(Some(_))) {
                    "available"
                } else {
                    "unavailable"
                },
                "place_op": "syn.project.place_smpte_clip",
                "remove_op": "syn.project.remove_smpte_clip",
                "timeline": "absolute",
                "playable": self.workspace.session().project().smpte_smf_clips.keys().any(|&clip|
                    matches!(self.smpte_clip_status(clip), Some(crate::engine::SmpteClipDelivery::Staged(_)))),
                "playback_scope": "bounded-absolute-note-clips-per-instrument",
                "supported_control_changes": synvelis_player::midi::smpte::SMPTE_TRANSPORT_CONTROL_CHANGES,
                "maximum_absolute_clips_per_instrument": crate::smpte_delivery::MAX_ABSOLUTE_CLIPS_PER_INSTRUMENT,
                "metrical_composition": "disjoint-midi-channels",
            },
            "unsupported": [
                { "feature": "smpte_division", "state": "unsupported", "reason": "legacy MIDI import remains metrical; registered SMPTE note clips use the separate absolute playback path" },
                { "feature": "smf_format2", "state": "unsupported", "reason": "not supported for DAW import, placement, or playback; native preview is read-only" },
                { "feature": "midi2", "state": "unsupported", "reason": "future — synvelis#130 / ruviform#317" },
            ],
            "live_input": live_input,
            "player_clip": {
                "state": "partial",
                "note": "midi-source clips compile to engine-frame MIDI event plans and stage onto the track strip's chain-head instrument node headless; real-plugin playback acceptance is an external gate",
            },
        })
    }

    pub(crate) fn smpte_clip_status(
        &self,
        clip: synvelis_project::ClipId,
    ) -> Option<crate::engine::SmpteClipDelivery> {
        self.routing_engine
            .as_ref()?
            .smpte_clip_status(clip, self.workspace.session().revision())
    }

    /// Capability report for `syn.app.capabilities` — every
    /// not-yet-wired area is listed `unavailable` with a reason, never
    /// silently omitted.
    #[must_use]
    pub fn capabilities(&self) -> Value {
        json!({
            "webview": {
                "state": format!("{:?}", self.backend.state),
                "backend": self.backend.name,
                "version": self.backend.version,
                "notes": self.backend.notes,
            },
            "audio_runtime": { "state": "unavailable", "attached": self.audio.attached() },
            "recorder": self.recorder_capabilities(),
            "workspace": { "state": "available", "mounted": true },
            "project": { "state": "available" },
            "multi_window": { "state": "unavailable", "reason": "deferred to SV-GUI-03" },
            "views": { "state": "available" },
            "signal_flow": {
                "state": "available",
                "scope": "headless read model + visual ops (SF-05 slice 1); canvas deferred",
            },
            "plugins": { "state": "unavailable", "reason": "not wired in SV-GUI-01" },
            "ai": { "state": "unavailable", "reason": "out of scope" },
            "midi": self.midi_capabilities(),
        })
    }

    /// Latest-wins app-state push payload for the `Ready` event.
    pub fn app_state_notify(&mut self) -> ruviform_ui::ipc::Event {
        self.ui.notify_seq += 1;
        ruviform_ui::ipc::Event::Notify {
            seq: self.ui.notify_seq,
            data: json!({
                "app": "synvelis",
                "project": self.project_info(),
                "capabilities": self.capabilities(),
            }),
        }
    }
}

// -- `syn.project.set_ppqn` wire helpers -----------------------------------

fn invalid_params(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, message)
}

fn ppqn_param(params: &Value, key: &str) -> Result<u32, ErrorBody> {
    let value = params
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| invalid_params(format!("params.{key} (u64) required")))?;
    u32::try_from(value).map_err(|_| invalid_params(format!("params.{key} exceeds u32 range")))
}

/// Required string param — same wire contract the service-level
/// `string_param` enforces for ops dispatched inline there.
fn string_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, ErrorBody> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid_params(format!("params.{key} (string) required")))
}

/// Optional `u64 → u32` param — absent or `null` means `None`;
/// domain-range validation stays with the owning layer.
fn optional_u32_param(params: &Value, key: &str) -> Result<Option<u32>, ErrorBody> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| invalid_params(format!("params.{key} must be a u64 fitting u32"))),
    }
}

/// The `expected_revision` CAS mutating ops share — absent/`null`
/// means "current session revision" (no pin).
fn expected_revision_param(
    session: &ProjectSession,
    params: &Value,
) -> Result<ProjectRevision, ErrorBody> {
    match params.get("expected_revision") {
        None | Some(Value::Null) => Ok(session.revision()),
        Some(v) => v
            .as_u64()
            .map(ProjectRevision)
            .ok_or_else(|| invalid_params("params.expected_revision (u64) required")),
    }
}

/// The app-layer mutation gate every project-mutating op shares —
/// transport stopped, no open recording transaction, automation
/// record disabled. The project layer never sees session state, so
/// the precondition lives here; `what` names the attempted change
/// in the rejection message.
pub(crate) fn project_mutation_gate(session: &ProjectSession, what: &str) -> Result<(), ErrorBody> {
    if session.transport().playing {
        return Err(invalid_params(format!(
            "transport is playing — stop transport before {what}"
        )));
    }
    if session.control().recording().is_some() {
        return Err(invalid_params(format!(
            "recording transaction open — commit or abort it before {what}"
        )));
    }
    if session.control().record_enabled() {
        return Err(invalid_params(format!(
            "automation record is enabled — disable it before {what}"
        )));
    }
    Ok(())
}

/// Maps an [`SmfError`] onto a wire [`ErrorBody`] — the typed kind
/// rides in `details.smf_error` so headless callers branch on
/// structure, not on message text.
fn smf_error_body(error: &SmfError) -> ErrorBody {
    let (kind, offset, detail) = match error {
        SmfError::Malformed { offset, detail } => ("malformed", Some(*offset), detail.clone()),
        SmfError::Unsupported { detail } => ("unsupported", None, detail.clone()),
        SmfError::Overflow { detail } => ("overflow", None, detail.clone()),
        SmfError::NotFound(what) => ("not_found", None, what.clone()),
    };
    let mut body = invalid_params(error.to_string());
    body.details = Some(json!({
        "smf_error": { "kind": kind, "offset": offset, "detail": detail },
    }));
    body
}

/// Stages beside the requested destination and publishes using the
/// existing no-replace filesystem operation. A failed write only
/// affects the owned stage; ambiguous publication is never retried.
fn publish_new_smf(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut staged = StagedFile::create(path).map_err(|error| {
        let fallback = match error.kind() {
            FileErrorKind::InvalidInput => io::ErrorKind::InvalidInput,
            FileErrorKind::Unsupported => io::ErrorKind::Unsupported,
            _ => io::ErrorKind::Other,
        };
        let kind = std::error::Error::source(&error)
            .and_then(|source| source.downcast_ref::<io::Error>())
            .map(io::Error::kind)
            // Exhaustion of private stage names is not a destination conflict.
            .filter(|kind| *kind != io::ErrorKind::AlreadyExists)
            .unwrap_or(fallback);
        io::Error::new(kind, error)
    })?;
    staged.write_all(bytes)?;

    match staged.seal().publish(PublishOptions::new(
        PublishMode::CreateNew,
        Durability::BestEffort,
    )) {
        Ok(mut receipt) => {
            if let Some(handle) = receipt.take_recovery_handle() {
                let _ = handle.cleanup();
            }
            Ok(())
        }
        Err(mut failure) => {
            // Only the library's classified collision means definite
            // no-replace; don't reinterpret an ambiguous OS error.
            let kind = match failure.kind() {
                PublishFailureKind::DestinationExists => io::ErrorKind::AlreadyExists,
                PublishFailureKind::Unsupported => io::ErrorKind::Unsupported,
                _ => io::ErrorKind::Other,
            };
            if matches!(
                failure.effect(),
                PublishEffect::NotPublished | PublishEffect::Published
            ) && let Some(handle) = failure.take_recovery_handle()
            {
                let _ = handle.cleanup();
            }
            Err(io::Error::new(kind, failure.to_string()))
        }
    }
}

/// Maps an SMF file IO failure onto a wire [`ErrorBody`] — file
/// boundary failures are `service_error` with the io `kind` in
/// `details`, distinct from SMF-domain rejections.
fn smf_io_body(action: &str, path: &str, error: &std::io::Error) -> ErrorBody {
    let mut body = ErrorBody::new(
        codes::SERVICE_ERROR,
        format!("smf {action} {path:?} failed: {error}"),
    );
    body.details = Some(json!({
        "io_error": {
            "action": action,
            "path": path,
            "kind": format!("{:?}", error.kind()),
        },
    }));
    body
}

/// Maps the wire `policy`/`rounding` strings onto
/// [`PpqnConversionPolicy`]. The policy is required command input —
/// a PPQN change can never silently quantize a stored musical
/// position — and `round` requires an explicit ruviform rounding.
fn ppqn_policy(params: &Value) -> Result<PpqnConversionPolicy, ErrorBody> {
    let policy = params
        .get("policy")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid_params("params.policy (string) required"))?;
    let rounding = match params.get("rounding") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| invalid_params("params.rounding (string) required"))?,
        ),
    };
    match (policy, rounding) {
        ("exact", None) => Ok(PpqnConversionPolicy::Exact),
        ("exact", Some(_)) => Err(invalid_params(
            "params.rounding is only valid with policy \"round\"",
        )),
        ("round", Some(r)) => {
            let rounding = match r {
                "floor" => Rounding::Floor,
                "ceil" => Rounding::Ceil,
                "toward_zero" => Rounding::TowardZero,
                "away_from_zero" => Rounding::AwayFromZero,
                "nearest_even" => Rounding::NearestEven,
                _ => {
                    return Err(invalid_params(format!(
                        "params.rounding: unknown rounding {r:?}"
                    )));
                }
            };
            Ok(PpqnConversionPolicy::Round(rounding))
        }
        ("round", None) => Err(invalid_params(
            "params.rounding required when policy is \"round\"",
        )),
        (other, _) => Err(invalid_params(format!(
            "params.policy: unknown policy {other:?}"
        ))),
    }
}

/// Wire name for a [`PpqnConversionPolicy`] — delegates to the
/// workspace read model so op JSON and the UI projection share one
/// vocabulary.
fn ppqn_policy_name(policy: PpqnConversionPolicy) -> &'static str {
    synvelis_workspace::state::ppqn_policy_name(policy)
}

/// Wire name for a ruviform [`Rounding`] — delegates to the
/// workspace read model (see [`ppqn_policy_name`]).
fn rounding_name(rounding: Rounding) -> &'static str {
    synvelis_workspace::state::ppqn_rounding_name(rounding)
}

fn ppqn_site_json(site: &PpqnPreviewSite) -> Value {
    json!({
        "kind": site.kind,
        "instance": site.instance,
        "part": site.part,
        "tick": site.tick,
        "projected": site.projected,
    })
}

/// JSON shape of [`synvelis_project::PpqnChangePreview`] — the
/// read-only report `syn.project.preview_ppqn` returns. `effects`
/// carries the informational surfaces: the decided Snap/Grid policy
/// (explicit quanta are fixed project ticks, preserved across the
/// change — only musical spacing moves, quantified for the shipped
/// default quantum) and the SMF-export division note.
fn ppqn_preview_json(preview: &PpqnChangePreview) -> Value {
    let snap_effect = synvelis_workspace::snap::snap_unit_ppqn_effect(
        synvelis_workspace::SnapUnit::Explicit(
            synvelis_workspace::snap::DEFAULT_SNAP_QUANTUM_TICKS,
        ),
        preview.old_ppqn,
        preview.new_ppqn,
    );
    json!({
        "old_ppqn": preview.old_ppqn,
        "new_ppqn": preview.new_ppqn,
        "policy": ppqn_policy_name(preview.policy),
        "rounding": match preview.policy {
            PpqnConversionPolicy::Exact => Value::Null,
            PpqnConversionPolicy::Round(r) => json!(rounding_name(r)),
        },
        "site_count": preview.site_count,
        "inexact": preview.inexact.iter().map(ppqn_site_json).collect::<Vec<_>>(),
        "overflow_sites": preview.overflow_sites.iter().map(ppqn_site_json).collect::<Vec<_>>(),
        "exact_ok": preview.exact_ok,
        "round_ok": preview.round_ok,
        "applies": preview.applies,
        "rejection": preview.rejection,
        "effects": {
            "snap_grid": format!(
                "explicit snap/grid quanta are fixed project ticks and are preserved across the ppqn change; only musical spacing moves — default {}",
                snap_effect.describe(),
            ),
            "smf_export": "export division stays an explicit option inside the same 1..=32767 SMF PPQ range",
        },
    })
}

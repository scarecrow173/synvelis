//! `synvelis-app` — the Synvelis product application composition root
//! and GUI host boundary (Issue #110 / SV-GUI-01, Issue #175 /
//! SV-GPUI-01).
//!
//! This crate owns the single place where the product's runtime
//! services are assembled: the project session, workspace manager,
//! audio-runtime slot, recorder slot, and observability owner are
//! composed into [`SynvelisApp`], and [`AppService`] exposes them to
//! the frontend through the `ruviform-ipc` `syn.*` op surface.
//!
//! ## Layer boundary
//!
//! The library half is headless — it never imports a windowing or
//! GPUI type. The native entry point is behind the non-default
//! `native` feature so `cargo check
//! --workspace` stays a headless verification path. GUI, CLI, and
//! headless callers all reach the same [`ruviform_ui::UiRuntime`] +
//! [`Service`] contract, so the single-project-source-of-truth
//! invariant holds on every surface.
//!
//! SV-GPUI-01 adds the driver-neutral native lane: [`NativeShell`]
//! routes the RF386 [`ruviform_ui::WindowDriver`] contract onto the
//! same sealed runtime, [`ViewBinding`] is the typed adapter native
//! views speak, and the `synvelis-native` binary (feature `native`)
//! assembles the GPUI standard driver — the only place `gpui` types
//! enter the tree.
//!
//! ## Ops
//!
//! `syn.app.info`, `syn.app.capabilities`, `syn.app.quit`,
//! `syn.project.new`, `syn.project.open`, `syn.project.save`,
//! `syn.project.reload`, `syn.project.info`, `syn.transport.set`, `syn.workspace.mount` —
//! see [`service::OPS`].

#[cfg(test)]
extern crate self as synvelis_app;
#[cfg(test)]
#[path = "../tests/common/tim03_l1.rs"]
#[allow(dead_code)]
mod tim03_l1;

pub mod app;
pub mod automation;
pub mod binding;
pub mod bounce_copy;
mod bundle_form;
mod clip_gain_screen;
pub mod composition;
mod control_route;
pub mod controller_input;
mod controller_screen;
pub mod credentials;
pub mod engine;
pub mod error;
pub mod external_clock;
pub mod freeze_track;
mod freeze_track_screen;
mod frozen_save;
pub mod host;
mod library_connection_editor;
mod library_connection_form;
#[cfg(any(feature = "native", test))]
mod library_delivery;
#[cfg(feature = "native")]
mod library_gpui;
mod library_jobs;
pub mod library_provider;
pub mod logging;
pub mod midi_input;
pub mod monitoring;
mod picture_cut_surface;
#[cfg(feature = "native")]
mod picture_preview;
#[cfg(feature = "native")]
pub use picture_preview::ProductPictureOutput;
#[cfg(feature = "native")]
mod dock_screen;
pub mod plugin_catalog;
pub mod plugin_dock;
pub mod plugin_registry;
mod random_hold_screen;
pub mod recording;
pub mod render;
mod render_availability;
pub mod revision;
pub mod screens;
pub mod script_editor;
pub mod service;
pub mod shell;
mod smpte_delivery;
pub mod ui_ops;
#[cfg(feature = "uitest")]
pub mod uitest;
mod vcs_mounted_screen;
pub mod vstpreset;

pub use app::{
    AudioRuntimeSlot, LibraryImportServices, ObservabilityOwner, RecorderSlot, SynvelisApp,
};
pub use automation::{
    AUTX_ACTION_TARGET, AUTX_MACRO_TARGET, AUTX_PALETTE_TARGET, AUTX_RUN_TARGET,
    AUTX_WORKFLOW_TARGET, ActionPaletteScreenState, AutomationCommand, AutomationScreenPublish,
    AutomationScreenState, MacroBrowserScreenState, RunMonitorScreenState,
    WorkflowEditorScreenState, action_palette_screen_spec, automation_screen_spec,
    decode_automation_command, is_autx_target, macro_browser_screen_spec,
    mount_action_palette_view, mount_automation_view, mount_macro_browser_view,
    mount_run_monitor_view, mount_workflow_editor_view, palette_categories,
    run_monitor_screen_spec, workflow_editor_screen_spec,
};
pub use binding::{BindingNotice, ProjectionRow, ViewBinding};
pub use composition::{
    ProductOutOfProcessPlugin, ProductPlugin, compose_product_routing,
    compose_product_routing_with_plugins, compose_routing_engine,
    compose_routing_engine_with_live_inputs, compose_routing_engine_with_out_of_process,
    compose_routing_engine_with_out_of_process_and_live_inputs, compose_split_routing_engine,
    compose_split_routing_engine_with_plugins,
};
pub use credentials::{
    AssetCredentialResolver, CREDENTIAL_ENVELOPE_PREFIX, CREDENTIAL_STORE_SERVICE,
    CredentialEntryState, CredentialStore, CredentialStoreFailure, credential_store_user,
    encode_credential_envelope,
};
pub use engine::{
    SessionEngineConfig, SessionEngineError, SessionRoutingCallback, SessionRoutingControl,
    SessionRoutingEngine, SessionRoutingSplit,
};
pub use error::{AppError, AssetError, AssetErrorKind};
pub use host::{HeadlessWindowHost, ShellWindowHost};
pub use library_provider::provider_id_for_root;
pub use logging::{
    CliOverrides, EnvOverrides, HostLog, InstallState, LogInstallError, LogSettings, SettingsError,
    install, parse_args, to_logging_config,
};
pub use midi_input::{
    LiveMidiInput, LiveMidiInputOwner, LiveMidiInputPumpReport, LiveMidiInputStatus,
    LiveMidiInputSubscriptions,
};
pub use plugin_catalog::service::{PluginScanRunners, ScanRunnerProvisionError, TrustedScanRunner};
pub use plugin_dock::{
    PLUGIN_DOCK_PANEL_KEY, PLUGIN_DOCK_SLOT_KEY, PLUGIN_DOCK_STATUS_KEY, PluginDock,
    PluginDockBinding, PluginDockError, PluginDockPlacement, PluginDockReport, PluginDockSnapshot,
    PluginDockStatus, PluginEditorHost, mount_plugin_dock_view, plugin_dock_screen_spec,
    session_state_mode, session_state_name,
};
pub use plugin_registry::{
    ExplicitPluginArtifact, ExplicitPluginRegistry, PluginArtifactFormat, PluginRegistryEntry,
    PluginRegistryError, parse_artifact_spec, parse_artifact_specs,
};
pub use render::{
    BranchDiffScreenState, RCP_BRANCH_TARGET, RCP_RENDER_TARGET, RCP_REQUEST_TARGET,
    RenderRequestScreenState, RenderStatusScreenState, apply_render_view_command,
    branch_diff_screen_spec, decode_render_command, mount_branch_diff_view,
    mount_render_request_view, mount_render_status_view, render_request_screen_spec,
    render_status_screen_spec,
};
pub use render_availability::RenderAvailabilityView;
pub use revision::{APP_ASSET_SCHEMA, AssetManifest, HOST_REVISION, MANIFEST_NAME, check_bundle};
pub use screens::{
    InspectorRow, InspectorScreenState, MainScreenState, MeterScreenState, MixerScreenState,
    MountSpec, PendingMount, PpqnScreenState, TransportScreenState, VcsScreenState, VizScreenState,
    WaveformScreenState, history_screen_spec, log_screen_state_update, main_screen_spec,
    main_view_id, main_view_instance, main_view_targets, mixer_gain_target, mixer_strip_targets,
    mount_main_view, mount_secondary_view, mount_variant_diff_view, mount_vcs_history_view,
    secondary_screen_spec, secondary_view_id, secondary_view_instance, secondary_view_targets,
    seek_range_seconds,
};
pub use script_editor::{
    SV_SCRIPT_API_TARGET, SV_SCRIPT_COMPLETIONS_TARGET, SV_SCRIPT_DIAGNOSTICS_TARGET,
    SV_SCRIPT_TARGET, ScriptEditorCommand, ScriptEditorScreenState, decode_script_editor_command,
    mount_script_editor_view, script_editor_screen_spec,
};
pub use service::{AppService, OPS};
pub use shell::NativeShell;

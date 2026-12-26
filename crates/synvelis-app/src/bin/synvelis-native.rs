//! `synvelis-native` — the native desktop entry point (the `native`
//! feature, SV-GPUI-01 / Issue #175).
//!
//! This binary is the composition-root exception: the only place GPUI
//! enters the product tree. It assembles the RF386 standard driver
//! ([`GpuiDriver`]), the shared app (`SynvelisApp` → `AppService` →
//! `UiRuntime` inside [`NativeShell`]), mounts the product's minimal
//! screen spec (`Panel > Tabs > Seek`/`Fader`, RF387) through the
//! driver's `create_view_window` seam, and drives the shell through
//! the driver's blocking event loop. The view's `AttachEpoch` is
//! minted by the session-owned allocator on [`SynvelisApp`] before the
//! app is sealed; the logical `view_id` is the persisted identity,
//! never the epoch.
//!
//! Startup installs the process-global logging subscriber first. Then it
//! composes the app, opens the main native window, and runs the event loop.
//! The driver's `WindowCapabilities` snapshot is logged verbatim —
//! `ime` stays `Unsupported` (Issue #389 owner) and
//! `native_surface_slot` reports the real backend availability; the
//! process never claims a native capability it does not have.
//!
//! Logging flags: `--log[=FILTER]`, `--log-file <DIR>`,
//! `--log-format text|jsonl` — common logging options.
//! Environment: `SYNVELIS_LOG`, `SYNVELIS_LOG_FILE`,
//! `SYNVELIS_LOG_FORMAT`, `SYNVELIS_PROJECT_DIR`,
//! `SYNVELIS_PLUGIN_ARTIFACTS` (sv#176 explicit plugin registry —
//! `vst3=PATH|clap=PATH`; unset keeps the empty registry and malformed
//! input fails startup closed), `SYNVELIS_PLUGIN_SCANNER_VST3` /
//! `SYNVELIS_PLUGIN_SCANNER_VST3_SHA256` and the matching CLAP pair
//! (optional exact scan-only runner pins; partial or mismatched
//! configuration fails startup closed),
//! `SYNVELIS_PLUGIN_L1_ROUTES` (optional startup JSON array of explicit
//! `format`, `descriptor`, `artifact_sha256`, `runner` (absolute path), and
//! `runner_sha256` fields; only previously load-authorized registry rows with
//! exactly matching identities use the production L1 instance route. Unset
//! or `[]` retains L0, invalid or unavailable selection rejects composition.
//! Scan-only configuration grants no runtime runner authority; the existing
//! explicit registry metadata scan remains in-process. Provisioned runner
//! installations must stay stable; no per-spawn runner hash is implied),
//! `SYNVELIS_SECOND_WINDOW` (SV-GUI-04 slice 1 — `1`/`true`/`yes`/`on`
//! mounts a second window carrying the transport-deck view `view-2`
//! on the same app/session; unset keeps the single-window boot),
//! `SYNVELIS_VCS_HISTORY` (VCS-04 native mount — same truthy values
//! opens a `VcsHistory` view through `syn.vcs.visual{action:"open"}`
//! and mounts its read-only History/A-B spec on its own window;
//! unset keeps no VCS window),
//! `SYNVELIS_LIBRARY_DIR` (ALIB-05, synvelis#89 — an existing folder
//! binds the real `LocalFolderProvider` backend so `syn.library.*`
//! ops project live provider state), `SYNVELIS_LIBRARY_GIT_REMOTE` and
//! `SYNVELIS_LIBRARY_GIT_MIRROR_ROOT` (optional Git connection, together;
//! the existing absolute mirror root must be outside the project and library;
//! optional `SYNVELIS_LIBRARY_GIT_REF` defaults to `HEAD`; incomplete or
//! invalid Git settings stop startup without echoing their values), `SYNVELIS_LIBRARY_CACHE_DIR` (ALIB-CACHE-UX-1 — an
//! existing-or-creatable folder binds the ALIB-03 `LibraryCache`
//! over browse/search; unset keeps direct provider calls, unusable
//! falls back to direct with a diagnostic), and
//! `SYNVELIS_ASSET_LIBRARY` (ALIB-05 native mount —
//! same truthy values open an `AssetLibrary` view through
//! `syn.library.visual{action:"open"}` and mount the
//! `syn.library.view` spec verbatim on its own window; unset keeps
//! no library window).
//! `SYNVELIS_THEME_PREFERENCES` is a session-only JSON appearance override;
//! normal appearance choices are stored in the user configuration directory.
//!
//! Exit codes: `0` clean shutdown (last window destroyed /
//! `syn.app.quit`), `3` plugin-registry, service-registration,
//! window-creation, or driver-loop failure, `4` logging configuration error.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ruviform_observability::logging::{LoggingHealth, SinkDegraded};
use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::driver::{DriverEvent, WindowLifecycle};
use ruviform_ui::view::{AttachEpochAllocator, ViewHost, ViewSpec};
use ruviform_ui::{
    BackendReport, Capability, LogicalPosition, LogicalSize, WindowCapabilities, WindowDriver,
    WindowId, WindowSpec,
};
use ruviform_ui_gpui::{GpuiDriver, ViewMount, ViewMountPin};
use serde_json::json;
#[path = "synvelis-native/appearance.rs"]
mod appearance;
#[path = "synvelis-native/library_connections.rs"]
mod library_connections;
#[path = "synvelis-native/library_git.rs"]
mod library_git;
#[path = "synvelis-native/workspace_window.rs"]
mod workspace_window;
use appearance::LiveAppearance;

use synvelis_app::composition::{
    ProductPluginRegistryRebuildError, ProductRoutingReattachPolicy,
    compose_product_routing_with_policy, compose_script_editor_authority,
};
use synvelis_app::logging::{self, EnvOverrides};
use synvelis_app::plugin_dock::NativeSlotProjectionState;
use synvelis_app::plugin_registry::l1_routes::{ProductL1RouteError, ProductL1Routes};
use synvelis_app::screens::mount_library_view;
use synvelis_app::script_editor::ScriptEditorHost;
use synvelis_app::{
    AssetCredentialResolver, AutomationScreenPublish, ExplicitPluginRegistry, LogSettings,
    MainScreenState, MountSpec, NativeShell, PendingMount, PluginScanRunners, SynvelisApp,
    VcsScreenState, log_screen_state_update, main_view_id, main_view_targets,
    mount_automation_view, mount_main_view, mount_secondary_view, mount_vcs_history_view,
    parse_artifact_specs, secondary_view_id, secondary_view_targets,
};

/// UI tick cadence — job drain, outbox flush, and clock advance rate.
const TICK: Duration = Duration::from_millis(16);

/// Opens the project bundle named by `SYNVELIS_PROJECT_DIR` — creating it
/// when the path does not exist yet — so Save/Reload act on a real bundle.
/// Without the variable the boot project stays unsaved (Save reports that).
fn open_boot_project(app: &mut SynvelisApp) {
    let Some(dir) = std::env::var_os("SYNVELIS_PROJECT_DIR") else {
        return;
    };
    let path = dir.to_string_lossy();
    let result = if std::path::Path::new(&dir).exists() {
        app.project_open(&path)
    } else {
        app.project_new(&path, None)
    };
    if let Err(e) = result {
        tracing::error!(error = %e, "boot project bundle failed");
    }
}

/// Product routing composition (PC-C4 drain slice, synvelis#101):
/// attaches the session routing engine — `PluginHostProcessors` over
/// a fresh `PluginHost`, catalog cell, report drain — through
/// [`compose_routing_engine`], so `syn.control.*` ops and the
/// `ui_pump` control/drain cadence run the real path. The product
/// loads only the explicit artifacts named by
/// `SYNVELIS_PLUGIN_ARTIFACTS`; unset keeps the historical empty
/// registry and plugin-bound processors fail typed `PluginUnavailable`,
/// never fabricated.
/// `media_root` is the verified blob store beside the bundle —
/// `<SYNVELIS_PROJECT_DIR>/media`; without a boot project dir the
/// untitled session keeps the engine stub (no media root exists to
/// serve, and project recreate detaches anyway — per-project
/// re-attach is the deferred engine-wiring slice).
fn compose_product_routing(app: &mut SynvelisApp) -> Result<(), ExitCode> {
    let artifacts = match explicit_product_artifacts() {
        Ok(artifacts) => artifacts,
        Err(error) => {
            eprintln!("synvelis-native: plugin registry rejected: {error}");
            tracing::error!(error = %error, "explicit plugin registry rejected");
            return Err(ExitCode::from(3));
        }
    };
    let routes = explicit_product_l1_routes().map_err(|error| {
        eprintln!("synvelis-native: plugin L1 selection rejected: {error}");
        tracing::error!(error = %error, "explicit plugin L1 selection rejected");
        ExitCode::from(3)
    })?;
    let policy = ProductRoutingReattachPolicy::new(move || {
        let registry = ExplicitPluginRegistry::load(artifacts.clone())
            .map_err(|error| ProductPluginRegistryRebuildError::new(error.to_string()))?;
        for entry in registry.entries() {
            tracing::info!(
                format = entry.format.as_str(),
                artifact = %entry.artifact_path.display(),
                plugin_id = entry.descriptor.id,
                plugin_name = entry.descriptor.name,
                version = entry.descriptor.version,
                artifact_sha256 = entry.artifact_identity.as_ref().map(ruviform_plugin_core::PluginArtifactIdentity::value),
                "explicit plugin artifact registered"
            );
        }
        let composition = routes
            .compose(registry)
            .map_err(|error| ProductPluginRegistryRebuildError::new(error.to_string()))?;
        for plugin in &composition.out_of_process {
            tracing::info!(
                plugin_id = plugin.spec.descriptor.id,
                "explicit production L1 instance route provisioned"
            );
        }
        Ok(composition)
    });
    let project_dir = std::env::var_os("SYNVELIS_PROJECT_DIR").map(PathBuf::from);
    compose_product_routing_with_policy(app, project_dir, policy).map_err(|error| {
        eprintln!("synvelis-native: plugin registry rejected: {error}");
        tracing::error!(error = %error, "explicit plugin registry rejected");
        ExitCode::from(3)
    })
}

/// Resolve optional pinned scan-only runners. Each ABI requires both the
/// exact runner path and its distribution-pinned SHA-256; partial or false
/// configuration fails startup closed instead of scanning with a substitute.
fn compose_plugin_scan_runners() -> Result<PluginScanRunners, String> {
    use synvelis_app::PluginArtifactFormat;

    let mut runners = PluginScanRunners::default();
    for (format, path_var, digest_var) in [
        (
            PluginArtifactFormat::Vst3,
            "SYNVELIS_PLUGIN_SCANNER_VST3",
            "SYNVELIS_PLUGIN_SCANNER_VST3_SHA256",
        ),
        (
            PluginArtifactFormat::Clap,
            "SYNVELIS_PLUGIN_SCANNER_CLAP",
            "SYNVELIS_PLUGIN_SCANNER_CLAP_SHA256",
        ),
    ] {
        let path = std::env::var(path_var).ok();
        let digest = std::env::var(digest_var).ok();
        let (path, digest) = match (path, digest) {
            (Some(path), Some(digest)) => (path, digest),
            (None, None) => continue,
            _ => {
                return Err(format!(
                    "{path_var} and {digest_var} must be configured together"
                ));
            }
        };
        let digest = ruviform_plugin_core::ArtifactSha256::new(digest)
            .map_err(|error| format!("{digest_var} is not a SHA-256 hex digest: {error}"))?;
        runners
            .provision(format, PathBuf::from(&path), digest)
            .map_err(|error| format!("{path_var} provisioning failed: {error:?}"))?;
    }
    Ok(runners)
}

/// `SYNVELIS_PLUGIN_ARTIFACTS` を process boundary で解釈する。
/// 形式は `vst3=PATH|clap=PATH`。未設定は従来どおり空 registry、
/// 設定済みで不正なら製品は fail-closed に起動を拒否する。
fn explicit_product_artifacts()
-> Result<Vec<synvelis_app::ExplicitPluginArtifact>, synvelis_app::PluginRegistryError> {
    let raw = match std::env::var("SYNVELIS_PLUGIN_ARTIFACTS") {
        Ok(raw) => raw,
        Err(std::env::VarError::NotPresent) => return Ok(Vec::new()),
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(synvelis_app::PluginRegistryError::InvalidSpecEncoding);
        }
    };
    parse_artifact_specs(&raw)
}

/// Separate trusted startup selection of runtime L1 routes. Scanner
/// environment values are never consulted for this instance authority.
fn explicit_product_l1_routes() -> Result<ProductL1Routes, ProductL1RouteError> {
    match std::env::var("SYNVELIS_PLUGIN_L1_ROUTES") {
        Ok(raw) => ProductL1Routes::parse(&raw),
        Err(std::env::VarError::NotPresent) => Ok(ProductL1Routes::default()),
        Err(std::env::VarError::NotUnicode(_)) => Err(ProductL1RouteError::InvalidConfiguration),
    }
}

/// Reads `SYNVELIS_LOG*` at the process boundary — the library never
/// touches `std::env` itself.
fn env_overrides() -> EnvOverrides {
    EnvOverrides {
        log: std::env::var("SYNVELIS_LOG").ok(),
        log_file: std::env::var("SYNVELIS_LOG_FILE").ok().map(Into::into),
        log_format: std::env::var("SYNVELIS_LOG_FORMAT").ok(),
    }
}

/// SYN-OBS-01: the process entry point resolves product settings and
/// installs the global subscriber at most once.
fn install_logging() -> Result<logging::HostLog, ExitCode> {
    let cli = match logging::parse_args(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(cli) => cli,
        Err(e) => {
            eprintln!("synvelis-native: {e}");
            return Err(ExitCode::from(4));
        }
    };
    let settings = match LogSettings::resolve(&cli, &env_overrides()) {
        Ok(settings) => settings,
        Err(e) => {
            eprintln!("synvelis-native: {e}");
            return Err(ExitCode::from(4));
        }
    };
    let host_log = match logging::install(&settings) {
        Ok(host_log) => host_log,
        Err(e) => {
            eprintln!("synvelis-native: {e}");
            return Err(ExitCode::from(4));
        }
    };
    tracing::info!(
        state = host_log.state().as_str(),
        "synvelis-native logging install"
    );
    for entry in host_log.degraded() {
        tracing::warn!(sink = entry.sink_index, kind = %entry.kind, "logging sink degraded");
    }
    Ok(host_log)
}

fn capability_str(c: Capability) -> &'static str {
    match c {
        Capability::Supported => "supported",
        _ => "unsupported",
    }
}

fn log_capabilities(caps: &WindowCapabilities) {
    tracing::info!(
        resize = capability_str(caps.resize),
        focus = capability_str(caps.focus),
        scale_factor = capability_str(caps.scale_factor),
        multi_window = capability_str(caps.multi_window),
        ime = capability_str(caps.ime),
        native_surface_slot = capability_str(caps.native_surface_slot),
        "gpui driver capabilities"
    );
}

/// Location only; never derive user preferences from the open project.
fn product_preference_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let dir = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let dir = std::env::var_os("HOME").map(|home| {
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
    });
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    dir.filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("synvelis").join("appearance.json"))
}

/// Restore the versioned preference for every window, outside project
/// and workspace storage. Bad overrides keep the shipped dark default.
fn product_appearance() -> Option<LiveAppearance> {
    let preferences = match std::env::var("SYNVELIS_THEME_PREFERENCES") {
        Ok(text) => Some(text),
        Err(std::env::VarError::NotPresent) => None,
        // An explicitly set but invalid override is still session-only.
        Err(std::env::VarError::NotUnicode(_)) => Some(String::new()),
    };
    match LiveAppearance::new(preferences.as_deref(), product_preference_path()) {
        Ok(appearance) => Some(appearance),
        Err(e) => {
            tracing::warn!(error = %e, "invalid packaged theme — fallback palette");
            None
        }
    }
}

/// Truthy env gate — `1`/`true`/`yes`/`on` (case-insensitive,
/// surrounding whitespace ignored); unset or anything else is off.
/// Read at the process boundary only — the library never touches
/// `std::env`.
fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// `SYNVELIS_SECOND_WINDOW` — the SV-GUI-04 slice-1 gate for the
/// second native window (synvelis#113).
fn second_window_enabled() -> bool {
    env_flag("SYNVELIS_SECOND_WINDOW")
}

/// `SYNVELIS_VCS_HISTORY` — the VCS-04 native-mount gate
/// (synvelis#95): opens a `VcsHistory` view through
/// `syn.vcs.visual{action:"open"}` and mounts its read-only
/// History/A-B spec on its own window.
fn vcs_history_enabled() -> bool {
    env_flag("SYNVELIS_VCS_HISTORY")
}

/// AUTX-07 (synvelis#266): when set, the four automation surfaces
/// (Action Palette, Macro Browser, Workflow Editor, Run Monitor) open
/// as detached views — one window each, the same spawn contract as
/// the env-gated VCS History mount. The surfaces render their honest
/// empty states until `syn.autx.catalog` pushes authority data.
fn autx_views_enabled() -> bool {
    env_flag("SYNVELIS_AUTX_VIEWS")
}

/// `SYNVELIS_ASSET_LIBRARY` — the ALIB-05 native-mount gate
/// (synvelis#89): opens an `AssetLibrary` view through
/// `syn.library.visual{action:"open"}` and mounts the
/// `syn.library.view` spec verbatim on its own window.
fn asset_library_enabled() -> bool {
    env_flag("SYNVELIS_ASSET_LIBRARY")
}

/// Local-folder errors keep their previous non-fatal behavior.
fn register_local_folder(
    registry: &mut synvelis_library::ProviderRegistry,
    root: &std::path::Path,
) -> bool {
    // Canonicalize once: the provider id hashes this spelling and
    // `LocalFolderProvider` re-canonicalizes idempotently, so env
    // aliases of one folder share one cache identity.
    let canonical = match root.canonicalize() {
        Ok(path) => path,
        Err(e) => {
            eprintln!(
                "synvelis-native: SYNVELIS_LIBRARY_DIR {} is not a usable local folder: {e}",
                root.display()
            );
            tracing::error!(root = %root.display(), error = %e, "library provider root unusable — local provider not registered");
            return false;
        }
    };
    let id = synvelis_app::provider_id_for_root(&canonical);
    let provider = match synvelis_library::LocalFolderProvider::new(id, &canonical) {
        Ok(provider) => provider,
        Err(e) => {
            eprintln!(
                "synvelis-native: SYNVELIS_LIBRARY_DIR {} is not a usable local folder: {e}",
                root.display()
            );
            tracing::error!(root = %root.display(), error = %e, "library provider root unusable — local provider not registered");
            return false;
        }
    };
    if let Err(e) = registry.register(
        synvelis_library::ProviderDescriptor {
            id,
            kind: synvelis_library::ProviderKind::LocalFolder,
            display_name: "Local Folder".to_string(),
        },
        Arc::new(provider),
    ) {
        // A fresh registry cannot refuse a fresh provider — a
        // rejection here is a code defect, logged rather than hidden.
        tracing::error!(error = %e, "library provider registration failed — local provider not registered");
        return false;
    }
    true
}

/// Bind both providers in the same registry. Git is optional, but explicit
/// Git configuration must not silently turn into a Local-only session.
fn compose_library_backend(app: &mut SynvelisApp) -> Result<(), &'static str> {
    let config_dir =
        product_preference_path().and_then(|p| p.parent().map(std::path::Path::to_owned));
    let local = std::env::var_os("SYNVELIS_LIBRARY_DIR").map(PathBuf::from);
    let project = std::env::var_os("SYNVELIS_PROJECT_DIR").map(PathBuf::from);
    let remote = std::env::var_os("SYNVELIS_LIBRARY_GIT_REMOTE");
    let mirror = std::env::var_os("SYNVELIS_LIBRARY_GIT_MIRROR_ROOT");
    let reference = std::env::var_os("SYNVELIS_LIBRARY_GIT_REF");
    let session = library_connections::Startup {
        local: local.as_deref(),
        project: project.as_deref(),
        remote: remote.as_deref(),
        mirror: mirror.as_deref(),
        reference: reference.as_deref(),
    };
    let loaded = library_connections::load_saved(config_dir.as_deref(), &session);
    let (loaded, warning) = match loaded {
        Ok(loaded) => (loaded, None),
        Err(reason) => {
            tracing::warn!(
                reason,
                "saved library connections not activated; settings were not changed"
            );
            (None, Some(reason))
        }
    };
    let has_settings = loaded.is_some() || warning.is_some();
    let (registry, initial) = if let Some(pair) = loaded {
        pair
    } else {
        let mut registry = synvelis_library::ProviderRegistry::new();
        let has_local = local
            .as_deref()
            .is_some_and(|p| register_local_folder(&mut registry, p));
        let protected = project
            .as_deref()
            .into_iter()
            .chain(local.as_deref().filter(|_| has_local))
            .collect::<Vec<_>>();
        library_git::register(
            &mut registry,
            remote.as_deref(),
            mirror.as_deref(),
            reference.as_deref(),
            &protected,
        )?;
        (registry, None)
    };
    let count = registry.list().len();
    // A usable native preferences directory also authorizes the empty
    // configuration to expose Add first connection. Startup does not
    // create library-connections.json or discover providers.
    if count == 0 && !has_settings && config_dir.is_none() {
        return Ok(());
    }
    let cache = std::env::var_os("SYNVELIS_LIBRARY_CACHE_DIR").and_then(|cache_dir| {
        let cache_dir = PathBuf::from(cache_dir);
        match synvelis_library::LibraryCache::open(
            &cache_dir,
            synvelis_library::CachePolicy::default(),
        ) {
            Ok(cache) => Some(Arc::new(cache)),
            Err(e) => {
                eprintln!(
                    "synvelis-native: SYNVELIS_LIBRARY_CACHE_DIR {} could not be opened: {e} — library browse runs uncached",
                    cache_dir.display()
                );
                tracing::error!(dir = %cache_dir.display(), error = %e, "library cache open failed — direct browse fallback");
                None
            }
        }
    });
    let cached = cache.is_some();
    app.set_library_backend(synvelis_workspace::LibraryBackend {
        registry: Arc::new(registry),
        principal: synvelis_library::PrincipalId::new("user").expect("static principal id"),
        cache,
    });
    app.set_library_startup_preferences(initial, warning);
    if let Some(directory) = config_dir {
        app.install_library_connection_editor(
            directory,
            library_connections::identify,
            move |saved, current_project| {
                // Retain only explicitly configured session overrides.
                // The current opened bundle takes precedence over its
                // startup path when protecting mirror directories.
                library_connections::assemble(
                    saved,
                    &library_connections::Startup {
                        local: local.as_deref(),
                        project: current_project.or(project.as_deref()),
                        remote: remote.as_deref(),
                        mirror: mirror.as_deref(),
                        reference: reference.as_deref(),
                    },
                )
            },
        );
    }
    tracing::info!(providers = count, cached, "library provider backend bound");
    Ok(())
}

/// Mounts the product view hosts while the app is still
/// composition-owned — each `AttachEpoch` comes from the session
/// allocator handle, never a second allocator, and the shared
/// [`MainScreenState`] cell is what the loop below pushes into the
/// mounted specs. Returns the main host plus the env-gated secondary
/// host (`SYNVELIS_SECOND_WINDOW`, SV-GUI-04 slice 1 — a mount failure
/// under the explicit gate is a composition defect, never a silent
/// degrade).
fn mount_views(
    attach_epochs: &Rc<RefCell<AttachEpochAllocator>>,
    screen_state: &Rc<RefCell<MainScreenState>>,
) -> Result<(ViewHost, Option<ViewHost>), ExitCode> {
    let main = mount_main_view(attach_epochs, &screen_state.borrow()).map_err(|e| {
        eprintln!("synvelis-native: view mount failed: {e}");
        tracing::error!(error = %e, "view mount failed");
        ExitCode::from(3)
    })?;
    let secondary = if second_window_enabled() {
        Some(
            mount_secondary_view(attach_epochs, &screen_state.borrow()).map_err(|e| {
                eprintln!("synvelis-native: secondary view mount failed: {e}");
                tracing::error!(error = %e, "secondary view mount failed");
                ExitCode::from(3)
            })?,
        )
    } else {
        None
    };
    Ok((main, secondary))
}

/// Boot-time GPUI reservation and workspace adoption share one specification.
struct BootWindows<'a> {
    driver: &'a mut GpuiDriver,
    appearance: Option<&'a LiveAppearance>,
    app: &'a mut SynvelisApp,
}

impl BootWindows<'_> {
    fn create(
        &mut self,
        spec: &WindowSpec,
        host: ViewHost,
        what: &str,
    ) -> Result<WindowId, ExitCode> {
        workspace_window::reserve(self.app, spec, |requested| {
            if let Some(appearance) = self.appearance {
                appearance.mount(self.driver, requested, host)
            } else {
                self.driver
                    .create_view_window(requested, ViewMount { host, theme: None })
            }
        })
        .map_err(|e| {
            eprintln!("synvelis-native: {what} failed: {e}");
            tracing::error!(error = %e, "{what} failed");
            ExitCode::from(3)
        })
    }
}

struct GpuiScriptEditorHost {
    driver: GpuiDriver,
    appearance: Option<LiveAppearance>,
}

impl ScriptEditorHost for GpuiScriptEditorHost {
    fn can_mount(&self) -> bool {
        self.appearance
            .as_ref()
            .is_none_or(|appearance| !appearance.is_busy())
    }

    fn mount(
        &mut self,
        _driver: &mut dyn WindowDriver,
        spec: &WindowSpec,
        host: ViewHost,
    ) -> Result<WindowId, ruviform_ui::UiError> {
        if let Some(appearance) = &self.appearance {
            appearance.mount(&mut self.driver, spec, host)
        } else {
            self.driver
                .create_view_window(spec, ViewMount { host, theme: None })
        }
    }

    fn update(&mut self, window: WindowId, spec: ViewSpec) -> Result<(), ruviform_ui::UiError> {
        self.driver.update_view(window, spec)
    }
}

/// Opens a detached `VcsHistory` view through the real op surface
/// (`syn.vcs.visual{action:"open"}` — the same path any driver takes)
/// and mounts its screen spec on a fresh [`ViewHost`]. Runs while the
/// app is still composition-owned, before [`NativeShell::new`] seals
/// it; the returned wire `view_id` is what the run loop attaches on
/// the window's first `Ready`.
///
/// The published [`VcsScreenState`] comes from the shared cell the
/// app refreshes after every op — the direct `op_vcs_visual` call
/// bypasses the service tail, so the publish runs explicitly here.
fn open_vcs_history_view(
    app: &mut SynvelisApp,
    attach_epochs: &Rc<RefCell<AttachEpochAllocator>>,
    vcs_screens: &Rc<RefCell<BTreeMap<ViewInstanceId, VcsScreenState>>>,
) -> Result<(String, ViewInstanceId, ViewHost), ExitCode> {
    let fail = |e: &dyn std::fmt::Display, what: &str| {
        eprintln!("synvelis-native: {what} failed: {e}");
        tracing::error!(error = %e, "{what} failed");
        ExitCode::from(3)
    };
    let opened = app
        .op_vcs_visual(&json!({ "action": "open" }))
        .map_err(|e| fail(&e, "vcs history open"))?;
    let view_id = opened["view_id"]
        .as_str()
        .ok_or_else(|| fail(&"missing view_id in open result", "vcs history open"))?
        .to_string();
    let instance = view_id
        .strip_prefix("view-")
        .and_then(|n| n.parse::<u64>().ok())
        .and_then(ViewInstanceId::new)
        .ok_or_else(|| fail(&view_id, "vcs history view id parse"))?;
    app.publish_project_length();
    let state = vcs_screens
        .borrow()
        .get(&instance)
        .cloned()
        .unwrap_or_default();
    let host = mount_vcs_history_view(attach_epochs, instance, &state)
        .map_err(|e| fail(&e, "vcs history view mount"))?;
    Ok((view_id, instance, host))
}

/// Opens all four AUTX-07 automation surfaces through the real op
/// surface (`syn.autx.visual{action:"open",surface:…}` — the same
/// path any driver takes) and mounts each surface's spec on a fresh
/// [`ViewHost`]. Runs while the app is still composition-owned,
/// before [`NativeShell::new`] seals it; the returned wire `view_id`s
/// are what the run loop attaches on each window's first `Ready`.
///
/// Same publish contract as [`open_vcs_history_view`]: the direct
/// `op_autx_visual` calls bypass the service tail, so
/// `publish_project_length` runs explicitly after each open before
/// the shared [`AutomationScreenPublish`] cell is read.
fn open_autx_views(
    app: &mut SynvelisApp,
    attach_epochs: &Rc<RefCell<AttachEpochAllocator>>,
    autx_screens: &Rc<RefCell<BTreeMap<ViewInstanceId, AutomationScreenPublish>>>,
) -> Result<Vec<(String, ViewInstanceId, ViewHost, &'static str)>, ExitCode> {
    const SURFACES: [(&str, &str); 4] = [
        ("action-palette", "Action Palette"),
        ("macro-browser", "Macro Browser"),
        ("workflow-editor", "Workflow Editor"),
        ("run-monitor", "Run Monitor"),
    ];
    let fail = |e: &dyn std::fmt::Display, what: &str| {
        eprintln!("synvelis-native: {what} failed: {e}");
        tracing::error!(error = %e, "{what} failed");
        ExitCode::from(3)
    };
    let mut mounts = Vec::with_capacity(SURFACES.len());
    for (surface, title) in SURFACES {
        let opened = app
            .op_autx_visual(&json!({ "action": "open", "surface": surface }))
            .map_err(|e| fail(&e, "autx surface open"))?;
        let view_id = opened["view_id"]
            .as_str()
            .ok_or_else(|| fail(&"missing view_id in open result", "autx surface open"))?
            .to_string();
        let instance = view_id
            .strip_prefix("view-")
            .and_then(|n| n.parse::<u64>().ok())
            .and_then(ViewInstanceId::new)
            .ok_or_else(|| fail(&view_id, "autx surface view id parse"))?;
        app.publish_project_length();
        let publish = autx_screens
            .borrow()
            .get(&instance)
            .cloned()
            .ok_or_else(|| fail(&view_id, "autx surface publish missing"))?;
        let host = mount_automation_view(attach_epochs, instance, &publish.state)
            .map_err(|e| fail(&e, "autx surface view mount"))?;
        tracing::info!(view_id = %view_id, surface, title, "autx surface opened");
        mounts.push((view_id, instance, host, title));
    }
    Ok(mounts)
}

/// Opens a detached `AssetLibrary` view through the real op surface
/// (`syn.library.visual{action:"open"}` — the same path any driver
/// takes), reads the `syn.library.view` projection, and mounts the
/// returned spec verbatim on a fresh [`ViewHost`] — the same
/// wire-spec contract [`mount_variant_diff_view`]'s caller follows.
/// Runs while the app is still composition-owned, before
/// [`NativeShell::new`] seals it; the returned [`ViewSpec`] is stored
/// on the mount record and refreshed by the run loop's
/// `syn.library.view` re-reads (the library model lives inside the
/// sealed app's `LibraryViews`, not a shared screen-state cell).
///
/// An unbound backend makes `syn.library.view` answer its typed
/// `unavailable` fault — under the explicit env gate that is a
/// composition defect (exit 3), never a silently empty window.
fn open_library_view(
    app: &mut SynvelisApp,
    attach_epochs: &Rc<RefCell<AttachEpochAllocator>>,
) -> Result<(String, ViewInstanceId, ViewHost, ViewSpec), ExitCode> {
    let fail = |e: &dyn std::fmt::Display, what: &str| {
        eprintln!("synvelis-native: {what} failed: {e}");
        tracing::error!(error = %e, "{what} failed");
        ExitCode::from(3)
    };
    let opened = app
        .op_library_visual(&json!({ "action": "open" }))
        .map_err(|e| fail(&e, "asset library open"))?;
    let view_id = opened["view_id"]
        .as_str()
        .ok_or_else(|| fail(&"missing view_id in open result", "asset library open"))?
        .to_string();
    let instance = view_id
        .strip_prefix("view-")
        .and_then(|n| n.parse::<u64>().ok())
        .and_then(ViewInstanceId::new)
        .ok_or_else(|| fail(&view_id, "asset library view id parse"))?;
    let view = app
        .op_library_view(&json!({ "view_id": view_id }))
        .map_err(|e| fail(&e, "asset library view"))?;
    let spec: ViewSpec = serde_json::from_value(view["spec"].clone())
        .map_err(|e| fail(&e, "asset library spec decode"))?;
    let host = mount_library_view(attach_epochs, instance, spec.clone())
        .map_err(|e| fail(&e, "asset library view mount"))?;
    Ok((view_id, instance, host, spec))
}

fn open_library_window(
    boot: &mut BootWindows<'_>,
    view_id: String,
    instance: ViewInstanceId,
    host: ViewHost,
    spec: ViewSpec,
) -> Result<(PendingMount, ViewMountPin), ExitCode> {
    let (view, epoch, generation) = (host.view_id(), host.attach_epoch(), host.generation());
    let window_spec = WindowSpec {
        title: "Synvelis — Asset Library".to_string(),
        logical_size: LogicalSize::new(1100, 720),
        position: Some(LogicalPosition::new(160, 160)),
        resizable: true,
    };
    let window = boot.create(&window_spec, host, "asset library window creation")?;
    tracing::info!(window = %window, view_id = %view_id, attach_epoch = ?epoch, "asset library window reserved");
    let mount = PendingMount {
        window,
        view_id,
        // An Asset Library view subscribes to no control targets
        // — its spec is a verbatim `syn.library.view` projection
        // refreshed by the run loop's op re-reads.
        targets: Vec::new(),
        spec_kind: MountSpec::Library(instance, Box::new(spec)),
        attached: false,
    };
    Ok((mount, ViewMountPin::new(window, view, epoch, generation)))
}

/// Creates the OS windows for the mounted views — the main window
/// always, the transport-deck window only when the env gate mounted a
/// secondary view, the VCS History window only when the env gate
/// opened one — and returns the run-loop mount records in creation
/// order.
fn open_windows(
    boot: &mut BootWindows<'_>,
    main_host: ViewHost,
    secondary_host: Option<ViewHost>,
    vcs_host: Option<(String, ViewInstanceId, ViewHost)>,
    autx_hosts: Vec<(String, ViewInstanceId, ViewHost, &'static str)>,
    library_host: Option<(String, ViewInstanceId, ViewHost, ViewSpec)>,
) -> Result<(Vec<PendingMount>, Option<ViewMountPin>), ExitCode> {
    let window = boot.create(
        &WindowSpec {
            title: "Synvelis".to_string(),
            ..WindowSpec::default()
        },
        main_host,
        "window creation",
    )?;
    let mut mounts = vec![PendingMount {
        window,
        view_id: main_view_id(),
        targets: main_view_targets(),
        spec_kind: MountSpec::Main,
        attached: false,
    }];

    if let Some(host) = secondary_host {
        let spec = WindowSpec {
            title: "Synvelis — Secondary".to_string(),
            logical_size: LogicalSize::new(960, 600),
            position: Some(LogicalPosition::new(80, 80)),
            resizable: true,
        };
        // Explicit test-control fixture: adopt both logical views into
        // the same genuine mounted main window through normal Ready
        // attachment. This does not simulate a cross-window move.
        let dock_fixture = cfg!(feature = "uitest")
            && std::env::var_os("RVF_TEST_CONTROL").is_some()
            && std::env::var_os("SYNVELIS_TEST_DOCK_TABS").is_some();
        let window = if dock_fixture {
            drop(host);
            tracing::info!(window = %window, "secondary view reserved in main Dock fixture");
            window
        } else {
            let secondary = boot.create(&spec, host, "secondary window creation")?;
            tracing::info!(window = %secondary, "secondary window reserved");
            secondary
        };
        mounts.push(PendingMount {
            window,
            view_id: secondary_view_id(),
            targets: secondary_view_targets(),
            spec_kind: MountSpec::Secondary,
            attached: false,
        });
    }

    if let Some((view_id, instance, host)) = vcs_host {
        let spec = WindowSpec {
            title: "Synvelis — VCS History".to_string(),
            logical_size: LogicalSize::new(1100, 720),
            position: Some(LogicalPosition::new(160, 160)),
            resizable: true,
        };
        let window = boot.create(&spec, host, "vcs history window creation")?;
        tracing::info!(window = %window, view_id = %view_id, "vcs history window reserved");
        mounts.push(PendingMount {
            window,
            view_id,
            // A VCS History view subscribes to no control targets —
            // its spec is a pure projection of `vcs_screens`.
            targets: Vec::new(),
            spec_kind: MountSpec::VcsHistory(instance),
            attached: false,
        });
    }

    for (view_id, instance, host, title) in autx_hosts {
        let spec = WindowSpec {
            title: format!("Synvelis — {title}"),
            logical_size: LogicalSize::new(1100, 720),
            position: Some(LogicalPosition::new(160, 160)),
            resizable: true,
        };
        let window = boot.create(&spec, host, "autx surface window creation")?;
        tracing::info!(window = %window, view_id = %view_id, title, "autx surface window reserved");
        mounts.push(PendingMount {
            window,
            view_id,
            // Automation surfaces subscribe to no control targets —
            // their specs are pure projections of `autx_screens`.
            targets: Vec::new(),
            spec_kind: MountSpec::Automation(instance),
            attached: false,
        });
    }

    let library_pin = if let Some((view_id, instance, host, spec)) = library_host {
        let (mount, pin) = open_library_window(boot, view_id, instance, host, spec)?;
        mounts.push(mount);
        Some(pin)
    } else {
        None
    };
    Ok((mounts, library_pin))
}

// Individual roots keep their existing spec update path; a composite
// is refreshed once by the Dock port after all its logical mounts.
fn push_changed_mount_specs(
    shell: &NativeShell,
    view_driver: &mut GpuiDriver,
    mounts: &[PendingMount],
    state: &MainScreenState,
    vcs_state: &BTreeMap<ViewInstanceId, VcsScreenState>,
    autx_state: &BTreeMap<ViewInstanceId, AutomationScreenPublish>,
) {
    let mut pushed = false;
    for m in mounts.iter().filter(|m| {
        m.attached
            && shell.view_window(&m.view_id) == Some(m.window)
            && !matches!(m.spec_kind, MountSpec::Library(..))
            && !shell.is_composite_dock_mount(m.window, mounts)
    }) {
        if let Some(spec) = m.spec(state, vcs_state, autx_state) {
            match view_driver.update_mounted_window(m.window, spec) {
                Ok(()) => pushed = true,
                Err(e) => tracing::error!(error = %e, "screen state update failed"),
            }
        }
    }
    if pushed {
        log_screen_state_update(state);
    }
}

/// Drives the shell through the driver's blocking event loop. Each
/// mount attaches its view on its window's first `Ready` — after
/// `handle` so the shell has registered the window (owner resolution
/// requires it in `windows`) — then every screen-state change
/// (project length → seek range, transport readout, inspector rows)
/// is pushed as an updated spec to every attached mount, which the
/// driver applies to the mounted view in place (no remount).
/// Asset Library mounts hold no screen-state cell: a `syn.library.*`
/// dispatch flags the shell's library-dirty mark, and their stored
/// wire spec is refreshed by re-reading `syn.library.view` — the
/// same verbatim contract the mount installed. `view_driver` is the
/// `Rc`-shared clone the `'static` event closure uses for
/// `update_view`.
fn run_loop(
    driver: &mut GpuiDriver,
    mut shell: NativeShell,
    mounts: Vec<PendingMount>,
    screen_state: Rc<RefCell<MainScreenState>>,
    vcs_screens: Rc<RefCell<BTreeMap<ViewInstanceId, VcsScreenState>>>,
    autx_screens: Rc<RefCell<BTreeMap<ViewInstanceId, AutomationScreenPublish>>>,
) -> ExitCode {
    let mut view_driver = driver.clone();
    let mounts = Rc::new(RefCell::new(mounts));
    shell.install_runtime_mounts(
        Rc::clone(&mounts),
        Rc::clone(&screen_state),
        Rc::clone(&vcs_screens),
        Rc::clone(&autx_screens),
    );
    let mut applied_state = screen_state.borrow().clone();
    let mut applied_vcs = vcs_screens.borrow().clone();
    // Automation publishes carry no `PartialEq` — the rev stamp is
    // the change signal; a stamp move means "republished after an
    // op", and the pushed spec is rebuilt either way.
    let mut applied_autx: BTreeMap<ViewInstanceId, u64> = BTreeMap::new();
    let mut slot_projection = NativeSlotProjectionState::new();
    let result = driver.run(Some(TICK), move |event, driver| {
        let ready_window = match &event {
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Ready,
            } => Some(*window),
            _ => None,
        };
        shell.handle(event, driver);
        // The shell may have committed a mounted saga or retired a
        // window during this event. Re-read the live table only now.
        let mut mounts = mounts.borrow_mut();
        let ready: Vec<usize> = mounts
            .iter()
            .enumerate()
            .filter(|(_, m)| !m.attached && Some(m.window) == ready_window)
            .map(|(i, _)| i)
            .collect();
        for &i in &ready {
            let window = {
                let m = &mut mounts[i];
                if let Err(e) = shell.attach_view(driver, m.window, &m.view_id, &m.targets) {
                    eprintln!("synvelis-native: view attach failed: {e}");
                    tracing::error!(error = %e, view_id = %m.view_id, "view attach failed");
                    continue;
                }
                m.attached = true;
                tracing::info!(view_id = %m.view_id, window = %m.window, "view attached");
                m.window
            };
            if matches!(mounts[i].spec_kind, MountSpec::Library(..))
                || shell.is_composite_dock_mount(window, &mounts)
            {
                continue; // one acknowledged push below, including on Ready
            }
            // A window that attached after the state cell moved must
            // not keep its mount-time spec — push the current one.
            let state = screen_state.borrow().clone();
            let vcs_state = vcs_screens.borrow().clone();
            let autx_state = autx_screens.borrow().clone();
            if let Some(spec) = mounts[i].spec(&state, &vcs_state, &autx_state)
                && let Err(e) = view_driver.update_mounted_window(window, spec)
            {
                tracing::error!(error = %e, "screen state update failed");
            }
        }
        let state = screen_state.borrow().clone();
        let vcs_state = vcs_screens.borrow().clone();
        let autx_state = autx_screens.borrow().clone();
        let autx_revs: BTreeMap<ViewInstanceId, u64> = autx_state
            .iter()
            .map(|(inst, publish)| (*inst, publish.rev))
            .collect();
        let state_changed =
            state != applied_state || vcs_state != applied_vcs || autx_revs != applied_autx;
        if state_changed {
            applied_state = state.clone();
            applied_vcs = vcs_state.clone();
            applied_autx = autx_revs;
            push_changed_mount_specs(
                &shell,
                &mut view_driver,
                &mounts,
                &state,
                &vcs_state,
                &autx_state,
            );
        }
        shell.refresh_composite_dock_mounts(&mounts, state_changed || !ready.is_empty(), driver);
        // A `syn.library.*` op ran — mounted Asset Library specs are
        // re-read through `syn.library.view` (the sealed model owns
        // the truth; the mount record only stores what was pushed)
        // and pushed like every other spec change.
        for projection in shell.drain_native_slot_projections() {
            if let Err(e) = slot_projection.apply(&mut view_driver, projection) {
                tracing::error!(error = %e, "native slot projection failed");
            }
        }
        shell.refresh_library_mounts(&mut mounts, &ready, driver, |window, spec| {
            view_driver.update_mounted_window(window, spec)
        });
    });
    match result {
        Ok(()) => {
            tracing::info!("synvelis-native shutdown");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("synvelis-native: driver failure: {e}");
            tracing::error!(error = %e, "driver failure");
            ExitCode::from(3)
        }
    }
}

/// Everything the composition root assembles before the driver loop
/// starts — what `run_loop` (normal path) and `run_uitest` (the
/// `rvf.uitest.v1` seam) each drive. View hosts are minted while the
/// app is still composition-owned — the `AttachEpoch` comes from the
/// session allocator handle, never a second allocator — and the
/// shared screen-state cells are what the loop pushes into the
/// mounted specs after every op and UI pump.
struct Composed {
    shell: NativeShell,
    mounts: Vec<PendingMount>,
    screen_state: Rc<RefCell<MainScreenState>>,
    vcs_screens: Rc<RefCell<BTreeMap<ViewInstanceId, VcsScreenState>>>,
    autx_screens: Rc<RefCell<BTreeMap<ViewInstanceId, AutomationScreenPublish>>>,
}

/// Installs the native auxiliary-window hosts after startup reservations have
/// recorded their specs on the app and before the event loop starts.
fn compose_window_shell(
    app: SynvelisApp,
    driver: &GpuiDriver,
    appearance: Option<&LiveAppearance>,
) -> Result<NativeShell, ExitCode> {
    let mut shell = NativeShell::new(app, TICK).map_err(|e| {
        eprintln!("synvelis-native: failed to compose shell: {e}");
        tracing::error!(error = %e, "service registration failed");
        ExitCode::from(3)
    })?;
    if let Some(appearance) = appearance {
        shell.install_appearance_host(appearance.host(driver.clone()));
    }
    shell.install_script_editor_host(GpuiScriptEditorHost {
        driver: driver.clone(),
        appearance: appearance.cloned(),
    });
    Ok(shell)
}

fn new_native_app() -> Result<SynvelisApp, ExitCode> {
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "gpui",
        ruviform_ui_gpui::version().to_string(),
    ));
    if !app.install_controller_feedback_outputs(Box::new(ruviform_midi_device::backend())) {
        eprintln!("synvelis-native: feedback output provider already installed");
        return Err(ExitCode::from(3));
    }
    Ok(app)
}

/// The full product composition — shared verbatim by the normal
/// entry path and the `rvf.uitest.v1` seam so the externally-driven
/// lane boots the identical app (env-gated secondary/VCS/automation
/// surfaces included). `driver` is whichever thread's driver runs
/// the loop; the logging triple is extracted on the owning thread so
/// the [`logging::HostLog`] — and its writer guards — stays where
/// `install_logging` dropped it.
fn compose_app(
    driver: &mut GpuiDriver,
    log_state: logging::InstallState,
    log_health: Option<LoggingHealth>,
    log_degraded: Vec<SinkDegraded>,
) -> Result<Composed, ExitCode> {
    log_capabilities(&driver.capabilities());
    let mut app = new_native_app()?;
    app.attach_logging(log_state, log_health, log_degraded);
    // Canonical native-slot authority injection: every PluginDock is
    // lent the same shared surface ledger the GPUI driver itself uses
    // for bind_native_slot validation. No parallel product ledger is
    // created here; the Rc is only the app-side shared handle shape.
    let _ = app.install_gpui_native_slot_authority(driver.surface());

    open_boot_project(&mut app);
    compose_product_routing(&mut app)?;
    let plugin_scan_runners = compose_plugin_scan_runners().map_err(|error| {
        eprintln!("synvelis-native: failed to compose plugin scan runners: {error}");
        tracing::error!(error = %error, "plugin scan runner composition failed");
        ExitCode::from(3)
    })?;
    app.set_plugin_scan_runners(plugin_scan_runners);
    app.set_credential_resolver(Arc::new(AssetCredentialResolver::system()));
    compose_library_backend(&mut app).map_err(|error| {
        eprintln!("synvelis-native: library startup rejected: {error}");
        tracing::error!(error, "library startup rejected");
        ExitCode::from(3)
    })?;
    let script_editor_authority = compose_script_editor_authority().map_err(|e| {
        eprintln!("synvelis-native: failed to compose script editor analyzer: {e}");
        tracing::error!(error = %e, "script editor analyzer composition failed");
        ExitCode::from(3)
    })?;
    app = app.with_script_editor_authority(script_editor_authority);

    let screen_state = app.main_screen_cell();
    let vcs_screens = app.vcs_screen_cell();
    let autx_screens = app.automation_screen_cell();
    let attach_epochs = app.attach_epoch_allocator();
    let (main_host, secondary_host) = mount_views(&attach_epochs, &screen_state)?;
    let picture_output = app.picture_output();
    let picture_origin = (
        main_host.view_id(),
        main_host.attach_epoch(),
        main_host.generation(),
    );
    let vcs_host = if vcs_history_enabled() {
        Some(open_vcs_history_view(
            &mut app,
            &attach_epochs,
            &vcs_screens,
        )?)
    } else {
        None
    };
    let autx_hosts = if autx_views_enabled() {
        open_autx_views(&mut app, &attach_epochs, &autx_screens)?
    } else {
        Vec::new()
    };
    let library_host = if asset_library_enabled() {
        Some(open_library_view(&mut app, &attach_epochs)?)
    } else {
        None
    };

    let appearance = product_appearance();
    let (mounts, library_pin) = open_windows(
        &mut BootWindows {
            driver,
            appearance: appearance.as_ref(),
            app: &mut app,
        },
        main_host,
        secondary_host,
        vcs_host,
        autx_hosts,
        library_host,
    )?;
    let mut shell = compose_window_shell(app, driver, appearance.as_ref())?;
    if let Some(main) = mounts.first() {
        shell.install_picture_mount(
            driver.clone(),
            ViewMountPin::new(
                main.window,
                picture_origin.0,
                picture_origin.1,
                picture_origin.2,
            ),
            picture_output,
        );
    }
    shell.install_gpui_library_delivery(driver.clone(), library_pin);
    Ok(Composed {
        shell,
        mounts,
        screen_state,
        vcs_screens,
        autx_screens,
    })
}

/// The `rvf.uitest.v1` seam (Issue #600 stage 1 slice 1) — reached
/// only under the `uitest` feature when [`synvelis_app::uitest`]'s
/// gate resolved an explicit `RVF_TEST_CONTROL` transport. The
/// control thread (this one) serves the protocol via
/// `serve_from_env`; a spawned app thread owns `GpuiDriver` —
/// non-`Send`, so the whole composition runs inside it and every
/// control op crosses as a `UiJob`. A dead loop ends the process:
/// the control channel must never outlive its backend.
#[cfg(feature = "uitest")]
fn run_uitest(mut host_log: logging::HostLog) -> ExitCode {
    let (mut io, ui) = ruviform_ui_gpui::WindowedIo::new();
    io.add_fixture(Box::new(synvelis_app::uitest::IpcEmitFixture));

    let log_state = host_log.state();
    let log_health = host_log.health().cloned();
    let log_degraded = host_log.take_degraded();
    let app_thread = std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut driver = GpuiDriver::new();
            // Composition failures already reported their diagnostics
            // and the exit-3 code — a dead AUT ends the process rather
            // than hanging the control channel.
            let Ok(Composed {
                shell,
                mounts,
                screen_state,
                vcs_screens,
                autx_screens,
            }) = compose_app(&mut driver, log_state, log_health, log_degraded)
            else {
                std::process::exit(3)
            };
            let mut view_driver = driver.clone();
            let mut spec_driver = view_driver.clone();
            let mut slot_projection = NativeSlotProjectionState::new();
            let adapter = synvelis_app::uitest::SynvelisTestApp::new_with_native_projection(
                shell,
                mounts,
                screen_state,
                vcs_screens,
                autx_screens,
                Box::new(move |window, spec| spec_driver.update_mounted_window(window, spec)),
                Box::new(move |projection| slot_projection.apply(&mut view_driver, projection)),
            );
            if let Err(e) = ui.run(&mut driver, Some(TICK), adapter) {
                eprintln!("synvelis-native: uitest driver failure: {e}");
                tracing::error!(error = %e, "uitest driver failure");
                std::process::exit(3);
            }
            tracing::info!("synvelis-native uitest shutdown");
        }));
        if result.is_err() {
            eprintln!("synvelis-native: uitest app thread panicked");
            std::process::exit(3);
        }
    });

    let config = ruviform_ui_test::AgentConfig::new(ruviform_ui_test::AppMeta {
        name: "synvelis".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        // The pinned ruviform revision `syn.app.info` reports — the
        // only revision this binary honestly knows.
        revision: Some(synvelis_app::HOST_REVISION.to_string()),
    });
    let outcome = ruviform_ui_test::serve_from_env(&mut io, config);
    tracing::info!(?outcome, "synvelis-native uitest serve ended");
    let _ = app_thread.join();
    match outcome {
        ruviform_ui_test::ServeOutcome::Shutdown { .. }
        | ruviform_ui_test::ServeOutcome::DriverGone { .. }
        | ruviform_ui_test::ServeOutcome::Disabled { .. } => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

fn main() -> ExitCode {
    let mut host_log = match install_logging() {
        Ok(host_log) => host_log,
        Err(code) => return code,
    };

    // Issue #600 slice 1: the `rvf.uitest.v1` control seam — compiled
    // only under the `uitest` feature, and even then inert until
    // `RVF_TEST_CONTROL` selects a transport (`RVF_TEST_DISABLE`
    // always wins). Everything else takes the unchanged product path.
    #[cfg(feature = "uitest")]
    if synvelis_app::uitest::opted_in(
        ruviform_ui_test::transport::disabled_from_env(),
        &ruviform_ui_test::transport::transport_from_env(),
    ) {
        return run_uitest(host_log);
    }

    let mut driver = GpuiDriver::new();
    let Composed {
        shell,
        mounts,
        screen_state,
        vcs_screens,
        autx_screens,
    } = match compose_app(
        &mut driver,
        host_log.state(),
        host_log.health().cloned(),
        host_log.take_degraded(),
    ) {
        Ok(composed) => composed,
        Err(code) => return code,
    };

    run_loop(
        &mut driver,
        shell,
        mounts,
        screen_state,
        vcs_screens,
        autx_screens,
    )
    // `host_log` drops here — sinks drain, flush, and close in order.
}

//! [`NativeShell`] — the driver-neutral product shell (SV-GPUI-01).
//!
//! The shell is the composition seam between the [`WindowDriver`] port
//! (any backend: GPUI via `ruviform-ui-gpui`, `FakeDriver` in tests)
//! and the sealed app: it owns the [`UiRuntime`] + [`AppService`]
//! pair that carries the single `WorkspaceManager → ProjectSession →
//! ProjectController` source of truth, plus the pre-registration
//! handles the host needs — the shared quit flag, the notify outbox,
//! the UI clock cell, and the boot app-state push.
//!
//! Routing contract (RF386 — mirrors `ruviform-ui::driver` module
//! docs):
//!
//! - `Windowed { Action(intent) }` → [`UiRuntime::dispatch_window_intent`]
//!   and every returned [`RoutedEvent`] is delivered back through
//!   [`WindowDriver::post_event`] — `Some(window)` to that window,
//!   `None` (unrouted) broadcast to every window the shell tracks.
//! - `Tick` → [`UiRuntime::drain_jobs_routed`] + UI-clock advance +
//!   outbox drain + quit-flag check.
//! - `Windowed { CloseRequested }` → a `lifecycle(Closing)` event to
//!   that window, then the close policy answers [`WindowDriver::
//!   respond_close`]. Only the last live window is guarded: the shell
//!   queries `syn.window.close_guard` synchronously and vetoes when
//!   the app reports unsaved changes or an active recording — an
//!   op error, missing result, or malformed payload fails closed to
//!   `Veto`. Earlier windows approve unconditionally because the
//!   shared session survives in the remaining windows.
//! - `Windowed { Ready }` → the boot app-state notify is delivered
//!   (once per window — `post_event` also buffers pre-ready traffic).
//! - `Windowed { Created | Ready | Resized | Moved | Focused |
//!   ScaleFactorChanged }` → forwarded to the workspace through the
//!   internal `syn.window.lifecycle` op so `WorkspaceManager` — the
//!   dock/window authority — sees every host-created window
//!   (`adopt_window` on first sight, never `create_window`). `Ready`
//!   additionally delivers the boot app-state notify once per window.
//! - `Windowed { Destroyed }` → [`UiRuntime::cancel_window_jobs`] +
//!   `syn.window.lifecycle{destroyed}` so the workspace applies the
//!   window's `WindowCloseDisposition` (`DetachViews` pools docked
//!   views — UI detach, never `syn.view.close`; `ReleaseViews`
//!   removes them) + `syn.view.close` replayed only for legacy
//!   (non-dock) views the shell recorded on that window + `exit()`
//!   when the last window dies.
//! - `syn.window.dock_prepare_new_window` pushes a [`WindowRequest`]
//!   the shell drains into `driver.create_window`; the new window's
//!   `Ready` attaches the pending view (the one `syn.view.attach`
//!   the app permits mid-saga) and commits the move — attach or
//!   commit failure aborts the move and destroys the orphan window.
//! - `syn.app.quit` sets the shared quit flag from inside the sealed
//!   service; the shell observes it and `request_close`s every live
//!   window (each passes the vetoable close flow — quit is never a
//!   silent destroy).
//!
//! The shell also tracks `syn.view.{attach,detach,close}` and
//! `syn.window.dock_{commit,reattach,detach,abort}` intents it
//! forwards and reconciles `view → window` on their successful
//! results, so `Destroyed` teardown targets exactly the views that
//! lived on the dead window.
//!
//! **Dependency direction:** GPUI/OS/DOM types never appear here —
//! only the `ruviform-ui` port types. **RT contract:** non-RT only —
//! driven on the UI thread by the driver's `run`/`pump` loop.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::driver::{DriverEvent, WindowDriver, WindowLifecycle, WindowSpec};
use ruviform_ui::ipc::{ErrorBody, Event, LifecycleState, codes};
use ruviform_ui::view::{
    AttachEpoch, AttachEpochAllocator, CellValue, ComponentSpec, TAB_SELECT_ACTION,
    TABLE_SELECT_ACTION, ViewSpec,
};
use ruviform_ui::window::{CloseDecision, MonitorInfo, RoutedEvent, WindowId};
use ruviform_ui::{DataRegistry, UiError, UiRuntime};

use crate::app::SynvelisApp;
use crate::binding::{
    COMMAND_INTENT_OP, LIBRARY_TARGET, PPQN_ACTION_PREFIX, PROJECT_TARGET, VIEW_STATE_TARGET,
    ViewCommand, decode_view_command, listing_target, notify_to_view_event, project_action_op,
    view_command_dispatch,
};
use crate::bundle_form::{OP as BUNDLE_ACTION_OP, TARGET as BUNDLE_TARGET};
#[cfg(any(feature = "native", test))]
use crate::library_delivery::{Failure as LibraryFailure, LibraryDeliveries};
use crate::plugin_dock::{NativeSlotProjection, NativeSlotProjectionQueue};
use crate::screens::{MountSpec, PendingMount};
use crate::script_editor::{
    NEW_LUAU_DRAFT, SCRIPT_EDITOR_TITLE, SCRIPT_LAUNCH_TARGET, ScriptEditorHost,
    ScriptEditorScreenState, ScriptEditorScreens, is_script_editor_target,
    mount_script_editor_view, script_editor_screen_spec,
};
use crate::service::AppService;
use crate::ui_ops::{UiOutbox, WindowRequest};
use synvelis_workspace::controls_ui::CommandIntent;

#[cfg(feature = "native")]
mod composite_dock;
#[cfg(feature = "native")]
mod grant_review;
#[cfg(feature = "native")]
mod mounted_windows;

/// `"w{n}"` → [`WindowId`]; anything else → `None`.
fn parse_window_id_str(s: &str) -> Option<WindowId> {
    WindowId::new(s.strip_prefix('w')?.parse().ok()?)
}

/// A `syn.view.*` intent the shell is watching so it can reconcile
/// `view → window` when the result lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewOp {
    /// `syn.view.attach` — on success the view lives on the window.
    Attach,
    /// `syn.view.detach` — on success a dock-domain view loses its
    /// window (pooled); a legacy view keeps the association (the
    /// app's `ui.views` registry keeps it too; a re-attach elsewhere
    /// moves it, a window `Destroyed` still tears it down).
    Detach,
    /// `syn.view.close` — on success the view is gone.
    Close,
    /// `syn.window.dock_commit` / `syn.window.dock_reattach` — on
    /// success `data.to` names the view's new owner window.
    DockCommit,
    /// `syn.window.dock_detach` — on success the view is pooled.
    DockDetach,
    /// `syn.window.dock_abort` — on success `data.owner` names the
    /// restored owner (`null` = detached pool).
    DockAbort,
}

/// A new-window saga destination the shell created but that has not
/// committed yet — the view it carries plus the subscription targets
/// its exception attach issues (resolved app-side at prepare time;
/// the shell cannot re-derive dock metadata for registry-adopted
/// views).
struct SagaDestination {
    /// Wire view id the pending move belongs to (`"view-{n}"`).
    view_id: String,
    /// Targets the saga's `syn.view.attach` subscribes.
    targets: Vec<String>,
    #[cfg(feature = "native")]
    runtime_mount: Option<mounted_windows::MountedTransfer>,
}

/// The driver-neutral product shell — one instance per app process.
pub struct NativeShell {
    rt: UiRuntime,
    #[cfg(feature = "native")]
    grant_review: grant_review::Host,
    displays: Rc<RefCell<Vec<MonitorInfo>>>,
    /// Shared quit flag — `syn.app.quit` sets it from inside the
    /// sealed service; the shell drains it into `request_close`s.
    quit: Arc<AtomicBool>,
    /// Shared notify outbox — UI ops pump receipts/projections/frames
    /// into it; the shell broadcasts them to live windows.
    outbox: UiOutbox,
    /// Shared UI clock cell — advanced per `Tick`; `ui_pump` re-syncs
    /// the gateway clock from it inside every op.
    clock: Rc<Cell<u64>>,
    /// Shared window-request queue — `syn.window.dock_prepare_new_
    /// window` pushes here; the shell drains it into
    /// `driver.create_window` (the app→shell direction of the
    /// new-window dock saga).
    window_requests: Rc<RefCell<VecDeque<WindowRequest>>>,
    /// Shared native-slot projection queue — app panel lifecycle
    /// emits desired bind/unbind steps; composition applies them to
    /// the driver. Not a slot/lease authority.
    native_slot_projections: NativeSlotProjectionQueue,
    /// Session `AttachEpoch` allocator — shared cell captured before
    /// the app sealed, so mid-session host recreation still mints
    /// from the single allocator (RF387).
    attach_epochs: Rc<RefCell<AttachEpochAllocator>>,
    script_editor_screens: ScriptEditorScreens,
    script_editor_host: Option<Box<dyn ScriptEditorHost>>,
    appearance_host: Option<Box<dyn AppearanceHost>>,
    #[cfg(feature = "native")]
    pending_picture: Option<(
        ruviform_ui_gpui::GpuiDriver,
        ruviform_ui_gpui::ViewMountPin,
        crate::ProductPictureOutput,
    )>,
    picture_cut_inbox: crate::picture_cut_surface::Inbox,
    random_hold_inbox: crate::random_hold_screen::Inbox,
    track_freeze_inbox: crate::freeze_track_screen::Inbox,
    clip_gain_inbox: crate::clip_gain_screen::Inbox,
    controller_learn_inbox: crate::controller_screen::learn::Inbox,
    native_branch_inbox: crate::ui_ops::native_smf_branch_surface::Inbox,
    audio_branch_inbox: crate::ui_ops::audio_branch_surface::Inbox,
    vcs_mounted_inbox: crate::vcs_mounted_screen::Inbox,
    script_editor_mounts: BTreeMap<ViewInstanceId, ScriptEditorMount>,
    pending_script_launches: BTreeMap<ViewInstanceId, ScriptLaunch>,
    /// Boot app-state push — delivered to each window on `Ready`.
    initial_notify: Event,
    /// `Tick` cadence in ms — the clock advance per tick.
    tick_ms: u64,
    /// Tracked windows → ready flag. `Created` inserts, `Ready` marks,
    /// `Destroyed` removes.
    windows: BTreeMap<WindowId, bool>,
    /// `view_id → owner driver window` — reconciled from successful
    /// `syn.view.*` results so `Destroyed` teardown and view-command
    /// origin resolution are precise. The owner is the window the
    /// `attach` declares (`window_id` — the window the domain
    /// actually attaches the view to), never the channel the intent
    /// happened to arrive on.
    views: HashMap<String, WindowId>,
    /// `view_id → generation` adopted from `syn.view.attach` results —
    /// the authoritative epoch `DispatchContext.generation` must carry
    /// for view-translated commands.
    view_generation: HashMap<String, u32>,
    /// `intent.id → (view op, view_id, declared owner window)` in
    /// flight — `Some` only for `attach` when the declared
    /// `window_id` names a live tracked window.
    pending_view_ops: HashMap<String, (ViewOp, String, Option<WindowId>)>,
    /// Window title per tracked window — forwarded on `Created` so
    /// the workspace record carries the spec the shell created the
    /// window with (driver `Created` itself carries no payload).
    window_titles: HashMap<WindowId, String>,
    /// New-window saga destinations the shell created but that have
    /// not committed yet: `window → pending move`. On the window's
    /// `Ready` the shell attaches the view and commits the dock move;
    /// on `Destroyed` (or attach/commit failure) it aborts the move
    /// and destroys the orphan.
    saga_windows: HashMap<WindowId, SagaDestination>,
    /// Native composition shares the actual mount table with its event loop.
    #[cfg(feature = "native")]
    runtime_mounts: Option<mounted_windows::MountedWindows>,
    #[cfg(feature = "native")]
    dock_port: crate::dock_screen::Port,
    #[cfg(feature = "native")]
    picture_output: Option<crate::ProductPictureOutput>,
    /// `view_id`s the domain reported as dock-domain on their last
    /// successful `syn.view.attach` — learned from the result's
    /// `dock_domain` flag because the static `dock_view_info` table
    /// cannot see registry-adopted views (VCS History). Drives the
    /// detach-pool vs legacy-close bookkeeping decisions.
    dock_domain: HashSet<String>,
    /// Set when a `syn.library.*` op was dispatched — the run loop
    /// and the `uitest` app adapter poll it to decide whether a
    /// mounted Asset Library view's stored spec needs a
    /// `syn.library.view` re-read (the library model lives inside
    /// the sealed app, not in a shared screen-state cell).
    library_dirty: bool,
    /// No stale spec is kept: retry reads from the model again. True
    /// schedules exactly one more callback; false waits for new dirty.
    library_retry: HashMap<(WindowId, ViewInstanceId), bool>,
    /// Backend-acknowledged delivery; absent in legacy injected hosts.
    #[cfg(any(feature = "native", test))]
    library_delivery: Option<LibraryDeliveries>,
    /// Shell-minted intent ids for teardown/lifecycle replays.
    teardown_seq: u64,
}

/// Product appearance application at the window-host boundary, not a
/// project operation. A successfully queued request owns its eventual receipt.
pub trait AppearanceHost {
    /// Queue a choice for an attached product window.
    /// # Errors
    /// Unknown choice, unavailable window, or another choice still pending.
    fn request(&mut self, window: WindowId, command_id: &str, action: &str) -> Result<(), UiError>;

    /// Collect completed non-RT preference saves without blocking the UI loop.
    fn poll(&mut self, _driver: &mut dyn WindowDriver) {}

    /// Rebind fixed themes to the newly published Dock hosts.
    #[cfg(feature = "native")]
    fn dock_published(&mut self, _pair: ruviform_ui_gpui::DockPublishedPair) {}

    /// Forget a window's dead lease before applying any later choice.
    fn destroyed(&mut self, window: WindowId);
}

struct ScriptLaunch {
    source: WindowId,
    command_id: String,
}

struct ScriptEditorMount {
    window: Option<WindowId>,
    attached: bool,
    state: Rc<ScriptEditorScreenState>,
}

impl NativeShell {
    /// Composes the shell: captures the host-side handles from `app`,
    /// then seals the app into `AppService` on a fresh [`UiRuntime`].
    ///
    /// # Errors
    /// [`UiError`] if service registration fails (a malformed or
    /// duplicate `syn.*` op — a code defect, not a runtime condition).
    pub fn new(app: SynvelisApp, tick: Duration) -> Result<Self, UiError> {
        Self::new_with_data(app, tick, DataRegistry::new())
    }

    /// [`new`](Self::new) with a caller-supplied [`DataRegistry`] — the
    /// `WebView` host shares its registry with the `rvf://data`
    /// scheme handler, so the page's bounded pulls resolve against the
    /// same store the runtime's services write to.
    ///
    /// # Errors
    /// [`UiError`] if service registration fails (a malformed or
    /// duplicate `syn.*` op — a code defect, not a runtime condition).
    pub fn new_with_data(
        mut app: SynvelisApp,
        tick: Duration,
        data: DataRegistry,
    ) -> Result<Self, UiError> {
        let displays = Rc::clone(&app.workspace().host.displays);
        let quit = app.quit_flag();
        let outbox = app.event_outbox();
        let clock = app.ui_clock();
        let window_requests = app.window_requests();
        let native_slot_projections = app.native_slot_projections();
        let attach_epochs = app.attach_epoch_allocator();
        let script_editor_screens = Rc::clone(&app.script_editor_screens);
        let picture_cut_inbox = Rc::clone(&app.picture_cut_inbox);
        let random_hold_inbox = Rc::clone(&app.random_hold_inbox);
        let track_freeze_inbox = Rc::clone(&app.track_freeze_inbox);
        let clip_gain_inbox = Rc::clone(&app.clip_gain_inbox);
        let controller_learn_inbox = Rc::clone(&app.controller_learn_inbox);
        let native_branch_inbox = Rc::clone(&app.native_branch_inbox);
        let audio_branch_inbox = Rc::clone(&app.audio_branch_inbox);
        let vcs_mounted_inbox = Rc::clone(&app.vcs_mounted_inbox);
        let initial_notify = app.app_state_notify();
        let mut rt = UiRuntime::new(data);
        let service = AppService::new(app);
        #[cfg(feature = "native")]
        let dock_port = crate::dock_screen::Port::default();
        #[cfg(feature = "native")]
        let (service, owner) = dock_port.bind(service);
        rt.register_service(service)?;
        Ok(Self {
            rt,
            #[cfg(feature = "native")]
            grant_review: grant_review::Host::new(owner),
            displays,
            quit,
            outbox,
            clock,
            window_requests,
            native_slot_projections,
            attach_epochs,
            script_editor_screens,
            script_editor_host: None,
            appearance_host: None,
            #[cfg(feature = "native")]
            pending_picture: None,
            picture_cut_inbox,
            random_hold_inbox,
            track_freeze_inbox,
            clip_gain_inbox,
            controller_learn_inbox,
            native_branch_inbox,
            audio_branch_inbox,
            vcs_mounted_inbox,
            script_editor_mounts: BTreeMap::new(),
            pending_script_launches: BTreeMap::new(),
            initial_notify,
            tick_ms: u64::try_from(tick.as_millis()).unwrap_or(u64::MAX),
            windows: BTreeMap::new(),
            views: HashMap::new(),
            view_generation: HashMap::new(),
            pending_view_ops: HashMap::new(),
            window_titles: HashMap::new(),
            saga_windows: HashMap::new(),
            #[cfg(feature = "native")]
            runtime_mounts: None,
            #[cfg(feature = "native")]
            dock_port,
            #[cfg(feature = "native")]
            picture_output: None,
            dock_domain: HashSet::new(),
            library_dirty: false,
            library_retry: HashMap::new(),
            #[cfg(any(feature = "native", test))]
            library_delivery: None,
            teardown_seq: 0,
        })
    }

    /// Bind the product picture slot only after the main window reports Ready.
    #[cfg(feature = "native")]
    pub fn install_picture_mount(
        &mut self,
        driver: ruviform_ui_gpui::GpuiDriver,
        pin: ruviform_ui_gpui::ViewMountPin,
        output: crate::ProductPictureOutput,
    ) {
        self.install_dock_host(driver.clone(), pin);
        self.picture_output = Some(output.clone());
        self.pending_picture = Some((driver, pin, output));
    }

    #[cfg(feature = "native")]
    fn bind_ready_picture(&mut self, window: WindowId) {
        if self
            .pending_picture
            .as_ref()
            .is_some_and(|(_, pin, _)| pin.window == window)
            && let Some((gpui, pin, output)) = self.pending_picture.take()
        {
            output.bind(&gpui, pin);
        }
    }

    /// Installs the view-host adapter before the driver loop starts.
    pub fn install_script_editor_host(&mut self, host: impl ScriptEditorHost + 'static) {
        self.script_editor_host = Some(Box::new(host));
    }

    /// Installs the product window appearance adapter before event delivery.
    pub fn install_appearance_host(&mut self, host: impl AppearanceHost + 'static) {
        self.appearance_host = Some(Box::new(host));
    }

    /// The session `AttachEpoch` allocator — mints every `ViewHost`'s
    /// epoch from the one session-owned sequence. Reachable after the
    /// app sealed, so a view remount/host recreation under a live
    /// shell still takes the mandatory allocator path.
    #[must_use]
    pub fn attach_epoch_allocator(&self) -> Rc<RefCell<AttachEpochAllocator>> {
        Rc::clone(&self.attach_epochs)
    }

    /// Mints the next attach epoch — convenience over
    /// [`Self::attach_epoch_allocator`].
    #[must_use]
    pub fn mint_attach_epoch(&self) -> AttachEpoch {
        self.attach_epochs.borrow_mut().mint()
    }

    /// Drains pending native-slot bind/unbind projections in emission
    /// order. The composition root applies them through its concrete
    /// driver; the shell never interprets or validates slots itself.
    #[must_use]
    pub fn drain_native_slot_projections(&mut self) -> Vec<NativeSlotProjection> {
        self.native_slot_projections
            .borrow_mut()
            .drain(..)
            .collect()
    }

    /// Creates the product's main window through the driver. Call
    /// before the driver's `run`/`pump` loop starts draining events —
    /// the `Created`/`Ready` lifecycle arrives through `handle`.
    ///
    /// # Errors
    /// [`UiError`] from `create_window` (backend unavailable,
    /// unsupported, host failure).
    pub fn open_main(&mut self, driver: &mut dyn WindowDriver) -> Result<WindowId, UiError> {
        let spec = WindowSpec {
            title: "Synvelis".to_string(),
            ..WindowSpec::default()
        };
        let window = driver.create_window(&spec)?;
        self.window_titles.insert(window, spec.title);
        Ok(window)
    }

    /// Attaches a mounted view (`ViewHost` already given to the
    /// driver) to `window` and subscribes its binding targets — the
    /// composition-root half of the RF387 mount seam.
    ///
    /// The window itself is created by the driver first
    /// (`GpuiDriver::create_view_window` on the GPUI lane; any
    /// `create_window` on a fake), because the host lives inside the
    /// driver's render object — the shell never holds `ViewHost`.
    /// This method then mints the `syn.view.attach` +
    /// `syn.control.subscribe` ops through the same runtime dispatch
    /// an `Action`-channel intent would take, so shell bookkeeping
    /// (`views`, `view_generation`) reconciles on the exact same path
    /// and `Destroyed` teardown covers the view uniformly.
    ///
    /// `view_id` is the wire identity (`"view-{ViewInstanceId}"` —
    /// [`crate::screens::main_view_id`]); the `AttachEpoch` used to
    /// build the host is a separate runtime guard minted by
    /// [`SynvelisApp::mint_attach_epoch`].
    ///
    /// Returns the `syn.view.attach` result payload (`generation`
    /// included) so callers/tests can assert the adopted epoch.
    ///
    /// # Errors
    /// [`UiError::Internal`] when the attach op reports a failure —
    /// a mounted view that cannot attach is a composition defect, so
    /// the error is propagated rather than leaving the host silently
    /// bound to nothing.
    pub fn attach_view(
        &mut self,
        driver: &mut dyn WindowDriver,
        window: WindowId,
        view_id: &str,
        targets: &[String],
    ) -> Result<Value, UiError> {
        let intent = ruviform_ui::ipc::Intent::new(
            format!("shell-attach-{view_id}"),
            "syn.view.attach",
            json!({ "view_id": view_id, "window_id": window.to_string() }),
        );
        self.track_view_op(&intent);
        let mut attach_data = Value::Null;
        let mut failure: Option<String> = None;
        for re in self.rt.dispatch_window_intent(window, intent) {
            if let Event::Result {
                ok, data, error, ..
            } = &re.event
            {
                if *ok {
                    attach_data = data.clone().unwrap_or(Value::Null);
                } else {
                    failure = Some(
                        error
                            .as_ref()
                            .map_or_else(|| "attach rejected".to_string(), |e| e.message.clone()),
                    );
                }
            }
            self.observe_result(&re);
            self.post_routed(&re, driver);
        }
        if let Some(message) = failure {
            return Err(UiError::Internal {
                message: format!("syn.view.attach for {view_id} failed: {message}"),
            });
        }
        for target in targets {
            let sub = ruviform_ui::ipc::Intent::new(
                format!("shell-sub-{view_id}-{target}"),
                "syn.control.subscribe",
                json!({ "view_id": view_id, "target": target }),
            );
            for re in self.rt.dispatch_window_intent(window, sub) {
                if let Event::Result {
                    ok: false, error, ..
                } = &re.event
                {
                    tracing::warn!(
                        view_id,
                        target,
                        error = ?error,
                        "view subscription refused"
                    );
                }
                self.observe_result(&re);
                self.post_routed(&re, driver);
            }
        }
        // The dispatched ops pumped receipts/initial projections into
        // the outbox — drain it into the windows exactly as `handle`
        // does after every event, so the subscription's first
        // `syn.control.projection` row lands without waiting for the
        // next unrelated event.
        self.drain_outbox(driver);
        Ok(attach_data)
    }

    /// The view→window association learned from successful
    /// `syn.view.attach` results — exposed for verification.
    #[must_use]
    pub fn view_window(&self, view: &str) -> Option<WindowId> {
        self.views.get(view).copied()
    }

    /// Whether `window` reached `Ready` — exposed for verification.
    #[must_use]
    pub fn is_ready(&self, window: WindowId) -> bool {
        self.windows.get(&window).copied().unwrap_or(false)
    }

    /// Whether a `syn.library.*` op was dispatched since the last
    /// poll — the flag the run loop and the `uitest` app adapter
    /// consult to re-read mounted Asset Library specs (the library
    /// model is sealed inside the app, not in a shared screen-state
    /// cell, so a spec refresh must re-run the read op). Consumed on
    /// read: each call returns the accumulated state and clears it.
    pub fn take_library_dirty(&mut self) -> bool {
        std::mem::replace(&mut self.library_dirty, false)
    }

    /// Apply the latest library projection at most once per mount per
    /// event, including initial attachment. A failed delivery never
    /// advances the acknowledged spec or repeats the originating action.
    pub fn refresh_library_mounts(
        &mut self,
        mounts: &mut [PendingMount],
        ready: &[usize],
        driver: &mut dyn WindowDriver,
        mut push: impl FnMut(WindowId, ViewSpec) -> Result<(), UiError>,
    ) {
        let dirty = self.take_library_dirty();
        #[cfg(any(feature = "native", test))]
        if let Some(mut deliveries) = self.library_delivery.take() {
            self.refresh_acknowledged_library_mounts(mounts, ready, driver, dirty, &mut deliveries);
            self.library_delivery = Some(deliveries);
            return;
        }
        for (i, mount) in mounts.iter_mut().enumerate() {
            let MountSpec::Library(instance, applied) = &mut mount.spec_kind else {
                continue;
            };
            let key = (mount.window, *instance);
            if !mount.attached
                || self.view_window(&mount.view_id) != Some(mount.window)
                || !self.is_ready(mount.window)
            {
                self.library_retry.remove(&key);
                continue;
            }
            let initial = ready.contains(&i);
            let retry = self.library_retry.get(&key).copied();
            if !initial && !dirty && retry != Some(true) {
                continue;
            }
            if let Some(fresh) = self.library_view_spec(&mount.view_id, driver) {
                if !initial && retry.is_none() && **applied == fresh {
                    continue;
                }
                match push(mount.window, fresh.clone()) {
                    Ok(()) => {
                        **applied = fresh;
                        self.library_retry.remove(&key);
                        continue;
                    }
                    Err(e) => {
                        tracing::error!(error = %e, view = %mount.view_id, "library spec push failed");
                    }
                }
            } else {
                tracing::error!(view = %mount.view_id, "library spec read failed");
            }
            self.library_retry
                .insert(key, initial || retry != Some(true));
        }
    }

    #[cfg(feature = "native")]
    pub(crate) fn install_library_delivery(&mut self, deliveries: LibraryDeliveries) {
        self.library_delivery = Some(deliveries);
    }

    #[cfg(any(feature = "native", test))]
    fn refresh_acknowledged_library_mounts(
        &mut self,
        mounts: &mut [PendingMount],
        ready: &[usize],
        driver: &mut dyn WindowDriver,
        dirty: bool,
        deliveries: &mut LibraryDeliveries,
    ) {
        for (i, mount) in mounts.iter_mut().enumerate() {
            let MountSpec::Library(instance, applied) = &mut mount.spec_kind else {
                continue;
            };
            let key = (mount.window, *instance);
            let initial = ready.contains(&i);
            let owner_generation = self.view_generation.get(&mount.view_id).copied();
            let Some(generation) = owner_generation.filter(|_| {
                mount.attached
                    && self.is_ready(mount.window)
                    && self.view_window(&mount.view_id) == Some(mount.window)
            }) else {
                deliveries.active.remove(&key);
                if initial {
                    deliveries.discard_reservation(key);
                }
                continue;
            };
            if initial {
                deliveries.activate(key, generation);
            }
            if deliveries
                .active
                .get(&key)
                .is_some_and(|binding| binding.stamp.owner_generation != generation)
            {
                deliveries.active.remove(&key);
            }
            let Some(binding) = deliveries.active.get_mut(&key) else {
                continue;
            };
            let Some(work) = binding.begin_event(dirty, applied.as_mut()) else {
                continue;
            };
            let Some(fresh) = self.library_view_spec(&mount.view_id, driver) else {
                tracing::error!(view = %mount.view_id, "library spec read failed");
                binding.failed(work, LibraryFailure::Retryable);
                continue;
            };
            if !work.force() && **applied == fresh {
                continue;
            }
            let Some(token) = deliveries.tokens.mint() else {
                tracing::error!(view = %mount.view_id, "library spec delivery tokens exhausted");
                binding.failed(work, LibraryFailure::Retired);
                continue;
            };
            let stamp = binding.stamp;
            let reply = binding.submitted(work, token, fresh.clone());
            (deliveries.submit)(stamp, fresh, reply);
        }
    }

    /// Re-reads one Asset Library view's [`ViewSpec`] through
    /// `syn.library.view` — the same wire spec the mount path
    /// installs, so a pushed update is exactly the projection the op
    /// publishes (never a second, shell-side spec shape). `None`
    /// when the op fails (backend unbound, view closed) — the caller
    /// keeps the last good spec rather than fabricating one. The
    /// op's events are broadcast to tracked windows like every other
    /// internal `dispatch_op` the shell issues.
    pub fn library_view_spec(
        &mut self,
        view_id: &str,
        driver: &mut dyn WindowDriver,
    ) -> Option<ViewSpec> {
        self.teardown_seq += 1;
        let id = format!("shell-library-spec-{}", self.teardown_seq);
        let mut spec = None;
        for event in self
            .rt
            .dispatch_op(id, "syn.library.view", json!({ "view_id": view_id }))
        {
            if let Event::Result {
                ok: true,
                data: Some(data),
                ..
            } = &event
            {
                spec = serde_json::from_value::<ViewSpec>(data["spec"].clone()).ok();
            }
            self.post_unrouted(&event, driver);
        }
        spec
    }

    /// Consumes one [`DriverEvent`] — the body the driver loop calls
    /// (`GpuiDriver::run`'s `on_event`, `FakeDriver::pump`'s closure).
    pub fn handle(&mut self, event: DriverEvent, driver: &mut dyn WindowDriver) {
        #[cfg(feature = "native")]
        self.finish_dock_move(driver);
        #[cfg(feature = "native")]
        let tick = matches!(&event, DriverEvent::Tick);
        #[cfg(feature = "native")]
        let measure = matches!(
            &event,
            DriverEvent::Tick
                | DriverEvent::Windowed {
                    event: WindowLifecycle::Ready
                        | WindowLifecycle::Moved { .. }
                        | WindowLifecycle::Resized { .. }
                        | WindowLifecycle::ScaleFactorChanged { .. }
                        | WindowLifecycle::Destroyed,
                    ..
                }
        );
        match event {
            DriverEvent::Tick => self.on_tick(driver),
            DriverEvent::Windowed { window, event } => self.on_windowed(window, event, driver),
            // `DriverEvent` is non-exhaustive — a variant added by a
            // newer port carries no semantics this shell knows.
            _ => {}
        }
        // Every handled event can push into the outbox (op results do,
        // teardown replays do) — drain it into the windows before the
        // quit check so a `syn.app.quit`'s trailing notifies still land.
        if let Some(host) = self.appearance_host.as_mut() {
            host.poll(driver);
        }
        self.drain_outbox(driver);
        self.drain_window_requests(driver);
        self.sync_script_editor_mounts(driver);
        #[cfg(feature = "native")]
        self.dock_turn(measure, driver);
        #[cfg(feature = "native")]
        self.grant_review.refresh(tick);
        if self.quit.swap(false, Ordering::AcqRel) {
            for window in driver.windows() {
                driver.request_close(window);
            }
        }
    }

    fn sync_script_editor_mounts(&mut self, driver: &mut dyn WindowDriver) {
        if self.script_editor_host.is_none() {
            return;
        }
        let screens = self.script_editor_screens.borrow().clone();
        self.pending_script_launches.retain(|id, launch| {
            if screens.contains_key(id) {
                return true;
            }
            driver.post_event(
                launch.source,
                &Event::result_err(
                    &launch.command_id,
                    ErrorBody::new(
                        codes::SERVICE_ERROR,
                        "Script draft was closed before attachment",
                    ),
                ),
            );
            false
        });
        self.script_editor_mounts.retain(|id, mount| {
            if screens.contains_key(id) {
                return true;
            }
            if let Some(window) = mount.window
                && let Err(error) = driver.destroy_window(window)
            {
                tracing::warn!(%window, %error, "Script Editor window destruction failed");
            }
            false
        });
        for (id, state) in screens {
            if self.script_editor_mounts.contains_key(&id) {
                self.refresh_script_editor_mount(id, state, driver);
                continue;
            }
            if self
                .script_editor_host
                .as_ref()
                .is_some_and(|host| !host.can_mount())
            {
                continue;
            }
            let spec = WindowSpec {
                title: SCRIPT_EDITOR_TITLE.to_owned(),
                ..WindowSpec::default()
            };
            let created =
                mount_script_editor_view(&self.attach_epochs, id, &state).and_then(|host| {
                    self.script_editor_host
                        .as_mut()
                        .expect("host installed")
                        .mount(driver, &spec, host)
                });
            let window = match created {
                Ok(window) => Some(window),
                Err(error) => {
                    tracing::error!(%error, "Script Editor mount failed");
                    self.finish_script_launch(driver, id, Err(error));
                    None
                }
            };
            if let Some(window) = window {
                self.window_titles.insert(window, spec.title);
            }
            self.script_editor_mounts.insert(
                id,
                ScriptEditorMount {
                    window,
                    attached: false,
                    state,
                },
            );
        }
    }

    fn refresh_script_editor_mount(
        &mut self,
        id: ViewInstanceId,
        state: Rc<ScriptEditorScreenState>,
        driver: &mut dyn WindowDriver,
    ) {
        let mount = &self.script_editor_mounts[&id];
        let Some(window) = mount.window.filter(|w| self.windows.get(w) == Some(&true)) else {
            return;
        };
        let view = format!("view-{}", id.get());
        if !mount.attached
            && let Err(error) = self.attach_view(driver, window, &view, &[])
        {
            tracing::error!(%error, %view, "Script Editor attach failed");
            self.finish_script_launch(driver, id, Err(error));
            if let Some(mount) = self.script_editor_mounts.get_mut(&id) {
                mount.window = None;
            }
            if let Err(error) = driver.destroy_window(window) {
                tracing::warn!(%error, %window, "Script Editor window destruction failed");
            }
            return;
        }
        self.finish_script_launch(driver, id, Ok(window));
        let mount = self
            .script_editor_mounts
            .get_mut(&id)
            .expect("existing mount");
        mount.attached = true;
        if !Rc::ptr_eq(&mount.state, &state) {
            match self
                .script_editor_host
                .as_mut()
                .expect("host installed")
                .update(window, script_editor_screen_spec(&state))
            {
                Ok(()) => mount.state = state,
                Err(error) => tracing::warn!(%error, %view, "Script Editor view update failed"),
            }
        }
    }

    /// Drains app→shell [`WindowRequest`]s (pushed by
    /// `syn.window.dock_prepare_new_window`) into
    /// `driver.create_window`. A creation failure aborts the pending
    /// move app-side (`dock_abort{failed}`) so the view keeps its
    /// source ownership; a success registers the window as a saga
    /// destination — its `Ready` attaches + commits, its
    /// `Destroyed` aborts.
    fn drain_window_requests(&mut self, driver: &mut dyn WindowDriver) {
        let mut pending = Vec::new();
        {
            let mut queue = self.window_requests.borrow_mut();
            while let Some(request) = queue.pop_front() {
                pending.push(request);
            }
        }
        for request in pending {
            let created = self.reserve_saga_destination(&request, driver);
            match created {
                Ok((window, saga)) => {
                    self.saga_windows.insert(window, saga);
                    tracing::info!(
                        window = %window,
                        view_id = %request.view_id,
                        "dock new-window request → window created"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        view_id = %request.view_id,
                        error = %e,
                        "dock new-window creation failed — aborting move"
                    );
                    self.dispatch_dock_abort(
                        &request.view_id,
                        &format!("window creation failed: {e}"),
                        driver,
                    );
                }
            }
        }
    }

    fn reserve_saga_destination(
        &mut self,
        request: &WindowRequest,
        driver: &mut dyn WindowDriver,
    ) -> Result<(WindowId, SagaDestination), UiError> {
        #[cfg(feature = "native")]
        if self.runtime_mounts.is_some() {
            let (window, transfer) = self.reserve_runtime_transfer(request, driver)?;
            self.window_titles
                .insert(window, request.spec.title.clone());
            return Ok((
                window,
                SagaDestination {
                    view_id: request.view_id.clone(),
                    targets: request.targets.clone(),
                    runtime_mount: Some(transfer),
                },
            ));
        }
        let window = driver.create_window(&request.spec)?;
        self.window_titles
            .insert(window, request.spec.title.clone());
        Ok((
            window,
            SagaDestination {
                view_id: request.view_id.clone(),
                targets: request.targets.clone(),
                #[cfg(feature = "native")]
                runtime_mount: None,
            },
        ))
    }

    /// `Tick`: job drain, UI-clock advance. The outbox drain and quit
    /// check happen in [`handle`] for every event, ticks included.
    fn on_tick(&mut self, driver: &mut dyn WindowDriver) {
        for re in self.rt.drain_jobs_routed() {
            // ALIB-05: a library job's progress/terminal event means the
            // ledger moved without an op dispatch — mark the mounted
            // library spec dirty so the next update re-reads it (the
            // read reconciles pending commits before projecting, so the
            // spec never shows a job the project has not committed).
            if matches!(&re.event, Event::Job { .. }) {
                self.library_dirty = true;
            }
            self.post_routed(&re, driver);
        }
        self.clock
            .set(self.clock.get().saturating_add(self.tick_ms));
        // Editor-session deadlines advance with wall time even when no
        // frontend op arrives. The sealed app is reachable only through
        // service ops, so the shell forwards one internal tick fact into
        // the same `syn.window.lifecycle` seam; the op tail runs the
        // authoritative `ui_pump` once. Results are internal evidence —
        // they are logged on failure, never broadcast to views.
        self.teardown_seq += 1;
        let id = format!("shell-tick-{}", self.teardown_seq);
        for event in self
            .rt
            .dispatch_op(id, "syn.window.lifecycle", json!({ "event": "tick" }))
        {
            if let Event::Result {
                ok: false,
                error: Some(error),
                ..
            } = event
            {
                tracing::warn!(error = %error.message, "plugin editor session tick pump failed");
            }
        }
    }

    fn refresh_displays(&self, event: &WindowLifecycle, driver: &dyn WindowDriver) {
        // Ready runs after the GPUI event loop starts (enumerating at
        // composition time is too early). Refresh on desktop/placement
        // activity and before actions, so a same-window recall can see
        // a display unplugged since the last move. No per-Tick polling.
        if matches!(
            event,
            WindowLifecycle::Created
                | WindowLifecycle::Ready
                | WindowLifecycle::Moved { .. }
                | WindowLifecycle::ScaleFactorChanged { .. }
                | WindowLifecycle::Focused(true)
                | WindowLifecycle::Action(_)
        ) {
            *self.displays.borrow_mut() = driver.monitors();
        }
    }

    fn on_windowed(
        &mut self,
        window: WindowId,
        event: WindowLifecycle,
        driver: &mut dyn WindowDriver,
    ) {
        self.refresh_displays(&event, driver);
        match event {
            WindowLifecycle::Created => {
                self.windows.entry(window).or_insert(false);
                self.forward_lifecycle(
                    "created",
                    json!({
                        "window_id": window.to_string(),
                        "title": self.window_titles.get(&window),
                        "dock_view": self.saga_windows.get(&window).map(|s| &s.view_id),
                    }),
                    driver,
                );
            }
            WindowLifecycle::Ready => {
                #[cfg(feature = "native")]
                self.bind_ready_picture(window);
                // First `Ready` only — the boot app-state push is
                // once per window.
                let ready = self.windows.entry(window).or_insert(false);
                let first_ready = !*ready;
                *ready = true;
                // Adopt-if-unknown: fixtures that inject `Ready`
                // without `Created` still register the window.
                self.forward_lifecycle(
                    "ready",
                    json!({
                        "window_id": window.to_string(),
                        "title": self.window_titles.get(&window),
                        "dock_view": self.saga_windows.get(&window).map(|s| &s.view_id),
                    }),
                    driver,
                );
                if first_ready {
                    driver.post_event(window, &self.initial_notify.clone());
                    #[cfg(feature = "native")]
                    self.attach_grant_review(window, driver);
                }
                self.drive_saga_ready(window, driver);
            }
            WindowLifecycle::Resized { width, height } => {
                self.forward_lifecycle(
                    "resized",
                    json!({
                        "window_id": window.to_string(),
                        "width": width,
                        "height": height,
                    }),
                    driver,
                );
            }
            WindowLifecycle::Moved { x, y } => {
                self.forward_lifecycle(
                    "moved",
                    json!({
                        "window_id": window.to_string(),
                        "x": x,
                        "y": y,
                    }),
                    driver,
                );
            }
            WindowLifecycle::Focused(focused) => {
                self.forward_lifecycle(
                    "focused",
                    json!({
                        "window_id": window.to_string(),
                        "focused": focused,
                    }),
                    driver,
                );
            }
            WindowLifecycle::ScaleFactorChanged { factor } => {
                // DPI semantics belong to the #388/#389/#114 slice —
                // forwarded for the record only (`recorded: false`).
                self.forward_lifecycle(
                    "scale_factor",
                    json!({
                        "window_id": window.to_string(),
                        "factor": factor,
                    }),
                    driver,
                );
            }
            WindowLifecycle::Action(intent) => {
                if intent.op == COMMAND_INTENT_OP {
                    self.on_view_command(window, intent, driver);
                } else {
                    self.dispatch_window_action(window, intent, driver);
                }
            }
            WindowLifecycle::CloseRequested => {
                // Mirror `UiRuntime::handle_window`'s closing push,
                // then apply the close policy — only the last live
                // window consults the app's unsaved/recording guard.
                driver.post_event(
                    window,
                    &Event::Lifecycle {
                        state: LifecycleState::Closing,
                    },
                );
                let decision = self.close_decision(window, driver);
                if let Err(e) = driver.respond_close(window, decision) {
                    tracing::debug!(window = %window, error = %e, "respond_close failed");
                }
            }
            WindowLifecycle::Destroyed => self.on_destroyed(window, driver),
            // DriverEvent/WindowLifecycle are non-exhaustive — a
            // variant added by a newer port carries no semantics this
            // shell knows.
            _ => {}
        }
    }

    /// Forwards one window-lifecycle fact to the workspace through
    /// the internal `syn.window.lifecycle` op — the sealed app is
    /// unreachable directly, so this op is the shell's only path
    /// into window adoption/disposition state. Failures are logged,
    /// never fatal: a missed `Resized` must not wedge the loop.
    fn forward_lifecycle(&mut self, event: &str, params: Value, driver: &mut dyn WindowDriver) {
        self.teardown_seq += 1;
        let id = format!("shell-lifecycle-{}", self.teardown_seq);
        let mut params = params;
        params["event"] = json!(event);
        for routed in self.rt.dispatch_op(id, "syn.window.lifecycle", params) {
            self.post_unrouted(&routed, driver);
        }
    }

    /// Runs a non-command window `Action` intent through the runtime.
    /// A dispatched `syn.library.*` op may have moved the sealed
    /// library model — mounted Asset Library specs re-read
    /// `syn.library.view` rather than a shared cell, so flag the
    /// re-read before dispatch.
    fn dispatch_window_action(
        &mut self,
        window: WindowId,
        intent: ruviform_ui::ipc::Intent,
        driver: &mut dyn WindowDriver,
    ) {
        #[cfg(feature = "native")]
        if self.reject_unscoped_dock_move(window, &intent, driver) {
            return;
        }
        if intent.op.starts_with("syn.library.") {
            self.library_dirty = true;
        }
        // The app service opens a detached library model (also used
        // during boot). An actual native shell composes that model into
        // a real mounted window; no default fixture is substituted.
        #[cfg(feature = "native")]
        if self.runtime_mounts.is_some()
            && intent.op == "syn.library.visual"
            && intent.params["action"] == "open"
        {
            self.open_runtime_library(window, intent, driver);
            return;
        }
        #[cfg(feature = "native")]
        if intent.op == "syn.library.visual"
            && intent.params["action"] == "close"
            && self.close_runtime_library(window, &intent, driver)
        {
            return;
        }
        if self.dispatch_project_import(window, &intent, driver) {
            return;
        }
        self.track_view_op(&intent);
        for re in self.rt.dispatch_window_intent(window, intent) {
            self.observe_result(&re);
            self.post_routed(&re, driver);
        }
    }

    /// Import writes belong to the shared project, not the lifetime of
    /// the window submitting them. Reply to the originating view once,
    /// and let the existing unrouted job/ledger update every other view.
    /// Preview jobs retain their window-scoped cancellation contract.
    fn dispatch_project_import(
        &mut self,
        window: WindowId,
        intent: &ruviform_ui::ipc::Intent,
        driver: &mut dyn WindowDriver,
    ) -> bool {
        if intent.op != "syn.library.action"
            || !matches!(
                intent.params["action"].as_str(),
                Some("import.submit" | "import.retry")
            )
        {
            return false;
        }
        if intent.params["view_id"]
            .as_str()
            .and_then(|view| self.view_window(view))
            != Some(window)
        {
            Self::reject_view_command(
                driver,
                window,
                intent.id.clone(),
                "import origin is not the live owner of this Library view".into(),
            );
            return true;
        }
        for event in self
            .rt
            .dispatch_op(&intent.id, &intent.op, intent.params.clone())
        {
            match &event {
                Event::Result { id, .. } if id == &intent.id => driver.post_event(window, &event),
                _ => self.post_unrouted(&event, driver),
            }
        }
        true
    }

    /// New-window saga `Ready`: attach the pending view to the fresh
    /// window (the single `syn.view.attach` the app permits mid-saga)
    /// then commit the dock move. Any failure aborts the move
    /// (`dock_abort{failed}`) and destroys the orphan window — the
    /// source view keeps its ownership and UI binding throughout.
    fn drive_saga_ready(&mut self, window: WindowId, driver: &mut dyn WindowDriver) {
        let Some(saga) = self.saga_windows.get(&window) else {
            return;
        };
        // The view and its attach targets were resolved app-side when
        // `dock_prepare_new_window` ran — the request carries both so
        // registry-adopted views (whose metadata lives in the
        // workspace descriptor) need no shell-side lookup. A view
        // closed since then fails the attach and takes the abort path.
        let view_id = saga.view_id.clone();
        let targets = saga.targets.clone();
        #[cfg(feature = "native")]
        if let Err(error) = self.clear_runtime_transfer_source(window, driver) {
            self.abort_saga(driver, &view_id, window, &error.to_string());
            return;
        }
        match self.attach_view(driver, window, &view_id, &targets) {
            Ok(_) => {
                self.teardown_seq += 1;
                let id = format!("shell-dock-commit-{}", self.teardown_seq);
                let mut committed = false;
                let mut failure: Option<String> = None;
                for event in
                    self.rt
                        .dispatch_op(id, "syn.window.dock_commit", json!({ "view_id": view_id }))
                {
                    if let Event::Result { ok, error, .. } = &event {
                        committed |= *ok;
                        if !*ok {
                            failure = Some(error.as_ref().map_or_else(
                                || "commit rejected".to_string(),
                                |e| e.message.clone(),
                            ));
                        }
                    }
                    self.post_unrouted(&event, driver);
                }
                if committed {
                    #[cfg(not(feature = "native"))]
                    self.saga_windows.remove(&window);
                    #[cfg(feature = "native")]
                    if let Some(transfer) = self
                        .saga_windows
                        .remove(&window)
                        .and_then(|saga| saga.runtime_mount)
                    {
                        self.commit_runtime_transfer(transfer, driver);
                    }
                    tracing::info!(window = %window, view_id = %view_id, "dock move committed");
                } else {
                    self.abort_saga(
                        driver,
                        &view_id,
                        window,
                        &failure.unwrap_or_else(|| "commit produced no result".to_string()),
                    );
                }
            }
            Err(e) => {
                self.abort_saga(driver, &view_id, window, &e.to_string());
            }
        }
    }

    /// Aborts a failed new-window saga: `dock_abort{failed}` restores
    /// the source binding app-side, then the orphan window is
    /// destroyed (its `Destroyed` finds no saga entry — already
    /// removed — and no docked views).
    fn abort_saga(
        &mut self,
        driver: &mut dyn WindowDriver,
        view_id: &str,
        window: WindowId,
        detail: &str,
    ) {
        #[cfg(feature = "native")]
        let saga = self.saga_windows.remove(&window);
        #[cfg(not(feature = "native"))]
        self.saga_windows.remove(&window);
        tracing::warn!(window = %window, view_id = %view_id, detail, "dock saga aborted");
        self.dispatch_dock_abort(view_id, detail, driver);
        #[cfg(feature = "native")]
        if let Some(transfer) = saga.and_then(|saga| saga.runtime_mount) {
            self.abort_runtime_transfer(&transfer, driver);
        }
        if let Err(e) = driver.destroy_window(window) {
            tracing::debug!(window = %window, error = %e, "saga orphan destroy failed");
        }
    }

    /// Dispatches `syn.window.dock_abort{failed}` for `view_id` and
    /// mirrors the restored ownership into shell bookkeeping — the
    /// op goes through `dispatch_op` (unrouted, internal), so
    /// `observe_result` never sees its result and the `views` /
    /// `view_generation` maps would otherwise keep pointing at the
    /// dead destination.
    fn dispatch_dock_abort(&mut self, view_id: &str, detail: &str, driver: &mut dyn WindowDriver) {
        self.teardown_seq += 1;
        let id = format!("shell-dock-abort-{}", self.teardown_seq);
        let mut restored = false;
        for event in self.rt.dispatch_op(
            id,
            "syn.window.dock_abort",
            json!({ "view_id": view_id, "failed": true, "detail": detail }),
        ) {
            if let Event::Result {
                ok: true,
                data: Some(d),
                ..
            } = &event
            {
                restored = true;
                self.sync_view_binding(view_id, &d["owner"], &d["generation"]);
            }
            self.post_unrouted(&event, driver);
        }
        if !restored {
            // A failed commit can have consumed the pending transaction
            // after restoring its app-side binding. Never restore the
            // old pixels from the shell's stale destination bookkeeping.
            self.reconcile_view_binding(view_id);
        }
    }

    fn sync_view_binding(&mut self, view_id: &str, owner: &Value, generation: &Value) {
        if let Some(owner) = owner.as_str().and_then(parse_window_id_str) {
            self.views.insert(view_id.to_string(), owner);
        } else {
            self.views.remove(view_id);
        }
        if let Some(generation) = generation.as_u64() {
            self.view_generation.insert(
                view_id.to_string(),
                u32::try_from(generation).unwrap_or(u32::MAX),
            );
        } else {
            self.view_generation.remove(view_id);
        }
    }

    fn reconcile_view_binding(&mut self, view_id: &str) {
        self.teardown_seq += 1;
        let id = format!("shell-dock-reconcile-{}", self.teardown_seq);
        for event in self.rt.dispatch_op(id, "syn.view.list", json!({})) {
            if let Event::Result {
                ok: true,
                data: Some(data),
                ..
            } = event
                && let Some(views) = data["views"].as_array()
            {
                if let Some(row) = views.iter().find(|row| row["view_id"] == view_id) {
                    self.sync_view_binding(view_id, &row["window_id"], &row["generation"]);
                } else {
                    self.views.remove(view_id);
                    self.view_generation.remove(view_id);
                }
            }
        }
    }

    /// Close policy for `CloseRequested`. Only the *last* live
    /// window can strand the shared project/session/recording state,
    /// so only its close is guarded — with survivors the state stays
    /// reachable and earlier windows approve unconditionally.
    ///
    /// The guard is the app-global `syn.window.close_guard` query
    /// dispatched synchronously through the same window-intent path
    /// `attach_view` uses; its routed events flow through the normal
    /// observe/post route like any other op result. A well-formed
    /// empty `reasons` approves; non-empty reasons, an op error, a
    /// missing result, or a malformed payload all fail closed to
    /// `Veto` — an unanswerable guard must never silently destroy
    /// the session's last window.
    fn close_decision(&mut self, window: WindowId, driver: &mut dyn WindowDriver) -> CloseDecision {
        let live = driver.windows();
        if live.len() != 1 || live[0] != window {
            return CloseDecision::Approve;
        }
        let intent_id = format!("shell-close-guard-{window}");
        let intent =
            ruviform_ui::ipc::Intent::new(intent_id.clone(), "syn.window.close_guard", json!({}));
        // Fail-closed default: stays `true` until the guard op
        // answers with a well-formed empty `reasons` array.
        let mut guarded = true;
        for re in self.rt.dispatch_window_intent(window, intent) {
            if let Event::Result { id, ok, data, .. } = &re.event
                && id == &intent_id
            {
                guarded = !(*ok
                    && data
                        .as_ref()
                        .and_then(|d| d.get("reasons"))
                        .and_then(Value::as_array)
                        .is_some_and(Vec::is_empty));
            }
            self.observe_result(&re);
            self.post_routed(&re, driver);
        }
        if guarded {
            tracing::info!(window = %window, "window close vetoed by guard");
            CloseDecision::Veto
        } else {
            CloseDecision::Approve
        }
    }

    /// Handles a view-minted `rvf.ui.command.v1` intent: strictly
    /// decodes it into the typed command vocabulary, resolves the
    /// producing view against live ownership, fills `DispatchContext`
    /// with the attach-adopted generation + clock, and dispatches the
    /// `syn.control.dispatch` through the runtime.
    ///
    /// Ownership rules — `ctx.window_id` is forwarded unchecked by
    /// `ControlsUi`, so the shell is the only boundary that can refuse
    /// a stale or foreign channel before stamping the live epoch:
    ///
    /// - `origin_view` must name the view *attached to this window*
    ///   (a reattach moves ownership; the old channel must not mint
    ///   commands under the new generation).
    /// - Without `origin_view` the window's bound view applies — the
    ///   current 1-window/1-view contract resolves it uniquely;
    ///   multiple bound views are ambiguous and fail closed rather
    ///   than picking one.
    /// - The epoch is the generation adopted from the view's last
    ///   successful attach — an unestablished one is never fabricated
    ///   (`unwrap_or(0)` would mint an op for an epoch nobody owns).
    ///
    /// Every refusal answers with an `invalid_params` `Result` on the
    /// arriving channel. The ok-ack is not delivered to the view —
    /// the authoritative receipt arrives via the `syn.control.receipt`
    /// → `Result` translation; a failed ack is forwarded as the
    /// rejected receipt.
    fn on_view_command(
        &mut self,
        window: WindowId,
        intent: ruviform_ui::ipc::Intent,
        driver: &mut dyn WindowDriver,
    ) {
        #[cfg(feature = "native")]
        let Some(intent) = self.route_composite_dock(window, intent, driver) else {
            return;
        };
        let cmd = match decode_view_command(&intent.params) {
            Ok(cmd) => cmd,
            Err(e) => {
                Self::reject_view_command(driver, window, intent.id, e.to_string());
                return;
            }
        };
        let view = match self.resolve_view_command_origin(window, cmd.origin_view.as_deref()) {
            Ok(view) => view,
            Err(message) => {
                Self::reject_view_command(driver, window, intent.id, message);
                return;
            }
        };
        if self.dispatch_dock_view_action(window, &view, &cmd, driver) {
            return;
        }
        if let CommandIntent::Action { target, action, .. } = &cmd.intent {
            #[cfg(feature = "native")]
            if target == grant_review::TARGET
                || (target == PROJECT_TARGET && action == "grant-review")
            {
                self.dispatch_grant_review(driver, window, &view, &cmd, target);
                return;
            }
            if crate::picture_cut_surface::owns_target(target) {
                self.dispatch_picture_cut_action(window, &view, &cmd, driver);
                return;
            }
            if self.dispatch_arrangement_authoring(window, &view, &cmd, driver) {
                return;
            }
            if crate::random_hold_screen::owns_target(target) {
                self.dispatch_random_hold_action(window, &view, &cmd, driver);
                return;
            }
            if crate::controller_screen::learn::owns_target(target) {
                self.dispatch_controller_learn_action(window, &view, &cmd, driver);
                return;
            }
            if self.dispatch_branch_action(window, &view, &cmd, driver) {
                return;
            }
            if target == SCRIPT_LAUNCH_TARGET {
                self.dispatch_script_launcher(driver, window, &view, action, &cmd);
                return;
            }
            if target == crate::screens::APPEARANCE_TARGET {
                self.dispatch_appearance_action(window, &view, action, &cmd, driver);
                return;
            }
            if target == BUNDLE_TARGET {
                if view != crate::screens::main_view_id()
                    || !self.view_generation.contains_key(&view)
                {
                    Self::reject_view_command(
                        driver,
                        window,
                        cmd.command_id.clone(),
                        "Project bundle controls require an attached main view.".to_owned(),
                    );
                    return;
                }
                self.dispatch_surface_action(window, &view, BUNDLE_ACTION_OP, &cmd, driver);
                return;
            }
            if target == PROJECT_TARGET {
                self.dispatch_project_action(window, &cmd.command_id, action, driver);
                return;
            }
            if target == VIEW_STATE_TARGET {
                self.answer_view_state_action(window, &view, &cmd, driver);
                return;
            }
            // AUTX-07 (synvelis#266): the five `autx.*` logical targets
            // are app-level surface commands, not control gestures —
            // they route to `syn.autx.action` like `project` routes to
            // its ops, never through `syn.control.dispatch`.
            if let Some(op) = surface_action_op(target) {
                self.dispatch_surface_action(window, &view, op, &cmd, driver);
                return;
            }
            // ALIB-05 (synvelis#89): mounted Asset Library controls
            // address `synvelis.library` — app-level surface commands
            // routed to `syn.library.action` like `autx.*` routes to
            // `syn.autx.action`, never through `syn.control.dispatch`.
            if crate::vcs_mounted_screen::owns_target(target) {
                self.dispatch_vcs_mounted_action(window, &view, &cmd, driver);
                return;
            }
            if target == LIBRARY_TARGET || listing_target(target) {
                self.dispatch_library_action(window, &view, &cmd, driver);
                return;
            }
        }
        self.forward_view_control_command(window, &view, &cmd, intent.id, driver);
    }

    fn forward_view_control_command(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        intent_id: String,
        driver: &mut dyn WindowDriver,
    ) {
        let Some(generation) = self.view_generation.get(view).copied() else {
            Self::reject_view_command(
                driver,
                window,
                intent_id,
                format!("view {view} has no attach-adopted generation"),
            );
            return;
        };
        let dispatch =
            view_command_dispatch(cmd, view, &window.to_string(), generation, self.clock.get());
        for re in self.rt.dispatch_window_intent(window, dispatch) {
            self.observe_result(&re);
            if matches!(&re.event, Event::Result { ok: true, .. }) {
                continue;
            }
            self.post_routed(&re, driver);
        }
    }

    fn resolve_view_command_origin(
        &self,
        window: WindowId,
        origin_view: Option<&str>,
    ) -> Result<String, String> {
        if let Some(view) = origin_view {
            match self.views.get(view) {
                Some(owner) if *owner == window => Ok(view.to_owned()),
                Some(owner) => Err(format!(
                    "view command origin_view {view} is attached to window {owner}, not this one"
                )),
                None => Err(format!("view command origin_view {view} is not attached")),
            }
        } else {
            let mut bound = self.views.iter().filter(|(_, w)| **w == window);
            match (bound.next(), bound.next()) {
                (Some((view, _)), None) => Ok(view.clone()),
                (None, _) => Err(
                    "view command carries no origin_view and window has no bound view".to_string(),
                ),
                _ => Err(
                    "view command carries no origin_view and window has multiple bound views"
                        .to_string(),
                ),
            }
        }
    }

    /// A rendered product command owns no geometry or lifetime.
    fn dispatch_dock_view_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) -> bool {
        use crate::screens::{DOCK_TARGET, DeckAction, secondary_view_id};

        let CommandIntent::Action {
            target,
            control_id,
            action,
            ..
        } = &cmd.intent
        else {
            return false;
        };
        if target != DOCK_TARGET {
            return false;
        }
        #[cfg(feature = "native")]
        let mounted = self
            .runtime_mounts
            .as_ref()
            .and_then(|runtime| runtime.source(view, window))
            .is_some_and(|mount| matches!(mount.spec_kind, MountSpec::Secondary));
        #[cfg(not(feature = "native"))]
        let mounted = false;
        let matches = |operation: DeckAction| {
            let (key, name, _) = operation.binding();
            control_id == key && action == name
        };
        let detach = matches(DeckAction::Detach);
        #[cfg(feature = "native")]
        let redock = self.dock_port.has_projection(window) && matches(DeckAction::Redock);
        #[cfg(not(feature = "native"))]
        let redock = false;
        if view != secondary_view_id()
            || cmd.origin_view.as_deref() != Some(view)
            || !cmd.expect_receipt
            || !self.is_ready(window)
            || !self.view_generation.contains_key(view)
            || !mounted
            || cmd.action_params.is_some()
            || !(detach || redock)
        {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "Dock moves require the live, mounted Secondary view.".into(),
            );
            return true;
        }
        #[cfg(feature = "native")]
        if self.dock_port.has_projection(window) {
            let operation = if detach {
                DeckAction::Detach
            } else {
                DeckAction::Redock
            };
            self.dock_button(window, &cmd.command_id, operation, driver);
            return true;
        }
        self.dispatch_window_action(
            window,
            ruviform_ui::ipc::Intent::new(
                &cmd.command_id,
                "syn.window.dock_prepare_new_window",
                json!({"view_id":view,"title":"Synvelis — Detached Transport"}),
            ),
            driver,
        );
        true
    }

    fn dispatch_appearance_action(
        &mut self,
        window: WindowId,
        view: &str,
        action: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        let result = if cmd.action_params.is_some() || !self.view_generation.contains_key(view) {
            Err(UiError::host(
                "appearance requires an attached view and a packaged choice",
            ))
        } else if let Some(host) = self.appearance_host.as_mut() {
            host.request(window, &cmd.command_id, action)
        } else {
            Err(UiError::host("fixed appearance is unavailable"))
        };
        if let Err(e) = result {
            Self::reject_view_command(driver, window, cmd.command_id.clone(), e.to_string());
        }
    }

    fn dispatch_arrangement_authoring(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) -> bool {
        let CommandIntent::Action { target, .. } = &cmd.intent else {
            return false;
        };
        if crate::freeze_track_screen::owns_target(target) {
            self.dispatch_track_freeze_action(window, view, cmd, driver);
            true
        } else if crate::clip_gain_screen::owns_target(target) {
            self.dispatch_clip_gain_action(window, view, cmd, driver);
            true
        } else {
            false
        }
    }

    fn dispatch_clip_gain_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        use crate::clip_gain_screen::{Delivery, OP, valid_action};
        let CommandIntent::Action {
            target,
            control_id,
            action,
            ..
        } = &cmd.intent
        else {
            return;
        };
        let delivery = (view == crate::screens::main_view_id()
            && cmd.origin_view.as_deref() == Some(view)
            && cmd.expect_receipt
            && self.is_ready(window)
            && valid_action(target, control_id, action, cmd.action_params.as_ref()))
        .then(|| self.view_generation.get(view).copied())
        .flatten()
        .map(|generation| Delivery {
            window,
            generation,
            target: target.clone(),
            action: action.clone(),
            params: cmd.action_params.clone(),
        });
        let Some(delivery) = delivery.filter(|_| self.clip_gain_inbox.borrow().is_none()) else {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "Clip Gain requires the attached Arrangement panel.".to_owned(),
            );
            return;
        };
        self.clip_gain_inbox.replace(Some(delivery));
        let intent = ruviform_ui::ipc::Intent::new(cmd.command_id.clone(), OP, json!({}));
        for result in self.rt.dispatch_window_intent(window, intent) {
            self.post_routed(&result, driver);
        }
        self.clip_gain_inbox.replace(None);
    }

    fn dispatch_track_freeze_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        use crate::freeze_track_screen::{Delivery, OP, decode};
        let CommandIntent::Action {
            target,
            control_id,
            action,
            ..
        } = &cmd.intent
        else {
            return;
        };
        let delivery = (view == crate::screens::main_view_id()
            && cmd.origin_view.as_deref() == Some(view)
            && cmd.expect_receipt
            && self.is_ready(window))
        .then(|| self.view_generation.get(view).copied())
        .flatten()
        .zip(decode(
            target,
            control_id,
            action,
            cmd.action_params.as_ref(),
        ))
        .map(|(generation, command)| Delivery {
            window,
            generation,
            command,
        });
        let Some(delivery) = delivery.filter(|_| self.track_freeze_inbox.borrow().is_none()) else {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "Track Freeze requires the attached Arrangement panel.".to_owned(),
            );
            return;
        };
        self.track_freeze_inbox.replace(Some(delivery));
        let intent = ruviform_ui::ipc::Intent::new(cmd.command_id.clone(), OP, json!({}));
        for result in self.rt.dispatch_window_intent(window, intent) {
            self.post_routed(&result, driver);
        }
        self.track_freeze_inbox.replace(None);
    }

    fn dispatch_random_hold_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        use crate::random_hold_screen::{Delivery, OP};
        let CommandIntent::Action { target, action, .. } = &cmd.intent else {
            return;
        };
        let delivery = (view == crate::screens::main_view_id()
            && cmd.origin_view.as_deref() == Some(view)
            && cmd.expect_receipt
            && self.is_ready(window))
        .then(|| self.view_generation.get(view).copied())
        .flatten()
        .map(|generation| Delivery {
            window,
            generation,
            target: target.clone(),
            action: action.clone(),
            params: cmd.action_params.clone(),
        });
        let Some(delivery) = delivery.filter(|_| self.random_hold_inbox.borrow().is_none()) else {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "Sample-and-hold controls require the attached main view.".to_owned(),
            );
            return;
        };
        self.random_hold_inbox.replace(Some(delivery));
        let intent = ruviform_ui::ipc::Intent::new(cmd.command_id.clone(), OP, json!({}));
        for result in self.rt.dispatch_window_intent(window, intent) {
            self.post_routed(&result, driver);
        }
        self.random_hold_inbox.replace(None);
    }

    fn dispatch_controller_learn_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        use crate::controller_screen::learn::{Delivery, OP};
        let CommandIntent::Action {
            target,
            control_id,
            action,
            ..
        } = &cmd.intent
        else {
            return;
        };
        let delivery = (view == crate::screens::main_view_id()
            && cmd.origin_view.as_deref() == Some(view)
            && cmd.expect_receipt
            && self.is_ready(window))
        .then(|| self.view_generation.get(view).copied())
        .flatten()
        .map(|generation| Delivery {
            window,
            generation,
            target: target.clone(),
            control: control_id.clone(),
            action: action.clone(),
            params: cmd.action_params.clone(),
        });
        let Some(delivery) = delivery.filter(|_| self.controller_learn_inbox.borrow().is_none())
        else {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "Learn controls require the attached main view.".into(),
            );
            return;
        };
        self.controller_learn_inbox.replace(Some(delivery));
        let intent = ruviform_ui::ipc::Intent::new(cmd.command_id.clone(), OP, json!({}));
        for result in self.rt.dispatch_window_intent(window, intent) {
            self.post_routed(&result, driver);
        }
        self.controller_learn_inbox.replace(None);
    }

    fn dispatch_branch_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) -> bool {
        let CommandIntent::Action { target, .. } = &cmd.intent else {
            return false;
        };
        if crate::ui_ops::native_smf_branch_surface::owns_target(target) {
            self.dispatch_native_branch_action(window, view, cmd, driver);
        } else if crate::ui_ops::audio_branch_surface::owns_target(target) {
            self.dispatch_audio_branch_action(window, view, cmd, driver);
        } else {
            return false;
        }
        true
    }

    fn dispatch_native_branch_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        use crate::ui_ops::native_smf_branch_surface::{Delivery, OP, decode};
        let CommandIntent::Action {
            target,
            control_id,
            action,
            ..
        } = &cmd.intent
        else {
            return;
        };
        let delivery = (view == crate::screens::main_view_id()
            && cmd.origin_view.as_deref() == Some(view)
            && cmd.expect_receipt
            && self.is_ready(window))
        .then(|| self.view_generation.get(view).copied())
        .flatten()
        .zip(decode(
            target,
            control_id,
            action,
            cmd.action_params.as_ref(),
        ))
        .map(|(generation, command)| Delivery {
            window,
            generation,
            command,
        });
        let Some(delivery) = delivery.filter(|_| self.native_branch_inbox.borrow().is_none())
        else {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "MIDI branches require the attached Arrangement panel.".to_owned(),
            );
            return;
        };
        self.native_branch_inbox.replace(Some(delivery));
        let intent = ruviform_ui::ipc::Intent::new(cmd.command_id.clone(), OP, json!({}));
        for result in self.rt.dispatch_window_intent(window, intent) {
            self.post_routed(&result, driver);
        }
        self.native_branch_inbox.replace(None);
    }

    fn dispatch_audio_branch_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        use crate::ui_ops::audio_branch_surface::{Delivery, OP, decode};
        let CommandIntent::Action {
            target,
            control_id,
            action,
            ..
        } = &cmd.intent
        else {
            return;
        };
        let delivery = (view == crate::screens::main_view_id()
            && cmd.origin_view.as_deref() == Some(view)
            && cmd.expect_receipt
            && self.is_ready(window))
        .then(|| self.view_generation.get(view).copied())
        .flatten()
        .zip(decode(
            target,
            control_id,
            action,
            cmd.action_params.as_ref(),
        ))
        .map(|(generation, command)| Delivery {
            window,
            generation,
            command,
        });
        let Some(delivery) = delivery.filter(|_| self.audio_branch_inbox.borrow().is_none()) else {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "AudioClip branches require the attached Arrangement panel.".to_owned(),
            );
            return;
        };
        self.audio_branch_inbox.replace(Some(delivery));
        let intent = ruviform_ui::ipc::Intent::new(cmd.command_id.clone(), OP, json!({}));
        for result in self.rt.dispatch_window_intent(window, intent) {
            self.post_routed(&result, driver);
        }
        self.audio_branch_inbox.replace(None);
    }

    fn dispatch_picture_cut_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &crate::binding::ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        use crate::picture_cut_surface::{Delivery, OP, decode};
        let CommandIntent::Action {
            target,
            control_id,
            action,
            ..
        } = &cmd.intent
        else {
            return; // Called only from the classified Action arm.
        };
        let delivery = (view == crate::screens::main_view_id()
            && cmd.origin_view.as_deref() == Some(view)
            && cmd.expect_receipt)
            .then(|| self.view_generation.get(view).copied())
            .flatten()
            .zip(decode(
                target,
                control_id,
                action,
                cmd.action_params.as_ref(),
            ))
            .map(|(generation, command)| Delivery {
                window,
                generation,
                command,
            });
        let Some(delivery) = delivery.filter(|_| self.picture_cut_inbox.borrow().is_none()) else {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "Picture review requires the attached Arrangement panel.".to_owned(),
            );
            return;
        };
        self.picture_cut_inbox.replace(Some(delivery));
        let intent = ruviform_ui::ipc::Intent::new(cmd.command_id.clone(), OP, json!({}));
        for result in self.rt.dispatch_window_intent(window, intent) {
            self.post_routed(&result, driver);
        }
        // A dispatch refusal must not strand a command for a later raw call.
        self.picture_cut_inbox.replace(None);
    }

    fn dispatch_script_launcher(
        &mut self,
        driver: &mut dyn WindowDriver,
        window: WindowId,
        view: &str,
        action: &str,
        cmd: &ViewCommand,
    ) {
        if view != crate::screens::main_view_id()
            || !self.view_generation.contains_key(view)
            || !self.is_ready(window)
            || action != NEW_LUAU_DRAFT
            || cmd.action_params.is_some()
        {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "New Script Editor requires the attached main view.".to_owned(),
            );
            return;
        }
        self.launch_script_draft(driver, window, &cmd.command_id);
    }

    /// Uses the existing document authority to create an unsaved draft.
    /// The launcher completes only after Ready and successful attachment,
    /// not when the initial document creation or window reservation returns.
    fn launch_script_draft(
        &mut self,
        driver: &mut dyn WindowDriver,
        source: WindowId,
        command_id: &str,
    ) {
        if self.script_editor_host.is_none()
            || self
                .pending_script_launches
                .values()
                .any(|p| p.source == source)
        {
            driver.post_event(
                source,
                &Event::result_err(
                    command_id,
                    ErrorBody::new(
                        codes::SERVICE_ERROR,
                        "Script Editor unavailable or still opening",
                    ),
                ),
            );
            return;
        }
        let intent = ruviform_ui::ipc::Intent::new(
            command_id,
            "syn.script-editor.visual",
            json!({"action":"open","name":"Untitled.luau","language":"luau","text":"","cursor":0}),
        );
        for re in self.rt.dispatch_window_intent(source, intent) {
            match re.event {
                Event::Result {
                    ok: true, ref data, ..
                } => {
                    let instance = data
                        .as_ref()
                        .and_then(|d| d["view_id"].as_str())
                        .and_then(|v| v.strip_prefix("view-"))
                        .and_then(|s| s.parse().ok())
                        .and_then(ViewInstanceId::new);
                    if let Some(id) = instance {
                        self.pending_script_launches.insert(
                            id,
                            ScriptLaunch {
                                source,
                                command_id: command_id.to_owned(),
                            },
                        );
                    } else {
                        driver.post_event(
                            source,
                            &Event::result_err(
                                command_id,
                                ErrorBody::new(
                                    codes::SERVICE_ERROR,
                                    "Script Editor authority did not return a view identity",
                                ),
                            ),
                        );
                    }
                }
                _ => self.post_routed(&re, driver),
            }
        }
    }

    fn finish_script_launch(
        &mut self,
        driver: &mut dyn WindowDriver,
        id: ViewInstanceId,
        outcome: Result<WindowId, UiError>,
    ) {
        let Some(launch) = self.pending_script_launches.remove(&id) else {
            return;
        };
        let failed = outcome.is_err();
        let event = match outcome {
            Ok(window) => Event::result_ok(
                launch.command_id,
                json!({
                    "status":"applied", "view_id": format!("view-{}", id.get()), "window_id": window.to_string()
                }),
            ),
            Err(e) => Event::result_err(
                launch.command_id,
                ErrorBody::new(codes::SERVICE_ERROR, e.to_string()),
            ),
        };
        if self.is_ready(launch.source) {
            driver.post_event(launch.source, &event);
        }
        if failed {
            self.teardown_seq += 1;
            let close_id = format!("shell-script-launch-abort-{}", self.teardown_seq);
            let close = ruviform_ui::ipc::Intent::new(
                close_id,
                "syn.script-editor.visual",
                json!({"action":"close","view_id":format!("view-{}", id.get())}),
            );
            self.track_view_op(&close);
            for re in self.rt.dispatch_window_intent(launch.source, close) {
                self.observe_result(&re);
                if matches!(&re.event, Event::Result { ok: false, .. }) {
                    tracing::warn!("failed to discard an unopened Script Editor draft");
                }
            }
        }
    }

    /// Runs a `project` Button action as its service op and answers the
    /// command with the op's own `Result` (ok or failed) on `window`, so
    /// the pressing Button resolves its receipt. Project actions are not
    /// control gestures, so no `syn.control.receipt` exists for them.
    fn dispatch_project_action(
        &mut self,
        window: WindowId,
        command_id: &str,
        action: &str,
        driver: &mut dyn WindowDriver,
    ) {
        let Some(op) = project_action_op(action) else {
            Self::reject_view_command(
                driver,
                window,
                command_id.to_string(),
                format!("unknown project action {action}"),
            );
            return;
        };
        let intent = ruviform_ui::ipc::Intent::new(command_id, op, json!({}));
        for re in self.rt.dispatch_window_intent(window, intent) {
            self.observe_result(&re);
            self.post_routed(&re, driver);
        }
    }

    /// Answers a view-local action. The Tabs strip moves its display
    /// optimistically and settles on this receipt, so an accepted
    /// `tab-select` keeps the tab and a refused one restores the
    /// previous. The Arrangement table's `select` action is different:
    /// it mutates the view's `ObjectSelections`/inspector focus —
    /// view-local workspace state reached through `syn.view.select`,
    /// whose `Result` settles the row selection the same way (an
    /// out-of-range or detached view restores the previous row).
    fn answer_view_state_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &crate::binding::ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        let action = match &cmd.intent {
            CommandIntent::Action { action, .. } => action.as_str(),
            _ => unreachable!("view-state branch only sees Action intents"),
        };
        if action == TAB_SELECT_ACTION {
            if matches!(&cmd.intent, CommandIntent::Action { control_id, .. } if control_id == "library.tabs")
            {
                self.answer_library_tab_selection(window, view, cmd, driver);
                return;
            }
            #[cfg(feature = "native")]
            if view == crate::screens::main_view_id()
                && let Some(index) = cmd
                    .action_params
                    .as_ref()
                    .and_then(|p| p["index"].as_u64())
                    .and_then(|i| usize::try_from(i).ok())
            {
                self.dock_port.remember_main_tab(window, index);
            }
            driver.post_event(window, &Event::result_ok(&cmd.command_id, json!({})));
            return;
        }
        if action == TABLE_SELECT_ACTION {
            self.dispatch_view_select(
                window,
                view,
                &cmd.command_id,
                cmd.action_params.as_ref(),
                driver,
            );
            return;
        }
        if let Some(action) = action.strip_prefix(PPQN_ACTION_PREFIX) {
            self.dispatch_ppqn_action(
                window,
                view,
                &cmd.command_id,
                action,
                cmd.action_params.as_ref(),
                driver,
            );
            return;
        }
        Self::reject_view_command(
            driver,
            window,
            cmd.command_id.clone(),
            format!("unknown view action {action}"),
        );
    }

    /// Library pages are host-local and have no later domain mutation to
    /// reconcile. A bare OK would leave their selection undo pending.
    /// Only acknowledge the exact current attached Library page contract.
    fn answer_library_tab_selection(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        let index = cmd.action_params.as_ref().and_then(|params| {
            let fields = params.as_object()?;
            if fields.len() != 1 {
                return None;
            }
            usize::try_from(fields.get("index")?.as_u64()?).ok()
        });
        let current_owner = self.is_ready(window)
            && self.view_window(view) == Some(window)
            && self.view_generation.contains_key(view)
            && cmd.origin_view.as_deref() == Some(view);
        let valid = current_owner
            && self.library_tab_mount_current(window, view)
            && index.is_some_and(|index| {
                self.library_view_spec(view, driver)
                    .is_some_and(|spec| library_has_tab(&spec, index))
            });
        if valid {
            driver.post_event(
                window,
                &Event::result_ok(&cmd.command_id, json!({"status":"applied"})),
            );
        } else {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "Library tab requires the current mounted page and valid index".into(),
            );
        }
    }

    fn library_tab_mount_current(&self, window: WindowId, view: &str) -> bool {
        #[cfg(any(feature = "native", test))]
        if let Some(deliveries) = &self.library_delivery {
            // Composite bodies have already passed their exact current
            // projection verification in route_composite_dock.
            #[cfg(feature = "native")]
            if self.dock_port.has_projection(window) {
                return true;
            }
            let instance = view
                .strip_prefix("view-")
                .and_then(|raw| raw.parse().ok())
                .and_then(ViewInstanceId::new);
            return instance
                .and_then(|instance| deliveries.active.get(&(window, instance)))
                .is_some_and(|binding| {
                    self.view_generation.get(view) == Some(&binding.stamp.owner_generation)
                });
        }
        // Fake/headless shell still uses its ordinary ready/attached
        // owner-generation contract, checked by the caller.
        let _ = (self, window, view);
        true
    }

    /// Routes a `ppqn.*` view-state action to `syn.project.ppqn` —
    /// the TIM-01 widget path (synvelis#125): the Project tab's
    /// recommended-value Buttons carry `params {new_ppqn, policy,
    /// rounding?}` verbatim, Confirm/Cancel carry none. `view_id` and
    /// `action` are filled in shell-side so a widget spec can never
    /// claim a foreign view or a different action, and the op's
    /// `Result` settles the command on the arriving channel exactly
    /// like `syn.view.select` — the pressing Button's optimistic
    /// receipt resolves on the op's own verdict.
    fn dispatch_ppqn_action(
        &mut self,
        window: WindowId,
        view: &str,
        command_id: &str,
        action: &str,
        params: Option<&Value>,
        driver: &mut dyn WindowDriver,
    ) {
        let mut params = match params.cloned() {
            None => json!({}),
            Some(p) if p.is_object() => p,
            Some(_) => {
                Self::reject_view_command(
                    driver,
                    window,
                    command_id.to_string(),
                    "ppqn action params must be an object".to_string(),
                );
                return;
            }
        };
        params["view_id"] = json!(view);
        params["action"] = json!(action);
        let intent = ruviform_ui::ipc::Intent::new(command_id, "syn.project.ppqn", params);
        for re in self.rt.dispatch_window_intent(window, intent) {
            self.observe_result(&re);
            self.post_routed(&re, driver);
        }
    }

    /// Routes an `autx.*` surface action to `syn.autx.action` — the
    /// op decodes the `(target, action, params)` triple through
    /// `decode_automation_command`, applies view-local mutations or
    /// lowers request actions, and its `Result` settles the command
    /// on the arriving channel exactly like `syn.view.select`.
    /// Ownership and origin checks already ran in `on_view_command`;
    /// the op re-validates the view's automation kind itself.
    fn dispatch_surface_action(
        &mut self,
        window: WindowId,
        view: &str,
        op: &str,
        cmd: &crate::binding::ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        let (target, action) = match &cmd.intent {
            CommandIntent::Action { target, action, .. } => (target.clone(), action.clone()),
            _ => unreachable!("surface action branch only sees Action intents"),
        };
        let intent = ruviform_ui::ipc::Intent::new(
            cmd.command_id.clone(),
            op,
            json!({
                "view_id": view,
                "target": target,
                "action": action,
                "params": cmd.action_params.clone().unwrap_or_else(|| json!({})),
            }),
        );
        for re in self.rt.dispatch_window_intent(window, intent) {
            self.observe_result(&re);
            self.post_routed(&re, driver);
        }
        if op == crate::library_connection_editor::OP {
            self.library_dirty = true;
        }
    }

    /// Delivers the current mounted VCS History action through the sealed App.
    fn dispatch_vcs_mounted_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        use crate::vcs_mounted_screen::{Delivery, OP, decode};
        let CommandIntent::Action {
            target,
            control_id,
            action,
            ..
        } = &cmd.intent
        else {
            return;
        };
        let delivery = (cmd.origin_view.as_deref() == Some(view)
            && cmd.expect_receipt
            && self.is_ready(window)
            && self.view_window(view) == Some(window))
        .then(|| self.view_generation.get(view).copied())
        .flatten()
        .zip(decode(
            target,
            control_id,
            action,
            cmd.action_params.as_ref(),
        ))
        .map(|(generation, command)| Delivery {
            window,
            generation,
            view: view.to_owned(),
            command,
        });
        let Some(delivery) = delivery.filter(|_| self.vcs_mounted_inbox.borrow().is_none()) else {
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "VCS History requires the current mounted view.".into(),
            );
            return;
        };
        self.vcs_mounted_inbox.replace(Some(delivery));
        let intent = ruviform_ui::ipc::Intent::new(cmd.command_id.clone(), OP, json!({}));
        for result in self.rt.dispatch_window_intent(window, intent) {
            self.post_routed(&result, driver);
        }
        self.vcs_mounted_inbox.replace(None);
    }

    /// Routes a `synvelis.library` surface action to
    /// `syn.library.action` — the op decodes the remaining params
    /// verbatim into the sealed `LibraryAction` enum
    /// (`deny_unknown_fields`), and its `Result` settles the command on
    /// the arriving channel exactly like `syn.autx.action`. The entries
    /// table's `select` arrives with only `params.row`, so it is
    /// resolved against the live `syn.library.view` projection's
    /// `locator` column into the `entry.select` the op expects — a
    /// failed resolution rejects the command rather than guessing a
    /// row. A dispatched action may move the sealed library model
    /// either way (a failed action still lands in the typed
    /// `state.fault` the spec projects), so the library-dirty mark is
    /// set for the spec refresh unconditionally.
    fn dispatch_library_action(
        &mut self,
        window: WindowId,
        view: &str,
        cmd: &crate::binding::ViewCommand,
        driver: &mut dyn WindowDriver,
    ) {
        let (target, action) = match &cmd.intent {
            CommandIntent::Action { target, action, .. } => (target, action.clone()),
            _ => unreachable!("library branch only sees Action intents"),
        };
        let mut params = match cmd.action_params.clone() {
            None => json!({}),
            Some(p) if p.is_object() => p,
            Some(_) => {
                Self::reject_view_command(
                    driver,
                    window,
                    cmd.command_id.clone(),
                    "library action params must be an object".to_string(),
                );
                return;
            }
        };
        if target == LIBRARY_TARGET && action == "window.open" {
            #[cfg(feature = "native")]
            if self.runtime_mounts.is_some()
                && self
                    .library_view_spec(view, driver)
                    .is_some_and(|spec| contains_library_button(&spec, target, &action, &params))
            {
                self.dispatch_window_action(
                    window,
                    ruviform_ui::ipc::Intent::new(
                        &cmd.command_id,
                        "syn.library.visual",
                        json!({"action":"open"}),
                    ),
                    driver,
                );
                return;
            }
            Self::reject_view_command(
                driver,
                window,
                cmd.command_id.clone(),
                "no mounted library window can open this view".into(),
            );
            return;
        }
        // A queued click comes from a particular visible provider and locator.
        // Re-read the live spec: two libraries may both list "HEAD:take.wav".
        // Strip this UI-only provenance before forwarding the existing typed op.
        if params.get("render_provider").is_some() {
            let current = self.library_view_spec(view, driver);
            if !current
                .as_ref()
                .is_some_and(|s| contains_library_button(s, target, &action, &params))
            {
                Self::reject_view_command(
                    driver,
                    window,
                    cmd.command_id.clone(),
                    "stale-library-connection".into(),
                );
                return;
            }
            if let Some(fields) = params.as_object_mut() {
                fields.remove("render_provider");
            }
        }
        let action = if action == TABLE_SELECT_ACTION {
            let Some(locator) = self.library_row_locator(view, target, params.get("row"), driver)
            else {
                Self::reject_view_command(
                    driver,
                    window,
                    cmd.command_id.clone(),
                    "stale-library-listing".to_string(),
                );
                return;
            };
            params = json!({ "locator": locator });
            "entry.select".to_string()
        } else {
            action
        };
        params["view_id"] = json!(view);
        params["action"] = json!(action);
        let intent =
            ruviform_ui::ipc::Intent::new(cmd.command_id.clone(), "syn.library.action", params);
        self.dispatch_window_action(window, intent, driver);
    }

    /// Resolves an entries-table `select` row to its `locator` cell by
    /// re-reading the view's live `syn.library.view` spec — the same
    /// projection the peer selected the row from, so the resolved
    /// locator is exactly the one the peer saw. `None` when the read
    /// fails, the row is out of bounds, or the `locator` cell is
    /// missing — the caller rejects the command rather than guessing.
    fn library_row_locator(
        &mut self,
        view: &str,
        target: &str,
        row: Option<&Value>,
        driver: &mut dyn WindowDriver,
    ) -> Option<String> {
        let row = row?.as_u64().and_then(|v| usize::try_from(v).ok())?;
        if !listing_target(target) {
            return None;
        }
        let spec = self.library_view_spec(view, driver)?;
        let mut stack = vec![&spec.root];
        while let Some(component) = stack.pop() {
            match component {
                ComponentSpec::Panel(panel) => stack.extend(panel.children.iter()),
                ComponentSpec::Split(split) => stack.extend(split.children.iter()),
                ComponentSpec::Tabs(tabs) => {
                    stack.extend(tabs.tabs.iter().map(|tab| tab.child.as_ref()));
                }
                ComponentSpec::Table(table) if table.key.0 == "library.entries" => {
                    if table.selection.as_ref()?.target != target {
                        return None;
                    }
                    let column = table.columns.iter().position(|c| c == "locator")?;
                    let cell = table.rows.get(row)?.get(column)?.as_ref()?;
                    return match cell {
                        CellValue::Text(locator) => Some(locator.clone()),
                        _ => None,
                    };
                }
                _ => {}
            }
        }
        None
    }

    /// Routes a table `select` action to `syn.view.select` — the op
    /// resolves `params.row` against the view's arrangement read
    /// model and writes the authoritative `ObjectSelections` +
    /// inspector focus. A missing/malformed `row` is refused here so
    /// the view's optimistic selection rolls back.
    fn dispatch_view_select(
        &mut self,
        window: WindowId,
        view: &str,
        command_id: &str,
        params: Option<&Value>,
        driver: &mut dyn WindowDriver,
    ) {
        let row = params
            .and_then(|p| p.get("row"))
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok());
        let Some(row) = row else {
            Self::reject_view_command(
                driver,
                window,
                command_id.to_string(),
                "select action requires params.row (u64)".to_string(),
            );
            return;
        };
        let intent = ruviform_ui::ipc::Intent::new(
            command_id,
            "syn.view.select",
            json!({ "view_id": view, "row": row }),
        );
        for re in self.rt.dispatch_window_intent(window, intent) {
            self.observe_result(&re);
            self.post_routed(&re, driver);
        }
    }

    /// Answers `id` with an `invalid_params` `Result` on `window` —
    /// every rejected view command gets a typed failure on the
    /// channel it arrived on, never a silent drop.
    fn reject_view_command(
        driver: &mut dyn WindowDriver,
        window: WindowId,
        id: String,
        message: String,
    ) {
        driver.post_event(
            window,
            &Event::result_err(id, ErrorBody::new(codes::INVALID_PARAMS, message)),
        );
    }

    /// Records `syn.view.*` intents so [`Self::observe_result`] can
    /// reconcile the view→window map on success. Only `attach`
    /// carries an owner: the declared `window_id` — the window the
    /// domain actually attaches the view to — resolved against the
    /// live tracked windows, never the channel the intent arrived
    /// on. A declared id no live window has (and every non-attach
    /// op) records `None`, so the view stays ownerless.
    fn track_view_op(&mut self, intent: &ruviform_ui::ipc::Intent) {
        let op = match intent.op.as_str() {
            "syn.view.attach" => ViewOp::Attach,
            "syn.view.detach" => ViewOp::Detach,
            "syn.view.close" => ViewOp::Close,
            "syn.script-editor.visual" | "syn.library.visual"
                if intent.params["action"] == "close" =>
            {
                ViewOp::Close
            }
            "syn.window.dock_commit" | "syn.window.dock_reattach" => ViewOp::DockCommit,
            "syn.window.dock_detach" => ViewOp::DockDetach,
            "syn.window.dock_abort" => ViewOp::DockAbort,
            _ => return,
        };
        let Some(view) = intent.params["view_id"].as_str() else {
            return;
        };
        let owner = match op {
            // The owner must be a *live* window the shell tracks —
            // a declared id no window has is kept as `None`.
            ViewOp::Attach => intent.params["window_id"].as_str().and_then(|declared| {
                self.windows
                    .keys()
                    .find(|w| w.to_string() == declared)
                    .copied()
            }),
            _ => None,
        };
        self.pending_view_ops
            .insert(intent.id.clone(), (op, view.to_string(), owner));
    }

    fn invalidate_library_delivery_epoch(&mut self, view: &str) {
        if let Some(instance) = view
            .strip_prefix("view-")
            .and_then(|id| id.parse().ok())
            .and_then(ViewInstanceId::new)
        {
            self.library_retry.retain(|(_, id), _| *id != instance);
            #[cfg(any(feature = "native", test))]
            if let Some(deliveries) = self.library_delivery.as_mut() {
                deliveries.invalidate_view(instance);
            }
        }
    }

    /// Applies a dispatch result to the `views` map before the event
    /// is forwarded — teardown bookkeeping only, never intercepting
    /// the result itself.
    fn observe_result(&mut self, re: &RoutedEvent) {
        let Event::Result { id, ok, data, .. } = &re.event else {
            return;
        };
        // Consume the tracking entry on *any* result — a failed op
        // must not leak it (and a later colliding id must not
        // reconcile against a stale entry).
        let Some((op, view, declared)) = self.pending_view_ops.remove(id) else {
            return;
        };
        if !*ok {
            return;
        }
        // Each successful attachment or teardown ends the previous
        // delivery epoch, including legacy detach (which keeps an owner).
        self.invalidate_library_delivery_epoch(&view);
        match op {
            // The declared window is the owner the domain attached
            // the view to — mirror it exactly. A declared `window_id`
            // that cannot name a live window leaves the view
            // ownerless — no channel may mint its commands or a
            // stale epoch.
            ViewOp::Attach => {
                // Learn dock-domain membership from the domain's own
                // answer — registry-adopted views (VCS History) are
                // invisible to the static metadata table.
                match data.as_ref().and_then(|d| d["dock_domain"].as_bool()) {
                    Some(true) => {
                        self.dock_domain.insert(view.clone());
                    }
                    _ => {
                        self.dock_domain.remove(&view);
                    }
                }
                if let Some(owner) = declared {
                    self.views.insert(view.clone(), owner);
                    let generation = data
                        .as_ref()
                        .and_then(|d| d["generation"].as_u64())
                        .map(|g| u32::try_from(g).unwrap_or(u32::MAX));
                    if let Some(g) = generation {
                        self.view_generation.insert(view, g);
                    } else {
                        // A generation-less attach establishes no
                        // epoch — drop any adopted one so commands
                        // fail closed at resolution.
                        self.view_generation.remove(&view);
                    }
                } else {
                    self.views.remove(&view);
                    self.view_generation.remove(&view);
                }
            }
            ViewOp::Detach => {
                // A dock-domain detach pools the view — it no longer
                // lives on any window, so the owner association must
                // go (a later `Destroyed` must not tear it down). A
                // legacy view keeps the old contract: the association
                // survives detach so `Destroyed` still tears it down.
                if self.dock_domain.contains(&view) {
                    self.views.remove(&view);
                    self.view_generation.remove(&view);
                }
            }
            ViewOp::Close | ViewOp::DockDetach => {
                self.views.remove(&view);
                self.view_generation.remove(&view);
                self.dock_domain.remove(&view);
            }
            ViewOp::DockCommit => {
                // `data.to` names the committed destination.
                self.mirror_dock_relocation(view, data.as_ref(), "to");
            }
            ViewOp::DockAbort => {
                // `data.owner` names the restored owner or the detached pool.
                self.mirror_dock_relocation(view, data.as_ref(), "owner");
            }
        }
    }

    fn mirror_dock_relocation(&mut self, view: String, data: Option<&Value>, owner_field: &str) {
        if let Some(owner) = data
            .and_then(|d| d[owner_field].as_str())
            .and_then(parse_window_id_str)
        {
            self.views.insert(view.clone(), owner);
        } else {
            self.views.remove(&view);
        }
        // A dock-pool receipt can carry a generation without an owner.
        // Mirror them independently, unlike initial attachment.
        let generation = data
            .and_then(|d| d["generation"].as_u64())
            .map(|g| u32::try_from(g).unwrap_or(u32::MAX));
        match generation {
            Some(g) => {
                self.view_generation.insert(view, g);
            }
            None => {
                self.view_generation.remove(&view);
            }
        }
    }

    fn retire_window_hosts(&mut self, window: WindowId) {
        #[cfg(feature = "native")]
        self.dock_port.retire(window);
        #[cfg(feature = "native")]
        if let Some(runtime) = self.runtime_mounts.as_ref() {
            runtime.retire_window(window);
        }
        #[cfg(any(feature = "native", test))]
        if let Some(deliveries) = self.library_delivery.as_mut() {
            deliveries.retire_window(window);
        }
        if let Some(host) = self.appearance_host.as_mut() {
            host.destroyed(window);
        }
        self.windows.remove(&window);
    }

    fn retire_window_script_editors(&mut self, window: WindowId, driver: &mut dyn WindowDriver) {
        let retired_mounts = self
            .script_editor_mounts
            .iter_mut()
            .filter_map(|(&id, mount)| {
                if mount.window == Some(window) {
                    mount.window = None;
                    Some(id)
                } else {
                    None
                }
            });
        let retired: std::collections::BTreeSet<_> = retired_mounts
            .chain(
                self.pending_script_launches
                    .iter()
                    .filter_map(|(&id, launch)| (launch.source == window).then_some(id)),
            )
            .collect();
        for id in retired {
            self.finish_script_launch(
                driver,
                id,
                Err(UiError::host(
                    "Script Editor window closed before attachment",
                )),
            );
        }
    }

    /// `Destroyed`: cancel the window's jobs, forward the lifecycle
    /// fact so the workspace applies the recorded
    /// `WindowCloseDisposition` (the app tears docked views down per
    /// disposition — `DetachViews` pools them UI-side, `ReleaseViews`
    /// closes them), replay `syn.view.close` only for *legacy*
    /// (non-dock) views the shell recorded on the window, drop
    /// bookkeeping, and exit the loop when no window remains
    /// (app-exit is consumer policy).
    fn on_destroyed(&mut self, window: WindowId, driver: &mut dyn WindowDriver) {
        #[cfg(feature = "native")]
        self.grant_review.retire(window);
        self.retire_window_hosts(window);
        self.retire_window_script_editors(window, driver);
        let cancelled = self.rt.cancel_window_jobs(window);
        if cancelled > 0 {
            tracing::info!(window = %window, cancelled, "cancelled window jobs");
        }
        self.window_titles.remove(&window);

        // A saga destination dying before commit aborts the pending
        // move — the source view keeps ownership and UI binding. The
        // abort result restores `views`/`view_generation` to the
        // source owner, so the orphan scan below no longer sees the
        // view on the dead window.
        if let Some(saga) = self.saga_windows.remove(&window) {
            self.dispatch_dock_abort(&saga.view_id, "destination window destroyed", driver);
            #[cfg(feature = "native")]
            if let Some(transfer) = saga.runtime_mount {
                self.abort_runtime_transfer(&transfer, driver);
            }
        }

        // Forward `destroyed` — the workspace removes the window with
        // its disposition; the app applies the per-view UI teardown
        // inside the op. The result names the docked views it held.
        let mut dock_views: Vec<String> = Vec::new();
        let mut lifecycle_failed = false;
        self.teardown_seq += 1;
        let id = format!("shell-lifecycle-{}", self.teardown_seq);
        for event in self.rt.dispatch_op(
            id,
            "syn.window.lifecycle",
            json!({ "window_id": window.to_string(), "event": "destroyed" }),
        ) {
            if let Event::Result { ok, data, .. } = &event {
                if *ok {
                    if let Some(views) = data.as_ref().and_then(|d| d["views"].as_array()) {
                        dock_views = views
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect();
                    }
                } else {
                    lifecycle_failed = true;
                }
            }
            self.post_unrouted(&event, driver);
        }

        // Views the dead window held: dock-domain views were already
        // torn down app-side per disposition — drop shell bookkeeping
        // only. On a lifecycle failure fall back to the safe default
        // (`DetachViews`): dock-domain views get a `syn.view.detach`
        // replay (pool, nothing lost) instead of a blind close.
        let mut orphans: Vec<String> = self
            .views
            .iter()
            .filter(|(_, w)| **w == window)
            .map(|(v, _)| v.clone())
            .collect();
        for view in orphans.drain(..) {
            // Dock-domain membership is learned from attach results —
            // it covers registry-adopted views the static metadata
            // table cannot see, and stays true even when the lifecycle
            // op failed (the safe default for a known dock view is
            // pool-detach, never the legacy close replay).
            let docked = dock_views.iter().any(|v| v == &view) || self.dock_domain.contains(&view);
            if docked {
                self.views.remove(&view);
                self.view_generation.remove(&view);
                if lifecycle_failed {
                    // Fail-safe pool — never lose a dock view to a
                    // teardown path that could not read the
                    // disposition.
                    self.teardown_seq += 1;
                    let id = format!("shell-teardown-{}", self.teardown_seq);
                    for event in self.rt.dispatch_op(
                        id,
                        "syn.view.detach",
                        json!({ "view_id": view, "reason": "unmount" }),
                    ) {
                        self.post_unrouted(&event, driver);
                    }
                }
            } else {
                // Legacy view — the contractual close replay.
                self.teardown_seq += 1;
                let id = format!("shell-teardown-{}", self.teardown_seq);
                for event in self
                    .rt
                    .dispatch_op(id, "syn.view.close", json!({ "view_id": view }))
                {
                    // Teardown acks are unrouted — broadcast to whatever
                    // windows remain (a `syn.view.close` result also
                    // pumps the outbox, drained by `handle` next).
                    self.post_unrouted(&event, driver);
                }
                self.views.remove(&view);
                self.view_generation.remove(&view);
            }
        }
        if driver.windows().is_empty() {
            driver.exit();
        }
    }

    /// Delivers a routed event: `Some(window)` to that window, `None`
    /// broadcast to every tracked window (the consumer's unrouted
    /// sink policy — `post_event` buffers not-yet-ready windows).
    fn post_routed(&mut self, re: &RoutedEvent, driver: &mut dyn WindowDriver) {
        match re.window {
            Some(window) => driver.post_event(window, &re.event),
            None => self.post_unrouted(&re.event, driver),
        }
    }

    /// Broadcasts one event to every tracked window.
    fn post_unrouted(&mut self, event: &Event, driver: &mut dyn WindowDriver) {
        for window in self.windows.keys() {
            driver.post_event(*window, event);
        }
    }

    /// Drains the shared notify outbox — receipts, projections, viz
    /// frames, view state — broadcast to every window; each view's
    /// `ViewBinding` demuxes by `view_id`.
    fn drain_outbox(&mut self, driver: &mut dyn WindowDriver) {
        let mut pending = Vec::new();
        {
            let mut queue = self.outbox.borrow_mut();
            while let Some(event) = queue.pop_front() {
                pending.push(event);
            }
        }
        for event in &pending {
            // Mounted views (RF387 `ViewHost`) consume `Result`/
            // `Notify` correlated by `command_id`/`control_id`, not
            // `syn.control.*` notifies — translate those channels
            // alongside the broadcast, to the view's window when the
            // association is known.
            if let Some((view, translated)) = notify_to_view_event(event) {
                match self.views.get(&view) {
                    Some(w) => {
                        #[cfg(feature = "native")]
                        let translated = if view == crate::screens::main_view_id()
                            || view == crate::screens::secondary_view_id()
                        {
                            self.dock_port.translate_projection(*w, &view, &translated)
                        } else {
                            Some(translated)
                        };
                        #[cfg(not(feature = "native"))]
                        let translated = Some(translated);
                        if let Some(translated) = translated {
                            driver.post_event(*w, &translated);
                        }
                    }
                    None => self.post_unrouted(&translated, driver),
                }
            }
            self.post_unrouted(event, driver);
        }
    }
}

fn surface_action_op(target: &str) -> Option<&'static str> {
    if crate::automation::is_autx_target(target) {
        Some("syn.autx.action")
    } else if is_script_editor_target(target) {
        Some("syn.script-editor.action")
    } else if target == crate::library_connection_form::TARGET {
        Some(crate::library_connection_editor::OP)
    } else {
        None
    }
}

// Match the actual button on this view, not its position or display label.
// No copying of the view model's selection/pin state into the shell.
fn contains_library_button(spec: &ViewSpec, target: &str, action: &str, params: &Value) -> bool {
    let mut pending = vec![&spec.root];
    while let Some(node) = pending.pop() {
        match node {
            ComponentSpec::Panel(p) => pending.extend(p.children.iter()),
            ComponentSpec::Split(s) => pending.extend(s.children.iter()),
            ComponentSpec::Tabs(t) => pending.extend(t.tabs.iter().map(|tab| tab.child.as_ref())),
            ComponentSpec::Button(b)
                if b.target == target
                    && b.action == action
                    && b.params.as_ref() == Some(params) =>
            {
                return true;
            }
            _ => (),
        }
    }
    false
}

fn library_has_tab(spec: &ViewSpec, index: usize) -> bool {
    let ComponentSpec::Panel(root) = &spec.root else {
        return false;
    };
    root.key.0 == "library"
        && root.children.iter().any(|child| {
            matches!(child, ComponentSpec::Tabs(tabs)
                if tabs.key.0 == "library.tabs"
                    && tabs.selection.as_ref().is_some_and(|sel| sel.target == VIEW_STATE_TARGET)
                    && index < tabs.tabs.len())
        })
}

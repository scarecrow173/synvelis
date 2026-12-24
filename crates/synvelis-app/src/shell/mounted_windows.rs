//! One native mount catalog shared by the production and externally
//! driven loops. The workspace/session owns logical view ownership;
//! this catalog records only which driver windows actually have a
//! product projection and where to read its current spec.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::driver::{WindowDriver, WindowSpec};
use ruviform_ui::ipc::{ErrorBody, Event, Intent, codes};
use ruviform_ui::view::{
    A11ySpec, ComponentSpec, ComponentVisualState, LabelSpec, PanelSpec, ViewHost, ViewSpec,
};
use ruviform_ui::window::{CloseDecision, WindowId};
use ruviform_ui::{LogicalPosition, LogicalSize, UiError};
use serde_json::json;

use super::NativeShell;
use crate::automation::AutomationScreenPublish;
use crate::library_delivery::Reservation;
use crate::screens::{MainScreenState, MountSpec, PendingMount, VcsScreenState, mount_screen_view};
use crate::ui_ops::WindowRequest;

#[derive(Clone)]
pub(super) struct MountedWindows {
    pub(super) mounts: Rc<RefCell<Vec<PendingMount>>>,
    state: Rc<RefCell<MainScreenState>>,
    vcs: Rc<RefCell<BTreeMap<ViewInstanceId, VcsScreenState>>>,
    autx: Rc<RefCell<BTreeMap<ViewInstanceId, AutomationScreenPublish>>>,
}

impl MountedWindows {
    pub(super) fn new(
        mounts: Rc<RefCell<Vec<PendingMount>>>,
        state: Rc<RefCell<MainScreenState>>,
        vcs: Rc<RefCell<BTreeMap<ViewInstanceId, VcsScreenState>>>,
        autx: Rc<RefCell<BTreeMap<ViewInstanceId, AutomationScreenPublish>>>,
    ) -> Self {
        Self {
            mounts,
            state,
            vcs,
            autx,
        }
    }

    pub(super) fn source(&self, view: &str, window: WindowId) -> Option<PendingMount> {
        self.mounts
            .borrow()
            .iter()
            .find(|m| m.view_id == view && m.window == window && m.attached)
            .cloned()
    }

    pub(super) fn spec(&self, mount: &PendingMount) -> Option<ViewSpec> {
        mount.spec(
            &self.state.borrow(),
            &self.vcs.borrow(),
            &self.autx.borrow(),
        )
    }

    pub(super) fn has_other_mount(&self, view: &str, window: WindowId) -> bool {
        self.mounts
            .borrow()
            .iter()
            .any(|m| m.window == window && m.attached && m.view_id != view)
    }

    pub(super) fn commit_move(&self, mut mount: PendingMount) {
        let mut mounts = self.mounts.borrow_mut();
        mounts.retain(|old| old.view_id != mount.view_id);
        mount.attached = true;
        mounts.push(mount);
    }

    pub(super) fn retire_window(&self, window: WindowId) {
        self.mounts.borrow_mut().retain(|m| m.window != window);
    }
}

/// A reserved content window, before the app's dock transaction commits.
/// The source mount remains authoritative until successful commit.
pub(super) struct MountedTransfer {
    pub(super) source: WindowId,
    pub(super) mount: PendingMount,
    pub(super) source_cleared: bool,
    pub(super) old_library_pin: Option<Reservation>,
    pub(super) new_library_pin: Option<Reservation>,
}

pub(super) fn vacated_spec() -> ViewSpec {
    ViewSpec {
        root: ComponentSpec::Panel(PanelSpec {
            key: "workspace.vacated.root".into(),
            title: None,
            children: vec![ComponentSpec::Label(LabelSpec {
                key: "workspace.vacated".into(),
                text: "View moved".into(),
                visual: ComponentVisualState::default(),
                a11y: A11ySpec::default(),
            })],
            visual: ComponentVisualState::default(),
            a11y: A11ySpec::default(),
        }),
    }
}

impl NativeShell {
    /// Connect actual native window composition to the same mount records
    /// the normal and external-test event loops refresh. Direct headless
    /// model-only shells may omit this installation.
    pub fn install_runtime_mounts(
        &mut self,
        mounts: Rc<RefCell<Vec<PendingMount>>>,
        state: Rc<RefCell<MainScreenState>>,
        vcs: Rc<RefCell<BTreeMap<ViewInstanceId, VcsScreenState>>>,
        autx: Rc<RefCell<BTreeMap<ViewInstanceId, AutomationScreenPublish>>>,
    ) {
        self.runtime_mounts = Some(MountedWindows::new(mounts, state, vcs, autx));
    }

    fn fresh_mount_spec(
        &mut self,
        runtime: &MountedWindows,
        mount: &mut PendingMount,
        driver: &mut dyn WindowDriver,
    ) -> Result<ViewSpec, UiError> {
        let spec = match &mut mount.spec_kind {
            MountSpec::Library(_, applied) => {
                let fresh = self.library_view_spec(&mount.view_id, driver);
                if let Some(spec) = &fresh {
                    **applied = spec.clone();
                }
                fresh
            }
            _ => runtime.spec(mount),
        };
        spec.ok_or_else(|| UiError::Internal {
            message: format!("no live product projection for {}", mount.view_id),
        })
    }

    /// Reuse the product's installed content-window/appearance adapter
    /// (also used by script editors). The driver-neutral mounted path
    /// serves hosts with no custom appearance adapter, including GPUI
    /// simulation. No fixture window is substituted in either path.
    pub(super) fn create_product_mount_window(
        &mut self,
        driver: &mut dyn WindowDriver,
        spec: &WindowSpec,
        host: ViewHost,
    ) -> Result<WindowId, UiError> {
        if let Some(adapter) = self.script_editor_host.as_mut() {
            if !adapter.can_mount() {
                return Err(UiError::Internal {
                    message: "product window appearance change pending".into(),
                });
            }
            adapter.mount(driver, spec, host)
        } else {
            driver.create_mounted_window(spec, host)
        }
    }

    /// Update through the same product adapter which created the content
    /// window. Native and external-test compositions install the same
    /// GPUI adapter; a neutral mounted driver serves simulated hosts.
    fn update_product_mount_window(
        &mut self,
        driver: &mut dyn WindowDriver,
        window: WindowId,
        spec: ViewSpec,
    ) -> Result<(), UiError> {
        if let Some(adapter) = self.script_editor_host.as_mut() {
            adapter.update(window, spec)
        } else {
            driver.update_mounted_window(window, spec)
        }
    }

    pub(super) fn reserve_runtime_transfer(
        &mut self,
        request: &WindowRequest,
        driver: &mut dyn WindowDriver,
    ) -> Result<(WindowId, MountedTransfer), UiError> {
        let runtime = self.runtime_mounts.clone().expect("runtime installed");
        let source = self
            .view_window(&request.view_id)
            .ok_or_else(|| UiError::Internal {
                message: "dock source has no live window".into(),
            })?;
        let mut mount =
            runtime
                .source(&request.view_id, source)
                .ok_or_else(|| UiError::Internal {
                    message: "dock source has no mounted product projection".into(),
                })?;
        let instance = request
            .view_id
            .strip_prefix("view-")
            .and_then(|n| n.parse::<u64>().ok())
            .and_then(ViewInstanceId::new)
            .ok_or_else(|| UiError::Internal {
                message: "invalid dock view identity".into(),
            })?;
        let is_library = matches!(mount.spec_kind, MountSpec::Library(..));
        let old_library_pin = if is_library {
            self.library_delivery.as_ref().and_then(|d| {
                d.active
                    .get(&(source, instance))
                    .map(|binding| Reservation {
                        window: source,
                        view: instance,
                        attach_epoch: binding.stamp.attach_epoch,
                        host_generation: binding.stamp.host_generation,
                    })
            })
        } else {
            None
        };
        if is_library && self.library_delivery.is_some() && old_library_pin.is_none() {
            return Err(UiError::Internal {
                message: "dock source has no live library mount pin".into(),
            });
        }
        let spec = self.fresh_mount_spec(&runtime, &mut mount, driver)?;
        let host = mount_screen_view(&self.attach_epochs, instance, spec, "dock destination")?;
        let epoch = host.attach_epoch();
        let generation = host.generation();
        let window = self.create_product_mount_window(driver, &request.spec, host)?;
        mount.window = window;
        mount.targets.clone_from(&request.targets);
        mount.attached = false;
        let new_library_pin = is_library.then_some(Reservation {
            window,
            view: instance,
            attach_epoch: epoch,
            host_generation: generation,
        });
        Ok((
            window,
            MountedTransfer {
                source,
                mount,
                source_cleared: false,
                old_library_pin,
                new_library_pin,
            },
        ))
    }

    /// Before the model transaction begins, retire the source's stale
    /// visual only when it is the last mounted view there. A rejected
    /// update aborts the move; the driver retains the previous spec.
    pub(super) fn clear_runtime_transfer_source(
        &mut self,
        destination: WindowId,
        driver: &mut dyn WindowDriver,
    ) -> Result<(), UiError> {
        let Some(transfer) = self
            .saga_windows
            .get(&destination)
            .and_then(|saga| saga.runtime_mount.as_ref())
        else {
            return Ok(());
        };
        let runtime = self.runtime_mounts.as_ref().expect("runtime installed");
        if !runtime.has_other_mount(&transfer.mount.view_id, transfer.source) {
            let source = transfer.source;
            self.update_product_mount_window(driver, source, vacated_spec())?;
            self.saga_windows
                .get_mut(&destination)
                .and_then(|saga| saga.runtime_mount.as_mut())
                .expect("reserved mounted transfer")
                .source_cleared = true;
        }
        Ok(())
    }

    pub(super) fn commit_runtime_transfer(
        &mut self,
        transfer: MountedTransfer,
        driver: &mut dyn WindowDriver,
    ) {
        let runtime = self.runtime_mounts.clone().expect("runtime installed");
        let mut mount = transfer.mount;
        if let Some(pin) = transfer.new_library_pin {
            if let Some(generation) = self.view_generation.get(&mount.view_id).copied()
                && let Some(deliveries) = self.library_delivery.as_mut()
            {
                deliveries.reserve_runtime(pin);
                deliveries.activate((pin.window, pin.view), generation);
            }
            // Acknowledged initial refresh uses the new pin; never let
            // a delayed source completion advance this mount.
            self.library_dirty = true;
        } else {
            // The destination was created with a real spec, not a
            // fixture. Refresh again in case the model changed while
            // the new OS window was reaching Ready.
            match self.fresh_mount_spec(&runtime, &mut mount, driver) {
                Ok(spec) => {
                    if let Err(error) = self.update_product_mount_window(driver, mount.window, spec)
                    {
                        tracing::warn!(%error, view = %mount.view_id, "dock destination refresh failed");
                    }
                }
                Err(error) => tracing::warn!(%error, "dock destination projection unavailable"),
            }
        }
        runtime.commit_move(mount);
    }

    /// The model abort restored the source ownership before we restore
    /// its old product projection. A failed destination never acquires a
    /// live mount record.
    pub(super) fn abort_runtime_transfer(
        &mut self,
        transfer: &MountedTransfer,
        driver: &mut dyn WindowDriver,
    ) {
        if !transfer.source_cleared && transfer.old_library_pin.is_none() {
            return;
        }
        let runtime = self.runtime_mounts.clone().expect("runtime installed");
        let Some(mut source) = runtime.source(&transfer.mount.view_id, transfer.source) else {
            return;
        };
        if self.view_window(&source.view_id) != Some(source.window) {
            return;
        }
        if let Some(pin) = transfer.old_library_pin
            && let Some(deliveries) = self.library_delivery.as_mut()
            && let Some(generation) = self.view_generation.get(&source.view_id).copied()
        {
            let key = (pin.window, pin.view);
            if transfer.source_cleared
                || deliveries
                    .active
                    .get(&key)
                    .is_none_or(|binding| binding.stamp.owner_generation != generation)
            {
                deliveries.reserve_runtime(pin);
                deliveries.activate(key, generation);
                self.library_dirty = true;
            }
            return;
        }
        match self.fresh_mount_spec(&runtime, &mut source, driver) {
            Ok(spec) => {
                if let Err(error) = self.update_product_mount_window(driver, source.window, spec) {
                    tracing::warn!(%error, "dock source projection restore failed");
                }
            }
            Err(error) => tracing::warn!(%error, "dock source projection unavailable"),
        }
    }
}

impl NativeShell {
    /// A product Library launch creates a distinct logical view, native
    /// mounted window, and acknowledged delivery reservation. Report one
    /// result to the originating channel only after the backend accepts
    /// the content-bearing window; retire a detached view on failure.
    pub(super) fn open_runtime_library(
        &mut self,
        origin: WindowId,
        intent: Intent,
        driver: &mut dyn WindowDriver,
    ) {
        let mut created = None;
        let mut failure = None;
        for event in self.rt.dispatch_op(&intent.id, &intent.op, intent.params) {
            match event {
                Event::Result {
                    ok: true,
                    data: Some(data),
                    ..
                } => created = data["view_id"].as_str().map(str::to_owned),
                Event::Result {
                    ok: false, error, ..
                } => failure = error,
                other => self.post_unrouted(&other, driver),
            }
        }
        let Some(view_id) = created else {
            driver.post_event(
                origin,
                &Event::result_err(
                    &intent.id,
                    failure.unwrap_or_else(|| {
                        ErrorBody::new(codes::UNAVAILABLE, "library open produced no view")
                    }),
                ),
            );
            return;
        };
        match self.mount_new_library(&view_id, driver) {
            Ok(window) => {
                driver.post_event(
                    origin,
                    &Event::result_ok(
                        &intent.id,
                        json!({"view_id":view_id,"window_id":window.to_string(),"opened":true}),
                    ),
                );
            }
            Err(error) => {
                self.teardown_seq += 1;
                for event in self.rt.dispatch_op(
                    format!("shell-library-open-rollback-{}", self.teardown_seq),
                    "syn.library.visual",
                    json!({"action":"close","view_id":view_id}),
                ) {
                    match event {
                        Event::Result {
                            ok: false, error, ..
                        } => {
                            tracing::warn!(?error, "library open rollback failed");
                        }
                        Event::Result { .. } => {}
                        other => self.post_unrouted(&other, driver),
                    }
                }
                driver.post_event(
                    origin,
                    &Event::result_err(
                        intent.id,
                        ErrorBody::new(codes::UNAVAILABLE, error.to_string()),
                    ),
                );
            }
        }
        self.library_dirty = true;
    }

    /// Explicit model close also retires the associated native mount. A
    /// last-window close is checked before closing the logical view;
    /// a veto retains its existing live mount and project access.
    pub(super) fn close_runtime_library(
        &mut self,
        origin: WindowId,
        intent: &Intent,
        driver: &mut dyn WindowDriver,
    ) -> bool {
        let Some(runtime) = self.runtime_mounts.clone() else {
            return false;
        };
        let Some(view_id) = intent.params["view_id"].as_str() else {
            return false;
        };
        let Some(window) = self.view_window(view_id) else {
            return false;
        };
        if runtime.source(view_id, window).is_none() {
            return false;
        }
        if matches!(self.close_decision(window, driver), CloseDecision::Veto) {
            Self::reject_view_command(
                driver,
                origin,
                intent.id.clone(),
                "project close guard vetoed closing the last Library window".into(),
            );
            return true;
        }
        self.track_view_op(intent);
        let mut closed = false;
        for re in self.rt.dispatch_window_intent(origin, intent.clone()) {
            if matches!(&re.event, Event::Result { ok: true, .. }) {
                closed = true;
            }
            self.observe_result(&re);
            self.post_routed(&re, driver);
        }
        if closed {
            runtime.mounts.borrow_mut().retain(|m| m.view_id != view_id);
            if !runtime.has_other_mount(view_id, window) {
                if let Err(error) = self.update_product_mount_window(driver, window, vacated_spec())
                {
                    tracing::warn!(%error, "closed library projection could not be cleared");
                }
                driver.request_close(window);
            }
        }
        true
    }

    fn mount_new_library(
        &mut self,
        view_id: &str,
        driver: &mut dyn WindowDriver,
    ) -> Result<WindowId, UiError> {
        let runtime = self.runtime_mounts.clone().expect("runtime installed");
        let instance = view_id
            .strip_prefix("view-")
            .and_then(|n| n.parse::<u64>().ok())
            .and_then(ViewInstanceId::new)
            .ok_or_else(|| UiError::Internal {
                message: "invalid library view identity".into(),
            })?;
        let spec = self
            .library_view_spec(view_id, driver)
            .ok_or_else(|| UiError::Internal {
                message: "no live library projection".into(),
            })?;
        let host = mount_screen_view(&self.attach_epochs, instance, spec.clone(), "asset library")?;
        let epoch = host.attach_epoch();
        let generation = host.generation();
        let window_spec = WindowSpec {
            title: "Synvelis — Asset Library".into(),
            logical_size: LogicalSize::new(1100, 720),
            position: Some(LogicalPosition::new(220, 220)),
            resizable: true,
        };
        let window = self.create_product_mount_window(driver, &window_spec, host)?;
        self.window_titles.insert(window, window_spec.title);
        if let Some(deliveries) = self.library_delivery.as_mut() {
            deliveries.reserve_runtime(Reservation {
                window,
                view: instance,
                attach_epoch: epoch,
                host_generation: generation,
            });
        }
        runtime.mounts.borrow_mut().push(PendingMount {
            window,
            view_id: view_id.to_owned(),
            targets: Vec::new(),
            spec_kind: MountSpec::Library(instance, Box::new(spec)),
            attached: false,
        });
        tracing::info!(window = %window, view_id, attach_epoch = ?epoch, "asset library window reserved");
        Ok(window)
    }
}

// A consumed failed commit has already restored the app's source
// binding; the shell still has the exception attach's destination.
#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ruviform_ui::{BackendReport, DriverEvent, WindowLifecycle, WindowSpec};
    use ruviform_ui_test::FakeDriver;

    use super::*;
    use crate::SynvelisApp;
    use crate::screens::{main_view_id, main_view_targets};

    #[test]
    fn consumed_commit_failure_reconciles_live_source_binding() {
        let app = SynvelisApp::new(BackendReport::available("gpui", "test".into()));
        let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
        let mut driver = FakeDriver::new();
        let source = shell.open_main(&mut driver).unwrap();
        driver.inject(DriverEvent::Windowed {
            window: source,
            event: WindowLifecycle::Ready,
        });
        driver.pump(&mut |event, driver| shell.handle(event, driver));
        let view = main_view_id();
        shell
            .attach_view(&mut driver, source, &view, &main_view_targets())
            .unwrap();
        let generation = shell.view_generation[&view];
        let orphan = driver.create_window(&WindowSpec::default()).unwrap();
        // The genuine app view is still attached to the source, and
        // there is no pending move. Recreate only the stale cache
        // left by the failed commit for this regression.
        shell.views.insert(view.clone(), orphan);
        shell.view_generation.insert(view.clone(), generation + 1);
        shell.dispatch_dock_abort(&view, "commit consumed pending move", &mut driver);
        assert_eq!(shell.view_window(&view), Some(source));
        assert_eq!(shell.view_generation[&view], generation);
    }
}

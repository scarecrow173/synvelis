//! Mounted ordinary product Dock composition. The fixture starts with
//! two registered logical views in one actual GPUI host, not a fake move.
use ruviform_ui::{
    BackendReport, DriverEvent, WindowDriver, WindowId, WindowLifecycle, WindowSpec,
    behavior::{CommandPhase, ControlInput, InputSource},
    ipc::Event,
    view::{ComponentKey, ComponentSnapshot},
};
use ruviform_ui_gpui::{GpuiGuiTest, ViewMountPin};
use std::{cell::RefCell, rc::Rc, time::Duration};
use synvelis_app::{
    MainScreenState, MountSpec, NativeShell, PendingMount, SynvelisApp, main_view_id,
    main_view_targets, mount_main_view, secondary_view_id, secondary_view_targets,
};

#[path = "composite/drag.rs"]
mod drag;

struct Product {
    shell: NativeShell,
    mounts: Rc<RefCell<Vec<PendingMount>>>,
}

impl Product {
    fn event(&mut self, event: DriverEvent, driver: &mut dyn WindowDriver) {
        let ready = match &event {
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Ready,
            } => Some(*window),
            _ => None,
        };
        self.shell.handle(event, driver);
        let mut mounts = self.mounts.borrow_mut();
        for mount in mounts
            .iter_mut()
            .filter(|m| !m.attached && Some(m.window) == ready)
        {
            self.shell
                .attach_view(driver, mount.window, &mount.view_id, &mount.targets)
                .unwrap();
            mount.attached = true;
        }
        self.shell
            .refresh_composite_dock_mounts(&mounts, true, driver);
    }
}

struct Fixture {
    gui: GpuiGuiTest,
    product: Rc<RefCell<Product>>,
    state: Rc<RefCell<MainScreenState>>,
    window: WindowId,
}

impl Fixture {
    fn new() -> Self {
        let app = SynvelisApp::new(BackendReport::available("gpui", "dock-tabs".into()));
        let state = app.main_screen_cell();
        let vcs = app.vcs_screen_cell();
        let autx = app.automation_screen_cell();
        let mut gui = GpuiGuiTest::new();
        let host = mount_main_view(&app.attach_epoch_allocator(), &state.borrow()).unwrap();
        let identity = (host.view_id(), host.attach_epoch(), host.generation());
        let driver = gui.observer_mut().driver_mut();
        let window = driver
            .create_mounted_window(&WindowSpec::default(), host)
            .unwrap();
        let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
        shell.install_dock_host(
            driver.clone(),
            ViewMountPin::new(window, identity.0, identity.1, identity.2),
        );
        let mounts = Rc::new(RefCell::new(vec![
            PendingMount {
                window,
                view_id: main_view_id(),
                targets: main_view_targets(),
                spec_kind: MountSpec::Main,
                attached: false,
            },
            PendingMount {
                window,
                view_id: secondary_view_id(),
                targets: secondary_view_targets(),
                spec_kind: MountSpec::Secondary,
                attached: false,
            },
        ]));
        shell.install_runtime_mounts(mounts.clone(), state.clone(), vcs, autx);
        let mut f = Self {
            gui,
            product: Rc::new(RefCell::new(Product { shell, mounts })),
            state,
            window,
        };
        f.settle();
        f
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            let product = self.product.clone();
            self.gui
                .observer_mut()
                .settle(move |event, driver| product.borrow_mut().event(event, driver));
        }
    }

    fn visible(&self, suffix: &str) -> Option<ComponentKey> {
        self.gui
            .observer()
            .drawn(self.window)
            .unwrap()
            .components
            .iter()
            .find(|c| c.key.0.ends_with(suffix))
            .map(|c| c.key.clone())
    }

    fn outer_tab(&self) -> ComponentKey {
        self.gui
            .observer()
            .observe(self.window)
            .unwrap()
            .components
            .iter()
            .find(|c| c.key.0.starts_with("dock:") && c.key.0.ends_with(":tabs"))
            .unwrap()
            .key
            .clone()
    }

    fn select(&mut self, index: usize) {
        let key = self.outer_tab();
        self.gui
            .observer()
            .try_select_tab(self.window, &key, index)
            .unwrap();
        self.settle();
    }

    fn invoke(&mut self, suffix: &str) -> ComponentKey {
        let key = self
            .visible(suffix)
            .unwrap_or_else(|| panic!("not drawn: {suffix}"));
        self.gui.observer().try_invoke(self.window, &key).unwrap();
        self.settle();
        key
    }

    fn snapshot(&self, suffix: &str) -> (ComponentKey, ComponentSnapshot) {
        let row = self
            .gui
            .observer()
            .observe(self.window)
            .unwrap()
            .components
            .into_iter()
            .find(|c| c.key.0.ends_with(suffix))
            .unwrap_or_else(|| panic!("no mounted component: {suffix}"));
        (row.key, row.snapshot)
    }

    fn status(&self) -> String {
        self.state
            .borrow()
            .transport
            .status
            .clone()
            .unwrap_or_default()
    }
}

#[test]
fn mounted_two_tab_scopes_preserve_state_and_reject_old_origin() {
    let mut f = Fixture::new();
    assert_eq!(
        f.product.borrow().shell.view_window("view-1"),
        Some(f.window)
    );
    assert_eq!(
        f.product.borrow().shell.view_window("view-2"),
        Some(f.window)
    );
    assert_eq!(f.gui.observer().driver().windows(), [f.window]);
    // The last attached view is the actual selected Secondary tab.
    assert!(f.visible(":transport2.play").is_some());
    let prior = f.gui.observer().intents().len();
    let button = f.invoke(":transport2.play");
    assert_eq!(f.status(), "Playing");
    let snapshot = f
        .gui
        .observer()
        .observe(f.window)
        .unwrap()
        .components
        .into_iter()
        .find(|c| c.key == button)
        .unwrap()
        .snapshot;
    assert_eq!(snapshot.phase, CommandPhase::Applied);
    let commands: Vec<_> = f.gui.observer().intents()[prior..]
        .iter()
        .filter(|i| i.params["intent"]["target"] == "transport")
        .cloned()
        .collect();
    // ViewHost emits the physical host origin; the live scoped route
    // above resolves this to the distinct logical Secondary authority.
    let old = commands
        .into_iter()
        .find(|i| i.params["intent"]["action"] == "play")
        .unwrap();
    assert_eq!(old.params["intent"]["origin_view"], "view-1");
    f.invoke(":transport2.stop");
    assert_eq!(f.status(), "Stopped");

    f.select(0);
    assert!(f.visible(":transport2.play").is_none());
    let main_tabs = f
        .gui
        .observer()
        .observe(f.window)
        .unwrap()
        .components
        .into_iter()
        .find(|c| c.key.0.ends_with(":screen.tabs"))
        .unwrap()
        .key;
    f.gui
        .observer()
        .try_select_tab(f.window, &main_tabs, 1)
        .unwrap();
    f.settle();
    let main_play = f.invoke(":transport.play");
    assert_ne!(main_play, button);
    assert_eq!(f.status(), "Playing");
    f.invoke(":transport.stop");
    assert_eq!(f.status(), "Stopped");

    // Same model layout again after a new scope (ABA): the old actual
    // Play intent must not move shared transport state a second time.
    f.select(1);
    assert_ne!(f.visible(":transport2.play").unwrap(), button);
    f.product.borrow_mut().event(
        DriverEvent::Windowed {
            window: f.window,
            event: WindowLifecycle::Action(old.clone()),
        },
        f.gui.observer_mut().driver_mut(),
    );
    f.settle();
    assert_eq!(f.status(), "Stopped");
    let mut foreign = old;
    foreign.params["intent"]["origin_view"] = serde_json::Value::from("view-2");
    f.product.borrow_mut().event(
        DriverEvent::Windowed {
            window: f.window,
            event: WindowLifecycle::Action(foreign),
        },
        f.gui.observer_mut().driver_mut(),
    );
    f.settle();
    assert_eq!(f.status(), "Stopped");
    f.select(0);
    // The nested Transport selection persists across outer Dock tabs.
    assert!(f.visible(":transport.play").is_some());
    assert!(f.visible(":transport2.play").is_none());
}

#[test]
fn mounted_dock_projections_reach_both_bindings_and_retire_old_scope() {
    let mut f = Fixture::new();
    let (main, main_state) = f.snapshot("seek.position");
    let (secondary, secondary_state) = f.snapshot("seek2.position");
    assert_ne!(main, secondary);
    // Both logical target subscriptions reach actual mounted bindings.
    // Transport truth is shared but the binding/projection history is not.
    let m = main_state.observed.expect("main observed projection");
    let s = secondary_state
        .observed
        .expect("secondary observed projection");
    assert_eq!(m.value, s.value);

    let prior = f.gui.observer().intents().len();
    f.gui
        .observer()
        .try_dispatch_input(
            f.window,
            &secondary,
            ControlInput::Begin {
                gesture_id: "dock-scope-oracle".into(),
                source: InputSource::from(InputSource::POINTER),
                origin_view: None,
                target: None,
                at: None,
                modifiers: None,
                seq: None,
            },
        )
        .unwrap();
    f.settle();
    let old = f
        .gui
        .observer()
        .intents()
        .into_iter()
        .skip(prior)
        .find(|i| i.params["intent"]["kind"] == "begin")
        .expect("actual mounted seek Begin");
    let old_binding = old.params["intent"]["control_id"].as_str().unwrap();
    assert_eq!(old.params["intent"]["target"], "transport/position");
    // Model selection cancels a hidden view's outstanding gesture and
    // retiring the scope must reject even a newer-looking stale projection.
    f.select(0);
    f.select(1);
    let (_, before) = f.snapshot("seek2.position");
    assert!(before.observed.is_some());
    let newer = Event::Notify {
        seq: u64::MAX - 1,
        data: serde_json::json!({
            "control_id":old_binding, "target":"transport/position",
            "revision":u64::MAX, "value":999.0
        }),
    };
    let obsolete = Event::result_ok(&old.id, serde_json::json!({"status":"applied"}));
    f.gui
        .observer_mut()
        .driver_mut()
        .post_event(f.window, &newer);
    f.gui
        .observer_mut()
        .driver_mut()
        .post_event(f.window, &obsolete);
    f.settle();
    let (_, after) = f.snapshot("seek2.position");
    assert_eq!(after.observed, before.observed);
    assert_eq!(after.phase, before.phase);
}

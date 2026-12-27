//! Actual App controller Learn through the production composite Dock host,
//! GPUI-simulated toolkit input only (not physical Windows or MIDI).
use super::*;
use ruviform_ui_gpui::{GpuiGuiTest, ViewMountPin};
use synvelis_app::{MountSpec, PendingMount};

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
            .filter(|mount| !mount.attached && Some(mount.window) == ready)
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
    _root: Scratch,
    control: synvelis_app::SessionRoutingControl,
    callback: synvelis_app::SessionRoutingCallback,
    pa: MockPort,
    event: Option<TimedMidiInput>,
    a: ControllerSourceId,
    tb: ParameterTargetId,
    ma: ControllerMappingId,
    mb: ControllerMappingId,
}

impl Fixture {
    fn new(f: DomainFixture) -> Self {
        let stamp = f.app.controller_observed_clock().unwrap().0.frame() + 1;
        let event = cc(&f.app, DOMAIN, stamp, 64);
        let state = f.app.main_screen_cell();
        let vcs = f.app.vcs_screen_cell();
        let autx = f.app.automation_screen_cell();
        let mut gui = GpuiGuiTest::new();
        let host = mount_main_view(&f.app.attach_epoch_allocator(), &state.borrow()).unwrap();
        let identity = (host.view_id(), host.attach_epoch(), host.generation());
        let driver = gui.observer_mut().driver_mut();
        let window = driver
            .create_mounted_window(&WindowSpec::default(), host)
            .unwrap();
        let mut shell = NativeShell::new(f.app, Duration::from_millis(16)).unwrap();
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
        let mut fixture = Self {
            gui,
            product: Rc::new(RefCell::new(Product { shell, mounts })),
            state,
            window,
            _root: f.root,
            control: f.control,
            callback: f.callback,
            pa: f.pa,
            event: Some(event),
            a: f.a,
            tb: f.tb,
            ma: f.ma,
            mb: f.mb,
        };
        fixture.settle();
        fixture
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            let product = self.product.clone();
            self.gui
                .observer_mut()
                .settle(move |event, driver| product.borrow_mut().event(event, driver));
        }
    }

    fn spec(&self) -> ViewSpec {
        main_screen_spec(&self.state.borrow())
    }

    fn key(&self, suffix: &str) -> ComponentKey {
        let matching: Vec<_> = self
            .gui
            .observer()
            .observe(self.window)
            .unwrap()
            .components
            .into_iter()
            .filter(|component| component.key.0.ends_with(suffix))
            .collect();
        let [component] = matching.as_slice() else {
            panic!("expected one mounted key ending {suffix}")
        };
        component.key.clone()
    }

    fn outer(&mut self, index: usize) {
        let key = self
            .gui
            .observer()
            .observe(self.window)
            .unwrap()
            .components
            .into_iter()
            .find(|component| {
                component.key.0.starts_with("dock:") && component.key.0.ends_with(":tabs")
            })
            .unwrap()
            .key;
        self.gui
            .observer()
            .try_select_tab(self.window, &key, index)
            .unwrap();
        self.settle();
    }

    fn controller_tab(&mut self) {
        let spec = self.spec();
        let Some(ComponentSpec::Tabs(tabs)) = component(&spec.root, "screen.tabs") else {
            panic!("main tabs")
        };
        let index = tabs
            .tabs
            .iter()
            .position(|tab| tab.key.0 == "tab.controller_map")
            .unwrap();
        let key = self.key(":screen.tabs");
        self.gui
            .observer()
            .try_select_tab(self.window, &key, index)
            .unwrap();
        self.settle();
    }

    fn choose(&mut self, name: &str, id: &str) {
        let spec = self.spec();
        let Some(ComponentSpec::Table(table)) = component(&spec.root, name) else {
            panic!("listed Learn controls")
        };
        let index = table
            .rows
            .iter()
            .position(|row| row[0] == Some(CellValue::Text(id.into())))
            .unwrap();
        let key = self.key(name);
        self.gui
            .observer()
            .try_select_row(self.window, &key, index)
            .unwrap();
        self.settle();
    }

    fn press(&mut self, name: &str) {
        let key = self.key(name);
        self.gui.observer().try_invoke(self.window, &key).unwrap();
        self.settle();
    }

    fn map_revision(&self) -> u64 {
        label(&self.spec(), "controller.map.status")
            .strip_prefix("Project revision ")
            .unwrap()
            .split_once(" — ")
            .unwrap()
            .0
            .parse()
            .unwrap()
    }

    fn map_rows(&self) -> Vec<Vec<String>> {
        rows(&self.spec(), "controller.map.mappings")
    }

    fn input(&mut self) {
        self.pa.push(self.event.take().unwrap());
        let _ = self.control.pump_prefetch();
        self.callback.process(BLOCK).unwrap();
        // Settling the simulated GPUI queue does not run the production
        // periodic App pump. Deliver the same shell Tick as the native loop.
        self.product
            .borrow_mut()
            .event(DriverEvent::Tick, self.gui.observer_mut().driver_mut());
        self.settle();
    }
}

#[test]
fn composite_dock_gpui_learn_preserves_logical_main_target_and_uses_actual_app_review() {
    let mut f = Fixture::new(DomainFixture::new(AutomationMode::Off));
    f.outer(0);
    f.controller_tab();
    let before = f.map_rows();
    let rev = f.map_revision();
    f.choose("controller.learn.sources", &f.a.to_tagged());
    f.choose("controller.learn.targets", &f.tb.to_tagged());
    f.press("controller.learn.begin");
    assert!(label(&f.spec(), "controller.learn.status").contains(&f.tb.to_tagged()));
    assert!(component(&f.spec().root, "controller.learn.review").is_none());
    assert_eq!(f.map_revision(), rev);
    f.input();
    assert!(label(&f.spec(), "controller.learn.review").contains("MIDI1 Ch 3 CC 74"));
    assert!(label(&f.spec(), "controller.learn.conflict").contains(&f.ma.to_tagged()));
    assert_eq!(f.map_rows(), before);
    assert_eq!(f.map_revision(), rev);
    f.outer(1);
    f.outer(0);
    assert!(label(&f.spec(), "controller.learn.status").contains(&f.tb.to_tagged()));
    f.press("controller.learn.replace");
    let after = f.map_rows();
    assert_eq!(f.map_revision(), rev + 1);
    assert!(row_for(&after, &f.ma.to_tagged())[3].contains(&f.tb.to_tagged()));
    assert_eq!(
        row_for(&after, &f.mb.to_tagged()),
        row_for(&before, &f.mb.to_tagged())
    );
    f.press("project.undo");
    assert_eq!(f.map_rows(), before);
}

#[test]
fn composite_gpui_unlearn_requires_explicit_review_and_preserves_other_mapping() {
    let mut f = Fixture::new(DomainFixture::new(AutomationMode::Off));
    f.outer(0);
    f.controller_tab();
    let before = f.map_rows();
    let rev = f.map_revision();
    f.choose("controller.learn.unlearn-mappings", &f.ma.to_tagged());
    assert!(label(&f.spec(), "controller.learn.unlearn-review").contains(&f.ma.to_tagged()));
    assert_eq!(f.map_rows(), before);
    assert_eq!(f.map_revision(), rev);
    f.outer(1);
    f.outer(0);
    assert!(label(&f.spec(), "controller.learn.unlearn-review").contains(&f.ma.to_tagged()));
    f.press("controller.learn.unlearn-confirm");
    let after = f.map_rows();
    assert_eq!(after.len(), before.len() - 1);
    assert!(!after.iter().any(|row| row[0] == f.ma.to_tagged()));
    assert_eq!(
        row_for(&after, &f.mb.to_tagged()),
        row_for(&before, &f.mb.to_tagged())
    );
    assert_eq!(f.map_revision(), rev + 1);
    f.input();
    assert_eq!(
        row_for(&rows(&f.spec(), "controller.map.sources"), &f.a.to_tagged())[4],
        "Unmapped"
    );
    assert_eq!(f.map_revision(), rev + 1);
    f.press("project.undo");
    assert_eq!(f.map_rows(), before);
    f.press("project.redo");
    assert_eq!(f.map_rows(), after);
}

#[test]
fn composite_gpui_begin_unbound_has_no_mounted_intent() {
    let mut domain = DomainFixture::new(AutomationMode::Off);
    assert!(domain.app.revoke_controller_input(domain.a));
    let mut f = Fixture::new(domain);
    f.outer(0);
    f.controller_tab();
    let before = f.map_rows();
    let rev = f.map_revision();
    f.choose("controller.learn.sources", &f.a.to_tagged());
    f.choose("controller.learn.targets", &f.tb.to_tagged());
    assert!(
        label(&f.spec(), "controller.learn.unavailable")
            .contains("Selected source has no open input handle.")
    );
    let absent = ComponentKey(
        f.key("controller.learn.sources")
            .0
            .replace("controller.learn.sources", "controller.learn.begin"),
    );
    let intent_count = f.gui.observer().intents().len();
    assert!(f.gui.observer().try_invoke(f.window, &absent).is_err());
    f.settle();
    assert_eq!(f.gui.observer().intents().len(), intent_count);
    assert_eq!(f.map_revision(), rev);
    assert_eq!(f.map_rows(), before);
}

#[test]
fn composite_gpui_feedback_output_uses_real_mounted_consent_and_only_selected_mock_sink() {
    let (domain, sinks) = super::output::configured(DomainFixture::new(AutomationMode::Off));
    let source = domain.a.to_tagged();
    let mut f = Fixture::new(domain);
    f.outer(0);
    f.controller_tab();
    let before = f.map_rows();
    let rev = f.map_revision();
    assert_eq!(sinks.calls.load(std::sync::atomic::Ordering::Relaxed), 0);
    f.press("controller.output.show");
    assert_eq!(sinks.calls.load(std::sync::atomic::Ordering::Relaxed), 0);
    f.press("controller.output.list");
    f.choose("controller.output.sources", &source);
    f.choose("controller.output.ports", "out-b");
    assert!(!sinks.a.is_open() && !sinks.b.is_open());
    assert_eq!(sinks.b.sent_count(), 0);
    f.press("controller.output.cancel-choice");
    assert!(!sinks.a.is_open() && !sinks.b.is_open());
    f.choose("controller.output.ports", "out-b");
    f.press("controller.output.connect");
    assert!(!sinks.a.is_open() && sinks.b.is_open());
    let _ = f.control.pump_prefetch();
    f.callback.process(BLOCK).unwrap();
    f.product
        .borrow_mut()
        .event(DriverEvent::Tick, f.gui.observer_mut().driver_mut());
    f.settle();
    assert_eq!(sinks.a.sent_count(), 0);
    assert_eq!(sinks.b.sent_events(), vec![super::output::expected()]);
    f.press("controller.output.disconnect");
    assert!(sinks.b.is_closed());
    f.press("controller.output.back");
    assert_eq!(f.map_revision(), rev);
    assert_eq!(
        f.map_rows()
            .into_iter()
            .map(|row| row[..7].to_vec())
            .collect::<Vec<_>>(),
        before
            .into_iter()
            .map(|row| row[..7].to_vec())
            .collect::<Vec<_>>()
    );
}

//! Current product composite Dock host; actual scoped GPUI simulated input.
//! No physical pointer/window-hardware claim.
use super::*;
use ruviform_ui::{
    DriverEvent, WindowDriver, WindowId, WindowLifecycle, WindowSpec, view::ComponentKey,
};
use ruviform_ui_gpui::{DrawnPlan, GpuiGuiTest, ViewMountPin};
use ruviform_ui_test::{SemanticGuiTest, TargetQuery};
use std::{cell::RefCell, rc::Rc, time::Duration};
use synvelis_app::{
    MainScreenState, MountSpec, NativeShell, PendingMount, main_view_id, main_view_targets,
    mount_main_view, secondary_view_id, secondary_view_targets,
};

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

struct Composite {
    gui: GpuiGuiTest,
    product: Rc<RefCell<Product>>,
    window: WindowId,
}

impl Composite {
    fn new(app: SynvelisApp) -> Self {
        let state: Rc<RefCell<MainScreenState>> = app.main_screen_cell();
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
        shell.install_runtime_mounts(mounts.clone(), state, vcs, autx);
        let mut mounted = Self {
            gui,
            product: Rc::new(RefCell::new(Product { shell, mounts })),
            window,
        };
        mounted.settle();
        mounted
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            let product = Rc::clone(&self.product);
            self.gui
                .observer_mut()
                .settle(move |event, driver| product.borrow_mut().event(event, driver));
        }
    }

    fn key(&self, needle: &str, draft: bool) -> ComponentKey {
        let observed = self.gui.observer().observe(self.window).unwrap();
        let matching: Vec<_> = observed
            .components
            .into_iter()
            .filter(|component| {
                if draft {
                    component.key.0.contains(needle)
                } else {
                    component.key.0.ends_with(needle)
                }
            })
            .collect();
        let [component] = matching.as_slice() else {
            panic!("Expected one mounted key for {needle}: {}", matching.len())
        };
        component.key.clone()
    }

    fn action_key(&self, needle: &str, draft: bool) -> ComponentKey {
        let key = self.key(needle, draft);
        let expected = format!("syn.dock.{}:", synvelis_app::main_view_instance());
        assert!(
            key.0.starts_with(&expected),
            "expected actual main BodyScope key {expected}, got {}",
            key.0
        );
        key
    }

    fn main_arrangement(&mut self) {
        let outer = self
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
            .try_select_tab(self.window, &outer, 0)
            .unwrap();
        self.settle();
        let main = self.action_key(":screen.tabs", false);
        self.gui
            .observer()
            .try_select_tab(self.window, &main, 0)
            .unwrap();
        self.settle();
    }

    fn choose(&mut self, suffix: &str, row: usize) {
        let key = self.action_key(suffix, false);
        self.gui
            .observer()
            .try_select_row(self.window, &key, row)
            .unwrap();
        self.settle();
    }

    fn press(&mut self, suffix: &str) {
        let key = self.action_key(suffix, false);
        self.gui.observer().try_invoke(self.window, &key).unwrap();
        self.settle();
    }

    fn submit(&mut self, prefix: &str, text: &str) {
        let key = self.action_key(prefix, true);
        // Resolve against the actual composite host identity, not the
        // logical inner Arrangement view's unscoped key.
        let view = self.gui.observer().observe(self.window).unwrap().view;
        let target = self
            .gui
            .resolve_target(&TargetQuery::new(self.window, view).component(key.clone()))
            .unwrap();
        self.gui.submit_text(&target, &key, text).unwrap();
        self.settle();
    }

    fn label(&self, suffix: &str) -> String {
        let key = self.key(suffix, false);
        // Main passive labels retain their original key by BodyScope contract.
        assert_eq!(key.0, suffix);
        let drawn = self
            .gui
            .observer()
            .drawn(self.window)
            .unwrap()
            .components
            .into_iter()
            .find(|component| component.key == key)
            .expect("actual drawn label");
        match drawn.plan {
            DrawnPlan::Label { text } => text,
            other => panic!("expected drawn label {suffix}: {other:?}"),
        }
    }
}

#[test]
fn composite_selected_clip_gain_bake_reaches_current_product_scoped_controls() {
    let (root, bundle, mut app) = selected_bundle("composite Clip Gain");
    let media = bundle.join("media");
    let bytes = wav_pcm16(2, 48000, 512);
    let (original, source) = register_fixture_source(&mut app, &media, &bytes);
    let selected = musical_clip(app.workspace_mut().session_mut(), "selected", source, 4);
    let other = musical_clip(app.workspace_mut().session_mut(), "other", source, 16);
    let project = app.workspace().session().project();
    assert_eq!(target_of(project, selected), None);
    assert_eq!(target_of(project, other), None);
    assert_eq!(project.control.sources.len(), 0);
    assert_eq!(project.control.assignments.len(), 0);
    let actual = engine(media.clone());
    app.attach_routing_engine(actual.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "composite original".into(),
        },
    );
    let mut mounted = Composite::new(app);
    mounted.main_arrangement();
    mounted.choose("arrangement.table", 0);
    assert!(
        mounted
            .label("clip-gain.selection")
            .contains(&selected.to_tagged())
    );
    mounted.press("clip-gain.create");
    assert!(mounted.label("clip-gain.target").contains("Clip Gain"));
    mounted.submit("clip-gain.create-source.", "0,1,1,480");
    mounted.choose("clip-gain.sources", 0);
    mounted.submit("clip-gain.attach.", "-0.5,bipolar");
    assert!(mounted.label("clip-gain.assignment").contains("Assignment"));
    let before = revision(&actual);
    assert_pcm(&actual, Oracle::Original);
    mounted.submit("clip-gain.preview.", "48,52");
    assert!(
        mounted
            .label("clip-gain.preview-result")
            .contains("4 exact frames")
    );
    assert_eq!(revision(&actual), before);
    mounted.press("clip-gain.apply");
    assert!(mounted.label("clip-gain.baked").contains("4 exact frames"));
    assert_eq!(revision(&actual).0, before.0 + 1);
    assert_pcm(&actual, Oracle::Original);
    mounted.press("project.save");
    fresh_after_mounted_save(&bundle, &media, &root.0, selected, other, source);
    assert_eq!(fs::read(original).unwrap(), bytes);
}

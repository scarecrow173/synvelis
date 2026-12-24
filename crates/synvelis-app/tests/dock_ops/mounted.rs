//! Actual GPUI simulated rendering: view identity and component plans,
//! not a physical display or GUI input test.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use ruviform_ui::ipc::Intent;
use ruviform_ui::{
    BackendReport, DriverEvent, WindowDriver, WindowId, WindowLifecycle, WindowSpec,
};
use ruviform_ui_gpui::GpuiGuiTest;
use serde_json::json;
use synvelis_app::{
    MainScreenState, MountSpec, NativeShell, PendingMount, SynvelisApp, main_view_id,
    main_view_targets, mount_main_view, mount_secondary_view, secondary_view_id,
    secondary_view_targets,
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
        for mount in self
            .mounts
            .borrow_mut()
            .iter_mut()
            .filter(|m| !m.attached && Some(m.window) == ready)
        {
            self.shell
                .attach_view(driver, mount.window, &mount.view_id, &mount.targets)
                .unwrap();
            mount.attached = true;
        }
    }
}

fn settle(gui: &mut GpuiGuiTest, product: &Rc<RefCell<Product>>) {
    let product = Rc::clone(product);
    gui.observer_mut().settle(move |event, driver| {
        product.borrow_mut().event(event, driver);
    });
}

fn has(gui: &GpuiGuiTest, window: WindowId, key: &str) -> bool {
    gui.observer()
        .drawn(window)
        .expect("actual GPUI drawn plan")
        .components
        .iter()
        .any(|item| item.key.0 == key)
}

struct DockHarness {
    gui: GpuiGuiTest,
    product: Rc<RefCell<Product>>,
    main: WindowId,
    source: WindowId,
    state: Rc<RefCell<MainScreenState>>,
}

fn mounted_dock() -> DockHarness {
    let app = SynvelisApp::new(BackendReport::available("gpui", "mounted-test".into()));
    let state = app.main_screen_cell();
    let vcs = app.vcs_screen_cell();
    let autx = app.automation_screen_cell();
    let allocator = app.attach_epoch_allocator();
    let mut gui = GpuiGuiTest::new();
    let driver = gui.observer_mut().driver_mut();
    let main_host = mount_main_view(&allocator, &state.borrow()).unwrap();
    let secondary_host = mount_secondary_view(&allocator, &state.borrow()).unwrap();
    let main = driver
        .create_mounted_window(&WindowSpec::default(), main_host)
        .unwrap();
    let source = driver
        .create_mounted_window(&WindowSpec::default(), secondary_host)
        .unwrap();
    let mounts = Rc::new(RefCell::new(vec![
        PendingMount {
            window: main,
            view_id: main_view_id(),
            targets: main_view_targets(),
            spec_kind: MountSpec::Main,
            attached: false,
        },
        PendingMount {
            window: source,
            view_id: secondary_view_id(),
            targets: secondary_view_targets(),
            spec_kind: MountSpec::Secondary,
            attached: false,
        },
    ]));
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    shell.install_runtime_mounts(Rc::clone(&mounts), Rc::clone(&state), vcs, autx);
    let product = Rc::new(RefCell::new(Product { shell, mounts }));
    settle(&mut gui, &product);
    settle(&mut gui, &product);
    assert!(has(&gui, source, "transport2.play"));
    assert_eq!(product.borrow().shell.view_window("view-2"), Some(source));
    DockHarness {
        gui,
        product,
        main,
        source,
        state,
    }
}

fn assert_deck_moved(
    gui: &GpuiGuiTest,
    product: &Rc<RefCell<Product>>,
    main: WindowId,
    source: WindowId,
) -> WindowId {
    let destination = product.borrow().shell.view_window("view-2").unwrap();
    assert_ne!(destination, source);
    assert_ne!(destination, main);
    assert!(has(gui, destination, "transport2.play"));
    assert!(has(gui, destination, "transport2.stop"));
    assert!(!has(gui, source, "transport2.play"));
    assert!(has(gui, source, "workspace.vacated"));
    let mounts = product.borrow().mounts.clone();
    assert_eq!(
        mounts
            .borrow()
            .iter()
            .filter(|m| m.view_id == "view-2")
            .count(),
        1
    );
    assert!(
        mounts
            .borrow()
            .iter()
            .any(|m| m.window == destination && m.attached)
    );
    assert!(!mounts.borrow().iter().any(|m| m.window == source));
    destination
}

#[test]
fn mounted_dock_saga_moves_the_actual_deck_projection_not_a_fixture() {
    let DockHarness {
        mut gui,
        product,
        main,
        source,
        state,
    } = mounted_dock();
    product.borrow_mut().event(
        DriverEvent::Windowed {
            window: source,
            event: WindowLifecycle::Action(Intent::new(
                "dock-new",
                "syn.window.dock_prepare_new_window",
                json!({"view_id":"view-2","title":"Docked deck"}),
            )),
        },
        gui.observer_mut().driver_mut(),
    );
    settle(&mut gui, &product);
    settle(&mut gui, &product);
    let destination = assert_deck_moved(&gui, &product, main, source);
    let mounts = product.borrow().mounts.clone();
    // A later state refresh must follow the catalog's new owner, not
    // restore the old projection into the vacated source window.
    for mount in mounts.borrow().iter().filter(|m| m.attached) {
        if let Some(spec) = mount.spec(&state.borrow(), &BTreeMap::default(), &BTreeMap::default())
        {
            gui.observer_mut()
                .driver_mut()
                .update_mounted_window(mount.window, spec)
                .unwrap();
        }
    }
    settle(&mut gui, &product);
    assert!(has(&gui, destination, "transport2.play"));
    assert!(!has(&gui, source, "transport2.play"));
}

fn forged_detach(view: Option<&str>, action: &str, control: &str) -> Intent {
    Intent::new(
        "bad-detach",
        "rvf.ui.command.v1",
        json!({
            "command_id":"bad-detach",
            "expect_receipt":true,
            "intent":{
                "kind":"action",
                "target":"synvelis.window.dock",
                "control_id":control,
                "sequence":1,
                "origin_view":view,
                "action":action,
            }
        }),
    )
}

#[test]
fn mounted_detach_button_uses_live_typed_origin_and_same_saga() {
    let DockHarness {
        mut gui,
        product,
        main,
        source,
        ..
    } = mounted_dock();
    // Only the mounted Secondary view offers this product action.
    let before = gui.observer().driver().windows();
    assert!(has(&gui, source, "screen2.dock.detach"));
    assert!(!has(&gui, main, "screen2.dock.detach"));
    for (window, command) in [
        (
            main,
            forged_detach(Some("view-1"), "detach", "screen2.dock.detach"),
        ),
        (
            main,
            forged_detach(Some("view-2"), "detach", "screen2.dock.detach"),
        ),
        (source, forged_detach(None, "detach", "screen2.dock.detach")),
        (
            source,
            forged_detach(Some("view-2"), "unknown", "screen2.dock.detach"),
        ),
        (source, forged_detach(Some("view-2"), "detach", "wrong")),
    ] {
        product.borrow_mut().event(
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Action(command),
            },
            gui.observer_mut().driver_mut(),
        );
        settle(&mut gui, &product);
        assert_eq!(gui.observer().driver().windows(), before);
        assert_eq!(product.borrow().shell.view_window("view-2"), Some(source));
    }
    // Invoke the drawn component via the production binding, not a
    // fixture which directly issues the lower-level dock op.
    let prior_intents = gui.observer().intents().len();
    gui.observer()
        .try_invoke(source, &"screen2.dock.detach".into())
        .unwrap();
    // The first driver turn delivers the button Action; subsequent
    // turns create/Ready the target and apply the commit's queued
    // root updates. This differs from a direct IPC injected into the
    // shell before the first turn. Wait on the actual observable
    // mounted projection, not a sleep or an inferred model result.
    for _ in 0..6 {
        settle(&mut gui, &product);
        if has(&gui, source, "workspace.vacated") {
            break;
        }
    }
    let emitted = gui.observer().intents();
    let detach: Vec<_> = emitted[prior_intents..]
        .iter()
        .filter(|intent| {
            intent.op == "rvf.ui.command.v1"
                && intent.params["intent"]["target"] == "synvelis.window.dock"
        })
        .collect();
    assert_eq!(detach.len(), 1);
    assert_eq!(detach[0].params["intent"]["origin_view"], "view-2");
    let destination = assert_deck_moved(&gui, &product, main, source);
    assert!(has(&gui, destination, "screen2.dock.detach"));
    assert!(!has(&gui, source, "screen2.dock.detach"));
    let after = gui.observer().driver().windows();
    product.borrow_mut().event(
        DriverEvent::Windowed {
            window: source,
            event: WindowLifecycle::Action(forged_detach(
                Some("view-2"),
                "detach",
                "screen2.dock.detach",
            )),
        },
        gui.observer_mut().driver_mut(),
    );
    settle(&mut gui, &product);
    assert_eq!(gui.observer().driver().windows(), after);
    assert_eq!(
        product.borrow().shell.view_window("view-2"),
        Some(destination)
    );
}

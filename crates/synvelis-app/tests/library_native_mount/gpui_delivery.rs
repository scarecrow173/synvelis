//! Product shell + actual GPUI `TestAppContext`. No real OS or pixels.

#[path = "gpui_delivery/import_flow.rs"]
mod import_flow;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ruviform_ui::CloseDecision;
use ruviform_ui_gpui::{DrawnPlan, GpuiGuiTest, ViewMount, ViewMountPin};

use super::{
    DriverEvent, Duration, Intent, MountSpec, NativeShell, PROVIDER_TAG, PendingMount, Value,
    ViewSpec, WindowDriver, WindowId, WindowLifecycle, WindowSpec, app_with_local_provider,
    instance_of, json, mount_library_view, open_view, proj,
};

struct ProductMount {
    shell: NativeShell,
    mount: PendingMount,
}

impl ProductMount {
    fn event(&mut self, event: DriverEvent, driver: &mut dyn WindowDriver) {
        let ready = matches!(
            &event,
            DriverEvent::Windowed { window, event: WindowLifecycle::Ready }
                if *window == self.mount.window && !self.mount.attached
        );
        self.shell.handle(event, driver);
        if ready {
            self.shell
                .attach_view(driver, self.mount.window, &self.mount.view_id, &[])
                .unwrap();
            self.mount.attached = true;
        }
        self.shell.refresh_library_mounts(
            std::slice::from_mut(&mut self.mount),
            if ready { &[0] } else { &[] },
            driver,
            |_, _| panic!("production Library delivery must not use enqueue-only SpecPush"),
        );
    }

    fn confirms(&self, name: &str) -> bool {
        let MountSpec::Library(_, applied) = &self.mount.spec_kind else {
            panic!("expected Asset Library");
        };
        serde_json::to_string(applied).unwrap().contains(name)
    }
}

fn settle(gui: &mut GpuiGuiTest, product: &Rc<RefCell<ProductMount>>) {
    let app = product.clone();
    gui.observer_mut().settle(move |event, driver| {
        app.borrow_mut().event(event, driver);
    });
}

fn tick(gui: &mut GpuiGuiTest, product: &Rc<RefCell<ProductMount>>) {
    product
        .borrow_mut()
        .event(DriverEvent::Tick, gui.observer_mut().driver_mut());
}

fn action(gui: &mut GpuiGuiTest, product: &Rc<RefCell<ProductMount>>, id: &str, params: Value) {
    let mut product = product.borrow_mut();
    let window = product.mount.window;
    product.event(
        DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Action(Intent::new(id, "syn.library.action", params)),
        },
        gui.observer_mut().driver_mut(),
    );
}

fn drawn_has(gui: &GpuiGuiTest, window: WindowId, name: &str) -> bool {
    let draw = gui.observer().drawn(window).expect("real GPUI projection");
    let entries = draw
        .components
        .iter()
        .find(|item| item.key.0 == "library.entries")
        .expect("drawing plan for the entries table");
    let DrawnPlan::Table { rows, .. } = &entries.plan else {
        panic!("expected table plan");
    };
    rows.iter().flatten().flatten().any(|value| value == name)
}

fn retry_after_actual_queued_close(
    gui: &mut GpuiGuiTest,
    product: &Rc<RefCell<ProductMount>>,
    window: WindowId,
    view: &str,
    lib_root: &std::path::Path,
) {
    std::fs::write(lib_root.join("b.wav"), b"queued but closing").unwrap();
    action(
        gui,
        product,
        "browse-before-close",
        json!({ "view_id": view, "action": "browse.refresh" }),
    );
    assert!(!drawn_has(gui, window, "b.wav"));
    assert!(!product.borrow().confirms("b.wav"));
    gui.observer_mut().driver_mut().request_close(window);
    let vetoes = Rc::new(Cell::new(0_u8));
    let count = vetoes.clone();
    // Advance the backend without advancing the product event boundary.
    // The real queued close rejects B in GPUI; explicitly veto it at the
    // driver event to leave the same host mounted for the bounded retry.
    gui.observer_mut().settle(move |event, driver| {
        if matches!(
            event,
            DriverEvent::Windowed { window: source, event: WindowLifecycle::CloseRequested }
                if source == window
        ) {
            driver.respond_close(window, CloseDecision::Veto).unwrap();
            count.set(count.get() + 1);
        }
    });
    assert_eq!(vetoes.get(), 1);
    assert!(!drawn_has(gui, window, "b.wav"));

    std::fs::remove_file(lib_root.join("b.wav")).unwrap();
    std::fs::write(lib_root.join("c.wav"), b"replacement live result").unwrap();
    // This product event sees the failed ack and a new dirty projection,
    // but it may not retry in the same event, even if GPUI drains again.
    action(
        gui,
        product,
        "browse-after-veto",
        json!({ "view_id": view, "action": "browse.refresh" }),
    );
    gui.observer_mut().settle(|_, _| {});
    assert!(!drawn_has(gui, window, "c.wav"));
    assert!(!product.borrow().confirms("c.wav"));

    tick(gui, product);
    assert!(!drawn_has(gui, window, "c.wav"));
    gui.observer_mut().settle(|_, _| {});
    assert!(drawn_has(gui, window, "c.wav"));
    assert!(!drawn_has(gui, window, "b.wav"));
    assert!(!product.borrow().confirms("c.wav"));
    tick(gui, product);
    assert!(product.borrow().confirms("c.wav"));
}

#[test]
fn gpui_library_ack_confirms_only_applied_spec_and_rejects_detached_generation() {
    let (mut app, lib_root, _project) = app_with_local_provider("gpui-ack", &[("a.wav", b"first")]);
    let view = open_view(&mut app);
    let instance = instance_of(&view);
    let initial: ViewSpec = serde_json::from_value(proj(&mut app, &view)["spec"].clone()).unwrap();
    let host =
        mount_library_view(&app.attach_epoch_allocator(), instance, initial.clone()).unwrap();
    let (id, epoch, generation) = (host.view_id(), host.attach_epoch(), host.generation());
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    let mut gui = GpuiGuiTest::new();
    let window = gui
        .observer_mut()
        .driver_mut()
        .create_view_window(&WindowSpec::default(), ViewMount { host, theme: None })
        .unwrap();
    let sibling = gui
        .observer_mut()
        .driver_mut()
        .create_window(&WindowSpec::default())
        .unwrap();
    shell.install_gpui_library_delivery(
        gui.observer().driver().clone(),
        [ViewMountPin::new(window, id, epoch, generation)],
    );
    let product = Rc::new(RefCell::new(ProductMount {
        shell,
        mount: PendingMount {
            window,
            view_id: view.clone(),
            targets: Vec::new(),
            spec_kind: MountSpec::Library(instance, Box::new(initial)),
            attached: false,
        },
    }));
    settle(&mut gui, &product);
    settle(&mut gui, &product);
    assert!(product.borrow().mount.attached);
    tick(&mut gui, &product);
    assert!(!drawn_has(&gui, window, "a.wav"));

    action(
        &mut gui,
        &product,
        "select-provider",
        json!({ "view_id": view, "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    action(
        &mut gui,
        &product,
        "browse-first",
        json!({ "view_id": view, "action": "browse.refresh" }),
    );
    assert!(!product.borrow().confirms("a.wav"));
    assert!(!drawn_has(&gui, window, "a.wav"));
    settle(&mut gui, &product);
    tick(&mut gui, &product);
    settle(&mut gui, &product);
    tick(&mut gui, &product);
    assert!(drawn_has(&gui, window, "a.wav"));
    assert!(product.borrow().confirms("a.wav"));

    retry_after_actual_queued_close(&mut gui, &product, window, &view, &lib_root);

    std::fs::write(lib_root.join("d.wav"), b"next").unwrap();
    action(
        &mut gui,
        &product,
        "browse-after-change",
        json!({ "view_id": view, "action": "browse.refresh" }),
    );
    assert!(!drawn_has(&gui, window, "d.wav"));
    assert!(!product.borrow().confirms("d.wav"));
    // The rejected candidate must actually contain the new backing row;
    // staying on A is not useful evidence if the provider never returned B.
    let live_read = product
        .borrow_mut()
        .shell
        .library_view_spec(&view, gui.observer_mut().driver_mut())
        .expect("authoritative browse projection");
    assert!(serde_json::to_string(&live_read).unwrap().contains("d.wav"));
    let after_detach = gui
        .detach_view(window, "retire pending delivery generation")
        .unwrap();
    assert_ne!(after_detach, generation);
    settle(&mut gui, &product);
    tick(&mut gui, &product);
    settle(&mut gui, &product);
    tick(&mut gui, &product);
    assert!(drawn_has(&gui, window, "a.wav"));
    assert!(product.borrow().confirms("a.wav"));
    assert!(!drawn_has(&gui, window, "d.wav"));
    assert!(!product.borrow().confirms("d.wav"));
    assert!(gui.observer().driver().windows().contains(&sibling));

    let _ = std::fs::remove_dir_all(lib_root.parent().unwrap());
}

struct MultiProduct {
    shell: NativeShell,
    mounts: Rc<RefCell<Vec<PendingMount>>>,
}

impl MultiProduct {
    fn event(&mut self, event: DriverEvent, driver: &mut dyn WindowDriver) {
        let ready_window = match &event {
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Ready,
            } => Some(*window),
            _ => None,
        };
        self.shell.handle(event, driver);
        let mut mounts = self.mounts.borrow_mut();
        let mut ready = Vec::new();
        for (index, mount) in mounts.iter_mut().enumerate() {
            if !mount.attached && Some(mount.window) == ready_window {
                self.shell
                    .attach_view(driver, mount.window, &mount.view_id, &mount.targets)
                    .unwrap();
                mount.attached = true;
                ready.push(index);
            }
        }
        self.shell
            .refresh_library_mounts(&mut mounts, &ready, driver, |_, _| {
                panic!("native Library refresh must stay pinned and acknowledged")
            });
    }
}

fn settle_multi(gui: &mut GpuiGuiTest, product: &Rc<RefCell<MultiProduct>>) {
    for _ in 0..4 {
        let app = Rc::clone(product);
        gui.observer_mut().settle(move |event, driver| {
            app.borrow_mut().event(event, driver);
        });
        product
            .borrow_mut()
            .event(DriverEvent::Tick, gui.observer_mut().driver_mut());
    }
}

fn page_selected(gui: &GpuiGuiTest, window: WindowId) -> Option<usize> {
    gui.observer()
        .observe(window)?
        .components
        .iter()
        .find(|component| component.key.0 == "library.tabs")?
        .snapshot
        .selected
}

fn select_page(
    gui: &mut GpuiGuiTest,
    product: &Rc<RefCell<MultiProduct>>,
    window: WindowId,
    index: usize,
) {
    let switched = page_selected(gui, window) != Some(index);
    if switched {
        gui.observer()
            .try_select_tab(window, &"library.tabs".into(), index)
            .unwrap();
        settle_multi(gui, product);
    }
    assert_eq!(page_selected(gui, window), Some(index));
    let snapshot = gui
        .observer()
        .observe(window)
        .unwrap()
        .components
        .into_iter()
        .find(|component| component.key.0 == "library.tabs")
        .unwrap()
        .snapshot;
    if switched {
        assert_eq!(snapshot.phase, ruviform_ui::behavior::CommandPhase::Applied);
    }
}

fn library_label(gui: &GpuiGuiTest, window: WindowId, key: &str) -> String {
    let draw = gui.observer().drawn(window).expect("actual GPUI draw");
    let plan = &draw
        .components
        .iter()
        .find(|c| c.key.0 == key)
        .unwrap()
        .plan;
    let DrawnPlan::Label { text } = plan else {
        panic!("label expected for {key}");
    };
    text.clone()
}

fn select_independent_library_providers(
    gui: &mut GpuiGuiTest,
    product: &Rc<RefCell<MultiProduct>>,
    first: WindowId,
    view: &str,
    second: WindowId,
    second_view: &str,
) {
    for (window, view, provider, locator) in [
        (first, view, PROVIDER_TAG, "loc-a"),
        (second, second_view, super::PROVIDER_TAG_B, "loc-b"),
    ] {
        for mut params in [
            json!({"action":"provider.select","provider":provider}),
            json!({"action":"browse.refresh"}),
            json!({"action":"entry.select","locator":locator}),
            json!({"action":"entry.pin","locator":locator}),
        ] {
            params["view_id"] = json!(view);
            product.borrow_mut().event(
                DriverEvent::Windowed {
                    window,
                    event: WindowLifecycle::Action(Intent::new(
                        format!("{view}-{}", params["action"]),
                        "syn.library.action",
                        params,
                    )),
                },
                gui.observer_mut().driver_mut(),
            );
            settle_multi(gui, product);
        }
    }
    assert!(drawn_has(gui, first, "a.wav"));
    assert!(!drawn_has(gui, first, "b.wav"));
    assert!(drawn_has(gui, second, "b.wav"));
    assert!(!drawn_has(gui, second, "a.wav"));
    select_page(gui, product, first, 1);
    assert_eq!(page_selected(gui, second), Some(0));
    assert!(drawn_has(gui, second, "b.wav"));
    select_page(gui, product, second, 1);
    assert!(
        gui.observer()
            .try_select_tab(second, &"library.tabs".into(), 3)
            .is_err()
    );
    assert_eq!(page_selected(gui, second), Some(1));
    assert_eq!(
        library_label(gui, first, "library.detail.selected"),
        "selected: loc-a"
    );
    assert_eq!(
        library_label(gui, second, "library.detail.selected"),
        "selected: loc-b"
    );
    for window in [first, second] {
        assert!(
            library_label(gui, window, "library.detail.pin").starts_with("pin: immutable-object")
        );
    }
}

#[test]
fn gpui_library_button_opens_second_mounted_host_and_independent_provider() {
    use super::{FakeProvider, Gate, app_with_import_gate, entry, page};
    let (mut app, dir) = app_with_import_gate(
        "gpui-two-mounted-libraries",
        Gate::new(),
        vec![
            FakeProvider::new(1, true, true, true).with_page(page(
                vec![entry("a.wav", "loc-a", synvelis_library::EntryKind::Asset)],
                synvelis_library::Coverage::Complete,
                None,
            )),
            FakeProvider::new(2, true, true, true).with_page(page(
                vec![entry("b.wav", "loc-b", synvelis_library::EntryKind::Asset)],
                synvelis_library::Coverage::Complete,
                None,
            )),
        ],
    );
    let view = open_view(&mut app);
    let instance = instance_of(&view);
    let initial: ViewSpec = serde_json::from_value(proj(&mut app, &view)["spec"].clone()).unwrap();
    let state = app.main_screen_cell();
    let vcs = app.vcs_screen_cell();
    let automation = app.automation_screen_cell();
    let host =
        mount_library_view(&app.attach_epoch_allocator(), instance, initial.clone()).unwrap();
    let (epoch, generation) = (host.attach_epoch(), host.generation());
    let mut gui = GpuiGuiTest::new();
    let first = gui
        .observer_mut()
        .driver_mut()
        .create_mounted_window(&WindowSpec::default(), host)
        .unwrap();
    let mounts = Rc::new(RefCell::new(vec![PendingMount {
        window: first,
        view_id: view.clone(),
        targets: Vec::new(),
        spec_kind: MountSpec::Library(instance, Box::new(initial)),
        attached: false,
    }]));
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    shell.install_gpui_library_delivery(
        gui.observer().driver().clone(),
        [ViewMountPin::new(first, instance, epoch, generation)],
    );
    shell.install_runtime_mounts(Rc::clone(&mounts), state, vcs, automation);
    let product = Rc::new(RefCell::new(MultiProduct { shell, mounts }));
    settle_multi(&mut gui, &product);
    gui.observer()
        .invoke(first, &"library.window.open".into())
        .unwrap();
    settle_multi(&mut gui, &product);
    let mounts = product.borrow().mounts.clone();
    let (second, second_view) = {
        let mounts = mounts.borrow();
        assert_eq!(mounts.len(), 2);
        let mount = mounts.iter().find(|m| m.window != first).unwrap();
        assert!(mount.attached);
        (mount.window, mount.view_id.clone())
    };
    assert_ne!(view, second_view);
    assert_eq!(
        product.borrow().shell.view_window(&second_view),
        Some(second)
    );
    select_independent_library_providers(&mut gui, &product, first, &view, second, &second_view);
    product.borrow_mut().event(
        DriverEvent::Windowed {
            window: first,
            event: WindowLifecycle::Action(Intent::new(
                "explicit-close",
                "syn.library.visual",
                json!({"action":"close","view_id":view}),
            )),
        },
        gui.observer_mut().driver_mut(),
    );
    settle_multi(&mut gui, &product);
    assert_eq!(mounts.borrow().len(), 1);
    assert_eq!(mounts.borrow()[0].window, second);
    assert_eq!(page_selected(&gui, second), Some(1));
    select_page(&mut gui, &product, second, 0);
    assert!(drawn_has(&gui, second, "b.wav"));
    let _ = std::fs::remove_dir_all(dir);
}

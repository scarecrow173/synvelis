//! Product shell + actual GPUI `TestAppContext`. No real OS or pixels.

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

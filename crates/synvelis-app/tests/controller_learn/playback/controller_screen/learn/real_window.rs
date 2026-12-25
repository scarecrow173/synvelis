//! Existing real-OS adapter + actual App, with semantic UI commands and
//! an independent Windows foreground observation. MIDI is RF mock only.
use super::*;
use ruviform_ui::UiError;
use ruviform_ui_gpui::{RealOsGuiTest, RealWindowOptions, WindowLifecycleEvent};
use ruviform_ui_test::{SemanticGuiTest, TargetQuery, settle_until};
use std::sync::mpsc;
use synvelis_app::{MountSpec, PendingMount, mount_secondary_view};

enum Request {
    Read(mpsc::Sender<ViewSpec>),
    Input(mpsc::Sender<()>),
}

struct FixtureInfo {
    a: String,
    tb: String,
    ma: String,
    mb: String,
}

struct AppInput {
    _root: Scratch,
    control: synvelis_app::SessionRoutingControl,
    callback: synvelis_app::SessionRoutingCallback,
    port: MockPort,
    _other_port: MockPort,
    event: Option<TimedMidiInput>,
}

impl AppInput {
    fn push(&mut self) {
        self.port
            .push(self.event.take().expect("one actual test CC"));
        let _ = self.control.pump_prefetch();
        self.callback.process(BLOCK).unwrap();
    }
}

fn setup(
    driver: &mut ruviform_ui_gpui::GpuiDriver,
    requests: mpsc::Receiver<Request>,
    info: &mpsc::Sender<FixtureInfo>,
) -> Result<impl FnMut(DriverEvent, &mut dyn WindowDriver) + 'static + use<>, UiError> {
    let f = DomainFixture::new(AutomationMode::Off);
    let start = f.app.controller_observed_clock().unwrap().0.frame();
    let event = cc(&f.app, DOMAIN, start + 1, 64);
    info.send(FixtureInfo {
        a: f.a.to_tagged(),
        tb: f.tb.to_tagged(),
        ma: f.ma.to_tagged(),
        mb: f.mb.to_tagged(),
    })
    .unwrap();
    let state = f.app.main_screen_cell();
    let vcs = f.app.vcs_screen_cell();
    let autx = f.app.automation_screen_cell();
    let main_host = mount_main_view(&f.app.attach_epoch_allocator(), &state.borrow()).unwrap();
    let secondary_host =
        mount_secondary_view(&f.app.attach_epoch_allocator(), &state.borrow()).unwrap();
    let main = driver.create_mounted_window(&WindowSpec::default(), main_host)?;
    let secondary = driver.create_mounted_window(&WindowSpec::default(), secondary_host)?;
    let mounts = Rc::new(RefCell::new(vec![
        PendingMount {
            window: main,
            view_id: main_view_id(),
            targets: main_view_targets(),
            spec_kind: MountSpec::Main,
            attached: false,
        },
        PendingMount {
            window: secondary,
            view_id: secondary_view_id(),
            targets: secondary_view_targets(),
            spec_kind: MountSpec::Secondary,
            attached: false,
        },
    ]));
    let mut shell = NativeShell::new(f.app, Duration::from_millis(16)).unwrap();
    shell.install_runtime_mounts(mounts.clone(), state.clone(), vcs.clone(), autx.clone());
    let mut applied = state.borrow().clone();
    let mut input = AppInput {
        _root: f.root,
        control: f.control,
        callback: f.callback,
        port: f.pa,
        _other_port: f.pb,
        event: Some(event),
    };
    Ok(move |event: DriverEvent, driver: &mut dyn WindowDriver| {
        let ready = match &event {
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Ready,
            } => Some(*window),
            _ => None,
        };
        let request = if matches!(event, DriverEvent::Tick) {
            requests.try_recv().ok()
        } else {
            None
        };
        if matches!(&request, Some(Request::Input(_))) {
            input.push();
        }
        shell.handle(event, driver);
        let current = state.borrow().clone();
        let changed = current != applied;
        let mut mounts = mounts.borrow_mut();
        for mount in mounts.iter_mut() {
            let newly_ready = !mount.attached && Some(mount.window) == ready;
            if newly_ready {
                shell
                    .attach_view(driver, mount.window, &mount.view_id, &mount.targets)
                    .unwrap();
                mount.attached = true;
            }
            if mount.attached && (newly_ready || changed) {
                let spec = mount
                    .spec(&state.borrow(), &vcs.borrow(), &autx.borrow())
                    .expect("current product projection");
                driver.update_mounted_window(mount.window, spec).unwrap();
            }
        }
        applied = state.borrow().clone();
        match request {
            Some(Request::Read(reply)) => {
                let _ = reply.send(main_screen_spec(&applied));
            }
            Some(Request::Input(reply)) => {
                let _ = reply.send(());
            }
            None => {}
        }
    })
}

fn read(requests: &mpsc::Sender<Request>) -> ViewSpec {
    let (tx, rx) = mpsc::channel();
    requests.send(Request::Read(tx)).unwrap();
    rx.recv_timeout(Duration::from_secs(10))
        .expect("actual App UI pump")
}

fn inject_cc(requests: &mpsc::Sender<Request>) {
    let (tx, rx) = mpsc::channel();
    requests.send(Request::Input(tx)).unwrap();
    rx.recv_timeout(Duration::from_secs(10))
        .expect("actual App RF mock and split callback");
}

fn revision_from_spec(spec: &ViewSpec) -> u64 {
    label(spec, "controller.map.status")
        .strip_prefix("Project revision ")
        .unwrap()
        .split_once(" — ")
        .unwrap()
        .0
        .parse()
        .unwrap()
}

fn choose(
    gui: &mut RealOsGuiTest,
    target: &ruviform_ui_test::ScenarioTarget,
    requests: &mpsc::Sender<Request>,
    key: &str,
    id: &str,
) {
    let spec = read(requests);
    let Some(ComponentSpec::Table(table)) = component(&spec.root, key) else {
        panic!("source/target table missing");
    };
    let row = table
        .rows
        .iter()
        .position(|r| r[0] == Some(CellValue::Text(id.into())))
        .unwrap();
    gui.select_row(target, &ComponentKey(key.into()), row)
        .unwrap();
    gui.settle().unwrap();
}

fn focus(gui: &mut RealOsGuiTest, window: WindowId) -> bool {
    if gui.request_focus(window, true).is_err() {
        return false;
    }
    for _ in 0..30 {
        gui.settle().unwrap();
        let foreground = gui.os_foreground_state(window).unwrap();
        if foreground.target_os_handle.is_some()
            && foreground.is_target
            && gui.window_focused(window)
        {
            println!("controller-real-focus: window {window} actual HWND foreground");
            return true;
        }
    }
    false
}

fn exercise(
    gui: &mut RealOsGuiTest,
    ids: &[WindowId],
    requests: &mpsc::Sender<Request>,
    info: &FixtureInfo,
) -> bool {
    let [main, secondary] = ids else {
        panic!("two distinct native windows");
    };
    assert_ne!(main, secondary);
    if !settle_until(
        gui,
        |g| {
            ids.iter()
                .all(|id| g.window_events(*id).contains(&WindowLifecycleEvent::Ready))
        },
        30,
    )
    .unwrap()
        || !focus(gui, *main)
    {
        return false;
    }
    let target = gui
        .resolve_target(&TargetQuery::new(*main, synvelis_app::main_view_instance()))
        .unwrap();
    let initial = read(requests);
    let before = rows(&initial, "controller.map.mappings");
    let rev = revision_from_spec(&initial);
    let Some(ComponentSpec::Tabs(tabs)) = component(&initial.root, "screen.tabs") else {
        panic!("product tabs");
    };
    let tab = tabs
        .tabs
        .iter()
        .position(|tab| tab.key.0 == "tab.controller_map")
        .unwrap();
    gui.select_tab(&target, &ComponentKey("screen.tabs".into()), tab)
        .unwrap();
    gui.settle().unwrap();
    choose(gui, &target, requests, "controller.learn.sources", &info.a);
    choose(gui, &target, requests, "controller.learn.targets", &info.tb);
    gui.invoke(&target, &ComponentKey("controller.learn.begin".into()))
        .unwrap();
    gui.settle().unwrap();
    let pending = read(requests);
    assert!(label(&pending, "controller.learn.status").contains(&info.tb));
    assert!(component(&pending.root, "controller.learn.review").is_none());
    assert_eq!(revision_from_spec(&pending), rev);
    inject_cc(requests);
    gui.settle().unwrap();
    let candidate = read(requests);
    assert!(label(&candidate, "controller.learn.review").contains("MIDI1 Ch 3 CC 74"));
    assert!(label(&candidate, "controller.learn.conflict").contains(&info.ma));
    assert_eq!(rows(&candidate, "controller.map.mappings"), before);
    if !focus(gui, *secondary) {
        return false;
    }
    assert!(!gui.window_os_foreground(*main).unwrap());
    let focused = read(requests);
    assert!(label(&focused, "controller.learn.status").contains(&info.tb));
    assert_eq!(revision_from_spec(&focused), rev);
    assert_eq!(rows(&focused, "controller.map.mappings"), before);
    if !focus(gui, *main) {
        return false;
    }
    assert!(!gui.window_os_foreground(*secondary).unwrap());
    gui.invoke(&target, &ComponentKey("controller.learn.replace".into()))
        .unwrap();
    gui.settle().unwrap();
    let replaced = read(requests);
    let after = rows(&replaced, "controller.map.mappings");
    assert_eq!(revision_from_spec(&replaced), rev + 1);
    assert!(row_for(&after, &info.ma)[3].contains(&info.tb));
    assert_eq!(row_for(&after, &info.mb), row_for(&before, &info.mb));
    gui.invoke(&target, &ComponentKey("project.undo".into()))
        .unwrap();
    gui.settle().unwrap();
    assert_eq!(rows(&read(requests), "controller.map.mappings"), before);
    true
}

#[test]
#[ignore = "requires an interactive Windows real-window runner"]
fn real_windows_foreground_learn_retains_fixed_target_and_one_undo() {
    let (requests_tx, requests_rx) = mpsc::channel();
    let (info_tx, info_rx) = mpsc::channel();
    let entered = std::cell::Cell::new(false);
    let outcome = RealOsGuiTest::run_with_app(
        RealWindowOptions::default(),
        move |driver| setup(driver, requests_rx, &info_tx),
        |gui, ids| {
            entered.set(true);
            let info = info_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            exercise(gui, ids, &requests_tx, &info)
        },
    );
    match outcome {
        Ok(true) => println!(
            "CONTROLLER_LEARN_REAL_WINDOW: PASS real Windows HWND focus; semantic UI, RF mock MIDI"
        ),
        Ok(false) => println!(
            "CONTROLLER_LEARN_REAL_WINDOW: NOT_RUN interactive HWND foreground unavailable"
        ),
        Err(error) if !entered.get() => println!(
            "CONTROLLER_LEARN_REAL_WINDOW: NOT_RUN real OS session startup failed: {error}"
        ),
        Err(error) => panic!("actual real-window session failed after startup: {error}"),
    }
}

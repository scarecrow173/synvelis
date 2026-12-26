//! Real Windows window and actual same App output setup. Semantic GUI
//! actions and two RF mock outputs, never an unreserved system MIDI port.
use super::*;
use ruviform_ui::UiError;
use ruviform_ui_gpui::{RealOsGuiTest, RealWindowOptions, WindowLifecycleEvent};
use ruviform_ui_test::{SemanticGuiTest, TargetQuery, settle_until};
use std::sync::mpsc;
use synvelis_app::{MountSpec, PendingMount};

#[path = "real_window/pointer.rs"]
mod pointer;

struct Info {
    source: String,
    sinks: Sinks,
    inputs: [MockPort; 2],
}

struct CallbackFixture {
    _root: Scratch,
    control: synvelis_app::SessionRoutingControl,
    callback: synvelis_app::SessionRoutingCallback,
}

impl CallbackFixture {
    fn tick(&mut self) {
        let _ = self.control.pump_prefetch();
        self.callback.process(BLOCK).unwrap();
    }
}

fn setup(
    driver: &mut ruviform_ui_gpui::GpuiDriver,
    requests: mpsc::Receiver<mpsc::Sender<ViewSpec>>,
    info: &mpsc::Sender<Info>,
) -> Result<impl FnMut(DriverEvent, &mut dyn WindowDriver) + 'static + use<>, UiError> {
    let (f, sinks) = configured(DomainFixture::new(AutomationMode::Off));
    info.send(Info {
        source: f.a.to_tagged(),
        sinks,
        inputs: [f.pa.clone(), f.pb.clone()],
    })
    .unwrap_or_else(|_| panic!("native output observer"));
    let mut callback_fixture = CallbackFixture {
        _root: f.root,
        control: f.control,
        callback: f.callback,
    };
    let state = f.app.main_screen_cell();
    let vcs = f.app.vcs_screen_cell();
    let autx = f.app.automation_screen_cell();
    let host = mount_main_view(&f.app.attach_epoch_allocator(), &state.borrow()).unwrap();
    let window = driver.create_mounted_window(&WindowSpec::default(), host)?;
    let mounts = Rc::new(RefCell::new(vec![PendingMount {
        window,
        view_id: main_view_id(),
        targets: main_view_targets(),
        spec_kind: MountSpec::Main,
        attached: false,
    }]));
    let mut shell = NativeShell::new(f.app, Duration::from_millis(16)).unwrap();
    shell.install_runtime_mounts(mounts.clone(), state.clone(), vcs.clone(), autx.clone());
    let mut applied = state.borrow().clone();
    Ok(move |event: DriverEvent, driver: &mut dyn WindowDriver| {
        let ready = matches!(&event, DriverEvent::Windowed { window: actual, event: WindowLifecycle::Ready } if *actual == window);
        let request = if matches!(event, DriverEvent::Tick) {
            callback_fixture.tick();
            requests.try_recv().ok()
        } else {
            None
        };
        shell.handle(event, driver);
        let current = state.borrow().clone();
        let changed = current != applied;
        let mut mounts = mounts.borrow_mut();
        for mount in mounts.iter_mut() {
            let newly_ready = !mount.attached && ready;
            if newly_ready {
                shell
                    .attach_view(driver, mount.window, &mount.view_id, &mount.targets)
                    .unwrap();
                mount.attached = true;
            }
            if mount.attached && (newly_ready || changed) {
                let spec = mount
                    .spec(&state.borrow(), &vcs.borrow(), &autx.borrow())
                    .unwrap();
                driver.update_mounted_window(mount.window, spec).unwrap();
            }
        }
        applied = current;
        if let Some(reply) = request {
            let _ = reply.send(main_screen_spec(&applied));
        }
    })
}

fn read(requests: &mpsc::Sender<mpsc::Sender<ViewSpec>>) -> ViewSpec {
    let (tx, rx) = mpsc::channel();
    requests.send(tx).unwrap();
    rx.recv_timeout(Duration::from_secs(10))
        .expect("native mounted output projection")
}

fn select(
    gui: &mut RealOsGuiTest,
    target: &ruviform_ui_test::ScenarioTarget,
    requests: &mpsc::Sender<mpsc::Sender<ViewSpec>>,
    key: &str,
    id: &str,
) {
    let spec = read(requests);
    let Some(ComponentSpec::Table(table)) = component(&spec.root, key) else {
        panic!("current output table")
    };
    let row = table
        .rows
        .iter()
        .position(|row| row[0] == Some(CellValue::Text(id.into())))
        .unwrap();
    gui.select_row(target, &ComponentKey(key.into()), row)
        .unwrap();
    gui.settle().unwrap();
}

fn invoke(gui: &mut RealOsGuiTest, target: &ruviform_ui_test::ScenarioTarget, key: &str) {
    gui.invoke(target, &ComponentKey(key.into())).unwrap();
    gui.settle().unwrap();
}

fn exercise(
    gui: &mut RealOsGuiTest,
    ids: &[WindowId],
    requests: &mpsc::Sender<mpsc::Sender<ViewSpec>>,
    info: &Info,
) -> bool {
    let [window] = ids else {
        panic!("one native output-selector window")
    };
    if !settle_until(
        gui,
        |g| {
            g.window_events(*window)
                .contains(&WindowLifecycleEvent::Ready)
        },
        30,
    )
    .unwrap()
        || gui.request_focus(*window, true).is_err()
        || !settle_until(
            gui,
            |g| {
                let foreground = g.os_foreground_state(*window).unwrap();
                foreground.target_os_handle.is_some()
                    && foreground.is_target
                    && g.window_focused(*window)
            },
            30,
        )
        .unwrap()
    {
        return false;
    }
    let target = gui
        .resolve_target(&TargetQuery::new(
            *window,
            synvelis_app::main_view_instance(),
        ))
        .unwrap();
    let initial = read(requests);
    let revision = label(&initial, "controller.map.status")
        .split_once(" — ")
        .unwrap()
        .0
        .to_owned();
    let Some(ComponentSpec::Tabs(tabs)) = component(&initial.root, "screen.tabs") else {
        panic!("native product tabs")
    };
    let tab = tabs
        .tabs
        .iter()
        .position(|tab| tab.key.0 == "tab.controller_map")
        .unwrap();
    gui.select_tab(&target, &ComponentKey("screen.tabs".into()), tab)
        .unwrap();
    gui.settle().unwrap();
    assert_eq!(info.sinks.calls.load(Ordering::Relaxed), 0);
    invoke(gui, &target, "controller.output.show");
    assert_eq!(info.sinks.calls.load(Ordering::Relaxed), 0);
    invoke(gui, &target, "controller.output.list");
    select(
        gui,
        &target,
        requests,
        "controller.output.sources",
        &info.source,
    );
    select(gui, &target, requests, "controller.output.ports", "out-b");
    unopened(&info.sinks);
    invoke(gui, &target, "controller.output.cancel-choice");
    unopened(&info.sinks);
    select(gui, &target, requests, "controller.output.ports", "out-b");
    invoke(gui, &target, "controller.output.connect");
    assert!(settle_until(gui, |_| info.sinks.b.sent_count() == 1, 30).unwrap());
    assert!(!info.sinks.a.is_open() && info.sinks.b.is_open());
    assert_eq!(info.sinks.b.sent_events(), vec![expected()]);
    assert_eq!(info.sinks.a.sent_count(), 0);
    invoke(gui, &target, "controller.output.disconnect");
    assert!(info.sinks.b.is_closed());
    invoke(gui, &target, "controller.output.back");
    let final_view = read(requests);
    assert!(label(&final_view, "controller.map.status").starts_with(&revision));
    true
}

#[test]
#[ignore = "requires interactive Windows real-window runner; RF mock MIDI outputs only"]
fn real_windows_feedback_output_selector_uses_current_mounted_consent_and_mock_sink() {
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
            "CONTROLLER_OUTPUT_REAL_WINDOW: PASS Windows HWND foreground, mounted semantic selector, two RF mock sinks, physical WinMM NotRun"
        ),
        Ok(false) => println!(
            "CONTROLLER_OUTPUT_REAL_WINDOW: NOT_RUN interactive HWND foreground unavailable"
        ),
        Err(error) if !entered.get() => println!(
            "CONTROLLER_OUTPUT_REAL_WINDOW: NOT_RUN native session startup failed: {error}"
        ),
        Err(error) => panic!("actual native output setup failed after startup: {error}"),
    }
}

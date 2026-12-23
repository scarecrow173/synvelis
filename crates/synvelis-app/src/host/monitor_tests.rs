//! The real `NativeShell` → workspace `WindowHandle` topology path. The
//! `WindowDriver` is deterministic here; these are not OS/DPI measurements.

use std::time::Duration;

use ruviform_ui::ipc::Intent;
use ruviform_ui::window::{MonitorInfo, WindowHandle};
use ruviform_ui::{BackendReport, DriverEvent, WindowLifecycle};
use ruviform_ui_test::FakeDriver;

use crate::{NativeShell, SynvelisApp};

fn display(name: Option<&str>, x: i32, width: u32, scale_factor: f64) -> MonitorInfo {
    MonitorInfo {
        name: name.map(str::to_owned),
        width,
        height: 1080,
        x,
        y: -100,
        scale_factor,
    }
}

type DisplayFacts = (Option<String>, i32, i32, u32, u32, u64);

fn facts(host: &super::ShellWindowHost) -> Vec<DisplayFacts> {
    host.monitors()
        .into_iter()
        .map(|m| {
            (
                m.name,
                m.x,
                m.y,
                m.width,
                m.height,
                m.scale_factor.to_bits(),
            )
        })
        .collect()
}

#[test]
fn native_shell_delivers_driver_display_inventory_to_the_workspace_port() {
    let app = SynvelisApp::new(BackendReport::available("gpui", "test".to_owned()));
    let port = app.workspace().host.fresh_for_project();
    assert!(port.monitors().is_empty());
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    let mut driver = FakeDriver::new();
    let window = shell.open_main(&mut driver).unwrap();
    driver.set_monitors(vec![
        display(Some("secondary"), -2560, 2560, 1.5),
        display(None, 0, 1920, 1.0),
    ]);
    shell.handle(
        DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Ready,
        },
        &mut driver,
    );
    assert_eq!(
        facts(&port),
        [
            (
                Some("secondary".to_owned()),
                -2560,
                -100,
                2560,
                1080,
                1.5_f64.to_bits()
            ),
            (None, 0, -100, 1920, 1080, 1.0_f64.to_bits()),
        ]
    );

    // A previously returned snapshot is not a mutable alias.
    let first = port.monitors();
    driver.set_monitors(vec![display(Some("secondary"), 0, 2560, 1.25)]);
    shell.handle(
        DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Moved { x: 30, y: 20 },
        },
        &mut driver,
    );
    assert_eq!(
        facts(&port),
        [(
            Some("secondary".to_owned()),
            0,
            -100,
            2560,
            1080,
            1.25_f64.to_bits()
        )]
    );
    assert_eq!(first[0].x, -2560);
    // A display may disappear without any window move. An ordinary
    // product action observes the empty snapshot rather than stale data.
    driver.set_monitors(Vec::new());
    shell.handle(
        DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Action(Intent::new(
                "info",
                "syn.app.info",
                serde_json::json!({}),
            )),
        },
        &mut driver,
    );
    assert!(port.monitors().is_empty());
}

#[test]
fn new_and_reopened_projects_keep_the_process_display_source_not_old_window_state() {
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test".to_owned()));
    let original = app.workspace().host.fresh_for_project();
    *original.displays.borrow_mut() = vec![display(Some("current"), -1920, 1920, 1.0)];
    let path = synvelis_test_support::test_tmp_dir()
        .join(format!("syn177-monitors-{}", std::process::id()));
    let path_str = path.to_str().unwrap();
    app.workspace_mut().host.exit();
    app.project_new(path_str, Some("monitors")).unwrap();
    assert!(!app.workspace().host.exited());
    assert_eq!(facts(&app.workspace().host), facts(&original));
    app.workspace_mut().host.exit();
    app.project_open(path_str).unwrap();
    assert!(!app.workspace().host.exited());
    *original.displays.borrow_mut() = vec![display(None, 0, 1024, 1.25)];
    assert_eq!(
        facts(&app.workspace().host),
        [(None, 0, -100, 1024, 1080, 1.25_f64.to_bits())]
    );
    std::fs::remove_dir_all(path).unwrap();
}

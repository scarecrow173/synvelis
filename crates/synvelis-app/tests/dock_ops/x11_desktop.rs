//! RF measured desktop qualification against two actual Synvelis windows.
//! Existing X11 tools observe and move only this isolated test's own clients.
//! No Dock transfer, pointer gesture or product window-default change.

use std::cell::RefCell;
use std::process::{self, Command};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ruviform_ui::{
    BackendReport, DriverEvent, LogicalPosition, LogicalSize, UiError, WindowDriver, WindowId,
    WindowLifecycle, WindowSpec, view::ComponentKey,
};
use ruviform_ui_gpui::{
    DockDesktop, GpuiDriver, OsWindowGeometry, RealOsGuiTest, RealWindowOptions,
};
use ruviform_ui_test::golden::RgbaImage;
use ruviform_ui_test::{SemanticGuiTest, TargetQuery, settle_until};
use synvelis_app::{
    MountSpec, NativeShell, PendingMount, SynvelisApp, main_view_id, main_view_instance,
    main_view_targets, mount_main_view, mount_secondary_view, secondary_view_id,
    secondary_view_instance, secondary_view_targets,
};

const MAIN: &str = "Synvelis X11 measured Main";
const SECONDARY: &str = "Synvelis X11 measured Transport Deck";

#[derive(Default)]
struct Signals {
    requested: bool,
    measured: Option<Result<DockDesktop, String>>,
    owners: [Option<WindowId>; 2],
}

type Shared = Arc<Mutex<Signals>>;
type RealHandler = Box<dyn FnMut(DriverEvent, &mut dyn WindowDriver)>;

fn fixture_window(title: &str, size: (u32, u32), origin: (i32, i32)) -> WindowSpec {
    WindowSpec {
        title: title.to_owned(),
        logical_size: LogicalSize::new(size.0, size.1),
        position: Some(LogicalPosition::new(origin.0, origin.1)),
        ..WindowSpec::default()
    }
}

fn floating_template() -> WindowSpec {
    WindowSpec {
        title: "Synvelis X11 measured floating template".into(),
        logical_size: LogicalSize::new(480, 320),
        ..WindowSpec::default()
    }
}

fn setup(driver: &mut GpuiDriver, signals: Shared) -> Result<RealHandler, UiError> {
    let app = SynvelisApp::new(BackendReport::available("gpui", "x11-dock-measure".into()));
    let state = app.main_screen_cell();
    let vcs = app.vcs_screen_cell();
    let autx = app.automation_screen_cell();
    let epochs = app.attach_epoch_allocator();
    let main_host = mount_main_view(&epochs, &state.borrow()).unwrap();
    let secondary_host = mount_secondary_view(&epochs, &state.borrow()).unwrap();
    let main =
        driver.create_mounted_window(&fixture_window(MAIN, (720, 540), (40, 80)), main_host)?;
    let secondary = driver.create_mounted_window(
        &fixture_window(SECONDARY, (600, 400), (1000, 80)),
        secondary_host,
    )?;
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
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    shell.install_runtime_mounts(Rc::clone(&mounts), state, vcs, autx);
    let gpui = driver.clone();
    Ok(Box::new(
        move |event: DriverEvent, driver: &mut dyn WindowDriver| {
            let tick = matches!(&event, DriverEvent::Tick);
            let ready = match &event {
                DriverEvent::Windowed {
                    window,
                    event: WindowLifecycle::Ready,
                } => Some(*window),
                _ => None,
            };
            shell.handle(event, &mut *driver);
            for mount in mounts
                .borrow_mut()
                .iter_mut()
                .filter(|m| !m.attached && Some(m.window) == ready)
            {
                shell
                    .attach_view(driver, mount.window, &mount.view_id, &mount.targets)
                    .unwrap();
                mount.attached = true;
            }
            let mut signal = signals.lock().unwrap();
            signal.owners = [
                shell.view_window(&main_view_id()),
                shell.view_window(&secondary_view_id()),
            ];
            if tick && std::mem::take(&mut signal.requested) {
                let result = gpui
                    .refresh_x11_dock_desktop(Some(floating_template()))
                    .map_err(|e| e.to_string());
                assert!(gpui.dock_preview().is_none(), "no drag was supplied");
                assert!(signal.measured.replace(result).is_none());
            }
        },
    ))
}

fn text_command(tool: &str, args: &[&str]) -> String {
    let output = Command::new(tool).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{tool} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn property<'a>(text: &'a str, name: &str) -> &'a str {
    text.lines()
        .find(|line| line.starts_with(name))
        .and_then(|line| line.split_once(" = "))
        .map_or_else(
            || panic!("missing {name}: {text}"),
            |(_, value)| value.trim(),
        )
}

fn owned_xid(title: &str) -> String {
    let clients = text_command("xprop", &["-root", "_NET_CLIENT_LIST"]);
    let hits: Vec<_> = clients
        .split_whitespace()
        .map(|word| word.trim_end_matches(','))
        .filter(|word| word.starts_with("0x"))
        .filter(|id| {
            let props = text_command("xprop", &["-id", id, "_NET_WM_PID", "_NET_WM_NAME"]);
            props.lines().any(|line| {
                line.starts_with("_NET_WM_PID")
                    && line.split_once(" = ").is_some_and(|(_, val)| {
                        val.trim().parse::<u32>().ok() == Some(process::id())
                    })
            }) && props.lines().any(|line| {
                line.starts_with("_NET_WM_NAME")
                    && line
                        .split_once(" = ")
                        .is_some_and(|(_, val)| val.trim().trim_matches('"') == title)
            })
        })
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "unique actual client named {title}: {clients}"
    );
    hits[0].to_owned()
}

fn number(text: &str, field: &str) -> i32 {
    text.lines()
        .find_map(|line| line.trim().strip_prefix(field))
        .unwrap_or_else(|| panic!("missing {field}: {text}"))
        .trim()
        .parse()
        .unwrap()
}

fn client(id: &str) -> OsWindowGeometry {
    let info = text_command("xwininfo", &["-id", id]);
    assert!(info.contains("Map State: IsViewable"));
    OsWindowGeometry {
        origin_x: number(&info, "Absolute upper-left X:"),
        origin_y: number(&info, "Absolute upper-left Y:"),
        width: u32::try_from(number(&info, "Width:")).unwrap(),
        height: u32::try_from(number(&info, "Height:")).unwrap(),
        scale_factor: 1.0,
    }
}

fn work_area() -> OsWindowGeometry {
    let info = text_command("xprop", &["-root", "_NET_CURRENT_DESKTOP", "_NET_WORKAREA"]);
    let current: usize = property(&info, "_NET_CURRENT_DESKTOP").parse().unwrap();
    let areas: Vec<i32> = property(&info, "_NET_WORKAREA")
        .split(',')
        .map(|v| v.trim().parse().unwrap())
        .collect();
    let start = current.checked_mul(4).unwrap();
    let [x, y, width, height] = <[i32; 4]>::try_from(&areas[start..start + 4]).unwrap();
    OsWindowGeometry {
        origin_x: x,
        origin_y: y,
        width: u32::try_from(width).unwrap(),
        height: u32::try_from(height).unwrap(),
        scale_factor: 1.0,
    }
}

fn sample(gui: &mut RealOsGuiTest, signals: &Shared) -> Result<DockDesktop, String> {
    {
        let mut signal = signals.lock().unwrap();
        assert!(signal.measured.is_none());
        signal.requested = true;
    }
    assert!(
        settle_until(gui, |_| signals.lock().unwrap().measured.is_some(), 100).unwrap(),
        "measured desktop owner turn"
    );
    signals.lock().unwrap().measured.take().unwrap()
}

fn separate(first: OsWindowGeometry, second: OsWindowGeometry) -> bool {
    let ends_before = |a: i32, len: u32, b: i32| i64::from(a) + i64::from(len) <= i64::from(b);
    ends_before(first.origin_x, first.width, second.origin_x)
        || ends_before(second.origin_x, second.width, first.origin_x)
        || ends_before(first.origin_y, first.height, second.origin_y)
        || ends_before(second.origin_y, second.height, first.origin_y)
}

fn actual_pixels(xid: &str, geometry: OsWindowGeometry) {
    let output = Command::new("import")
        .args(["-window", xid, "-define", "png:color-type=6", "png:-"])
        .output()
        .unwrap();
    assert!(output.status.success(), "actual XID PNG capture");
    let image = RgbaImage::from_png(&output.stdout).unwrap();
    assert_eq!(
        (image.width(), image.height()),
        (geometry.width, geometry.height)
    );
    let (pixels, remainder) = image.pixels().as_chunks::<4>();
    assert_eq!(remainder, [0_u8; 0]);
    let first = pixels.first().expect("nonempty actual client pixels");
    assert!(pixels.iter().filter(|p| p[..3] != first[..3]).count() > 64);
}

fn assert_desktop(
    gui: &mut RealOsGuiTest,
    signals: &Shared,
    windows: [WindowId; 2],
    xids: [&str; 2],
) -> [OsWindowGeometry; 2] {
    let independent = xids.map(client);
    assert!(separate(independent[0], independent[1]));
    let desktop = sample(gui, signals).expect("actual nonoverlapping measured desktop");
    assert_eq!(desktop.clients.len(), 2);
    for ((window, actual), xid) in windows.into_iter().zip(independent).zip(xids) {
        assert_eq!(desktop.clients[&window], actual);
        assert_eq!(gui.window_geometry(window).unwrap(), actual);
        actual_pixels(xid, actual);
    }
    let [work] = desktop.work_areas.as_slice() else {
        panic!("one measured work area")
    };
    let independent_work = work_area();
    assert_eq!(work.physical, independent_work);
    assert_eq!(
        work.logical_origin,
        LogicalPosition::new(independent_work.origin_x, independent_work.origin_y)
    );
    assert_eq!(desktop.floating, Some(floating_template()));
    assert_eq!(signals.lock().unwrap().owners, windows.map(Some));
    eprintln!(
        "actual XIDs {xids:?}, distinct clients {independent:?}, EWMH work area {independent_work:?}"
    );
    independent
}

fn move_fixture(xid: &str, origin_x: i32, origin_y: i32) {
    text_command(
        "xdotool",
        &[
            "windowmove",
            xid,
            &origin_x.to_string(),
            &origin_y.to_string(),
        ],
    );
}

fn arrange_fixture(gui: &mut RealOsGuiTest, signals: &Shared, xids: [&str; 2]) {
    let actual = xids.map(client);
    let area = work_area();
    eprintln!(
        "owned fixture initial XIDs {xids:?}, PID {}, clients {actual:?}, work area {area:?}",
        process::id()
    );
    if !separate(actual[0], actual[1]) {
        let error = sample(gui, signals).expect_err("initial actual overlap must be refused");
        assert!(error.contains("overlap"), "{error}");
        eprintln!("initial WM placement overlap refused: {error}");
    }
    // The window manager may override the requested initial positions.
    // This is explicit arrangement of the two owned test windows, not a
    // product layout assumption. Choose room from the measured extents.
    let x = area.origin_x + 32;
    let y = area.origin_y + 48;
    let second_x = x + i32::try_from(actual[0].width).unwrap() + 96;
    assert!(
        i64::from(second_x) + i64::from(actual[1].width) + 32
            <= i64::from(area.origin_x) + i64::from(area.width)
    );
    assert!(
        i64::from(y) + i64::from(actual[0].height.max(actual[1].height)) + 32
            <= i64::from(area.origin_y) + i64::from(area.height)
    );
    move_fixture(xids[0], x, y);
    move_fixture(xids[1], second_x, y);
    assert!(
        settle_until(gui, |_| separate(client(xids[0]), client(xids[1])), 100).unwrap(),
        "measured exposed test-fixture clients"
    );
    eprintln!(
        "independently measured arranged clients {:?}",
        xids.map(client)
    );
}

fn exercise(gui: &mut RealOsGuiTest, windows: &[WindowId], signals: &Shared) {
    let [main, secondary] = <[WindowId; 2]>::try_from(windows).unwrap();
    let windows = [main, secondary];
    let mut main_query = TargetQuery::new(main, main_view_instance());
    main_query.component = Some(ComponentKey("project.save".into()));
    let mut secondary_query = TargetQuery::new(secondary, secondary_view_instance());
    secondary_query.component = Some(ComponentKey("transport2.play".into()));
    let main_pin = gui.resolve_target(&main_query).unwrap();
    let secondary_pin = gui.resolve_target(&secondary_query).unwrap();
    let main_xid = owned_xid(MAIN);
    let secondary_xid = owned_xid(SECONDARY);
    assert_ne!(main_xid, secondary_xid);
    let xids = [main_xid.as_str(), secondary_xid.as_str()];
    arrange_fixture(gui, signals, xids);
    let initial = assert_desktop(gui, signals, windows, xids);

    // Intentional overlap in the owned fixture only. Confirm actual client
    // geometry independently before asking the adapter to reject it.
    move_fixture(xids[1], initial[0].origin_x + 40, initial[0].origin_y + 40);
    assert!(
        settle_until(gui, |_| !separate(client(xids[0]), client(xids[1])), 100).unwrap(),
        "actual overlap fault"
    );
    let error = sample(gui, signals).expect_err("overlapping actual clients must be refused");
    assert!(error.contains("overlap"), "{error}");
    assert_eq!(signals.lock().unwrap().owners, windows.map(Some));
    eprintln!("actual overlapping clients refused: {error}");

    move_fixture(xids[1], initial[1].origin_x, initial[1].origin_y);
    assert!(
        settle_until(gui, |_| separate(client(xids[0]), client(xids[1])), 100).unwrap(),
        "actual nonoverlap recovery"
    );
    assert_eq!(owned_xid(MAIN), main_xid);
    assert_eq!(owned_xid(SECONDARY), secondary_xid);
    assert_desktop(gui, signals, windows, xids);
    let final_main = gui.resolve_target(&main_query).unwrap();
    let final_secondary = gui.resolve_target(&secondary_query).unwrap();
    assert_eq!(
        (main_pin.attach_epoch, main_pin.generation),
        (final_main.attach_epoch, final_main.generation)
    );
    assert_eq!(
        (secondary_pin.attach_epoch, secondary_pin.generation),
        (final_secondary.attach_epoch, final_secondary.generation)
    );
    assert_eq!(gui.windows(), windows);
}

#[test]
#[ignore = "requires explicit isolated X11 Xvfb/Openbox measured desktop qualification"]
fn actual_product_x11_desktop_measures_distinct_clients_and_recovers_after_overlap() {
    if std::env::var_os("DISPLAY").is_none() {
        eprintln!("SYN_X11_DOCK_DESKTOP NotRun: no actual X11 display");
        return;
    }
    let signals = Shared::default();
    let setup_signals = Arc::clone(&signals);
    let mut body_ran = false;
    let outcome = RealOsGuiTest::run_with_app(
        RealWindowOptions {
            startup_settle_ticks: 120,
            ..RealWindowOptions::default()
        },
        move |driver| setup(driver, setup_signals),
        |gui, windows| {
            body_ran = true;
            exercise(gui, windows, &signals);
        },
    );
    match outcome {
        Ok(()) => eprintln!(
            "SYN_X11_DOCK_DESKTOP PASS: actual clients/work area, overlap refusal, recovery and unchanged product owners"
        ),
        Err(error) if !body_ran => eprintln!("SYN_X11_DOCK_DESKTOP NotRun: startup: {error}"),
        Err(error) => panic!("actual product session failed: {error}"),
    }
}

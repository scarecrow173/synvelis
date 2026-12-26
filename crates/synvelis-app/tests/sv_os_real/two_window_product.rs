//! Actual production Main/Secondary operations on two independent X11
//! client windows. RF's capture path reads each window's own XID;
//! real XTEST pointer input uses the existing xdotool test tooling.
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use ruviform_ui::{
    BackendReport, DriverEvent, LogicalPosition, LogicalSize, UiError, WindowDriver, WindowId,
    WindowLifecycle, WindowSpec,
    behavior::{CommandIntent, CommandPhase},
    dock::ViewInstanceId,
    view::ComponentKey,
};
use ruviform_ui_gpui::{GpuiDriver, RealOsGuiTest, RealWindowOptions, ViewMount};
use ruviform_ui_test::{
    CaptureOutcome, ScenarioTarget, SemanticGuiTest, TargetQuery, VisualGuiTest, golden::RgbaImage,
};
use synvelis_app::{
    MountSpec, NativeShell, PendingMount, SynvelisApp, main_view_id, main_view_instance,
    main_view_targets, mount_main_view, mount_secondary_view, secondary_view_id,
    secondary_view_instance, secondary_view_targets,
};
use synvelis_project::{DirectoryBundleStore, ProjectOp, ProjectStore, SnapshotEnvelope};

#[path = "../common/native_x11.rs"]
mod native_x11;

type NativeHandler = Box<dyn FnMut(DriverEvent, &mut dyn WindowDriver)>;
type ProjectOracle = Arc<Mutex<Option<serde_json::Value>>>;

fn spec(title: &str, size: (u32, u32), position: (i32, i32)) -> WindowSpec {
    WindowSpec {
        title: title.into(),
        logical_size: LogicalSize::new(size.0, size.1),
        position: Some(LogicalPosition::new(position.0, position.1)),
        ..WindowSpec::default()
    }
}

fn setup(
    driver: &mut GpuiDriver,
    bundle: &Path,
    screen_observation: &Arc<Mutex<Option<String>>>,
    expected: &ProjectOracle,
) -> Result<NativeHandler, UiError> {
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "gpui",
        ruviform_ui_gpui::version().to_string(),
    ));
    app.project_new(bundle.to_str().unwrap(), Some("Before native Save"))
        .unwrap();
    let session = app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName {
                name: "After native Save".into(),
            },
            session.revision(),
        )
        .unwrap();
    *expected.lock().unwrap() = Some(serde_json::json!({
        "project": session.project(),
        "revision": session.revision()
    }));
    let state = app.main_screen_cell();
    let vcs = app.vcs_screen_cell();
    let autx = app.automation_screen_cell();
    let main_host = mount_main_view(&app.attach_epoch_allocator(), &state.borrow()).unwrap();
    let secondary_host =
        mount_secondary_view(&app.attach_epoch_allocator(), &state.borrow()).unwrap();
    let main = driver.create_view_window(
        &spec("SV114 Main", (1120, 780), (40, 40)),
        ViewMount {
            host: main_host,
            theme: None,
        },
    )?;
    let secondary = driver.create_view_window(
        &spec("SV114 Secondary", (600, 480), (1260, 80)),
        ViewMount {
            host: secondary_host,
            theme: None,
        },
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
    shell.install_runtime_mounts(mounts.clone(), state.clone(), vcs.clone(), autx.clone());
    let mut applied = state.borrow().clone();
    let observation = Arc::clone(screen_observation);
    Ok(Box::new(move |event, driver| {
        let ready = match &event {
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Ready,
            } => Some(*window),
            _ => None,
        };
        shell.handle(event, driver);
        let current = state.borrow().clone();
        for mount in mounts.borrow_mut().iter_mut() {
            let newly_ready = !mount.attached && Some(mount.window) == ready;
            if newly_ready {
                shell
                    .attach_view(driver, mount.window, &mount.view_id, &mount.targets)
                    .unwrap();
                mount.attached = true;
            }
            if mount.attached && (newly_ready || current != applied) {
                let spec = mount.spec(&current, &vcs.borrow(), &autx.borrow()).unwrap();
                driver.update_mounted_window(mount.window, spec).unwrap();
            }
        }
        applied = current;
        observation
            .lock()
            .unwrap()
            .clone_from(&applied.transport.status);
    }))
}

fn shell(command: &str, args: &[&str]) -> String {
    let output = Command::new(command)
        .args(args)
        .output()
        .expect("existing X11 tool");
    assert!(
        output.status.success(),
        "{command} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn xid(gui: &RealOsGuiTest, window: WindowId) -> String {
    let geometry = gui
        .window_geometry(window)
        .expect("actual per-window X11 geometry");
    assert!((geometry.scale_factor - 1.0).abs() < f64::EPSILON);
    let candidates = native_x11::visible_windows()
        .into_iter()
        .filter(|entry| (entry.width, entry.height) == (geometry.width, geometry.height))
        .collect::<Vec<_>>();
    let [client] = candidates.as_slice() else {
        panic!("unique independently observed X11 window expected: {candidates:?}")
    };
    let pid = shell("xprop", &["-id", &client.id, "_NET_WM_PID"]);
    assert_eq!(
        pid.rsplit_once(" = ").unwrap().1.trim(),
        std::process::id().to_string()
    );
    println!(
        "SV114 client {window} XID {} geometry {geometry:?}",
        client.id
    );
    client.id.clone()
}

fn focus(id: &str) {
    shell("xdotool", &["windowfocus", "--sync", id]);
    let actual: u64 = shell("xdotool", &["getwindowfocus", "-f"])
        .trim()
        .parse()
        .unwrap();
    assert_eq!(
        actual,
        u64::from_str_radix(id.trim_start_matches("0x"), 16).unwrap()
    );
}

fn target(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
    component: &str,
) -> (ScenarioTarget, ComponentKey) {
    let key = ComponentKey(component.into());
    let target = gui
        .resolve_target(&TargetQuery::new(window, view).component(key.clone()))
        .unwrap();
    (target, key)
}

fn click(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
    id: &str,
    component: &str,
    command: (&str, &str, CommandPhase),
) {
    focus(id);
    gui.settle().unwrap();
    let (initial_target, key) = target(gui, window, view, component);
    let painted = gui.painted_component(&initial_target, &key).unwrap();
    assert!(painted.visible && painted.enabled, "{painted:?}");
    let rect = painted
        .bounds
        .expect("real painted Button bounds")
        .capture_physical;
    let geo = gui.window_geometry(window).unwrap();
    assert!(rect.x >= 0.0 && rect.y >= 0.0 && rect.width > 0.0 && rect.height > 0.0);
    assert!(rect.x + rect.width <= f64::from(geo.width));
    assert!(rect.y + rect.height <= f64::from(geo.height));
    let x = format!("{:.0}", f64::from(geo.origin_x) + rect.x + rect.width / 2.0);
    let y = format!(
        "{:.0}",
        f64::from(geo.origin_y) + rect.y + rect.height / 2.0
    );
    let _ = gui.drain_intents();
    shell("xdotool", &["mousemove", "--sync", &x, &y]);
    let pointer = shell("xdotool", &["getmouselocation", "--shell"]);
    let (expected_x, expected_y) = (format!("X={x}"), format!("Y={y}"));
    assert!(pointer.lines().any(|line| line == expected_x));
    assert!(pointer.lines().any(|line| line == expected_y));
    shell("xdotool", &["click", "1"]);
    gui.settle().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (target, key) = target(gui, window, view, component);
        let snapshot = gui.observe(&target, &key).unwrap();
        if snapshot.phase == command.2 {
            break;
        }
        assert!(
            !matches!(
                snapshot.phase,
                CommandPhase::Rejected
                    | CommandPhase::Unsupported
                    | CommandPhase::Timeout
                    | CommandPhase::Stale
            ),
            "real product action failed: {snapshot:?}"
        );
        assert!(
            Instant::now() < deadline,
            "real product receipt not delivered: {snapshot:?}"
        );
        gui.settle().unwrap();
    }
    let intents = gui.drain_intents();
    let relevant: Vec<_> = intents
        .iter()
        .filter(|intent| {
            matches!(&intent.intent, CommandIntent::Action {target,action,..}
            if target == command.0 && action == command.1)
        })
        .collect();
    let [intent] = relevant.as_slice() else {
        panic!("exactly one action must reach the product: {intents:?}");
    };
    let owner = if view == main_view_instance() {
        "view-1"
    } else {
        "view-2"
    };
    assert!(
        matches!(&intent.intent, CommandIntent::Action { origin_view,.. }
        if origin_view.as_deref() == Some(owner))
    );
    assert!(intent.expect_receipt);
    println!(
        "SV114 XTEST {component} {id} cursor={x}/{y}, product receipt {:?}; {intents:?}",
        command.2
    );
}

fn capture(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
    stage: &str,
) -> RgbaImage {
    let target = gui.resolve_target(&TargetQuery::new(window, view)).unwrap();
    let CaptureOutcome::Captured(image) = gui.capture_frame(&target).unwrap() else {
        panic!("real X11 capture not available at {stage}")
    };
    let meta = gui.last_capture_meta().unwrap();
    let geometry = gui.window_geometry(window).unwrap();
    assert_eq!(meta.backend, "x11-getimage");
    assert_eq!(
        (image.width(), image.height()),
        (geometry.width, geometry.height)
    );
    let (pixels, tail) = image.pixels().as_chunks::<4>();
    assert_eq!(tail, b"");
    let first = pixels.first().expect("nonempty actual window");
    assert!(pixels.iter().any(|pixel| pixel != first));
    println!("SV114 {stage}: {meta:?}");
    if let Some(directory) = std::env::var_os("SYNVELIS_TWO_WINDOW_REAL_EVIDENCE") {
        let directory = PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join(format!("{stage}.png")),
            image.to_png().unwrap(),
        )
        .unwrap();
    }
    image
}

fn wait_status(gui: &mut RealOsGuiTest, observation: &Mutex<Option<String>>, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while observation.lock().unwrap().as_deref() != Some(expected) {
        assert!(
            Instant::now() < deadline,
            "product transport state did not become {expected}: {:?}",
            observation.lock().unwrap()
        );
        gui.settle().unwrap();
    }
    println!("SV114 real App shared transport state={expected}");
}

fn snapshot(bundle: &Path) -> (String, SnapshotEnvelope, Vec<u8>) {
    let store = DirectoryBundleStore::open_existing(bundle).unwrap();
    let head = store.head().unwrap().expect("saved HEAD");
    let raw = store.read_snapshot(&head).unwrap();
    let envelope = serde_json::from_slice(&raw).unwrap();
    (head, envelope, raw)
}

fn verify_saved(
    bundle: &Path,
    old_head: &str,
    old: &SnapshotEnvelope,
    old_raw: &[u8],
    expected: &ProjectOracle,
) {
    let (head, new, _) = snapshot(bundle);
    assert_ne!(old_head, head);
    assert_eq!(new.project.name, "After native Save");
    assert_eq!(new.project_id, old.project_id);
    assert_eq!(new.revision.0, old.revision.0 + 1);
    assert_eq!(
        serde_json::json!({"project":new.project,"revision":new.revision}),
        expected.lock().unwrap().clone().unwrap()
    );
    assert_eq!(
        DirectoryBundleStore::open_existing(bundle)
            .unwrap()
            .read_snapshot(old_head)
            .unwrap(),
        old_raw
    );
    println!(
        "SV114 old HEAD immutable; current {head} revision {}",
        new.revision.0
    );
}

fn exercise(
    gui: &mut RealOsGuiTest,
    windows: &[WindowId],
    observation: &Mutex<Option<String>>,
    expected: &ProjectOracle,
    bundle: &Path,
) {
    let [main, secondary] = windows else {
        panic!("two native product windows")
    };
    let main_xid = xid(gui, *main);
    let secondary_xid = xid(gui, *secondary);
    assert_ne!(main_xid, secondary_xid);
    let (old_head, old, old_raw) = snapshot(bundle);
    assert_eq!(old.project.name, "Before native Save");
    wait_status(gui, observation, "Stopped");
    // Select the existing Transport tab as setup; the acceptance claims
    // real pointer input only for the three subsequent Button actions.
    let (main_tab, key) = target(gui, *main, main_view_instance(), "screen.tabs");
    gui.select_tab(&main_tab, &key, 1).unwrap();
    gui.settle().unwrap();
    focus(&main_xid);
    shell("xdotool", &["mousemove", "--sync", "0", "0"]);
    gui.settle().unwrap();
    let main_stopped = capture(gui, *main, main_view_instance(), "main-stopped");
    let secondary_stopped = capture(
        gui,
        *secondary,
        secondary_view_instance(),
        "secondary-stopped",
    );
    assert_ne!(
        (main_stopped.width(), main_stopped.height()),
        (secondary_stopped.width(), secondary_stopped.height())
    );

    click(
        gui,
        *secondary,
        secondary_view_instance(),
        &secondary_xid,
        "transport2.play",
        ("transport", "play", CommandPhase::Applied),
    );
    wait_status(gui, observation, "Playing");
    focus(&main_xid);
    shell("xdotool", &["mousemove", "--sync", "0", "0"]);
    gui.settle().unwrap();
    let main_playing = capture(gui, *main, main_view_instance(), "main-playing");
    let secondary_playing = capture(
        gui,
        *secondary,
        secondary_view_instance(),
        "secondary-playing",
    );
    assert!(
        main_stopped.pixels() != main_playing.pixels(),
        "main rendering did not refresh"
    );
    assert!(
        secondary_stopped.pixels() != secondary_playing.pixels(),
        "secondary rendering did not refresh"
    );
    assert_eq!(snapshot(bundle).0, old_head);

    click(
        gui,
        *main,
        main_view_instance(),
        &main_xid,
        "transport.stop",
        ("transport", "stop", CommandPhase::Applied),
    );
    wait_status(gui, observation, "Stopped");
    let _ = capture(gui, *main, main_view_instance(), "main-restored");
    let _ = capture(
        gui,
        *secondary,
        secondary_view_instance(),
        "secondary-restored",
    );
    assert_eq!(snapshot(bundle).0, old_head);

    // Project Save returns its actual service Result (no typed control
    // status). RF decodes an ok without status as Accepted, not Applied;
    // independent saved HEAD contents below are the completion oracle.
    click(
        gui,
        *main,
        main_view_instance(),
        &main_xid,
        "project.save",
        ("project", "save", CommandPhase::Accepted),
    );
    verify_saved(bundle, &old_head, &old, &old_raw, expected);
    let _ = capture(gui, *main, main_view_instance(), "main-saved");
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        for index in 0..100 {
            let path = synvelis_test_support::test_tmp_dir()
                .join(format!("sv114-two-window-{}-{index}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("create real X11 fixture: {error}"),
            }
        }
        panic!("could not reserve exclusive real X11 fixture directory");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires real X11 display, xwininfo, xprop, and xdotool; isolated Xvfb is sufficient"]
fn two_real_x11_windows_route_transport_and_save_to_one_project() {
    let root = Scratch::new();
    let bundle = root.0.join("project");
    let obs = Arc::new(Mutex::new(None));
    let expected = Arc::new(Mutex::new(None));
    let setup_bundle = bundle.clone();
    let (setup_obs, setup_expected) = (Arc::clone(&obs), Arc::clone(&expected));
    let outcome = RealOsGuiTest::run_with_app(
        RealWindowOptions {
            startup_settle_ticks: 600,
            ..RealWindowOptions::default()
        },
        move |driver| setup(driver, &setup_bundle, &setup_obs, &setup_expected),
        |gui, windows| exercise(gui, windows, &obs, &expected, &bundle),
    );
    outcome.expect("actual X11 production session");
    println!("SV114-X11-TWO-WINDOW verdict=PASS");
}

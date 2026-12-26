//! Windows real-OS positive slice for the existing mounted Local Folder path.
//!
//! Input is `Win32` automation injection to current measured components, not
//! manual physical input. Product `NativeShell` is the sole event responder.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::view::{ComponentKey, ComponentSpec, ViewSpec};
use ruviform_ui::{
    BackendReport, DriverEvent, LogicalPosition, LogicalSize, UiError, WindowDriver, WindowId,
    WindowLifecycle, WindowSpec,
};
use ruviform_ui_gpui::os_input::{OsInputOutcome, PreflightScope};
use ruviform_ui_gpui::{
    GpuiDriver, PaintedComponentStatus, RealOsGuiTest, RealWindowOptions, ViewMountPin,
};
use ruviform_ui_test::golden::RgbaImage;
use ruviform_ui_test::{CaptureOutcome, SemanticGuiTest, TargetQuery, VisualGuiTest, settle_until};
use sha2::{Digest as _, Sha256};
use synvelis_app::screens::{MountSpec, PendingMount, mount_library_view};
use synvelis_app::{
    NativeShell, main_screen_spec, main_view_id, main_view_instance, main_view_targets,
    mount_main_view,
};
use synvelis_workspace::{
    LibraryJobKind, LibraryJobLedger, LibraryJobState, LibraryJobTerminal, LibraryJobWire,
};

use super::{PROVIDER_TAG, instance_of, open_view, proj};
use crate::local_widget_fixture::{Fixture, SELECTED, assert_saved, imported_project};

#[path = "real_os_import/cancel_retry.rs"]
mod cancel_retry;
#[path = "real_os_import/multi_library.rs"]
mod multi_library;
#[path = "real_os_import/uia_tabs.rs"]
mod uia_tabs;

use uia_tabs::{Page, select_page};

struct LibraryApplied {
    view: ViewInstanceId,
    spec: ViewSpec,
}

#[derive(Default)]
struct Applied {
    ready: bool,
    libraries: BTreeMap<WindowId, LibraryApplied>,
}

struct Startup {
    main: WindowId,
    library: WindowId,
    view: ViewInstanceId,
    revision: u64,
    jobs: Arc<Mutex<LibraryJobLedger>>,
}

fn window_spec(title: &str) -> WindowSpec {
    WindowSpec {
        title: title.to_owned(),
        logical_size: LogicalSize::new(1000, 760),
        position: Some(LogicalPosition::new(16, 16)),
        ..WindowSpec::default()
    }
}

type RealHandler = Box<dyn FnMut(DriverEvent, &mut dyn WindowDriver)>;

fn observe_applied(mounts: &[PendingMount], shell: &NativeShell, applied: &Mutex<Applied>) {
    let mut observation = applied.lock().unwrap();
    observation.ready = mounts.iter().all(|mount| mount.attached);
    observation.libraries = mounts
        .iter()
        .filter_map(|mount| {
            let MountSpec::Library(view, spec) = &mount.spec_kind else {
                return None;
            };
            if !mount.attached || shell.view_window(&mount.view_id) != Some(mount.window) {
                return None;
            }
            Some((
                mount.window,
                LibraryApplied {
                    view: *view,
                    spec: (**spec).clone(),
                },
            ))
        })
        .collect();
}

fn setup(
    driver: &mut GpuiDriver,
    mut app: synvelis_app::SynvelisApp,
    applied: Arc<Mutex<Applied>>,
    startup: &mpsc::Sender<Startup>,
) -> Result<RealHandler, UiError> {
    let revision = app.workspace().session().revision().0;
    let name = open_view(&mut app);
    let view = instance_of(&name);
    let spec: ViewSpec = serde_json::from_value(proj(&mut app, &name)["spec"].clone()).unwrap();
    let state = app.main_screen_cell();
    let vcs = app.vcs_screen_cell();
    let automation = app.automation_screen_cell();
    let epochs = app.attach_epoch_allocator();
    let main_host = mount_main_view(&epochs, &state.borrow()).unwrap();
    let library_host = mount_library_view(&epochs, view, spec.clone()).unwrap();
    let (epoch, generation) = (library_host.attach_epoch(), library_host.generation());
    let jobs = app.workspace().library().jobs();
    let main = driver
        .create_mounted_window(&window_spec("Synvelis actual Local import Main"), main_host)?;
    let library = driver.create_mounted_window(
        &window_spec("Synvelis actual Local import Library"),
        library_host,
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
            window: library,
            view_id: name,
            targets: Vec::new(),
            spec_kind: MountSpec::Library(view, Box::new(spec)),
            attached: false,
        },
    ]));
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    shell.install_gpui_library_delivery(
        driver.clone(),
        [ViewMountPin::new(library, view, epoch, generation)],
    );
    shell.install_runtime_mounts(Rc::clone(&mounts), Rc::clone(&state), vcs, automation);
    let mut applied_main = state.borrow().clone();
    startup
        .send(Startup {
            main,
            library,
            view,
            revision,
            jobs,
        })
        .unwrap();
    Ok(Box::new(
        move |event: DriverEvent, driver: &mut dyn WindowDriver| {
            let ready = match &event {
                DriverEvent::Windowed {
                    window,
                    event: WindowLifecycle::Ready,
                } => Some(*window),
                _ => None,
            };
            shell.handle(event, &mut *driver);
            let mut mounts = mounts.borrow_mut();
            let mut newly = Vec::new();
            for (index, mount) in mounts.iter_mut().enumerate() {
                if !mount.attached && Some(mount.window) == ready {
                    shell
                        .attach_view(driver, mount.window, &mount.view_id, &mount.targets)
                        .unwrap();
                    mount.attached = true;
                    newly.push(index);
                }
            }
            let current_main = state.borrow().clone();
            if mounts[0].attached && (ready == Some(main) || current_main != applied_main) {
                applied_main = current_main;
                driver
                    .update_mounted_window(main, main_screen_spec(&applied_main))
                    .unwrap();
            }
            shell.refresh_library_mounts(&mut mounts, &newly, driver, |_, _| {
                panic!("Local Library must use acknowledged GPUI delivery")
            });
            observe_applied(&mounts, &shell, &applied);
        },
    ))
}

fn component<'a>(root: &'a ComponentSpec, key: &str) -> Option<&'a ComponentSpec> {
    if root.key().0 == key {
        return Some(root);
    }
    match root {
        ComponentSpec::Panel(panel) => panel
            .children
            .iter()
            .find_map(|child| component(child, key)),
        ComponentSpec::Split(split) => split
            .children
            .iter()
            .find_map(|child| component(child, key)),
        ComponentSpec::Tabs(tabs) => tabs.tabs.iter().find_map(|tab| component(&tab.child, key)),
        _ => None,
    }
}

fn label<'a>(spec: &'a ViewSpec, key: &str) -> Option<&'a str> {
    let ComponentSpec::Label(label) = component(&spec.root, key)? else {
        return None;
    };
    Some(&label.text)
}

fn entry_row(spec: &ViewSpec, name: &str, count: usize) -> Option<usize> {
    let ComponentSpec::Table(table) = component(&spec.root, "library.entries")? else {
        return None;
    };
    if table.rows.len() != count {
        return None;
    }
    table.rows.iter().position(|row| {
        row.first()
            .and_then(Option::as_ref)
            .is_some_and(|cell| cell.to_string() == name)
    })
}

fn wait_applied(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    observation: &Mutex<Applied>,
    check: impl Fn(&ViewSpec) -> bool,
) {
    let matched = settle_until(
        gui,
        |_| {
            let observation = observation.lock().unwrap();
            observation.ready
                && observation
                    .libraries
                    .get(&window)
                    .is_some_and(|library| check(&library.spec))
        },
        90,
    )
    .unwrap();
    assert!(
        matched,
        "actual acknowledged product Library projection did not match in {window}"
    );
}

fn focus(gui: &mut RealOsGuiTest, window: WindowId) -> Result<(), String> {
    gui.request_focus(window, true).map_err(|e| e.to_string())?;
    let matched =
        settle_until(gui, |g| g.window_os_foreground(window).unwrap_or(false), 90).unwrap();
    let foreground = gui.os_foreground_state(window).unwrap();
    if !matched
        || !foreground.is_target
        || foreground.foreground_process_id != Some(std::process::id())
    {
        return Err(format!(
            "real OS window {window} did not obtain owned foreground: {foreground:?}"
        ));
    }
    eprintln!(
        "ALIB-real foreground {foreground:?} geometry {:?}",
        gui.window_geometry(window).unwrap()
    );
    Ok(())
}

fn click(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
    name: &str,
    frac: (f64, f64),
) -> Result<(), String> {
    gui.settle().unwrap();
    let foreground = gui.os_foreground_state(window).unwrap();
    if !foreground.is_target || foreground.foreground_process_id != Some(std::process::id()) {
        return Err(format!(
            "real owned foreground lost before {name}: {foreground:?}"
        ));
    }
    let key = ComponentKey::from(name);
    let target = gui
        .resolve_target(&TargetQuery::new(window, view).component(key.clone()))
        .unwrap();
    let painted = gui.painted_component(&target, &key).unwrap();
    assert_eq!(
        painted.status,
        PaintedComponentStatus::Ready,
        "actual input target {name}: {painted:?}"
    );
    let rect = painted
        .bounds
        .expect("actual painted input bounds")
        .capture_physical;
    let geometry = gui.window_geometry(window).unwrap();
    assert!(
        rect.x >= 0.0
            && rect.y >= 0.0
            && rect.width > 0.0
            && rect.height > 0.0
            && rect.x + rect.width <= f64::from(geometry.width)
            && rect.y + rect.height <= f64::from(geometry.height),
        "actual input target {name} clips in {geometry:?}: {rect:?}"
    );
    let motion = gui.os_pointer_move_to(&target, &key, frac).unwrap();
    if let OsInputOutcome::Injected {
        commanded: Some(commanded),
        cursor: Some(cursor),
        ..
    } = &motion
    {
        if commanded.0.abs_diff(cursor.0) > 1 || commanded.1.abs_diff(cursor.1) > 1 {
            return Err(format!(
                "actual cursor did not reach measured {name}: {motion:?}"
            ));
        }
        let hwnd = foreground.target_os_handle.ok_or("missing owned HWND")?;
        eprintln!("ALIB-real pre-click {name}: {motion:?}, client {geometry:?}");
        uia_tabs::verify_owned_point(hwnd, *cursor)?;
        let current = gui.os_foreground_state(window).unwrap();
        if !current.is_target
            || current.target_os_handle != Some(hwnd)
            || current.foreground_process_id != Some(std::process::id())
        {
            return Err(format!(
                "real owned foreground changed before {name}: {current:?}"
            ));
        }
    } else {
        return Err(format!(
            "pointer injection unavailable at {name}: {motion:?}"
        ));
    }
    let down = gui.os_mouse_down(&target).unwrap();
    let up = gui.os_mouse_up(&target).unwrap();
    if !matches!(down, OsInputOutcome::Injected { .. })
        || !matches!(up, OsInputOutcome::Injected { .. })
    {
        return Err(format!(
            "actual pointer click unavailable at {name}: {down:?}, {up:?}"
        ));
    }
    eprintln!("ALIB-real pointer {name}: {motion:?} {down:?} {up:?}");
    gui.settle().unwrap();
    Ok(())
}

fn capture(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
) -> Result<RgbaImage, String> {
    let target = gui.resolve_target(&TargetQuery::new(window, view)).unwrap();
    match gui.capture_frame(&target).unwrap() {
        CaptureOutcome::Captured(image) => {
            assert!(image.pixel_count() > 0);
            let (pixels, remainder) = image.pixels().as_chunks::<4>();
            assert_eq!(remainder, [0_u8; 0]);
            let first = pixels.first().expect("nonempty real capture");
            if !pixels.iter().any(|px| px[..3] != first[..3]) {
                return Err("actual OS capture is blank".to_owned());
            }
            eprintln!("ALIB-real capture {:?}", gui.last_capture_meta());
            Ok(image)
        }
        outcome => Err(format!("actual OS capture unavailable: {outcome:?}")),
    }
}

fn browse_select(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
    observation: &Mutex<Applied>,
    name: &str,
    count: usize,
) -> Result<(), String> {
    select_page(gui, window, view, Page::Browse)?;
    click(
        gui,
        window,
        view,
        &format!("library.provider.{PROVIDER_TAG}"),
        (0.5, 0.5),
    )?;
    wait_applied(gui, window, observation, |spec| {
        label(spec, "library.providers.current").is_some_and(|s| s.contains("local fixture"))
    });
    click(gui, window, view, "library.browse.refresh", (0.5, 0.5))?;
    wait_applied(gui, window, observation, |spec| {
        entry_row(spec, name, count).is_some()
    });
    let index = entry_row(
        &observation.lock().unwrap().libraries[&window].spec,
        name,
        count,
    )
    .expect("current acknowledged row");
    // Current measured table has one header and known equal-height data rows.
    // Independent actual selected-locator receipt must identify the row;
    // no select_row shortcut or hard-coded screen pixel.
    let fraction = (f64::from(u32::try_from(index).unwrap()) + 1.5)
        / (f64::from(u32::try_from(count).unwrap()) + 1.0);
    click(gui, window, view, "library.entries", (0.25, fraction))?;
    let selected_label = format!("selected: {name}");
    wait_applied(gui, window, observation, |spec| {
        label(spec, "library.detail.selected") == Some(selected_label.as_str())
    });
    select_page(gui, window, view, Page::Details)?;
    Ok(())
}

fn pin_selected(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
    observation: &Mutex<Applied>,
) -> Result<(), String> {
    select_page(gui, window, view, Page::Details)?;
    click(gui, window, view, "library.detail.pin.button", (0.5, 0.5))?;
    wait_applied(gui, window, observation, |spec| {
        label(spec, "library.detail.pin").is_some_and(|s| s.starts_with("pin: conditional-strong "))
    });
    Ok(())
}

fn browse_pin(
    gui: &mut RealOsGuiTest,
    startup: &Startup,
    observation: &Mutex<Applied>,
) -> Result<(), String> {
    browse_select(
        gui,
        startup.library,
        startup.view,
        observation,
        "selected.wav",
        1,
    )?;
    pin_selected(gui, startup.library, startup.view, observation)
}

fn committed(gui: &mut RealOsGuiTest, startup: &Startup) -> LibraryJobWire {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        gui.settle().unwrap();
        let jobs = startup.jobs.lock().unwrap().snapshot();
        assert!(jobs.len() <= 1, "one actual import identity");
        if let Some(job) = jobs
            .into_iter()
            .next()
            .filter(|job| job.state == LibraryJobState::Done)
        {
            assert_eq!(job.kind, LibraryJobKind::ImportSubmit);
            assert_eq!(job.view, startup.view.to_string());
            assert!(
                matches!(
                    job.terminal.as_ref(),
                    Some(LibraryJobTerminal::CommittedLive { revision, reused: false, .. })
                        if *revision == startup.revision + 1
                ),
                "actual import terminal: {:?}",
                job.terminal
            );
            return job;
        }
        assert!(Instant::now() < deadline, "import did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Completion {
    job: LibraryJobWire,
    revision: u64,
    changed_pixels: usize,
    visual_detail: Option<String>,
}

fn save_actual(
    gui: &mut RealOsGuiTest,
    startup: &Startup,
    fixture: &Fixture,
    initial_head: &[u8],
    job: &LibraryJobWire,
    digest: &str,
) -> Result<(), String> {
    assert_eq!(
        fs::read(fixture.project.join("HEAD")).unwrap(),
        initial_head
    );
    focus(gui, startup.main)?;
    click(
        gui,
        startup.main,
        main_view_instance(),
        "project.save",
        (0.5, 0.5),
    )?;
    let saved = settle_until(
        gui,
        |_| fs::read(fixture.project.join("HEAD")).unwrap() != initial_head,
        90,
    )
    .unwrap();
    assert!(saved, "actual Save widget must publish HEAD");
    assert_saved(&fixture.project, job, startup.revision + 1, digest);
    Ok(())
}

fn require_client(
    gui: &RealOsGuiTest,
    window: WindowId,
    expected: (u32, u32),
) -> Result<(), String> {
    let geometry = gui.window_geometry(window).unwrap();
    if (geometry.width, geometry.height) != expected
        || geometry.scale_factor.to_bits() != 1.0_f64.to_bits()
    {
        return Err(format!(
            "actual original client {window} differs from {expected:?}@1.0: {geometry:?}"
        ));
    }
    Ok(())
}

fn actual_flow(
    gui: &mut RealOsGuiTest,
    startup: &Startup,
    observation: &Mutex<Applied>,
    fixture: &Fixture,
    digest: &str,
) -> Result<Completion, String> {
    let preflight = gui.os_input_preflight(PreflightScope::Pointer);
    if !preflight.effective {
        return Err(format!(
            "real OS pointer preflight ineffective: {preflight:?}"
        ));
    }
    wait_applied(gui, startup.library, observation, |_| true);
    require_client(gui, startup.library, (1000, 749))?;
    let initial_head = fs::read(fixture.project.join("HEAD")).unwrap();
    browse_pin(gui, startup, observation)?;
    let jobs_before = multi_library::before_jobs(gui, startup.library, startup.view)?;
    select_page(gui, startup.library, startup.view, Page::Details)?;
    let before = capture(gui, startup.library, startup.view)?;
    click(
        gui,
        startup.library,
        startup.view,
        "library.import.submit",
        (0.5, 0.5),
    )?;
    let job = committed(gui, startup);
    wait_applied(gui, startup.library, observation, |spec| {
        label(spec, "library.import.state")
            .is_some_and(|s| s.starts_with("import: committed-live "))
    });
    assert_eq!(
        fs::read(fixture.project.join("HEAD")).unwrap(),
        initial_head
    );
    let after = capture(gui, startup.library, startup.view)?;
    assert_eq!(
        (before.width(), before.height()),
        (after.width(), after.height())
    );
    let (before_pixels, before_remainder) = before.pixels().as_chunks::<4>();
    let (after_pixels, after_remainder) = after.pixels().as_chunks::<4>();
    assert_eq!(before_remainder, [0_u8; 0]);
    assert_eq!(after_remainder, [0_u8; 0]);
    let changed_pixels = before_pixels
        .iter()
        .zip(after_pixels)
        .filter(|(a, b)| a[..3] != b[..3])
        .count();
    assert!(changed_pixels > 0, "actual Library OS pixels must change");
    wait_applied(gui, startup.library, observation, |spec| {
        label(spec, "library.jobs.summary")
            .is_some_and(|s| s.contains("committed-live ") && s.contains("Save is separate"))
    });
    let jobs_changed =
        multi_library::visual_job_delta(gui, startup.library, startup.view, &jobs_before)?;
    save_actual(gui, startup, fixture, &initial_head, &job, digest)?;
    let revision = startup.revision + 1;
    Ok(Completion {
        job,
        revision,
        changed_pixels: changed_pixels + jobs_changed,
        visual_detail: None,
    })
}

fn run_case(
    fixture: Fixture,
    case: impl FnOnce(
        &mut RealOsGuiTest,
        &Startup,
        &Mutex<Applied>,
        &Fixture,
        &str,
    ) -> Result<Completion, String>,
    marker: &str,
) {
    run_case_with_publisher(fixture, None, case, marker);
}

fn run_case_with_publisher(
    fixture: Fixture,
    publisher: Option<Arc<dyn synvelis_library::BlobPublisher>>,
    case: impl FnOnce(
        &mut RealOsGuiTest,
        &Startup,
        &Mutex<Applied>,
        &Fixture,
        &str,
    ) -> Result<Completion, String>,
    marker: &str,
) {
    let fixture = Arc::new(fixture);
    let digest = format!("{:x}", Sha256::digest(SELECTED));
    let observation = Arc::new(Mutex::new(Applied::default()));
    let (tx, rx) = mpsc::channel();
    let setup_fixture = Arc::clone(&fixture);
    let setup_observation = Arc::clone(&observation);
    let mut body_ran = false;
    let result = RealOsGuiTest::run_with_app(
        RealWindowOptions {
            startup_settle_ticks: 30,
            ..RealWindowOptions::default()
        },
        move |driver| {
            let app = publisher.map_or_else(
                || setup_fixture.app(),
                |publisher| setup_fixture.app_with_publisher(publisher),
            );
            setup(driver, app, setup_observation, &tx)
        },
        |gui, ids| {
            body_ran = true;
            let startup = rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(ids, &[startup.main, startup.library]);
            case(gui, &startup, &observation, &fixture, &digest)
        },
    );
    let completion = match result {
        Ok(Ok(completion)) => completion,
        Ok(Err(detail)) => {
            eprintln!("{marker} NotRun: {detail}");
            return;
        }
        Err(error) if !body_ran => {
            eprintln!("{marker} NotRun: native startup: {error}");
            return;
        }
        Err(error) => panic!("real application session failed: {error}"),
    };
    fs::remove_dir_all(&fixture.library).unwrap();
    let mut reopened = synvelis_app::SynvelisApp::new_with_local_bundle_imports(
        BackendReport::available("gpui", "fresh-real-local-import".to_owned()),
    );
    reopened
        .project_open(fixture.project.to_str().unwrap())
        .unwrap();
    assert_eq!(
        reopened.workspace().session().revision().0,
        completion.revision
    );
    imported_project(
        reopened.workspace().session().project(),
        &completion.job,
        &digest,
    );
    assert_saved(
        &fixture.project,
        &completion.job,
        completion.revision,
        &digest,
    );
    if let Some(detail) = completion.visual_detail {
        eprintln!(
            "{marker} CORE_PASS: actual Win32 input, product job and saved blob/fresh reopen"
        );
        eprintln!("{marker} NotRun: actual saved receipt and fresh reopen verified; {detail}");
    } else {
        eprintln!(
            "{marker} PASS: actual Win32 input, product job and saved blob/fresh reopen, changed_pixels={}",
            completion.changed_pixels
        );
    }
}

#[test]
#[ignore = "requires explicit real Windows interactive desktop qualification"]
fn real_windows_local_library_widgets_commit_then_save_and_reopen() {
    run_case(Fixture::single(), actual_flow, "ALIB_REAL_LOCAL_WINDOW");
}

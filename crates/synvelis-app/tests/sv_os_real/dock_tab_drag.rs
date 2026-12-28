//! Finite, opt-in real-window case. RF alone interprets the pointer.
//! The OS injector aims at the active underline in captured client pixels.
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use ruviform_ui::{
    BackendReport, DockDestination, DockNode, DockTarget, DriverEvent, DropZone, LogicalPosition,
    LogicalSize, UiError, ViewInstanceId, WindowDriver, WindowId, WindowLifecycle, WindowSpec,
    view::ComponentKey,
};
use ruviform_ui_gpui::{
    DockPublishedPair, DockPublishedSource, GpuiDriver, OsWindowGeometry, RealOsGuiTest,
    RealWindowOptions, ViewMountPin,
};
use ruviform_ui_test::{
    CaptureOutcome, SemanticGuiTest, TargetQuery, VisualGuiTest, golden::RgbaImage,
};
use synvelis_app::{
    MountSpec, NativeShell, PendingMount, SynvelisApp, main_view_id, main_view_instance,
    main_view_targets, mount_main_view, secondary_view_id, secondary_view_instance,
    secondary_view_targets,
};

#[cfg(target_os = "linux")]
#[path = "../common/dock_x11.rs"]
mod x11;

#[cfg(target_os = "linux")]
#[path = "dock_tab_drag/x11.rs"]
mod platform;
#[cfg(windows)]
#[path = "dock_tab_drag/windows.rs"]
mod platform;

const MAIN: &str = "Synvelis SV1460 Dock";
const FLOAT: &str = "Synvelis — Detached Transport";
type Shared = Arc<Mutex<Option<Observation>>>;
type Handler = Box<dyn FnMut(DriverEvent, &mut dyn WindowDriver)>;

#[derive(Clone, Debug)]
struct Observation {
    preview: Option<DockDestination>,
    pair: Option<DockPublishedPair>,
    deck: WindowId,
    generation: u64,
    main_tabs: Vec<ViewInstanceId>,
    controls: Vec<(WindowId, ComponentKey)>,
}

fn record(shell: &NativeShell, gpui: &GpuiDriver, main: WindowId) -> Option<Observation> {
    let deck = shell.view_window(&secondary_view_id())?;
    shell.inspect_dock(|app, pending, pair| {
        if pending.is_some() {
            return None;
        }
        let ws = app.workspace();
        assert_eq!(ws.dock().owner_of(main_view_instance()), Some(main));
        assert_eq!(ws.dock().owner_of(secondary_view_instance()), Some(deck));
        assert_eq!(ws.active_view_in(deck), Some(secondary_view_instance()));
        let list = app.op_view_list();
        let row = list["views"]
            .as_array()?
            .iter()
            .find(|v| v["view_id"] == secondary_view_id())?;
        assert_eq!(row["window_id"], deck.to_string());
        let DockNode::Tabs { views, .. } = ws.dock().tree(main)?.root() else {
            panic!("expected main tabs")
        };
        let mut controls = Vec::new();
        for id in gpui.windows() {
            if let Ok(entries) = gpui.painted_components(id) {
                for (key, info) in entries {
                    if key.0.ends_with(":tabs") && key.0.starts_with("dock:")
                        || info.visible
                            && info.bounds.is_some()
                            && (key.0.ends_with(":transport2.play")
                                || key.0.ends_with(":project.save"))
                    {
                        controls.push((id, key));
                    }
                }
            }
        }
        Some(Observation {
            preview: gpui.dock_preview(),
            pair,
            deck,
            generation: row["generation"].as_u64()?,
            main_tabs: views.clone(),
            controls,
        })
    })
}

fn setup(driver: &mut GpuiDriver, shared: Shared) -> Result<Handler, UiError> {
    let app = SynvelisApp::new(BackendReport::available(
        "gpui",
        ruviform_ui_gpui::version().into(),
    ));
    let state = app.main_screen_cell();
    let vcs = app.vcs_screen_cell();
    let automation = app.automation_screen_cell();
    let output = app.picture_output();
    let host = mount_main_view(&app.attach_epoch_allocator(), &state.borrow())?;
    let identity = (host.view_id(), host.attach_epoch(), host.generation());
    let main = driver.create_mounted_window(
        &WindowSpec {
            title: MAIN.into(),
            logical_size: LogicalSize::new(820, 600),
            position: Some(LogicalPosition::new(60, 72)),
            ..WindowSpec::default()
        },
        host,
    )?;
    let gpui = driver.clone();
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    shell.install_picture_mount(
        gpui.clone(),
        ViewMountPin::new(main, identity.0, identity.1, identity.2),
        output,
    );
    let mounts = Rc::new(RefCell::new(vec![
        PendingMount {
            window: main,
            view_id: main_view_id(),
            targets: main_view_targets(),
            spec_kind: MountSpec::Main,
            attached: false,
        },
        PendingMount {
            window: main,
            view_id: secondary_view_id(),
            targets: secondary_view_targets(),
            spec_kind: MountSpec::Secondary,
            attached: false,
        },
    ]));
    shell.install_runtime_mounts(mounts.clone(), state.clone(), vcs, automation);
    let mut prior = state.borrow().clone();
    Ok(Box::new(move |event, driver| {
        let ready = matches!(&event, DriverEvent::Windowed { window, event: WindowLifecycle::Ready } if *window == main);
        shell.handle(event, driver);
        let mut mounts = mounts.borrow_mut();
        for mount in mounts.iter_mut().filter(|m| ready && !m.attached) {
            shell
                .attach_view(driver, main, &mount.view_id, &mount.targets)
                .unwrap();
            mount.attached = true;
        }
        let current = state.borrow();
        let dirty = ready || *current != prior;
        if dirty {
            prior.clone_from(&current);
        }
        drop(current);
        shell.refresh_composite_dock_mounts(&mounts, dirty, driver);
        *shared.lock().unwrap() = record(&shell, &gpui, main);
    }))
}

impl Observation {
    fn key(&self, window: WindowId, suffix: &str) -> Option<&ComponentKey> {
        self.controls
            .iter()
            .find(|(w, k)| *w == window && k.0.ends_with(suffix))
            .map(|(_, k)| k)
    }
}

fn wait(
    gui: &mut RealOsGuiTest,
    shared: &Shared,
    step: &str,
    matches: impl Fn(&Observation) -> bool,
) -> Observation {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        gui.settle().unwrap();
        let sample = shared.lock().unwrap().clone();
        if let Some(s) = sample.as_ref().filter(|s| matches(s)) {
            eprintln!("SV1460 {step} {s:?}");
            return s.clone();
        }
        assert!(
            Instant::now() < deadline,
            "no {step}, last observed {sample:?}"
        );
    }
}

struct Client {
    window: WindowId,
    id: String,
    geometry: OsWindowGeometry,
    image: RgbaImage,
}

fn capture(
    gui: &mut RealOsGuiTest,
    observation: &Observation,
    main: WindowId,
    window: WindowId,
    stage: &str,
) -> Client {
    let is_main = window == main;
    let view = if is_main {
        main_view_instance()
    } else {
        secondary_view_instance()
    };
    let target = gui.resolve_target(&TargetQuery::new(window, view)).unwrap();
    let tabs = observation.key(window, ":tabs").unwrap();
    let selected = gui.observe(&target, tabs).unwrap().selected;
    assert_eq!(
        selected,
        Some(usize::from(is_main && observation.deck == main))
    );
    let body = if window == observation.deck {
        ":transport2.play"
    } else {
        ":project.save"
    };
    let component = observation.key(window, body).unwrap();
    let paint = gui.painted_component(&target, component).unwrap();
    assert!(
        paint.visible && paint.enabled && paint.bounds.is_some(),
        "{paint:?}"
    );
    let geometry = gui.window_geometry(window).unwrap();
    let id = platform::identify(gui, window, if is_main { MAIN } else { FLOAT }, geometry);
    let CaptureOutcome::Captured(captured) = gui.capture_frame(&target).unwrap() else {
        panic!("no OS pixels")
    };
    let meta = gui.last_capture_meta().unwrap();
    assert_eq!(
        (captured.width(), captured.height()),
        (geometry.width, geometry.height)
    );
    #[cfg(target_os = "linux")]
    let image = {
        assert_eq!(meta.backend, "x11-getimage");
        x11::actual_pixels(&id, geometry)
    };
    #[cfg(windows)]
    let image = captured;
    eprintln!(
        "SV1460 {stage} {id} {geometry:?} {meta:?} {target:?} {tabs:?} selected={selected:?} {body}"
    );
    if let Some(path) = std::env::var_os("SYNVELIS_DOCK_EVIDENCE") {
        let dir = PathBuf::from(path);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{stage}.png")), image.to_png().unwrap()).unwrap();
    }
    Client {
        window,
        id,
        geometry,
        image,
    }
}

fn active_underline(client: &Client) -> (i32, i32) {
    let width = usize::try_from(client.image.width()).unwrap();
    let accent = |p: &[u8]| p[2].saturating_sub(p[0]) > 96 && p[2].saturating_sub(p[1]) > 48;
    for (y, row) in client
        .image
        .pixels()
        .chunks_exact(width * 4)
        .take(96)
        .enumerate()
    {
        let mut start = 0;
        for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
            if !accent(pixel) {
                // The active underline is shorter than the strip focus ring.
                if (24..width / 2).contains(&(x - start)) && y > 6 {
                    return (
                        client.geometry.origin_x
                            + i32::try_from(usize::midpoint(start, x)).unwrap(),
                        client.geometry.origin_y + i32::try_from(y - 6).unwrap(),
                    );
                }
                start = x + 1;
            }
        }
    }
    panic!("no painted active tab underline on {}", client.id)
}

struct Held;

impl Drop for Held {
    fn drop(&mut self) {
        platform::up();
    }
}

fn drag(
    gui: &mut RealOsGuiTest,
    shared: &Shared,
    source: &Client,
    destination: (i32, i32),
    proposal: impl Fn(&DockDestination) -> bool,
) {
    platform::focus(gui, source);
    let (x, y) = active_underline(source);
    platform::move_to((x, y));
    gui.settle().unwrap();
    platform::check_focus(gui, source);
    platform::down();
    let held = Held;
    gui.settle().unwrap();
    platform::move_to((x + 12, y));
    gui.settle().unwrap();
    platform::move_to(destination);
    eprintln!(
        "SV1460 OS pointer {} ({x},{y}) -> {destination:?}",
        source.id
    );
    wait(gui, shared, "held RF proposal", |s| {
        s.preview.as_ref().is_some_and(&proposal)
    });
    drop(held);
}

fn changed(before: &Client, after: &Client) {
    assert_eq!(before.id, after.id);
    assert_eq!(before.geometry, after.geometry);
    let count = before
        .image
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.image.pixels().as_chunks::<4>().0)
        .filter(|(a, b)| a[..3] != b[..3])
        .count();
    assert!(count > 1000, "main content changed by only {count} pixels");
    eprintln!("SV1460 main RGB changed={count}");
}

fn exercise(gui: &mut RealOsGuiTest, main: WindowId, shared: &Shared) {
    let _cursor = platform::preflight(gui);
    let both = [main_view_instance(), secondary_view_instance()];
    let initial = wait(gui, shared, "docked", |s| {
        s.main_tabs == both && s.key(main, ":transport2.play").is_some()
    });
    assert!(initial.pair.is_none());
    let original = capture(gui, &initial, main, main, "docked");
    let geometry = original.geometry;
    let free = (
        geometry.origin_x + i32::try_from(geometry.width).unwrap() + 128,
        geometry.origin_y + 96,
    );
    drag(gui, shared, &original, free, |p| {
        matches!(p, DockDestination::Detach(_))
    });
    let detached = wait(gui, shared, "detached", |s| {
        s.deck != main
            && s.main_tabs == [main_view_instance()]
            && s.key(main, ":project.save").is_some()
            && s.key(s.deck, ":transport2.play").is_some()
    });
    assert_eq!(gui.windows().len(), 2);
    let pair = detached.pair.unwrap();
    assert_eq!(pair.report.view, secondary_view_instance());
    assert_eq!(pair.report.from, Some(main));
    assert_eq!(pair.report.to, detached.deck);
    assert!(matches!(pair.source, DockPublishedSource::Occupied(_)));
    assert_eq!(detached.generation, initial.generation + 1);
    let retained = capture(gui, &detached, main, main, "main-after-detach");
    let floating = capture(gui, &detached, main, detached.deck, "floating");
    assert_ne!(floating.id, retained.id);
    changed(&original, &retained);
    let center = (
        geometry.origin_x + i32::try_from(geometry.width / 2).unwrap(),
        geometry.origin_y + i32::try_from(geometry.height / 2).unwrap(),
    );
    let expected = DockDestination::Redock(DockTarget::Zone {
        window: main,
        anchor: main_view_instance(),
        zone: DropZone::Tab,
    });
    drag(gui, shared, &floating, center, |p| p == &expected);
    let joined = wait(gui, shared, "redocked", |s| {
        s.deck == main && s.main_tabs == both && s.key(main, ":transport2.play").is_some()
    });
    let returned = joined.pair.unwrap();
    assert_ne!(pair.operation, returned.operation);
    assert_eq!(returned.report.view, secondary_view_instance());
    assert_eq!(returned.report.from, Some(detached.deck));
    assert_eq!(returned.report.to, main);
    assert!(matches!(returned.source, DockPublishedSource::Empty(_)));
    assert_eq!(joined.generation, detached.generation + 1);
    assert!(ruviform_ui_test::settle_until(gui, |ui| ui.windows() == [main], 100).unwrap());
    let restored = capture(gui, &joined, main, main, "redocked");
    changed(&retained, &restored);
}

#[test]
#[ignore = "isolated interactive desktop, Windows SendInput or X11 XTEST + EWMH + ImageMagick"]
fn os_pointer_detaches_and_redocks_the_product_transport_tab() {
    let shared = Shared::default();
    let trace = shared.clone();
    RealOsGuiTest::run_with_app(
        RealWindowOptions {
            startup_settle_ticks: 180,
            ..RealWindowOptions::default()
        },
        move |driver| setup(driver, trace),
        |gui, windows| {
            let [main] = windows else {
                panic!("expected one initial product window")
            };
            exercise(gui, *main, &shared);
        },
    )
    .expect("real OS product session");
    eprintln!("SV1460 OS pointer and client pixels PASS");
}

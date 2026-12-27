//! Opt-in real Windows selected Track Freeze over the actual `NativeShell`.

use super::*;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use ruviform_ui::{
    LogicalPosition, LogicalSize, UiError, WindowDriver, WindowId, WindowSpec,
    behavior::CommandIntent,
    driver::{DriverEvent, WindowLifecycle},
    view::{ComponentKey, ComponentSpec},
};
use ruviform_ui_gpui::{
    GpuiDriver, RealOsGuiTest, RealWindowOptions, ViewMount,
    os_input::{OsInputOutcome, PreflightScope},
};
use ruviform_ui_test::{
    CaptureOutcome, ScenarioTarget, SemanticGuiTest, TargetQuery, VisualGuiTest, golden::RgbaImage,
};
use synvelis_app::{
    MainScreenState, NativeShell, main_screen_spec, main_view_id, main_view_instance,
    main_view_targets, mount_main_view,
};
use synvelis_project::{ClipId, MASTER_FADER_RAW, ParameterTargetId, TrackId};
use synvelis_workspace::control::AutomationMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Binding {
    Original,
    Frozen,
    Other,
}

#[derive(Clone, Debug)]
struct Observation {
    initial: u64,
    revision: u64,
    binding: Binding,
    pumped_revision: Option<u64>,
    track_label: String,
    state: String,
    runtime: String,
    feedback: String,
    original: PathBuf,
}

type Observed = Arc<Mutex<Option<Observation>>>;

fn label(state: &MainScreenState, name: &str) -> String {
    let Some(ComponentSpec::Panel(panel)) = state.track_freeze_panel.as_deref() else {
        return String::new();
    };
    let key = ComponentKey(name.into());
    panel
        .children
        .iter()
        .find_map(|entry| match entry {
            ComponentSpec::Label(spec) if spec.key == key => Some(spec.text.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

struct MountedTrack {
    _scratch: Scratch,
    original: PathBuf,
    track: TrackId,
    clip: ClipId,
    initial: u64,
    actual: SessionRoutingEngine,
    shell: NativeShell,
    screen: Rc<RefCell<MainScreenState>>,
    applied: MainScreenState,
    window: WindowId,
    attached: bool,
    pumped_revision: Option<u64>,
}

impl MountedTrack {
    fn snapshot(&self, screen: &MainScreenState) -> Observation {
        let map = self.actual.source_map().expect("published fixture graph");
        let binding = match map.playback_bindings.as_slice() {
            [entry] if entry.content == PlaybackContentRef::Clip(self.clip) => Binding::Original,
            [entry] if entry.content == PlaybackContentRef::FrozenTrack(self.track) => {
                Binding::Frozen
            }
            _ => Binding::Other,
        };
        Observation {
            initial: self.initial,
            revision: map.project_revision.0,
            binding,
            pumped_revision: self.pumped_revision,
            track_label: label(screen, "track-freeze.track"),
            state: label(screen, "track-freeze.state"),
            runtime: label(screen, "track-freeze.runtime"),
            feedback: label(screen, "track-freeze.feedback"),
            original: self.original.clone(),
        }
    }

    fn pump_selected_revision(&mut self, revision: u64) {
        let map = self
            .actual
            .source_map()
            .expect("published selected revision");
        assert_eq!(map.project_revision.0, revision);
        self.actual
            .with_probe_bridge(|bridge| bridge.engine_mut().seek(0));
        let pcm = self.actual.run(1, PumpPolicy::Every(1)).unwrap().pcm;
        assert_eq!(pcm.len(), 2);
        for (channel, plane) in pcm.iter().enumerate() {
            assert_eq!(plane.len(), 64);
            for (frame, sample) in plane.iter().enumerate() {
                let expected = if frame < 16 {
                    fixture_sample_f32(channel, frame)
                } else {
                    0.0
                };
                assert_eq!(sample.to_bits(), expected.to_bits(), "{channel}/{frame}");
            }
        }
        self.pumped_revision = Some(revision);
        println!("REAL App probe PCM 64 frames x2 exact at revision {revision}");
    }

    fn handle(
        &mut self,
        event: DriverEvent,
        driver: &mut dyn WindowDriver,
        observation: &Observed,
        pump: &AtomicU64,
    ) {
        if matches!(&event, DriverEvent::Tick) {
            let requested = pump.swap(0, Ordering::AcqRel);
            if requested != 0 {
                self.pump_selected_revision(requested);
            }
        }
        let ready = matches!(&event, DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Ready,
        } if *window == self.window);
        self.shell.handle(event, driver);
        if ready && !self.attached {
            self.shell
                .attach_view(driver, self.window, &main_view_id(), &main_view_targets())
                .expect("real native app attaches its own Arrangement");
            self.attached = true;
        }
        if !self.attached {
            return;
        }
        let state = self.screen.borrow().clone();
        if state != self.applied {
            driver
                .update_mounted_window(self.window, main_screen_spec(&state))
                .expect("actual NativeShell projection reaches the real mounted view");
            self.applied = state.clone();
        }
        *observation.lock().unwrap() = Some(self.snapshot(&state));
    }
}

type NativeHandler = Box<dyn FnMut(DriverEvent, &mut dyn WindowDriver)>;

fn setup(
    driver: &mut GpuiDriver,
    observation: Observed,
    pump: Arc<AtomicU64>,
) -> Result<NativeHandler, UiError> {
    let scratch = Scratch(synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-real-track-freeze-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let bundle = scratch.0.join("project");
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "gpui",
        ruviform_ui_gpui::version().to_string(),
    ));
    app.project_new(bundle.to_str().unwrap(), Some("Real Freeze"))
        .unwrap();
    let media = bundle.join("media");
    let bytes = wav_pcm16(2, 48_000, 32);
    let (original, source) = register_fixture_source(&mut app, &media, &bytes);
    let (track, clip, _) = plain_track(app.workspace_mut().session_mut(), "Freeze me", source);
    app.workspace_mut()
        .session_mut()
        .control_with(|control, project| {
            control.set_mode(
                project,
                ParameterTargetId::new(MASTER_FADER_RAW),
                AutomationMode::Off,
            )
        })
        .unwrap();
    let actual = engine(media);
    app.attach_routing_engine(actual.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "original".into(),
        },
    );
    let initial = app.workspace().session().revision().0;

    let screen = app.main_screen_cell();
    let applied = screen.borrow().clone();
    let host = mount_main_view(&app.attach_epoch_allocator(), &applied).unwrap();
    let shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    let window = driver.create_view_window(
        &WindowSpec {
            title: "Synvelis Real Track Freeze".into(),
            logical_size: LogicalSize::new(1100, 720),
            position: Some(LogicalPosition::new(24, 24)),
            resizable: true,
        },
        ViewMount { host, theme: None },
    )?;
    let mut mounted = MountedTrack {
        _scratch: scratch,
        original,
        track,
        clip,
        initial,
        actual,
        shell,
        screen,
        applied,
        window,
        attached: false,
        pumped_revision: None,
    };
    Ok(Box::new(move |event, driver| {
        mounted.handle(event, driver, &observation, &pump);
    }))
}

fn wait_observation(
    gui: &mut RealOsGuiTest,
    observation: &Observed,
    condition: impl Fn(&Observation) -> bool,
) -> Observation {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        gui.settle().unwrap();
        let state = observation.lock().unwrap().clone();
        if let Some(state) = state.as_ref().filter(|state| condition(state)) {
            return state.clone();
        }
        assert!(
            Instant::now() < deadline,
            "real App state not reached: {state:?}"
        );
    }
}

fn target(gui: &mut RealOsGuiTest, window: WindowId, name: &str) -> (ScenarioTarget, ComponentKey) {
    let key = ComponentKey(name.into());
    let target = gui
        .resolve_target(&TargetQuery::new(window, main_view_instance()).component(key.clone()))
        .unwrap();
    (target, key)
}

fn click(gui: &mut RealOsGuiTest, window: WindowId, name: &str, fraction: (f64, f64)) {
    gui.settle().unwrap();
    let (target, key) = target(gui, window, name);
    let painted = gui.painted_component(&target, &key).unwrap();
    assert_eq!(
        painted.status,
        ruviform_ui_gpui::PaintedComponentStatus::Ready
    );
    assert!(painted.visible && painted.enabled, "{painted:?}");
    let rect = painted
        .bounds
        .expect("actual native painted bounds")
        .capture_physical;
    let geo = gui.window_geometry(window).unwrap();
    assert!(
        rect.x >= 0.0
            && rect.y >= 0.0
            && rect.width > 0.0
            && rect.height > 0.0
            && rect.x + rect.width <= f64::from(geo.width)
            && rect.y + rect.height <= f64::from(geo.height),
        "actual Freeze control {name} clips client: {rect:?}, {geo:?}"
    );
    let fg = gui.os_foreground_state(window).unwrap();
    assert!(
        fg.is_target && fg.foreground_process_id == Some(std::process::id()),
        "{fg:?}"
    );
    let hwnd = fg.target_os_handle.expect("actual owned HWND");
    let left = f64::from(geo.origin_x) + rect.x;
    let top = f64::from(geo.origin_y) + rect.y;
    let center = (
        format!("{:.0}", left + rect.width / 2.0).parse().unwrap(),
        format!("{:.0}", top + rect.height / 2.0).parse().unwrap(),
    );
    let area = super::clip_gain_real::owned_workarea(hwnd, center);
    let [x, y, w, h] = area;
    assert!(
        left >= f64::from(x)
            && top >= f64::from(y)
            && left + rect.width <= f64::from(x) + f64::from(w)
            && top + rect.height <= f64::from(y) + f64::from(h),
        "actual Freeze control {name} clips workarea before pointer: {rect:?}, {geo:?}, {area:?}"
    );
    let move_outcome = gui.os_pointer_move_to(&target, &key, fraction).unwrap();
    let OsInputOutcome::Injected {
        commanded: Some(commanded),
        cursor: Some(cursor),
        ..
    } = move_outcome
    else {
        panic!("actual OS pointer was not delivered to {name}: {move_outcome:?}");
    };
    assert!(commanded.0.abs_diff(cursor.0) <= 1);
    assert!(commanded.1.abs_diff(cursor.1) <= 1);
    assert_eq!(super::clip_gain_real::owned_workarea(hwnd, cursor), area);
    let current = gui.os_foreground_state(window).unwrap();
    assert!(
        current.is_target
            && current.target_os_handle == Some(hwnd)
            && current.foreground_process_id == Some(std::process::id()),
        "{current:?}"
    );
    assert!(matches!(
        gui.os_mouse_down(&target).unwrap(),
        OsInputOutcome::Injected { .. }
    ));
    // Use a window/view pin for release: the action may have replaced its
    // own button by the time the real OS mouse-up reaches the app.
    let released = gui
        .resolve_target(&TargetQuery::new(window, main_view_instance()))
        .unwrap();
    let outcome = gui.os_mouse_up(&released).unwrap();
    assert!(
        matches!(&outcome, OsInputOutcome::Injected { .. }),
        "actual mouse-up {outcome:?}"
    );
    gui.settle().unwrap();
    println!(
        "REAL pointer {name}: commanded={commanded:?} cursor={cursor:?}, HWND={hwnd}, rect {rect:?} inside workarea {area:?}"
    );
}

fn expect_action(gui: &mut RealOsGuiTest, action: &str) {
    let actual = gui.drain_intents();
    let delivered = actual
        .iter()
        .filter(|minted| {
            minted.expect_receipt
                && matches!(&minted.intent, CommandIntent::Action { action: name, .. } if name == action)
        })
        .count();
    assert_eq!(delivered, 1, "actual mounted action {action}: {actual:?}");
}

fn save_capture(gui: &RealOsGuiTest, stage: &str, image: &RgbaImage) {
    let meta = gui.last_capture_meta().expect("real capture metadata");
    assert_eq!(meta.width, image.width());
    assert_eq!(meta.height, image.height());
    assert!(meta.backend.starts_with("win32-"), "{meta:?}");
    println!("REAL capture {stage}: {meta:?}");
    if let Some(directory) = std::env::var_os("SYNVELIS_FREEZE_REAL_EVIDENCE") {
        let directory = PathBuf::from(directory);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(format!("{stage}.png")),
            image.to_png().unwrap(),
        )
        .unwrap();
    }
}

fn capture_control(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    name: &str,
    stage: &str,
) -> Vec<[u8; 4]> {
    let (target, key) = target(gui, window, name);
    let painted = gui.painted_component(&target, &key).unwrap();
    assert!(painted.visible && painted.enabled, "{painted:?}");
    let rect = painted
        .bounds
        .expect("real painted control bounds")
        .capture_physical;
    let image = match gui.capture_frame(&target).unwrap() {
        CaptureOutcome::Captured(image) => image,
        other => panic!("real capture lost after preflight: {other:?}"),
    };
    save_capture(gui, stage, &image);
    assert!(rect.x >= 0.0 && rect.y >= 0.0);
    assert!(rect.width > 0.0 && rect.height > 0.0);
    assert!(rect.x + rect.width <= f64::from(image.width()));
    assert!(rect.y + rect.height <= f64::from(image.height()));
    let mut pixels = Vec::new();
    // Use physical pixel centers within the measured client bounds, not
    // guessed absolute coordinates or a semantic render approximation.
    for y in 0..image.height() {
        let cy = f64::from(y) + 0.5;
        if cy < rect.y || cy >= rect.y + rect.height {
            continue;
        }
        for x in 0..image.width() {
            let cx = f64::from(x) + 0.5;
            if cx >= rect.x && cx < rect.x + rect.width {
                pixels.push(image.pixel(x, y).unwrap());
            }
        }
    }
    let first = pixels.first().expect("nonempty actual control crop");
    assert!(pixels.iter().any(|pixel| pixel != first));
    println!("REAL control {name}: rect={rect:?} pixels={}", pixels.len());
    pixels
}

fn preflight(gui: &mut RealOsGuiTest, window: WindowId) -> bool {
    let pointer = gui.os_input_preflight(PreflightScope::Pointer);
    if !pointer.effective {
        eprintln!("real pointer preflight unavailable: {pointer:?}");
        return false;
    }
    if let Err(error) = gui.request_focus(window, true) {
        eprintln!("real native focus unavailable: {error}");
        return false;
    }
    gui.settle().unwrap();
    let foreground = gui.os_foreground_state(window).unwrap();
    println!("REAL foreground: {foreground:?}");
    if !foreground.is_target
        || foreground.target_os_handle.is_none_or(|hwnd| hwnd == 0)
        || foreground.foreground_process_id != Some(std::process::id())
    {
        eprintln!("no observed same-process foreground HWND");
        return false;
    }
    println!(
        "REAL window geometry: {:?}",
        gui.window_geometry(window).unwrap()
    );
    let (target, _) = target(gui, window, "arrangement.table");
    match gui.capture_frame(&target).unwrap() {
        CaptureOutcome::Captured(image) => {
            let (pixels, tail) = image.pixels().as_chunks::<4>();
            assert_eq!(tail, b"");
            if pixels
                .first()
                .is_none_or(|first| pixels.iter().all(|pixel| pixel == first))
            {
                eprintln!("real preflight capture is blank");
                return false;
            }
            save_capture(gui, "preflight", &image);
            true
        }
        other => {
            eprintln!("real pixel preflight unavailable: {other:?}");
            false
        }
    }
}

fn activate_observed_revision(
    gui: &mut RealOsGuiTest,
    observations: &Observed,
    pump: &AtomicU64,
    published: &Observation,
) {
    assert!(
        published.runtime.starts_with("Published generation ")
            && published.runtime.contains("awaiting active observation"),
        "{published:?}"
    );
    assert_ne!(published.pumped_revision, Some(published.revision));
    assert_eq!(pump.swap(published.revision, Ordering::AcqRel), 0);
    let active = wait_observation(gui, observations, |state| {
        state.pumped_revision == Some(published.revision)
            && state.runtime.starts_with("Active generation ")
    });
    assert_eq!(active.revision, published.revision);
    assert_eq!(active.binding, published.binding);
    assert_eq!(active.track_label, published.track_label);
    assert_eq!(active.state, published.state);
    assert_eq!(active.feedback, published.feedback);
    println!(
        "REAL runtime at revision {}: {} -> {}",
        active.revision, published.runtime, active.runtime
    );
}

fn run_selection(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    observations: &Observed,
    pump: &AtomicU64,
) -> bool {
    if !preflight(gui, window) {
        return false;
    }
    let initial = wait_observation(gui, observations, |state| {
        state.track_label.contains("Select")
    });
    assert_eq!(initial.binding, Binding::Original);
    assert_eq!(initial.revision, initial.initial);
    let _ = gui.drain_intents();

    // Exactly one data row under the header: use its measured lower half.
    click(gui, window, "arrangement.table", (0.5, 0.75));
    let selected = wait_observation(gui, observations, |state| {
        state.track_label == "Track: Freeze me"
    });
    assert_eq!(selected.revision, initial.initial);
    assert_eq!(selected.binding, Binding::Original);
    assert_eq!(selected.state, "Original");
    activate_observed_revision(gui, observations, pump, &selected);
    let before = capture_control(gui, window, "track-freeze.apply", "original");
    let _ = gui.drain_intents();

    click(gui, window, "track-freeze.apply", (0.5, 0.5));
    let frozen = wait_observation(gui, observations, |state| {
        state.binding == Binding::Frozen && state.state.contains("verified derivative")
    });
    expect_action(gui, "freeze");
    assert_eq!(frozen.revision, initial.initial + 1);
    assert_eq!(frozen.track_label, "Track: Freeze me");
    assert!(frozen.feedback.contains(&format!(
        "Freeze Track committed at revision {}",
        frozen.revision
    )));
    activate_observed_revision(gui, observations, pump, &frozen);
    let middle = capture_control(gui, window, "track-freeze.release", "frozen");
    assert_ne!(before, middle, "real painted action changed");

    click(gui, window, "track-freeze.release", (0.5, 0.5));
    let released = wait_observation(gui, observations, |state| {
        state.binding == Binding::Original && state.state == "Original"
    });
    expect_action(gui, "unfreeze");
    assert_eq!(released.revision, initial.initial + 2);
    assert_eq!(released.track_label, "Track: Freeze me");
    assert!(released.feedback.contains(&format!(
        "Unfreeze committed at revision {}",
        released.revision
    )));
    activate_observed_revision(gui, observations, pump, &released);
    let after = capture_control(gui, window, "track-freeze.apply", "released");
    assert_ne!(middle, after, "real painted action restored");
    assert_eq!(
        fs::read(&released.original).unwrap(),
        wav_pcm16(2, 48_000, 32)
    );
    println!(
        "REAL selected binding Original -> FrozenTrack -> Original: revisions {} / {} / {}",
        initial.initial, frozen.revision, released.revision
    );
    true
}

#[test]
#[ignore = "requires an actual Windows interactive desktop, native pointer and pixel capture"]
fn selected_track_freeze_uses_real_windows_pointer_and_pixels() {
    let observation: Observed = Arc::new(Mutex::new(None));
    let observed = Arc::clone(&observation);
    let pump = Arc::new(AtomicU64::new(0));
    let requested = Arc::clone(&pump);
    let mut body_ran = false;
    let result = RealOsGuiTest::run_with_app(
        RealWindowOptions::default(),
        move |driver| setup(driver, observed, requested),
        |gui, windows| {
            body_ran = true;
            assert_eq!(windows.len(), 1);
            run_selection(gui, windows[0], &observation, &pump)
        },
    );
    match result {
        Ok(true) => println!("SV-FREEZE-REAL verdict=PASS"),
        Ok(false) => println!("SV-FREEZE-REAL verdict=NOTRUN"),
        Err(error) if !body_ran => {
            eprintln!("native-window startup unavailable: {error}");
            println!("SV-FREEZE-REAL verdict=NOTRUN");
        }
        Err(error) => panic!("real app session failed after startup: {error}"),
    }
}

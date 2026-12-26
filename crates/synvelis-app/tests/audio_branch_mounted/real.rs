//! Explicit Windows Hosted native pointer leg for the selected `AudioClip`
//! read-only comparison. No semantic invoke/select fallback and no audio
//! comparison Signal provider; the independent ordinary PCM is a guard.
use std::{
    cell::RefCell,
    collections::BTreeMap,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use ruviform_ui::{
    CloseDecision, DriverEvent, Event, Intent, LogicalPosition, LogicalSize, MonitorInfo, UiError,
    WindowCapabilities, WindowDriver, WindowId, WindowLifecycle, WindowSpec,
    behavior::CommandIntent,
    view::{ComponentKey, ViewHost, ViewSpec},
};
use ruviform_ui_gpui::{
    GpuiDriver, PaintedComponentStatus, RealOsGuiTest, RealWindowOptions,
    os_input::{OsInputOutcome, PreflightScope},
};
use ruviform_ui_test::{
    CaptureOutcome, SemanticGuiTest, TargetQuery, VisualGuiTest, golden::RgbaImage, settle_until,
};
use serde_json::{Value, json};
use synvelis_app::{
    MainScreenState, NativeShell, SessionRoutingEngine, main_screen_spec, main_view_id,
    main_view_instance, main_view_targets, mount_main_view,
};
use synvelis_project::{
    ClipId, ProjectRevision, RoutingActivationReceipt, RoutingSourceMap, VariantSetId,
};
use synvelis_workspace::{EnginePort, variant_diff::BranchPin};

use super::fixture::{Fixture, assert_pcm, button, fixture, inventory, label};

type Receipts = Arc<Mutex<Vec<(WindowId, Event)>>>;
type Observed = Arc<Mutex<Option<Observation>>>;
type NativeHandler = Box<dyn FnMut(DriverEvent, &mut dyn WindowDriver)>;

// Observe the actual native shell's routed Result before forwarding the
// identical event. No receipt is synthesized, and no action is intercepted.
struct ObservingDriver<'a> {
    actual: &'a mut dyn WindowDriver,
    receipts: &'a Receipts,
}

impl WindowDriver for ObservingDriver<'_> {
    fn capabilities(&self) -> WindowCapabilities {
        self.actual.capabilities()
    }
    fn create_window(&mut self, spec: &WindowSpec) -> Result<WindowId, UiError> {
        self.actual.create_window(spec)
    }
    fn create_mounted_window(
        &mut self,
        spec: &WindowSpec,
        host: ViewHost,
    ) -> Result<WindowId, UiError> {
        self.actual.create_mounted_window(spec, host)
    }
    fn update_mounted_window(&mut self, window: WindowId, spec: ViewSpec) -> Result<(), UiError> {
        self.actual.update_mounted_window(window, spec)
    }
    fn resize(&mut self, window: WindowId, size: LogicalSize) -> Result<(), UiError> {
        self.actual.resize(window, size)
    }
    fn focus(&mut self, window: WindowId, focused: bool) -> Result<(), UiError> {
        self.actual.focus(window, focused)
    }
    fn request_close(&mut self, window: WindowId) {
        self.actual.request_close(window);
    }
    fn respond_close(&mut self, window: WindowId, decision: CloseDecision) -> Result<(), UiError> {
        self.actual.respond_close(window, decision)
    }
    fn destroy_window(&mut self, window: WindowId) -> Result<(), UiError> {
        self.actual.destroy_window(window)
    }
    fn post_event(&mut self, window: WindowId, event: &Event) {
        if matches!(event, Event::Result { .. }) {
            self.receipts.lock().unwrap().push((window, event.clone()));
        }
        self.actual.post_event(window, event);
    }
    fn windows(&self) -> Vec<WindowId> {
        self.actual.windows()
    }
    fn monitors(&self) -> Vec<MonitorInfo> {
        self.actual.monitors()
    }
    fn exit(&mut self) {
        self.actual.exit();
    }
}

#[derive(Clone, Debug)]
struct Observation {
    selection: Option<String>,
    adopted: Option<String>,
    pinned: Option<String>,
    result: Option<String>,
    equality: Option<String>,
    signal: Option<String>,
    first_change: Option<String>,
    pin_target: Option<String>,
    compare_target: Option<String>,
    clear_target: Option<String>,
    rows: usize,
    map: RoutingSourceMap,
    receipt: RoutingActivationReceipt,
    builds: u64,
    built_revision: ProjectRevision,
    generation: Option<u64>,
    pcm_checked_after: bool,
}

impl Observation {
    fn read(
        state: &MainScreenState,
        engine: &SessionRoutingEngine,
        pin_key: &str,
        pcm_checked_after: bool,
    ) -> Self {
        Self {
            selection: label(state, "audio-branches.selection"),
            adopted: label(state, "audio-branches.adopted"),
            pinned: label(state, "audio-branches.pinned"),
            result: label(state, "audio-branches.result"),
            equality: label(state, "audio-branches.variant-diff.semantic.equality"),
            signal: label(state, "audio-branches.variant-diff.signal.state"),
            first_change: label(state, "audio-branches.first-change"),
            pin_target: button(state, pin_key).map(|b| b.target),
            compare_target: button(state, "audio-branches.compare").map(|b| b.target),
            clear_target: button(state, "audio-branches.clear").map(|b| b.target),
            rows: state.arrangement_rows.len(),
            map: engine.source_map().expect("actual live routing map"),
            receipt: engine.receipt().expect("actual routing receipt"),
            builds: engine.graph_builds(),
            built_revision: engine.last_built_revision(),
            generation: engine.control_generation(),
            pcm_checked_after,
        }
    }

    fn assert_same_live_engine(&self, before: &Self) {
        assert_eq!(self.map, before.map);
        assert_eq!(self.builds, before.builds);
        assert_eq!(self.built_revision, before.built_revision);
        assert_eq!(self.generation, before.generation);
        assert_eq!(self.receipt.build_key, before.receipt.build_key);
        assert_eq!(
            self.receipt.published_generation,
            before.receipt.published_generation
        );
        assert_eq!(
            self.receipt.observed_active_generation,
            before.receipt.observed_active_generation
        );
        assert_eq!(
            self.receipt.last_good_generation,
            before.receipt.last_good_generation
        );
        assert_eq!(self.receipt.state, before.receipt.state);
        assert_eq!(self.receipt.fault, before.receipt.fault);
    }
}

struct Startup {
    window: WindowId,
    clip: ClipId,
    foreign_clip: ClipId,
    set: VariantSetId,
    adopted: BranchPin,
    candidate: BranchPin,
    revision: ProjectRevision,
    expected_info: Value,
    bundle: PathBuf,
    disk: BTreeMap<PathBuf, Vec<u8>>,
}

fn read_project_info(
    shell: &mut NativeShell,
    driver: &mut dyn WindowDriver,
    window: WindowId,
    id: &str,
) {
    // This is a read-only independent query, not the driver of the GUI
    // exercise. All selection, pin and compare actions use actual input.
    shell.handle(
        DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Action(Intent::new(id, "syn.project.info", json!({}))),
        },
        driver,
    );
}

fn setup(
    driver: &mut GpuiDriver,
    latest: Observed,
    receipts: Receipts,
    request_after: Arc<AtomicBool>,
    tx: &mpsc::Sender<Startup>,
) -> Result<NativeHandler, UiError> {
    let Fixture {
        app,
        _root: root,
        bundle,
        clip,
        foreign_clip,
        adopted,
        candidate,
        engine,
        initial_revision,
        project,
        ..
    } = fixture("audio-branch-native");
    let set = *project
        .variant_sets
        .keys()
        .next()
        .expect("one selected VariantSet");
    assert_eq!(project.variant_sets.len(), 1);
    let expected_info = app.project_info();
    let disk = inventory(&bundle);
    let screen: Rc<RefCell<MainScreenState>> = app.main_screen_cell();
    let mut applied = screen.borrow().clone();
    let host = mount_main_view(&app.attach_epoch_allocator(), &applied)
        .expect("actual product main mount");
    let window = driver.create_mounted_window(
        &WindowSpec {
            title: "Synvelis AudioClip read-only comparison".into(),
            logical_size: LogicalSize::new(1000, 660),
            position: Some(LogicalPosition::new(16, 16)),
            ..WindowSpec::default()
        },
        host,
    )?;
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).expect("actual product shell");
    let pin_key = format!("audio-branches.pin.{}", candidate.branch.to_tagged());
    tx.send(Startup {
        window,
        clip,
        foreign_clip,
        set,
        adopted,
        candidate,
        revision: initial_revision,
        expected_info,
        bundle,
        disk,
    })
    .unwrap();
    let mut attached = false;
    let mut pcm_checked_after = false;
    Ok(Box::new(move |event, driver| {
        let _ = &root;
        let ready = matches!(&event, DriverEvent::Windowed {
            window: current, event: WindowLifecycle::Ready,
        } if *current == window);
        let tick = matches!(&event, DriverEvent::Tick);
        let mut driver = ObservingDriver {
            actual: driver,
            receipts: &receipts,
        };
        shell.handle(event, &mut driver);
        if ready && !attached {
            shell
                .attach_view(&mut driver, window, &main_view_id(), &main_view_targets())
                .unwrap();
            attached = true;
            read_project_info(&mut shell, &mut driver, window, "native-branch-before");
        }
        if !attached {
            return;
        }
        if tick && request_after.swap(false, Ordering::AcqRel) {
            read_project_info(&mut shell, &mut driver, window, "native-branch-after");
            assert_pcm(&engine);
            pcm_checked_after = true;
        }
        let state = screen.borrow().clone();
        if state != applied {
            driver
                .update_mounted_window(window, main_screen_spec(&state))
                .unwrap();
            applied = state.clone();
        }
        *latest.lock().unwrap() = Some(Observation::read(
            &state,
            &engine,
            &pin_key,
            pcm_checked_after,
        ));
    }))
}

fn wait(
    gui: &mut RealOsGuiTest,
    latest: &Observed,
    condition: impl Fn(&Observation) -> bool,
) -> Observation {
    assert!(
        settle_until(
            gui,
            |_| { latest.lock().unwrap().as_ref().is_some_and(&condition) },
            120
        )
        .unwrap(),
        "actual mounted comparison did not advance: {:?}",
        *latest.lock().unwrap()
    );
    latest
        .lock()
        .unwrap()
        .clone()
        .expect("actual app observation")
}

fn receipt(gui: &mut RealOsGuiTest, receipts: &Receipts, window: WindowId, id: &str) -> Value {
    assert!(
        settle_until(
            gui,
            |_| {
                receipts.lock().unwrap().iter().any(|(owner, event)| {
                    *owner == window
                        && matches!(event, Event::Result { id: current, .. } if current == id)
                })
            },
            120
        )
        .unwrap(),
        "actual routed result missing: {id}"
    );
    let log = receipts.lock().unwrap();
    let results: Vec<_> = log
        .iter()
        .filter_map(|(owner, event)| match event {
            Event::Result {
                id: current,
                ok,
                data,
                error,
                ..
            } if *owner == window && current == id => Some((*ok, data, error)),
            _ => None,
        })
        .collect();
    assert_eq!(
        results.len(),
        1,
        "exactly one actual result for {id}: {results:?}"
    );
    let (ok, data, error) = results[0];
    assert!(ok && error.is_none(), "actual result for {id}: {results:?}");
    data.clone().unwrap_or(Value::Null)
}

struct ExpectedAction<'a> {
    action: &'a str,
    target: Option<&'a str>,
    params: Option<Value>,
}

fn click(
    gui: &mut RealOsGuiTest,
    startup: &Startup,
    receipts: &Receipts,
    name: &str,
    fraction: (f64, f64),
    expected: ExpectedAction<'_>,
) -> Value {
    gui.settle().unwrap();
    let _ = gui.drain_intents();
    let fg = gui.os_foreground_state(startup.window).unwrap();
    assert!(
        fg.is_target && fg.foreground_process_id == Some(std::process::id()),
        "{fg:?}"
    );
    let hwnd = fg.target_os_handle.expect("actual owned HWND");
    let key = ComponentKey(name.into());
    let target = gui
        .resolve_target(
            &TargetQuery::new(startup.window, main_view_instance()).component(key.clone()),
        )
        .unwrap();
    let painted = gui.painted_component(&target, &key).unwrap();
    assert_eq!(painted.status, PaintedComponentStatus::Ready);
    assert!(painted.visible && painted.enabled, "{painted:?}");
    let rect = painted
        .bounds
        .expect("actual native bounds")
        .capture_physical;
    let size = gui.window_geometry(startup.window).unwrap();
    assert!(
        rect.x >= 0.0
            && rect.y >= 0.0
            && rect.width > 0.0
            && rect.height > 0.0
            && rect.x + rect.width <= f64::from(size.width)
            && rect.y + rect.height <= f64::from(size.height),
        "native action {name} clips: {rect:?}, {size:?}"
    );
    let motion = gui.os_pointer_move_to(&target, &key, fraction).unwrap();
    let OsInputOutcome::Injected {
        commanded: Some(commanded),
        cursor: Some(cursor),
        ..
    } = motion
    else {
        panic!("actual native pointer unavailable after preflight: {motion:?}");
    };
    assert!(commanded.0.abs_diff(cursor.0) <= 1 && commanded.1.abs_diff(cursor.1) <= 1);
    verify_owned_point(hwnd, cursor);
    let current = gui.os_foreground_state(startup.window).unwrap();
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
    let release = gui
        .resolve_target(&TargetQuery::new(startup.window, main_view_instance()))
        .unwrap();
    assert!(matches!(
        gui.os_mouse_up(&release).unwrap(),
        OsInputOutcome::Injected { .. }
    ));
    gui.settle().unwrap();
    let minted = gui.drain_intents();
    let actions: Vec<_> = minted
        .iter()
        .filter(|mi| {
            mi.expect_receipt
                && matches!(
                    &mi.intent,
                    CommandIntent::Action { control_id, target, action, params, origin_view, .. }
                    if control_id == name && action == expected.action
                        && expected.target.is_none_or(|value| target == value)
                        && params == &expected.params
                        && origin_view.as_deref() == Some(main_view_id().as_str())
                )
        })
        .collect();
    assert_eq!(
        actions.len(),
        1,
        "actual GUI did not mint exact action {name}: {minted:?}"
    );
    eprintln!("AudioBranch-real actual pointer {name}: {commanded:?} {cursor:?}; {rect:?}");
    receipt(gui, receipts, startup.window, &actions[0].command_id)
}

fn capture(gui: &mut RealOsGuiTest, window: WindowId) -> Option<RgbaImage> {
    let target = gui
        .resolve_target(&TargetQuery::new(window, main_view_instance()))
        .unwrap();
    let CaptureOutcome::Captured(image) = gui.capture_frame(&target).unwrap() else {
        return None;
    };
    let meta = gui
        .last_capture_meta()
        .expect("real native capture metadata");
    assert_eq!((meta.width, meta.height), (image.width(), image.height()));
    assert!(meta.backend.starts_with("win32-"), "{meta:?}");
    let (pixels, remainder) = image.pixels().as_chunks::<4>();
    assert_eq!(remainder, b"");
    if pixels
        .first()
        .is_none_or(|first| pixels.iter().all(|p| p[..3] == first[..3]))
    {
        return None;
    }
    eprintln!("AudioBranch-real actual capture: {meta:?}");
    Some(image)
}

fn preflight(gui: &mut RealOsGuiTest, window: WindowId) -> bool {
    let pointer = gui.os_input_preflight(PreflightScope::Pointer);
    if !pointer.effective {
        eprintln!("native pointer preflight unavailable: {pointer:?}");
        return false;
    }
    if gui.request_focus(window, true).is_err()
        || !settle_until(gui, |g| g.window_os_foreground(window).unwrap_or(false), 90).unwrap()
    {
        eprintln!("owned native foreground unavailable");
        return false;
    }
    let fg = gui.os_foreground_state(window).unwrap();
    if !fg.is_target
        || fg.target_os_handle.is_none_or(|hwnd| hwnd == 0)
        || fg.foreground_process_id != Some(std::process::id())
    {
        eprintln!("actual owned HWND unavailable: {fg:?}");
        return false;
    }
    capture(gui, window).is_some()
}

fn select(gui: &mut RealOsGuiTest, start: &Startup, receipts: &Receipts, row: u32, count: u32) {
    let fraction = (f64::from(row) + 1.5) / (f64::from(count) + 1.0);
    let _ = click(
        gui,
        start,
        receipts,
        "arrangement.table",
        (0.1, fraction),
        ExpectedAction {
            action: "select",
            target: None,
            params: Some(json!({"row":row})),
        },
    );
}

fn invoke(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    receipts: &Receipts,
    key: &str,
    target: &str,
) -> Value {
    let actual = click(
        gui,
        start,
        receipts,
        key,
        (0.5, 0.5),
        ExpectedAction {
            action: "invoke",
            target: Some(target),
            params: None,
        },
    );
    assert_eq!(actual["status"], "applied");
    actual
}

// RF intentionally does not record painted input geometry for Label.
// Read-only UI Automation uses the existing AccessKit native Text name
// and bounds from the actual owned HWND, not a guessed crop or synthetic
// target. The exact current model text remains the oracle.
const UIA_TEXT_RECT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$hwnd = [IntPtr]::new([Int64]$env:SYNVELIS_TEST_TAB_HWND)
$pidExpected = [Int32]$env:SYNVELIS_TEST_TAB_PID
$root = [System.Windows.Automation.AutomationElement]::FromHandle($hwnd)
if ($root.Current.ProcessId -ne $pidExpected) { throw 'foreign UIA window' }
$found = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
    [System.Windows.Automation.Condition]::TrueCondition) | Where-Object {
    $_.Current.Name -ceq $env:SYNVELIS_TEST_TEXT_NAME -and
    $_.Current.ControlType.Id -eq [System.Windows.Automation.ControlType]::Text.Id
})
$stable = @($found | Where-Object { $_.Current.AutomationId -ceq $env:SYNVELIS_TEST_TEXT_KEY })
if ($stable.Count -eq 1) { $found = $stable }
if ($found.Count -ne 1) { throw "expected one exact owned Text, found $($found.Count)" }
$target = $found[0]
if ($target.Current.IsOffscreen -or $target.Current.ProcessId -ne $pidExpected) {
    throw 'exact owned Text is not visible'
}
$r = $target.Current.BoundingRectangle
if ($r.IsEmpty) { throw 'empty actual native Text rectangle' }
@{left=$r.Left; top=$r.Top; width=$r.Width; height=$r.Height;
    automation_id=$target.Current.AutomationId} | ConvertTo-Json -Compress
"#;

#[derive(serde::Deserialize, Debug)]
struct NativeTextRect {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
    automation_id: Option<String>,
}

fn text_rect(hwnd: u64, pid: u32, key: &str, text: &str) -> Result<NativeTextRect, String> {
    let result = Command::new("powershell.exe")
        .creation_flags(0x0800_0000)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            UIA_TEXT_RECT,
        ])
        .env("SYNVELIS_TEST_TAB_HWND", hwnd.to_string())
        .env("SYNVELIS_TEST_TAB_PID", pid.to_string())
        .env("SYNVELIS_TEST_TEXT_KEY", key)
        .env("SYNVELIS_TEST_TEXT_NAME", text)
        .output()
        .map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(format!(
            "exact native Text {key} unavailable: {}",
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    serde_json::from_slice(&result.stdout).map_err(|e| e.to_string())
}

fn wait_text_rect(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    key: &str,
    text: &str,
) -> NativeTextRect {
    let initial = gui.os_foreground_state(window).unwrap();
    let pid = std::process::id();
    assert!(initial.is_target && initial.foreground_process_id == Some(pid));
    let hwnd = initial.target_os_handle.expect("actual owned HWND");
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let fg = gui.os_foreground_state(window).unwrap();
        assert!(
            fg.is_target
                && fg.target_os_handle == Some(hwnd)
                && fg.foreground_process_id == Some(pid),
            "native Text owner drift"
        );
        match text_rect(hwnd, pid, key, text) {
            Ok(rect) => return rect,
            Err(detail) if Instant::now() >= deadline => {
                panic!("actual Text measurement unavailable: {detail}")
            }
            Err(detail) => eprintln!("AudioBranch-real bounded actual text readiness: {detail}"),
        }
        gui.settle().unwrap();
    }
}

fn client_rect(gui: &mut RealOsGuiTest, window: WindowId, key: &str, text: &str) -> [f64; 4] {
    let rect = wait_text_rect(gui, window, key, text);
    let geometry = gui.window_geometry(window).unwrap();
    let left = rect.left - f64::from(geometry.origin_x);
    let top = rect.top - f64::from(geometry.origin_y);
    let right = left + rect.width;
    let bottom = top + rect.height;
    assert!(
        [left, top, right, bottom].into_iter().all(f64::is_finite)
            && left >= 0.0
            && top >= 0.0
            && right > left
            && bottom > top
            && right <= f64::from(geometry.width)
            && bottom <= f64::from(geometry.height),
        "actual result {key} clipped: {rect:?}, {geometry:?}"
    );
    let fg = gui.os_foreground_state(window).unwrap();
    assert!(fg.is_target && fg.foreground_process_id == Some(std::process::id()));
    let hwnd = fg.target_os_handle.expect("actual HWND");
    let center = (
        format!("{:.0}", rect.left + rect.width / 2.0)
            .parse()
            .unwrap(),
        format!("{:.0}", rect.top + rect.height / 2.0)
            .parse()
            .unwrap(),
    );
    verify_owned_point(hwnd, center);
    eprintln!(
        "AudioBranch-real actual UIA Text {key} id={:?} bounds={rect:?}",
        rect.automation_id
    );
    [left, top, right, bottom]
}

fn region_changes(before: &RgbaImage, after: &RgbaImage, bounds: [f64; 4], key: &str) {
    let [left, top, right, bottom] = bounds;
    let mut changed = 0_u64;
    let mut first: Option<[u8; 4]> = None;
    let mut nonblank = false;
    for y in 0..after.height() {
        let cy = f64::from(y) + 0.5;
        if cy < top || cy >= bottom {
            continue;
        }
        for x in 0..after.width() {
            let cx = f64::from(x) + 0.5;
            if cx < left || cx >= right {
                continue;
            }
            let pixel = after.pixel(x, y).unwrap();
            if let Some(base) = first {
                nonblank |= pixel[..3] != base[..3];
            } else {
                first = Some(pixel);
            }
            if before.pixel(x, y).unwrap()[..3] != pixel[..3] {
                changed += 1;
            }
        }
    }
    assert!(
        nonblank && changed > 0,
        "actual native Text region {key} must be nonblank and change"
    );
    eprintln!("AudioBranch-real actual UIA Text region {key}, changed pixels={changed}");
}

fn changed_pixels(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    before: &RgbaImage,
    shown: &Observation,
) -> usize {
    let result_key = ComponentKey("audio-branches.result".into());
    let mounted = gui
        .resolve_target(
            &TargetQuery::new(window, main_view_instance()).component(result_key.clone()),
        )
        .unwrap();
    let passive = gui.painted_component(&mounted, &result_key).unwrap();
    assert_eq!(passive.status, PaintedComponentStatus::NotTargetable);
    let result = client_rect(gui, window, &result_key.0, shown.result.as_deref().unwrap());
    let first = client_rect(
        gui,
        window,
        "audio-branches.first-change",
        shown.first_change.as_deref().unwrap(),
    );
    let after = capture(gui, window).expect("actual post-compare native capture");
    assert_eq!(
        (before.width(), before.height()),
        (after.width(), after.height())
    );
    region_changes(before, &after, result, &result_key.0);
    region_changes(before, &after, first, "audio-branches.first-change");
    let changed = before
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.pixels().as_chunks::<4>().0)
        .filter(|(a, b)| a[..3] != b[..3])
        .count();
    assert!(changed > 0);
    eprintln!("AudioBranch-real actual native result and field, total changed pixels={changed}");
    changed
}

fn compare_selected(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    latest: &Observed,
    receipts: &Receipts,
    initial: &Observation,
) -> (Observation, usize) {
    select(gui, start, receipts, 0, 2);
    let selected_label = format!("Clip: {}", start.clip.to_tagged());
    let adopted_label = format!(
        "Adopted: {} rev {}",
        start.adopted.branch.to_tagged(),
        start.adopted.revision.0
    );
    let selected = wait(gui, latest, |obs| {
        obs.selection.as_deref() == Some(selected_label.as_str())
            && obs.adopted.as_deref() == Some(adopted_label.as_str())
            && obs.pin_target.is_some()
    });
    selected.assert_same_live_engine(initial);
    assert!(selected.compare_target.is_none(), "explicit pin required");
    let before = capture(gui, start.window).expect("actual before image");

    let pin_key = format!("audio-branches.pin.{}", start.candidate.branch.to_tagged());
    let pin = invoke(
        gui,
        start,
        receipts,
        &pin_key,
        selected.pin_target.as_deref().unwrap(),
    );
    assert_eq!(pin["pinned"], json!(start.candidate));
    let pinned_label = format!(
        "Pinned: {} rev {}",
        start.candidate.branch.to_tagged(),
        start.candidate.revision.0
    );
    let pinned = wait(gui, latest, |obs| {
        obs.pinned.as_deref() == Some(pinned_label.as_str()) && obs.compare_target.is_some()
    });
    pinned.assert_same_live_engine(initial);
    let compared = invoke(
        gui,
        start,
        receipts,
        "audio-branches.compare",
        pinned.compare_target.as_deref().unwrap(),
    );
    assert_eq!(compared["compared"], json!(true));
    assert_eq!(compared["set"], json!(start.set));
    assert_eq!(compared["left"], json!(start.adopted));
    assert_eq!(compared["right"], json!(start.candidate));
    let shown = wait(gui, latest, |obs| {
        obs.result.as_ref().is_some_and(|text| {
            text.starts_with("Compared: different;") && text.ends_with("Signal not measured.")
        })
    });
    shown.assert_same_live_engine(initial);
    assert_eq!(shown.equality.as_deref(), Some("equality: different"));
    assert!(
        shown
            .first_change
            .as_ref()
            .is_some_and(|text| !text.is_empty()),
        "{shown:?}"
    );
    assert!(
        shown
            .signal
            .as_ref()
            .is_some_and(|text| text.to_ascii_lowercase().contains("unavailable")),
        "{shown:?}"
    );
    assert_eq!(shown.adopted.as_deref(), Some(adopted_label.as_str()));
    assert_eq!(shown.pinned.as_deref(), Some(pinned_label.as_str()));
    let changed = changed_pixels(gui, start.window, &before, &shown);
    (shown, changed)
}

fn actual(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    latest: &Observed,
    receipts: &Receipts,
    request_after: &AtomicBool,
) -> Option<usize> {
    if !preflight(gui, start.window) {
        return None;
    }
    let initial = wait(gui, latest, |_| true);
    assert_eq!(initial.rows, 2);
    assert_ne!(start.clip, start.foreign_clip);
    assert_eq!(initial.map.project_revision, start.revision);
    assert_eq!(initial.built_revision, start.revision);
    assert_eq!(
        receipt(gui, receipts, start.window, "native-branch-before"),
        start.expected_info
    );
    assert_eq!(inventory(&start.bundle), start.disk);
    let (shown, changed) = compare_selected(gui, start, latest, receipts, &initial);

    let clear = invoke(
        gui,
        start,
        receipts,
        "audio-branches.clear",
        shown.clear_target.as_deref().unwrap(),
    );
    assert_eq!(clear["cleared"], json!(true));
    let cleared = wait(gui, latest, |obs| {
        obs.compare_target.is_none() && obs.equality.is_none()
    });
    cleared.assert_same_live_engine(&initial);
    select(gui, start, receipts, 1, 2);
    let foreign = wait(gui, latest, |obs| {
        obs.selection.is_none() && obs.compare_target.is_none() && obs.pin_target.is_none()
    });
    foreign.assert_same_live_engine(&initial);
    assert!(foreign.equality.is_none());

    request_after.store(true, Ordering::Release);
    let after = wait(gui, latest, |obs| obs.pcm_checked_after);
    after.assert_same_live_engine(&initial);
    assert_eq!(
        receipt(gui, receipts, start.window, "native-branch-after"),
        start.expected_info
    );
    assert_eq!(inventory(&start.bundle), start.disk);
    Some(changed)
}

#[test]
#[ignore = "requires an actual Windows interactive desktop and pointer/pixel capture"]
fn real_windows_selected_audio_clip_compare_is_read_only() {
    let latest: Observed = Arc::new(Mutex::new(None));
    let receipts: Receipts = Arc::new(Mutex::new(Vec::new()));
    let request_after = Arc::new(AtomicBool::new(false));
    let setup_latest = Arc::clone(&latest);
    let setup_receipts = Arc::clone(&receipts);
    let setup_request = Arc::clone(&request_after);
    let (tx, rx) = mpsc::channel();
    let mut ran = false;
    let result = RealOsGuiTest::run_with_app(
        RealWindowOptions::default(),
        move |driver| setup(driver, setup_latest, setup_receipts, setup_request, &tx),
        |gui, windows| {
            ran = true;
            let start = rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(windows, &[start.window]);
            actual(gui, &start, &latest, &receipts, &request_after)
        },
    );
    match result {
        Ok(Some(changed)) => println!(
            "AUDIO_BRANCH_REAL verdict=PASS: actual Win32 pointer, exact pin/compare receipts and visible result, unchanged live engine and Project/Saved bytes, independent ordinary PCM; pixels={changed}"
        ),
        Ok(None) => println!("AUDIO_BRANCH_REAL verdict=NOTRUN: native preflight unavailable"),
        Err(error) if !ran => println!("AUDIO_BRANCH_REAL verdict=NOTRUN: startup {error}"),
        Err(error) => panic!("native AudioClip session failed after startup: {error}"),
    }
}

// Same read-only owned-point/work-area check as existing VCS native
// scenarios. No input is injected by PowerShell; the actual pointer is
// exclusively the pinned RF OS input adapter.
const OWNED_POINT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SynvelisAudioBranchPoint {
    [StructLayout(LayoutKind.Sequential)]
    public struct Point { public int X; public int Y; }
    [DllImport("user32.dll")]
    public static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32.dll")]
    public static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
    public static bool IsOwned(long hwnd, int x, int y) {
        var p = new Point { X = x, Y = y };
        return GetAncestor(WindowFromPoint(p), 2) == new IntPtr(hwnd);
    }
}
'@
$owned = [int64]$env:SYNVELIS_TEST_TAB_HWND
$x = [int]$env:SYNVELIS_TEST_POINT_X
$y = [int]$env:SYNVELIS_TEST_POINT_Y
$area = [System.Windows.Forms.Screen]::FromHandle([IntPtr]::new($owned)).WorkingArea
@{
    owned = [SynvelisAudioBranchPoint]::IsOwned($owned, $x, $y)
    work_area = @($area.X, $area.Y, $area.Width, $area.Height)
} | ConvertTo-Json -Compress
"#;

#[derive(serde::Deserialize)]
struct PointObservation {
    owned: bool,
    work_area: [i32; 4],
}

fn verify_owned_point(hwnd: u64, point: (i32, i32)) {
    let output = Command::new("powershell.exe")
        .creation_flags(0x0800_0000)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            OWNED_POINT,
        ])
        .env("SYNVELIS_TEST_TAB_HWND", hwnd.to_string())
        .env("SYNVELIS_TEST_POINT_X", point.0.to_string())
        .env("SYNVELIS_TEST_POINT_Y", point.1.to_string())
        .output()
        .expect("actual read-only HWND hit probe");
    assert!(
        output.status.success(),
        "native hit probe: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let measured: PointObservation = serde_json::from_slice(&output.stdout).unwrap();
    eprintln!(
        "AudioBranch-real actual owned point {point:?} HWND={hwnd} work={:?} owned={}",
        measured.work_area, measured.owned
    );
    assert!(
        measured.owned,
        "real pointer point is not inside the selected owned HWND"
    );
}

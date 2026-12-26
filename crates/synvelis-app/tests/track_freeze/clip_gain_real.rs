//! Actual Windows Hosted pointer and keyboard for selected Clip Gain Bake.
//! No semantic submission, guessed coordinate, physical device or resize.
use super::{
    clip_gain_fixture::{Oracle, assert_pcm, fresh_after_mounted_save, musical_clip, revision},
    *,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    os::windows::process::CommandExt,
    path::Path,
    process::Command,
    rc::Rc,
    sync::{Arc, Mutex, atomic::AtomicU8, mpsc},
    time::Duration,
};

use ruviform_ui::{
    CloseDecision, DriverEvent, Event, Intent, LogicalPosition, LogicalSize, MonitorInfo, UiError,
    WindowCapabilities, WindowDriver, WindowId, WindowLifecycle, WindowSpec,
    behavior::CommandIntent,
    view::{ComponentKey, ComponentSpec, ViewHost, ViewSpec},
};
use ruviform_ui_gpui::{
    GpuiDriver, PaintedComponentStatus, RealOsGuiTest, RealWindowOptions,
    os_input::{OsInputOutcome, OsKey, PreflightScope},
};
use ruviform_ui_test::{
    CaptureOutcome, ScenarioTarget, SemanticGuiTest, TargetQuery, VisualGuiTest, golden::RgbaImage,
    settle_until,
};
use serde_json::{Value, json};
use synvelis_app::{
    MainScreenState, NativeShell, main_screen_spec, main_view_id, main_view_instance,
    main_view_targets, mount_main_view,
};
use synvelis_project::{ClipId, ProjectRevision, SourceId, control::clip_gain::target_of};
use synvelis_workspace::EnginePort;

type Receipts = Arc<Mutex<Vec<(WindowId, Event)>>>;
type Observed = Arc<Mutex<Option<Observation>>>;
type Handler = Box<dyn FnMut(DriverEvent, &mut dyn WindowDriver)>;

// Observe actual product replies while forwarding the same events unchanged.
struct Observer<'a> {
    driver: &'a mut dyn WindowDriver,
    receipts: &'a Receipts,
}

impl WindowDriver for Observer<'_> {
    fn capabilities(&self) -> WindowCapabilities {
        self.driver.capabilities()
    }
    fn create_window(&mut self, spec: &WindowSpec) -> Result<WindowId, UiError> {
        self.driver.create_window(spec)
    }
    fn create_mounted_window(
        &mut self,
        spec: &WindowSpec,
        host: ViewHost,
    ) -> Result<WindowId, UiError> {
        self.driver.create_mounted_window(spec, host)
    }
    fn update_mounted_window(&mut self, window: WindowId, spec: ViewSpec) -> Result<(), UiError> {
        self.driver.update_mounted_window(window, spec)
    }
    fn resize(&mut self, window: WindowId, size: LogicalSize) -> Result<(), UiError> {
        self.driver.resize(window, size)
    }
    fn focus(&mut self, window: WindowId, focused: bool) -> Result<(), UiError> {
        self.driver.focus(window, focused)
    }
    fn request_close(&mut self, window: WindowId) {
        self.driver.request_close(window);
    }
    fn respond_close(&mut self, window: WindowId, decision: CloseDecision) -> Result<(), UiError> {
        self.driver.respond_close(window, decision)
    }
    fn destroy_window(&mut self, window: WindowId) -> Result<(), UiError> {
        self.driver.destroy_window(window)
    }
    fn post_event(&mut self, window: WindowId, event: &Event) {
        if matches!(event, Event::Result { .. }) {
            self.receipts.lock().unwrap().push((window, event.clone()));
        }
        self.driver.post_event(window, event);
    }
    fn windows(&self) -> Vec<WindowId> {
        self.driver.windows()
    }
    fn monitors(&self) -> Vec<MonitorInfo> {
        self.driver.monitors()
    }
    fn exit(&mut self) {
        self.driver.exit();
    }
}

#[derive(Clone, Debug)]
struct Offer {
    name: String,
    target: String,
    action: String,
}

#[derive(Clone, Debug)]
struct Observation {
    labels: BTreeMap<String, String>,
    offers: BTreeMap<String, Offer>,
    map_revision: ProjectRevision,
    built_revision: ProjectRevision,
    generation: Option<u64>,
    graph_builds: u64,
    checkpoint: u8,
}

impl Observation {
    fn read(state: &MainScreenState, engine: &SessionRoutingEngine, checkpoint: u8) -> Self {
        let Some(ComponentSpec::Panel(panel)) = state.clip_gain_panel.as_deref() else {
            panic!("actual product Clip Gain panel");
        };
        let mut labels = BTreeMap::new();
        let mut offers = BTreeMap::new();
        for component in &panel.children {
            match component {
                ComponentSpec::Label(label) => {
                    labels.insert(label.key.0.clone(), label.text.clone());
                }
                ComponentSpec::Button(button) => {
                    offers.insert(
                        button.key.0.clone(),
                        Offer {
                            name: button.key.0.clone(),
                            target: button.target.clone(),
                            action: button.action.clone(),
                        },
                    );
                }
                ComponentSpec::Input(input) => {
                    let name = input.key.0.clone();
                    offers.insert(
                        name.clone(),
                        Offer {
                            name,
                            target: input.target.clone(),
                            action: input.action.clone(),
                        },
                    );
                }
                ComponentSpec::Table(table) => {
                    if let Some(select) = &table.selection {
                        offers.insert(
                            table.key.0.clone(),
                            Offer {
                                name: table.key.0.clone(),
                                target: select.target.clone(),
                                action: "select".into(),
                            },
                        );
                    }
                }
                _ => (),
            }
        }
        Self {
            labels,
            offers,
            map_revision: revision(engine),
            built_revision: engine.last_built_revision(),
            generation: engine.control_generation(),
            graph_builds: engine.graph_builds(),
            checkpoint,
        }
    }

    fn offer(&self, prefix: &str) -> Option<&Offer> {
        self.offers
            .values()
            .find(|offer| offer.name.starts_with(prefix))
    }

    fn label(&self, name: &str) -> &str {
        self.labels.get(name).map_or("", String::as_str)
    }

    fn assert_same_engine(&self, before: &Self) {
        assert_eq!(self.map_revision, before.map_revision);
        assert_eq!(self.built_revision, before.built_revision);
        assert_eq!(self.generation, before.generation);
        assert_eq!(self.graph_builds, before.graph_builds);
    }
}

struct Startup {
    window: WindowId,
    root: PathBuf,
    bundle: PathBuf,
    original: PathBuf,
    bytes: Vec<u8>,
    disk: BTreeMap<PathBuf, Vec<u8>>,
    selected: ClipId,
    sibling: ClipId,
    source: SourceId,
    info: Value,
}

fn inventory(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, folder: &Path, map: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                walk(root, &path, map);
            } else {
                assert!(entry.file_type().unwrap().is_file());
                map.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut map = BTreeMap::new();
    walk(root, root, &mut map);
    map
}

fn info(shell: &mut NativeShell, driver: &mut dyn WindowDriver, window: WindowId, id: &str) {
    shell.handle(
        DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Action(Intent::new(id, "syn.project.info", json!({}))),
        },
        driver,
    );
}

struct NativeFixture {
    scratch: Scratch,
    app: SynvelisApp,
    engine: SessionRoutingEngine,
    start: Startup,
}

fn fixture(driver: &mut GpuiDriver) -> Result<NativeFixture, UiError> {
    let (scratch, bundle, mut app) = selected_bundle("native Clip Gain");
    let media = bundle.join("media");
    let bytes = wav_pcm16(2, 48000, 512);
    let (original, source) = register_fixture_source(&mut app, &media, &bytes);
    assert_eq!(app.workspace().session().project().ppqn.0, 960);
    let selected = musical_clip(app.workspace_mut().session_mut(), "Selected", source, 4);
    let sibling = musical_clip(app.workspace_mut().session_mut(), "Sibling", source, 16);
    let project = app.workspace().session().project();
    assert_eq!(target_of(project, selected), None);
    assert_eq!(target_of(project, sibling), None);
    assert_eq!(project.control.sources.len(), 0);
    assert_eq!(project.control.assignments.len(), 0);
    let actual = engine(media);
    app.attach_routing_engine(actual.clone());
    op(
        app.workspace_mut().session_mut(),
        ProjectOp::SetProjectName {
            name: "native Clip Gain fixture".into(),
        },
    );
    app.project_save().unwrap();
    assert_pcm(&actual, Oracle::Unity);
    let host = mount_main_view(
        &app.attach_epoch_allocator(),
        &app.main_screen_cell().borrow(),
    )
    .unwrap();
    let window = driver.create_mounted_window(
        &WindowSpec {
            title: "Synvelis Clip Gain native linked Bake".into(),
            logical_size: LogicalSize::new(1000, 660),
            position: Some(LogicalPosition::new(16, 16)),
            ..WindowSpec::default()
        },
        host,
    )?;
    let start = Startup {
        window,
        root: scratch.0.clone(),
        disk: inventory(&bundle),
        bundle,
        original,
        bytes,
        selected,
        sibling,
        source,
        info: app.project_info(),
    };
    Ok(NativeFixture {
        scratch,
        app,
        engine: actual,
        start,
    })
}

fn setup(
    driver: &mut GpuiDriver,
    observed: Observed,
    receipts: Receipts,
    request: Arc<AtomicU8>,
    tx: &mpsc::Sender<Startup>,
) -> Result<Handler, UiError> {
    let NativeFixture {
        scratch,
        app,
        engine,
        start,
    } = fixture(driver)?;
    let window = start.window;
    let screen: Rc<RefCell<MainScreenState>> = app.main_screen_cell();
    let mut applied = screen.borrow().clone();
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    tx.send(start).unwrap();
    let mut attached = false;
    let mut checkpoint = 0;
    Ok(Box::new(move |event, driver| {
        let _ = &scratch;
        let ready = matches!(&event,DriverEvent::Windowed{window:current,event:WindowLifecycle::Ready} if *current==window);
        let tick = matches!(&event, DriverEvent::Tick);
        let mut driver = Observer {
            driver,
            receipts: &receipts,
        };
        shell.handle(event, &mut driver);
        if ready && !attached {
            shell
                .attach_view(&mut driver, window, &main_view_id(), &main_view_targets())
                .unwrap();
            attached = true;
            info(&mut shell, &mut driver, window, "native-gain-before");
        }
        if !attached {
            return;
        }
        if tick {
            let next = request.swap(0, Ordering::AcqRel);
            if next != 0 {
                assert_pcm(
                    &engine,
                    if next == 1 {
                        Oracle::Unity
                    } else {
                        Oracle::Original
                    },
                );
                info(
                    &mut shell,
                    &mut driver,
                    window,
                    &format!("native-gain-check-{next}"),
                );
                checkpoint = next;
            }
        }
        let state = screen.borrow().clone();
        if state != applied {
            driver
                .update_mounted_window(window, main_screen_spec(&state))
                .unwrap();
            applied = state.clone();
        }
        *observed.lock().unwrap() = Some(Observation::read(&state, &engine, checkpoint));
    }))
}

fn wait(
    gui: &mut RealOsGuiTest,
    observed: &Observed,
    condition: impl Fn(&Observation) -> bool,
) -> Observation {
    assert!(
        settle_until(
            gui,
            |_| observed.lock().unwrap().as_ref().is_some_and(&condition),
            120
        )
        .unwrap(),
        "actual Clip Gain projection did not advance: {:?}",
        *observed.lock().unwrap()
    );
    observed.lock().unwrap().clone().unwrap()
}

fn actual_receipt(
    gui: &mut RealOsGuiTest,
    receipts: &Receipts,
    window: WindowId,
    id: &str,
) -> Value {
    assert!(
        settle_until(
            gui,
            |_| receipts.lock().unwrap().iter().any(|(owner, event)| {
                *owner == window && matches!(event,Event::Result{id:actual,..} if actual==id)
            }),
            120
        )
        .unwrap(),
        "actual result missing: {id}"
    );
    let log = receipts.lock().unwrap();
    let entries: Vec<_> = log
        .iter()
        .filter_map(|(owner, event)| match event {
            Event::Result {
                id: actual,
                ok,
                data,
                error,
                ..
            } if *owner == window && actual == id => Some((*ok, data, error)),
            _ => None,
        })
        .collect();
    assert_eq!(entries.len(), 1, "one actual receipt for {id}");
    let (ok, data, error) = entries[0];
    assert!(ok && error.is_none(), "{entries:?}");
    data.clone().unwrap_or(Value::Null)
}

const OWNED_POINT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SynvelisClipGainPoint {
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
@{ owned = [SynvelisClipGainPoint]::IsOwned($owned,$x,$y); work = @($area.X,$area.Y,$area.Width,$area.Height) } | ConvertTo-Json -Compress
"#;

#[derive(serde::Deserialize)]
struct Hit {
    owned: bool,
    work: [i32; 4],
}

pub(super) fn owned_workarea(hwnd: u64, cursor: (i32, i32)) -> [i32; 4] {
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
        .env("SYNVELIS_TEST_POINT_X", cursor.0.to_string())
        .env("SYNVELIS_TEST_POINT_Y", cursor.1.to_string())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let hit: Hit = serde_json::from_slice(&output.stdout).unwrap();
    let [x, y, w, h] = hit.work;
    assert!(
        hit.owned
            && cursor.0 >= x
            && cursor.1 >= y
            && cursor.0 < x.saturating_add(w)
            && cursor.1 < y.saturating_add(h),
        "actual owned cursor {cursor:?} HWND={hwnd} work={:?} owned={}",
        hit.work,
        hit.owned
    );
    hit.work
}

fn capture(gui: &mut RealOsGuiTest, window: WindowId, stage: &str) -> Option<RgbaImage> {
    let t = gui
        .resolve_target(&TargetQuery::new(window, main_view_instance()))
        .unwrap();
    let CaptureOutcome::Captured(image) = gui.capture_frame(&t).unwrap() else {
        return None;
    };
    let meta = gui.last_capture_meta().unwrap();
    assert!(
        meta.backend.starts_with("win32-")
            && (meta.width, meta.height) == (image.width(), image.height())
    );
    println!("CLIP_GAIN_REAL capture {stage}: {meta:?}");
    if let Some(directory) = std::env::var_os("SYNVELIS_CLIP_GAIN_REAL_EVIDENCE") {
        let directory = PathBuf::from(directory);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(format!("{stage}.png")),
            image.to_png().unwrap(),
        )
        .unwrap();
    }
    let pixels = image.pixels().as_chunks::<4>().0;
    pixels
        .first()
        .is_some_and(|first| pixels.iter().any(|x| x[..3] != first[..3]))
        .then_some(image)
}

fn require_foreground(gui: &mut RealOsGuiTest, window: WindowId) -> u64 {
    let fg = gui.os_foreground_state(window).unwrap();
    assert!(
        fg.is_target && fg.foreground_process_id == Some(std::process::id()),
        "{fg:?}"
    );
    fg.target_os_handle.expect("actual owned HWND")
}

fn click_point(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    name: &str,
    fraction: (f64, f64),
) -> ScenarioTarget {
    gui.settle().unwrap();
    let hwnd = require_foreground(gui, start.window);
    let key = ComponentKey(name.into());
    let target = gui
        .resolve_target(
            &TargetQuery::new(start.window, main_view_instance()).component(key.clone()),
        )
        .unwrap();
    let painted = gui.painted_component(&target, &key).unwrap();
    let geo = gui.window_geometry(start.window).unwrap();
    println!("CLIP_GAIN_REAL candidate {name}: {painted:?}, client {geo:?}, HWND={hwnd}");
    let _ = capture(gui, start.window, "before-action");
    assert_eq!(
        painted.status,
        PaintedComponentStatus::Ready,
        "actual control not targetable: {name}"
    );
    assert!(
        painted.visible && painted.enabled,
        "actual control unavailable: {name}"
    );
    let rect = painted
        .bounds
        .expect("actual painted action bounds")
        .capture_physical;
    assert!(
        rect.x >= 0.0
            && rect.y >= 0.0
            && rect.width > 0.0
            && rect.height > 0.0
            && rect.x + rect.width <= f64::from(geo.width)
            && rect.y + rect.height <= f64::from(geo.height),
        "CLIP_GAIN_REAL blocked before click: {name} clipped {rect:?} client {geo:?}"
    );
    let movement = gui.os_pointer_move_to(&target, &key, fraction).unwrap();
    let OsInputOutcome::Injected {
        commanded: Some(commanded),
        cursor: Some(cursor),
        ..
    } = movement
    else {
        panic!("actual pointer not delivered: {movement:?}");
    };
    assert!(commanded.0.abs_diff(cursor.0) <= 1 && commanded.1.abs_diff(cursor.1) <= 1);
    let [x, y, w, h] = owned_workarea(hwnd, cursor);
    let left = f64::from(geo.origin_x) + rect.x;
    let top = f64::from(geo.origin_y) + rect.y;
    assert!(
        left >= f64::from(x)
            && top >= f64::from(y)
            && left + rect.width <= f64::from(x) + f64::from(w)
            && top + rect.height <= f64::from(y) + f64::from(h),
        "CLIP_GAIN_REAL blocked before click: {name} clipped {rect:?} workarea {:?}",
        [x, y, w, h]
    );
    assert_eq!(require_foreground(gui, start.window), hwnd);
    assert!(matches!(
        gui.os_mouse_down(&target).unwrap(),
        OsInputOutcome::Injected { .. }
    ));
    let released = gui
        .resolve_target(&TargetQuery::new(start.window, main_view_instance()))
        .unwrap();
    let outcome = gui.os_mouse_up(&released).unwrap();
    assert!(
        matches!(&outcome, OsInputOutcome::Injected { .. }),
        "actual mouse-up {outcome:?}"
    );
    gui.settle().unwrap();
    println!(
        "CLIP_GAIN_REAL actual pointer {name}: {commanded:?}/{cursor:?} owned HWND={hwnd} inside workarea {:?}",
        [x, y, w, h]
    );
    target
}

fn action_receipt(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    receipts: &Receipts,
    name: &str,
    expected_target: Option<&str>,
    action: &str,
    params: Option<&Value>,
) -> Value {
    let minted = gui.drain_intents();
    let actual:Vec<_>=minted.iter().filter(|entry| entry.expect_receipt && matches!(&entry.intent,
        CommandIntent::Action{control_id,target,action:kind,params:value,origin_view,..}
        if control_id==name && expected_target.is_none_or(|expected|target==expected) &&
        kind==action && value.as_ref()==params && origin_view.as_deref()==Some(main_view_id().as_str())
    )).collect();
    assert_eq!(
        actual.len(),
        1,
        "actual command mismatch for {name}: {minted:?}"
    );
    actual_receipt(gui, receipts, start.window, &actual[0].command_id)
}

fn button(gui: &mut RealOsGuiTest, start: &Startup, receipts: &Receipts, offer: &Offer) -> Value {
    let _ = gui.drain_intents();
    let _ = click_point(gui, start, &offer.name, (0.5, 0.5));
    action_receipt(
        gui,
        start,
        receipts,
        &offer.name,
        Some(&offer.target),
        &offer.action,
        None,
    )
}

fn table(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    receipts: &Receipts,
    name: &str,
    target: Option<&str>,
    rows: u32,
) -> Value {
    let _ = gui.drain_intents();
    let _ = click_point(gui, start, name, (0.1, 1.5 / (f64::from(rows) + 1.0)));
    action_receipt(
        gui,
        start,
        receipts,
        name,
        target,
        "select",
        Some(&json!({"row":0})),
    )
}

fn submit(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    receipts: &Receipts,
    offer: &Offer,
    text: &str,
) -> Value {
    let _ = gui.drain_intents();
    let target = click_point(gui, start, &offer.name, (0.5, 0.5));
    let key = ComponentKey(offer.name.clone());
    let initial = gui
        .input_state(&target, &key)
        .unwrap()
        .expect("actual editor state");
    assert_eq!(initial.0, "", "new serial owns a fresh editor");
    assert!(matches!(
        gui.os_type_text(&target, text).unwrap(),
        OsInputOutcome::Injected { .. }
    ));
    assert!(
        settle_until(
            gui,
            |g| g
                .input_state(&target, &key)
                .unwrap()
                .is_some_and(|(draft, error)| draft == text && error.is_none()),
            120
        )
        .unwrap(),
        "actual keyboard draft did not reach selected input: {}",
        offer.name
    );
    assert!(matches!(
        gui.os_press_key(&target, OsKey::Enter).unwrap(),
        OsInputOutcome::Injected { .. }
    ));
    gui.settle().unwrap();
    action_receipt(
        gui,
        start,
        receipts,
        &offer.name,
        Some(&offer.target),
        &offer.action,
        Some(&json!({"text":text})),
    )
}

// Undo/Redo have an independent plugin-state observation receipt even
// for a project with no processors. Check its exact non-applicable result
// rather than treating that receipt as an authored Project mutation.
fn check_history_info(info: &mut Value, next: u8, expected: u64, generation: Option<u64>) {
    let operation = if next == 6 { "undo" } else { "redo" };
    let object = info.as_object_mut().unwrap();
    let restore = object
        .remove("plugin_state_restore")
        .expect("actual history state restore receipt");
    let history = object
        .remove("plugin_state_undo_restore")
        .expect("actual history content receipt");
    assert_eq!(history["operation"], operation);
    assert_eq!(history["before_revision"], json!(expected - 1));
    assert_eq!(history["after_revision"], json!(expected));
    assert_eq!(history["content_outcome"], "applied");
    assert!(generation.is_some());
    assert_eq!(history["after_generation"], json!(generation));
    assert_eq!(
        history["before_generation"]
            .as_u64()
            .and_then(|value| value.checked_add(1)),
        generation
    );
    assert_eq!(history["recreation"]["kind"], "no_recreation_observed");
    assert_eq!(history["endpoint_transitions"], json!([]));
    assert_eq!(history["state_restore"], restore);
    assert_eq!(restore["operation"], operation);
    assert_eq!(restore["verdict"], "no_op");
    assert_eq!(restore["selection"], "not_applicable");
    assert_eq!(restore["admission"], "not_applicable");
    assert_eq!(restore["execution"], "not_applicable");
    assert_eq!(restore["atomicity"], "not_applicable");
    assert_eq!(restore["failure_reason"], "no_project_processors");
    assert_eq!(restore["records"], json!([]));
    assert_eq!(restore["missing_states"], json!([]));
    assert_eq!(restore["coverage_issues"], json!([]));
    assert_eq!(restore["failure_causes"], json!([]));
    assert_eq!(restore["coverage_issue_count"], json!(0));
}

fn check(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    observed: &Observed,
    receipts: &Receipts,
    request: &AtomicU8,
    next: u8,
    expected: u64,
) -> Observation {
    request.store(next, Ordering::Release);
    let value = wait(gui, observed, |obs| obs.checkpoint == next);
    let mut info = actual_receipt(
        gui,
        receipts,
        start.window,
        &format!("native-gain-check-{next}"),
    );
    if matches!(next, 6 | 7) {
        check_history_info(&mut info, next, expected, value.generation);
    }
    let mut want = start.info.clone();
    want["revision"] = json!(expected);
    assert_eq!(info, want);
    assert_eq!(inventory(&start.bundle), start.disk);
    value
}

fn changed(value: &Value, start: &Startup, rev: u64) {
    assert_eq!(value["status"], "applied");
    assert_eq!(value["clip_id"], json!(start.selected.to_tagged()));
    assert_eq!(value["revision"], json!(rev));
}

fn author(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    observed: &Observed,
    receipts: &Receipts,
    initial: u64,
) {
    let _ = table(gui, start, receipts, "arrangement.table", None, 2);
    let selected = wait(gui, observed, |o| {
        o.offer("clip-gain.create").is_some()
            && o.label("clip-gain.selection")
                .contains(&start.selected.to_tagged())
    });
    let create = button(
        gui,
        start,
        receipts,
        selected.offer("clip-gain.create").unwrap(),
    );
    changed(&create, start, initial + 1);
    let made = wait(gui, observed, |o| {
        o.offer("clip-gain.create-source.").is_some()
    });
    let source = submit(
        gui,
        start,
        receipts,
        made.offer("clip-gain.create-source.").unwrap(),
        "0,1,1,480",
    );
    changed(&source, start, initial + 2);
    let sources = wait(gui, observed, |o| o.offer("clip-gain.sources").is_some());
    let selected = table(
        gui,
        start,
        receipts,
        "clip-gain.sources",
        Some(&sources.offer("clip-gain.sources").unwrap().target),
        1,
    );
    assert_eq!(selected["selected"], json!(true));
    let attach = wait(gui, observed, |o| o.offer("clip-gain.attach.").is_some());
    let applied = submit(
        gui,
        start,
        receipts,
        attach.offer("clip-gain.attach.").unwrap(),
        "-0.5,bipolar",
    );
    changed(&applied, start, initial + 3);
}

fn preview(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    observed: &Observed,
    receipts: &Receipts,
    rev: u64,
) -> Observation {
    let offer = wait(gui, observed, |o| o.offer("clip-gain.preview.").is_some());
    let result = submit(
        gui,
        start,
        receipts,
        offer.offer("clip-gain.preview.").unwrap(),
        "48,52",
    );
    assert_eq!(result["preview_ready"], json!(true));
    assert_eq!(result["clip_id"], json!(start.selected.to_tagged()));
    assert_eq!(result["revision"], json!(rev));
    assert_eq!(result["frames"], json!(4));
    let ready = wait(gui, observed, |o| o.offer("clip-gain.apply").is_some());
    assert!(ready.label("clip-gain.preview-result").contains("[48, 52)"));
    assert!(
        ready
            .label("clip-gain.preview-result")
            .contains("4 exact frames")
    );
    ready
}

fn toolbar(gui: &mut RealOsGuiTest, start: &Startup, receipts: &Receipts, key: &str, action: &str) {
    let _ = gui.drain_intents();
    let _ = click_point(gui, start, key, (0.5, 0.5));
    let _ = action_receipt(gui, start, receipts, key, None, action, None);
}

fn apply_preview(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    observed: &Observed,
    receipts: &Receipts,
    request: &AtomicU8,
    rev: u64,
    authored: &Observation,
) {
    let before = capture(gui, start.window, "before-preview").unwrap();
    let shown = preview(gui, start, observed, receipts, rev);
    let after = capture(gui, start.window, "preview").unwrap();
    assert_eq!(
        (before.width(), before.height()),
        (after.width(), after.height())
    );
    let pixels = before
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.pixels().as_chunks::<4>().0)
        .filter(|(a, b)| a[..3] != b[..3])
        .count();
    assert!(pixels > 0, "actual rendered Preview did not change");
    println!("CLIP_GAIN_REAL actual preview changed pixels={pixels}");
    check(gui, start, observed, receipts, request, 3, rev).assert_same_engine(authored);
    let retired = shown.offer("clip-gain.apply").unwrap().target.clone();
    let cancel = button(
        gui,
        start,
        receipts,
        shown.offer("clip-gain.cancel").unwrap(),
    );
    assert_eq!(cancel["cancelled"], json!(true));
    assert_eq!(cancel["revision"], json!(rev));
    let cleared = wait(gui, observed, |o| o.offer("clip-gain.preview.").is_some());
    assert!(cleared.offer("clip-gain.apply").is_none());
    check(gui, start, observed, receipts, request, 4, rev).assert_same_engine(authored);
    let ready = preview(gui, start, observed, receipts, rev);
    let offer = ready.offer("clip-gain.apply").unwrap();
    assert_ne!(offer.target, retired);
    let result = button(gui, start, receipts, offer);
    changed(&result, start, rev + 1);
    assert_eq!(result["points"], json!(4));
    let baked = wait(gui, observed, |o| {
        o.label("clip-gain.baked").contains("4 exact frames")
    });
    assert!(baked.offer("clip-gain.apply").is_none());
    let _ = check(gui, start, observed, receipts, request, 5, rev + 1);
}

fn actual(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    observed: &Observed,
    receipts: &Receipts,
    request: &AtomicU8,
) -> bool {
    let preflight = gui.os_input_preflight(PreflightScope::PointerAndKeyboard);
    if !preflight.effective {
        println!("CLIP_GAIN_REAL preflight unavailable: {preflight:?}");
        return false;
    }
    if gui.request_focus(start.window, true).is_err()
        || !settle_until(
            gui,
            |g| g.window_os_foreground(start.window).unwrap_or(false),
            90,
        )
        .unwrap()
    {
        return false;
    }
    let _ = require_foreground(gui, start.window);
    if capture(gui, start.window, "preflight").is_none() {
        return false;
    }
    let initial = start.info["revision"].as_u64().unwrap();
    assert_eq!(
        actual_receipt(gui, receipts, start.window, "native-gain-before"),
        start.info
    );
    let _ = check(gui, start, observed, receipts, request, 1, initial);
    author(gui, start, observed, receipts, initial);
    let authored = check(gui, start, observed, receipts, request, 2, initial + 3);
    apply_preview(
        gui,
        start,
        observed,
        receipts,
        request,
        initial + 3,
        &authored,
    );
    toolbar(gui, start, receipts, "project.undo", "undo");
    let undone = wait(gui, observed, |o| o.offer("clip-gain.preview.").is_some());
    assert_eq!(undone.label("clip-gain.baked"), "");
    let _ = check(gui, start, observed, receipts, request, 6, initial + 5);
    toolbar(gui, start, receipts, "project.redo", "redo");
    let _ = wait(gui, observed, |o| {
        o.label("clip-gain.baked").contains("4 exact frames")
    });
    let _ = check(gui, start, observed, receipts, request, 7, initial + 6);
    toolbar(gui, start, receipts, "project.save", "save");
    fresh_after_mounted_save(
        &start.bundle,
        &start.bundle.join("media"),
        &start.root,
        start.selected,
        start.sibling,
        start.source,
    );
    assert_eq!(fs::read(&start.original).unwrap(), start.bytes);
    true
}

#[test]
#[ignore = "requires actual Windows interactive desktop and real pointer/keyboard"]
fn selected_clip_gain_bake_uses_real_windows_pointer_keyboard_and_pcm() {
    let observed: Observed = Arc::new(Mutex::new(None));
    let receipts: Receipts = Arc::new(Mutex::new(Vec::new()));
    let request = Arc::new(AtomicU8::new(0));
    let setup_observed = Arc::clone(&observed);
    let setup_receipts = Arc::clone(&receipts);
    let setup_request = Arc::clone(&request);
    let (tx, rx) = mpsc::channel();
    let mut ran = false;
    let result = RealOsGuiTest::run_with_app(
        RealWindowOptions::default(),
        move |driver| setup(driver, setup_observed, setup_receipts, setup_request, &tx),
        |gui, windows| {
            ran = true;
            let start = rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(windows, &[start.window]);
            actual(gui, &start, &observed, &receipts, &request)
        },
    );
    match result {
        Ok(true) => println!(
            "CLIP_GAIN_REAL verdict=PASS: actual Windows pointer+keyboard, exact authored commands and read-only Preview/Cancel, one Apply Undo, live and reopened WAV PCM, original retained"
        ),
        Ok(false) => println!("CLIP_GAIN_REAL verdict=NOTRUN: native preflight unavailable"),
        Err(error) if !ran => println!("CLIP_GAIN_REAL verdict=NOTRUN: startup {error}"),
        Err(error) => panic!("actual selected Clip Gain failed after startup: {error}"),
    }
}

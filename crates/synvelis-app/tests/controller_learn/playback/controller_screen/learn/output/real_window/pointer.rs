//! Win32 pointer delivery to the existing output permission screen.
//! The App owns and processes all commands. MIDI endpoints are RF mocks.

use super::*;
use ruviform_ui::behavior::CommandIntent;
use ruviform_ui_gpui::{
    PaintedComponentStatus,
    os_input::{OsInputOutcome, PreflightScope},
};
use std::os::windows::process::CommandExt;
use std::process::Command;

// Read-only hit test constrained to our current known HWND and cursor.
// Do not inject a click at a clipped or foreign point.
const OWNED_POINT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class FeedbackFixturePoint {
    [StructLayout(LayoutKind.Sequential)]
    public struct Point { public int X; public int Y; }
    [DllImport("user32.dll")]
    public static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32.dll")]
    public static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
    public static bool IsOwned(long hwnd, int x, int y) {
        return GetAncestor(WindowFromPoint(new Point { X=x, Y=y }), 2) == new IntPtr(hwnd);
    }
}
'@
$hwnd = [int64]$env:SV_FEEDBACK_HWND
$x = [int]$env:SV_FEEDBACK_X
$y = [int]$env:SV_FEEDBACK_Y
$area = [System.Windows.Forms.Screen]::FromHandle([IntPtr]::new($hwnd)).WorkingArea
@{owned=[FeedbackFixturePoint]::IsOwned($hwnd,$x,$y); area=@($area.X,$area.Y,$area.Width,$area.Height)} | ConvertTo-Json -Compress
"#;

#[derive(Debug, serde::Deserialize)]
struct PointObservation {
    owned: bool,
    area: [i32; 4],
}

fn verify_point(hwnd: u64, point: (i32, i32)) {
    let output = Command::new("powershell.exe")
        .creation_flags(0x0800_0000)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            OWNED_POINT,
        ])
        .env("SV_FEEDBACK_HWND", hwnd.to_string())
        .env("SV_FEEDBACK_X", point.0.to_string())
        .env("SV_FEEDBACK_Y", point.1.to_string())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "owned point observation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let observed: PointObservation = serde_json::from_slice(&output.stdout).unwrap();
    let [x, y, width, height] = observed.area;
    assert!(
        observed.owned
            && point.0 >= x
            && point.1 >= y
            && point.0 < x + width
            && point.1 < y + height,
        "clipped or foreign target before click: point={point:?}, hwnd={hwnd}, {observed:?}"
    );
}

struct Pointer<'a> {
    gui: &'a mut RealOsGuiTest,
    window: WindowId,
    hwnd: u64,
    requests: &'a mpsc::Sender<mpsc::Sender<ViewSpec>>,
    info: &'a Info,
}

impl Pointer<'_> {
    fn current(&self) -> ViewSpec {
        read(self.requests)
    }

    fn target(&mut self, key: &ComponentKey) -> ruviform_ui_test::ScenarioTarget {
        self.gui
            .resolve_target(
                &TargetQuery::new(self.window, synvelis_app::main_view_instance())
                    .component(key.clone()),
            )
            .unwrap()
    }

    fn check_foreground(&self) {
        let current = self.gui.os_foreground_state(self.window).unwrap();
        assert!(
            current.is_target
                && current.target_os_handle == Some(self.hwnd)
                && current.foreground_process_id == Some(std::process::id()),
            "fixture lost exact foreground: {current:?}"
        );
    }

    fn click(
        &mut self,
        name: &str,
        fraction: (f64, f64),
        action: &str,
        params: Option<&serde_json::Value>,
    ) {
        self.gui.settle().unwrap();
        self.check_foreground();
        let key = ComponentKey(name.into());
        let target = self.target(&key);
        let painted = self.gui.painted_component(&target, &key).unwrap();
        assert_eq!(
            painted.status,
            PaintedComponentStatus::Ready,
            "actual control {name}: {painted:?}"
        );
        let rect = painted
            .bounds
            .expect("real painted bounds")
            .capture_physical;
        let geometry = self.gui.window_geometry(self.window).unwrap();
        assert!(
            rect.x >= 0.0
                && rect.y >= 0.0
                && rect.width > 0.0
                && rect.height > 0.0
                && rect.x + rect.width <= f64::from(geometry.width)
                && rect.y + rect.height <= f64::from(geometry.height),
            "actual control {name} clipped: rect={rect:?}, client={geometry:?}"
        );
        let motion = self
            .gui
            .os_pointer_move_to(&target, &key, fraction)
            .unwrap();
        let OsInputOutcome::Injected {
            commanded: Some(commanded),
            cursor: Some(cursor),
            ..
        } = motion
        else {
            panic!("actual pointer target {name} unavailable: {motion:?}");
        };
        assert!(commanded.0.abs_diff(cursor.0) <= 1);
        assert!(commanded.1.abs_diff(cursor.1) <= 1);
        println!(
            "FEEDBACK pointer {name}: hwnd={} bounds={rect:?} commanded={commanded:?} cursor={cursor:?}",
            self.hwnd
        );
        verify_point(self.hwnd, cursor);
        self.check_foreground();
        let _ = self.gui.drain_intents();
        assert!(matches!(
            self.gui.os_mouse_down(&target).unwrap(),
            OsInputOutcome::Injected { .. }
        ));
        let release_target = self
            .gui
            .resolve_target(&TargetQuery::new(
                self.window,
                synvelis_app::main_view_instance(),
            ))
            .unwrap();
        assert!(matches!(
            self.gui.os_mouse_up(&release_target).unwrap(),
            OsInputOutcome::Injected { .. }
        ));
        self.gui.settle().unwrap();
        let actual = self.gui.drain_intents();
        let origin = format!("view-{}", synvelis_app::main_view_instance().get());
        let matching = actual
            .iter()
            .filter(|minted| {
                minted.expect_receipt
                    && matches!(&minted.intent,
                        CommandIntent::Action { control_id, origin_view, action: actual_action, params: actual_params, .. }
                        if control_id == name
                            && origin_view.as_deref() == Some(origin.as_str())
                            && actual_action == action
                            && actual_params.as_ref() == params)
            })
            .count();
        assert_eq!(matching, 1, "actual mounted command {name}: {actual:?}");
    }

    fn press(&mut self, action: &str) {
        self.click(
            &format!("controller.output.{action}"),
            (0.5, 0.5),
            action,
            None,
        );
    }

    fn row(&mut self, key: &str, id: &str) {
        let view = self.current();
        let Some(ComponentSpec::Table(table)) = component(&view.root, key) else {
            panic!("actual current table {key}");
        };
        let index = table
            .rows
            .iter()
            .position(|row| row[0] == Some(CellValue::Text(id.into())))
            .unwrap();
        let height = f64::from(u32::try_from(table.rows.len()).unwrap()) + 1.0;
        let fraction = (f64::from(u32::try_from(index).unwrap()) + 1.5) / height;
        // One header plus equal-height rows in this actual fixture.
        // The emitted index and authoritative selected row below are
        // independent checks of the real click, not semantic selection.
        self.click(
            key,
            (0.25, fraction),
            "select",
            Some(&serde_json::json!({"row": index})),
        );
        let view = self.current();
        let Some(ComponentSpec::Table(table)) = component(&view.root, key) else {
            panic!("actual updated table {key}");
        };
        let selected = &table.rows[index];
        assert_eq!(selected[0], Some(CellValue::Text(id.into())));
        assert_eq!(
            selected.last(),
            Some(&Some(CellValue::Text("Selected".into())))
        );
    }

    fn no_inputs_retired(&self) {
        assert!(
            self.info
                .inputs
                .iter()
                .all(|input| input.is_open() && !input.is_closed())
        );
    }

    fn first_connection(&mut self) {
        let source = self.info.source.clone();
        self.press("show");
        assert_eq!(self.info.sinks.calls.load(Ordering::Relaxed), 0);
        self.press("list");
        assert_eq!(self.info.sinks.calls.load(Ordering::Relaxed), 1);
        self.row("controller.output.sources", &source);
        self.row("controller.output.ports", "out-b");
        unopened(&self.info.sinks);
        self.press("cancel-choice");
        unopened(&self.info.sinks);
        self.row("controller.output.ports", "out-b");
        let review = self.current();
        assert!(label(&review, "controller.output.review").contains("out-b"));
        self.press("connect");
        assert!(settle_until(self.gui, |_| self.info.sinks.b.sent_count() == 1, 30).unwrap());
        assert!(!self.info.sinks.a.is_open() && self.info.sinks.b.is_open());
        assert_eq!(self.info.sinks.b.sent_events(), vec![expected()]);
        assert_eq!(self.info.sinks.a.sent_count(), 0);
        self.no_inputs_retired();
    }

    fn refresh_and_disconnect(&mut self) {
        self.press("list");
        let review = self.current();
        assert!(label(&review, "controller.output.refresh-review").contains("1 existing"));
        assert_eq!(self.info.sinks.calls.load(Ordering::Relaxed), 1);
        assert!(!self.info.sinks.b.is_closed());
        self.press("cancel-refresh");
        assert!(!self.info.sinks.b.is_closed());
        assert_eq!(self.info.sinks.calls.load(Ordering::Relaxed), 1);
        self.press("list");
        self.press("confirm-refresh");
        assert_eq!(self.info.sinks.calls.load(Ordering::Relaxed), 2);
        assert!(self.info.sinks.b.is_closed());
        assert!(!self.info.sinks.a.is_open());
        assert_eq!(self.info.sinks.b.sent_events(), vec![expected()]);
        self.no_inputs_retired();
        self.row("controller.output.ports", "out-a");
        self.press("connect");
        assert!(settle_until(self.gui, |_| self.info.sinks.a.sent_count() == 1, 30).unwrap());
        assert_eq!(self.info.sinks.a.sent_events(), vec![expected()]);
        self.press("disconnect");
        assert!(self.info.sinks.a.is_closed());
        assert_eq!(self.info.sinks.b.sent_events(), vec![expected()]);
        assert_eq!(self.info.sinks.a.sent_events(), vec![expected()]);
        self.no_inputs_retired();
    }
}

fn pointer_preflight(gui: &mut RealOsGuiTest, window: WindowId) -> Option<u64> {
    let scope = gui.os_input_preflight(PreflightScope::Pointer);
    if !scope.effective
        || !settle_until(
            gui,
            |g| {
                g.window_events(window)
                    .contains(&WindowLifecycleEvent::Ready)
            },
            30,
        )
        .unwrap()
        || gui.request_focus(window, true).is_err()
    {
        return None;
    }
    if !settle_until(
        gui,
        |g| g.os_foreground_state(window).unwrap().is_target && g.window_focused(window),
        30,
    )
    .unwrap()
    {
        return None;
    }
    let foreground = gui.os_foreground_state(window).unwrap();
    println!("FEEDBACK pointer foreground: {foreground:?}");
    foreground.target_os_handle.filter(|hwnd| {
        *hwnd != 0
            && foreground.is_target
            && foreground.foreground_process_id == Some(std::process::id())
    })
}

fn exercise_pointer(
    gui: &mut RealOsGuiTest,
    ids: &[WindowId],
    requests: &mpsc::Sender<mpsc::Sender<ViewSpec>>,
    info: &Info,
) -> bool {
    let [window] = ids else {
        panic!("one native output-selector window")
    };
    let Some(hwnd) = pointer_preflight(gui, *window) else {
        return false;
    };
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
    let target = gui
        .resolve_target(&TargetQuery::new(
            *window,
            synvelis_app::main_view_instance(),
        ))
        .unwrap();
    // Semantic tab setup is not a pointer acceptance claim. All output
    // permission decisions and selections below are actual Win32 clicks.
    gui.select_tab(&target, &ComponentKey("screen.tabs".into()), tab)
        .unwrap();
    gui.settle().unwrap();
    let mut pointer = Pointer {
        gui,
        window: *window,
        hwnd,
        requests,
        info,
    };
    assert_eq!(info.sinks.calls.load(Ordering::Relaxed), 0);
    pointer.first_connection();
    pointer.refresh_and_disconnect();
    pointer.press("back");
    assert!(label(&pointer.current(), "controller.map.status").starts_with(&revision));
    true
}

#[test]
#[ignore = "requires interactive Windows real pointer; RF mock MIDI outputs only"]
fn real_windows_feedback_output_pointer_requires_explicit_permission_and_refresh_confirmation() {
    let (requests_tx, requests_rx) = mpsc::channel();
    let (info_tx, info_rx) = mpsc::channel();
    let entered = std::cell::Cell::new(false);
    let outcome = RealOsGuiTest::run_with_app(
        RealWindowOptions::default(),
        move |driver| setup(driver, requests_rx, &info_tx),
        |gui, ids| {
            entered.set(true);
            let info = info_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            exercise_pointer(gui, ids, &requests_tx, &info)
        },
    );
    match outcome {
        Ok(true) => println!(
            "CONTROLLER_OUTPUT_POINTER: PASS owned Windows HWND and Win32 pointer, exact output consent and refresh, two RF mock sinks, physical WinMM NotRun"
        ),
        Ok(false) => {
            println!("CONTROLLER_OUTPUT_POINTER: NOT_RUN interactive preflight unavailable");
        }
        Err(error) if !entered.get() => {
            println!("CONTROLLER_OUTPUT_POINTER: NOT_RUN native session startup failed: {error}");
        }
        Err(error) => panic!("actual output pointer failed after startup: {error}"),
    }
}

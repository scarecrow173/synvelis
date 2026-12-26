//! Read-only native UI Automation bounds for owned tab headers, followed
//! by actual Win32 pointer input. Never invoke a UIA action.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

use ruviform_ui::{
    WindowId,
    behavior::{CommandIntent, CommandPhase},
    dock::ViewInstanceId,
    view::ComponentKey,
};
use ruviform_ui_gpui::{
    OsWindowGeometry, RealOsGuiTest,
    os_input::{OsInputOutcome, cursor_position, move_to},
};
use ruviform_ui_test::{MintedIntent, SemanticGuiTest, TargetQuery, settle_until};

use super::focus;

#[derive(Clone, Copy)]
pub(super) enum Page {
    Browse,
    Details,
    Jobs,
}

impl Page {
    fn index(self) -> usize {
        match self {
            Self::Browse => 0,
            Self::Details => 1,
            Self::Jobs => 2,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Browse => "Browse",
            Self::Details => "Details / Import",
            Self::Jobs => "Jobs",
        }
    }
}

// UIA is read-only and scoped to the exact foreground window of this
// synthetic test. RF reports actual HWND/PID independently.
const UIA_TAB_RECT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$hwnd = [IntPtr]::new([Int64]$env:SYNVELIS_TEST_TAB_HWND)
$root = [System.Windows.Automation.AutomationElement]::FromHandle($hwnd)
if ($root.Current.ProcessId -ne [Int32]$env:SYNVELIS_TEST_TAB_PID) { throw 'foreign UIA window' }
$condition = [System.Windows.Automation.Condition]::TrueCondition
$found = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition) |
    Where-Object { $_.Current.Name -ceq $env:SYNVELIS_TEST_TAB_NAME -and
        $_.Current.ControlType.Id -eq [System.Windows.Automation.ControlType]::TabItem.Id })
if ($found.Count -ne 1) { throw "expected one owned visible TabItem, found $($found.Count)" }
$target = $found[0]
if ($target.Current.IsOffscreen -or $target.Current.ProcessId -ne [Int32]$env:SYNVELIS_TEST_TAB_PID) {
    throw 'owned TabItem is not visible'
}
$r = $target.Current.BoundingRectangle
if ($r.IsEmpty) { throw 'empty native tab rectangle' }
@{left=$r.Left; top=$r.Top; width=$r.Width; height=$r.Height} | ConvertTo-Json -Compress
"#;

#[derive(serde::Deserialize, Debug)]
struct NativeRect {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

impl NativeRect {
    fn center(&self, geometry: OsWindowGeometry) -> Result<(i32, i32), String> {
        let right = self.left + self.width;
        let bottom = self.top + self.height;
        if ![self.left, self.top, right, bottom]
            .into_iter()
            .all(f64::is_finite)
            || self.width <= 0.0
            || self.height <= 0.0
            || self.left < f64::from(geometry.origin_x)
            || self.top < f64::from(geometry.origin_y)
            || right > f64::from(geometry.origin_x) + f64::from(geometry.width)
            || bottom > f64::from(geometry.origin_y) + f64::from(geometry.height)
        {
            return Err(format!("native tab clipped: {self:?}, client {geometry:?}"));
        }
        Ok((
            format!("{:.0}", self.left + self.width / 2.0)
                .parse::<i32>()
                .map_err(|e| e.to_string())?,
            format!("{:.0}", self.top + self.height / 2.0)
                .parse::<i32>()
                .map_err(|e| e.to_string())?,
        ))
    }
}

fn tab_rect(hwnd: u64, pid: u32, page: Page) -> Result<NativeRect, String> {
    let result = Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            UIA_TAB_RECT,
        ])
        .env("SYNVELIS_TEST_TAB_HWND", hwnd.to_string())
        .env("SYNVELIS_TEST_TAB_PID", pid.to_string())
        .env("SYNVELIS_TEST_TAB_NAME", page.name())
        .output()
        .map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(format!(
            "actual native TabItem {} unavailable: {}",
            page.name(),
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    serde_json::from_slice(&result.stdout).map_err(|e| e.to_string())
}

// The read-only probe must not create its own console/foreground window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// Query the exact current point's root HWND and the owned window's monitor.
// No foreign window contents, names, or actions are requested.
const OWNED_POINT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SynvelisPointProbe {
    [StructLayout(LayoutKind.Sequential)]
    public struct Point { public int X; public int Y; }
    [DllImport("user32.dll")]
    public static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32.dll")]
    public static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
    public static bool IsOwned(long hwnd, int x, int y) {
        var p = new Point { X = x, Y = y };
        var hit = WindowFromPoint(p);
        return GetAncestor(hit, 2) == new IntPtr(hwnd);
    }
}
'@
$owned = [int64]$env:SYNVELIS_TEST_TAB_HWND
$x = [int]$env:SYNVELIS_TEST_POINT_X
$y = [int]$env:SYNVELIS_TEST_POINT_Y
$area = [System.Windows.Forms.Screen]::FromHandle([IntPtr]::new($owned)).WorkingArea
@{
    owned = [SynvelisPointProbe]::IsOwned($owned, $x, $y)
    work_area = @($area.X, $area.Y, $area.Width, $area.Height)
} | ConvertTo-Json -Compress
"#;

#[derive(serde::Deserialize)]
struct PointObservation {
    owned: bool,
    work_area: [i32; 4],
}

pub(super) fn verify_owned_point(hwnd: u64, point: (i32, i32)) -> Result<(), String> {
    let output = Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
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
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "actual read-only hit/work area unavailable: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let measured: PointObservation =
        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    eprintln!(
        "ALIB-real owned point {point:?}, HWND {hwnd}, work area {:?}, exact root hit {}",
        measured.work_area, measured.owned
    );
    if !measured.owned {
        return Err(format!(
            "actual target point {point:?} is not in owned HWND {hwnd}, work area {:?}",
            measured.work_area
        ));
    }
    Ok(())
}

// The native AccessKit tree can lag the rendered frame at initial
// mount. Wait only for the read-only exact header observation, never
// retry an input or relax the owner/receipt oracle.
fn wait_tab_rect(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    hwnd: u64,
    pid: u32,
    page: Page,
) -> Result<NativeRect, String> {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let foreground = gui.os_foreground_state(window).unwrap();
        if !foreground.is_target
            || foreground.target_os_handle != Some(hwnd)
            || foreground.foreground_process_id != Some(pid)
        {
            return Err("owned native tab foreground changed during read-only wait".into());
        }
        match tab_rect(hwnd, pid, page) {
            Ok(rect) => return Ok(rect),
            Err(detail) if Instant::now() >= deadline => return Err(detail),
            Err(detail) => eprintln!("ALIB-real bounded UIA header readiness: {detail}"),
        }
        gui.settle().unwrap();
    }
}

fn move_and_read(gui: &mut RealOsGuiTest, point: (i32, i32)) -> Result<(i32, i32), String> {
    move_to(point.0, point.1).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        gui.settle().unwrap();
        let observed = cursor_position().map_err(|e| e.to_string())?;
        if observed.0.abs_diff(point.0) <= 1 && observed.1.abs_diff(point.1) <= 1 {
            return Ok(observed);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "native tab cursor {observed:?} did not reach {point:?}"
            ));
        }
    }
}

pub(super) fn selected(gui: &mut RealOsGuiTest, window: WindowId, view: ViewInstanceId) -> usize {
    let key = ComponentKey::from("library.tabs");
    let target = gui
        .resolve_target(&TargetQuery::new(window, view).component(key.clone()))
        .unwrap();
    gui.observe(&target, &key).unwrap().selected.unwrap()
}

fn assert_tab_command(intents: &[MintedIntent], view: ViewInstanceId, page: Page) {
    let origin = format!("view-{}", view.get());
    let exact = intents
        .iter()
        .filter(|minted| {
            minted.expect_receipt
                && matches!(&minted.intent,
                    CommandIntent::Action { target, control_id, origin_view, action, params, .. }
                    if target == "view" && control_id == "library.tabs"
                        && origin_view.as_deref() == Some(origin.as_str())
                        && action == "tab-select"
                        && params.as_ref() == Some(&serde_json::json!({"index":page.index()})))
        })
        .count();
    assert_eq!(exact, 1, "one actual exact native tab-select intent");
}

pub(super) fn select_page(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
    page: Page,
) -> Result<(), String> {
    focus(gui, window)?;
    if selected(gui, window, view) == page.index() {
        return Ok(());
    }
    let foreground = gui.os_foreground_state(window).unwrap();
    let pid = std::process::id();
    if !foreground.is_target || foreground.foreground_process_id != Some(pid) {
        return Err("owned native tab foreground lost".into());
    }
    let hwnd = foreground.target_os_handle.ok_or("missing owned HWND")?;
    let rect = wait_tab_rect(gui, window, hwnd, pid, page)?;
    let point = rect.center(gui.window_geometry(window).unwrap())?;
    let cursor = move_and_read(gui, point)?;
    verify_owned_point(hwnd, cursor)?;
    let foreground_again = gui.os_foreground_state(window).unwrap();
    if !foreground_again.is_target
        || foreground_again.target_os_handle != Some(hwnd)
        || foreground_again.foreground_process_id != Some(pid)
    {
        return Err("native tab foreground changed before click".into());
    }
    let key = ComponentKey::from("library.tabs");
    let target = gui
        .resolve_target(&TargetQuery::new(window, view).component(key.clone()))
        .unwrap();
    // Record the actual independent bounds, readback and pre-click state
    // even on a failed command; distinguish input failure from receipt failure.
    let before = gui.observe(&target, &key).unwrap();
    let _previous_intents = gui.drain_intents();
    eprintln!(
        "ALIB-real pre-tab {} HWND {hwnd} bounds {rect:?} point {point:?} cursor {cursor:?} snapshot {before:?}",
        page.name()
    );
    let down = gui.os_mouse_down(&target).unwrap();
    let up = gui.os_mouse_up(&target).unwrap();
    if !matches!(down, OsInputOutcome::Injected { .. })
        || !matches!(up, OsInputOutcome::Injected { .. })
    {
        return Err(format!("native tab click unavailable: {down:?}, {up:?}"));
    }
    let settled = settle_until(
        gui,
        |g| {
            let state = g.observe(&target, &key).unwrap();
            state.selected == Some(page.index()) && state.phase == CommandPhase::Applied
        },
        90,
    )
    .unwrap();
    let snapshot = gui.observe(&target, &key).unwrap();
    let intents = gui.drain_intents();
    eprintln!(
        "ALIB-real post-tab {} snapshot {snapshot:?}, actual input {down:?} {up:?}, minted {intents:?}",
        page.name()
    );
    assert!(
        settled,
        "actual tab selection and receipt did not settle to {}: {snapshot:?}",
        page.name()
    );
    assert_tab_command(&intents, view, page);
    eprintln!(
        "ALIB-real native TabItem {}: owned HWND {hwnd} bounds {rect:?}, commanded {point:?}, cursor {cursor:?}, receipt Applied",
        page.name()
    );
    Ok(())
}

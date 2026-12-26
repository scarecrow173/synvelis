//! Independent read-only UIA tab header geometry for this owned HWND;
//! actual input stays in the real-window Win32 pointer path.

use std::process::Command;

use ruviform_ui::WindowId;
use ruviform_ui::behavior::CommandPhase;
use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::view::ComponentKey;
use ruviform_ui_gpui::RealOsGuiTest;
use ruviform_ui_gpui::os_input::{OsInputOutcome, cursor_position, move_to};
use ruviform_ui_test::{SemanticGuiTest, TargetQuery, settle_until};
use serde::Deserialize;

const OWNED_TAB_BOUNDS: &str = r"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = [Windows.Automation.AutomationElement]::FromHandle([IntPtr]([long]$env:SYN_TEST_HWND))
$owner = [int]$env:SYN_TEST_OWNER
if ($root.Current.ProcessId -ne $owner) { throw 'Unexpected window process' }
$nodes = $root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
$matches = @($nodes | Where-Object { $_.Current.ProcessId -eq $owner -and $_.Current.Name -ceq $env:SYN_TEST_TAB -and $_.Current.ControlType.Id -eq [Windows.Automation.ControlType]::TabItem.Id -and -not $_.Current.IsOffscreen })
if ($matches.Count -ne 1) { throw ('Expected one exact visible owned TabItem, got ' + $matches.Count) }
$r = $matches[0].Current.BoundingRectangle
@{ x=$r.X; y=$r.Y; width=$r.Width; height=$r.Height } | ConvertTo-Json -Compress
";

#[derive(Deserialize)]
struct NativeRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn owned_tab_rect(hwnd: u64, name: &str) -> Result<NativeRect, String> {
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", OWNED_TAB_BOUNDS])
        .env("SYN_TEST_HWND", hwnd.to_string())
        .env("SYN_TEST_OWNER", std::process::id().to_string())
        .env("SYN_TEST_TAB", name)
        .output()
        .map_err(|e| format!("read-only owned UIA tab rectangle unavailable: {e}"))?;
    if !output.status.success() {
        return Err(format!("actual UIA header {name}: {}", String::from_utf8_lossy(&output.stderr)));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| format!("actual UIA rectangle: {e}"))
}

pub(super) fn require_client(
    gui: &RealOsGuiTest,
    window: WindowId,
    dimensions: (u32, u32),
) -> Result<(), String> {
    let geometry = gui.window_geometry(window).map_err(|e| e.to_string())?;
    if (geometry.width, geometry.height) != dimensions || (geometry.scale_factor - 1.0).abs() > f64::EPSILON {
        return Err(format!("original native fixture client/scale unavailable: {geometry:?}"));
    }
    Ok(())
}

fn center(rect: &NativeRect) -> Result<(i32, i32), String> {
    let x = rect.x + rect.width / 2.0;
    let y = rect.y + rect.height / 2.0;
    let convert = |v: f64| format!("{v:.0}").parse::<i32>().map_err(|e| e.to_string());
    Ok((convert(x)?, convert(y)?))
}

pub(super) fn select(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
    index: usize,
) -> Result<(), String> {
    let names = ["Browse", "Details / Import", "Jobs"];
    let name = names[index];
    let foreground = gui.os_foreground_state(window).map_err(|e|e.to_string())?;
    if !foreground.is_target || foreground.foreground_process_id != Some(std::process::id()) {
        return Err(format!("owned native foreground unavailable: {foreground:?}"));
    }
    let hwnd = foreground.target_os_handle.ok_or("missing native HWND")?;
    let rect = owned_tab_rect(hwnd, name)?;
    let geom = gui.window_geometry(window).map_err(|e|e.to_string())?;
    if !(rect.width > 0.0 && rect.height > 0.0 && rect.x >= f64::from(geom.origin_x)
        && rect.y >= f64::from(geom.origin_y)
        && rect.x + rect.width <= f64::from(geom.origin_x) + f64::from(geom.width)
        && rect.y + rect.height <= f64::from(geom.origin_y) + f64::from(geom.height)) {
        return Err(format!("actual UIA header outside owned client: {name}"));
    }
    let key = ComponentKey::from("library.tabs");
    let target = gui.resolve_target(&TargetQuery::new(window, view).component(key.clone())).unwrap();
    let (x, y) = center(&rect)?;
    move_to(x,y).map_err(|e| e.to_string())?;
    let cursor = cursor_position().map_err(|e| e.to_string())?;
    if x.abs_diff(cursor.0) > 1 || y.abs_diff(cursor.1) > 1 {
        return Err(format!("actual cursor unavailable on owned header: {name}, {cursor:?}"));
    }
    let after_move = gui.os_foreground_state(window).map_err(|e| e.to_string())?;
    if !after_move.is_target || after_move.foreground_os_handle != Some(hwnd) || after_move.foreground_process_id != Some(std::process::id()) {
        return Err("owned foreground changed during header aiming".into());
    }
    let down = gui.os_mouse_down(&target).unwrap();
    let up = gui.os_mouse_up(&target).unwrap();
    if !matches!(down, OsInputOutcome::Injected { .. }) || !matches!(up, OsInputOutcome::Injected { .. }) {
        return Err(format!("actual tab pointer unavailable: {down:?}, {up:?}"));
    }
    let selected = settle_until(gui, |g| {
        g.observe(&target, &key).is_ok_and(|s| s.selected == Some(index) && s.phase == CommandPhase::Applied)
    }, 90).unwrap();
    assert!(selected, "actual native tab selection receipt missing for {name}");
    eprintln!("ALIB-real native tab {name} {hwnd} cursor {cursor:?}, acknowledged selection {index}");
    Ok(())
}

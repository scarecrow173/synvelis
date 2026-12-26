//! Windows native input/capture evidence. No semantic fallback.

#[path = "real/two_windows.rs"]
mod two_windows;

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::view::{ComponentKey, ViewSpec};
use ruviform_ui::{
    DriverEvent, LogicalPosition, LogicalSize, UiError, WindowDriver, WindowId, WindowSpec,
};
use ruviform_ui_gpui::os_input::{OsInputOutcome, PreflightScope};
use ruviform_ui_gpui::{GpuiDriver, PaintedComponentStatus, RealOsGuiTest, RealWindowOptions};
use ruviform_ui_test::golden::RgbaImage;
use ruviform_ui_test::{CaptureOutcome, SemanticGuiTest, TargetQuery, VisualGuiTest, settle_until};
use synvelis_workspace::{VcsHistoryView, VcsViewMode};

use super::history_key;
use super::product::{Fixture, Product, prepare};

type Observation = Mutex<Option<(VcsHistoryView, ViewSpec)>>;
type Handler = Box<dyn FnMut(DriverEvent, &mut dyn WindowDriver)>;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct Startup {
    window: WindowId,
    inst: ViewInstanceId,
    revision: u64,
}

fn setup(
    driver: &mut GpuiDriver,
    fixture: &Fixture,
    latest: Arc<Observation>,
    tx: &mpsc::Sender<Startup>,
) -> Result<Handler, UiError> {
    let mut app = fixture.app();
    let revision = app.workspace().session().revision().0;
    let (view, inst, screens, host, state) = prepare(&mut app);
    let window = driver.create_mounted_window(
        &WindowSpec {
            title: "Synvelis actual immutable VCS History".into(),
            logical_size: LogicalSize::new(1000, 660),
            position: Some(LogicalPosition::new(16, 16)),
            ..WindowSpec::default()
        },
        host,
    )?;
    let mut product = Product::new(app, view, inst, screens, window, state);
    tx.send(Startup {
        window,
        inst,
        revision,
    })
    .unwrap();
    Ok(Box::new(move |event, driver| {
        product.event(event, driver);
        if product.attached {
            *latest.lock().unwrap() = Some(product.observation());
        }
    }))
}

fn wait(
    gui: &mut RealOsGuiTest,
    latest: &Observation,
    check: impl Fn(&VcsHistoryView, &ViewSpec) -> bool,
) {
    assert!(
        settle_until(
            gui,
            |_| latest
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|(view, spec)| check(view, spec)),
            120
        )
        .unwrap(),
        "actual mounted VCS projection did not advance"
    );
}

fn click(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    key: &str,
    fraction: (f64, f64),
) -> Result<(), String> {
    gui.settle().unwrap();
    let fg = gui.os_foreground_state(start.window).unwrap();
    if !fg.is_target || fg.foreground_process_id != Some(std::process::id()) {
        return Err(format!("owned foreground lost before {key}: {fg:?}"));
    }
    let key = ComponentKey::from(key);
    let target = gui
        .resolve_target(&TargetQuery::new(start.window, start.inst).component(key.clone()))
        .unwrap();
    let painted = gui.painted_component(&target, &key).unwrap();
    eprintln!("VCS-real measuring {key:?}");
    assert_eq!(painted.status, PaintedComponentStatus::Ready);
    let rect = painted
        .bounds
        .expect("painted native bounds")
        .capture_physical;
    let geometry = gui.window_geometry(start.window).unwrap();
    assert!(
        rect.x >= 0.0
            && rect.y >= 0.0
            && rect.width > 0.0
            && rect.height > 0.0
            && rect.x + rect.width <= f64::from(geometry.width)
            && rect.y + rect.height <= f64::from(geometry.height),
        "actual target {key:?} clips {rect:?} {geometry:?}"
    );
    let motion = gui.os_pointer_move_to(&target, &key, fraction).unwrap();
    let OsInputOutcome::Injected {
        commanded: Some(commanded),
        cursor: Some(cursor),
        ..
    } = motion
    else {
        return Err(format!("actual pointer not injected {motion:?}"));
    };
    if commanded.0.abs_diff(cursor.0) > 1 || commanded.1.abs_diff(cursor.1) > 1 {
        return Err(format!("actual cursor mismatch at {key:?}"));
    }
    let hwnd = fg.target_os_handle.ok_or("missing owned native HWND")?;
    verify_owned_point(hwnd, cursor)?;
    let current = gui.os_foreground_state(start.window).unwrap();
    if !current.is_target
        || current.target_os_handle != Some(hwnd)
        || current.foreground_process_id != Some(std::process::id())
    {
        return Err("actual foreground changed before click".into());
    }
    let down = gui.os_mouse_down(&target).unwrap();
    let up = gui.os_mouse_up(&target).unwrap();
    if !matches!(down, OsInputOutcome::Injected { .. })
        || !matches!(up, OsInputOutcome::Injected { .. })
    {
        return Err(format!("actual input unavailable: {down:?} {up:?}"));
    }
    eprintln!("VCS-real actual pointer {key:?} {commanded:?} {cursor:?} {rect:?}");
    gui.settle().unwrap();
    Ok(())
}

fn capture(gui: &mut RealOsGuiTest, start: &Startup) -> Result<RgbaImage, String> {
    let target = gui
        .resolve_target(&TargetQuery::new(start.window, start.inst))
        .unwrap();
    match gui.capture_frame(&target).unwrap() {
        CaptureOutcome::Captured(image) => {
            assert!(image.pixel_count() > 0);
            let (pixels, remainder) = image.pixels().as_chunks::<4>();
            assert_eq!(remainder, [0_u8; 0]);
            let first = pixels.first().unwrap();
            if !pixels.iter().any(|p| p[..3] != first[..3]) {
                return Err("native capture blank".into());
            }
            eprintln!("VCS-real actual capture {:?}", gui.last_capture_meta());
            Ok(image)
        }
        other => Err(format!("native capture unavailable {other:?}")),
    }
}

fn row(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    latest: &Observation,
    oid: &str,
) -> Result<(), String> {
    let (key, row, count) = {
        let guard = latest.lock().unwrap();
        let (view, spec) = guard.as_ref().unwrap();
        let index = view.rows.iter().position(|r| r.commit_oid == oid).unwrap();
        (history_key(spec), index, view.rows.len())
    };
    let frac = (f64::from(u32::try_from(row).unwrap()) + 1.5)
        / (f64::from(u32::try_from(count).unwrap()) + 1.0);
    click(gui, start, &key.0, (0.1, frac))?;
    wait(gui, latest, |view, _| view.selected.as_deref() == Some(oid));
    Ok(())
}

fn actual(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    latest: &Observation,
    fixture: &Fixture,
) -> Result<usize, String> {
    let preflight = gui.os_input_preflight(PreflightScope::Pointer);
    if !preflight.effective {
        return Err(format!("native preflight unavailable {preflight:?}"));
    }
    gui.request_focus(start.window, true)
        .map_err(|e| e.to_string())?;
    if !settle_until(
        gui,
        |g| g.window_os_foreground(start.window).unwrap_or(false),
        90,
    )
    .unwrap()
    {
        return Err("native owned foreground unavailable".into());
    }
    wait(gui, latest, |_, _| true);
    click(gui, start, "vcs.refresh", (0.5, 0.5))?;
    wait(gui, latest, |view, _| view.rows.len() == 4);
    {
        let obs = latest.lock().unwrap();
        let (view, _) = obs.as_ref().unwrap();
        assert_eq!(
            view.rows
                .iter()
                .find(|r| r.commit_oid == fixture.merge)
                .unwrap()
                .parents,
            [fixture.left.clone(), fixture.right.clone()]
        );
        assert!(view.rows.iter().any(|r| r.commit_oid == fixture.base));
    }
    let before = capture(gui, start)?;
    row(gui, start, latest, &fixture.merge)?;
    click(gui, start, "vcs.pin.b", (0.5, 0.5))?;
    let parent = format!("vcs.parent.{}", fixture.right);
    wait(gui, latest, |_, spec| {
        serde_json::to_string(spec).unwrap().contains(&parent)
    });
    click(gui, start, &parent, (0.5, 0.5))?;
    wait(gui, latest, |view, _| {
        view.selection.as_ref().is_some_and(|s| s.diff.is_some())
    });
    let key = {
        let obs = latest.lock().unwrap();
        let (view, spec) = obs.as_ref().unwrap();
        let key = fixture.assert_compare(view, &fixture.right, VcsViewMode::SideBySide);
        assert_eq!(
            view.selection.as_ref().unwrap().chosen_parent.as_deref(),
            Some(&fixture.right[..12])
        );
        let actual = serde_json::to_string(spec).unwrap();
        assert!(
            actual.contains(&fixture.right)
                && actual.contains(&fixture.merge)
                && actual.contains(&key)
        );
        key
    };
    click(gui, start, "vcs.compare", (0.5, 0.5))?;
    click(gui, start, "vcs.mode.focus", (0.5, 0.5))?;
    wait(gui, latest, |view, _| {
        view.selection
            .as_ref()
            .is_some_and(|s| s.view_mode == VcsViewMode::ChangeFocus)
    });
    {
        let obs = latest.lock().unwrap();
        let (view, _) = obs.as_ref().unwrap();
        assert_eq!(
            fixture.assert_compare(view, &fixture.right, VcsViewMode::ChangeFocus),
            key
        );
        assert_eq!(view.project_revision.0, start.revision);
    }
    let after = capture(gui, start)?;
    assert_eq!(
        (before.width(), before.height()),
        (after.width(), after.height())
    );
    let changed = before
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.pixels().as_chunks::<4>().0)
        .filter(|(a, b)| a[..3] != b[..3])
        .count();
    assert!(changed > 0, "native VCS rendering changed");
    fixture.assert_disk();
    Ok(changed)
}

#[test]
#[ignore = "requires explicit Windows native desktop qualification"]
fn real_windows_vcs_history_pointer_pins_actual_merge_parent_and_compares() {
    let fixture = Arc::new(Fixture::new());
    let latest = Arc::new(Observation::default());
    let (tx, rx) = mpsc::channel();
    let setup_fixture = Arc::clone(&fixture);
    let setup_latest = Arc::clone(&latest);
    let mut ran = false;
    let result = RealOsGuiTest::run_with_app(
        RealWindowOptions {
            startup_settle_ticks: 30,
            ..RealWindowOptions::default()
        },
        move |driver| setup(driver, &setup_fixture, setup_latest, &tx),
        |gui, ids| {
            ran = true;
            let start = rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(ids, &[start.window]);
            actual(gui, &start, &latest, &fixture)
        },
    );
    match result {
        Ok(Ok(changed)) => eprintln!(
            "VCS_MOUNTED_REAL PASS: actual Win32 pointer, immutable merge-parent A/B and ChangeFocus; unchanged Git files, changed pixels={changed}"
        ),
        Ok(Err(detail)) => eprintln!("VCS_MOUNTED_REAL NotRun: {detail}"),
        Err(error) if !ran => eprintln!("VCS_MOUNTED_REAL NotRun: native startup {error}"),
        Err(error) => panic!("native VCS session failed: {error}"),
    }
}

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
        "VCS-real owned point {point:?}, HWND {hwnd}, work area {:?}, exact root hit {}",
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

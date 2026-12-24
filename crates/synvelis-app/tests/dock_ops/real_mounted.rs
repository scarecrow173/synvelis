//! Real native product + X11 capture, paired with the GPUI component
//! oracle in mounted.rs. The same OS window remains present at the source
//! but its old deck projection must be gone after the move.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use ruviform_ui_test::golden::RgbaImage;
use ruviform_ui_test::{ShutdownMode, TestDriver};
use serde_json::{Value, json};

struct RunDir(PathBuf);

impl Drop for RunDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait_for<T>(label: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(result) = probe() {
            return result;
        }
        assert!(Instant::now() < deadline, "timed out: {label}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn log_window(logs: &Path, message: &str) -> Option<u64> {
    for file in fs::read_dir(logs).ok()?.flatten() {
        let text = fs::read_to_string(file.path()).ok()?;
        for line in text.lines() {
            if let Ok(entry) = serde_json::from_str::<Value>(line)
                && entry["fields"]["message"] == message
            {
                return entry["fields"]["window"]
                    .as_str()?
                    .strip_prefix('w')?
                    .parse()
                    .ok();
            }
        }
    }
    None
}

fn xwindow(title: &str) -> Option<String> {
    let output = Command::new("xdotool")
        .args(["search", "--onlyvisible", "--name", title])
        .output()
        .expect("xdotool required by the real X11 lane");
    if !output.status.success() {
        return None;
    }
    let ids = String::from_utf8(output.stdout).unwrap();
    let ids: Vec<_> = ids.lines().collect();
    (ids.len() == 1).then(|| ids[0].to_owned())
}

fn xdo(args: &[&str]) {
    assert!(
        Command::new("xdotool")
            .args(args)
            .status()
            .unwrap()
            .success()
    );
}

fn capture(driver: &mut TestDriver, window: u64) -> Option<RgbaImage> {
    RgbaImage::from_screenshot(&driver.screenshot(window).ok()?).ok()
}

/// Count visibly different RGB pixels; ignore alpha and tiny rounding
/// differences. The same-screen pre-move capture is the reference.
fn changed(a: &RgbaImage, b: &RgbaImage) -> Option<usize> {
    if a.pixel_count() != b.pixel_count() || a.width() != b.width() || a.height() != b.height() {
        return None;
    }
    Some(
        a.pixels()
            .chunks_exact(4)
            .zip(b.pixels().chunks_exact(4))
            .filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 16))
            .count(),
    )
}

#[test]
#[ignore = "requires real X11, xvfb 3000x1800, xdotool, and uitest"]
fn native_dock_new_window_transfers_rendered_deck() {
    let root = RunDir(
        synvelis_test_support::test_tmp_dir()
            .join(format!("dock-native-mounted-{}", std::process::id())),
    );
    let _ = fs::remove_dir_all(&root.0);
    let logs = root.0.join("logs");
    fs::create_dir_all(&logs).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_synvelis-native"));
    cmd.env("XDG_CONFIG_HOME", root.0.join("settings"))
        .env("SYNVELIS_PROJECT_DIR", root.0.join("project"))
        .env("SYNVELIS_SECOND_WINDOW", "1")
        .env("SYNVELIS_LOG", "info")
        .env("SYNVELIS_LOG_FORMAT", "jsonl")
        .env("SYNVELIS_LOG_FILE", &logs)
        .env_remove("SYNVELIS_ASSET_LIBRARY")
        .env_remove("SYNVELIS_VCS_HISTORY");
    let mut driver = TestDriver::spawn_stdio(&mut cmd).expect("actual native product");
    let source = wait_for("secondary window reserved", || {
        log_window(&logs, "secondary window reserved")
    });
    wait_for("source Ready", || {
        driver
            .observe_windows()
            .unwrap()
            .iter()
            .any(|w| w.id == source && w.ready)
            .then_some(())
    });
    let source_x = wait_for("source actual X11 window", || {
        xwindow("^Synvelis — Secondary$")
    });
    xdo(&["windowmove", &source_x, "0", "900"]);
    let before = wait_for("source pixels before moving", || {
        let image = capture(&mut driver, source)?;
        let colors: std::collections::HashSet<_> = image
            .pixels()
            .chunks_exact(4)
            .map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect();
        (colors.len() > 32).then_some(image)
    });
    let body = json!({
        "v":1,"kind":"intent","id":"dock-new","op":"syn.window.dock_prepare_new_window",
        "params":{"view_id":"view-2","title":"Mounted Dock Demo"}
    })
    .to_string();
    driver
        .prepare_fixture("ipc_emit", None, json!({"window":source,"body":body}))
        .unwrap();
    let destination = wait_for("real new-window saga committed", || {
        log_window(&logs, "dock move committed")
    });
    assert_ne!(destination, source);
    wait_for("both product windows contemporaneously Ready", || {
        let windows = driver.observe_windows().unwrap();
        (windows.iter().any(|w| w.id == source && w.ready)
            && windows.iter().any(|w| w.id == destination && w.ready))
        .then_some(())
    });
    let destination_x = wait_for("destination actual X11 window", || {
        xwindow("^Mounted Dock Demo$")
    });
    assert_ne!(source_x, destination_x);
    xdo(&["windowmove", &destination_x, "1500", "0"]);
    xdo(&[
        "windowsize",
        &destination_x,
        &before.width().to_string(),
        &before.height().to_string(),
    ]);
    // Destination should match the actual pre-move deck much more
    // closely than the emptied source does. In particular a white
    // fixture, blank destination, or unchanged source cannot pass.
    let (source_delta, destination_delta) = wait_for("moved and vacated pixels", || {
        let old_source = capture(&mut driver, source)?;
        let moved = capture(&mut driver, destination)?;
        let source_delta = changed(&before, &old_source)?;
        let destination_delta = changed(&before, &moved)?;
        (source_delta > 1000 && destination_delta.saturating_mul(2) < source_delta)
            .then_some((source_delta, destination_delta))
    });
    eprintln!(
        "native dock actual X11 ids {source_x} -> {destination_x}; pixel changes: source {source_delta}, destination {destination_delta}"
    );
    driver.shutdown(ShutdownMode::Graceful).unwrap();
    assert!(driver.wait_exit(Duration::from_secs(15)).unwrap().success());
}

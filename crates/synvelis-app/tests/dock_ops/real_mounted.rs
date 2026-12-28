//! Real native product + X11 capture, paired with the GPUI component
//! oracle in mounted.rs. The same OS window remains present at the source
//! but its old deck projection must be gone after the move.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use ruviform_ui_test::golden::RgbaImage;
use ruviform_ui_test::{Direction, ShutdownMode, TestDriver};
use serde_json::{Value, json};

#[path = "../common/native_x11.rs"]
mod native_x11;
use native_x11::{root_children, visible_windows};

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
        assert!(
            Instant::now() < deadline,
            "timed out: {label}\n{}",
            root_children()
        );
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

fn xdo(args: &[&str]) {
    assert!(
        Command::new("xdotool")
            .args(args)
            .status()
            .unwrap()
            .success()
    );
}

fn capture(window: &str) -> Option<RgbaImage> {
    // The test protocol's raw RGBA payload is capped at 1 MiB; actual
    // window-size screenshots exceed it. Capture the independent XID
    // directly as PNG rather than weakening the pixel oracle or
    // treating unavailable protocol readback as pass.
    let output = Command::new("import")
        .args(["-window", window, "-define", "png:color-type=6", "png:-"])
        .output()
        .expect("ImageMagick import required by actual X11 pixel lane");
    if !output.status.success() {
        return None;
    }
    RgbaImage::from_png(&output.stdout).ok()
}

/// Resolve the actually painted button through independent OCR of the
/// X11 client. No semantic element bounds or fixed guessed coordinates
/// substitute for the rendered word; magnification is undone before
/// sending a real XTEST mouse action.
fn painted_word_center(window: &str, word: &str) -> Option<(u32, u32)> {
    painted_word_on_row(window, word, None)
}

fn painted_word_on_row(window: &str, word: &str, right: Option<&str>) -> Option<(u32, u32)> {
    const SCALE: u32 = 3;
    let input = Command::new("import")
        .args([
            "-window",
            window,
            "-resize",
            "300%",
            "-colorspace",
            "gray",
            "png:-",
        ])
        .output()
        .expect("ImageMagick required by actual X11 pixel lane");
    if !input.status.success() {
        return None;
    }
    let mut process = Command::new("tesseract")
        .args(["stdin", "stdout", "--psm", "11", "tsv"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("Tesseract required to resolve actual rendered button");
    // Always close stdin and reap the child, even on a broken pipe.
    let wrote = process
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(&input.stdout).is_ok());
    let output = process.wait_with_output().ok()?;
    if !wrote || !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let words: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let columns: Vec<_> = line.split('\t').collect();
            if columns.len() != 12 || columns[0] != "5" || columns[10].parse::<f32>().ok()? < 40.0 {
                return None;
            }
            let x = columns[6].parse::<u32>().ok()?;
            let y = columns[7].parse::<u32>().ok()?;
            let width = columns[8].parse::<u32>().ok()?;
            let height = columns[9].parse::<u32>().ok()?;
            Some((columns[11], x + width / 2, y + height / 2, height))
        })
        .collect();
    let hits: Vec<_> = words
        .iter()
        .filter(|&&(label, x, y, h)| {
            label.eq_ignore_ascii_case(word)
                && right.is_none_or(|neighbor| {
                    words.iter().any(|&(other, ox, oy, oh)| {
                        other.eq_ignore_ascii_case(neighbor)
                            && x < ox
                            && y.abs_diff(oy) <= h.min(oh) / 2
                    })
                })
        })
        .map(|&(_, x, y, _)| (x / SCALE, y / SCALE))
        .collect();
    (hits.len() == 1).then(|| hits[0])
}

struct CommandJournal {
    cursor: u64,
    incoming: usize,
    outgoing: usize,
}

impl CommandJournal {
    fn before_click(driver: &mut TestDriver) -> Self {
        // Drain the retained ring just before actual input, not during
        // OCR/image capture. Boot traffic is irrelevant to this oracle.
        Self {
            cursor: driver.observe_receipts(0, 1024).unwrap().next_since,
            incoming: 0,
            outgoing: 0,
        }
    }

    fn poll(&mut self, driver: &mut TestDriver, source: u64) {
        // Collect bounded pages while waiting for the commit rather
        // than after potentially slow OS image capture. Never count a
        // truncated input interval as a complete receipt oracle.
        for _ in 0..8 {
            let page = driver.observe_receipts(self.cursor, 256).unwrap();
            assert!(
                !page.truncated,
                "lost journal entries after {}",
                self.cursor
            );
            self.cursor = page.next_since;
            self.incoming += page
                .entries
                .iter()
                .filter(|r| {
                    r.direction == Direction::In && r.window == Some(source) && r.kind == "message"
                })
                .count();
            self.outgoing += page
                .entries
                .iter()
                .filter(|r| {
                    r.direction == Direction::Out
                        && r.window == Some(source)
                        && r.kind == "post_event"
                })
                .count();
            if page.entries.len() < 256 {
                return;
            }
        }
        panic!("could not catch up to the bounded receipt ring");
    }
}

#[derive(Clone, Copy)]
enum DockTrigger {
    Ipc,
    Pointer,
}

impl DockTrigger {
    fn label(self) -> &'static str {
        match self {
            Self::Ipc => "ipc",
            Self::Pointer => "pointer",
        }
    }
}

fn rgba_pixels(image: &RgbaImage) -> Option<&[[u8; 4]]> {
    let (pixels, remainder) = image.pixels().as_chunks::<4>();
    (remainder.is_empty() && u64::try_from(pixels.len()).ok()? == image.pixel_count())
        .then_some(pixels)
}

/// Count visibly different RGB pixels; ignore alpha and tiny rounding
/// differences. The same-screen pre-move capture is the reference.
fn changed(a: &RgbaImage, b: &RgbaImage) -> Option<usize> {
    if a.pixel_count() != b.pixel_count() || a.width() != b.width() || a.height() != b.height() {
        return None;
    }
    Some(
        rgba_pixels(a)?
            .iter()
            .zip(rgba_pixels(b)?)
            .filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 16))
            .count(),
    )
}

fn trigger_native_dock(
    trigger: DockTrigger,
    driver: &mut TestDriver,
    source: u64,
    source_x: &str,
    before: &RgbaImage,
) -> Option<CommandJournal> {
    match trigger {
        DockTrigger::Ipc => {
            let body = json!({
                "v":1,"kind":"intent","id":"dock-new","op":"syn.window.dock_prepare_new_window",
                "params":{"view_id":"view-2","title":"Mounted Dock Demo"}
            })
            .to_string();
            driver
                .prepare_fixture("ipc_emit", None, json!({"window":source,"body":body}))
                .unwrap();
            None
        }
        DockTrigger::Pointer => {
            let (x, y) = wait_for("rendered Detach button OCR", || {
                painted_word_center(source_x, "Detach")
            });
            assert!(x < before.width() && y < before.height());
            eprintln!("actual X11 Detach control at client ({x},{y})");
            xdo(&["windowraise", source_x]);
            let journal = CommandJournal::before_click(driver);
            xdo(&[
                "mousemove",
                "--window",
                source_x,
                &x.to_string(),
                &y.to_string(),
                "click",
                "1",
            ]);
            Some(journal)
        }
    }
}

fn exercise_native_dock(trigger: DockTrigger) {
    let root = RunDir(synvelis_test_support::test_tmp_dir().join(format!(
        "dock-native-mounted-{}-{}",
        std::process::id(),
        trigger.label()
    )));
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
        let matches = visible_windows()
            .into_iter()
            .filter(|w| w.width == 960 && w.height == 600)
            .collect::<Vec<_>>();
        (matches.len() == 1).then(|| matches[0].id.clone())
    });
    let prior_ids: Vec<_> = visible_windows().into_iter().map(|w| w.id).collect();
    xdo(&["windowmove", &source_x, "0", "900"]);
    let before = wait_for("source pixels before moving", || {
        let image = capture(&source_x)?;
        let colors: std::collections::HashSet<_> = rgba_pixels(&image)?
            .iter()
            .map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect();
        (colors.len() > 32).then_some(image)
    });
    let mut journal = trigger_native_dock(trigger, &mut driver, source, &source_x, &before);
    let destination = wait_for("real new-window saga committed", || {
        if let Some(journal) = &mut journal {
            journal.poll(&mut driver, source);
        }
        log_window(&logs, "dock move committed")
    });
    if let Some(mut journal) = journal {
        journal.poll(&mut driver, source);
        assert_eq!(journal.incoming, 1);
        assert!(journal.outgoing > 0);
        eprintln!(
            "actual pointer command: {} incoming, {} outgoing boundary receipts through commit",
            journal.incoming, journal.outgoing
        );
    }
    assert_ne!(destination, source);
    wait_for("both product windows contemporaneously Ready", || {
        let windows = driver.observe_windows().unwrap();
        (windows.iter().any(|w| w.id == source && w.ready)
            && windows.iter().any(|w| w.id == destination && w.ready))
        .then_some(())
    });
    let destination_x = wait_for("destination actual X11 window", || {
        let new_windows: Vec<_> = visible_windows()
            .into_iter()
            .filter(|w| !prior_ids.contains(&w.id))
            .collect();
        (new_windows.len() == 1).then(|| new_windows[0].id.clone())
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
        let old_source = capture(&source_x)?;
        let moved = capture(&destination_x)?;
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

#[test]
#[ignore = "requires real X11, xvfb 3000x1800, xwininfo/xdotool/import, and uitest"]
fn native_dock_new_window_transfers_rendered_deck() {
    exercise_native_dock(DockTrigger::Ipc);
}

#[test]
#[ignore = "requires real X11, xvfb 3000x1800, xwininfo/xdotool/import/tesseract, and uitest"]
fn native_detach_pointer_activates_rendered_button() {
    exercise_native_dock(DockTrigger::Pointer);
}

fn wait_log_view(logs: &Path, message: &str, field: &str, value: &str) -> bool {
    fs::read_dir(logs)
        .into_iter()
        .flatten()
        .flatten()
        .any(|file| {
            fs::read_to_string(file.path()).is_ok_and(|text| {
                text.lines().any(|line| {
                    serde_json::from_str::<Value>(line).is_ok_and(|entry| {
                        entry["fields"]["message"] == message && entry["fields"][field] == value
                    })
                })
            })
        })
}

fn click_word(driver: &mut TestDriver, window: &str, word: &str) -> CommandJournal {
    let (x, y) = wait_for("painted Dock control", || painted_word_center(window, word));
    xdo(&["windowraise", window]);
    let journal = CommandJournal::before_click(driver);
    xdo(&[
        "mousemove",
        "--window",
        window,
        &x.to_string(),
        &y.to_string(),
        "click",
        "1",
    ]);
    journal
}

#[test]
#[ignore = "requires actual native X11, xvfb, xwininfo/xdotool/import/tesseract, and uitest"]
fn native_two_tab_dock_pointer_changes_real_selected_projection() {
    let root = RunDir(
        synvelis_test_support::test_tmp_dir()
            .join(format!("dock-composite-native-{}", std::process::id())),
    );
    let _ = fs::remove_dir_all(&root.0);
    let logs = root.0.join("logs");
    fs::create_dir_all(&logs).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_synvelis-native"));
    cmd.env("XDG_CONFIG_HOME", root.0.join("settings"))
        .env("SYNVELIS_PROJECT_DIR", root.0.join("project"))
        .env("SYNVELIS_SECOND_WINDOW", "1")
        .env("SYNVELIS_TEST_DOCK_TABS", "1")
        .env("SYNVELIS_LOG", "debug")
        .env("SYNVELIS_LOG_FORMAT", "jsonl")
        .env("SYNVELIS_LOG_FILE", &logs)
        .env_remove("SYNVELIS_ASSET_LIBRARY")
        .env_remove("SYNVELIS_VCS_HISTORY");
    let mut driver = TestDriver::spawn_stdio(&mut cmd).expect("actual product composite");
    let window = wait_for("two views reserved in one native window", || {
        log_window(&logs, "secondary view reserved in main Dock fixture")
    });
    wait_for("single Ready window", || {
        let windows = driver.observe_windows().unwrap();
        (windows.len() == 1 && windows[0].id == window && windows[0].ready).then_some(())
    });
    let xid = wait_for("single actual X11 window", || {
        let visible = visible_windows();
        (visible.len() == 1).then(|| visible[0].id.clone())
    });
    wait_for("secondary deck initially painted", || {
        painted_word_center(&xid, "Play")
    });
    let before = wait_for("initial actual deck pixels", || capture(&xid));
    let mut journal = click_word(&mut driver, &xid, "Main");
    wait_for("main selected in canonical workspace", || {
        journal.poll(&mut driver, window);
        wait_log_view(
            &logs,
            "native Dock selection committed",
            "view_id",
            "view-1",
        )
        .then_some(())
    });
    journal.poll(&mut driver, window);
    assert_eq!(journal.incoming, 1);
    assert!(journal.outgoing > 0);
    let main = wait_for("main actual pixels and Arrangement header", || {
        // Both empty-state hints also say "Arrangement". Only the actual
        // tab shares the header row with Transport.
        painted_word_on_row(&xid, "Arrangement", Some("Transport"))?;
        let frame = capture(&xid)?;
        (changed(&before, &frame)? > 1000).then_some(frame)
    });
    let mut journal = click_word(&mut driver, &xid, "Secondary");
    wait_for("deck selected in canonical workspace", || {
        journal.poll(&mut driver, window);
        wait_log_view(
            &logs,
            "native Dock selection committed",
            "view_id",
            "view-2",
        )
        .then_some(())
    });
    journal.poll(&mut driver, window);
    assert_eq!(journal.incoming, 1);
    assert!(journal.outgoing > 0);
    let deck = wait_for("deck actual pixels and Play", || {
        painted_word_center(&xid, "Play")?;
        let frame = capture(&xid)?;
        (changed(&main, &frame)? > 1000).then_some(frame)
    });
    let mut journal = click_word(&mut driver, &xid, "Play");
    wait_for("product action routed to logical Secondary", || {
        journal.poll(&mut driver, window);
        wait_log_view(
            &logs,
            "native Dock verified logical command origin",
            "view",
            "v2",
        )
        .then_some(())
    });
    journal.poll(&mut driver, window);
    assert_eq!(journal.incoming, 1);
    assert!(journal.outgoing > 0);
    wait_for("actual Playing status paint", || {
        painted_word_center(&xid, "Playing")
    });
    let final_frame = wait_for("actual changed transport status pixels", || capture(&xid));
    assert!(changed(&deck, &final_frame).unwrap() > 20);
    assert_eq!(driver.observe_windows().unwrap().len(), 1);
    eprintln!(
        "real one X11 window {xid}, two canonical tab selections and Secondary Play; pixel deltas {} / {}",
        changed(&before, &main).unwrap(),
        changed(&main, &deck).unwrap()
    );
    driver.shutdown(ShutdownMode::Graceful).unwrap();
    assert!(driver.wait_exit(Duration::from_secs(15)).unwrap().success());
}

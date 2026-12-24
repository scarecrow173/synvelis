//! Independent X11 root-child/window-geometry observation for native
//! product tests on their isolated Xvfb server. Titles are deliberately
//! not required: backend window naming is not the mounted identity.

use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct X11Window {
    pub id: String,
    pub width: u32,
    pub height: u32,
}

pub fn root_children() -> String {
    let result = Command::new("xwininfo")
        .args(["-root", "-children"])
        .output()
        .expect("xwininfo required by real X11 test");
    assert!(result.status.success());
    String::from_utf8_lossy(&result.stdout).into_owned()
}

pub fn visible_windows() -> Vec<X11Window> {
    let mut windows = Vec::new();
    for line in root_children().lines() {
        let mut words = line.split_whitespace();
        let Some(id) = words.next().filter(|word| word.starts_with("0x")) else {
            continue;
        };
        let Some((width, height)) = words.find_map(|word| {
            let (w, rest) = word.split_once('x')?;
            let width = w.parse::<u32>().ok()?;
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let height = rest[..digits].parse::<u32>().ok()?;
            Some((width, height))
        }) else {
            continue;
        };
        if width < 200 || height < 200 {
            continue;
        }
        let result = Command::new("xwininfo")
            .args(["-id", id])
            .output()
            .expect("query X11 window map state");
        if result.status.success()
            && String::from_utf8_lossy(&result.stdout).contains("Map State: IsViewable")
        {
            windows.push(X11Window {
                id: id.to_owned(),
                width,
                height,
            });
        }
    }
    windows
}

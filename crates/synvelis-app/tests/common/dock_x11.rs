//! Independent EWMH client identity, geometry and pixel oracles for the
//! measured desktop and the real pointer cases on an isolated X11 display.
use ruviform_ui_gpui::OsWindowGeometry;
use ruviform_ui_test::golden::RgbaImage;
use std::process::{self, Command};

pub fn text_command(tool: &str, args: &[&str]) -> String {
    let output = Command::new(tool)
        .env("LC_ALL", "C.UTF-8")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{tool} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn property<'a>(text: &'a str, name: &str) -> &'a str {
    text.lines()
        .find(|line| line.starts_with(name))
        .and_then(|line| line.split_once(" = "))
        .map_or_else(
            || panic!("missing {name}: {text}"),
            |(_, value)| value.trim(),
        )
}

pub fn owned_xid(title: &str) -> String {
    let clients = text_command("xprop", &["-root", "_NET_CLIENT_LIST"]);
    let hits: Vec<_> = clients
        .split_whitespace()
        .map(|word| word.trim_end_matches(','))
        .filter(|word| word.starts_with("0x"))
        .filter(|id| {
            let props = text_command("xprop", &["-id", id, "_NET_WM_PID", "_NET_WM_NAME"]);
            props.lines().any(|line| {
                line.starts_with("_NET_WM_PID")
                    && line.split_once(" = ").is_some_and(|(_, val)| {
                        val.trim().parse::<u32>().ok() == Some(process::id())
                    })
            }) && props.lines().any(|line| {
                line.starts_with("_NET_WM_NAME")
                    && line
                        .split_once(" = ")
                        .is_some_and(|(_, val)| val.trim().trim_matches('"') == title)
            })
        })
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "unique actual client named {title}: {clients}"
    );
    hits[0].to_owned()
}

fn number(text: &str, field: &str) -> i32 {
    text.lines()
        .find_map(|line| line.trim().strip_prefix(field))
        .unwrap_or_else(|| panic!("missing {field}: {text}"))
        .trim()
        .parse()
        .unwrap()
}

pub fn client(id: &str) -> OsWindowGeometry {
    let info = text_command("xwininfo", &["-id", id]);
    assert!(info.contains("Map State: IsViewable"));
    OsWindowGeometry {
        origin_x: number(&info, "Absolute upper-left X:"),
        origin_y: number(&info, "Absolute upper-left Y:"),
        width: u32::try_from(number(&info, "Width:")).unwrap(),
        height: u32::try_from(number(&info, "Height:")).unwrap(),
        scale_factor: 1.0,
    }
}

pub fn work_area() -> OsWindowGeometry {
    let info = text_command("xprop", &["-root", "_NET_CURRENT_DESKTOP", "_NET_WORKAREA"]);
    let current: usize = property(&info, "_NET_CURRENT_DESKTOP").parse().unwrap();
    let areas: Vec<i32> = property(&info, "_NET_WORKAREA")
        .split(',')
        .map(|v| v.trim().parse().unwrap())
        .collect();
    let start = current.checked_mul(4).unwrap();
    let [x, y, width, height] = <[i32; 4]>::try_from(&areas[start..start + 4]).unwrap();
    OsWindowGeometry {
        origin_x: x,
        origin_y: y,
        width: u32::try_from(width).unwrap(),
        height: u32::try_from(height).unwrap(),
        scale_factor: 1.0,
    }
}

pub fn separate(first: OsWindowGeometry, second: OsWindowGeometry) -> bool {
    let ends_before = |a: i32, len: u32, b: i32| i64::from(a) + i64::from(len) <= i64::from(b);
    ends_before(first.origin_x, first.width, second.origin_x)
        || ends_before(second.origin_x, second.width, first.origin_x)
        || ends_before(first.origin_y, first.height, second.origin_y)
        || ends_before(second.origin_y, second.height, first.origin_y)
}

pub fn actual_pixels(xid: &str, geometry: OsWindowGeometry) -> RgbaImage {
    let output = Command::new("import")
        .args(["-window", xid, "-define", "png:color-type=6", "png:-"])
        .output()
        .unwrap();
    assert!(output.status.success(), "actual XID PNG capture");
    let image = RgbaImage::from_png(&output.stdout).unwrap();
    assert_eq!(
        (image.width(), image.height()),
        (geometry.width, geometry.height)
    );
    let (pixels, remainder) = image.pixels().as_chunks::<4>();
    assert_eq!(remainder, [0_u8; 0]);
    let first = pixels.first().expect("nonempty actual client pixels");
    assert!(pixels.iter().filter(|p| p[..3] != first[..3]).count() > 64);
    image
}

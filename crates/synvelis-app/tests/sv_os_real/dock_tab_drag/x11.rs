use super::*;
use x11::{client, owned_xid, text_command};

pub struct Cursor;

pub fn preflight(_: &mut RealOsGuiTest) -> Cursor {
    eprintln!("SV1460 EWMH work area {:?}", x11::work_area());
    Cursor
}

pub fn identify(_: &RealOsGuiTest, _: WindowId, title: &str, geometry: OsWindowGeometry) -> String {
    let id = owned_xid(title);
    assert_eq!(client(&id), geometry);
    if title == FLOAT {
        assert!(x11::separate(client(&owned_xid(MAIN)), geometry));
    }
    id
}

pub fn focus(gui: &mut RealOsGuiTest, source: &Client) {
    text_command("xdotool", &["windowfocus", &source.id]);
    gui.settle().unwrap();
}

pub fn check_focus(gui: &RealOsGuiTest, source: &Client) {
    let id = text_command("xdotool", &["getwindowfocus", "-f"]);
    assert_eq!(
        id.trim().parse::<u64>().unwrap(),
        u64::from_str_radix(source.id.trim_start_matches("0x"), 16).unwrap()
    );
    assert_eq!(
        gui.window_geometry(source.window).unwrap(),
        client(&source.id)
    );
    eprintln!("SV1460 X11 focus {}", source.id);
}

pub fn move_to((x, y): (i32, i32)) {
    text_command("xdotool", &["mousemove", &x.to_string(), &y.to_string()]);
    let position = text_command("xdotool", &["getmouselocation", "--shell"]);
    assert!(position.lines().any(|line| line == format!("X={x}")));
    assert!(position.lines().any(|line| line == format!("Y={y}")));
}

pub fn down() {
    text_command("xdotool", &["mousedown", "1"]);
}

pub fn up() {
    text_command("xdotool", &["mouseup", "1"]);
}

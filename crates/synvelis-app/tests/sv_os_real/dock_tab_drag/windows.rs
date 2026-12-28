use super::*;
use ruviform_ui_gpui::os_input::{self, PreflightScope};

pub struct Cursor((i32, i32));

impl Drop for Cursor {
    fn drop(&mut self) {
        let (x, y) = self.0;
        let _ = os_input::move_to(x, y);
    }
}

pub fn preflight(gui: &mut RealOsGuiTest) -> Cursor {
    let check = gui.os_input_preflight(PreflightScope::Pointer);
    assert!(check.effective, "environment blocked: {check:?}");
    Cursor(os_input::cursor_position().unwrap())
}

pub fn identify(gui: &RealOsGuiTest, window: WindowId, _: &str, _: OsWindowGeometry) -> String {
    let state = gui.os_foreground_state(window).unwrap();
    format!("HWND={:#x}", state.target_os_handle.unwrap())
}

pub fn focus(gui: &mut RealOsGuiTest, source: &Client) {
    gui.request_focus(source.window, true).unwrap();
    assert!(
        ruviform_ui_test::settle_until(
            gui,
            |ui| ui.window_os_foreground(source.window).unwrap(),
            100
        )
        .unwrap()
    );
}

pub fn check_focus(gui: &RealOsGuiTest, source: &Client) {
    let focus = gui.os_foreground_state(source.window).unwrap();
    assert!(
        focus.is_target && focus.foreground_process_id == Some(std::process::id()),
        "environment blocked: {focus:?}"
    );
    assert_eq!(gui.window_geometry(source.window).unwrap(), source.geometry);
    eprintln!("SV1460 foreground {focus:?}");
}

pub fn move_to((x, y): (i32, i32)) {
    os_input::move_to(x, y).unwrap();
    let (observed_x, observed_y) = os_input::cursor_position().unwrap();
    assert!(
        observed_x.abs_diff(x) <= 2 && observed_y.abs_diff(y) <= 2,
        "cursor mismatch at ({observed_x}, {observed_y})"
    );
}

pub fn down() {
    os_input::mouse_down().unwrap();
}

pub fn up() {
    os_input::mouse_up().unwrap();
}

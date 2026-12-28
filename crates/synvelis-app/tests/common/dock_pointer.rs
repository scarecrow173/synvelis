//! Simulated GPUI desktop. Only client measurements are supplied here.
//! The product enables the RF router and consumes the captured release.
use ruviform_ui::{LogicalPosition, WindowDriver, WindowId};
use ruviform_ui_gpui::{
    DockWorkArea, GpuiObserver, OsWindowGeometry, SimulatedFrame, SimulatedInput,
};
use ruviform_ui_test::ScenarioTarget;
use synvelis_app::secondary_view_instance;

pub const FLOAT_X: i32 = 4096;
pub const FLOAT_Y: i32 = 160;

pub fn frame(ui: &mut GpuiObserver, window: WindowId) -> SimulatedFrame {
    let host = ui.observe(window).expect("published host");
    ui.inspect_frame(&ScenarioTarget {
        window,
        view: host.view,
        attach_epoch: host.attach_epoch,
        generation: host.generation,
        component: None,
    })
    .expect("actual product frame")
}

pub fn desktop(ui: &mut GpuiObserver, main: WindowId, viewport: [f64; 2], offset: i32) {
    let clients = ui
        .driver()
        .windows()
        .into_iter()
        .map(|window| {
            let (origin_x, origin_y) = if window == main {
                (offset, 0)
            } else {
                (FLOAT_X, FLOAT_Y)
            };
            // A provisional window has no root to inspect before publication.
            let [width, height] = if window == main {
                viewport
            } else {
                [540., 400.]
            };
            for extent in [width, height] {
                assert!((1.0..=f64::from(u32::MAX)).contains(&extent) && extent.fract() == 0.0);
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "checked integral client extents"
            )]
            let client = OsWindowGeometry {
                origin_x,
                origin_y,
                width: width as u32,
                height: height as u32,
                scale_factor: 1.,
            };
            (window, client)
        })
        .collect();
    ui.set_simulated_dock_geometry(
        clients,
        vec![DockWorkArea {
            physical: OsWindowGeometry {
                origin_x: 0,
                origin_y: 0,
                width: 8000,
                height: 3000,
                scale_factor: 1.,
            },
            logical_origin: LogicalPosition::new(0, 0),
        }],
    );
}

pub fn press_deck(ui: &mut GpuiObserver, source: WindowId) {
    let frame = frame(ui, source);
    let leaf = &frame.leaves[0];
    let deck = leaf
        .views()
        .iter()
        .position(|v| *v == secondary_view_instance())
        .unwrap();
    let bounds = leaf.headers()[deck];
    ui.simulate(
        &frame,
        SimulatedInput::MouseDown {
            x: bounds.x + bounds.width / 2.,
            y: bounds.y + bounds.height / 2.,
        },
    )
    .unwrap();
}

pub fn main_zone(ui: &mut GpuiObserver, main: WindowId) -> (f64, f64) {
    let body = frame(ui, main).leaves[0].body();
    (
        body.x + body.width / 2. - f64::from(FLOAT_X),
        body.y + body.height / 2. - f64::from(FLOAT_Y),
    )
}

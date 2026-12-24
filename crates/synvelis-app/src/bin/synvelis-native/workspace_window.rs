//! Keep the initial GPUI window request and the workspace capture ledger
//! together. Reported moves/resizes can later replace the requested geometry.

use ruviform_ui::dock::WindowGeometry;
use ruviform_ui::{UiError, WindowId, WindowSpec};
use synvelis_app::SynvelisApp;

pub(super) fn reserve(
    app: &mut SynvelisApp,
    spec: &WindowSpec,
    create: impl FnOnce(&WindowSpec) -> Result<WindowId, UiError>,
) -> Result<WindowId, UiError> {
    let window = create(spec)?;
    let geometry = WindowGeometry {
        x: spec.position.map_or(0, |pos| pos.x),
        y: spec.position.map_or(0, |pos| pos.y),
        width: spec.logical_size.width,
        height: spec.logical_size.height,
        // A request is not evidence of a particular display or physical scale.
        monitor: None,
    };
    app.workspace_mut()
        .adopt_window(window, &spec.title, geometry)
        .map_err(|error| UiError::Internal {
            message: format!("cannot adopt reserved window {window}: {error}"),
        })?;
    Ok(window)
}

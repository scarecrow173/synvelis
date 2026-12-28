//! Keep the initial GPUI window request and the workspace capture ledger
//! together. Reported moves/resizes can later replace the requested geometry.

use ruviform_ui::{UiError, WindowId, WindowSpec};
use synvelis_app::SynvelisApp;

pub(super) fn reserve(
    app: &mut SynvelisApp,
    spec: &WindowSpec,
    create: impl FnOnce(&WindowSpec) -> Result<WindowId, UiError>,
) -> Result<WindowId, UiError> {
    let window = create(spec)?;
    app.workspace_mut()
        .adopt_reserved_window(window, spec)
        .map_err(|error| UiError::Internal {
            message: format!("cannot adopt reserved window {window}: {error}"),
        })?;
    Ok(window)
}

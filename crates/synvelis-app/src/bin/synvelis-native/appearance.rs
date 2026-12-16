//! Synvelis' product choices over the Ruviform all-or-none fixed mount API.
//! This adapter owns no theme renderer, theme merge, or platform handles.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use ruviform_ui::ipc::{ErrorBody, Event, codes};
use ruviform_ui::view::ViewHost;
use ruviform_ui::{UiError, WindowDriver, WindowId, WindowSpec};
use ruviform_ui_gpui::{FixedThemeTarget, GpuiDriver, ViewMount};
use serde_json::json;
use synvelis_app::shell::AppearanceHost;
use synvelis_theme::{Appearance, ResolvedTheme, ThemeCatalog, ThemeError, ThemePreferences};

#[derive(Clone)]
pub(super) struct LiveAppearance {
    state: Rc<RefCell<State>>,
}

struct State {
    catalog: ThemeCatalog,
    appearance: Appearance,
    targets: BTreeMap<WindowId, FixedThemeTarget>,
    busy: bool,
}

impl LiveAppearance {
    pub(super) fn new(prefs_json: Option<&str>) -> Result<Self, ThemeError> {
        let catalog = ThemeCatalog::bundled()?;
        let mut appearance = Appearance::new(&catalog)?;
        if let Some(json) = prefs_json {
            match ThemePreferences::from_json(json)
                .and_then(|p| appearance.request(p.selection).resolve(&catalog))
            {
                Ok(candidate) => {
                    let _ =
                        appearance.publish(candidate, |_| Ok::<_, std::convert::Infallible>(()));
                }
                Err(e) => tracing::warn!(error = %e, "theme preference rejected; using default"),
            }
        }
        Ok(Self {
            state: Rc::new(RefCell::new(State {
                catalog,
                appearance,
                targets: BTreeMap::new(),
                busy: false,
            })),
        })
    }

    pub(super) fn is_busy(&self) -> bool {
        self.state.borrow().busy
    }

    pub(super) fn mount(
        &self,
        driver: &mut GpuiDriver,
        spec: &WindowSpec,
        host: ViewHost,
    ) -> Result<WindowId, UiError> {
        let mut state = self.state.borrow_mut();
        if state.busy {
            return Err(UiError::host("theme update pending; retry view opening"));
        }
        let theme = state.appearance.current().clone();
        let pins = (host.view_id(), host.attach_epoch(), host.generation());
        let window = driver.create_view_window(
            spec,
            ViewMount {
                host,
                theme: Some(theme),
            },
        )?;
        state.targets.insert(
            window,
            FixedThemeTarget::new(window, pins.0, pins.1, pins.2),
        );
        Ok(window)
    }

    pub(super) fn host(&self, driver: GpuiDriver) -> LiveAppearanceHost {
        LiveAppearanceHost {
            app: self.clone(),
            driver,
        }
    }
}

pub(super) struct LiveAppearanceHost {
    app: LiveAppearance,
    driver: GpuiDriver,
}

impl AppearanceHost for LiveAppearanceHost {
    fn request(&mut self, window: WindowId, command_id: &str, action: &str) -> Result<(), UiError> {
        let mut state = self.app.state.borrow_mut();
        if state.busy {
            return Err(UiError::host("a theme update is already pending"));
        }
        if !state.targets.contains_key(&window) {
            return Err(UiError::host("window has no fixed Synvelis theme"));
        }
        let mut chosen = state.appearance.preferences().selection.clone();
        match action {
            "light" | "dark" => action.clone_into(&mut chosen.mode),
            "compact" | "comfortable" => action.clone_into(&mut chosen.density),
            _ => return Err(UiError::host("unknown packaged theme choice")),
        }
        let candidate = state
            .appearance
            .request(chosen)
            .resolve(&state.catalog)
            .map_err(|e| UiError::host(e.to_string()))?;
        let theme: ResolvedTheme = candidate.theme().clone();
        let targets = state.targets.values().copied().collect();
        state.busy = true;
        drop(state);

        let app = self.app.clone();
        let mut driver = self.driver.clone();
        let command_id = command_id.to_owned();
        self.driver
            .queue_fixed_theme(targets, theme, move |result| {
                let mut state = app.state.borrow_mut();
                state.busy = false;
                let result = state.appearance.publish(candidate, |_| result);
                let event = match result {
                    Ok(true) => Event::result_ok(
                        command_id,
                        json!({
                            "status": "applied",
                            "preferences": state.appearance.preferences(),
                        }),
                    ),
                    Ok(false) => Event::result_err(
                        command_id,
                        ErrorBody::new(codes::SERVICE_ERROR, "stale theme update"),
                    ),
                    Err(e) => Event::result_err(
                        command_id,
                        ErrorBody::new(codes::SERVICE_ERROR, e.to_string()),
                    ),
                };
                drop(state);
                driver.post_event(window, &event);
            });
        Ok(())
    }

    fn destroyed(&mut self, window: WindowId) {
        self.app.state.borrow_mut().targets.remove(&window);
    }
}

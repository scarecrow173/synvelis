//! Synvelis' product choices over the Ruviform all-or-none fixed mount API.
//! This adapter owns no theme renderer, theme merge, or platform handles.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};

use ruviform_ui::ipc::{ErrorBody, Event, codes};
use ruviform_ui::view::ViewHost;
use ruviform_ui::{UiError, WindowDriver, WindowId, WindowSpec};
use ruviform_ui_gpui::{
    DockPublishedPair, DockPublishedSource, FixedThemeTarget, GpuiDriver, ViewMount,
};
use serde_json::json;
use synvelis_app::shell::AppearanceHost;
use synvelis_theme::{Appearance, ResolvedTheme, ThemeCatalog, ThemeError, ThemePreferences};

#[path = "appearance/preferences.rs"]
mod preferences;

use preferences::{PreferenceWriteResult, restore_preferences, start_preferences_write};

#[derive(Clone)]
pub(super) struct LiveAppearance {
    state: Rc<RefCell<State>>,
}

struct State {
    catalog: ThemeCatalog,
    appearance: Appearance,
    targets: BTreeMap<WindowId, FixedThemeTarget>,
    busy: bool,
    preference_path: Option<PathBuf>,
    no_store_reason: &'static str,
    pending: Option<PendingPreferences>,
}

struct PendingPreferences {
    window: WindowId,
    command_id: String,
    preferences: ThemePreferences,
    result: Receiver<PreferenceWriteResult>,
}

fn applied_preferences(
    command_id: String,
    preferences: &ThemePreferences,
    persistence: &str,
) -> Event {
    Event::result_ok(
        command_id,
        json!({
            "status":"applied",
            "preferences":preferences,
            "persistence":persistence,
        }),
    )
}

impl LiveAppearance {
    pub(super) fn new(
        prefs_json: Option<&str>,
        preference_path: Option<PathBuf>,
    ) -> Result<Self, ThemeError> {
        let catalog = ThemeCatalog::bundled()?;
        let restored = restore_preferences(&catalog, prefs_json, preference_path)?;
        Ok(Self {
            state: Rc::new(RefCell::new(State {
                catalog,
                appearance: restored.appearance,
                targets: BTreeMap::new(),
                busy: false,
                preference_path: restored.preference_path,
                no_store_reason: restored.no_store_reason,
                pending: None,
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
        if state.busy || state.pending.is_some() {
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
                    Ok(true) => {
                        let preferences = state.appearance.preferences().clone();
                        if let Some(path) = state.preference_path.clone() {
                            match start_preferences_write(path, &preferences) {
                                Ok(result) => {
                                    state.pending = Some(PendingPreferences {
                                        window,
                                        command_id,
                                        preferences,
                                        result,
                                    });
                                    return;
                                }
                                Err(error) => {
                                    tracing::warn!(%error, "could not start appearance preference save");
                                    applied_preferences(command_id, &preferences, "failed")
                                }
                            }
                        } else {
                            applied_preferences(command_id, &preferences, state.no_store_reason)
                        }
                    }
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

    fn poll(&mut self, driver: &mut dyn WindowDriver) {
        let mut state = self.app.state.borrow_mut();
        let Some(pending) = state.pending.as_ref() else {
            return;
        };
        let saved = match pending.result.try_recv() {
            Ok(Ok(())) => "saved",
            Ok(Err(error)) => {
                tracing::warn!(error = %error.detail, effect = %error.effect, "appearance changed; preference save reported an error");
                error.receipt()
            }
            Err(TryRecvError::Disconnected) => {
                tracing::warn!("appearance preference worker stopped without a result");
                "unknown"
            }
            Err(TryRecvError::Empty) => return,
        };
        let pending = state.pending.take().expect("write still in flight");
        drop(state);
        if driver.windows().contains(&pending.window) {
            driver.post_event(
                pending.window,
                &applied_preferences(pending.command_id, &pending.preferences, saved),
            );
        }
    }

    fn dock_published(&mut self, pair: DockPublishedPair) {
        let mut state = self.app.state.borrow_mut();
        state.targets.remove(&pair.operation.source());
        let mut targets = Vec::new();
        let mut register = |pin: ruviform_ui_gpui::ViewMountPin| {
            let target =
                FixedThemeTarget::new(pin.window, pin.view, pin.attach_epoch, pin.generation);
            state.targets.insert(pin.window, target);
            targets.push(target);
        };
        if let DockPublishedSource::Occupied(pin) = pair.source {
            register(pin);
        }
        register(pair.target);
        let theme = state.appearance.current().clone();
        drop(state);
        self.driver.queue_fixed_theme(targets, theme, |result| {
            if let Err(error) = result {
                tracing::warn!(%error, "could not restore appearance on relocated Dock hosts");
            }
        });
    }

    fn destroyed(&mut self, window: WindowId) {
        self.app.state.borrow_mut().targets.remove(&window);
    }
}

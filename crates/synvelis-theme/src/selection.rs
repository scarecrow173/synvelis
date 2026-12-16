//! Application-owned publication of packaged theme choices. Window
//! handles, project content and layout state never enter preferences.

use crate::{
    PREFS_SCHEMA, ResolvedTheme, ThemeCatalog, ThemeError, ThemePreferences, ThemeSelection,
};
use std::sync::Arc;

/// A request identity is not its color mode. Returning to A while B
/// resolves must not let either old completion overwrite the newer A.
pub struct AppearanceRequest {
    ticket: Arc<()>,
    selection: ThemeSelection,
}

/// A resolved candidate, not yet acknowledged by the UI.
pub struct PreparedAppearance {
    request: AppearanceRequest,
    theme: ResolvedTheme,
}

impl PreparedAppearance {
    /// Style for the driver's atomic fixed-target apply, before publication.
    #[must_use]
    pub fn theme(&self) -> &ResolvedTheme {
        &self.theme
    }
}

impl AppearanceRequest {
    /// Resolve off the UI thread without authorizing publication.
    ///
    /// # Errors
    /// Unknown choices and invalid token layers preserve the last good state.
    pub fn resolve(self, catalog: &ThemeCatalog) -> Result<PreparedAppearance, ThemeError> {
        let theme = catalog.resolve(&self.selection)?;
        Ok(PreparedAppearance {
            request: self,
            theme,
        })
    }
}

/// The currently published theme and the sole request allowed to replace
/// it. Dropping the session invalidates all outstanding requests.
pub struct Appearance {
    current: ResolvedTheme,
    preferences: ThemePreferences,
    pending: Option<Arc<()>>,
}

impl Appearance {
    /// Start with a fully resolved bundled default, never a partial selection.
    ///
    /// # Errors
    /// The default cannot be resolved from the provided catalog.
    pub fn new(catalog: &ThemeCatalog) -> Result<Self, ThemeError> {
        let selection = ThemeSelection {
            theme: "synvelis".to_string(),
            mode: "dark".to_string(),
            density: "comfortable".to_string(),
        };
        Ok(Self {
            current: catalog.resolve(&selection)?,
            preferences: ThemePreferences {
                schema: PREFS_SCHEMA,
                selection,
            },
            pending: None,
        })
    }

    /// Prepare to resolve the latest user intent; invalidate prior requests
    /// before resolving, including when this choice later proves invalid.
    #[must_use]
    pub fn request(&mut self, selection: ThemeSelection) -> AppearanceRequest {
        let ticket = Arc::new(());
        self.pending = Some(ticket.clone());
        AppearanceRequest { ticket, selection }
    }

    /// Publish only a current response. A stale or foreign response returns
    /// false without invoking the callback. The publisher must acknowledge
    /// the entire update before preferences may be saved.
    ///
    /// # Errors
    /// A failed publication leaves the acknowledged selection intact.
    pub fn publish<E>(
        &mut self,
        candidate: PreparedAppearance,
        apply: impl FnOnce(&ResolvedTheme) -> Result<(), E>,
    ) -> Result<bool, E> {
        if !self
            .pending
            .as_ref()
            .is_some_and(|id| Arc::ptr_eq(id, &candidate.request.ticket))
        {
            return Ok(false);
        }
        self.pending = None;
        apply(&candidate.theme)?;
        self.preferences.selection = candidate.request.selection;
        self.current = candidate.theme;
        Ok(true)
    }

    /// The theme for a newly mounted window.
    #[must_use]
    pub fn current(&self) -> &ResolvedTheme {
        &self.current
    }

    /// Only the acknowledged choice may be serialized at shutdown.
    #[must_use]
    pub fn preferences(&self) -> &ThemePreferences {
        &self.preferences
    }
}

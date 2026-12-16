//! Theme catalog, selection, and persisted preferences.
//!
//! The catalog indexes validated product documents by
//! `(theme, mode, density)`. Documents are layered: a base document
//! (no mode/density), one per mode, one per density.
//! [`ThemeCatalog::documents_for`] collects the layers a
//! [`ThemeSelection`] needs — the document *set* the adapter
//! ([`crate::adapter::resolve_documents`]) feeds into the upstream
//! `ruviform-ui-theme` resolver. Mode application and merge
//! semantics belong upstream; this crate only selects documents,
//! never merges values.

use std::collections::BTreeMap;

use ruviform_ui_theme::ResolvedTheme;
use serde::{Deserialize, Serialize};

use crate::document::{ProductMeta, ThemeDocument};
use crate::error::ThemeError;

/// Preferences schema version (independent of project/workspace
/// schemas — theme state must not be silently repurposed).
pub const PREFS_SCHEMA: u32 = 1;

/// Key identifying one concrete theme document variant.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ThemeKey {
    /// Theme family (e.g. `"synvelis"`).
    pub theme: String,
    /// Mode (e.g. `"dark"`, `"light"`); `None` = mode-independent.
    #[serde(default)]
    pub mode: Option<String>,
    /// Density (e.g. `"compact"`); `None` = density-independent.
    #[serde(default)]
    pub density: Option<String>,
}

impl ThemeKey {
    /// Build a key from document metadata.
    #[must_use]
    pub fn of(meta: &ProductMeta) -> Self {
        Self {
            theme: meta.theme.clone(),
            mode: meta.mode.clone(),
            density: meta.density.clone(),
        }
    }
}

/// A user's theme choice: `(theme, mode, density)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeSelection {
    /// Theme family.
    pub theme: String,
    /// Color mode.
    pub mode: String,
    /// Density.
    pub density: String,
}

impl ThemeSelection {
    /// Deterministic style-hint string (`"theme/mode/density"`) for
    /// repaint-only consumers such as `VizStyleInput.theme`.
    #[must_use]
    pub fn style_hint(&self) -> String {
        format!("{}/{}/{}", self.theme, self.mode, self.density)
    }
}

/// Persisted theme preferences — versioned independently of the
/// workspace snapshot schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePreferences {
    /// Schema version; must equal [`PREFS_SCHEMA`].
    pub schema: u32,
    /// The selected theme.
    pub selection: ThemeSelection,
}

impl ThemePreferences {
    /// Serialize to JSON.
    ///
    /// # Panics
    /// Never in practice: `ThemePreferences` is always serializable.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("ThemePreferences is serializable")
    }

    /// Parse from JSON; fails on schema mismatch (no silent reuse).
    ///
    /// # Errors
    /// [`ThemeError::Schema`] on malformed JSON or unsupported schema.
    pub fn from_json(json: &str) -> Result<Self, ThemeError> {
        let prefs: Self = serde_json::from_str(json)
            .map_err(|e| ThemeError::Schema(format!("preferences parse: {e}")))?;
        if prefs.schema != PREFS_SCHEMA {
            return Err(ThemeError::Schema(format!(
                "unsupported preferences schema {} (expected {PREFS_SCHEMA})",
                prefs.schema
            )));
        }
        Ok(prefs)
    }
}

/// Catalog of validated product theme documents, indexed by
/// [`ThemeKey`]. Each entry keeps its [`ThemeDocument`] so a
/// selection can be expanded into the document set the upstream
/// resolver consumes.
#[derive(Debug, Default)]
pub struct ThemeCatalog {
    themes: BTreeMap<ThemeKey, ThemeDocument>,
}

impl ThemeCatalog {
    /// Empty catalog.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The exact packaged theme layers used by the native app and its
    /// headless product sessions. Never resolve a partial bundle.
    ///
    /// # Errors
    /// A malformed or duplicate layer invalidates the bundle.
    pub fn bundled() -> Result<Self, ThemeError> {
        let mut catalog = Self::new();
        for json in [
            include_str!("../../../assets/themes/synvelis-base.dtcg.json"),
            include_str!("../../../assets/themes/synvelis-dark.dtcg.json"),
            include_str!("../../../assets/themes/synvelis-density-comfortable.dtcg.json"),
            include_str!("../../../assets/themes/synvelis-density-compact.dtcg.json"),
            include_str!("../../../assets/themes/synvelis-light.dtcg.json"),
        ] {
            let document = crate::load_document(json)?;
            if catalog.insert(document).is_some() {
                return Err(ThemeError::Schema("duplicate bundled layer".to_owned()));
            }
        }
        Ok(catalog)
    }

    /// Insert a validated document. Returns the replaced entry when a
    /// document with the same key was already present (duplicate
    /// `(theme, mode, density)` declarations are suspicious — callers
    /// should treat a `Some` return as a load-order bug).
    pub fn insert(&mut self, document: ThemeDocument) -> Option<ThemeDocument> {
        self.themes.insert(ThemeKey::of(document.meta()), document)
    }

    /// The document layers a selection needs, in deterministic
    /// application order: base (mode/density-free) → mode → density.
    /// Missing layers are simply absent — merge semantics belong to
    /// the upstream resolver, not the catalog.
    #[must_use]
    pub fn documents_for(&self, sel: &ThemeSelection) -> Vec<&ThemeDocument> {
        let keys = [
            ThemeKey {
                theme: sel.theme.clone(),
                mode: None,
                density: None,
            },
            ThemeKey {
                theme: sel.theme.clone(),
                mode: Some(sel.mode.clone()),
                density: None,
            },
            ThemeKey {
                theme: sel.theme.clone(),
                mode: None,
                density: Some(sel.density.clone()),
            },
        ];
        keys.iter().filter_map(|k| self.themes.get(k)).collect()
    }

    /// Resolve a selection through the upstream adapter
    /// ([`crate::adapter::resolve_documents`]) — shorthand for
    /// `resolve_documents(&self.documents_for(sel), &sel.mode)`.
    ///
    /// The catalog's declared vocabulary bounds selection: when the
    /// theme declares any mode (resp. density) documents, a
    /// selection outside that vocabulary fails with
    /// [`ThemeError::Selection`] instead of silently resolving a
    /// partial layer set labelled with a mode no document provides.
    /// A theme with no mode documents at all stays mode-agnostic.
    ///
    /// # Errors
    /// [`ThemeError::Selection`] when `sel.mode`/`sel.density` is
    /// outside the theme's declared vocabulary; [`ThemeError::Resolve`]
    /// on upstream parse/merge failure — including `EmptyDocuments`
    /// when the selection has no layers.
    pub fn resolve(&self, sel: &ThemeSelection) -> Result<ResolvedTheme, ThemeError> {
        self.ensure_selectable(sel)?;
        crate::adapter::resolve_documents(&self.documents_for(sel), &sel.mode)
    }

    /// Fail when the selection asks for a mode/density the theme
    /// never declares. Vocabulary is derived from existing keys —
    /// an empty set means "unconstrained" (mode-agnostic theme).
    fn ensure_selectable(&self, sel: &ThemeSelection) -> Result<(), ThemeError> {
        let (mut modes, mut densities) = (Vec::new(), Vec::new());
        for key in self.themes.keys().filter(|k| k.theme == sel.theme) {
            if let Some(m) = &key.mode
                && !modes.contains(m)
            {
                modes.push(m.clone());
            }
            if let Some(d) = &key.density
                && !densities.contains(d)
            {
                densities.push(d.clone());
            }
        }
        for (field, declared, requested) in [
            ("mode", modes, &sel.mode),
            ("density", densities, &sel.density),
        ] {
            if !declared.is_empty() && !declared.contains(requested) {
                return Err(ThemeError::Selection(format!(
                    "theme {:?} declares {field}s {declared:?}; \
                     requested {field} {requested:?} has no document",
                    sel.theme
                )));
            }
        }
        Ok(())
    }

    /// Whether the catalog has every layer a selection needs (base +
    /// mode + density).
    #[must_use]
    pub fn is_complete(&self, sel: &ThemeSelection) -> bool {
        self.documents_for(sel).len() == 3
    }

    /// All known keys (deterministic order).
    pub fn keys(&self) -> impl Iterator<Item = &ThemeKey> {
        self.themes.keys()
    }
}

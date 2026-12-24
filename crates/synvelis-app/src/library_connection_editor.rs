//! Saved-connection editing: app-owned settings authority, per-view drafts,
//! validated atomic publication, and scoped provider rebinding.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ruviform_ui::{
    WindowId,
    dock::ViewInstanceId,
    ipc::{ErrorBody, codes},
    view::ComponentSpec,
};
use serde::Deserialize;
use serde_json::{Value, json};
use synvelis_library::{ProviderId, ProviderRegistry};

use crate::SynvelisApp;
use crate::library_connection_form::{self, DraftKind};
use crate::library_provider::settings::{LibraryConnection, LibraryConnections, SettingsError};

pub(crate) const OP: &str = "syn.library.connections";

type Identify = dyn Fn(&LibraryConnection) -> Result<ProviderId, &'static str>;
type Assemble =
    dyn Fn(&LibraryConnections, Option<&Path>) -> Result<ProviderRegistry, &'static str>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    view_id: String,
    target: String,
    action: String,
    params: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RowId {
    id: ProviderId,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    value: String,
}

fn invalid(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, message)
}
fn unavailable(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::UNAVAILABLE, message)
}
fn storage_error(error: SettingsError) -> ErrorBody {
    match error {
        SettingsError::UnknownSchema => {
            unavailable("Unsupported saved connections version; fix the file and reopen.")
        }
        SettingsError::InvalidFile => {
            unavailable("Invalid saved connections file; it was not overwritten.")
        }
        SettingsError::Io => {
            unavailable("Saved connections could not be read or written; check permissions.")
        }
        SettingsError::ReloadRequired => {
            unavailable("Settings publication needs a reload; reopen before editing.")
        }
        SettingsError::InvalidRow(index, reason) => {
            invalid(format!("Connection row {}: {reason}", index + 1))
        }
    }
}

struct Draft {
    kind: DraftKind,
    baseline: Option<LibraryConnection>,
    name: String,
    source: String,
    mirror: String,
    reference: String,
}

impl Draft {
    fn new(kind: DraftKind) -> Self {
        Self {
            kind,
            baseline: None,
            name: String::new(),
            source: String::new(),
            mirror: String::new(),
            reference: String::new(),
        }
    }

    fn edit(row: LibraryConnection) -> Result<Self, ErrorBody> {
        let (kind, source, mirror, reference) = match &row {
            LibraryConnection::LocalFolder { root, .. } => (
                DraftKind::Local,
                root.to_str()
                    .ok_or_else(|| invalid("Source path cannot be edited as text."))?
                    .to_owned(),
                String::new(),
                String::new(),
            ),
            LibraryConnection::GitRemote {
                remote,
                mirror_root,
                reference,
                ..
            } => (
                DraftKind::Git,
                remote.clone(),
                mirror_root
                    .to_str()
                    .ok_or_else(|| invalid("Mirror path cannot be edited as text."))?
                    .to_owned(),
                reference.clone().unwrap_or_default(),
            ),
        };
        Ok(Self {
            kind,
            name: row.name().to_owned(),
            source,
            mirror,
            reference,
            baseline: Some(row),
        })
    }

    fn row(&self, identify: &Identify) -> Result<LibraryConnection, ErrorBody> {
        let mut row = match self.kind {
            DraftKind::Local => LibraryConnection::LocalFolder {
                id: ProviderId::new(0),
                name: self.name.clone(),
                root: PathBuf::from(&self.source),
            },
            DraftKind::Git => LibraryConnection::GitRemote {
                id: ProviderId::new(0),
                name: self.name.clone(),
                remote: self.source.clone(),
                mirror_root: PathBuf::from(&self.mirror),
                reference: (!self.reference.is_empty()).then(|| self.reference.clone()),
            },
        };
        // Validate before asking the native assembler to inspect a source.
        LibraryConnections {
            connections: vec![row.clone()],
            last_selected_id: None,
        }
        .validate()
        .map_err(storage_error)?;
        let id = identify(&row).map_err(invalid)?;
        match &mut row {
            LibraryConnection::LocalFolder { id: slot, .. }
            | LibraryConnection::GitRemote { id: slot, .. } => *slot = id,
        }
        Ok(row)
    }
}

/// Only the native composition root supplies authority. Embeddings without
/// it keep their existing read-only Library projection and cannot save
/// arbitrary user settings through this operation.
pub(crate) struct Editor {
    directory: PathBuf,
    disk: Result<Option<LibraryConnections>, SettingsError>,
    identify: Box<Identify>,
    assemble: Box<Assemble>,
    drafts: BTreeMap<ViewInstanceId, Draft>,
    feedback: BTreeMap<ViewInstanceId, String>,
}

impl Editor {
    fn new(directory: PathBuf, identify: Box<Identify>, assemble: Box<Assemble>) -> Self {
        let disk = LibraryConnections::load(&directory);
        Self {
            directory,
            disk,
            identify,
            assemble,
            drafts: BTreeMap::new(),
            feedback: BTreeMap::new(),
        }
    }

    pub(crate) fn forget(&mut self, view: ViewInstanceId) {
        self.drafts.remove(&view);
        self.feedback.remove(&view);
    }

    pub(crate) fn clear_views(&mut self) {
        self.drafts.clear();
        self.feedback.clear();
    }

    pub(crate) fn panel(&self, view: ViewInstanceId) -> ComponentSpec {
        let empty = LibraryConnections::default();
        let (settings, warning) = match &self.disk {
            Ok(saved) => (saved.as_ref().unwrap_or(&empty), String::new()),
            Err(error) => (&empty, storage_error(*error).message),
        };
        let feedback = self
            .feedback
            .get(&view)
            .map_or(warning.as_str(), String::as_str);
        library_connection_form::panel(settings, self.drafts.get(&view).map(|d| d.kind), feedback)
    }

    fn apply(
        &mut self,
        app: &mut SynvelisApp,
        view: ViewInstanceId,
        action: &str,
        params: &Value,
    ) -> Result<(), ErrorBody> {
        let result = self.apply_inner(app, view, action, params);
        if let Err(error) = &result {
            self.feedback.insert(view, error.message.clone());
        }
        result
    }

    fn apply_inner(
        &mut self,
        app: &mut SynvelisApp,
        view: ViewInstanceId,
        action: &str,
        params: &Value,
    ) -> Result<(), ErrorBody> {
        let empty = || params.as_object().is_some_and(serde_json::Map::is_empty);
        let require_empty = || {
            if empty() {
                Ok(())
            } else {
                Err(invalid("Unexpected connection action parameters."))
            }
        };
        let id_param = || {
            serde_json::from_value::<RowId>(params.clone())
                .map(|r| r.id)
                .map_err(|_| invalid("Invalid connection row identity."))
        };
        // A corrupt or externally changed file is never treated as empty.
        let saved = self
            .disk
            .as_ref()
            .map_err(|error| storage_error(*error))?
            .clone()
            .unwrap_or_default();
        let find = |id| {
            saved
                .connections
                .iter()
                .find(|r| r.id() == id)
                .ok_or_else(|| invalid("Saved connection no longer exists."))
        };
        let feedback = match action {
            "new_local" | "new_git" => {
                require_empty()?;
                if self.drafts.contains_key(&view) {
                    return Err(invalid("Save or cancel the current edit first."));
                }
                let kind = if action == "new_local" {
                    DraftKind::Local
                } else {
                    DraftKind::Git
                };
                self.drafts.insert(view, Draft::new(kind));
                "New connection draft; enter fields, then Save or Cancel."
            }
            "edit" => {
                let row = find(id_param()?)?;
                if self.drafts.contains_key(&view) {
                    return Err(invalid("Save or cancel the current edit first."));
                }
                self.drafts.insert(view, Draft::edit(row.clone())?);
                "Editing saved connection. Fields not entered remain unchanged."
            }
            "name" | "source" | "mirror" | "reference" => {
                self.stage_field(view, action, params)?;
                "Field staged in this view only; Save applies the draft."
            }
            "cancel" => {
                require_empty()?;
                self.drafts.remove(&view);
                "Connection draft discarded."
            }
            "save" => {
                require_empty()?;
                self.save_draft(app, view, &saved)?;
                "Saved connection applied."
            }
            "remove" | "set_default" | "clear_default" => {
                if self.drafts.contains_key(&view) {
                    return Err(invalid("Save or cancel the current edit first."));
                }
                let mut next = saved.clone();
                match action {
                    "remove" => {
                        let id = id_param()?;
                        find(id)?;
                        next.connections.retain(|r| r.id() != id);
                        if next.last_selected_id == Some(id) {
                            next.last_selected_id = None;
                        }
                    }
                    "set_default" => {
                        let id = id_param()?;
                        find(id)?;
                        next.last_selected_id = Some(id);
                    }
                    _ => {
                        require_empty()?;
                        next.last_selected_id = None;
                    }
                }
                self.publish(app, &saved, next)?;
                if action == "remove" {
                    "Saved connection removed; source and mirror files kept."
                } else {
                    "Default updated for new Library views only."
                }
            }
            _ => return Err(invalid("Unknown connection action.")),
        };
        self.feedback.insert(view, feedback.into());
        Ok(())
    }

    fn stage_field(
        &mut self,
        view: ViewInstanceId,
        action: &str,
        params: &Value,
    ) -> Result<(), ErrorBody> {
        let field = serde_json::from_value::<Field>(params.clone())
            .map_err(|_| invalid("Invalid connection field."))?;
        if field.value.len() > 4096 || field.value.chars().any(char::is_control) {
            return Err(invalid(
                "Use at most 4096 printable bytes in a connection field.",
            ));
        }
        let draft = self
            .drafts
            .get_mut(&view)
            .ok_or_else(|| invalid("Open a connection draft first."))?;
        match action {
            "name" => draft.name = field.value,
            "source" => draft.source = field.value,
            "mirror" if draft.kind == DraftKind::Git => draft.mirror = field.value,
            "reference" if draft.kind == DraftKind::Git => draft.reference = field.value,
            _ => return Err(invalid("That field does not belong to this connection.")),
        }
        Ok(())
    }

    fn save_draft(
        &mut self,
        app: &mut SynvelisApp,
        view: ViewInstanceId,
        saved: &LibraryConnections,
    ) -> Result<(), ErrorBody> {
        let draft = self
            .drafts
            .get(&view)
            .ok_or_else(|| invalid("No connection draft to save."))?;
        let row = draft.row(self.identify.as_ref())?;
        let mut next = saved.clone();
        if let Some(baseline) = &draft.baseline {
            let index = next
                .connections
                .iter()
                .position(|r| r.id() == baseline.id() && r == baseline)
                .ok_or_else(|| {
                    invalid("This connection changed in another view; cancel and reopen the edit.")
                })?;
            if row.id() != baseline.id() && next.last_selected_id == Some(baseline.id()) {
                next.last_selected_id = None;
            }
            next.connections[index] = row;
        } else {
            next.connections.push(row);
        }
        self.publish(app, saved, next)?;
        self.drafts.remove(&view);
        Ok(())
    }

    fn publish(
        &mut self,
        app: &mut SynvelisApp,
        previous: &LibraryConnections,
        next: LibraryConnections,
    ) -> Result<(), ErrorBody> {
        next.validate().map_err(storage_error)?;
        if LibraryConnections::load(&self.directory) != self.disk {
            return Err(unavailable(
                "Saved connections changed outside this session; reopen before saving.",
            ));
        }
        if next == *previous {
            return Ok(());
        }
        let changed = changed_sources(previous, &next);
        if app.workspace.library().has_active_import_for(&changed) {
            return Err(unavailable(
                "A connection has an import in progress. Wait for its terminal result before changing or removing it.",
            ));
        }
        let backend = app
            .library_backend
            .as_ref()
            .ok_or_else(|| unavailable("Library backend unavailable."))?;
        // Only default selection changed: no provider construction or
        // source I/O; existing selections/pins/jobs remain untouched.
        let prepared = if previous.connections == next.connections {
            None
        } else {
            let candidate = (self.assemble)(&next, app.bundle_path.as_deref().map(Path::new))
                .map_err(invalid)?;
            let mut registry = ProviderRegistry::new();
            for descriptor in candidate.list() {
                let provider = if changed.contains(&descriptor.id) {
                    candidate.get(&descriptor.id)
                } else {
                    backend
                        .registry
                        .get(&descriptor.id)
                        .or_else(|| candidate.get(&descriptor.id))
                }
                .ok_or_else(|| unavailable("Could not prepare connection registry."))?;
                registry
                    .register(descriptor, provider)
                    .map_err(|_| unavailable("Could not prepare connection registry."))?;
            }
            Some(synvelis_workspace::LibraryBackend {
                registry: Arc::new(registry),
                principal: backend.principal.clone(),
                cache: backend.cache.clone(),
            })
        };
        // No live registry or default changes before a successful atomic
        // save; ambiguous publication needs an explicit reload.
        next.save(&self.directory).map_err(storage_error)?;
        if let Some(backend) = prepared {
            app.workspace
                .library_mut()
                .replace_connection_backend(backend.clone(), &changed);
            app.library_backend = Some(backend);
        }
        app.set_library_startup_preferences(next.selected_id(), None);
        self.disk = Ok(Some(next));
        Ok(())
    }
}

// Name-only edits preserve the live provider object. Changing a mirror
// (even at the same logical remote/ref) invalidates its view-local pins.
fn changed_sources(
    before: &LibraryConnections,
    after: &LibraryConnections,
) -> BTreeSet<ProviderId> {
    before
        .connections
        .iter()
        .filter_map(|old| {
            let unchanged = after
                .connections
                .iter()
                .find(|r| r.id() == old.id())
                .is_some_and(|new| match (old, new) {
                    (
                        LibraryConnection::LocalFolder { root: a, .. },
                        LibraryConnection::LocalFolder { root: b, .. },
                    ) => a == b,
                    (
                        LibraryConnection::GitRemote {
                            remote: a,
                            mirror_root: am,
                            reference: ar,
                            ..
                        },
                        LibraryConnection::GitRemote {
                            remote: b,
                            mirror_root: bm,
                            reference: br,
                            ..
                        },
                    ) => {
                        a == b
                            && am == bm
                            && ar.as_deref().unwrap_or("HEAD") == br.as_deref().unwrap_or("HEAD")
                    }
                    _ => false,
                });
            (!unchanged).then_some(old.id())
        })
        .collect()
}

impl SynvelisApp {
    /// Install the local-user settings editor with the native composition
    /// root's validated provider identity/registry constructors. A missing
    /// settings file remains absent until an explicit successful Save.
    pub fn install_library_connection_editor(
        &mut self,
        directory: PathBuf,
        identify: impl Fn(&LibraryConnection) -> Result<ProviderId, &'static str> + 'static,
        assemble: impl Fn(&LibraryConnections, Option<&Path>) -> Result<ProviderRegistry, &'static str>
        + 'static,
    ) {
        self.library_connection_editor = Some(Editor::new(
            directory,
            Box::new(identify),
            Box::new(assemble),
        ));
    }

    pub(crate) fn call_library_connections(
        &mut self,
        raw: &Value,
        origin: Option<WindowId>,
    ) -> Result<Value, ErrorBody> {
        let request: Request = serde_json::from_value(raw.clone())
            .map_err(|_| invalid("Invalid connection action."))?;
        if request.target != library_connection_form::TARGET {
            return Err(invalid("Invalid connection action target."));
        }
        let (view_name, view) = self
            .library_view_instance(&json!({"view_id": request.view_id}))
            .map_err(|_| invalid("Connection actions require a registered Library view."))?;
        let Some(window) = origin else {
            return Err(unavailable(
                "Saved connections require an attached native Library view.",
            ));
        };
        if !self
            .ui
            .controls
            .view_state(&view_name)
            .is_some_and(|(w, _, attached)| attached && w == Some(window.to_string().as_str()))
        {
            return Err(unavailable(
                "Saved connections require the owning Library window.",
            ));
        }
        let Some(mut editor) = self.library_connection_editor.take() else {
            return Err(unavailable("Saved connection authority unavailable."));
        };
        let result = editor.apply(self, view, &request.action, &request.params);
        self.library_connection_editor = Some(editor);
        result.map(|()| json!({"status":"applied"}))
    }
}

//! Native Project tab: submit complete paths through the app's bundle authority.
use std::path::Path;

use ruviform_ui::ipc::{ErrorBody, codes};
use ruviform_ui::view::{
    A11ySpec, ComponentKey, ComponentSpec, ComponentVisualState, InputSpec, InputValueSpec,
    LabelSpec,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::SynvelisApp;
use crate::error::AppError;

pub(crate) const TARGET: &str = "synvelis.project.bundle";
pub(crate) const OP: &str = "syn.project.bundle_action";

#[derive(Default)]
pub(crate) struct BundleForm {
    next_name: Option<String>,
}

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
struct Name {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BundlePath {
    path: String,
}

fn invalid(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, message)
}

fn check_absolute(path: &str) -> Result<&Path, ErrorBody> {
    let absolute = Path::new(path);
    if !absolute.is_absolute() || path.chars().any(char::is_control) {
        return Err(invalid("Enter an absolute bundle directory path."));
    }
    Ok(absolute)
}

impl BundleForm {
    pub(crate) const fn new() -> Self {
        Self { next_name: None }
    }

    pub(crate) fn apply(&mut self, app: &mut SynvelisApp, raw: &Value) -> Result<Value, ErrorBody> {
        let result = self.apply_inner(app, raw);
        let feedback = match &result {
            Ok((_, feedback)) => feedback.clone(),
            Err(error) => error.message.clone(),
        };
        app.main_screen_cell().borrow_mut().bundle_feedback = feedback;
        result.map(|(info, _)| json!({ "status": "applied", "project": info }))
    }

    fn apply_inner(
        &mut self,
        app: &mut SynvelisApp,
        raw: &Value,
    ) -> Result<(Value, String), ErrorBody> {
        let request: Request = serde_json::from_value(raw.clone())
            .map_err(|e| invalid(format!("Invalid bundle action: {e}")))?;
        if request.target != TARGET || request.view_id != crate::screens::main_view_id() {
            return Err(invalid("Project bundle controls belong to the main view."));
        }
        let open = request.action == "open";
        if request.action == "name" {
            let Name { name } = serde_json::from_value(request.params)
                .map_err(|e| invalid(format!("Invalid project name: {e}")))?;
            let name = name.trim();
            if name.chars().count() > 256 || name.chars().any(char::is_control) {
                return Err(invalid(
                    "Use a project name of at most 256 printable characters.",
                ));
            }
            self.next_name = (!name.is_empty()).then(|| name.to_owned());
            return Ok((
                app.project_info(),
                self.next_name.as_ref().map_or_else(
                    || "New project name cleared.".to_owned(),
                    |name| format!("Next new project: {name}"),
                ),
            ));
        }
        if !open && request.action != "new" {
            return Err(invalid("Unknown project bundle action."));
        }
        let BundlePath { path } = serde_json::from_value(request.params)
            .map_err(|e| invalid(format!("Invalid project path: {e}")))?;
        let destination = check_absolute(&path)?;
        let reasons = app.close_veto_reasons();
        if !reasons.is_empty() {
            return Err(invalid(format!(
                "Save edits and stop recording before switching projects ({})",
                reasons.join(", ")
            )));
        }
        app.ensure_project_import_idle()
            .map_err(AppError::into_body)?;
        let (info, verb) = if open {
            if !destination.join("HEAD").is_file() || !destination.join("snapshots").is_dir() {
                return Err(invalid(
                    "Open requires an existing project bundle with HEAD.",
                ));
            }
            (
                app.project_open(&path).map_err(AppError::into_body)?,
                "Opened",
            )
        } else {
            // Atomically reserve a new directory, not a check-then-reuse of an
            // existing bundle or an unrelated directory. Never delete artifacts
            // after a partial write: the app store owns any recovery.
            std::fs::create_dir(destination).map_err(|e| {
                invalid(format!(
                    "New requires a nonexistent directory under an existing parent: {e}"
                ))
            })?;
            let info = app
                .project_new(&path, self.next_name.as_deref())
                .map_err(AppError::into_body)?;
            self.next_name = None;
            (info, "Created")
        };
        let name = info
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("project");
        let feedback = format!("{verb} {name}");
        Ok((info, feedback))
    }
}

fn input(action: &str, label: &str, param: &str) -> ComponentSpec {
    ComponentSpec::Input(InputSpec {
        key: ComponentKey(format!("bundle.{action}")),
        label: label.to_owned(),
        target: TARGET.to_owned(),
        action: action.to_owned(),
        param: param.to_owned(),
        value: InputValueSpec::Text,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

pub(crate) fn entries(feedback: &str) -> Vec<ComponentSpec> {
    vec![
        input("open", "Open project bundle (absolute path; Enter)", "path"),
        input("name", "New project name (optional; Enter to set)", "name"),
        input(
            "new",
            "Create project bundle (new absolute directory; Enter)",
            "path",
        ),
        ComponentSpec::Label(LabelSpec {
            key: ComponentKey::from("bundle.status"),
            text: feedback.to_owned(),
            visual: ComponentVisualState::default(),
            a11y: A11ySpec::default(),
        }),
    ]
}

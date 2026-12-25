//! Mounted removal review reuses the Project writer and stable mapping IDs.
//! It never changes a device grant or retargets a running Learn.
use ruviform_ui::{ipc::ErrorBody, view::ComponentSpec};
use serde_json::Value;
use synvelis_project::{Command, ProjectOp};

use crate::{SynvelisApp, screens::panel};

use super::{Delivery, Screen, active_id, button, label, rejected, row, selectable, table};

const TABLE: &str = "controller.learn.unlearn-mappings";
const REVIEW: &str = "controller.learn.unlearn-review";
const CONFIRM: &str = "controller.learn.unlearn-confirm";
const CANCEL: &str = "controller.learn.unlearn-cancel";
const COLUMNS: &[&str] = &[
    "Mapping",
    "Source slot",
    "Input",
    "Fixed target",
    "Selection",
];

pub(super) fn owns_control(control: &str) -> bool {
    matches!(control, TABLE | CONFIRM | CANCEL)
}

pub(super) fn valid_action(control: &str, action: &str, params: Option<&Value>) -> bool {
    match (control, action, params) {
        (TABLE, "select", Some(Value::Object(params))) => {
            params.len() == 1 && params.get("row").is_some_and(Value::is_u64)
        }
        (CONFIRM, "unlearn-confirm", None) | (CANCEL, "unlearn-cancel", None) => true,
        _ => false,
    }
}

impl Screen {
    fn can_review_removal(&self, app: &SynvelisApp) -> bool {
        self.pending.is_none() && active_id(&app.controller_learn_progress()).is_none()
    }

    pub(super) fn apply_unlearn(
        &mut self,
        app: &mut SynvelisApp,
        delivery: &Delivery,
    ) -> Result<(), ErrorBody> {
        match (
            delivery.control.as_str(),
            delivery.action.as_str(),
            delivery.params.as_ref(),
        ) {
            (TABLE, "select", Some(Value::Object(params)))
                if params.len() == 1 && self.can_review_removal(app) =>
            {
                let basis = self.basis.as_ref().expect("current mounted basis");
                let id = basis
                    .mappings
                    .get(row(params)?)
                    .ok_or_else(|| rejected("Select a listed mapping."))?;
                self.unlearn = Some(
                    app.workspace()
                        .session()
                        .project()
                        .control
                        .controller_mappings
                        .get(id)
                        .cloned()
                        .ok_or_else(|| rejected("Mapping no longer exists."))?,
                );
                self.notice.clear();
            }
            (CANCEL, "unlearn-cancel", None) if self.unlearn.is_some() => {
                self.unlearn = None;
                self.notice = "Unlearn cancelled; mapping unchanged.".into();
            }
            (CONFIRM, "unlearn-confirm", None) if self.can_review_removal(app) => {
                let expected = self
                    .unlearn
                    .clone()
                    .ok_or_else(|| rejected("Select and review a mapping first."))?;
                let revision = self.basis.as_ref().expect("current mounted basis").revision;
                let mapping_id = expected.id;
                let session = app.workspace_mut().session_mut();
                let revision = session
                    .controller_mut()
                    .apply(Command {
                        expected_revision: revision,
                        op: ProjectOp::RemoveControllerMapping {
                            mapping_id,
                            expected,
                        },
                    })
                    .map_err(|error| rejected(error.to_string()))?;
                session.notify_committed_change();
                self.unlearn = None;
                self.notice = format!(
                    "Mapping {} removed (revision {}).",
                    mapping_id.to_tagged(),
                    revision.0
                );
            }
            _ => return Err(rejected("The mapping removal review is not available.")),
        }
        Ok(())
    }

    pub(super) fn unlearn_projection(
        &self,
        app: &SynvelisApp,
        current_mount: bool,
    ) -> ComponentSpec {
        let mut children = Vec::new();
        if current_mount && self.can_review_removal(app) {
            let basis = self.basis.as_ref().expect("current mounted basis");
            let control = &app.workspace().session().project().control;
            let rows = basis
                .mappings
                .iter()
                .map(|id| {
                    let mapping = &control.controller_mappings[id];
                    vec![
                        mapping.id.to_tagged(),
                        mapping.source.to_tagged(),
                        super::super::address(mapping.cc),
                        mapping.target.to_tagged(),
                        if self.unlearn.as_ref() == Some(mapping) {
                            "Selected".into()
                        } else {
                            String::new()
                        },
                    ]
                })
                .collect();
            children.push(selectable(
                TABLE,
                "Select mapping to review removal",
                COLUMNS,
                rows,
                &self.action_target(),
            ));
            if let Some(mapping) = &self.unlearn {
                children.push(label(
                    REVIEW,
                    format!(
                        "Remove mapping {}: {} / {} → {}? Other mappings remain.",
                        mapping.id.to_tagged(),
                        mapping.source.to_tagged(),
                        super::super::address(mapping.cc),
                        mapping.target.to_tagged()
                    ),
                ));
                children.extend([
                    button(
                        "unlearn-confirm",
                        "Unlearn selected mapping",
                        &self.action_target(),
                    ),
                    button("unlearn-cancel", "Cancel removal", &self.action_target()),
                ]);
            } else {
                children.push(label(
                    REVIEW,
                    format!(
                        "Select an authored mapping to review removal ({} / {}).",
                        basis.mappings.len(),
                        control.controller_mappings.len()
                    ),
                ));
            }
        } else {
            children.extend([
                table(
                    TABLE,
                    "Select mapping to review removal",
                    COLUMNS,
                    Vec::new(),
                ),
                label(
                    REVIEW,
                    "Unlearn requires a current mounted view and no active Learn.".into(),
                ),
            ]);
        }
        panel(
            "controller.learn.unlearn-panel",
            Some("Unlearn mapping"),
            children,
        )
    }
}

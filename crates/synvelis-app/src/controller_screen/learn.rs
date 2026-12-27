//! The mounted Learn panel owns only view selection and its exact App Learn
//! review. Actual MIDI observations, mapping writes and Undo remain with
//! the existing controller App owner.

mod output;
mod unlearn;

use std::{cell::RefCell, rc::Rc};

use ruviform_ui::{
    WindowId,
    ipc::{ErrorBody, codes},
    view::{
        A11ySpec, ButtonSpec, ComponentKey, ComponentSpec, ComponentVisualState, TableSelectionSpec,
    },
};
use serde_json::{Value, json};
use synvelis_project::{
    ControllerMapping, ControllerMappingId, ControllerSourceId, MASTER_FADER_RAW,
    ParameterTargetId, ProjectRevision, controller::ProjectBaselineIdentity,
};

use crate::{
    SynvelisApp,
    controller_input::{
        ControllerLearnChoice, ControllerLearnId, ControllerLearnProgress, ControllerLearnReview,
        ControllerSlotStatus,
    },
    screens::{main_view_id, panel},
};

use super::{ROW_LIMIT, label, table};

pub(crate) const OP: &str = "syn.control.controller-map.mounted";
const TARGET: &str = "synvelis.controller-map.";
const SOURCES: &str = "controller.learn.sources";
const TARGETS: &str = "controller.learn.targets";
const SOURCE_COLUMNS: &[&str] = &["ID", "Source", "Input observation", "Selection"];
const TARGET_COLUMNS: &[&str] = &["ID", "Parameter", "Kind", "Selection"];

pub(crate) fn owns_target(value: &str) -> bool {
    value.starts_with(TARGET)
}

/// The existing view wire admits only the mounted Learn control shapes.
/// This does not select a device or confirm a mapping.
pub(crate) fn valid_action(
    target: &str,
    control: &str,
    action: &str,
    params: Option<&Value>,
) -> bool {
    if target.strip_prefix(TARGET).is_none_or(|serial| {
        serial.starts_with('0')
            || !serial.bytes().all(|byte| byte.is_ascii_digit())
            || serial.parse::<u64>().is_err()
    }) {
        return false;
    }
    match (action, params) {
        ("select", Some(Value::Object(params))) if matches!(control, SOURCES | TARGETS) => {
            params.len() == 1 && params.get("row").is_some_and(Value::is_u64)
        }
        (action @ ("begin" | "cancel" | "confirm" | "replace"), None) => {
            control == format!("controller.learn.{action}")
        }
        _ => {
            unlearn::valid_action(control, action, params)
                || output::valid_action(control, action, params)
        }
    }
}

fn rejected(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, message)
}

pub(crate) type Inbox = Rc<RefCell<Option<Delivery>>>;

pub(crate) struct Delivery {
    pub(crate) window: WindowId,
    pub(crate) generation: u32,
    pub(crate) target: String,
    pub(crate) control: String,
    pub(crate) action: String,
    pub(crate) params: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Mount {
    window: String,
    generation: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Basis {
    mount: Mount,
    baseline: ProjectBaselineIdentity,
    revision: ProjectRevision,
    sources: Vec<ControllerSourceId>,
    targets: Vec<ParameterTargetId>,
    mappings: Vec<ControllerMappingId>,
}

impl Basis {
    fn current(app: &SynvelisApp) -> Option<Self> {
        let mount = app.controller_learn_mount()?;
        let session = app.workspace().session();
        let control = &session.project().control;
        let mut targets: Vec<_> = control.targets.keys().copied().take(ROW_LIMIT).collect();
        // The structural Master Fader sorts after issued IDs; keep it
        // reachable in a bounded view just as the Mixer does.
        let master = ParameterTargetId::new(MASTER_FADER_RAW);
        if control.targets.contains_key(&master) && !targets.contains(&master) {
            if targets.len() == ROW_LIMIT {
                targets.pop();
            }
            targets.push(master);
        }
        Some(Self {
            mount,
            baseline: session.controller().baseline_identity(),
            revision: session.revision(),
            sources: control
                .controller_sources
                .keys()
                .copied()
                .take(ROW_LIMIT)
                .collect(),
            targets,
            mappings: control
                .controller_mappings
                .keys()
                .copied()
                .take(ROW_LIMIT)
                .collect(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Pending {
    id: ControllerLearnId,
    source: ControllerSourceId,
    target: ParameterTargetId,
    review: Option<ControllerLearnReview>,
}

#[derive(Default)]
pub(crate) struct Screen {
    basis: Option<Basis>,
    source: Option<ControllerSourceId>,
    target: Option<ParameterTargetId>,
    pending: Option<Pending>,
    unlearn: Option<ControllerMapping>,
    output: output::Screen,
    serial: u64,
    exhausted: bool,
    notice: String,
}

impl Screen {
    fn bump(&mut self) {
        if let Some(next) = self.serial.checked_add(1) {
            self.serial = next;
        } else {
            self.exhausted = true;
        }
    }

    fn action_target(&self) -> String {
        format!("{TARGET}{}", self.serial)
    }

    fn cancel_owned(&mut self, app: &mut SynvelisApp) {
        if let Some(pending) = self.pending.take()
            && active_id(&app.controller_learn_progress()) == Some(pending.id)
        {
            // On a lost clock or stale revision the existing owner may
            // already be retiring. Do not turn a failed cancel into an
            // apparent successful edit or cancel another App Learn.
            self.notice = match app.cancel_controller_learn(pending.id) {
                Ok(()) => "Learn cancelled with view/context change".into(),
                Err(error) => error.to_string(),
            };
        }
    }

    fn synchronize_basis(&mut self, app: &mut SynvelisApp) {
        let next = Basis::current(app);
        if self.basis == next {
            return;
        }
        self.cancel_owned(app);
        self.unlearn = None;
        let same_owner = self
            .basis
            .as_ref()
            .zip(next.as_ref())
            .is_some_and(|(old, new)| old.mount == new.mount && old.baseline == new.baseline);
        if !same_owner {
            self.source = None;
            self.target = None;
        }
        self.output.retire_context(
            same_owner,
            next.as_ref().map_or(&[], |b| b.sources.as_slice()),
        );
        self.source = self.source.filter(|id| {
            next.as_ref()
                .is_some_and(|basis| basis.sources.contains(id))
        });
        self.target = self.target.filter(|id| {
            next.as_ref()
                .is_some_and(|basis| basis.targets.contains(id))
        });
        self.basis = next;
        self.bump();
    }

    fn observe(&mut self, app: &mut SynvelisApp) {
        self.synchronize_basis(app);
        if self.output.observe(app) {
            self.bump();
        }
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        match app.controller_learn_progress() {
            ControllerLearnProgress::Armed(id) if id == pending.id => {}
            ControllerLearnProgress::Candidate(id) if id == pending.id => {
                match app.review_controller_learn(id) {
                    Ok(review)
                        if review.source() == pending.source
                            && review.target() == pending.target =>
                    {
                        if pending.review.as_ref() != Some(&review) {
                            pending.review = Some(review);
                            self.bump();
                        }
                    }
                    Ok(_) => {
                        self.cancel_owned(app);
                        self.notice = "Learn target changed; start again".into();
                        self.bump();
                    }
                    Err(error) => {
                        let message = error.to_string();
                        if pending.review.take().is_some() || self.notice != message {
                            self.notice = message;
                            self.bump();
                        }
                    }
                }
            }
            status => {
                self.pending = None;
                self.notice = format!("Learn ended: {status:?}");
                self.bump();
            }
        }
    }

    fn apply(&mut self, app: &mut SynvelisApp, delivery: &Delivery) -> Result<Value, ErrorBody> {
        self.observe(app);
        if self.exhausted || delivery.target != self.action_target() || self.basis.is_none() {
            return Err(rejected(
                "Controller Map changed; use its current controls.",
            ));
        }
        if output::owns_control(&delivery.control) {
            return self.apply_output(app, delivery);
        }
        if self.output.is_open() {
            return Err(rejected(
                "Return to controller mappings before using Learn or Unlearn.",
            ));
        }
        if unlearn::owns_control(&delivery.control) {
            self.apply_unlearn(app, delivery)?;
        } else {
            self.apply_learn(app, delivery)?;
        }
        self.bump();
        self.synchronize_basis(app);
        Ok(json!({"status": "applied"}))
    }

    fn apply_output(
        &mut self,
        app: &mut SynvelisApp,
        delivery: &Delivery,
    ) -> Result<Value, ErrorBody> {
        let learn_idle =
            self.pending.is_none() && active_id(&app.controller_learn_progress()).is_none();
        let basis = self.basis.as_ref().expect("mounted basis");
        let result = self.output.apply(app, delivery, &basis.sources, learn_idle);
        // A failed explicit refresh may already have retired old outputs.
        // Recompute the view instead of leaving a stale usable command.
        self.bump();
        self.synchronize_basis(app);
        result.map(|()| json!({"status": "applied"}))
    }

    pub(super) fn output_launcher(&self, app: &SynvelisApp) -> Option<ComponentSpec> {
        if self.exhausted
            || self.basis.is_none()
            || self.basis != Basis::current(app)
            || self.pending.is_some()
            || active_id(&app.controller_learn_progress()).is_some()
        {
            return None;
        }
        self.output.launcher(&self.action_target())
    }

    pub(super) fn output_page(&self, app: &SynvelisApp) -> Option<ComponentSpec> {
        let basis = self.basis.as_ref()?;
        if self.exhausted || self.basis != Basis::current(app) {
            return None;
        }
        self.output
            .projection(app, &basis.sources, &self.action_target())
    }

    fn apply_learn(&mut self, app: &mut SynvelisApp, delivery: &Delivery) -> Result<(), ErrorBody> {
        let action = delivery.action.as_str();
        let key = delivery.control.as_str();
        match (action, key, delivery.params.as_ref()) {
            ("select", SOURCES, Some(Value::Object(params)))
                if self.pending.is_none() && params.len() == 1 =>
            {
                let basis = self.basis.as_ref().expect("mounted basis");
                self.source = Some(
                    *basis
                        .sources
                        .get(row(params)?)
                        .ok_or_else(|| rejected("Select a listed source slot."))?,
                );
                self.notice.clear();
            }
            ("select", TARGETS, Some(Value::Object(params)))
                if self.pending.is_none() && params.len() == 1 =>
            {
                let basis = self.basis.as_ref().expect("mounted basis");
                self.target = Some(
                    *basis
                        .targets
                        .get(row(params)?)
                        .ok_or_else(|| rejected("Select a listed parameter."))?,
                );
                self.notice.clear();
            }
            ("begin", "controller.learn.begin", None) if self.pending.is_none() => {
                let source = self
                    .source
                    .ok_or_else(|| rejected("Select a source slot."))?;
                let target = self
                    .target
                    .ok_or_else(|| rejected("Select a fixed target."))?;
                let id = app
                    .begin_controller_learn(source, target)
                    .map_err(|error| rejected(error.to_string()))?;
                self.unlearn = None;
                self.pending = Some(Pending {
                    id,
                    source,
                    target,
                    review: None,
                });
                self.notice = "Waiting for a qualified CC on the selected source.".into();
            }
            ("cancel", "controller.learn.cancel", None) => {
                let id = self
                    .pending
                    .as_ref()
                    .ok_or_else(|| rejected("No pending Learn."))?
                    .id;
                app.cancel_controller_learn(id)
                    .map_err(|error| rejected(error.to_string()))?;
                self.pending = None;
                self.notice = "Learn cancelled; mapping unchanged.".into();
            }
            (
                action @ ("confirm" | "replace"),
                "controller.learn.confirm" | "controller.learn.replace",
                None,
            ) if key == format!("controller.learn.{action}") => {
                let review = self
                    .pending
                    .as_ref()
                    .and_then(|pending| pending.review.as_ref())
                    .ok_or_else(|| rejected("No current Learn review."))?;
                let choice = match (action, review.conflict()) {
                    ("confirm", None) => ControllerLearnChoice::Create,
                    ("replace", Some(existing)) => ControllerLearnChoice::Replace(existing.clone()),
                    _ => return Err(rejected("Choose the displayed mapping action.")),
                };
                let applied = app
                    .confirm_controller_learn(review, choice)
                    .map_err(|error| rejected(error.to_string()))?;
                self.pending = None;
                self.notice = format!(
                    "Mapping {} saved (revision {}).",
                    applied.mapping.to_tagged(),
                    applied.revision.0
                );
            }
            _ => return Err(rejected("The Learn action is not available.")),
        }
        Ok(())
    }

    pub(super) fn projection(&self, app: &SynvelisApp) -> ComponentSpec {
        let mut children = vec![label("controller.learn.notice", self.notice.clone())];
        let current = Basis::current(app);
        let current_mount = !self.exhausted && self.basis == current && self.basis.is_some();
        if !current_mount {
            // Keep stable regions mounted across project/view retirement,
            // but do not retain any selectable row or actionable control.
            children.extend([
                label(
                    "controller.learn.status",
                    "Learn controls require the current mounted main view.".into(),
                ),
                table(SOURCES, "Learn source slot", SOURCE_COLUMNS, Vec::new()),
                table(TARGETS, "Learn fixed parameter", TARGET_COLUMNS, Vec::new()),
                label(
                    "controller.learn.unavailable",
                    "Attach the current main view to choose a source and parameter.".into(),
                ),
            ]);
        } else if let Some(pending) = &self.pending {
            children.extend(self.pending_controls(pending));
        } else {
            children.extend(self.selection_controls(app));
        }
        children.push(self.unlearn_projection(app, current_mount));
        panel("controller.learn", Some("MIDI Learn"), children)
    }

    fn selection_controls(&self, app: &SynvelisApp) -> Vec<ComponentSpec> {
        let basis = self.basis.as_ref().expect("mounted basis");
        let control = &app.workspace().session().project().control;
        let target = self.action_target();
        let source_rows = basis
            .sources
            .iter()
            .map(|id| {
                let source = &control.controller_sources[id];
                vec![
                    source.id.to_tagged(),
                    source.name.clone(),
                    match app.controller_slot_status(source.id) {
                        ControllerSlotStatus::Connected { backend, info } => {
                            format!("Open input: {} ({backend}:{})", info.name, info.id)
                        }
                        ControllerSlotStatus::Blocked(reason) => format!("Blocked: {reason:?}"),
                        _ => "No open input handle".into(),
                    },
                    if Some(source.id) == self.source {
                        "Selected".into()
                    } else {
                        String::new()
                    },
                ]
            })
            .collect();
        let target_rows = basis
            .targets
            .iter()
            .map(|id| {
                let parameter = &control.targets[id];
                vec![
                    id.to_tagged(),
                    parameter.name.clone(),
                    if parameter.is_readonly() {
                        "Read-only".into()
                    } else {
                        "Writable".into()
                    },
                    if Some(*id) == self.target {
                        "Selected".into()
                    } else {
                        String::new()
                    },
                ]
            })
            .collect();
        let mut controls = vec![
            label(
                "controller.learn.status",
                format!(
                    "Select source and target ({} / {} slots, {} / {} parameters).",
                    basis.sources.len(),
                    control.controller_sources.len(),
                    basis.targets.len(),
                    control.targets.len()
                ),
            ),
            selectable(
                SOURCES,
                "Learn source slot",
                SOURCE_COLUMNS,
                source_rows,
                &target,
            ),
            selectable(
                TARGETS,
                "Learn fixed parameter",
                TARGET_COLUMNS,
                target_rows,
                &target,
            ),
        ];
        let blockers = self.begin_blockers(app);
        if blockers.is_empty() {
            controls.push(button("begin", "Begin MIDI Learn", &target));
        } else {
            controls.push(label("controller.learn.unavailable", blockers.join(" ")));
        }
        controls
    }

    // Only project current App facts. A missing open handle is not proof
    // of a permission denial or an available device.
    fn begin_blockers(&self, app: &SynvelisApp) -> Vec<String> {
        let mut reasons = Vec::new();
        match self.source.map(|id| app.controller_slot_status(id)) {
            None => reasons.push("Select a source slot.".into()),
            Some(ControllerSlotStatus::Unknown) => {
                reasons.push("Selected source no longer exists.".into());
            }
            Some(ControllerSlotStatus::Unbound) => {
                reasons.push("Selected source has no open input handle.".into());
            }
            Some(ControllerSlotStatus::Blocked(reason)) => {
                reasons.push(format!("Selected input blocked: {reason:?}."));
            }
            Some(ControllerSlotStatus::Connected { .. }) => {}
        }
        let control = &app.workspace().session().project().control;
        match self.target {
            None => reasons.push("Select a fixed parameter.".into()),
            Some(id) => match control.targets.get(&id) {
                None => reasons.push("Selected target no longer exists.".into()),
                Some(target) if target.is_readonly() => {
                    reasons.push("Selected parameter is read-only.".into());
                }
                Some(_) => {}
            },
        }
        if app.controller_observed_clock().is_none() {
            reasons.push("No observed device clock.".into());
        }
        if active_id(&app.controller_learn_progress()).is_some() {
            reasons.push("Another Learn is active; finish it before beginning a new one.".into());
        }
        reasons
    }

    fn pending_controls(&self, pending: &Pending) -> Vec<ComponentSpec> {
        let target = self.action_target();
        let mut controls = vec![
            label(
                "controller.learn.status",
                format!(
                    "Fixed source {} → target {}",
                    pending.source.to_tagged(),
                    pending.target.to_tagged()
                ),
            ),
            button("cancel", "Cancel Learn", &target),
        ];
        if let Some(review) = &pending.review {
            controls.push(label(
                "controller.learn.review",
                format!(
                    "Observed {} (value {})",
                    super::address(review.address()),
                    review.value()
                ),
            ));
            if let Some(existing) = review.conflict() {
                controls.push(label(
                    "controller.learn.conflict",
                    format!(
                        "Existing mapping {} → {}. Replace explicitly to retarget.",
                        existing.id.to_tagged(),
                        existing.target.to_tagged()
                    ),
                ));
                controls.push(button("replace", "Replace existing mapping", &target));
            } else {
                controls.push(button("confirm", "Confirm new mapping", &target));
            }
        }
        controls
    }
}

fn active_id(status: &ControllerLearnProgress) -> Option<ControllerLearnId> {
    match status {
        ControllerLearnProgress::Armed(id) | ControllerLearnProgress::Candidate(id) => Some(*id),
        _ => None,
    }
}

fn row(params: &serde_json::Map<String, Value>) -> Result<usize, ErrorBody> {
    params
        .get("row")
        .and_then(Value::as_u64)
        .and_then(|row| usize::try_from(row).ok())
        .ok_or_else(|| rejected("Select one listed row."))
}

fn selectable(
    key: &str,
    title: &str,
    columns: &[&str],
    rows: Vec<Vec<String>>,
    target: &str,
) -> ComponentSpec {
    let ComponentSpec::Table(mut spec) = table(key, title, columns, rows) else {
        unreachable!("table helper")
    };
    spec.selection = Some(TableSelectionSpec {
        target: target.into(),
    });
    ComponentSpec::Table(spec)
}

fn button(action: &str, text: &str, target: &str) -> ComponentSpec {
    ComponentSpec::Button(ButtonSpec {
        key: ComponentKey(format!("controller.learn.{action}")),
        label: text.into(),
        target: target.into(),
        action: action.into(),
        params: None,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec {
            label: Some(text.into()),
            ..A11ySpec::default()
        },
    })
}

impl SynvelisApp {
    fn controller_learn_mount(&self) -> Option<Mount> {
        self.ui
            .controls
            .view_state(&main_view_id())
            .and_then(|(window, generation, attached)| {
                window.filter(|_| attached).map(|window| Mount {
                    window: window.into(),
                    generation,
                })
            })
    }

    pub(crate) fn controller_learn_view_before_read(&mut self) {
        let mut screen = std::mem::take(self.controller_learn_screen.get_mut());
        screen.synchronize_basis(self);
        *self.controller_learn_screen.get_mut() = screen;
    }

    pub(crate) fn controller_learn_view_after_read(&mut self) {
        let mut screen = std::mem::take(self.controller_learn_screen.get_mut());
        screen.observe(self);
        *self.controller_learn_screen.get_mut() = screen;
    }

    pub(crate) fn call_controller_learn_screen(
        &mut self,
        params: &Value,
        origin: Option<WindowId>,
    ) -> Result<Value, ErrorBody> {
        if !params.as_object().is_some_and(serde_json::Map::is_empty) {
            return Err(rejected("Learn controls require the attached main view."));
        }
        let mount = self.controller_learn_mount();
        let Some(delivery) = self
            .controller_learn_inbox
            .borrow_mut()
            .take_if(|delivery| {
                Some(delivery.window) == origin
                    && mount
                        == Some(Mount {
                            window: delivery.window.to_string(),
                            generation: delivery.generation,
                        })
            })
        else {
            return Err(rejected("Learn controls require the attached main view."));
        };
        let mut screen = std::mem::take(self.controller_learn_screen.get_mut());
        let result = screen.apply(self, &delivery);
        if let Err(error) = &result {
            screen.notice.clone_from(&error.message);
        }
        *self.controller_learn_screen.get_mut() = screen;
        result
    }
}

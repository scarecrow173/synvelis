//! Runtime-only feedback output setup inside the existing mounted
//! Controller Map authority. Listing and selection never open a port;
//! the explicitly confirmed current opaque choice reaches the App owner.

use ruviform_audio_core::midi_output::MidiOutputEnumerator;
use ruviform_ui::view::{
    A11ySpec, ButtonSpec, ComponentKey, ComponentSpec, ComponentVisualState, SplitSpec,
};
use serde_json::Value;
use synvelis_project::ControllerSourceId;

use crate::{
    SynvelisApp,
    controller_input::{
        ControllerClockWitness, ControllerOutputChoice, ControllerOutputFault, OutputGrantStamp,
    },
};

use super::{Delivery, ROW_LIMIT, label, panel, rejected, row, selectable, table};

// Trusted composition namespace, not a command parameter or display-name
// lookup. The same enumerated trait object is consumed by the App owner.
const BACKEND: &str = "system-midi-feedback";
const SOURCES: &str = "controller.output.sources";
const PORTS: &str = "controller.output.ports";
const SOURCE_COLUMNS: &[&str] = &["Slot ID", "Source", "Output observation", "Selection"];
const PORT_COLUMNS: &[&str] = &[
    "Endpoint ID",
    "Output port",
    "MIDI1 channel voice",
    "Selection",
];

pub(super) fn owns_control(control: &str) -> bool {
    control.starts_with("controller.output.")
}

pub(super) fn valid_action(control: &str, action: &str, params: Option<&Value>) -> bool {
    match (action, params) {
        ("select", Some(Value::Object(params))) if matches!(control, SOURCES | PORTS) => {
            params.len() == 1 && params.get("row").is_some_and(Value::is_u64)
        }
        (
            action @ ("show" | "back" | "list" | "confirm-refresh" | "cancel-refresh" | "connect"
            | "cancel-choice" | "disconnect"),
            None,
        ) => control == format!("controller.output.{action}"),
        _ => false,
    }
}

fn button(action: &str, text: &str, target: &str) -> ComponentSpec {
    ComponentSpec::Button(ButtonSpec {
        key: ComponentKey(format!("controller.output.{action}")),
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

fn fault(reason: &ControllerOutputFault) -> ruviform_ui::ipc::ErrorBody {
    rejected(reason.to_string())
}

struct Selection {
    source: ControllerSourceId,
    index: usize,
    choice: ControllerOutputChoice,
    clock: Option<ControllerClockWitness>,
}

#[derive(Default)]
pub(super) struct Screen {
    provider: Option<Box<dyn MidiOutputEnumerator>>,
    page: bool,
    source: Option<ControllerSourceId>,
    choices: Vec<ControllerOutputChoice>,
    listed: Option<usize>,
    selected: Option<Selection>,
    grants: Vec<OutputGrantStamp>,
    refresh: Option<Vec<OutputGrantStamp>>,
    notice: String,
}

impl Screen {
    fn clear_review(&mut self) {
        self.selected = None;
        self.refresh = None;
    }

    fn clear_catalog(&mut self) {
        self.choices.clear();
        self.listed = None;
        self.clear_review();
    }

    pub(super) fn retire_context(&mut self, same_owner: bool, sources: &[ControllerSourceId]) {
        self.clear_catalog();
        self.source = self.source.filter(|id| same_owner && sources.contains(id));
        if !same_owner {
            self.page = false;
            self.grants.clear();
            self.notice.clear();
        }
        // Grant lifetime belongs to the existing App owner. Window or
        // authored revision changes only retire our unconfirmed UI work.
    }

    pub(super) fn observe(&mut self, app: &SynvelisApp) -> bool {
        if !self.page {
            return false;
        }
        let grants = app.controller_output_grant_stamps();
        if self.grants != grants {
            self.grants = grants;
            if self.selected.is_some() || self.refresh.is_some() {
                self.clear_review();
                self.notice = "Output ownership changed; review a current selection.".into();
            }
            return true;
        }
        if self
            .selected
            .as_ref()
            .and_then(|s| s.clock.as_ref())
            .is_some_and(|previous| {
                !app.controller_output_clock_for_view()
                    .as_ref()
                    .is_some_and(|current| previous.same_owner(current))
            })
        {
            self.selected = None;
            self.notice =
                "Output clock changed; choose again with the current stopped clock.".into();
            return true;
        }
        false
    }

    pub(super) const fn is_open(&self) -> bool {
        self.page
    }

    pub(super) fn launcher(&self, target: &str) -> Option<ComponentSpec> {
        (self.provider.is_some() && !self.page)
            .then(|| button("show", "Configure MIDI feedback output", target))
    }

    pub(super) fn apply(
        &mut self,
        app: &mut SynvelisApp,
        delivery: &Delivery,
        sources: &[ControllerSourceId],
        learn_idle: bool,
    ) -> Result<(), ruviform_ui::ipc::ErrorBody> {
        let result = self.apply_action(app, delivery, sources, learn_idle);
        if let Err(error) = &result {
            self.notice.clone_from(&error.message);
        }
        // Explicit enumeration may retire grants even if it fails. Always
        // show the actual current state; never retry automatically.
        self.grants = app.controller_output_grant_stamps();
        result
    }

    fn apply_action(
        &mut self,
        app: &mut SynvelisApp,
        delivery: &Delivery,
        sources: &[ControllerSourceId],
        learn_idle: bool,
    ) -> Result<(), ruviform_ui::ipc::ErrorBody> {
        let action = delivery.action.as_str();
        let key = delivery.control.as_str();
        let params = delivery.params.as_ref();
        if !valid_action(key, action, params) || self.provider.is_none() {
            return Err(rejected(
                "Feedback output setup requires the configured mounted output provider.",
            ));
        }
        if action == "show" && !self.page && learn_idle {
            self.page = true;
            self.source = None;
            self.clear_catalog();
            self.notice = "Choose a logical slot and explicitly list output ports. No input permission is changed.".into();
            return Ok(());
        }
        if !self.page {
            return Err(rejected("Open the current feedback output page."));
        }
        match (action, key, params) {
            ("back", "controller.output.back", None) => {
                self.retire_context(false, &[]);
            }
            ("select", SOURCES, Some(Value::Object(params))) if self.refresh.is_none() => {
                let source = *sources
                    .get(row(params)?)
                    .ok_or_else(|| fault(&ControllerOutputFault::UnknownSlot))?;
                self.source = Some(source);
                self.selected = None;
                self.notice.clear();
            }
            ("select", PORTS, Some(Value::Object(params))) if self.refresh.is_none() => {
                self.select(app, row(params)?)?;
            }
            ("list", "controller.output.list", None) if self.refresh.is_none() => {
                self.selected = None;
                if self.grants.iter().any(is_system) {
                    self.refresh = Some(self.grants.clone());
                } else {
                    self.list(app)?;
                }
            }
            ("confirm-refresh", "controller.output.confirm-refresh", None) => {
                if self.refresh.as_ref() != Some(&app.controller_output_grant_stamps()) {
                    self.refresh = None;
                    return Err(fault(&ControllerOutputFault::StaleSelection));
                }
                self.list(app)?;
            }
            ("cancel-refresh", "controller.output.cancel-refresh", None)
                if self.refresh.take().is_some() =>
            {
                self.notice = "Refresh cancelled; existing output grants unchanged.".into();
            }
            ("cancel-choice", "controller.output.cancel-choice", None)
                if self.selected.take().is_some() =>
            {
                self.notice = "Connection choice cancelled; no endpoint opened.".into();
            }
            ("connect", "controller.output.connect", None) if self.refresh.is_none() => {
                self.connect(app)?;
            }
            ("disconnect", "controller.output.disconnect", None) if self.refresh.is_none() => {
                self.disconnect(app)?;
            }
            _ => return Err(fault(&ControllerOutputFault::StaleSelection)),
        }
        Ok(())
    }

    fn list(&mut self, app: &mut SynvelisApp) -> Result<(), ruviform_ui::ipc::ErrorBody> {
        self.clear_catalog();
        let provider = self
            .provider
            .as_deref()
            .ok_or_else(|| fault(&ControllerOutputFault::StaleSelection))?;
        let choices = app
            .enumerate_controller_outputs(BACKEND, provider)
            .map_err(|reason| fault(&reason))?;
        self.listed = Some(choices.len());
        self.choices = choices.into_iter().take(ROW_LIMIT).collect();
        self.notice = "Current output endpoints listed; listing opened none.".into();
        Ok(())
    }

    fn source(&self) -> Result<ControllerSourceId, ruviform_ui::ipc::ErrorBody> {
        self.source
            .ok_or_else(|| fault(&ControllerOutputFault::UnknownSlot))
    }

    fn select(
        &mut self,
        app: &SynvelisApp,
        index: usize,
    ) -> Result<(), ruviform_ui::ipc::ErrorBody> {
        let source = self.source()?;
        let choice = self
            .choices
            .get(index)
            .cloned()
            .ok_or_else(|| fault(&ControllerOutputFault::StaleSelection))?;
        self.selected = Some(Selection {
            source,
            index,
            choice,
            clock: app.controller_output_clock_for_view(),
        });
        self.notice = "Output selected. Connect explicitly to permit feedback sends.".into();
        Ok(())
    }

    fn connect(&mut self, app: &mut SynvelisApp) -> Result<(), ruviform_ui::ipc::ErrorBody> {
        let source = self.source()?;
        let selected = self
            .selected
            .as_ref()
            .filter(|selection| {
                selection.source == source
                    && selection.choice.backend() == BACKEND
                    && self.choices.get(selection.index) == Some(&selection.choice)
            })
            .ok_or_else(|| fault(&ControllerOutputFault::StaleSelection))?;
        let current = app
            .controller_output_clock_for_view()
            .ok_or_else(|| fault(&ControllerOutputFault::UntrustedClock))?;
        if !selected
            .clock
            .as_ref()
            .is_some_and(|witness| witness.same_owner(&current))
        {
            return Err(fault(&ControllerOutputFault::UntrustedClock));
        }
        if self.grants.iter().any(|stamp| stamp.slot == source) {
            return Err(fault(&ControllerOutputFault::OccupiedSlot));
        }
        let selected = self.selected.take().expect("checked selection");
        // The owner may consume the port even when open fails. Never
        // offer the old choice again based on metadata.
        self.choices.remove(selected.index);
        app.attach_controller_output(source, &selected.choice)
            .map_err(|reason| fault(&reason))?;
        self.notice =
            "Selected feedback output opened; only current supported feedback may be sent.".into();
        Ok(())
    }

    fn disconnect(&mut self, app: &mut SynvelisApp) -> Result<(), ruviform_ui::ipc::ErrorBody> {
        let source = self.source()?;
        if self.grants != app.controller_output_grant_stamps()
            || !self
                .grants
                .iter()
                .any(|stamp| is_system(stamp) && stamp.slot == source)
            || !app.revoke_controller_output(source)
        {
            return Err(fault(&ControllerOutputFault::StaleGrant));
        }
        self.selected = None;
        self.notice =
            "Selected output disconnected. Input permissions and authored mappings unchanged."
                .into();
        Ok(())
    }

    pub(super) fn projection(
        &self,
        app: &SynvelisApp,
        sources: &[ControllerSourceId],
        target: &str,
    ) -> Option<ComponentSpec> {
        if !self.page {
            return None;
        }
        // Use a single static horizontal split, not a vertical stack of
        // full-width tables and controls. Both the endpoint and its
        // explicit consent remain in the same mounted page and action
        // namespace as the authored logical slot.
        let mut left = vec![
            label(
                "controller.map.status",
                format!(
                    "Project revision {} — MIDI feedback output settings",
                    app.workspace().session().revision().0
                ),
            ),
            label("controller.output.notice", self.notice.clone()),
            button("back", "Back to controller mappings", target),
        ];
        let mut right = Vec::new();
        if self.refresh.is_some() {
            let count = self.grants.iter().filter(|stamp| is_system(stamp)).count();
            right.extend([
                label("controller.output.refresh-review", format!("Refreshing disconnects {count} existing output grant(s) from this backend, even if listing fails. Input handles are not disconnected.")),
                button("confirm-refresh", "Disconnect output grants and refresh", target),
                button("cancel-refresh", "Cancel refresh", target),
            ]);
        } else {
            left.extend(self.slot_controls(app, sources, target));
            right.extend(self.endpoint_controls(app, target));
        }
        Some(ComponentSpec::Split(SplitSpec {
            key: ComponentKey("controller.output".into()),
            axis: ruviform_ui::dock::Axis::Horizontal,
            ratio: 0.45,
            children: vec![
                panel(
                    "controller.output.slot-region",
                    Some("Logical source"),
                    left,
                ),
                panel(
                    "controller.output.endpoint-region",
                    Some("Output endpoint and consent"),
                    right,
                ),
            ],
            visual: ComponentVisualState::default(),
            a11y: A11ySpec {
                label: Some("MIDI feedback output — runtime permission".into()),
                ..A11ySpec::default()
            },
        }))
    }

    fn slot_controls(
        &self,
        app: &SynvelisApp,
        sources: &[ControllerSourceId],
        target: &str,
    ) -> Vec<ComponentSpec> {
        let mut result = vec![
            selectable(
                SOURCES,
                "Authored source slot",
                SOURCE_COLUMNS,
                self.source_rows(app, sources),
                target,
            ),
            button("list", "List / refresh MIDI output endpoints", target),
        ];
        if let Some(source) = self.source
            && self
                .grants
                .iter()
                .any(|stamp| is_system(stamp) && stamp.slot == source)
        {
            result.push(button("disconnect", "Disconnect selected output", target));
        }
        result
    }

    fn endpoint_controls(&self, app: &SynvelisApp, target: &str) -> Vec<ComponentSpec> {
        let mut result = Vec::new();
        if let Some(total) = self.listed {
            result.push(label(
                "controller.output.listed",
                format!(
                    "{} / {total} listed choices available (output only).",
                    self.choices.len()
                ),
            ));
            result.push(selectable(
                PORTS,
                "Current MIDI output endpoints",
                PORT_COLUMNS,
                self.port_rows(),
                target,
            ));
        } else {
            result.push(table(
                PORTS,
                "Current MIDI output endpoints",
                PORT_COLUMNS,
                Vec::new(),
            ));
        }
        if let Some(selected) = &self.selected {
            result.extend(self.review_controls(app, selected, target));
        }
        result
    }

    fn source_rows(&self, app: &SynvelisApp, sources: &[ControllerSourceId]) -> Vec<Vec<String>> {
        let project = app.workspace().session().project();
        sources
            .iter()
            .map(|id| {
                let info = app.controller_output_info(*id);
                let grant = self.grants.iter().find(|stamp| stamp.slot == *id);
                let output = match (info, grant) {
                    (Some(info), _) => format!("Open output: {} ({})", info.name, info.id),
                    (None, Some(_)) => "Previous output awaiting owner retirement".into(),
                    (None, None) => "No output handle".into(),
                };
                vec![
                    id.to_tagged(),
                    project.control.controller_sources[id].name.clone(),
                    output,
                    if Some(*id) == self.source {
                        "Selected".into()
                    } else {
                        String::new()
                    },
                ]
            })
            .collect()
    }

    fn port_rows(&self) -> Vec<Vec<String>> {
        self.choices
            .iter()
            .enumerate()
            .map(|(index, choice)| {
                let info = choice.info();
                vec![
                    info.id.clone(),
                    info.name.clone(),
                    format!("{:?}", info.capabilities.protocols.midi1_channel_voice),
                    if self
                        .selected
                        .as_ref()
                        .is_some_and(|selection| selection.index == index)
                    {
                        "Selected".into()
                    } else {
                        String::new()
                    },
                ]
            })
            .collect()
    }

    fn review_controls(
        &self,
        app: &SynvelisApp,
        selected: &Selection,
        target: &str,
    ) -> Vec<ComponentSpec> {
        let mut result = vec![
            label(
                "controller.output.review",
                format!(
                    "Output only: {} → {} ({}, {}). Connect permits feedback sends; it grants no input.",
                    selected.source.to_tagged(),
                    selected.choice.info().name,
                    selected.choice.backend(),
                    selected.choice.info().id
                ),
            ),
            button("cancel-choice", "Cancel output choice", target),
        ];
        if self
            .grants
            .iter()
            .any(|stamp| stamp.slot == selected.source)
        {
            result.push(label(
                "controller.output.blocked",
                ControllerOutputFault::OccupiedSlot.to_string(),
            ));
        } else if selected
            .clock
            .as_ref()
            .zip(app.controller_output_clock_for_view().as_ref())
            .is_some_and(|(previous, current)| previous.same_owner(current))
        {
            result.push(button(
                "connect",
                "Connect selected output and permit feedback",
                target,
            ));
        } else {
            result.push(label(
                "controller.output.blocked",
                "No current qualified stopped clock. Choose the endpoint again when available."
                    .into(),
            ));
        }
        result
    }
}

fn is_system(stamp: &OutputGrantStamp) -> bool {
    stamp.backend == BACKEND
}

impl SynvelisApp {
    /// Installs the native composition's output enumerator once, without
    /// enumerating or opening a device. The mounted view later requires
    /// explicit direction-specific consent. The enumerator and all grants
    /// are runtime-only, never saved with the Project.
    #[must_use]
    pub fn install_controller_feedback_outputs(
        &mut self,
        provider: Box<dyn MidiOutputEnumerator>,
    ) -> bool {
        let output = &mut self.controller_learn_screen.get_mut().output;
        if output.provider.is_some() {
            return false;
        }
        output.provider = Some(provider);
        true
    }
}

//! Mounted product view for the existing portable `RandomHoldV1` service.
use std::{cell::RefCell, rc::Rc};

use ruviform_ui::{
    WindowId,
    ipc::{ErrorBody, codes},
    view::{
        A11ySpec, ButtonSpec, CellValue, ComponentSpec, ComponentVisualState, InputSpec,
        InputValueSpec, LabelSpec, TabSpec, TableSelectionSpec, TableSpec,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    app::SynvelisApp,
    screens::{key, main_view_id, panel},
};

pub(crate) const OP: &str = "syn.control.random_hold.mounted";
const TARGET: &str = "synvelis.random-hold.";
const INSTRUCTION: &str =
    "Enter: seed, hold frames, authored frames per second (example: 0, 128, 48000).";

fn invalid_params(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, message)
}

pub(crate) fn owns_target(target: &str) -> bool {
    target.starts_with(TARGET)
}

/// Validate the mounted command envelope before admitting any view-local payload.
pub(crate) fn valid_action(
    target: &str,
    control: &str,
    action: &str,
    params: Option<&Value>,
) -> bool {
    let Some(serial) = target.strip_prefix(TARGET).filter(|serial| {
        !serial.starts_with('0')
            && serial.bytes().all(|byte| byte.is_ascii_digit())
            && serial.parse::<u64>().is_ok()
    }) else {
        return false;
    };
    match (action, params) {
        ("select", Some(Value::Object(params))) if control == "hold-recipe.sources" => {
            params.len() == 1 && params.get("row").is_some_and(Value::is_u64)
        }
        (action @ ("create" | "apply"), Some(Value::Object(params)))
            if control == format!("hold-recipe.{action}.{serial}") =>
        {
            params.len() == 1 && params.get("recipe").is_some_and(Value::is_string)
        }
        ("first", None) => control == "hold-recipe.first",
        ("next", None) => control == "hold-recipe.next",
        _ => false,
    }
}

pub(crate) type Inbox = Rc<RefCell<Option<Delivery>>>;

pub(crate) struct Delivery {
    pub(crate) window: WindowId,
    pub(crate) generation: u32,
    pub(crate) target: String,
    pub(crate) action: String,
    pub(crate) params: Option<Value>,
}

#[derive(Clone, PartialEq, Eq)]
struct Mount(String, u32);

#[derive(Deserialize, PartialEq, Eq)]
struct Page {
    basis: Value,
    sources: Vec<Source>,
    next_after: Option<String>,
}

#[derive(Deserialize, PartialEq, Eq)]
struct Source {
    source_id: String,
    recipe: Recipe,
}

#[derive(Deserialize, PartialEq, Eq)]
struct Recipe {
    seed: String,
    hold_frames: String,
    frames_per_second: u32,
}

impl Recipe {
    fn text(&self) -> String {
        format!(
            "{}, {}, {}",
            self.seed, self.hold_frames, self.frames_per_second
        )
    }
}

#[derive(Default)]
pub(crate) struct Screen {
    mount: Option<Mount>,
    page: Option<Page>,
    selected: Option<Source>,
    after: Option<String>,
    serial: u64,
    notice: String,
}

impl Screen {
    fn synchronize(&mut self, app: &SynvelisApp) -> Result<(), ErrorBody> {
        let mount = app.random_hold_mount();
        if self.mount != mount {
            self.mount = mount;
            self.page = None;
            self.selected = None;
            self.after = None;
            self.notice.clear();
            self.bump()?;
        }
        if self.mount.is_none() {
            return Ok(());
        }
        let mut next = Self::read_page(app, self.after.as_deref())?;
        if self
            .page
            .as_ref()
            .is_some_and(|p| p.basis["owner"] != next.basis["owner"])
        {
            self.after = None;
            self.selected = None;
            self.notice.clear();
            next = Self::read_page(app, None)?;
        }
        if self.page.as_ref() != Some(&next) {
            if let Some(selection) = &self.selected {
                self.selected = Self::inspect(app, &selection.source_id).ok();
            }
            self.page = Some(next);
            self.bump()?;
        }
        Ok(())
    }

    fn read_page(app: &SynvelisApp, after: Option<&str>) -> Result<Page, ErrorBody> {
        serde_json::from_value(app.list_hold_recipes(after)?)
            .map_err(|_| invalid_params("Invalid sample-and-hold list response."))
    }

    fn inspect(app: &SynvelisApp, id: &str) -> Result<Source, ErrorBody> {
        let id = synvelis_project::ModulationSourceId::from_tagged(id)
            .map_err(|e| invalid_params(e.to_string()))?;
        serde_json::from_value(app.inspect_hold_recipe(id, false)?)
            .map_err(|_| invalid_params("Invalid sample-and-hold inspection response."))
    }

    fn bump(&mut self) -> Result<(), ErrorBody> {
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or_else(|| invalid_params("Sample-and-hold screen revision exhausted."))?;
        Ok(())
    }

    fn target(&self) -> String {
        format!("{TARGET}{}", self.serial)
    }

    fn apply(&mut self, app: &mut SynvelisApp, queued: &Delivery) -> Result<Value, ErrorBody> {
        self.synchronize(app)?;
        if queued.target != self.target() {
            return Err(invalid_params(
                "The sample-and-hold view changed; use the current form.",
            ));
        }
        let page = self
            .page
            .as_ref()
            .ok_or_else(|| invalid_params("No mounted sample-and-hold page."))?;
        match (queued.action.as_str(), queued.params.as_ref()) {
            ("select", Some(Value::Object(params))) if params.len() == 1 => {
                let source = params
                    .get("row")
                    .and_then(Value::as_u64)
                    .and_then(|row| usize::try_from(row).ok())
                    .and_then(|row| page.sources.get(row))
                    .ok_or_else(|| {
                        invalid_params("No such sample-and-hold source on this page.")
                    })?;
                self.selected = Some(Self::inspect(app, &source.source_id)?);
                self.bump()?;
                "Selected existing source.".clone_into(&mut self.notice);
                Ok(json!({}))
            }
            ("next", None) if page.next_after.is_some() => {
                self.after.clone_from(&page.next_after);
                self.selected = None;
                self.notice.clear();
                self.bump()?;
                Ok(json!({}))
            }
            ("first", None) if self.after.is_some() => {
                self.after = None;
                self.selected = None;
                self.notice.clear();
                self.bump()?;
                Ok(json!({}))
            }
            (action @ ("create" | "apply"), Some(Value::Object(params))) if params.len() == 1 => {
                let text = params
                    .get("recipe")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid_params(INSTRUCTION))?;
                let recipe = parse_recipe(text)?;
                let mut request = json!({"action": action, "basis": page.basis, "recipe": recipe});
                if action == "apply" {
                    let source = self
                        .selected
                        .as_ref()
                        .ok_or_else(|| invalid_params("Select an existing source first."))?;
                    request["source_id"] = json!(source.source_id);
                }
                let receipt = app.op_random_hold_recipe(&request)?;
                let changed = receipt["changed"].as_bool() == Some(true);
                self.selected = Some(
                    serde_json::from_value(receipt.clone())
                        .map_err(|_| invalid_params("Invalid sample-and-hold edit response."))?,
                );
                self.bump()?;
                if action == "create" {
                    "Created source."
                } else if changed {
                    "Recipe applied."
                } else {
                    "Recipe unchanged."
                }
                .clone_into(&mut self.notice);
                Ok(receipt)
            }
            _ => Err(invalid_params("Unknown sample-and-hold control action.")),
        }
    }

    fn entries(&self) -> Vec<ComponentSpec> {
        let Some(page) = &self.page else {
            let notice = if self.notice.is_empty() {
                "Waiting for the main view."
            } else {
                &self.notice
            };
            return vec![label("hold-recipe.status", notice)];
        };
        let mut entries = vec![
            label("hold-recipe.hint", INSTRUCTION),
            input(
                "create",
                "Create sample-and-hold source (Enter)",
                self.serial,
            ),
            label("hold-recipe.status", &self.notice),
        ];
        if let Some(source) = &self.selected {
            entries.extend([
                label(
                    "hold-recipe.selected",
                    &format!("Selected: {} ({})", source.source_id, source.recipe.text()),
                ),
                input("apply", "Replace selected recipe (Enter)", self.serial),
            ]);
        }
        if self.after.is_some() {
            entries.push(button("first", "First sources", self.target()));
        }
        if page.next_after.is_some() {
            entries.push(button("next", "Next sources", self.target()));
        }
        entries.push(ComponentSpec::Table(TableSpec {
            key: key("hold-recipe.sources"),
            columns: vec![
                "Source".to_owned(),
                "Seed, hold frames, authored frames/s".to_owned(),
            ],
            rows: page
                .sources
                .iter()
                .map(|source| {
                    vec![
                        Some(CellValue::Text(source.source_id.clone())),
                        Some(CellValue::Text(source.recipe.text())),
                    ]
                })
                .collect(),
            selection: Some(TableSelectionSpec {
                target: self.target(),
            }),
            visual: ComponentVisualState::default(),
            a11y: A11ySpec {
                label: Some("Sample-and-hold sources".to_owned()),
                ..A11ySpec::default()
            },
        }));
        entries
    }
}

fn parse_recipe(text: &str) -> Result<Value, ErrorBody> {
    if text.len() > 80 {
        return Err(invalid_params(INSTRUCTION));
    }
    let mut fields = text.split(',').map(str::trim);
    match (fields.next(), fields.next(), fields.next(), fields.next()) {
        (Some(seed), Some(hold_frames), Some(rate), None)
            if !rate.is_empty() && rate.bytes().all(|b| b.is_ascii_digit()) =>
        {
            let frames_per_second: u32 = rate.parse().map_err(|_| invalid_params(INSTRUCTION))?;
            Ok(
                json!({"version":"random-hold-v1","seed":seed,"hold_frames":hold_frames,"frames_per_second":frames_per_second}),
            )
        }
        _ => Err(invalid_params(INSTRUCTION)),
    }
}

fn input(action: &str, title: &str, serial: u64) -> ComponentSpec {
    ComponentSpec::Input(InputSpec {
        // Draft text belongs to the rendered basis, not to a reused editor.
        key: key(&format!("hold-recipe.{action}.{serial}")),
        label: title.to_owned(),
        target: format!("{TARGET}{serial}"),
        action: action.to_owned(),
        param: "recipe".to_owned(),
        value: InputValueSpec::Text,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn button(action: &str, title: &str, target: String) -> ComponentSpec {
    ComponentSpec::Button(ButtonSpec {
        key: key(&format!("hold-recipe.{action}")),
        label: title.to_owned(),
        target,
        action: action.to_owned(),
        params: None,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn label(id: &str, text: &str) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: key(id),
        text: text.to_owned(),
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

pub(crate) fn tab(entries: &[ComponentSpec]) -> TabSpec {
    TabSpec {
        key: key("tab.modulation"),
        title: "Modulation".to_owned(),
        child: Box::new(panel(
            "hold-recipe.panel",
            Some("Sample and hold"),
            entries.to_vec(),
        )),
    }
}

impl SynvelisApp {
    fn random_hold_mount(&self) -> Option<Mount> {
        self.ui
            .controls
            .view_state(&main_view_id())
            .and_then(|(window, generation, attached)| {
                window
                    .filter(|_| attached)
                    .map(|window| Mount(window.to_owned(), generation))
            })
    }

    pub(crate) fn random_hold_projection(&self) -> Vec<ComponentSpec> {
        let mut screen = self.random_hold_screen.borrow_mut();
        if let Err(error) = screen.synchronize(self) {
            screen.page = None;
            screen.notice = error.message;
        }
        screen.entries()
    }

    pub(crate) fn call_random_hold_screen(
        &mut self,
        params: &Value,
        origin: Option<WindowId>,
    ) -> Result<Value, ErrorBody> {
        if !params.as_object().is_some_and(serde_json::Map::is_empty) {
            return Err(invalid_params(
                "Sample-and-hold controls require the attached main view.",
            ));
        }
        let mount = self.random_hold_mount();
        let Some(queued) = self.random_hold_inbox.borrow_mut().take_if(|action| {
            Some(action.window) == origin
                && mount == Some(Mount(action.window.to_string(), action.generation))
        }) else {
            return Err(invalid_params(
                "Sample-and-hold controls require the attached main view.",
            ));
        };
        let mut screen = std::mem::take(self.random_hold_screen.get_mut());
        let result = screen.apply(self, &queued);
        if let Err(error) = &result {
            screen.notice.clone_from(&error.message);
        }
        *self.random_hold_screen.get_mut() = screen;
        result
    }
}

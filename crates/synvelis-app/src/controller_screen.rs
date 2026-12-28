//! Read-only projection of the authored controller map and current App observations.
//!
//! A mapping row is not an active parameter-delivery receipt. In particular,
//! the last domain observation belongs to the logical slot, not to all the
//! mappings that share it. No device enumeration, open, write or gesture is
//! performed by the read-side projection; the mounted feedback page
//! delegates explicitly confirmed actions to the existing App owner.

pub(crate) mod learn;

use ruviform_ui::view::{
    A11ySpec, CellValue, ComponentKey, ComponentSpec, ComponentVisualState, LabelSpec, TabSpec,
    TableSpec,
};
use synvelis_project::{ControllerCcAddress, ControllerMapping, ParameterTargetId};

use crate::{
    SynvelisApp,
    controller_input::{
        ControllerDomainBlock, ControllerDomainStatus, ControllerFeedbackOutcome,
        ControllerSlotStatus,
    },
    screens::panel,
};

// Present a bounded read-side table like the existing relation Inspector.
// A visible total distinguishes a partial projection from an empty map.
const ROW_LIMIT: usize = 64;

fn label(key: &str, text: String) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: ComponentKey(key.into()),
        text,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn table(key: &str, title: &str, columns: &[&str], rows: Vec<Vec<String>>) -> ComponentSpec {
    ComponentSpec::Table(TableSpec {
        key: ComponentKey(key.into()),
        columns: columns.iter().map(|name| (*name).into()).collect(),
        rows: rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|text| Some(CellValue::Text(text)))
                    .collect()
            })
            .collect(),
        selection: None,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec {
            label: Some(title.into()),
            ..A11ySpec::default()
        },
    })
}

fn address(cc: ControllerCcAddress) -> String {
    format!("MIDI1 Ch {} CC {}", cc.channel() + 1, cc.controller())
}

fn feedback_status(app: &SynvelisApp, mapping: &ControllerMapping) -> String {
    if mapping.feedback_address.is_none() {
        return "Not configured".into();
    }
    match app.controller_last_feedback(mapping.id) {
        None => "No current observation".into(),
        Some(Ok(ControllerFeedbackOutcome::Sent(value))) => format!("Backend accepted {value}"),
        Some(Ok(status)) => format!("{status:?}"),
        Some(Err(reason)) => format!("Blocked: {reason:?}"),
    }
}

fn mapping_row(app: &SynvelisApp, mapping: &ControllerMapping) -> Vec<String> {
    let control = &app.workspace().session().project().control;
    let (target, availability) = control.targets.get(&mapping.target).map_or_else(
        || (mapping.target.to_tagged(), "Missing target"),
        |target| {
            (
                format!("{} ({})", target.name, mapping.target.to_tagged()),
                if target.is_readonly() {
                    "Read-only target"
                } else {
                    "Writable target"
                },
            )
        },
    );
    vec![
        mapping.id.to_tagged(),
        mapping.source.to_tagged(),
        address(mapping.cc),
        target,
        format!(
            "{}; {availability}",
            if mapping.enabled {
                "Enabled"
            } else {
                "Disabled"
            }
        ),
        format!(
            "{:?}; {} → {}",
            mapping.takeover,
            mapping.range.min(),
            mapping.range.max()
        ),
        mapping.feedback_address.map_or_else(|| "—".into(), address),
        feedback_status(app, mapping),
    ]
}

fn mapping_table(key: &str, title: &str, rows: Vec<Vec<String>>) -> ComponentSpec {
    table(
        key,
        title,
        &[
            "Mapping",
            "Source slot",
            "Input",
            "Fixed target",
            "Authored",
            "Takeover / range",
            "Feedback",
            "Feedback observation",
        ],
        rows,
    )
}

impl SynvelisApp {
    pub(crate) fn controller_map_projection(&self) -> ComponentSpec {
        let screen = self.controller_learn_screen.borrow();
        if let Some(page) = screen.output_page(self) {
            return panel("controller.map", Some("Controller Map"), vec![page]);
        }
        self.controller_map_summary(&screen)
    }

    fn controller_map_summary(&self, screen: &learn::Screen) -> ComponentSpec {
        let session = self.workspace().session();
        let control = &session.project().control;
        let source_rows = control
            .controller_sources
            .values()
            .take(ROW_LIMIT)
            .map(|source| {
                let input = match self.controller_slot_status(source.id) {
                    ControllerSlotStatus::Unknown => "Unknown slot".into(),
                    ControllerSlotStatus::Unbound => "No open input handle".into(),
                    ControllerSlotStatus::Blocked(reason) => format!("Blocked: {reason:?}"),
                    ControllerSlotStatus::Connected { backend, info } => {
                        format!("Open input: {} ({backend}:{})", info.name, info.id)
                    }
                };
                let output = self.controller_output_info(source.id).map_or_else(
                    || "No current output observation".into(),
                    |info| format!("Open output: {} ({})", info.name, info.id),
                );
                let observation = match self.controller_last_domain_status(source.id) {
                    Some(ControllerDomainStatus::Blocked(ControllerDomainBlock::RollingLate(
                        pos,
                    ))) => {
                        format!("Blocked late CC at project frame {}", pos.position.value())
                    }
                    Some(ControllerDomainStatus::Queued { frame, .. }) => {
                        format!("Queued CC at device frame {}", frame.frame())
                    }
                    Some(ControllerDomainStatus::Delivered { position, .. }) => {
                        format!(
                            "Delivered CC at project frame {}",
                            position.position.value()
                        )
                    }
                    Some(value) => format!("{value:?}"),
                    None => "No current observation".into(),
                };
                vec![
                    source.id.to_tagged(),
                    source.name.clone(),
                    input,
                    output,
                    observation,
                ]
            })
            .collect();
        let mapping_rows = control
            .controller_mappings
            .values()
            .take(ROW_LIMIT)
            .map(|mapping| mapping_row(self, mapping))
            .collect();
        let sources = control.controller_sources.len();
        let mappings = control.controller_mappings.len();
        let mut children = vec![
            label(
                "controller.map.status",
                format!(
                    "Project revision {} — {} / {sources} source slots, {} / {mappings} mappings. {}",
                    session.revision().0,
                    sources.min(ROW_LIMIT),
                    mappings.min(ROW_LIMIT),
                    if self.controller_observed_clock().is_some() {
                        "Device clock observed (not a transport span)"
                    } else {
                        "No observed device clock"
                    },
                ),
            ),
            label(
                "controller.map.learn",
                format!(
                    "Learn: {:?} (App observation)",
                    self.controller_learn_progress()
                ),
            ),
            table(
                "controller.map.sources",
                "Controller source slots",
                &[
                    "Source slot",
                    "Name",
                    "Input handle",
                    "Output handle",
                    "Last slot observation",
                ],
                source_rows,
            ),
            mapping_table(
                "controller.map.mappings",
                "Controller mappings",
                mapping_rows,
            ),
            screen.projection(self),
        ];
        if let Some(launcher) = screen.output_launcher(self) {
            children.insert(1, launcher);
        }
        panel("controller.map", Some("Controller Map"), children)
    }

    pub(crate) fn controller_inspector_projection(
        &self,
        anchor: Option<&str>,
    ) -> Option<ComponentSpec> {
        let target = ParameterTargetId::from_tagged(anchor?).ok()?;
        let session = self.workspace().session();
        let control = &session.project().control;
        let rows = control
            .controller_mappings
            .values()
            .filter(|mapping| mapping.target == target);
        let total = rows.clone().count();
        Some(panel(
            "controller.inspector",
            Some("Controller mappings"),
            vec![
                label(
                    "controller.inspector.status",
                    format!(
                        "Target {} — Project revision {} — {} / {total} mappings",
                        target.to_tagged(),
                        session.revision().0,
                        total.min(ROW_LIMIT),
                    ),
                ),
                mapping_table(
                    "controller.inspector.mappings",
                    "Mappings to inspected target",
                    rows.take(ROW_LIMIT)
                        .map(|mapping| mapping_row(self, mapping))
                        .collect(),
                ),
            ],
        ))
    }
}

pub(crate) fn tab(body: Option<&ComponentSpec>) -> TabSpec {
    TabSpec {
        key: ComponentKey("tab.controller_map".into()),
        title: "Controller Map".into(),
        child: Box::new(body.cloned().unwrap_or_else(|| {
            panel(
                "controller.map",
                Some("Controller Map"),
                vec![label(
                    "controller.map.status",
                    "No controller map observation".into(),
                )],
            )
        })),
    }
}

//! View-only controls for saved Asset Library connections. Paths, Git URLs,
//! draft field contents and credentials are never embedded in this projection.

use crate::library_provider::settings::{LibraryConnection, LibraryConnections};
use ruviform_ui::view::{
    A11ySpec, ButtonSpec, ComponentKey, ComponentSpec, ComponentVisualState, InputSpec,
    InputValueSpec, LabelSpec, PanelSpec,
};
use serde_json::{Value, json};

pub(crate) const TARGET: &str = "synvelis.library.connections";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DraftKind {
    Local,
    Git,
}

fn key(slot: &str) -> ComponentKey {
    ComponentKey(format!("library.connections.{slot}"))
}

fn button(slot: &str, label: &str, action: &str, params: Value) -> ComponentSpec {
    ComponentSpec::Button(ButtonSpec {
        key: key(slot),
        label: label.into(),
        target: TARGET.into(),
        action: action.into(),
        params: Some(params),
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn label(slot: &str, text: String) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: key(slot),
        text,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn input(action: &str, label: &str) -> ComponentSpec {
    ComponentSpec::Input(InputSpec {
        key: key(action),
        label: label.into(),
        target: TARGET.into(),
        action: action.into(),
        param: "value".into(),
        value: InputValueSpec::Text,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

/// Display only saved rows (not environment/session providers). The host
/// supplies fixed, non-sensitive feedback and owns the draft per view.
pub(crate) fn panel(
    settings: &LibraryConnections,
    draft: Option<DraftKind>,
    feedback: &str,
) -> ComponentSpec {
    let mut children = Vec::new();
    if let Some(kind) = draft {
        children.push(label(
            "instructions",
            "Enter sets a field in this view only. Save applies the changes; Cancel discards them."
                .into(),
        ));
        children.push(input("name", "Display name (Enter to set)"));
        children.push(input(
            "source",
            match kind {
                DraftKind::Local => "Absolute source folder (Enter to set)",
                DraftKind::Git => "Git source without credentials (Enter to set)",
            },
        ));
        if kind == DraftKind::Git {
            children.push(input(
                "mirror",
                "Absolute mirror directory outside the project (Enter to set)",
            ));
            children.push(input("reference", "Git ref (optional; empty for HEAD)"));
        }
        children.push(button("save", "Save connection", "save", json!({})));
        children.push(button("cancel", "Cancel editing", "cancel", json!({})));
    } else {
        children.push(button(
            "new_local",
            "Add local folder",
            "new_local",
            json!({}),
        ));
        children.push(button(
            "new_git",
            "Add Git connection",
            "new_git",
            json!({}),
        ));
        if settings.connections.is_empty() {
            children.push(label("empty", "No saved connections.".into()));
        }
        for row in &settings.connections {
            let id = row.id();
            let wire_id = id.to_tagged();
            let name = row.name();
            let kind = match row {
                LibraryConnection::LocalFolder { .. } => "Local folder",
                LibraryConnection::GitRemote { .. } => "Git",
            };
            let suffix = if Some(id) == settings.last_selected_id {
                " (default)"
            } else {
                ""
            };
            children.push(label(
                &format!("row.{wire_id}"),
                format!("{name}: {kind}{suffix}"),
            ));
            let mut row_button = |action: &str, caption: &str| {
                children.push(button(
                    &format!("{action}.{wire_id}"),
                    &format!("{caption}: {name}"),
                    action,
                    json!({ "id": wire_id }),
                ));
            };
            row_button("edit", "Edit connection");
            row_button("remove", "Remove saved connection (keep files)");
            if Some(id) != settings.last_selected_id {
                row_button("set_default", "Make default for new Library views");
            }
        }
        if settings.last_selected_id.is_some() {
            children.push(button(
                "clear_default",
                "Clear default connection",
                "clear_default",
                json!({}),
            ));
        }
    }
    if !feedback.is_empty() {
        children.push(label("feedback", feedback.to_owned()));
    }
    ComponentSpec::Panel(PanelSpec {
        key: key("panel"),
        title: Some("Saved connections".into()),
        children,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use synvelis_library::ProviderId;

    fn fields(settings: &LibraryConnections, draft: Option<DraftKind>) -> Vec<ComponentSpec> {
        let ComponentSpec::Panel(panel) = panel(settings, draft, "") else {
            panic!("connection panel");
        };
        panel.children
    }

    #[test]
    fn draft_inputs_stage_text_and_only_save_submits() {
        let empty = LibraryConnections::default();
        for (draft, expected_fields) in [
            (None, &[][..]),
            (Some(DraftKind::Local), &["name", "source"][..]),
            (
                Some(DraftKind::Git),
                &["name", "source", "mirror", "reference"][..],
            ),
        ] {
            let rows = fields(&empty, draft);
            let inputs: Vec<_> = rows
                .iter()
                .filter_map(|it| match it {
                    ComponentSpec::Input(i) => {
                        assert_eq!(i.target, TARGET);
                        assert_eq!(i.param, "value");
                        assert!(matches!(i.value, InputValueSpec::Text));
                        Some(i.action.as_str())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(inputs, expected_fields);
            let actions: Vec<_> = rows
                .iter()
                .filter_map(|it| match it {
                    ComponentSpec::Button(b) => {
                        assert_eq!(b.target, TARGET);
                        assert_eq!(b.params, Some(json!({})));
                        Some(b.action.as_str())
                    }
                    _ => None,
                })
                .collect();
            if draft.is_some() {
                assert_eq!(actions, ["save", "cancel"]);
            } else {
                assert_eq!(actions, ["new_local", "new_git"]);
            }
        }
    }

    #[test]
    fn edit_remove_and_default_target_ids_not_positions_or_paths() {
        let (local, git) = (ProviderId::new(2), ProviderId::new(1));
        let settings = LibraryConnections {
            connections: vec![
                LibraryConnection::GitRemote {
                    id: git,
                    name: "Band".into(),
                    remote: "https://private.invalid/source".into(),
                    mirror_root: "/private/mirror".into(),
                    reference: Some("private-ref".into()),
                },
                LibraryConnection::LocalFolder {
                    id: local,
                    name: "Samples".into(),
                    root: "/private/source".into(),
                },
            ],
            last_selected_id: Some(local),
        };
        let rows = fields(&settings, None);
        for (id, is_default) in [(local, true), (git, false)] {
            let params = Some(json!({"id": id.to_tagged()}));
            let actions: Vec<_> = rows
                .iter()
                .filter_map(|it| match it {
                    ComponentSpec::Button(b) if b.params == params => Some(b.action.as_str()),
                    _ => None,
                })
                .collect();
            let expected = if is_default {
                &["edit", "remove"][..]
            } else {
                &["edit", "remove", "set_default"][..]
            };
            assert_eq!(actions, expected);
        }
        assert!(rows.iter().any(|it| matches!(it, ComponentSpec::Label(l) if l.text == "Samples: Local folder (default)")));
        assert!(rows.iter().any(|it| matches!(it, ComponentSpec::Button(b) if b.action == "clear_default" && b.params == Some(json!({})))));
        let wire = serde_json::to_string(&rows).unwrap();
        for private in ["private.invalid", "/private/", "private-ref"] {
            assert!(!wire.contains(private));
        }
    }
}

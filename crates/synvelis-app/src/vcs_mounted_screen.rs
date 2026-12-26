//! Mounted VCS History interactions. Selection and pins are view-local;
//! only existing immutable resolver/compare operations are admitted.
//! The generic IPC projection and syn.vcs.visual wire stay unchanged.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use ruviform_ui::WindowId;
use ruviform_ui::ipc::{ErrorBody, codes};
use ruviform_ui::view::{
    A11ySpec, ButtonSpec, CellValue, ComponentKey, ComponentSpec, ComponentVisualState, TableSpec,
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use synvelis_project::ProjectStore;
use synvelis_project::vcs::{FixedVcsRevision, VcsCancel, VcsHistoryBackend};
use synvelis_workspace::{
    EndpointPin, PinSide, PinnedEndpoint, VcsEndpointView, VcsHistoryState, VcsHistoryViews,
    VcsSession, VcsUiError, VcsViewMode, ViewType, vcs_endpoint_view,
};

use crate::app::SynvelisApp;
use crate::screens::vcs_freshness_str;
use crate::ui_ops::parse_view_instance;

const ROW_TARGET: &str = "synvelis.vcs.history.rows.v1:";
const ACTION_TARGET: &str = "synvelis.vcs.history.actions.v1:";
const ROW_KEY: &str = "vcs.history.";
pub(crate) const OP: &str = "syn.vcs.visual";

#[derive(Clone, Debug, PartialEq)]
struct PinCard {
    full_oid: Option<String>,
    view: VcsEndpointView,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MountedHistory {
    listing: Option<String>,
    commands: String,
    selected: Option<String>,
    parents: Vec<String>,
    before: Option<PinCard>,
    after: Option<PinCard>,
    mode: VcsViewMode,
    can_compare: bool,
    more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Row(usize),
    Refresh,
    More,
    Pin(PinSide, String),
    Parent { merge: String, parent: String },
    Compare,
    Mode(VcsViewMode),
    Clear,
}

#[derive(Debug, Clone)]
pub(crate) struct Command {
    fingerprint: String,
    action: Action,
}

pub(crate) struct Delivery {
    pub window: WindowId,
    pub generation: u32,
    pub view: String,
    pub command: Command,
}

pub(crate) type Inbox = Rc<RefCell<Option<Delivery>>>;

pub(crate) fn owns_target(target: &str) -> bool {
    target.starts_with("synvelis.vcs.history.")
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn decode(
    target: &str,
    control: &str,
    action: &str,
    params: Option<&Value>,
) -> Option<Command> {
    let map = params?.as_object()?;
    if let Some(fingerprint) = target.strip_prefix(ROW_TARGET) {
        if !valid_hash(fingerprint)
            || control != format!("{ROW_KEY}{fingerprint}")
            || action != "select"
            || map.len() != 1
        {
            return None;
        }
        let row = usize::try_from(map.get("row")?.as_u64()?).ok()?;
        return Some(Command {
            fingerprint: fingerprint.into(),
            action: Action::Row(row),
        });
    }
    let fingerprint = target.strip_prefix(ACTION_TARGET)?;
    if !valid_hash(fingerprint) {
        return None;
    }
    let oid = || {
        let oid = map.get("oid")?.as_str()?;
        valid_oid(oid).then(|| oid.to_owned())
    };
    let command = match (control, action, map.len()) {
        ("vcs.refresh", "refresh", 0) => Action::Refresh,
        ("vcs.more", "load_more", 0) => Action::More,
        ("vcs.pin.a", "pin_before", 1) => Action::Pin(PinSide::Before, oid()?),
        ("vcs.pin.b", "pin_after", 1) => Action::Pin(PinSide::After, oid()?),
        ("vcs.compare", "compare", 0) => Action::Compare,
        ("vcs.mode.side", "side_by_side", 0) => Action::Mode(VcsViewMode::SideBySide),
        ("vcs.mode.focus", "change_focus", 0) => Action::Mode(VcsViewMode::ChangeFocus),
        ("vcs.clear", "clear", 0) => Action::Clear,
        (_, "pin_parent", 2) => {
            let merge = map.get("merge")?.as_str()?;
            let parent = map.get("parent")?.as_str()?;
            if !valid_oid(merge) || !valid_oid(parent) || control != format!("vcs.parent.{parent}")
            {
                return None;
            }
            Action::Parent {
                merge: merge.into(),
                parent: parent.into(),
            }
        }
        _ => return None,
    };
    Some(Command {
        fingerprint: fingerprint.into(),
        action: command,
    })
}

fn hash(value: &impl serde::Serialize) -> Option<String> {
    let bytes = serde_json::to_vec(value).ok()?;
    Some(format!("{:x}", Sha256::digest(bytes)))
}

fn fixed_for(backend: &dyn VcsHistoryBackend, revision: &FixedVcsRevision) -> bool {
    revision.repository_id == backend.repository_id()
        && revision.object_format == backend.object_format()
        && revision.oid_matches_format(&revision.commit_oid)
}

fn fixed_pin(pin: Option<&PinnedEndpoint>) -> Option<&FixedVcsRevision> {
    match &pin?.pin {
        EndpointPin::Committed { revision } => Some(revision),
        _ => None,
    }
}

fn row_is_current(state: &VcsHistoryState, backend: &dyn VcsHistoryBackend) -> bool {
    let mut seen = BTreeSet::new();
    state.nodes.iter().all(|node| {
        fixed_for(backend, &node.revision)
            && seen.insert(&node.revision.commit_oid)
            && node.parents.iter().all(|parent| fixed_for(backend, parent))
    })
}

fn tokens(state: &VcsHistoryState, backend: &dyn VcsHistoryBackend) -> Option<(String, String)> {
    let rows: Vec<_> = state
        .nodes
        .iter()
        .map(|n| (&n.revision, &n.parents, n.completeness))
        .collect();
    let listing = hash(&(
        backend.repository_id(),
        backend.object_format(),
        backend.project_path(),
        rows,
        &state.next_cursor,
    ))?;
    let mode = state.view_mode == VcsViewMode::SideBySide;
    let commands = hash(&(
        &listing,
        &state.selected,
        state.before.as_ref().map(PinnedEndpoint::identity),
        state.after.as_ref().map(PinnedEndpoint::identity),
        &state.chosen_parent,
        mode,
    ))?;
    Some((listing, commands))
}

fn card(pin: Option<&PinnedEndpoint>, ctx: &VcsSession<'_>) -> Option<PinCard> {
    let pin = pin?;
    Some(PinCard {
        full_oid: fixed_pin(Some(pin)).map(|r| r.commit_oid.clone()),
        view: vcs_endpoint_view(pin, ctx),
    })
}

impl MountedHistory {
    pub(crate) fn project(state: &VcsHistoryState, ctx: &VcsSession<'_>) -> Option<Self> {
        let backend = ctx.backend?;
        let (listing, commands) = tokens(state, backend)?;
        let valid_rows = row_is_current(state, backend);
        let selected_node = state
            .selected
            .as_ref()
            .and_then(|oid| state.nodes.iter().find(|n| n.revision.commit_oid == *oid))
            .filter(|_| valid_rows);
        let before = fixed_pin(state.before.as_ref());
        let after = fixed_pin(state.after.as_ref());
        let can_compare = before.is_some_and(|p| fixed_for(backend, p))
            && after.is_some_and(|p| fixed_for(backend, p));
        let parents = selected_node
            .filter(|n| n.parents.len() > 1 && after == Some(&n.revision))
            .map_or_else(Vec::new, |n| {
                n.parents.iter().map(|p| p.commit_oid.clone()).collect()
            });
        Some(Self {
            listing: valid_rows.then_some(listing),
            commands,
            selected: selected_node.map(|n| n.revision.commit_oid.clone()),
            parents,
            before: card(state.before.as_ref(), ctx),
            after: card(state.after.as_ref(), ctx),
            mode: state.view_mode,
            can_compare,
            more: valid_rows && state.next_cursor.is_some(),
        })
    }

    pub(crate) fn row_key(&self) -> Option<ComponentKey> {
        self.listing
            .as_ref()
            .map(|token| ComponentKey(format!("{ROW_KEY}{token}")))
    }

    pub(crate) fn row_target(&self) -> Option<String> {
        self.listing
            .as_ref()
            .map(|token| format!("{ROW_TARGET}{token}"))
    }

    fn button(&self, key: &str, label: &str, action: &str, params: Value) -> ComponentSpec {
        ComponentSpec::Button(ButtonSpec {
            key: ComponentKey::from(key),
            label: label.into(),
            target: format!("{ACTION_TARGET}{}", self.commands),
            action: action.into(),
            params: Some(params),
            visual: ComponentVisualState::default(),
            a11y: A11ySpec {
                label: Some(label.into()),
                ..A11ySpec::default()
            },
        })
    }

    pub(crate) fn listing_actions(&self) -> Vec<ComponentSpec> {
        let mut entries = vec![self.button("vcs.refresh", "Refresh history", "refresh", json!({}))];
        if self.more {
            entries.push(self.button("vcs.more", "Load more", "load_more", json!({})));
        }
        entries
    }

    pub(crate) fn comparison_actions(&self) -> Vec<ComponentSpec> {
        let mut entries = Vec::new();
        if let Some(oid) = &self.selected {
            entries.push(self.button(
                "vcs.pin.a",
                "Pin selected as A",
                "pin_before",
                json!({"oid":oid}),
            ));
            entries.push(self.button(
                "vcs.pin.b",
                "Pin selected as B",
                "pin_after",
                json!({"oid":oid}),
            ));
            for (index, parent) in self.parents.iter().enumerate() {
                entries.push(self.button(
                    &format!("vcs.parent.{parent}"),
                    &format!("Pin parent {} as A", index + 1),
                    "pin_parent",
                    json!({"merge":oid,"parent":parent}),
                ));
            }
        }
        if self.can_compare {
            entries.push(self.button("vcs.compare", "Compare pinned A/B", "compare", json!({})));
            let mode = match self.mode {
                VcsViewMode::SideBySide => ("vcs.mode.focus", "Change Focus", "change_focus"),
                VcsViewMode::ChangeFocus => ("vcs.mode.side", "Side by Side", "side_by_side"),
            };
            entries.push(self.button(mode.0, mode.1, mode.2, json!({})));
        }
        if self.before.is_some() || self.after.is_some() {
            entries.push(self.button("vcs.clear", "Clear comparison", "clear", json!({})));
        }
        entries
    }

    pub(crate) fn endpoint_cards(&self) -> ComponentSpec {
        fn values(pin: Option<&PinCard>) -> [String; 3] {
            pin.map_or_else(
                || ["Not pinned".into(), "—".into(), "—".into()],
                |p| {
                    [
                        p.full_oid.clone().unwrap_or_else(|| p.view.label.clone()),
                        p.view.digest.clone(),
                        vcs_freshness_str(&p.view.freshness).into(),
                    ]
                },
            )
        }
        let a = values(self.before.as_ref());
        let b = values(self.after.as_ref());
        let (columns, rows) = if self.mode == VcsViewMode::SideBySide {
            (
                vec!["A / Before".into(), "B / After".into()],
                a.into_iter()
                    .zip(b)
                    .map(|(x, y)| vec![Some(CellValue::Text(x)), Some(CellValue::Text(y))])
                    .collect(),
            )
        } else {
            (
                vec!["Side".into(), "Fixed snapshot".into(), "Freshness".into()],
                vec![
                    vec![
                        Some(CellValue::Text("A".into())),
                        Some(CellValue::Text(a[0].clone())),
                        Some(CellValue::Text(a[2].clone())),
                    ],
                    vec![
                        Some(CellValue::Text("B".into())),
                        Some(CellValue::Text(b[0].clone())),
                        Some(CellValue::Text(b[2].clone())),
                    ],
                ],
            )
        };
        ComponentSpec::Table(TableSpec {
            key: ComponentKey::from("vcs.endpoints"),
            columns,
            rows,
            selection: None,
            visual: ComponentVisualState::default(),
            a11y: A11ySpec {
                label: Some("Pinned immutable snapshots".into()),
                ..A11ySpec::default()
            },
        })
    }
}

fn invalid() -> ErrorBody {
    ErrorBody::new(
        codes::INVALID_PARAMS,
        "VCS history selection is no longer current",
    )
}

fn ui_error(error: &VcsUiError) -> ErrorBody {
    let code = if matches!(
        error,
        VcsUiError::InvalidRequest { .. } | VcsUiError::LimitExceeded { .. }
    ) {
        codes::INVALID_PARAMS
    } else {
        codes::SERVICE_ERROR
    };
    ErrorBody::new(code, error.to_string())
}

fn apply(
    views: &mut VcsHistoryViews,
    view: ruviform_ui::dock::ViewInstanceId,
    ctx: &VcsSession<'_>,
    cmd: Command,
) -> Result<(), ErrorBody> {
    let backend = ctx.backend.ok_or_else(invalid)?;
    let state = views.get(view).ok_or_else(invalid)?;
    let (listing, actions) = tokens(state, backend).ok_or_else(invalid)?;
    let cancel = VcsCancel::new();
    if let Action::Row(row) = cmd.action {
        if cmd.fingerprint != listing || !row_is_current(state, backend) {
            return Err(invalid());
        }
        let oid = state
            .nodes
            .get(row)
            .ok_or_else(invalid)?
            .revision
            .commit_oid
            .clone();
        return views
            .select_history_oid(view, &oid)
            .map_err(|error| ui_error(&error));
    }
    if cmd.fingerprint != actions {
        return Err(invalid());
    }
    let rows_current = row_is_current(state, backend);
    let can_compare = fixed_pin(state.before.as_ref()).is_some_and(|p| fixed_for(backend, p))
        && fixed_pin(state.after.as_ref()).is_some_and(|p| fixed_for(backend, p));
    match cmd.action {
        Action::Refresh => views.refresh_history(view, ctx, None, &cancel),
        Action::More if rows_current => views.load_more_history(view, ctx, &cancel),
        Action::Pin(side, oid) if rows_current => {
            views.pin_history_endpoint(view, ctx, side, &oid, None, &cancel)
        }
        Action::Parent { merge, parent } if rows_current => {
            views.pin_history_endpoint(view, ctx, PinSide::Before, &parent, Some(&merge), &cancel)
        }
        Action::Compare if can_compare => views.compare_selection(view, ctx, &cancel),
        Action::Mode(mode) if can_compare => {
            views.set_view_mode(view, mode);
            Ok(())
        }
        Action::Clear => {
            views.clear_selection(view);
            Ok(())
        }
        _ => return Err(invalid()),
    }
    .map_err(|error| ui_error(&error))
}

impl SynvelisApp {
    pub(crate) fn call_vcs_mounted(
        &mut self,
        params: &Value,
        origin: Option<WindowId>,
    ) -> Result<Value, ErrorBody> {
        if !params.as_object().is_some_and(serde_json::Map::is_empty) {
            return Err(invalid());
        }
        let delivery = self
            .vcs_mounted_inbox
            .borrow_mut()
            .take()
            .ok_or_else(invalid)?;
        let view = parse_view_instance(&delivery.view).ok_or_else(invalid)?;
        let window = delivery.window.to_string();
        if origin != Some(delivery.window)
            || self
                .workspace
                .registry()
                .descriptor(view)
                .is_none_or(|d| d.kind != ViewType::VcsHistory)
            || !self.ui.controls.view_state(&delivery.view).is_some_and(
                |(owner, generation, attached)| {
                    attached && owner == Some(window.as_str()) && generation == delivery.generation
                },
            )
        {
            return Err(invalid());
        }
        let backend = self.vcs_backend.as_deref();
        let store = self.store.as_ref().map(|s| -> &dyn ProjectStore { s });
        self.workspace.with_vcs(|views, session| {
            let ctx = VcsSession {
                backend,
                controller: session.controller(),
                store,
                blobs: None,
            };
            apply(views, view, &ctx, delivery.command)
        })?;
        Ok(json!({"status":"applied","view_id":delivery.view}))
    }
}

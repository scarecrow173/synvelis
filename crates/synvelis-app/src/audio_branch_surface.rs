//! Difference Explorer for the selected Arrangement `AudioClip`.
//! Comparison is read-only; only a distinct locally rendered confirmation
//! may adopt the narrowly previewed existing same-source candidate. Explicit
//! creation and candidate mute authoring change metadata, never live playback.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use ruviform_ui::{
    WindowId,
    ipc::{ErrorBody, codes},
    view::{
        A11ySpec, ButtonSpec, CellValue, ComponentSpec, ComponentVisualState, LabelSpec, TableSpec,
    },
};
use serde_json::{Value, json};
use synvelis_project::{
    BranchId, ClipId, Project, ProjectRevision, VariantSetId,
    controller::ProjectBaselineIdentity,
    diff::ComparisonEquality,
    variant::{SessionOptions, VariantScope, VariantSet},
};
use synvelis_workspace::{
    SemanticTarget,
    variant_diff::{
        BranchPin, EvidenceState, VariantDiffInput, VariantDiffViewState, project_variant_diff,
        variant_diff_authority, variant_diff_context, variant_diff_spec,
    },
};

use crate::{
    app::SynvelisApp,
    screens::{key, main_view_id, main_view_instance, panel},
};

use super::{variant_diff_capabilities, variant_diff_compare_err};

#[path = "audio_branch_adoption.rs"]
mod adoption;
use adoption::Preview;
#[path = "audio_branch_authoring.rs"]
mod authoring;

pub(crate) const OP: &str = "syn.arrangement.audio-branches.action";
const PREFIX: &str = "synvelis.arrangement.audio-branches.";
const PAGE: usize = 4;

#[derive(Clone)]
enum Action {
    Create,
    EditMute(BranchPin, bool),
    Pin(BranchPin),
    Compare,
    Preview,
    Confirm,
    Cancel,
    Clear,
    First,
    Next,
}

pub(crate) type Inbox = Rc<RefCell<Option<Delivery>>>;
pub(crate) struct Delivery {
    pub(crate) window: WindowId,
    pub(crate) generation: u32,
    pub(crate) command: Command,
}

pub(crate) struct Command {
    epoch: u64,
    control: String,
}

pub(crate) fn owns_target(target: &str) -> bool {
    target.starts_with(PREFIX)
}

pub(crate) fn decode(
    target: &str,
    control: &str,
    action: &str,
    params: Option<&Value>,
) -> Option<Command> {
    let hex = target.strip_prefix(PREFIX)?;
    if hex.len() != 16 || action != "invoke" || params.is_some() {
        return None;
    }
    let epoch = u64::from_str_radix(hex, 16).ok().filter(|n| *n != 0)?;
    if hex != format!("{epoch:016x}") {
        return None;
    }
    let valid = matches!(
        control,
        "audio-branches.compare"
            | "audio-branches.preview"
            | "audio-branches.confirm"
            | "audio-branches.cancel"
            | "audio-branches.clear"
            | "audio-branches.first"
            | "audio-branches.next"
            | "audio-branches.create"
            | "audio-branches.edit-muted"
            | "audio-branches.edit-audible"
    ) || control
        .strip_prefix("audio-branches.pin.")
        .and_then(|tag| BranchId::from_tagged(tag).ok())
        .is_some_and(|branch| control == format!("audio-branches.pin.{}", branch.to_tagged()));
    valid.then(|| Command {
        epoch,
        control: control.to_owned(),
    })
}

#[derive(Clone, PartialEq, Eq)]
struct Basis {
    revision: ProjectRevision,
    clip: ClipId,
    set: VariantSetId,
    adopted: BranchPin,
}

#[derive(Clone, PartialEq, Eq)]
struct Selection {
    window: String,
    generation: u32,
    baseline: ProjectBaselineIdentity,
    revision: ProjectRevision,
    clip: ClipId,
    existing: Option<Basis>,
    authorable: bool,
}

fn pin(set: &VariantSet, branch: BranchId) -> Option<BranchPin> {
    Some(BranchPin {
        branch,
        revision: set.branches.get(&branch)?.content.revision(),
    })
}

fn can_author(project: &Project, clip: ClipId, existing: Option<&Basis>) -> bool {
    if !authoring::ordinary(project, clip) {
        return false;
    }
    // Use the same scoped object closure as the core fork validator.
    // Another existing scope overlapping this clip never grants a
    // choice of arbitrary destination for create or edit.
    let Ok(objects) =
        synvelis_project::variant::scope_objects(project, &VariantScope::AudioClip { clip })
    else {
        return false;
    };
    project.variant_sets.iter().all(|(id, set)| {
        existing.is_some_and(|basis| basis.set == *id)
            || synvelis_project::variant::scope_objects(project, &set.scope)
                .is_ok_and(|other| other.is_disjoint(&objects))
    })
}

impl Selection {
    fn current(app: &SynvelisApp) -> Option<Self> {
        app.bundle_path.as_ref()?;
        let (window, generation, attached) = app.ui.controls.view_state(&main_view_id())?;
        let state = app.workspace.state(main_view_instance()).ok()?;
        let [SemanticTarget::Clip(clip)] = state
            .object_selections
            .active_selection()
            .targets
            .as_slice()
        else {
            return None;
        };
        let session = app.workspace.session();
        let project = session.project();
        project.clips.get(clip)?;
        let mut sets = project
            .variant_sets
            .iter()
            .filter(|(_, set)| set.scope == (VariantScope::AudioClip { clip: *clip }));
        // Do not choose by map order if authority is ambiguous.
        let existing = if let Some((id, set)) = sets.next() {
            if sets.next().is_some() {
                return None;
            }
            Some(Basis {
                revision: session.revision(),
                clip: *clip,
                set: *id,
                adopted: pin(set, set.adopted)?,
            })
        } else {
            None
        };
        let authorable = can_author(project, *clip, existing.as_ref());
        if existing.is_none() && !authorable {
            return None;
        }
        Some(Self {
            window: window.filter(|_| attached)?.to_owned(),
            generation,
            baseline: session.controller().baseline_identity(),
            revision: session.revision(),
            clip: *clip,
            existing,
            authorable,
        })
    }
}

#[derive(Default)]
pub(crate) struct Surface {
    selection: Option<Selection>,
    epoch: u64,
    exhausted: bool,
    page: usize,
    pinned: Option<BranchPin>,
    candidate_muted: Option<bool>,
    evidence: Option<VariantDiffInput>,
    pending: Option<Preview>,
    feedback: String,
    offered: BTreeMap<String, Action>,
    rendered: Option<Rc<ComponentSpec>>,
}

fn reject(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, message)
}

fn label(id: &str, text: impl Into<String>) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: key(id),
        text: text.into(),
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn compact(text: &str) -> String {
    let mut chars = text.chars();
    let mut bounded: String = chars.by_ref().take(64).collect();
    if chars.next().is_some() {
        bounded.push('…');
    }
    bounded
}

// Namespace the canonical projection so an independently open SMF
// comparison has no shared keys. Only known read-only components survive.
fn readonly(mut component: ComponentSpec) -> Option<ComponentSpec> {
    match &mut component {
        ComponentSpec::Panel(node) => {
            if node.key.0 == "variant-diff.actions" || node.key.0 == "variant-diff.capabilities" {
                return None;
            }
            node.key = key(&format!("audio-branches.{}", node.key.0));
            node.children = std::mem::take(&mut node.children)
                .into_iter()
                .filter_map(readonly)
                .collect();
        }
        ComponentSpec::Label(node) => node.key = key(&format!("audio-branches.{}", node.key.0)),
        ComponentSpec::Table(node) => {
            node.key = key(&format!("audio-branches.{}", node.key.0));
            node.selection = None;
        }
        _ => return None,
    }
    Some(component)
}

impl Surface {
    fn advance(&mut self) {
        if let Some(next) = self.epoch.checked_add(1) {
            self.epoch = next;
        } else {
            self.exhausted = true;
        }
        self.offered.clear();
        self.rendered = None;
    }

    fn synchronize(&mut self, selection: Option<Selection>) {
        if self.selection == selection {
            return;
        }
        let retired = self.pinned.take().is_some() || self.evidence.is_some();
        self.pending = None;
        self.evidence = None;
        self.candidate_muted = None;
        self.page = 0;
        self.feedback = if retired {
            "Stale comparison: selection, project revision or mount changed. Pin again.".into()
        } else {
            String::new()
        };
        self.selection = selection;
        self.advance();
    }

    fn button(&mut self, id: &str, title: impl Into<String>, action: Action) -> ComponentSpec {
        self.offered.insert(id.to_owned(), action);
        ComponentSpec::Button(ButtonSpec {
            key: key(id),
            label: title.into(),
            target: format!("{PREFIX}{:016x}", self.epoch),
            action: "invoke".into(),
            params: None,
            visual: ComponentVisualState::default(),
            a11y: A11ySpec::default(),
        })
    }

    fn candidate_buttons(&mut self, set: &VariantSet, entries: &mut Vec<ComponentSpec>) {
        let mut choices: Vec<_> = set
            .branches
            .keys()
            .copied()
            .filter(|id| *id != set.adopted)
            .skip(self.page.saturating_mul(PAGE))
            .take(PAGE + 1)
            .filter_map(|id| pin(set, id))
            .collect();
        let more = choices.len() > PAGE;
        choices.truncate(PAGE);
        for candidate in choices {
            entries.push(self.button(
                &format!("audio-branches.pin.{}", candidate.branch.to_tagged()),
                format!(
                    "Pin {} rev {}",
                    candidate.branch.to_tagged(),
                    candidate.revision.raw()
                ),
                Action::Pin(candidate),
            ));
        }
        if self.page != 0 {
            entries.push(self.button("audio-branches.first", "First branches", Action::First));
        }
        if more {
            entries.push(self.button("audio-branches.next", "Next branches", Action::Next));
        }
    }

    fn result_entries(&self, entries: &mut Vec<ComponentSpec>) {
        let Some(input) = &self.evidence else {
            return;
        };
        let mut state = VariantDiffViewState::default();
        let view = project_variant_diff(input, &state);
        // The first canonical row's field detail is visible without any
        // new interactive evidence action or index authority.
        if !view.semantic.rows.is_empty() {
            state.selected_row = Some(0);
        }
        let status = match &view.semantic.state {
            EvidenceState::Available => format!(
                "Compared: {}; {} content change(s); {} unresolved issue(s). Signal not measured.",
                match &view.semantic.equality {
                    Some(ComparisonEquality::Equal) => "equal",
                    Some(ComparisonEquality::Different) => "different",
                    Some(ComparisonEquality::Unknown(_)) | None => "unknown",
                },
                view.semantic.rows.len() + view.semantic.omitted_rows,
                view.semantic.issues.len() + view.semantic.omitted_issues
            ),
            EvidenceState::Unknown { reason }
            | EvidenceState::Unavailable { reason }
            | EvidenceState::Unsupported { reason } => {
                format!(
                    "Comparison evidence unavailable ({}). Signal not measured.",
                    reason.code()
                )
            }
            _ => "Comparison evidence unavailable. Signal not measured.".into(),
        };
        entries.push(label("audio-branches.result", status));
        // Keep an actual configured field visible close to the Compare
        // control even on the bounded Arrangement viewport. The full
        // canonical tables below retain all projected rows and issues.
        if let Some(row) = view.semantic.rows.first() {
            let text = |value: String| Some(CellValue::Text(value));
            let cells = row.fields.first().map_or_else(
                || {
                    vec![
                        text(format!("{} {}", row.object_kind_label, row.change_label)),
                        None,
                        None,
                    ]
                },
                |field| {
                    vec![
                        text(compact(&field.field)),
                        text(compact(&field.before)),
                        text(compact(&field.after)),
                    ]
                },
            );
            entries.push(ComponentSpec::Table(TableSpec {
                key: key("audio-branches.first-change"),
                columns: vec!["Configured field".into(), "Before".into(), "After".into()],
                rows: vec![cells],
                selection: None,
                visual: ComponentVisualState::default(),
                a11y: A11ySpec {
                    label: Some("First confirmed configured change (read-only)".into()),
                    ..A11ySpec::default()
                },
            }));
        }
        entries.extend(readonly(variant_diff_spec(&view, &state).root));
    }

    fn project(
        &mut self,
        project: &Project,
        selection: Option<Selection>,
    ) -> Option<Rc<ComponentSpec>> {
        self.synchronize(selection);
        if let Some(spec) = &self.rendered {
            return Some(Rc::clone(spec));
        }
        let selection = self.selection.clone().filter(|_| !self.exhausted)?;
        let mut entries = vec![label(
            "audio-branches.selection",
            format!("Clip: {}", selection.clip.to_tagged()),
        )];
        self.draw_selection(project, &selection, &mut entries);
        if !self.feedback.is_empty() {
            entries.push(label("audio-branches.feedback", &self.feedback));
        }
        if let Some(pending) = &self.pending {
            entries.push(label(
                "audio-branches.pending",
                "Preview only. Confirm changes the selected clip in one Undo step. Source unchanged. Signal not measured.",
            ));
            entries.push(pending.table());
            entries.push(self.button(
                "audio-branches.confirm",
                "Confirm adoption",
                Action::Confirm,
            ));
            entries.push(self.button("audio-branches.cancel", "Cancel adoption", Action::Cancel));
        } else {
            self.result_entries(&mut entries);
        }
        let result = Rc::new(panel(
            "audio-branches.panel",
            Some("AudioClip Difference Explorer"),
            entries,
        ));
        self.rendered = Some(Rc::clone(&result));
        Some(result)
    }

    fn draw_selection(
        &mut self,
        project: &Project,
        selection: &Selection,
        entries: &mut Vec<ComponentSpec>,
    ) {
        let Some(basis) = &selection.existing else {
            if selection.authorable {
                entries.push(self.button(
                    "audio-branches.create",
                    "Create alternative",
                    Action::Create,
                ));
            }
            return;
        };
        let Some(set) = project.variant_sets.get(&basis.set) else {
            return;
        };
        entries.push(label(
            "audio-branches.adopted",
            format!(
                "Adopted: {} rev {}",
                basis.adopted.branch.to_tagged(),
                basis.adopted.revision.raw()
            ),
        ));
        if self.pending.is_none() {
            // Keep existing comparison/preview controls compact. Add is a
            // separate explicit action before pinning, not auto capture.
            if selection.authorable && self.pinned.is_none() {
                entries.push(self.button(
                    "audio-branches.create",
                    "Add alternative from adopted",
                    Action::Create,
                ));
            }
            self.candidate_buttons(set, entries);
        }
        if let Some(right) = self.pinned.clone() {
            entries.push(label(
                "audio-branches.pinned",
                format!(
                    "Pinned: {} rev {}",
                    right.branch.to_tagged(),
                    right.revision.raw()
                ),
            ));
            if self.pending.is_none() {
                if selection.authorable
                    && self.evidence.is_none()
                    && let Some(muted) = self.candidate_muted
                {
                    let (key, title) = if muted {
                        ("audio-branches.edit-audible", "Set candidate audible")
                    } else {
                        ("audio-branches.edit-muted", "Set candidate muted")
                    };
                    entries.push(self.button(key, title, Action::EditMute(right, !muted)));
                }
                entries.extend([
                    self.button(
                        "audio-branches.compare",
                        "Compare fixed branches",
                        Action::Compare,
                    ),
                    self.button("audio-branches.clear", "Clear comparison", Action::Clear),
                ]);
                if self.evidence.is_some() {
                    entries.push(self.button(
                        "audio-branches.preview",
                        "Preview same-source adoption",
                        Action::Preview,
                    ));
                }
            }
        }
    }

    fn run(
        &mut self,
        app: &mut SynvelisApp,
        selection: &Selection,
        action: Action,
        epoch: u64,
    ) -> Result<Value, ErrorBody> {
        match action {
            Action::Create | Action::EditMute(..) => {
                if !selection.authorable {
                    return Err(reject(
                        "The selected ordinary audio scope cannot be authored.",
                    ));
                }
                let receipt = match action {
                    Action::Create => authoring::create(app, selection)?,
                    Action::EditMute(ref fixed, muted) => {
                        if self.pinned.as_ref() != Some(fixed) {
                            return Err(reject("The offered candidate pin is stale."));
                        }
                        authoring::edit(app, selection, fixed, muted)?
                    }
                    _ => unreachable!(),
                };
                // Revision change retires old pins, comparisons, preview,
                // and rendered actions. Never auto-pin or auto-adopt.
                self.synchronize(Selection::current(app));
                self.feedback = "Alternative metadata changed. Pin the fixed revision explicitly. Live audio unchanged.".into();
                Ok(receipt)
            }
            other => {
                let basis = selection
                    .existing
                    .as_ref()
                    .ok_or_else(|| reject("Create an alternative first."))?;
                self.run_existing(app, basis, other, epoch)
            }
        }
    }

    fn run_existing(
        &mut self,
        app: &mut SynvelisApp,
        basis: &Basis,
        action: Action,
        epoch: u64,
    ) -> Result<Value, ErrorBody> {
        self.feedback.clear();
        if !matches!(action, Action::Confirm) {
            self.pending = None;
        }
        match action {
            Action::Create | Action::EditMute(..) => {
                Err(reject("Authoring requires the exact selected scope."))
            }
            Action::Pin(candidate) => {
                self.evidence = None;
                let current = app
                    .workspace
                    .session()
                    .project()
                    .variant_sets
                    .get(&basis.set)
                    .and_then(|set| pin(set, candidate.branch));
                if current.as_ref() != Some(&candidate) || candidate.branch == basis.adopted.branch
                {
                    return Err(reject("The offered alternative pin is stale."));
                }
                self.candidate_muted = authoring::candidate_muted(app, basis, &candidate);
                self.pinned = Some(candidate.clone());
                Ok(json!({"status":"applied","pinned":candidate}))
            }
            Action::Compare => {
                self.evidence = None;
                let right = self
                    .pinned
                    .as_ref()
                    .ok_or_else(|| reject("Pin an alternative first."))?;
                let evidence = compare(app, basis, right)?;
                let receipt = json!({"status":"applied","compared":true,"set":basis.set,"left":basis.adopted,"right":right});
                self.evidence = Some(evidence);
                Ok(receipt)
            }
            Action::Preview => {
                let input = self
                    .evidence
                    .as_ref()
                    .ok_or_else(|| reject("Compare a candidate first."))?;
                let pending = Preview::prepare(app, basis, input)?;
                let receipt = json!({"status":"applied","previewed":true,"set":basis.set,"left":basis.adopted,"right":input.context.right});
                self.pending = Some(pending);
                Ok(receipt)
            }
            Action::Cancel => Ok(json!({"status":"applied","cancelled":true})),
            Action::Confirm => {
                let pending = self
                    .pending
                    .take()
                    .ok_or_else(|| reject("There is no current preview to confirm."))?;
                let input = self
                    .evidence
                    .as_ref()
                    .ok_or_else(|| reject("The comparison is no longer current."))?;
                let receipt = pending.confirm(app, basis, input, epoch)?;
                self.evidence = None;
                self.pinned = None;
                self.candidate_muted = None;
                Ok(json!({"status":"applied","adopted":true,"receipt":receipt}))
            }
            Action::Clear => {
                self.pinned = None;
                self.candidate_muted = None;
                self.evidence = None;
                self.page = 0;
                Ok(json!({"status":"applied","cleared":true}))
            }
            Action::First => {
                self.page = 0;
                Ok(json!({"status":"applied"}))
            }
            Action::Next => {
                self.page = self
                    .page
                    .checked_add(1)
                    .ok_or_else(|| reject("Branch page overflow."))?;
                Ok(json!({"status":"applied"}))
            }
        }
    }
}

fn compare(
    app: &mut SynvelisApp,
    basis: &Basis,
    right: &BranchPin,
) -> Result<VariantDiffInput, ErrorBody> {
    app.variant_diff_ensure_engine();
    let project = app.workspace.session().project();
    let authority = variant_diff_authority(
        project,
        basis.set,
        basis.revision,
        &app.variant_diff_observations(),
    )
    .map_err(|error| reject(error.to_string()))?;
    let context = variant_diff_context(
        project,
        basis.set,
        basis.adopted.clone(),
        right.clone(),
        basis.revision,
    )
    .map_err(|error| reject(error.to_string()))?;
    let layers = app
        .ui
        .variant_diff
        .engine
        .compare(
            project,
            basis.set,
            &basis.adopted,
            right,
            basis.revision,
            &SessionOptions::default(),
            None,
        )
        .map_err(|error| variant_diff_compare_err(&error))?;
    Ok(VariantDiffInput {
        context,
        authority,
        semantic: layers.semantic,
        signal: layers.signal,
        perceptual: layers.perceptual,
        capabilities: variant_diff_capabilities(),
    })
}

impl SynvelisApp {
    pub(crate) fn audio_branch_projection(&self) -> Option<Rc<ComponentSpec>> {
        self.audio_branch_surface
            .borrow_mut()
            .project(self.workspace.session().project(), Selection::current(self))
    }

    pub(crate) fn call_audio_branch(
        &mut self,
        params: &Value,
        origin: Option<WindowId>,
    ) -> Result<Value, ErrorBody> {
        if !params.as_object().is_some_and(serde_json::Map::is_empty) {
            return Err(reject(
                "Audio branches require the attached Arrangement panel.",
            ));
        }
        let basis = Selection::current(self)
            .ok_or_else(|| reject("Select one eligible AudioClip in Arrangement."))?;
        let Some(delivery) = self.audio_branch_inbox.borrow_mut().take_if(|delivery| {
            Some(delivery.window) == origin
                && delivery.generation == basis.generation
                && delivery.window.to_string() == basis.window
        }) else {
            return Err(reject(
                "Audio branches require the owning Arrangement window.",
            ));
        };
        let mut surface = std::mem::take(self.audio_branch_surface.get_mut());
        surface.synchronize(Some(basis.clone()));
        let result = if !surface.exhausted && surface.epoch == delivery.command.epoch {
            if let Some(action) = surface.offered.remove(&delivery.command.control) {
                surface.advance();
                surface.run(self, &basis, action, delivery.command.epoch)
            } else {
                Err(reject(
                    "This AudioClip branch action is no longer rendered.",
                ))
            }
        } else {
            Err(reject("This AudioClip branch action is stale."))
        };
        if let Err(error) = &result {
            surface.feedback.clone_from(&error.message);
            surface.rendered = None;
        }
        *self.audio_branch_surface.get_mut() = surface;
        result
    }
}

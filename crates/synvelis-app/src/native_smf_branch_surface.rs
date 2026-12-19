//! Arrangement-owned entry to the existing Creative Branch dispatcher.
//! No IPC caller can create the shell's single synchronous delivery.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use ruviform_ui::{
    WindowId,
    ipc::{ErrorBody, codes},
    view::{A11ySpec, ButtonSpec, ComponentSpec, ComponentVisualState, LabelSpec},
};
use serde_json::{Value, json};
use synvelis_project::{
    ClipId, Project, ProjectRevision, VariantSetId,
    controller::ProjectBaselineIdentity,
    diff::ObjectKind,
    variant::{SessionOptions, VariantScope},
};
use synvelis_workspace::variant_diff::{
    BranchPin, NativeSmfCandidateCommand, VariantDiffInput, VariantDiffIntent,
    VariantDiffViewAction, VariantDiffViewState, apply_variant_diff_action, project_variant_diff,
    variant_diff_authority, variant_diff_context, variant_diff_spec,
};

use crate::{
    app::{SynvelisApp, project_mutation_gate},
    screens::{key, main_view_id, panel},
};

#[path = "native_smf_branch_velocity.rs"]
mod velocity;

use velocity::{EditAction, Editor, input_velocity};

use super::{
    variant_diff_capabilities, variant_diff_compare_err, variant_diff_dispatch_err,
    variant_diff_reject_err,
};

pub(crate) const OP: &str = "syn.arrangement.smf-branches.action";
const PREFIX: &str = "synvelis.arrangement.smf-branches.";
const LIMIT: usize = 16;

#[derive(Clone)]
enum Action {
    Open,
    Close,
    Select(ClipId),
    Fork(ClipId),
    Add(VariantSetId, ClipId, BranchPin),
    Compare(VariantSetId, BranchPin),
    Preview,
    Confirm,
    Cancel,
    Edit(EditAction),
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
    velocity: Option<u8>,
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
    let (epoch, velocity) = command_value(target, control, action, params)?;
    Some(Command {
        epoch,
        control: control.to_owned(),
        velocity,
    })
}

pub(crate) fn valid_command(
    target: &str,
    control: &str,
    action: &str,
    params: Option<&Value>,
) -> bool {
    command_value(target, control, action, params).is_some()
}

fn command_value(
    target: &str,
    control: &str,
    action: &str,
    params: Option<&Value>,
) -> Option<(u64, Option<u8>)> {
    let hex = target.strip_prefix(PREFIX)?;
    if !control.starts_with("smf-branches.") || hex.len() != 16 {
        return None;
    }
    let epoch = u64::from_str_radix(hex, 16).ok().filter(|n| *n != 0)?;
    if control.starts_with(velocity::INPUT_PREFIX) {
        Some((epoch, Some(input_velocity(control, hex, action, params?)?)))
    } else if action == "invoke" && params.is_none() {
        Some((epoch, None))
    } else {
        None
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Owner {
    window: String,
    generation: u32,
    baseline: ProjectBaselineIdentity,
    revision: ProjectRevision,
}

impl Owner {
    fn same_mount(&self, other: &Self) -> bool {
        self.window == other.window
            && self.generation == other.generation
            && self.baseline == other.baseline
    }
}

#[derive(Default)]
pub(crate) struct Surface {
    owner: Option<Owner>,
    epoch: u64,
    exhausted: bool,
    open: bool,
    selected: Option<ClipId>,
    editor: Option<Editor>,
    compared: Option<VariantDiffInput>,
    pending: Option<VariantDiffIntent>,
    feedback: Option<String>,
    rendered: Option<Rc<ComponentSpec>>,
    commands: BTreeMap<String, Action>,
}

fn reject(text: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, text.into())
}

fn original_clip(project: &Project, clip: ClipId) -> bool {
    project
        .clips
        .get(&clip)
        .and_then(|entry| project.smf_documents.get(&entry.source_id))
        .is_some_and(|document| document.provenance.is_some())
}

fn label(id: &str, text: impl Into<String>) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: key(id),
        text: text.into(),
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn pin(
    set: &synvelis_project::variant::VariantSet,
    branch: synvelis_project::BranchId,
) -> Option<BranchPin> {
    Some(BranchPin {
        branch,
        revision: set.branches.get(&branch)?.content.revision(),
    })
}

fn readonly(mut node: ComponentSpec) -> Option<ComponentSpec> {
    match &mut node {
        ComponentSpec::Panel(panel) => {
            if panel.key.0 == "variant-diff.actions" {
                return None;
            }
            panel.children = std::mem::take(&mut panel.children)
                .into_iter()
                .filter_map(readonly)
                .collect();
        }
        ComponentSpec::Table(table) => table.selection = None,
        ComponentSpec::Button(_) => return None,
        _ => {}
    }
    Some(node)
}

impl Surface {
    fn advance(&mut self) {
        match self.epoch.checked_add(1) {
            Some(next) => self.epoch = next,
            None => self.exhausted = true,
        }
        self.commands.clear();
        self.rendered = None;
    }

    fn sync(&mut self, current: Option<Owner>) {
        if self.owner == current {
            return;
        }
        let same_mount = self
            .owner
            .as_ref()
            .zip(current.as_ref())
            .is_some_and(|(before, after)| before.same_mount(after));
        if !same_mount {
            self.open = false;
            self.selected = None;
            self.feedback = None;
        }
        self.compared = None;
        self.pending = None;
        self.editor = None;
        self.owner = current;
        self.advance();
    }

    fn button(&mut self, id: &str, title: impl Into<String>, command: Action) -> ComponentSpec {
        self.commands.insert(id.to_owned(), command);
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

    fn project(&mut self, project: &Project, owner: Option<Owner>) -> Option<Rc<ComponentSpec>> {
        self.sync(owner);
        if let Some(spec) = &self.rendered {
            return Some(Rc::clone(spec));
        }
        self.commands.clear();
        if self.owner.is_none() || self.exhausted {
            return None;
        }
        let mut clips: Vec<_> = project
            .clips
            .keys()
            .copied()
            .filter(|&id| original_clip(project, id))
            .take(LIMIT + 1)
            .collect();
        if clips.is_empty() {
            return None;
        }
        let mut rows = if self.open {
            vec![self.button("smf-branches.close", "Close MIDI branches", Action::Close)]
        } else {
            vec![self.button("smf-branches.open", "Open MIDI branches", Action::Open)]
        };
        if let Some(editor) = self.editor.clone().filter(|_| self.open) {
            self.draw_velocity(project, &editor, &mut rows);
        } else if self.open {
            if clips.len() > LIMIT {
                clips.truncate(LIMIT);
                rows.push(label(
                    "smf-branches.limit",
                    "Showing the first 16 native SMF clips.",
                ));
            }
            for (index, clip) in clips.into_iter().enumerate() {
                let track = project
                    .lanes
                    .get(&project.clips[&clip].lane_id)
                    .and_then(|lane| project.tracks.get(&lane.track_id))
                    .map_or("MIDI", |track| track.name.as_str());
                rows.push(self.button(
                    &format!("smf-branches.clip.{index}"),
                    format!("Choose {track} ({})", clip.to_tagged()),
                    Action::Select(clip),
                ));
            }
            if let Some(clip) = self.selected.filter(|&clip| original_clip(project, clip)) {
                self.draw_branches(project, clip, &mut rows);
            }
            self.draw_comparison(&mut rows);
        }
        if let Some(feedback) = &self.feedback {
            rows.push(label("smf-branches.feedback", feedback));
        }
        let spec = Rc::new(panel(
            "smf-branches.panel",
            Some("Creative MIDI branches"),
            rows,
        ));
        self.rendered = Some(Rc::clone(&spec));
        Some(spec)
    }

    fn draw_branches(&mut self, project: &Project, clip: ClipId, rows: &mut Vec<ComponentSpec>) {
        rows.push(label(
            "smf-branches.selected",
            format!("Selected clip: {}", clip.to_tagged()),
        ));
        let Some((id, set)) = project
            .variant_sets
            .iter()
            .find(|(_, set)| set.scope == (VariantScope::MidiClip { clip }))
        else {
            rows.push(self.button("smf-branches.fork", "Fork this clip", Action::Fork(clip)));
            return;
        };
        if let Some(live) = pin(set, set.adopted) {
            rows.push(label(
                "smf-branches.adopted",
                format!(
                    "Adopted: {} (revision {})",
                    live.branch.to_tagged(),
                    live.revision.raw()
                ),
            ));
            rows.push(self.button(
                "smf-branches.add",
                "Fork from the adopted branch",
                Action::Add(*id, clip, live),
            ));
        }
        let candidates = set
            .branches
            .keys()
            .copied()
            .filter(|branch| *branch != set.adopted);
        if candidates.clone().take(LIMIT + 1).count() > LIMIT {
            rows.push(label(
                "smf-branches.branch-limit",
                "Showing the first 16 candidate branches.",
            ));
        }
        for (index, branch) in candidates.take(LIMIT).enumerate() {
            if let Some(candidate) = pin(set, branch) {
                rows.push(self.button(
                    &format!("smf-branches.compare.{index}"),
                    format!(
                        "Compare {} (revision {}) with adopted",
                        branch.to_tagged(),
                        candidate.revision.raw()
                    ),
                    Action::Compare(*id, candidate.clone()),
                ));
                rows.push(self.button(
                    &format!("smf-branches.edit.{index}"),
                    format!("Edit {} velocity", branch.to_tagged()),
                    Action::Edit(EditAction::Begin {
                        set: *id,
                        clip,
                        candidate,
                    }),
                ));
            }
        }
    }

    fn draw_comparison(&mut self, rows: &mut Vec<ComponentSpec>) {
        let Some(input) = &self.compared else { return };
        let mut state = VariantDiffViewState::default();
        let view = project_variant_diff(input, &state);
        // Show the exact changed fields for the native clip overlay without
        // exposing the generic Difference Explorer's action bindings.
        state.selected_row = view
            .semantic
            .rows
            .iter()
            .position(|row| row.object_kind == ObjectKind::SmfClipVelocity);
        let evidence = readonly(variant_diff_spec(&view, &state).root);
        if self.pending.is_some() {
            rows.push(label("smf-branches.pending", format!(
                "Apply {} (revision {}) to the selected clip? This changes the project with one Undo.",
                input.context.right.branch.to_tagged(), input.context.right.revision.raw())));
            rows.push(self.button("smf-branches.confirm", "Confirm adoption", Action::Confirm));
            rows.push(self.button("smf-branches.cancel", "Cancel adoption", Action::Cancel));
        } else {
            rows.push(self.button("smf-branches.preview", "Preview adoption", Action::Preview));
        }
        rows.extend(evidence);
    }

    fn run(
        &mut self,
        app: &mut SynvelisApp,
        action: Action,
        owner: &Owner,
        epoch: u64,
        velocity: Option<u8>,
    ) -> Result<Value, ErrorBody> {
        let result = match action {
            Action::Open => {
                self.open = true;
                json!({"opened": true})
            }
            Action::Close => {
                self.open = false;
                self.selected = None;
                self.editor = None;
                self.compared = None;
                self.pending = None;
                json!({"closed": true})
            }
            Action::Select(clip) => {
                if !original_clip(app.workspace.session().project(), clip) {
                    return Err(reject("The selected SMF clip is no longer available."));
                }
                self.selected = Some(clip);
                self.compared = None;
                self.pending = None;
                json!({"clip": clip})
            }
            Action::Fork(clip) => {
                self.pending = None;
                app.native_smf_candidate(
                    &owner.baseline,
                    owner.revision,
                    &NativeSmfCandidateCommand::Fork { clip },
                )?;
                json!({"forked": true})
            }
            Action::Add(set, clip, parent) => {
                self.pending = None;
                app.native_smf_candidate(
                    &owner.baseline,
                    owner.revision,
                    &NativeSmfCandidateCommand::Add { set, clip, parent },
                )?;
                json!({"forked": true})
            }
            Action::Compare(set, ref candidate) => {
                self.pending = None;
                self.compared = Some(compare(app, set, candidate)?);
                json!({"compared": true})
            }
            Action::Preview => {
                self.preview(app)?;
                json!({"previewed": true})
            }
            Action::Cancel => {
                self.pending = None;
                json!({"cancelled": true})
            }
            Action::Confirm => self.confirm(app, epoch)?,
            Action::Edit(action) => return self.edit_velocity(app, owner, action, velocity),
        };
        self.feedback = None;
        Ok(result)
    }

    fn preview(&mut self, app: &mut SynvelisApp) -> Result<(), ErrorBody> {
        self.pending = None;
        let input = self
            .compared
            .as_ref()
            .ok_or_else(|| reject("Compare a candidate first."))?;
        let preview = adopt_intent(input, false)?;
        let confirm = adopt_intent(input, true)?;
        app.ui
            .variant_diff
            .engine
            .adopt_preview(
                app.workspace.session().project(),
                &input.authority,
                &preview,
            )
            .map_err(|err| variant_diff_dispatch_err(&err))?;
        self.pending = Some(confirm);
        Ok(())
    }

    fn confirm(&mut self, app: &mut SynvelisApp, epoch: u64) -> Result<Value, ErrorBody> {
        let intent = self
            .pending
            .take()
            .ok_or_else(|| reject("There is no current preview to confirm."))?;
        let input = self
            .compared
            .as_ref()
            .ok_or_else(|| reject("The comparison is no longer current."))?;
        project_mutation_gate(app.workspace.session(), "adopting a MIDI branch")?;
        // Reference the host's consumed, exact rendered confirmation. The
        // existing adopt dispatcher still validates pins/scope and owns
        // the mutation; this is not an external capability or grant.
        let ticket = format!("native-arrangement-adopt:{epoch:016x}");
        let receipt = app.variant_diff_run_adopt(&input.authority, &intent, Some(ticket))?;
        self.compared = None;
        Ok(receipt)
    }
}

fn adopt_intent(input: &VariantDiffInput, confirm: bool) -> Result<VariantDiffIntent, ErrorBody> {
    let mut state = VariantDiffViewState::default();
    let view = project_variant_diff(input, &state);
    let target = input.context.right.clone();
    let action = if confirm {
        VariantDiffViewAction::Adopt { target }
    } else {
        VariantDiffViewAction::AdoptPreview { target }
    };
    apply_variant_diff_action(&mut state, &view, &input.authority, &action)
        .map_err(variant_diff_reject_err)?
        .ok_or_else(|| reject("The current comparison cannot be adopted."))
}

fn compare(
    app: &mut SynvelisApp,
    id: VariantSetId,
    right: &BranchPin,
) -> Result<VariantDiffInput, ErrorBody> {
    app.variant_diff_ensure_engine();
    let session = app.workspace.session();
    let project = session.project();
    let revision = session.revision();
    let set = project
        .variant_sets
        .get(&id)
        .ok_or_else(|| reject("The variant set is no longer available."))?;
    let left =
        pin(set, set.adopted).ok_or_else(|| reject("The adopted branch is not available."))?;
    let authority = variant_diff_authority(project, id, revision, &app.variant_diff_observations())
        .map_err(|err| reject(err.to_string()))?;
    let context = variant_diff_context(project, id, left.clone(), right.clone(), revision)
        .map_err(|err| reject(err.to_string()))?;
    let layers = app
        .ui
        .variant_diff
        .engine
        .compare(
            project,
            id,
            &left,
            right,
            revision,
            &SessionOptions::default(),
            None,
        )
        .map_err(|err| variant_diff_compare_err(&err))?;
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
    fn native_branch_owner(&self) -> Option<Owner> {
        self.bundle_path.as_ref()?;
        let (window, generation, attached) = self.ui.controls.view_state(&main_view_id())?;
        let session = self.workspace.session();
        Some(Owner {
            window: window.filter(|_| attached)?.to_owned(),
            generation,
            baseline: session.controller().baseline_identity(),
            revision: session.revision(),
        })
    }

    pub(crate) fn native_branch_projection(&self) -> Option<Rc<ComponentSpec>> {
        self.native_branch_surface.borrow_mut().project(
            self.workspace.session().project(),
            self.native_branch_owner(),
        )
    }

    pub(crate) fn call_native_branch(
        &mut self,
        params: &Value,
        origin: Option<WindowId>,
    ) -> Result<Value, ErrorBody> {
        if !params.as_object().is_some_and(serde_json::Map::is_empty) {
            return Err(reject(
                "MIDI branches require the attached Arrangement panel.",
            ));
        }
        let owner = self
            .native_branch_owner()
            .ok_or_else(|| reject("Arrangement is not attached."))?;
        let Some(delivery) = self.native_branch_inbox.borrow_mut().take_if(|delivery| {
            Some(delivery.window) == origin
                && delivery.generation == owner.generation
                && owner.window == delivery.window.to_string()
        }) else {
            return Err(reject(
                "MIDI branches require the owning Arrangement window.",
            ));
        };
        let mut surface = std::mem::take(self.native_branch_surface.get_mut());
        let current =
            surface.owner.as_ref() == Some(&owner) && surface.epoch == delivery.command.epoch;
        let result = if current {
            if let Some(action) = surface.commands.remove(&delivery.command.control) {
                surface.advance();
                surface.run(
                    self,
                    action,
                    &owner,
                    delivery.command.epoch,
                    delivery.command.velocity,
                )
            } else {
                Err(reject("This MIDI branch action is no longer rendered."))
            }
        } else {
            Err(reject("This MIDI branch action is stale."))
        };
        if let Err(error) = &result {
            surface.feedback = Some(error.message.clone());
            surface.rendered = None;
        }
        *self.native_branch_surface.get_mut() = surface;
        result
    }
}

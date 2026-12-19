//! Edit one pinned non-adopted candidate using the original MIDI note address.

use ruviform_ui::{
    ipc::ErrorBody,
    view::{A11ySpec, ComponentSpec, ComponentVisualState, InputSpec, InputValueSpec},
};
use serde_json::{Value, json};
use synvelis_project::{
    ClipId, Project, VariantSetId,
    smf::{SmfClipNoteVelocityTarget, SmfEventKind, SmfNoteBinding, SmfNoteOccurrence},
    variant::VariantScope,
};
use synvelis_workspace::variant_diff::{
    BranchPin, NativeSmfCandidateCommand, NativeSmfCandidateReceipt,
};

use super::{Action, Owner, PREFIX, Surface, key, label, original_clip, pin, reject};
use crate::SynvelisApp;

pub(super) const INPUT_PREFIX: &str = "smf-branches.velocity.";
const INPUT_ACTION: &str = "edit-velocity";
const PAGE_SIZE: usize = 8;

#[derive(Clone)]
pub(super) enum EditAction {
    Begin {
        set: VariantSetId,
        clip: ClipId,
        candidate: BranchPin,
    },
    ShowNotes(usize),
    PickNote(SmfNoteOccurrence),
    Submit,
    Cancel,
}

#[derive(Clone)]
pub(super) struct Editor {
    set: VariantSetId,
    clip: ClipId,
    candidate: BranchPin,
    page: usize,
    binding: Option<SmfNoteBinding>,
}

pub(super) fn input_velocity(control: &str, hex: &str, action: &str, params: &Value) -> Option<u8> {
    if control.strip_prefix(INPUT_PREFIX)? != hex || action != INPUT_ACTION {
        return None;
    }
    let params = params.as_object().filter(|object| object.len() == 1)?;
    let velocity = u8::try_from(params.get("velocity")?.as_u64()?).ok()?;
    (1..=127).contains(&velocity).then_some(velocity)
}

impl Editor {
    fn require_current(&self, project: &Project) -> Result<(), ErrorBody> {
        let valid = original_clip(project, self.clip)
            && project.variant_sets.get(&self.set).is_some_and(|set| {
                set.scope == (VariantScope::MidiClip { clip: self.clip })
                    && set.adopted != self.candidate.branch
                    && pin(set, self.candidate.branch).as_ref() == Some(&self.candidate)
            });
        if valid {
            Ok(())
        } else {
            Err(reject(
                "This candidate is no longer an editable pinned branch.",
            ))
        }
    }

    fn select(&mut self, project: &Project, onset: SmfNoteOccurrence) -> Result<(), ErrorBody> {
        self.require_current(project)?;
        let source = project.clips[&self.clip].source_id;
        self.binding = Some(
            project
                .preview_smf_note_binding(source, onset)
                .map_err(|error| {
                    reject(format!(
                        "Original MIDI note is not uniquely editable: {error}"
                    ))
                })?,
        );
        Ok(())
    }
}

impl Surface {
    pub(super) fn draw_velocity(
        &mut self,
        project: &Project,
        editor: &Editor,
        rows: &mut Vec<ComponentSpec>,
    ) {
        rows.push(self.button(
            "smf-branches.edit-cancel",
            "Cancel candidate edit",
            Action::Edit(EditAction::Cancel),
        ));
        if let Err(error) = editor.require_current(project) {
            rows.push(label("smf-branches.edit-stale", error.message));
            return;
        }
        rows.push(label(
            "smf-branches.edit-owner",
            format!(
                "Candidate {} · revision {} · clip {} (not adopted)",
                editor.candidate.branch.to_tagged(),
                editor.candidate.revision.raw(),
                editor.clip.to_tagged(),
            ),
        ));
        if let Some(binding) = &editor.binding {
            self.draw_velocity_input(editor.page, binding, rows);
        } else {
            self.draw_notes(project, editor, rows);
        }
    }

    fn draw_velocity_input(
        &mut self,
        page: usize,
        binding: &SmfNoteBinding,
        rows: &mut Vec<ComponentSpec>,
    ) {
        rows.push(label(
            "smf-branches.edit-note",
            format!(
                "Original track {}, event {} · tick {} · channel {} · key {} · original velocity {}",
                binding.onset.track,
                binding.onset.ordinal,
                binding.spec.start.value(),
                binding.spec.channel + 1,
                binding.spec.key,
                binding.spec.velocity,
            ),
        ));
        // The rendered action and the editor key rotate together. A draft
        // typed for a prior mount, note, branch or revision is never reused.
        let id = format!("{INPUT_PREFIX}{:016x}", self.epoch);
        self.commands
            .insert(id.clone(), Action::Edit(EditAction::Submit));
        rows.push(ComponentSpec::Input(InputSpec {
            key: key(&id),
            label: "Candidate velocity (1–127, Enter to apply)".to_owned(),
            target: format!("{PREFIX}{:016x}", self.epoch),
            action: INPUT_ACTION.to_owned(),
            param: "velocity".to_owned(),
            value: InputValueSpec::Integer {
                min: Some(1),
                max: Some(127),
            },
            a11y: A11ySpec::default(),
            visual: ComponentVisualState::default(),
        }));
        rows.push(self.button(
            "smf-branches.edit-different-note",
            "Choose another original note",
            Action::Edit(EditAction::ShowNotes(page)),
        ));
    }

    fn draw_notes(&mut self, project: &Project, editor: &Editor, rows: &mut Vec<ComponentSpec>) {
        let source = project.clips[&editor.clip].source_id;
        let doc = &project.smf_documents[&source];
        let onsets = doc.tracks.iter().enumerate().flat_map(|(track, records)| {
            records
                .events
                .iter()
                .enumerate()
                .filter_map(move |(ordinal, e)| {
                    if let SmfEventKind::NoteOn { channel, key, .. } = e.kind {
                        Some((SmfNoteOccurrence { track, ordinal }, e.tick, channel, key))
                    } else {
                        None
                    }
                })
        });
        let mut page = onsets.skip(editor.page).take(PAGE_SIZE + 1).peekable();
        if page.peek().is_none() {
            rows.push(label(
                "smf-branches.edit-no-notes",
                "No original note onsets here.",
            ));
        }
        for (index, (onset, tick, channel, key)) in page.by_ref().take(PAGE_SIZE).enumerate() {
            rows.push(self.button(
                &format!("smf-branches.edit-note.{index}"),
                format!(
                    "Track {} event {} · tick {} · channel {} · key {key}",
                    onset.track,
                    onset.ordinal,
                    tick.value(),
                    channel + 1
                ),
                Action::Edit(EditAction::PickNote(onset)),
            ));
        }
        if editor.page > 0 {
            rows.push(self.button(
                "smf-branches.edit-prev",
                "Previous original notes",
                Action::Edit(EditAction::ShowNotes(editor.page.saturating_sub(PAGE_SIZE))),
            ));
        }
        if page.peek().is_some() {
            rows.push(self.button(
                "smf-branches.edit-next",
                "Next original notes",
                Action::Edit(EditAction::ShowNotes(editor.page + PAGE_SIZE)),
            ));
        }
    }

    pub(super) fn edit_velocity(
        &mut self,
        app: &mut SynvelisApp,
        owner: &Owner,
        action: EditAction,
        velocity: Option<u8>,
    ) -> Result<Value, ErrorBody> {
        self.feedback = None;
        let project = app.workspace.session().project();
        match action {
            EditAction::Begin {
                set,
                clip,
                candidate,
            } => {
                let editor = Editor {
                    set,
                    clip,
                    candidate,
                    page: 0,
                    binding: None,
                };
                editor.require_current(project)?;
                self.editor = Some(editor);
                self.compared = None;
                self.pending = None;
            }
            EditAction::ShowNotes(page) => {
                let editor = self.editor_mut()?;
                editor.require_current(project)?;
                editor.page = page;
                editor.binding = None;
            }
            EditAction::PickNote(onset) => self.editor_mut()?.select(project, onset)?,
            EditAction::Cancel => self.editor = None,
            EditAction::Submit => {
                let velocity = velocity.ok_or_else(|| reject("Enter a velocity from 1 to 127."))?;
                return self.write_velocity(app, owner, velocity);
            }
        }
        Ok(json!({ "editing": self.editor.is_some() }))
    }

    fn editor_mut(&mut self) -> Result<&mut Editor, ErrorBody> {
        self.editor
            .as_mut()
            .ok_or_else(|| reject("Choose a candidate to edit first."))
    }

    fn write_velocity(
        &mut self,
        app: &mut SynvelisApp,
        owner: &Owner,
        velocity: u8,
    ) -> Result<Value, ErrorBody> {
        let editor = self.editor_mut()?;
        editor.require_current(app.workspace.session().project())?;
        let target = editor
            .binding
            .as_ref()
            .map(SmfClipNoteVelocityTarget::from)
            .ok_or_else(|| reject("Choose an original note to edit first."))?;
        let receipt = app.native_smf_candidate(
            &owner.baseline,
            owner.revision,
            &NativeSmfCandidateCommand::EditVelocity {
                set: editor.set,
                clip: editor.clip,
                candidate: editor.candidate.clone(),
                target,
                velocity,
            },
        )?;
        let NativeSmfCandidateReceipt::Edited(receipt) = receipt else {
            unreachable!("this typed command can only return an edit receipt")
        };
        self.feedback = Some(format!(
            "Candidate {} was edited. Compare it again before adoption.",
            receipt.branch.to_tagged()
        ));
        self.editor = None;
        Ok(json!({ "candidate_edited": true }))
    }
}

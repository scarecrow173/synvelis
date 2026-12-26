//! Mounted `ClipGain` authoring for the existing finite linked Bake contract.
//! The view owns drafts and a non-cloneable prepare ticket, never project truth.

use std::{cell::RefCell, rc::Rc};

use ruviform_ui::{
    WindowId,
    ipc::{ErrorBody, codes},
    view::{
        A11ySpec, ButtonSpec, CellValue, ComponentSpec, ComponentVisualState, InputSpec,
        InputValueSpec, LabelSpec, TableSelectionSpec, TableSpec,
    },
};
use serde_json::{Value, json};
use synvelis_project::{
    AutomationTimeScope, BeatPoint, ClipId, ControlOwner, LfoShape, ModulationAssignmentId,
    ModulationSourceId, ParamMapping, ParameterRole, ParameterTargetId, Polarity, Project,
    ProjectOp, ProjectRevision, SessionFrame, SessionRange, SourceKind, Transform, ValueKind,
    control::{
        bake::{BakePreviewIntent, MAX_BAKE_PREVIEW_POINTS, PreparedBake, prepare_bake},
        clip_gain::{self, ClipGainGrid},
    },
    controller::ProjectBaselineIdentity,
};
use synvelis_workspace::SemanticTarget;

use crate::{
    SynvelisApp,
    app::project_mutation_gate,
    control_route::AppControlRoute,
    screens::{key, main_view_id, main_view_instance, panel},
};

pub(crate) const OP: &str = "syn.arrangement.clip-gain.mounted";
const TARGET: &str = "synvelis.clip-gain.";
const PAGE_SIZE: usize = 8;
const RANGE_HINT: &str = "Clip-local start,end frames (half-open, exact grid).";
const STEP_HINT: &str = "Two StepSeq values [-1,1], step beat numerator, denominator.";
const ATTACH_HINT: &str = "Depth [-1,1], bipolar or unipolar (e.g. -0.5,bipolar).";

fn invalid(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(codes::INVALID_PARAMS, message)
}

fn refused(error: impl std::fmt::Display) -> ErrorBody {
    ErrorBody::new(codes::SERVICE_ERROR, error.to_string())
}

pub(crate) fn owns_target(target: &str) -> bool {
    target.starts_with(TARGET)
}

/// Validate only exact mounted component actions; actual selection and
/// revision admission remains in the consumed screen offer.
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
        ("select", Some(Value::Object(fields))) if control == "clip-gain.sources" => {
            fields.len() == 1 && fields.get("row").is_some_and(Value::is_u64)
        }
        (action @ ("create-source" | "attach" | "preview"), Some(Value::Object(fields)))
            if control == format!("clip-gain.{action}.{serial}") =>
        {
            fields.len() == 1 && fields.get("text").is_some_and(Value::is_string)
        }
        (action @ ("create" | "first" | "next" | "apply" | "cancel" | "remove"), None) => {
            control == format!("clip-gain.{action}")
        }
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

#[derive(Clone, PartialEq, Eq)]
struct Basis {
    mount: Mount,
    owner: ProjectBaselineIdentity,
    revision: ProjectRevision,
    clip: ClipId,
    rate: u32,
    editable: bool,
}

impl Basis {
    fn current(app: &SynvelisApp) -> Option<Self> {
        let session = app.workspace.session();
        let rate = match app.control_route()? {
            AppControlRoute::Legacy(engine) => engine.freeze_engine_config().sample_rate,
            AppControlRoute::Split(engine) => engine.freeze_engine_config().sample_rate,
        };
        Some(Self {
            mount: app.clip_gain_mount()?,
            owner: session.controller().baseline_identity(),
            revision: session.revision(),
            clip: selected_clip(app)?,
            rate,
            editable: !app.recorder.active()
                && project_mutation_gate(session, "editing Clip Gain").is_ok(),
        })
    }

    fn same_selection(&self, other: &Self) -> bool {
        self.mount == other.mount && self.owner == other.owner && self.clip == other.clip
    }
}

fn selected_clip(app: &SynvelisApp) -> Option<ClipId> {
    let state = app.workspace.state(main_view_instance()).ok()?;
    let [SemanticTarget::Clip(clip)] = state
        .object_selections
        .active_selection()
        .targets
        .as_slice()
    else {
        return None;
    };
    app.workspace
        .session()
        .project()
        .clips
        .contains_key(clip)
        .then_some(*clip)
}

fn compatible_kind(kind: &SourceKind) -> bool {
    matches!(
        kind,
        SourceKind::Macro { .. }
            | SourceKind::StepSeq { .. }
            | SourceKind::Lfo {
                shape: LfoShape::Square,
                ..
            }
    )
}

fn compatible_sources(
    project: &Project,
    clip: ClipId,
    page: usize,
) -> (Vec<ModulationSourceId>, bool) {
    let owned = project
        .control
        .sources
        .values()
        .filter(|s| s.owner == ControlOwner::Clip(clip));
    let shared = project
        .control
        .sources
        .values()
        .filter(|s| s.owner == ControlOwner::Project);
    // Clip-owned sources first. A project with many global sources must
    // not hide the source the user just explicitly created for this clip.
    let mut ids: Vec<_> = owned
        .chain(shared)
        .filter(|s| compatible_kind(&s.kind))
        .skip(page.saturating_mul(PAGE_SIZE))
        .take(PAGE_SIZE + 1)
        .map(|s| s.id)
        .collect();
    let more = ids.len() > PAGE_SIZE;
    ids.truncate(PAGE_SIZE);
    (ids, more)
}

fn compatible_source(project: &Project, clip: ClipId, id: ModulationSourceId) -> bool {
    project.control.sources.get(&id).is_some_and(|source| {
        (source.owner == ControlOwner::Clip(clip) || source.owner == ControlOwner::Project)
            && compatible_kind(&source.kind)
    })
}

fn source_description(kind: &SourceKind) -> String {
    match kind {
        SourceKind::Macro { value } => format!("Macro {value}"),
        SourceKind::StepSeq { values, step } => {
            format!("StepSeq ({} steps, {step} beat)", values.len())
        }
        SourceKind::Lfo {
            rate,
            shape: LfoShape::Square,
            bipolar,
        } => format!("Square {rate} (bipolar={bipolar})"),
        _ => "Unsupported".into(),
    }
}

fn assignment(project: &Project, target: ParameterTargetId) -> Option<ModulationAssignmentId> {
    project
        .control
        .assignments
        .values()
        .find(|a| a.target == target && a.enabled)
        .map(|a| a.id)
}

struct Preview {
    ticket: Box<PreparedBake>,
    start: i64,
    end: i64,
    low: f64,
    high: f64,
}

#[derive(Default)]
pub(crate) struct Screen {
    basis: Option<Basis>,
    serial: u64,
    page: usize,
    selected_source: Option<ModulationSourceId>,
    preview: Option<Preview>,
    notice: String,
}

impl Screen {
    fn bump(&mut self) -> Result<(), ErrorBody> {
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or_else(|| invalid("Clip Gain view action serial exhausted."))?;
        Ok(())
    }

    fn synchronize(&mut self, app: &SynvelisApp) -> Result<(), ErrorBody> {
        let next = Basis::current(app);
        if self.basis != next {
            let same = self
                .basis
                .as_ref()
                .zip(next.as_ref())
                .is_some_and(|(old, new)| old.same_selection(new));
            if !same {
                self.notice.clear();
            }
            if self.preview.take().is_some() {
                "Preview retired: selection, revision, mount, rate or edit availability changed."
                    .clone_into(&mut self.notice);
            }
            self.basis = next;
            self.page = 0;
            self.selected_source = None;
            self.bump()?;
        }
        Ok(())
    }

    fn target(&self) -> String {
        format!("{TARGET}{}", self.serial)
    }

    fn button(&self, action: &str, title: &str) -> ComponentSpec {
        ComponentSpec::Button(ButtonSpec {
            key: key(&format!("clip-gain.{action}")),
            label: title.into(),
            target: self.target(),
            action: action.into(),
            params: None,
            visual: ComponentVisualState::default(),
            a11y: A11ySpec::default(),
        })
    }

    fn input(&self, action: &str, title: &str) -> ComponentSpec {
        ComponentSpec::Input(InputSpec {
            // Input drafts are tied to the same serial as their offer.
            key: key(&format!("clip-gain.{action}.{}", self.serial)),
            label: title.into(),
            target: self.target(),
            action: action.into(),
            param: "text".into(),
            value: InputValueSpec::Text,
            visual: ComponentVisualState::default(),
            a11y: A11ySpec::default(),
        })
    }

    fn sources(&self, project: &Project, basis: &Basis) -> Vec<ComponentSpec> {
        let (ids, more) = compatible_sources(project, basis.clip, self.page);
        let mut entries = vec![
            label("clip-gain.source-hint", STEP_HINT),
            self.input("create-source", "Create StepSeq source (Enter)"),
            ComponentSpec::Table(TableSpec {
                key: key("clip-gain.sources"),
                columns: vec!["Source".into(), "Recipe".into()],
                rows: ids
                    .iter()
                    .map(|id| {
                        vec![
                            Some(CellValue::Text(id.to_tagged())),
                            Some(CellValue::Text(source_description(
                                &project.control.sources[id].kind,
                            ))),
                        ]
                    })
                    .collect(),
                selection: Some(TableSelectionSpec {
                    target: self.target(),
                }),
                visual: ComponentVisualState::default(),
                a11y: A11ySpec {
                    label: Some("Compatible Clip Gain modulation sources".into()),
                    ..A11ySpec::default()
                },
            }),
        ];
        if self.page > 0 {
            entries.push(self.button("first", "First sources"));
        }
        if more {
            entries.push(self.button("next", "Next sources"));
        }
        if let Some(source) = self
            .selected_source
            .filter(|id| compatible_source(project, basis.clip, *id))
        {
            entries.extend([
                label(
                    "clip-gain.source",
                    format!("Selected source: {}", source.to_tagged()),
                ),
                label("clip-gain.attach-hint", ATTACH_HINT),
                self.input("attach", "Attach source (Enter)"),
            ]);
        }
        entries
    }

    fn bake_entries(
        &self,
        project: &Project,
        basis: &Basis,
        target: ParameterTargetId,
        grid: ClipGainGrid,
    ) -> Vec<ComponentSpec> {
        let Some(assignment) = assignment(project, target) else {
            return self.sources(project, basis);
        };
        let mut entries = vec![label(
            "clip-gain.assignment",
            format!("Assignment: {}", assignment.to_tagged()),
        )];
        if let Some(preview) = &self.preview {
            entries.extend([
                label("clip-gain.preview-result",format!(
                    "Preview [{}, {}) at {} Hz; {} exact frames; amplitude {:.6}..{:.6}. Not applied.",
                    preview.start,preview.end,basis.rate,preview.ticket.baked().region().points.len(),preview.low,preview.high)),
                self.button("apply","Apply Bake"),
                self.button("cancel","Cancel Preview"),
            ]);
        } else {
            entries.extend([
                label(
                    "clip-gain.range-hint",
                    format!(
                        "{RANGE_HINT} 0..{}; limit {} frames; one range per target.",
                        grid.frames
                            .end()
                            .frames_since(grid.frames.start())
                            .unwrap_or(0),
                        MAX_BAKE_PREVIEW_POINTS
                    ),
                ),
                self.input("preview", "Preview Bake range (Enter)"),
            ]);
        }
        entries
    }

    fn entries(&self, app: &SynvelisApp) -> Vec<ComponentSpec> {
        let mut entries = vec![label("clip-gain.feedback", &self.notice)];
        let Some(basis) = &self.basis else {
            entries.push(label(
                "clip-gain.selection",
                selected_clip(app).map_or_else(
                    || "Select one Arrangement clip.".into(),
                    |clip| {
                        format!(
                            "Clip {}: attach an engine and mounted Arrangement view.",
                            clip.to_tagged()
                        )
                    },
                ),
            ));
            return entries;
        };
        let project = app.workspace.session().project();
        entries.push(label(
            "clip-gain.selection",
            format!("Clip: {}", basis.clip.to_tagged()),
        ));
        entries.push(label(
            "clip-gain.rate",
            format!(
                "Actual configured rate: {} Hz; direct linked natural clip.",
                basis.rate
            ),
        ));
        let target = clip_gain::target_of(project, basis.clip);
        if let Some(target) = target {
            entries.push(label(
                "clip-gain.target",
                format!("Clip Gain: {}", target.to_tagged()),
            ));
            if let Some(baked) = project.baked_automation.get(&target) {
                let range = baked.region().range;
                entries.push(label(
                    "clip-gain.baked",
                    format!(
                        "Baked local beats [{}, {}) at {} Hz; {} exact frames. Original retained.",
                        range.start(),
                        range.end(),
                        baked.sample_rate(),
                        baked.region().points.len()
                    ),
                ));
                if baked.sample_rate().get() != basis.rate {
                    entries.push(label(
                        "clip-gain.rate-warning",
                        "Playback rate differs; remove Bake and re-preview.",
                    ));
                }
                if basis.editable {
                    entries.push(self.button("remove", "Remove Bake"));
                } else {
                    entries.push(label("clip-gain.unavailable", "Stop transport and recording; disable automation record before Clip Gain authoring."));
                }
                return entries;
            }
        }
        let grid = match clip_gain::exact_grid(project, basis.clip, basis.rate) {
            Ok(grid) => grid,
            Err(error) => {
                entries.push(label(
                    "clip-gain.unavailable",
                    format!("Unavailable: {error}"),
                ));
                return entries;
            }
        };
        if !basis.editable {
            entries.push(label(
                "clip-gain.unavailable",
                "Stop transport and recording; disable automation record before Clip Gain authoring.",
            ));
            return entries;
        }
        if let Some(target) = target {
            if let Err(error) = clip_gain::validate_inputs(project, target) {
                entries.push(label(
                    "clip-gain.unavailable",
                    format!("Unavailable: {error}"),
                ));
            } else {
                entries.extend(self.bake_entries(project, basis, target, grid));
            }
        } else {
            entries.push(self.button("create", "Create Clip Gain (100% unity)"));
        }
        entries
    }
}

fn label(id: &str, text: impl Into<String>) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: key(id),
        text: text.into(),
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn input_text(delivery: &Delivery) -> Result<&str, ErrorBody> {
    delivery
        .params
        .as_ref()
        .and_then(|v| v.get("text"))
        .and_then(Value::as_str)
        .filter(|text| text.len() <= 128)
        .ok_or_else(|| invalid("A bounded explicit text value is required."))
}

fn parse_step_source(text: &str) -> Result<SourceKind, ErrorBody> {
    let fields: Vec<_> = text.split(',').map(str::trim).collect();
    let [a, b, n, d] = fields.as_slice() else {
        return Err(invalid(STEP_HINT));
    };
    let value = |v: &str| {
        v.parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && (-1.0..=1.0).contains(v))
            .ok_or_else(|| invalid(STEP_HINT))
    };
    let numerator = n
        .parse::<i64>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| invalid(STEP_HINT))?;
    let denominator = d
        .parse::<u32>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| invalid(STEP_HINT))?;
    let step = BeatPoint::new(numerator, denominator).map_err(refused)?;
    Ok(SourceKind::StepSeq {
        values: vec![value(a)?, value(b)?],
        step,
    })
}

fn parse_attach(text: &str) -> Result<(f64, Polarity), ErrorBody> {
    let fields: Vec<_> = text.split(',').map(str::trim).collect();
    let [depth, polarity] = fields.as_slice() else {
        return Err(invalid(ATTACH_HINT));
    };
    let depth = depth
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && (-1.0..=1.0).contains(v))
        .ok_or_else(|| invalid(ATTACH_HINT))?;
    let polarity = match *polarity {
        "bipolar" => Polarity::Bipolar,
        "unipolar" => Polarity::Unipolar,
        _ => return Err(invalid(ATTACH_HINT)),
    };
    Ok((depth, polarity))
}

fn parse_range(text: &str, grid: ClipGainGrid) -> Result<(i64, i64, SessionRange), ErrorBody> {
    let fields: Vec<_> = text.split(',').map(str::trim).collect();
    let [a, b] = fields.as_slice() else {
        return Err(invalid(RANGE_HINT));
    };
    let start = a.parse::<i64>().map_err(|_| invalid(RANGE_HINT))?;
    let end = b.parse::<i64>().map_err(|_| invalid(RANGE_HINT))?;
    let extent = grid
        .frames
        .end()
        .frames_since(grid.frames.start())
        .map_err(refused)?;
    if start < 0
        || end <= start
        || end > extent
        || usize::try_from(end - start).map_or(true, |n| n > MAX_BAKE_PREVIEW_POINTS)
    {
        return Err(invalid(format!(
            "Range must lie within 0..{extent}, be nonempty, and contain no more than {MAX_BAKE_PREVIEW_POINTS} exact frames."
        )));
    }
    let frame = |local: i64| -> Result<SessionFrame, ErrorBody> {
        let absolute = grid
            .frames
            .start()
            .value()
            .checked_add(local)
            .ok_or_else(|| invalid("Frame overflow."))?;
        SessionFrame::new(absolute).map_err(refused)
    };
    let range = SessionRange::try_new(frame(start)?, frame(end)?).map_err(refused)?;
    Ok((start, end, range))
}

impl Screen {
    fn commit(
        &mut self,
        app: &mut SynvelisApp,
        basis: &Basis,
        op: ProjectOp,
        notice: &str,
    ) -> Result<Value, ErrorBody> {
        let revision = app
            .workspace
            .session_mut()
            .apply(op, basis.revision)
            .map_err(refused)?;
        notice.clone_into(&mut self.notice);
        self.preview = None;
        self.synchronize(app)?;
        Ok(json!({"status":"applied","clip_id":basis.clip.to_tagged(),"revision":revision.0}))
    }

    fn source_action(
        &mut self,
        app: &mut SynvelisApp,
        basis: &Basis,
        target: ParameterTargetId,
        delivery: &Delivery,
    ) -> Result<Value, ErrorBody> {
        let project = app.workspace.session().project();
        if assignment(project, target).is_some()
            || self.preview.is_some()
            || project.baked_automation.contains_key(&target)
        {
            return Err(invalid(
                "This Clip Gain already has an active assignment or Bake.",
            ));
        }
        let (ids, more) = compatible_sources(project, basis.clip, self.page);
        match delivery.action.as_str() {
            "select" => {
                let row = delivery
                    .params
                    .as_ref()
                    .and_then(|v| v.get("row"))
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| invalid("Select a compatible source row."))?;
                self.selected_source = Some(
                    *ids.get(row)
                        .ok_or_else(|| invalid("The source row changed."))?,
                );
                self.bump()?;
                Ok(json!({"selected":true}))
            }
            "first" if self.page > 0 => {
                self.page = 0;
                self.selected_source = None;
                self.bump()?;
                Ok(json!({"page":self.page}))
            }
            "next" if more => {
                self.page = self
                    .page
                    .checked_add(1)
                    .ok_or_else(|| invalid("Source page overflow."))?;
                self.selected_source = None;
                self.bump()?;
                Ok(json!({"page":self.page}))
            }
            "create-source" => {
                let kind = parse_step_source(input_text(delivery)?)?;
                self.commit(
                    app,
                    basis,
                    ProjectOp::AddModulationSource {
                        owner: ControlOwner::Clip(basis.clip),
                        kind,
                    },
                    "Created StepSeq source. Select its row to attach explicitly.",
                )
            }
            "attach" => {
                let source = self
                    .selected_source
                    .filter(|id| compatible_source(project, basis.clip, *id))
                    .ok_or_else(|| invalid("Select a compatible source first."))?;
                let (depth, polarity) = parse_attach(input_text(delivery)?)?;
                self.commit(
                    app,
                    basis,
                    ProjectOp::AddModulationAssignment {
                        source,
                        target,
                        depth,
                        depth_source: None,
                        polarity,
                        transform: Transform::Identity,
                        enabled: true,
                    },
                    "Attached direct modulation. Preview a local range before Apply.",
                )
            }
            _ => Err(invalid("Use the current Clip Gain source form.")),
        }
    }

    fn preview(
        &mut self,
        app: &SynvelisApp,
        basis: &Basis,
        target: ParameterTargetId,
        grid: ClipGainGrid,
        delivery: &Delivery,
    ) -> Result<Value, ErrorBody> {
        if self.preview.is_some() {
            return Err(invalid("Cancel the current Preview first."));
        }
        let session = app.workspace.session();
        let assignment = assignment(session.project(), target)
            .ok_or_else(|| invalid("Attach one compatible direct source first."))?;
        let (start, end, frames) = parse_range(input_text(delivery)?, grid)?;
        let count =
            usize::try_from(end - start).map_err(|_| invalid("Preview length overflow."))?;
        let intent = BakePreviewIntent {
            project: session.project().project_id,
            revision: basis.revision,
            target,
            assignment,
            frames,
            sample_rate: basis.rate,
            max_points: count,
        };
        let ticket = prepare_bake(intent, session.controller(), || false).map_err(refused)?;
        let (low, high) = ticket
            .preview()
            .samples()
            .iter()
            .fold((1.0_f64, 0.0_f64), |(low, high), s| {
                (low.min(s.host_normalized), high.max(s.host_normalized))
            });
        self.preview = Some(Preview {
            ticket: Box::new(ticket),
            start,
            end,
            low,
            high,
        });
        "Preview ready. Apply commits one Undo; Cancel changes nothing."
            .clone_into(&mut self.notice);
        self.bump()?;
        Ok(
            json!({"preview_ready":true,"clip_id":basis.clip.to_tagged(),"revision":basis.revision.0,"frames":count}),
        )
    }

    fn accept_preview(
        &mut self,
        app: &mut SynvelisApp,
        basis: &Basis,
        target: ParameterTargetId,
    ) -> Result<Value, ErrorBody> {
        let preview = self
            .preview
            .take()
            .ok_or_else(|| invalid("Prepare a current Preview first."))?;
        if preview.ticket.baked().clip_owner() != Some(basis.clip)
            || preview.ticket.preview().intent().target != target
        {
            return Err(invalid("The Preview belongs to another placement."));
        }
        self.bump()?;
        let receipt = app
            .workspace
            .session_mut()
            .control_confirm_bake(*preview.ticket)
            .map_err(refused)?;
        self.notice = format!(
            "Applied Bake at revision {}. Original assignment retained.",
            receipt.revision.0
        );
        self.synchronize(app)?;
        Ok(
            json!({"status":"applied","clip_id":basis.clip.to_tagged(),"revision":receipt.revision.0,"points":receipt.point_count}),
        )
    }

    fn apply(&mut self, app: &mut SynvelisApp, delivery: &Delivery) -> Result<Value, ErrorBody> {
        self.synchronize(app)?;
        let basis = self
            .basis
            .clone()
            .filter(|basis| basis.editable && delivery.target == self.target())
            .ok_or_else(|| {
                invalid(
                    "Selection, Project revision, engine rate or mounted Clip Gain view changed.",
                )
            })?;
        let project = app.workspace.session().project();
        let target = clip_gain::target_of(project, basis.clip);
        if delivery.action == "remove" {
            let target = target
                .filter(|id| project.baked_automation.contains_key(id))
                .ok_or_else(|| invalid("This clip has no Bake to remove."))?;
            return self.commit(
                app,
                &basis,
                ProjectOp::RemoveBakedAutomation { target },
                "Removed Bake; original modulation is retained.",
            );
        }
        let grid = clip_gain::exact_grid(project, basis.clip, basis.rate).map_err(refused)?;
        let Some(target) = target else {
            return if delivery.action == "create" {
                self.commit(
                    app,
                    &basis,
                    ProjectOp::AddParameterTarget {
                        name: "Clip Gain".into(),
                        owner: ControlOwner::Clip(basis.clip),
                        role: ParameterRole::ClipGain,
                        time_scope: AutomationTimeScope::ClipLocal,
                        kind: ValueKind::Continuous,
                        mapping: ParamMapping::Linear,
                        capability: None,
                        base: 1.0,
                    },
                    "Created unity Clip Gain. Attach a compatible modulation source.",
                )
            } else {
                Err(invalid(
                    "Create this clip's unity Clip Gain explicitly first.",
                ))
            };
        };
        clip_gain::validate_inputs(project, target).map_err(refused)?;
        if project.baked_automation.contains_key(&target) {
            return Err(invalid(
                "One Bake per target. Remove it explicitly before another Preview.",
            ));
        }
        match delivery.action.as_str() {
            "preview" => self.preview(app, &basis, target, grid, delivery),
            "apply" => self.accept_preview(app, &basis, target),
            "cancel" => {
                self.preview
                    .take()
                    .ok_or_else(|| invalid("No current Preview to cancel."))?;
                "Preview cancelled; Project unchanged.".clone_into(&mut self.notice);
                self.bump()?;
                Ok(json!({"cancelled":true,"revision":basis.revision.0}))
            }
            _ => self.source_action(app, &basis, target, delivery),
        }
    }
}

impl SynvelisApp {
    fn clip_gain_mount(&self) -> Option<Mount> {
        self.ui
            .controls
            .view_state(&main_view_id())
            .and_then(|(window, generation, attached)| {
                window
                    .filter(|_| attached)
                    .map(|window| Mount(window.to_owned(), generation))
            })
    }

    pub(crate) fn clip_gain_projection(&self) -> ComponentSpec {
        let mut screen = self.clip_gain_screen.borrow_mut();
        if let Err(error) = screen.synchronize(self) {
            screen.basis = None;
            screen.preview = None;
            screen.notice = error.message;
        }
        panel(
            "clip-gain.panel",
            Some("Clip Gain / Bake"),
            screen.entries(self),
        )
    }

    pub(crate) fn call_clip_gain_screen(
        &mut self,
        params: &Value,
        origin: Option<WindowId>,
    ) -> Result<Value, ErrorBody> {
        if !params.as_object().is_some_and(serde_json::Map::is_empty) {
            return Err(invalid("Use the mounted Arrangement Clip Gain controls."));
        }
        let mount = self.clip_gain_mount();
        let Some(delivery) = self.clip_gain_inbox.borrow_mut().take_if(|queued| {
            Some(queued.window) == origin
                && mount == Some(Mount(queued.window.to_string(), queued.generation))
        }) else {
            return Err(invalid("Use the mounted Arrangement Clip Gain controls."));
        };
        let mut screen = std::mem::take(self.clip_gain_screen.get_mut());
        let result = screen.apply(self, &delivery);
        if let Err(error) = &result {
            screen.notice.clone_from(&error.message);
        }
        *self.clip_gain_screen.get_mut() = screen;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synvelis_project::Range;

    #[test]
    fn exact_clip_gain_form_refuses_wrong_control_and_extra_payload() {
        let target = "synvelis.clip-gain.12";
        assert!(valid_action(
            target,
            "clip-gain.sources",
            "select",
            Some(&json!({"row":0}))
        ));
        assert!(!valid_action(
            target,
            "clip-gain.sources",
            "select-source",
            Some(&json!({"row":0}))
        ));
        assert!(!valid_action(
            target,
            "clip-gain.sources",
            "select",
            Some(&json!({"row":0,"source":"foreign"}))
        ));
        assert!(valid_action(target, "clip-gain.create", "create", None));
        assert!(valid_action(
            target,
            "clip-gain.preview.12",
            "preview",
            Some(&json!({"text":"0,2"}))
        ));
        assert!(!valid_action(
            target,
            "clip-gain.preview.11",
            "preview",
            Some(&json!({"text":"0,2"}))
        ));
        assert!(!valid_action(
            target,
            "clip-gain.preview.12",
            "preview",
            Some(&json!({"text":"0,2","target":"foreign"}))
        ));
        assert!(!valid_action(
            target,
            "clip-gain.apply",
            "apply",
            Some(&json!({}))
        ));
        assert!(!valid_action(
            "synvelis.clip-gain.012",
            "clip-gain.create",
            "create",
            None
        ));
    }

    #[test]
    fn exact_clip_gain_inputs_are_bounded_and_never_guess_a_grid() {
        let grid = ClipGainGrid {
            beats: Range::try_new(BeatPoint::ZERO, BeatPoint::new(1, 1).unwrap()).unwrap(),
            frames: SessionRange::try_new(
                SessionFrame::new(100).unwrap(),
                SessionFrame::new(100_100).unwrap(),
            )
            .unwrap(),
        };
        let (start, end, range) = parse_range("48,52", grid).unwrap();
        assert_eq!(
            (start, end, range.start().value(), range.end().value()),
            (48, 52, 148, 152)
        );
        for invalid in ["-1,2", "1,1", "0,100001", "0,65537", "1,2,3", "nan,3"] {
            assert!(parse_range(invalid, grid).is_err(), "{invalid}");
        }
        assert!(parse_range("0,65536", grid).is_ok());
        assert_eq!(
            parse_step_source("0,1,1,480").unwrap(),
            SourceKind::StepSeq {
                values: vec![0.0, 1.0],
                step: BeatPoint::new(1, 480).unwrap()
            }
        );
        for invalid in ["0,1,0,4", "0,1,1,0", "NaN,1,1,4", "0,2,1,4", "0,1,1"] {
            assert!(parse_step_source(invalid).is_err(), "{invalid}");
        }
        let (depth, polarity) = parse_attach("-0.5,bipolar").unwrap();
        assert_eq!(depth.to_bits(), (-0.5_f64).to_bits());
        assert_eq!(polarity, Polarity::Bipolar);
        for invalid in ["NaN,bipolar", "-2,bipolar", "0,default", "0.5"] {
            assert!(parse_attach(invalid).is_err(), "{invalid}");
        }
    }
}

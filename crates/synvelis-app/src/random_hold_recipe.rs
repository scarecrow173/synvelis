//! Copy and apply authored hold recipes. A portable recipe carries no edit authority.

use std::cell::RefCell;
use std::num::{NonZeroU32, NonZeroU64};
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_ui::ipc::{ErrorBody, codes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use synvelis_project::{
    ControlOwner, ModulationSourceId, ProjectController, ProjectOp, ProjectRevision,
    control::random_hold_recipe::{RandomHoldRecipe, SetRandomHoldRecipe},
    controller::ProjectBaselineIdentity,
};

use super::{SynvelisApp, invalid_params, project_mutation_gate};

const VERSION: &str = "random-hold-v1";
const PAGE: usize = 64;
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub(super) struct HoldRecipeOwner(RefCell<Option<(ProjectBaselineIdentity, u64)>>);

impl HoldRecipeOwner {
    fn observe(&self, controller: &ProjectController) -> Result<EditBasis, ErrorBody> {
        let mut slot = self.0.borrow_mut();
        let owner = if let Some((_, owner)) =
            slot.as_ref().filter(|(basis, _)| basis.matches(controller))
        {
            *owner
        } else {
            let owner = NEXT_OWNER
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                    value.checked_add(1)
                })
                .map_err(|_| {
                    ErrorBody::new(codes::SERVICE_ERROR, "modulation recipe owner exhausted")
                })?;
            *slot = Some((controller.baseline_identity(), owner));
            owner
        };
        Ok(EditBasis {
            owner: owner.to_string(),
            revision: controller.live_revision().0.to_string(),
        })
    }

    fn validate(
        &self,
        controller: &ProjectController,
        basis: &EditBasis,
    ) -> Result<ProjectRevision, ErrorBody> {
        let owner = decimal(&basis.owner, "basis.owner")?;
        if !self
            .0
            .borrow()
            .as_ref()
            .is_some_and(|(identity, epoch)| *epoch == owner && identity.matches(controller))
        {
            return Err(problem(
                "stale_owner",
                "recipe edit belongs to a different loaded project",
            ));
        }
        let revision = decimal(&basis.revision, "basis.revision")?;
        if revision != controller.live_revision().0 {
            return Err(problem(
                "stale_revision",
                "project revision changed; inspect again before editing",
            ));
        }
        Ok(ProjectRevision(revision))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct EditBasis {
    owner: String,
    revision: String,
}

// Decimal text preserves every bit across JavaScript clients.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RecipeDto {
    version: String,
    seed: String,
    hold_frames: String,
    frames_per_second: NonZeroU32,
}

impl From<RandomHoldRecipe> for RecipeDto {
    fn from(recipe: RandomHoldRecipe) -> Self {
        Self {
            version: VERSION.into(),
            seed: recipe.seed.to_string(),
            hold_frames: recipe.hold_frames.to_string(),
            frames_per_second: recipe.frames_per_second,
        }
    }
}

impl TryFrom<RecipeDto> for RandomHoldRecipe {
    type Error = ErrorBody;

    fn try_from(recipe: RecipeDto) -> Result<Self, Self::Error> {
        if recipe.version != VERSION {
            return Err(problem(
                "unsupported_version",
                "unsupported sample-and-hold recipe version",
            ));
        }
        Ok(Self {
            seed: decimal(&recipe.seed, "recipe.seed")?,
            hold_frames: NonZeroU64::new(decimal(&recipe.hold_frames, "recipe.hold_frames")?)
                .ok_or_else(|| problem("invalid_recipe", "recipe.hold_frames must be positive"))?,
            frames_per_second: recipe.frames_per_second,
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
enum Request {
    List {
        after: Option<String>,
    },
    Inspect {
        source_id: String,
    },
    Create {
        basis: EditBasis,
        recipe: RecipeDto,
    },
    Apply {
        basis: EditBasis,
        source_id: String,
        recipe: RecipeDto,
    },
}

impl SynvelisApp {
    pub(crate) fn op_random_hold_recipe(&mut self, params: &Value) -> Result<Value, ErrorBody> {
        let request: Request = serde_json::from_value(params.clone()).map_err(|error| {
            problem(
                "invalid_request",
                format!("invalid sample-and-hold request: {error}"),
            )
        })?;
        match request {
            Request::List { after } => self.list_hold_recipes(after.as_deref()),
            Request::Inspect { source_id } => {
                self.inspect_hold_recipe(source_id_param(&source_id)?, false)
            }
            Request::Create { basis, recipe } => {
                self.create_hold_recipe(&basis, recipe.try_into()?)
            }
            Request::Apply {
                basis,
                source_id,
                recipe,
            } => self.apply_hold_recipe(&basis, source_id_param(&source_id)?, recipe.try_into()?),
        }
    }

    pub(crate) fn list_hold_recipes(&self, after: Option<&str>) -> Result<Value, ErrorBody> {
        let controller = self.workspace.session().controller();
        let basis = self.random_hold_owner.observe(controller)?;
        let lower = after
            .map(source_id_param)
            .transpose()?
            .map_or(Unbounded, Excluded);
        let mut entries = controller
            .live()
            .control
            .sources
            .range((lower, Unbounded))
            .filter_map(|(&id, source)| {
                RandomHoldRecipe::from_kind(&source.kind).map(|recipe| (id, recipe))
            });
        let rows: Vec<_> = entries
            .by_ref()
            .take(PAGE)
            .map(|(id, recipe)| (id, RecipeDto::from(recipe)))
            .collect();
        let next = entries
            .next()
            .and_then(|_| rows.last())
            .map(|(id, _)| id.to_tagged());
        Ok(json!({
            "basis": basis,
            "sources": rows.into_iter().map(|(id, recipe)| json!({"source_id": id.to_tagged(), "recipe": recipe})).collect::<Vec<_>>(),
            "next_after": next,
        }))
    }

    pub(crate) fn inspect_hold_recipe(
        &self,
        source_id: ModulationSourceId,
        changed: bool,
    ) -> Result<Value, ErrorBody> {
        let controller = self.workspace.session().controller();
        let recipe = current_recipe(controller, source_id)?;
        let basis = self.random_hold_owner.observe(controller)?;
        Ok(
            json!({"basis": basis, "source_id": source_id.to_tagged(), "recipe": RecipeDto::from(recipe), "changed": changed}),
        )
    }

    fn create_hold_recipe(
        &mut self,
        basis: &EditBasis,
        recipe: RandomHoldRecipe,
    ) -> Result<Value, ErrorBody> {
        let session = self.workspace.session();
        let controller = session.controller();
        let revision = self.random_hold_owner.validate(controller, basis)?;
        project_mutation_gate(session, "creating a modulation source")?;
        // AddModulationSource issues exactly one stable id.
        let id = ModulationSourceId::new(controller.snapshot_id_watermark());
        if controller.live().control.sources.contains_key(&id) {
            return Err(problem(
                "id_conflict",
                "modulation source id is already in use",
            ));
        }
        self.workspace
            .session_mut()
            .apply(
                ProjectOp::AddModulationSource {
                    owner: ControlOwner::Project,
                    kind: recipe.into(),
                },
                revision,
            )
            .map_err(|error| problem("project_edit", error.to_string()))?;
        self.inspect_hold_recipe(id, true)
    }

    fn apply_hold_recipe(
        &mut self,
        basis: &EditBasis,
        id: ModulationSourceId,
        recipe: RandomHoldRecipe,
    ) -> Result<Value, ErrorBody> {
        let session = self.workspace.session();
        let controller = session.controller();
        let revision = self.random_hold_owner.validate(controller, basis)?;
        if current_recipe(controller, id)? == recipe {
            return self.inspect_hold_recipe(id, false);
        }
        project_mutation_gate(session, "editing a modulation source")?;
        self.workspace
            .session_mut()
            .apply(SetRandomHoldRecipe { source: id, recipe }, revision)
            .map_err(|error| problem("project_edit", error.to_string()))?;
        self.inspect_hold_recipe(id, true)
    }
}

fn current_recipe(
    controller: &ProjectController,
    source_id: ModulationSourceId,
) -> Result<RandomHoldRecipe, ErrorBody> {
    let source = controller
        .live()
        .control
        .sources
        .get(&source_id)
        .ok_or_else(|| problem("source_missing", "modulation source does not exist"))?;
    RandomHoldRecipe::from_kind(&source.kind)
        .ok_or_else(|| problem("source_kind", "source is not RandomHoldV1"))
}

fn decimal(value: &str, field: &str) -> Result<u64, ErrorBody> {
    if value.len() > 20
        || value.is_empty()
        || (value.len() > 1 && value.starts_with('0'))
        || !value.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(problem(
            "invalid_recipe",
            format!("{field} must be a canonical unsigned decimal string"),
        ));
    }
    value
        .parse()
        .map_err(|_| problem("invalid_recipe", format!("{field} exceeds the u64 range")))
}

fn source_id_param(value: &str) -> Result<ModulationSourceId, ErrorBody> {
    ModulationSourceId::from_tagged(value)
        .map_err(|error| problem("invalid_source_id", error.to_string()))
}

fn problem(kind: &str, message: impl Into<String>) -> ErrorBody {
    let mut body = invalid_params(message);
    body.details = Some(json!({"modulation_error": {"kind": kind}}));
    body
}

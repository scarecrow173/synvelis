//! Edit the existing versioned hold source, never the persisted schema or its edges.

use std::num::{NonZeroU32, NonZeroU64};

use crate::{Error, IdGenerator, ModulationSourceId, Operation, Project, SourceKind};

/// Portable parameters of the existing `RandomHoldV1` source. This value
/// contains no project/source authority and creates no new snapshot shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RandomHoldRecipe {
    /// Stable seed of the V1 law (zero is valid).
    pub seed: u64,
    /// Length of each hold in authored frames.
    pub hold_frames: NonZeroU64,
    /// Authored frames per second, not a destination or hardware sample rate.
    pub frames_per_second: NonZeroU32,
}

impl RandomHoldRecipe {
    /// Copies a V1 recipe from an authored source; other variants are not V1.
    #[must_use]
    pub const fn from_kind(kind: &SourceKind) -> Option<Self> {
        match *kind {
            SourceKind::RandomHoldV1 {
                seed,
                hold_frames,
                frames_per_second,
            } => Some(Self {
                seed,
                hold_frames,
                frames_per_second,
            }),
            _ => None,
        }
    }
}

impl From<RandomHoldRecipe> for SourceKind {
    fn from(value: RandomHoldRecipe) -> Self {
        Self::RandomHoldV1 {
            seed: value.seed,
            hold_frames: value.hold_frames,
            frames_per_second: value.frames_per_second,
        }
    }
}

/// Replace only the versioned recipe of an existing `RandomHoldV1`
/// source. Its identity, owner and all assignment/depth edges are unchanged.
#[derive(Clone, Copy, Debug)]
pub struct SetRandomHoldRecipe {
    /// Stable source to edit.
    pub source: ModulationSourceId,
    /// Replacement recipe, already checked for nonzero cadence.
    pub recipe: RandomHoldRecipe,
}

impl Operation for SetRandomHoldRecipe {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        let source = project
            .control
            .sources
            .get(&self.source)
            .ok_or_else(|| Error::NotFound(format!("modulation source {}", self.source)))?;
        if RandomHoldRecipe::from_kind(&source.kind).is_none() {
            return Err(Error::Validation(
                "only a RandomHoldV1 source accepts a V1 recipe".into(),
            ));
        }
        Ok(())
    }

    fn apply(&self, project: &mut Project, _: &mut dyn IdGenerator) -> Result<(), Error> {
        self.validate(project)?;
        project
            .control
            .sources
            .get_mut(&self.source)
            .ok_or_else(|| Error::NotFound(format!("modulation source {}", self.source)))?
            .kind = self.recipe.into();
        Ok(())
    }
}

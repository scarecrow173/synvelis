//! Exact authoring for a registered SMPTE original; no arrangement placement,
//! source clock conversion, or change to its content address.

use std::{fmt, num::NonZeroU32};

use serde::{Deserialize, Serialize};

use crate::{
    Command, ContentDigest, Error, IdGenerator, MediaTimeValue, Operation, Project,
    ProjectController, ProjectId, ProjectRevision, SmpteSmfImportId,
    smf::native_preview::{NativeSmfError, NativeSmfFrameSpan, NativeSmfPlacement},
};

use super::{SmpteSmfSourceError, SmpteSmfSourceRef};

/// Exact editable source state, to be scoped to the loaded owner by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmpteSmfPlacementBasis {
    /// Owning project.
    pub project_id: ProjectId,
    /// Observed live revision.
    pub revision: u64,
    /// Stable identity of the original to move.
    pub import_id: SmpteSmfImportId,
    /// Observed original bytes.
    pub original_digest: ContentDigest,
    /// Observed authored origin.
    pub absolute_origin: MediaTimeValue,
}

impl SmpteSmfPlacementBasis {
    /// Look up this exact observed source in the provided loaded project.
    ///
    /// # Errors
    /// The project, revision, reference, original, or origin changed.
    pub fn current_source(
        self,
        controller: &ProjectController,
    ) -> Result<SmpteSmfSourceRef, Error> {
        if controller.live().project_id != self.project_id {
            return Err(Error::WrongOwner(format!("SMPTE SMF {}", self.import_id)));
        }
        let revision = controller.live_revision();
        if revision.0 != self.revision {
            return Err(Error::StaleRevision {
                expected: self.revision,
                actual: revision.0,
            });
        }
        let source = *controller
            .live()
            .smpte_smf_imports
            .get(&self.import_id)
            .ok_or_else(|| Error::NotFound(format!("SMPTE SMF {}", self.import_id)))?;
        if source.original_digest() != self.original_digest
            || source.absolute_origin() != self.absolute_origin
        {
            return Err(Error::Validation(
                "observed SMPTE SMF source changed".into(),
            ));
        }
        Ok(source)
    }
}

/// The exact post-edit geometry and commit status, not a save/playback receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmpteSmfPlacementReceipt {
    /// Current basis for another edit, in the same loaded owner.
    pub basis: SmpteSmfPlacementBasis,
    /// Verified absolute extent.
    pub placement: NativeSmfPlacement,
    /// Exact endpoints on the requested sample grid; no rounding policy.
    pub frame_span: NativeSmfFrameSpan,
    /// Whether the edit committed a new revision and one undo step.
    pub changed: bool,
}

/// Why inspection or repositioning could not be performed.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SmpteSmfPlacementError {
    /// The current project, revision or source does not match the request.
    Project(Error),
    /// An asset invariant, original digest or source metadata failed.
    Source(SmpteSmfSourceError),
    /// The requested absolute endpoints do not fit on the chosen sample grid.
    Frame(NativeSmfError),
}

impl fmt::Display for SmpteSmfPlacementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Project(error) => fmt::Display::fmt(error, f),
            Self::Source(error) => fmt::Display::fmt(error, f),
            Self::Frame(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for SmpteSmfPlacementError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Project(error) => Some(error),
            Self::Source(error) => Some(error),
            Self::Frame(error) => Some(error),
        }
    }
}

/// Reposition one registered SMPTE original exactly, without a tempo map,
/// arrangement clip, or storage write. The owning session supplies the bytes
/// read back from its selected immutable original store.
///
/// # Errors
/// Refuses a changed basis, asset or original mismatch, and frame-grid
/// overflow before creating an undo entry. An equal instant, even if written
/// in a different base, still verifies the original and endpoints but does
/// not change the retained origin or create an undo entry.
pub fn relocate_smpte_smf(
    controller: &mut ProjectController,
    basis: SmpteSmfPlacementBasis,
    origin: MediaTimeValue,
    read_back: &[u8],
    rate: NonZeroU32,
) -> Result<SmpteSmfPlacementReceipt, SmpteSmfPlacementError> {
    let source = basis
        .current_source(controller)
        .map_err(SmpteSmfPlacementError::Project)?;
    let asset =
        controller
            .live()
            .assets
            .get(&source.asset_id())
            .ok_or(SmpteSmfPlacementError::Source(
                SmpteSmfSourceError::AssetMismatch,
            ))?;
    source
        .verify_asset(asset)
        .map_err(SmpteSmfPlacementError::Source)?;
    let changed = !origin.eq_time(&source.absolute_origin());
    let candidate = if changed {
        source.with_absolute_origin(origin)
    } else {
        source
    };
    let placement = candidate
        .verified_placement(read_back)
        .map_err(SmpteSmfPlacementError::Source)?;
    let frame_span = placement
        .frame_span(rate)
        .map_err(SmpteSmfPlacementError::Frame)?;
    let revision = if changed {
        controller
            .apply(Command {
                expected_revision: ProjectRevision(basis.revision),
                op: SetSmpteSmfOrigin {
                    id: basis.import_id,
                    candidate,
                },
            })
            .map_err(SmpteSmfPlacementError::Project)?
    } else {
        controller.live_revision()
    };
    Ok(SmpteSmfPlacementReceipt {
        basis: SmpteSmfPlacementBasis {
            revision: revision.0,
            absolute_origin: candidate.absolute_origin(),
            ..basis
        },
        placement,
        frame_span,
        changed,
    })
}

struct SetSmpteSmfOrigin {
    id: SmpteSmfImportId,
    candidate: SmpteSmfSourceRef,
}

impl Operation for SetSmpteSmfOrigin {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        let source = project
            .smpte_smf_imports
            .get(&self.id)
            .ok_or_else(|| Error::NotFound(format!("SMPTE SMF {}", self.id)))?;
        if source.with_absolute_origin(self.candidate.absolute_origin()) != self.candidate {
            return Err(Error::Validation(
                "immutable SMPTE SMF source changed".into(),
            ));
        }
        Ok(())
    }

    fn apply(&self, project: &mut Project, _ids: &mut dyn IdGenerator) -> Result<(), Error> {
        project.smpte_smf_imports.insert(self.id, self.candidate);
        Ok(())
    }
}

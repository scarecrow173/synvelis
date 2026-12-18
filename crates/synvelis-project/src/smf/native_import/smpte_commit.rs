//! Single-writer registration of an original synchronous SMPTE SMF.
//! The owning product session supplies the verified content-addressed read-back.

use std::{cell::Cell, fmt};

use crate::{
    Asset, AssetId, Command, Error, IdGenerator, Operation, Project, ProjectController,
    ProjectRevision, SmpteSmfImportId, SnapshotCancel, SnapshotError, SnapshotResolver,
    routing::is_issuable_raw,
};

use super::{
    NativeSmfProjectPlan, NativeSmfProjectPlanError, SmpteSmfSourceError, SmpteSmfSourceRef,
};

/// Result of registering one source reference in the live Project.
/// It is not a save, playback or storage-durability receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmpteSmfCommit {
    /// Stable identity of the authored reference, distinct from its asset.
    pub id: SmpteSmfImportId,
    /// Existing or newly registered asset for the verified whole file.
    pub asset_id: AssetId,
    /// Exact committed live revision.
    pub revision: ProjectRevision,
}

/// Typed refusal before or during the single Project mutation.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SmpteSmfCommitError {
    /// The loaded owner is no longer the one that prepared this import.
    WrongBaseline,
    /// The exact addressed Project snapshot is no longer current.
    Plan(NativeSmfProjectPlanError),
    /// The format/metadata or blob read-back did not pass verification.
    Source(SmpteSmfSourceError),
    /// The Project operation was refused.
    Project(Error),
}

impl fmt::Display for SmpteSmfCommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongBaseline => {
                f.write_str("SMPTE SMF plan belongs to another loaded Project baseline")
            }
            Self::Plan(error) => fmt::Display::fmt(error, f),
            Self::Source(error) => fmt::Display::fmt(error, f),
            Self::Project(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for SmpteSmfCommitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::WrongBaseline => None,
            Self::Plan(error) => Some(error),
            Self::Source(error) => Some(error),
            Self::Project(error) => Some(error),
        }
    }
}

/// Verify the live target and the owning store's read-back before registering.
///
/// `read_back` comes from the immutable original's published content address.
/// This function cannot publish a blob or infer write permission from its hash.
/// The owning session checks transport/recording mutation gates before calling;
/// format choice and the absolute origin come only from `plan`.
///
/// # Errors
/// Foreign/reloaded/stale owner, cancellation, unsupported format, bad
/// read-back, or invalid Project state. No failed verification mutates it.
///
/// # Panics
/// Never in normal operation: the private operation that reports a new ID
/// must have run before the controller can return a successful revision.
pub fn commit_smpte_smf(
    controller: &mut ProjectController,
    resolver: &SnapshotResolver,
    plan: &NativeSmfProjectPlan,
    read_back: &[u8],
    cancel: &SnapshotCancel,
) -> Result<SmpteSmfCommit, SmpteSmfCommitError> {
    if !plan.matches_baseline(controller) {
        return Err(SmpteSmfCommitError::WrongBaseline);
    }
    plan.check_current(controller, resolver, cancel)
        .map_err(SmpteSmfCommitError::Plan)?;
    let prepared = plan.prepared();
    let digest = prepared.original_digest().to_string();
    let existing_asset = controller
        .live()
        .assets
        .iter()
        .find_map(|(id, asset)| (asset.digest == digest).then_some(*id));
    let creates_asset = existing_asset.is_none();
    let asset_id = existing_asset.unwrap_or_else(|| AssetId::new(controller.peek_raw_id()));
    let source = SmpteSmfSourceRef::from_prepared(asset_id, prepared)
        .map_err(SmpteSmfCommitError::Source)?;
    source
        .verify_original(read_back)
        .map_err(SmpteSmfCommitError::Source)?;
    if cancel.is_cancelled() {
        return Err(SmpteSmfCommitError::Plan(
            NativeSmfProjectPlanError::Snapshot(SnapshotError::Cancelled),
        ));
    }

    let allocated = Cell::new(None);
    let revision = controller
        .apply(Command {
            expected_revision: plan.intent().expected_revision,
            op: RegisterSmpteSmf {
                source,
                creates_asset,
                allocated: &allocated,
            },
        })
        .map_err(SmpteSmfCommitError::Project)?;
    Ok(SmpteSmfCommit {
        id: allocated
            .into_inner()
            .expect("successful SMPTE SMF register returns its ID"),
        asset_id,
        revision,
    })
}

struct RegisterSmpteSmf<'a> {
    source: SmpteSmfSourceRef,
    creates_asset: bool,
    allocated: &'a Cell<Option<SmpteSmfImportId>>,
}

impl Operation for RegisterSmpteSmf<'_> {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        let id = self.source.asset_id();
        match (self.creates_asset, project.assets.get(&id)) {
            (true, None) => Ok(()),
            (false, Some(asset)) => self
                .source
                .verify_asset(asset)
                .map_err(|e| Error::Validation(e.to_string())),
            _ => Err(Error::Validation(format!("SMPTE SMF asset {id} changed"))),
        }
    }

    fn apply(&self, project: &mut Project, ids: &mut dyn IdGenerator) -> Result<(), Error> {
        let next_watermark = ids
            .peek()
            .checked_add(1 + u128::from(self.creates_asset))
            .ok_or(Error::Overflow)?;
        if !is_issuable_raw(next_watermark) {
            return Err(Error::Overflow);
        }
        if self.creates_asset {
            let asset_id = AssetId::new(ids.next());
            if asset_id != self.source.asset_id() {
                return Err(Error::Validation(
                    "SMPTE SMF asset reservation changed".into(),
                ));
            }
            project.assets.insert(
                asset_id,
                Asset {
                    id: asset_id,
                    digest: self.source.original_digest().to_string(),
                },
            );
        }
        let id = SmpteSmfImportId::new(ids.next());
        if !is_issuable_raw(id.raw()) || project.smpte_smf_imports.contains_key(&id) {
            return Err(Error::Validation(format!(
                "cannot allocate SMPTE SMF reference {id}"
            )));
        }
        project.smpte_smf_imports.insert(id, self.source);
        self.allocated.set(Some(id));
        Ok(())
    }
}

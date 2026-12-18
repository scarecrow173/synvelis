//! Bind bounded native SMF preparation to the exact live Project basis.
//!
//! This is a read-only confirmation plan, not a capability to write a blob,
//! construct a source, or queue playback. The owning session must still
//! authorize any future apply against its current controller.

use std::{fmt, io};

use crate::controller::ProjectBaselineIdentity;

use crate::{
    ContentDigest, MediaTimeValue, MusicalTick, ProjectController, ProjectId, ProjectPpqn,
    ProjectRevision, SnapshotCancel, SnapshotError, SnapshotResolver,
};

use super::super::native_preview::NativeSmfSelection;
use super::{
    MAX_NATIVE_SMF_IMPORT_BYTES, NativeSmfImportOrigin, NativeSmfPrepareError,
    PreparedNativeSmfImport,
};

/// The explicitly entered placement origin. Project PPQN must come from
/// the live Project; callers cannot supply a substitute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeSmfProjectOrigin {
    /// Signed media instant for an SMPTE source.
    Absolute(MediaTimeValue),
    /// Signed tick in the live Project for metrical Format 2.
    Musical(MusicalTick),
}

/// The target and selection approved for read-only preparation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeSmfProjectIntent {
    /// The Project this request was addressed to.
    pub project_id: ProjectId,
    /// The live revision observed when the request was formed.
    pub expected_revision: ProjectRevision,
    /// Explicit source selection; never infer a Format 2 sequence.
    pub selection: NativeSmfSelection,
    /// Explicit origin in the correct clock domain for this source.
    pub origin: NativeSmfProjectOrigin,
}

/// Reason the Project preflight or its subsequent basis check failed.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NativeSmfProjectPlanError {
    /// The active controller belongs to a different Project.
    WrongProject {
        /// Project named by the intent.
        expected: ProjectId,
        /// Project actually held by the controller.
        actual: ProjectId,
    },
    /// The existing snapshot resolver refused the live basis.
    Snapshot(SnapshotError),
    /// The bounded native SMF preparation refused the source or placement.
    Prepare(NativeSmfPrepareError),
    /// The input stream failed before its end could be established.
    Read(io::ErrorKind),
    /// The envelope no longer matches, even though its numeric revision may.
    BasisChanged {
        /// Exact envelope digest observed by preparation.
        expected: ContentDigest,
        /// Exact envelope digest now read from the controller.
        actual: ContentDigest,
    },
}

impl fmt::Display for NativeSmfProjectPlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongProject { expected, actual } => {
                write!(
                    f,
                    "native SMF plan names Project {expected:?}, found {actual:?}"
                )
            }
            Self::Snapshot(error) => fmt::Display::fmt(error, f),
            Self::Prepare(error) => fmt::Display::fmt(error, f),
            Self::Read(kind) => write!(f, "could not read native SMF: {kind}"),
            Self::BasisChanged { .. } => f.write_str("native SMF plan Project basis changed"),
        }
    }
}

impl std::error::Error for NativeSmfProjectPlanError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Snapshot(error) => Some(error),
            Self::Prepare(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Basis {
    digest: ContentDigest,
    schema: u32,
    ppqn: ProjectPpqn,
}

/// Original import bytes/selection prepared against one exact live Project.
///
/// Matching this plan establishes only equality of the checked input. A
/// future write must also be authorized for the current owning session and
/// enforce its CAS at the point of controller mutation. A digest is not
/// authority, and byte-identical reloads are not a session identity.
#[derive(Debug)]
pub struct NativeSmfProjectPlan {
    intent: NativeSmfProjectIntent,
    prepared: PreparedNativeSmfImport,
    basis: Basis,
    baseline: ProjectBaselineIdentity,
}

impl NativeSmfProjectPlan {
    /// Prepare the selected source against the addressed live Project.
    ///
    /// Uses the existing snapshot resolver for the envelope budget,
    /// validating and hashing the live snapshot without a store or blob
    /// probe. As with the resolver itself, the accepted envelope size
    /// limit is not a bound on temporary serialization allocations.
    ///
    /// # Errors
    /// Returns a typed refusal for a stale/foreign target, invalid source
    /// or placement, cancelled/oversized snapshot, or failed validation.
    pub fn prepare(
        controller: &ProjectController,
        resolver: &SnapshotResolver,
        intent: NativeSmfProjectIntent,
        original: Vec<u8>,
        cancel: &SnapshotCancel,
    ) -> Result<Self, NativeSmfProjectPlanError> {
        check_target(controller, intent, cancel)?;
        let origin = match intent.origin {
            NativeSmfProjectOrigin::Absolute(origin) => NativeSmfImportOrigin::Absolute(origin),
            NativeSmfProjectOrigin::Musical(anchor) => NativeSmfImportOrigin::Musical {
                anchor,
                project_ppqn: controller.live().ppqn,
            },
        };
        let prepared = PreparedNativeSmfImport::prepare(original, intent.selection, origin)
            .map_err(NativeSmfProjectPlanError::Prepare)?;
        let basis = capture_basis(controller, resolver, intent, cancel)?;
        Ok(Self {
            intent,
            prepared,
            basis,
            baseline: controller.baseline_identity(),
        })
    }

    /// Prepare a file or other synchronous reader without trusting its reported length.
    ///
    /// Reads at most [`MAX_NATIVE_SMF_IMPORT_BYTES`] plus one sentinel byte from
    /// the supplied reader. The sentinel distinguishes an exact-size file from
    /// an oversized one. Reads can block; cancellation is checked between reads.
    ///
    /// # Errors
    /// Returns the same target, size, codec and placement refusals as
    /// [`Self::prepare`]. A non-interrupted I/O error, even after a complete
    /// SMF prefix, yields no plan. An already stale or cancelled target is
    /// rejected before reading the source.
    pub fn prepare_from_reader(
        controller: &ProjectController,
        resolver: &SnapshotResolver,
        intent: NativeSmfProjectIntent,
        mut source: impl io::Read,
        cancel: &SnapshotCancel,
    ) -> Result<Self, NativeSmfProjectPlanError> {
        check_target(controller, intent, cancel)?;
        let mut original = Vec::new();
        let mut chunk = [0; 8192];
        while original.len() <= MAX_NATIVE_SMF_IMPORT_BYTES {
            if cancel.is_cancelled() {
                return Err(NativeSmfProjectPlanError::Snapshot(
                    SnapshotError::Cancelled,
                ));
            }
            let want = chunk
                .len()
                .min(MAX_NATIVE_SMF_IMPORT_BYTES + 1 - original.len());
            match source.read(&mut chunk[..want]) {
                Ok(0) => break,
                Ok(n) => original.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(NativeSmfProjectPlanError::Read(e.kind())),
            }
        }
        Self::prepare(controller, resolver, intent, original, cancel)
    }

    /// Exact native contract and original all-track bytes, with no write authority.
    #[must_use]
    pub const fn prepared(&self) -> &PreparedNativeSmfImport {
        &self.prepared
    }

    /// The live Project target and selection originally requested.
    #[must_use]
    pub const fn intent(&self) -> NativeSmfProjectIntent {
        self.intent
    }

    pub(super) fn matches_baseline(&self, controller: &ProjectController) -> bool {
        self.baseline.matches(controller)
    }

    /// Re-read the live Project and require the exact captured envelope.
    ///
    /// Resolver-local capture generations naturally change at each read
    /// and are not compared. Project ID and a numeric revision alone
    /// cannot distinguish different snapshots loaded at the same revision.
    ///
    /// # Errors
    /// Returns stale/foreign/basis-changed, or an existing resolver refusal.
    pub fn check_current(
        &self,
        controller: &ProjectController,
        resolver: &SnapshotResolver,
        cancel: &SnapshotCancel,
    ) -> Result<(), NativeSmfProjectPlanError> {
        let current = capture_basis(controller, resolver, self.intent, cancel)?;
        if current != self.basis {
            return Err(NativeSmfProjectPlanError::BasisChanged {
                expected: self.basis.digest,
                actual: current.digest,
            });
        }
        Ok(())
    }
}

fn check_target(
    controller: &ProjectController,
    intent: NativeSmfProjectIntent,
    cancel: &SnapshotCancel,
) -> Result<(), NativeSmfProjectPlanError> {
    if cancel.is_cancelled() {
        return Err(NativeSmfProjectPlanError::Snapshot(
            SnapshotError::Cancelled,
        ));
    }
    let actual = controller.live().project_id;
    if actual != intent.project_id {
        return Err(NativeSmfProjectPlanError::WrongProject {
            expected: intent.project_id,
            actual,
        });
    }
    let actual = controller.live_revision();
    if actual != intent.expected_revision {
        return Err(NativeSmfProjectPlanError::Snapshot(
            SnapshotError::StaleLiveRevision {
                expected: intent.expected_revision,
                actual,
            },
        ));
    }
    Ok(())
}

fn capture_basis(
    controller: &ProjectController,
    resolver: &SnapshotResolver,
    intent: NativeSmfProjectIntent,
    cancel: &SnapshotCancel,
) -> Result<Basis, NativeSmfProjectPlanError> {
    check_target(controller, intent, cancel)?;
    let snapshot = resolver
        .capture_live(controller, intent.expected_revision, cancel, None)
        .map_err(NativeSmfProjectPlanError::Snapshot)?;
    Ok(Basis {
        digest: snapshot.identity.digest,
        schema: snapshot.identity.schema_version,
        ppqn: snapshot.projection.project().ppqn,
    })
}

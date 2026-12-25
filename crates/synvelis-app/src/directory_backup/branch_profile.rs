//! Complete known ordinary branch payloads for fixed Saved same-ID backup.
//! Existing store bytes and scope digests are authoritative; no new lineage
//! rules, source-project identity or external provenance is minted here.

use super::*;
use synvelis_project::{
    ContentDigest,
    snapshot::{FixedSnapshotLocator, SnapshotIdentity, SnapshotOrigin},
    variant::{
        BranchContentRef, BranchContentStore, VariantError, VariantScope, decode_candidate,
        scope_digest as candidate_scope_digest,
    },
};

fn unsupported() -> Failure {
    Failure::new("unsupported-branch-profile")
}

fn invalid() -> Failure {
    Failure::new("invalid-branch-content")
}

/// Store object path in the existing `DirectoryBranchContentStore` namespace.
fn object_name(digest: &ContentDigest) -> std::result::Result<String, VariantError> {
    let digest = digest.to_string();
    let hex = digest
        .strip_prefix("sha256:")
        .filter(|value| lower_hex(value, 64))
        .ok_or(VariantError::Store {
            detail: "invalid branch payload digest".into(),
        })?;
    Ok(format!("branch-content/{hex}"))
}

struct RootedRead<'a> {
    root: &'a RootedDir,
    cancelled: &'a dyn Fn() -> bool,
}

impl BranchContentStore for RootedRead<'_> {
    fn put(&mut self, _: &ContentDigest, _: &[u8]) -> std::result::Result<(), VariantError> {
        Err(VariantError::Store {
            detail: "backup branch store is read-only".into(),
        })
    }

    fn get(&self, digest: &ContentDigest) -> std::result::Result<Option<Vec<u8>>, VariantError> {
        let name = object_name(digest)?;
        // Bound the immutable Project body at the same existing snapshot
        // byte limit; no read via a mutable provider or symlink/path swap.
        read_small(
            self.root,
            &name,
            SnapshotLimits::default().max_snapshot_bytes as u64,
            self.cancelled,
        )
        .map(Some)
        .map_err(|failure| VariantError::Store {
            detail: failure.reason.into(),
        })
    }
}

// The normal fork/add origin is a fixed Live identity in the selected
// project. A restored/external identity remains legal persisted history
// elsewhere; this first backup profile simply does not qualify it.
fn local_origin(identity: &SnapshotIdentity, project: ProjectId) -> bool {
    identity.project_id == project
        && identity.source == SnapshotOrigin::Live
        && matches!(&identity.locator, FixedSnapshotLocator::Live { project_id, .. } if *project_id == project)
}

#[derive(Default)]
pub(super) struct BranchProof {
    pub(super) has_payload: bool,
}

impl BranchProof {
    pub(super) fn verify_snapshot(
        &mut self,
        root: &RootedDir,
        entries: &Inventory,
        project: &Project,
        roots: &mut Roots,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let store = RootedRead { root, cancelled };
        for set in project.variant_sets.values() {
            interrupted(cancelled)?;
            if !local_origin(&set.origin, project.project_id)
                || !matches!(
                    &set.scope,
                    VariantScope::AudioClip { .. }
                        | VariantScope::MidiClip { .. }
                        | VariantScope::Arrangement { .. }
                        | VariantScope::StripFields { .. }
                )
            {
                return Err(unsupported());
            }
            for branch in set.branches.values() {
                interrupted(cancelled)?;
                if !local_origin(&branch.created_from, project.project_id) {
                    return Err(unsupported());
                }
                let BranchContentRef::Captured {
                    payload_digest,
                    scope_digest,
                    ..
                } = &branch.content
                else {
                    continue;
                };
                let name = object_name(payload_digest).map_err(|_| invalid())?;
                if entries.get(&name) != Some(&NodeKind::File) {
                    return Err(Failure::new("missing-branch-content"));
                }
                // Use the real decoder (schema migration + payload SHA +
                // Project refs) and the same scope fingerprint as adopt.
                // The outer Saved snapshot has already validated set shape.
                let candidate = decode_candidate(&store, &branch.content).map_err(|_| {
                    if cancelled() {
                        Failure::new("cancelled")
                    } else {
                        invalid()
                    }
                })?;
                if candidate.project_id != project.project_id || !candidate.variant_sets.is_empty()
                {
                    return Err(unsupported());
                }
                if candidate_scope_digest(&candidate, &set.scope).map_err(|_| invalid())?
                    != *scope_digest
                {
                    return Err(invalid());
                }
                // A branch payload is a full Project, not a scoped diff.
                // Its raw references also belong to the Saved copy's
                // verified closure, including sources outside this scope.
                // Ordinary-only candidate admission deliberately rejects
                // other independently persisted/unknown profiles.
                roots.add(&candidate, None)?;
                verify_smpte_originals(root, &candidate, cancelled)?;
                self.has_payload = true;
            }
        }
        Ok(())
    }
}

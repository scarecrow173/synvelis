//! Complete known ordinary branch payloads for fixed Saved same-ID backup.
//! Existing store bytes, scope digests and local Saved pins are authoritative.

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

pub(super) fn check_source(
    root: &RootedDir,
    entries: &Inventory,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    interrupted(cancelled)?;
    // A candidate can be written before the Saved HEAD points to it.
    let unchanged = if entries.contains_key("branch-content") {
        inventory(root, true, cancelled)? == *entries
    } else {
        matches!(
            root.metadata(&relative("branch-content")?, FollowMode::NoFollow),
            Err(error) if error.kind() == FileErrorKind::NotFound
        )
    };
    if !unchanged {
        return Err(Failure::new("inventory-changed"));
    }
    Ok(())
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

pub(super) struct RootedRead<'a> {
    pub(super) root: &'a RootedDir,
    pub(super) cancelled: &'a dyn Fn() -> bool,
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct SavedPin {
    digest: ContentDigest,
    schema_version: u32,
    projection_version: u32,
}

#[derive(Default)]
pub(super) struct BranchProof {
    pub(super) has_payload: bool,
    pins: BTreeMap<ProjectRevision, SavedPin>,
}

impl BranchProof {
    // A pin can precede its snapshot in inventory order (r10 before r9).
    // The resolver-local capture counter is not part of the stored bytes.
    pub(super) fn bind_snapshot(
        &mut self,
        revision: ProjectRevision,
        identity: &SnapshotIdentity,
    ) -> Result<()> {
        let pin = SavedPin {
            digest: identity.digest,
            schema_version: identity.schema_version,
            projection_version: identity.projection_version,
        };
        if self
            .pins
            .insert(revision, pin)
            .is_some_and(|old| old != pin)
        {
            return Err(Failure::new("invalid-branch-origin"));
        }
        Ok(())
    }

    fn check_origin(
        &mut self,
        identity: &SnapshotIdentity,
        project: ProjectId,
        revision: ProjectRevision,
        entries: &Inventory,
    ) -> Result<()> {
        if identity.project_id != project {
            return Err(unsupported());
        }
        match (identity.source, &identity.locator) {
            (SnapshotOrigin::Live, FixedSnapshotLocator::Live { project_id, .. })
                if *project_id == project =>
            {
                Ok(())
            }
            (SnapshotOrigin::Saved, FixedSnapshotLocator::Saved { project_id, head })
                if *project_id == project =>
            {
                let origin = snapshot_revision(head)
                    .filter(|origin| *origin < revision)
                    .ok_or(Failure::new("invalid-branch-origin"))?;
                if entries.get(&format!("snapshots/{head}")) != Some(&NodeKind::File) {
                    return Err(Failure::new("missing-branch-origin"));
                }
                self.bind_snapshot(origin, identity)
            }
            _ => Err(unsupported()),
        }
    }

    pub(super) fn verify_snapshot(
        &mut self,
        root: &RootedDir,
        entries: &Inventory,
        project: &Project,
        revision: ProjectRevision,
        roots: &mut Roots,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        for set in project.variant_sets.values() {
            interrupted(cancelled)?;
            self.check_origin(&set.origin, project.project_id, revision, entries)?;
            for branch in set.branches.values() {
                interrupted(cancelled)?;
                self.check_origin(&branch.created_from, project.project_id, revision, entries)?;
            }
        }
        self.verify_payloads(root, entries, project, roots, cancelled)
    }

    pub(super) fn verify_payloads(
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
            if !matches!(
                &set.scope,
                VariantScope::AudioClip { .. }
                    | VariantScope::MidiClip { .. }
                    | VariantScope::Arrangement { .. }
                    | VariantScope::StripFields { .. }
            ) {
                return Err(unsupported());
            }
            for branch in set.branches.values() {
                interrupted(cancelled)?;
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

#[cfg(test)]
mod tests {
    use super::super::retirement_fixture::Temp;
    use super::*;
    use std::cell::Cell;
    use synvelis_project::{
        CounterIdGenerator, ProjectController,
        variant::{
            DirectoryBranchContentStore, StripDomainMask, StripField, StripFieldsAdapter,
            fork_variant_set,
        },
    };

    #[test]
    fn directory_backup_rechecks_historical_branch_objects_and_snapshots_after_publication() {
        let root = Temp::new();
        let source = root.0.join("source");
        let mut store = DirectoryBundleStore::create(&source).unwrap();
        let id = ProjectId::new(1716);
        let project = Project::new(id, "branch history");
        let strip = project.routing.buses[&project.routing.master].strip;
        let mut owner = ProjectController::new(project, Box::new(CounterIdGenerator::new(1)));
        let fork = fork_variant_set(
            &mut owner,
            &StripFieldsAdapter::new(),
            &mut DirectoryBranchContentStore::for_bundle(&source),
            &SnapshotResolver::new(),
            VariantScope::StripFields {
                strip,
                fields: StripDomainMask(BTreeSet::from([StripField::Mute])),
            },
            &SnapshotCancel::new(),
        )
        .unwrap();
        let old = owner.save(&mut store).unwrap();
        let branch = &owner.live().variant_sets[&fork.variant_set].branches[&fork.candidate];
        let BranchContentRef::Captured { payload_digest, .. } = &branch.content else {
            panic!("expected captured branch")
        };
        let object = object_name(payload_digest).unwrap();
        assert!(owner.undo().unwrap());
        assert!(owner.live().variant_sets.is_empty());
        let saved = owner.save(&mut store).unwrap();

        for (kind, name) in [
            ("object", object),
            ("snapshot", format!("snapshots/{}", old.head)),
        ] {
            let original = fs::read(source.join(&name)).unwrap();
            let mut changed = original.clone();
            changed[0] ^= 1;
            for at_source in [true, false] {
                let dest = root.0.join(format!("copy-{kind}-{at_source}"));
                let path = if at_source { &source } else { &dest }.join(&name);
                let injected = Cell::new(false);
                let result = backup(&source, &dest, id, &saved, &|| {
                    if dest.join("HEAD").is_file() && !injected.replace(true) {
                        fs::write(&path, &changed).unwrap();
                    }
                    false
                });
                assert!(injected.get());
                let Err(error) = result else {
                    panic!("verified changed branch history at {path:?}")
                };
                assert_eq!(error.reason, "content-changed");
                assert!(error.destination_created);
                assert_eq!(fs::read(&path).unwrap(), changed);
                if at_source {
                    fs::write(&path, &original).unwrap();
                }
            }
        }
    }

    #[test]
    fn directory_backup_refuses_a_branch_root_first_published_during_reopen() {
        let root = Temp::new();
        let source = root.0.join("source");
        let mut store = DirectoryBundleStore::create(&source).unwrap();
        let id = ProjectId::new(1716);
        let mut owner = ProjectController::new(
            Project::new(id, "ordinary"),
            Box::new(CounterIdGenerator::new(1)),
        );
        let saved = owner.save(&mut store).unwrap();
        let bytes = serde_json::to_vec(owner.live()).unwrap();
        let digest = ContentDigest::sha256(&bytes);
        let dest = root.0.join("copy");
        let injected = Cell::new(false);
        let result = backup(&source, &dest, id, &saved, &|| {
            if dest.join("HEAD").is_file() && !injected.replace(true) {
                DirectoryBranchContentStore::for_bundle(&source)
                    .put(&digest, &bytes)
                    .unwrap();
            }
            false
        });
        assert!(injected.get());
        let error = result.unwrap_err();
        assert_eq!(error.reason, "inventory-changed");
        assert!(error.destination_created);
        assert_eq!(store.head().unwrap().as_deref(), Some(saved.head.as_str()));
        assert_eq!(
            fs::read(source.join(object_name(&digest).unwrap())).unwrap(),
            bytes
        );
    }
}

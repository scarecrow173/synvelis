//! The first Project HEAD is published after independent readback of every required root.

use synvelis_project::{
    ContentDigest, DirectoryBundleStore, ProjectController, ProjectId,
    plugin_state::digest_hex,
    restore::{captured_payload_digests, fork_live_project},
    snapshot::{ImmutableSnapshot, SnapshotCancel, SnapshotResolver},
    variant::DirectoryBranchContentStore,
};

use super::super::{
    Failure, FileProof, NodeKind, RECORDING_RETIREMENTS_SIDECAR, Result, RootedDir,
    branch_profile::RootedRead, check_proof, copy_file, ensure_destination_parent, file_proof, fs,
    interrupted, json,
};
use super::{BundleProof, ForkPictureKind, ForkPlan, PreparedFork, plugin, roots};

pub(super) struct Draft {
    store: DirectoryBundleStore,
    controller: ProjectController,
    snapshot: ContentDigest,
    branch_count: usize,
    plugin_manifest: Option<String>,
    picture_kind: Option<ForkPictureKind>,
}

fn make_dir(dest: &mut BundleProof, name: &str) -> Result<()> {
    ensure_destination_parent(&dest.root, &dest.path, name)?;
    fs::create_dir(dest.path.join(name))
        .map_err(|_| Failure::new("destination-directory-failed"))?;
    dest.entries.insert(name.to_owned(), NodeKind::Dir);
    Ok(())
}

fn copy_files(
    source: &RootedDir,
    dest: &mut BundleProof,
    plan: &ForkPlan,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    for name in plan.directories() {
        interrupted(cancelled)?;
        make_dir(dest, name)?;
    }
    for name in &plan.files {
        let proof = copy_file(source, &dest.root, &dest.path, name, cancelled)?;
        check_proof(&plan.source, name, &proof)?;
        dest.expect(name.clone(), proof);
    }
    Ok(())
}

fn fork(
    source: &RootedDir,
    dest: &mut BundleProof,
    fixed: &ImmutableSnapshot,
    new_id: ProjectId,
    cancelled: &dyn Fn() -> bool,
) -> Result<ProjectController> {
    if !fixed.projection.project().variant_sets.is_empty() {
        make_dir(dest, "branch-content")?;
    }
    let candidate = fork_live_project(
        fixed,
        new_id,
        &RootedRead {
            root: source,
            cancelled,
        },
        &mut DirectoryBranchContentStore::for_bundle(&dest.path),
    );
    interrupted(cancelled)?;
    candidate.map_err(|_| Failure::new("invalid-fork"))
}

impl Draft {
    pub(super) fn materialize(
        source: &RootedDir,
        dest: &mut BundleProof,
        fixed: &ImmutableSnapshot,
        new_id: ProjectId,
        plan: ForkPlan,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        copy_files(source, dest, &plan, cancelled)?;
        let mut controller = fork(source, dest, fixed, new_id, cancelled)?;
        let expected = SnapshotResolver::new()
            .capture_project(
                controller.live(),
                controller.live_revision(),
                &SnapshotCancel::new(),
                None,
            )
            .map_err(|_| Failure::new("invalid-fork"))?;
        let digests = captured_payload_digests(&expected);
        for digest in &digests {
            let name = format!("branch-content/{}", digest_hex(digest));
            let proof = file_proof(&dest.root, &name, cancelled, None)?;
            if proof.sha256 != digest.to_string() {
                return Err(Failure::new("invalid-branch-content"));
            }
            dest.expect(name, proof);
        }
        ensure_destination_parent(&dest.root, &dest.path, "snapshots")?;
        let mut store = DirectoryBundleStore::create(&dest.path)
            .map_err(|_| Failure::new("destination-directory-failed"))?;
        dest.entries.insert("snapshots".into(), NodeKind::Dir);
        let plugin_manifest = plan
            .plugin
            .map(|manifest| plugin::publish(manifest, new_id, &store, dest))
            .transpose()?;
        if let Some(ledger) = &plan.source.retirement {
            let proof = roots::migrate_retirements(
                &mut store,
                &mut controller,
                &dest.root,
                ledger,
                cancelled,
            )?;
            dest.expect(RECORDING_RETIREMENTS_SIDECAR.into(), proof);
        }
        Ok(Self {
            store,
            controller,
            snapshot: expected.identity.digest,
            branch_count: digests.len(),
            plugin_manifest,
            picture_kind: plan.source.picture_fork_kind,
        })
    }

    pub(super) fn publish(
        mut self,
        source: BundleProof,
        mut destination: BundleProof,
        fixed: &ImmutableSnapshot,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Box<PreparedFork>> {
        interrupted(cancelled)?;
        let saved = self
            .controller
            .save(&mut self.store)
            .map_err(|_| Failure::new("fork-save-failed"))?;
        let snapshot_path = format!("snapshots/{}", saved.head);
        let snapshot = file_proof(&destination.root, &snapshot_path, cancelled, None)?;
        if snapshot.sha256 != self.snapshot.to_string() {
            return Err(Failure::new("destination-content-changed"));
        }
        destination.expect("HEAD".into(), FileProof::of(saved.head.as_bytes()));
        destination.expect(snapshot_path, snapshot);
        let project = self.controller.live().clone();
        let retirements = super::confirmed_retirements(&self.controller)?.clone();
        let receipt = json!({
            "state":"verified-copy",
            "switched":false,
            "source_project_id":fixed.identity.project_id.to_tagged(),
            "source_revision":self.controller.live_revision().0,
            "source_snapshot_sha256":fixed.identity.digest.to_string(),
            "project_id":project.project_id.to_tagged(),
            "saved_revision":saved.revision.0,
            "head":saved.head,
            "snapshot_sha256":self.snapshot.to_string(),
            "allocator_watermark":project.id_watermark.to_string(),
            "migrated_retirements":retirements.entries().len(),
            "migrated_branch_payloads":self.branch_count,
            "plugin_state_manifest":self.plugin_manifest,
            "retired_id_floor":retirements.allocator_floor().to_string(),
            "history_copied":false,
            "git_copied":false,
            "recording_stage_copied":false,
        });
        Ok(Box::new(PreparedFork {
            source,
            destination,
            picture_kind: self.picture_kind,
            project,
            retirements,
            saved,
            receipt,
        }))
    }
}

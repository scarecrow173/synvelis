//! Fixed Live dependencies and explicit migration of Project-bound metadata.

use super::super::{
    Plan, RecordingRetirementLedger, SavedProfile, branch_profile::BranchProof,
    freeze_profile::FreezeProof, plan_with_roots, verify_smf_originals,
};
use super::{
    DirectoryBundleStore, Failure, FileProof, ForkPictureKind, Inventory, PictureProof, Project,
    ProjectController, RECORDING_RETIREMENTS_SIDECAR, RecordingRegistry, Result, RootedDir, Roots,
    SavedState, SnapshotCancel, SnapshotResolver, check_bound_roots, file_proof, interrupted,
    inventory, plan, plugin,
};
use std::collections::BTreeSet;
use synvelis_project::snapshot::ImmutableSnapshot;

pub(super) struct Migration {
    pub(super) retirements: RecordingRetirementLedger,
}

pub(super) struct ForkPlan {
    pub(super) source: Plan,
    pub(super) files: BTreeSet<String>,
    pub(super) plugin: Option<synvelis_project::plugin_state::PluginStateManifest>,
}

impl ForkPlan {
    pub(super) fn directories(&self) -> BTreeSet<&str> {
        self.files
            .iter()
            .flat_map(|name| name.match_indices('/').map(|(i, _)| &name[..i]))
            .collect()
    }

    pub(super) fn inspect(
        root: &RootedDir,
        saved: &SavedState,
        fixed: &ImmutableSnapshot,
        migration: Option<&Migration>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let live = fixed.projection.project();
        let mut roots = Roots::default();
        let (source, mut files) = if let Some(migration) = migration {
            let ledger =
                (!migration.retirements.entries().is_empty()).then_some(&migration.retirements);
            let mut profile = if ledger.is_some() {
                SavedProfile::RetiredClosed
            } else {
                SavedProfile::Ordinary
            };
            include_live(&mut profile, live)?;
            roots.add_for_profile(live, ledger, profile)?;
            if live.recording != RecordingRegistry::default() {
                // The same session must agree across fixed Live and every Saved body.
                roots
                    .recordings
                    .verify_snapshot(root, live, ledger, cancelled)?;
            }
            let mut branches = BranchProof::default();
            if !live.variant_sets.is_empty() {
                let revision = fixed
                    .projection
                    .source_revision()
                    .ok_or(Failure::new("invalid-live-capture"))?;
                branches.verify_snapshot(
                    root,
                    &inventory(root, true, cancelled)?,
                    live,
                    revision,
                    &mut roots,
                    cancelled,
                )?;
                if !branches.has_payload {
                    return Err(Failure::new("unsupported-branch-profile"));
                }
            }
            let files = roots.media.clone();
            let mut source = plan_with_roots(
                root,
                live.project_id,
                saved,
                None,
                roots,
                branches,
                cancelled,
            )?;
            verify_retirements(live, &source, migration)?;
            verify_live(root, &mut source, live, cancelled)?;
            (source, files)
        } else {
            check_bound_roots(root, &Inventory::new())?;
            roots.add_for_save_as(live)?;
            let plan = plan(root, live.project_id, saved, Some(live), cancelled)?;
            if plan.retirement.is_some() {
                return Err(Failure::new("unsupported-retirement-profile"));
            }
            (plan, roots.media)
        };
        let plugin = plugin::select(root, &source, saved, fixed, &mut files, cancelled)?;
        if files
            .iter()
            .chain(&source.required_media)
            .any(|name| !source.content.contains_key(name))
        {
            return Err(Failure::new("missing-raw-content"));
        }
        Ok(Self {
            source,
            files,
            plugin,
        })
    }
}

/// The loaded fork already matches the fixed projection, including original
/// provenance. Only its payloads and media resolve against the new bundle.
pub(super) fn verify_reopened_branches(
    dest: &super::BundleProof,
    project: &Project,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let mut roots = Roots::default();
    roots.add_for_profile(project, None, SavedProfile::Branch)?;
    verify_smf_originals(&dest.root, project, cancelled)?;
    let mut branches = BranchProof::default();
    branches.verify_payloads(&dest.root, &dest.entries, project, &mut roots, cancelled)?;
    if !branches.has_payload
        || roots
            .media
            .iter()
            .any(|name| !dest.files.contains_key(name))
    {
        return Err(Failure::new("incomplete-branch-content"));
    }
    Ok(())
}

fn include_live(profile: &mut SavedProfile, live: &Project) -> Result<()> {
    if !live.frozen_tracks.is_empty() {
        profile.include(SavedProfile::Freeze)?;
    }
    if live.picture.is_some() {
        profile.include(SavedProfile::Picture)?;
    }
    if !live.variant_sets.is_empty() {
        profile.include(SavedProfile::Branch)?;
    }
    if !live.recording.applied_commits.is_empty() {
        profile.include(SavedProfile::Recording)?;
    }
    if !live.routing.processors.is_empty() {
        profile.include(SavedProfile::Opaque)?;
    }
    // The mixed media profile proves a same-ID backup only. It cannot
    // authorize the migration of multiple Project-bound roots into a fork.
    if *profile == SavedProfile::Media {
        return Err(Failure::new("unsupported-project-profile"));
    }
    Ok(())
}

fn verify_retirements(live: &Project, source: &Plan, migration: &Migration) -> Result<()> {
    let selected = &migration.retirements;
    let Some(ledger) = &source.retirement else {
        return if selected.entries().is_empty() {
            Ok(())
        } else {
            Err(Failure::new("retirement-ledger-changed"))
        };
    };
    if ledger != selected
        || ledger.entries().is_empty()
        || live.id_watermark < ledger.allocator_floor()
    {
        return Err(Failure::new("retirement-ledger-changed"));
    }
    if ledger
        .entries()
        .iter()
        .any(|entry| !live.recording.sessions.contains_key(&entry.session_id()))
    {
        return Err(Failure::new("unsupported-retirement-profile"));
    }
    Ok(())
}

fn verify_live(
    root: &RootedDir,
    source: &mut Plan,
    live: &Project,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let mut profile = match source.profile {
        SavedProfile::MatroskaFreeze => SavedProfile::PictureFreeze,
        SavedProfile::OpaquePinned => SavedProfile::Opaque,
        other => other,
    };
    include_live(&mut profile, live)?;
    if !live.frozen_tracks.is_empty() {
        FreezeProof::default().verify(root, live, cancelled)?;
    }
    if matches!(profile, SavedProfile::Picture | SavedProfile::PictureFreeze) {
        source.picture_fork_kind = Some(verify_picture_history(root, source, live, cancelled)?);
    }
    verify_smf_originals(root, live, cancelled)
}

fn verify_picture_history(
    root: &RootedDir,
    source: &Plan,
    live: &Project,
    cancelled: &dyn Fn() -> bool,
) -> Result<ForkPictureKind> {
    use super::super::ReadOnlyStore;
    use synvelis_project::snapshot::SnapshotLocator;
    let mut pictures = PictureProof::default();
    let view = ReadOnlyStore { root, cancelled };
    let resolver = SnapshotResolver::new();
    for (path, proof) in &source.metadata {
        let Some(name) = path.strip_prefix("snapshots/") else {
            continue;
        };
        interrupted(cancelled)?;
        let fixed = resolver
            .resolve_recovery(
                &view,
                &SnapshotLocator::Recovery {
                    project_id: live.project_id,
                    checkpoint: name.to_owned(),
                },
                &SnapshotCancel::new(),
                None,
            )
            .map_err(|_| Failure::new("invalid-snapshot"))?;
        if proof.sha256 != fixed.identity.digest.to_string() {
            return Err(Failure::new("snapshot-changed"));
        }
        let project = fixed.projection.project();
        if !project.smpte_smf_imports.is_empty() {
            return Err(Failure::new("unsupported-project-profile"));
        }
        pictures.verify(root, project, cancelled)?;
    }
    if !live.smpte_smf_imports.is_empty() {
        return Err(Failure::new("unsupported-project-profile"));
    }
    let mut captured = PictureProof::default();
    captured.verify(root, live, cancelled)?;
    let kind = if live.picture.is_some() {
        captured.fork_kind()
    } else {
        pictures.fork_kind()
    }
    .ok_or(Failure::new("unsupported-project-profile"))?;
    if matches!(
        source.profile,
        SavedProfile::Picture | SavedProfile::PictureFreeze | SavedProfile::MatroskaFreeze
    ) && pictures.fork_kind() != Some(kind)
    {
        return Err(Failure::new("unsupported-project-profile"));
    }
    Ok(kind)
}

pub(super) fn migrate_retirements(
    store: &mut DirectoryBundleStore,
    fork: &mut ProjectController,
    dest: &RootedDir,
    ledger: &RecordingRetirementLedger,
    cancelled: &dyn Fn() -> bool,
) -> Result<FileProof> {
    let revision = fork.live_revision();
    let mut last = None;
    // Re-register only the validated negative claims, under the new owner.
    // The original ledger and any recorder stage remain in place.
    for entry in ledger.entries() {
        interrupted(cancelled)?;
        let receipt = store
            .persist_recording_retirement(fork, dest.canonical_root(), revision, entry)
            .map_err(|_| Failure::new("retirement-migration-failed"))?;
        last = Some(receipt.ledger_digest);
    }
    let proof = file_proof(dest, RECORDING_RETIREMENTS_SIDECAR, cancelled, None)?;
    if last.is_none_or(|digest| digest.to_string() != proof.sha256)
        || super::confirmed_retirements(fork)?.entries() != ledger.entries()
        || fork.peek_raw_id() < ledger.allocator_floor()
    {
        return Err(Failure::new("retirement-migration-failed"));
    }
    Ok(proof)
}

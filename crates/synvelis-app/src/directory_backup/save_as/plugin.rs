//! Migrate only a correlated offline capture and its exact pinned blobs.
use super::super::{NodeKind, Plan, ensure_destination_parent, read_small};
use super::{
    BundleProof, DirectoryBundleStore, Failure, FileProof, ProjectId, Result, RootedDir,
    SavedState, require_absent_root,
};
use std::{collections::BTreeSet, num::NonZeroU64};
use synvelis_project::{
    plugin_state::{
        PluginExternalAssetPin, PluginStateExternalDependencyEvidence, PluginStateManifest,
        PluginStateOrderingKey, PluginStateOutcome, PluginStateStore, digest_hex,
        plugin_state_manifest_name, select_correlated_plugin_state_manifest,
    },
    snapshot::ImmutableSnapshot,
};

const MANIFESTS: &str = "plugin-state/manifests/";
const HEAD: &str = "plugin-state/HEAD";

pub(super) fn select(
    root: &RootedDir,
    source: &Plan,
    saved: &SavedState,
    fixed: &ImmutableSnapshot,
    files: &mut BTreeSet<String>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<PluginStateManifest>> {
    let project = fixed.projection.project();
    if project.routing.processors.is_empty() {
        return Ok(None);
    }
    // The Saved planner has checked every record, binding, authored preset,
    // ordering and dependency. Only the exact captured body can use its proof.
    let saved_snapshot = format!("snapshots/{}", saved.head);
    if fixed.projection.source_revision() != Some(saved.revision)
        || source
            .metadata
            .get(&saved_snapshot)
            .is_none_or(|file| file.sha256 != fixed.identity.digest.to_string())
    {
        return Err(Failure::new("uncorrelated-live-plugin-state"));
    }
    let mut candidates = Vec::new();
    for (name, expected) in &source.metadata {
        if let Some(leaf) = name.strip_prefix(MANIFESTS) {
            let bytes = read_small(root, name, expected.bytes, cancelled)?;
            if FileProof::of(&bytes) != *expected {
                return Err(Failure::new("plugin-state-source-changed"));
            }
            candidates.push((leaf.to_owned(), bytes));
        }
    }
    let selected = select_correlated_plugin_state_manifest(
        &candidates,
        project.project_id,
        saved.revision.0,
        Some(&saved.head),
    )
    .map_err(|_| Failure::new("missing-correlated-plugin-state"))?;
    for record in &selected.manifest.entries {
        let PluginStateOutcome::Captured { blob_digest, .. } = &record.outcome else {
            return Err(Failure::new("unsupported-plugin-state-outcome"));
        };
        files.insert(format!("plugin-state/blobs/{}", digest_hex(blob_digest)));
        if let PluginStateExternalDependencyEvidence::Referenced { assets } =
            &record.external_dependencies
        {
            for asset in assets {
                let PluginExternalAssetPin::Pinned { digest } = asset.pin else {
                    return Err(Failure::new("unsupported-plugin-state-dependencies"));
                };
                files.insert(format!("plugin-state/blobs/{}", digest_hex(&digest)));
            }
        }
    }
    Ok(Some(selected.manifest))
}

pub(super) fn publish(
    mut manifest: PluginStateManifest,
    new_id: ProjectId,
    store: &DirectoryBundleStore,
    dest: &mut BundleProof,
) -> Result<String> {
    manifest.project_id = new_id;
    manifest.ordering_key = Some(PluginStateOrderingKey::new(NonZeroU64::MIN));
    let bytes =
        serde_json::to_vec(&manifest).map_err(|_| Failure::new("invalid-plugin-state-manifest"))?;
    let name = plugin_state_manifest_name(&bytes);
    ensure_destination_parent(&dest.root, &dest.path, HEAD)?;
    require_absent_root(&dest.root, HEAD, "destination-changed")?;
    require_absent_root(&dest.root, "plugin-state/manifests", "destination-changed")?;
    let mut state = store
        .plugin_state_store()
        .map_err(|_| Failure::new("plugin-state-create-failed"))?;
    let published = state
        .save_manifest(&bytes)
        .map_err(|_| Failure::new("plugin-state-publish-failed"))?;
    if published != name {
        return Err(Failure::new("plugin-state-publish-failed"));
    }
    dest.entries
        .insert("plugin-state/manifests".into(), NodeKind::Dir);
    dest.expect(HEAD.into(), FileProof::of(name.as_bytes()));
    dest.expect(format!("{MANIFESTS}{name}"), FileProof::of(&bytes));
    Ok(name)
}

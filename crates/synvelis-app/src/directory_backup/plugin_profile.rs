//! Same-identity backup of already Saved opaque plugin state. This does
//! not open a plugin, restore an ABI instance, or certify availability.
use std::collections::{BTreeMap, BTreeSet};

use synvelis_project::{
    ContentDigest, ProcessorBinding, Project, ProjectId, ProjectRevision,
    plugin_state::{
        PLUGIN_STATE_SCHEMA_VERSION, PluginExternalAssetPin, PluginStateExternalDependencyEvidence,
        PluginStateExternalDependencyNonExact, PluginStateManifest, PluginStateOutcome,
        PluginStateRecord, PluginStateStore, digest_hex, is_manifest_name,
        parse_plugin_state_manifest, plugin_state_manifest_name,
        select_correlated_plugin_state_manifest,
    },
};

use super::{
    DirectoryBundleStore, Failure, FileErrorKind, FileProof, FollowMode, Inventory, NodeKind,
    Result, RootedDir, SMALL_LIMIT, SavedProfile, file_proof, interrupted, inventory, lower_hex,
    read_small, relative, snapshot_revision,
};

const ROOT: &str = "plugin-state";
const HEAD: &str = "plugin-state/HEAD";
const MANIFESTS: &str = "plugin-state/manifests/";
const BLOBS: &str = "plugin-state/blobs/";

type Candidate = (String, Vec<u8>);

pub(super) fn entry_kind(name: &str) -> Option<NodeKind> {
    let parts = name.split('/').collect::<Vec<_>>();
    match parts.as_slice() {
        [ROOT] | [ROOT, "manifests" | "blobs"] => Some(NodeKind::Dir),
        [ROOT, "HEAD"] => Some(NodeKind::File),
        [ROOT, "manifests", name] if is_manifest_name(name) => Some(NodeKind::File),
        [ROOT, "blobs", hex] if lower_hex(hex, 64) => Some(NodeKind::File),
        _ => None,
    }
}

fn state_entries(entries: &Inventory) -> Inventory {
    entries
        .iter()
        .filter(|(name, _)| name.as_str() == ROOT || name.starts_with("plugin-state/"))
        .map(|(name, kind)| (name.clone(), *kind))
        .collect()
}

pub(super) fn present(entries: &Inventory) -> bool {
    entries.contains_key(ROOT)
}

pub(super) fn check_absent(root: &RootedDir, cancelled: &dyn Fn() -> bool) -> Result<()> {
    interrupted(cancelled)?;
    match root.metadata(&relative(ROOT)?, FollowMode::NoFollow) {
        Err(error) if error.kind() == FileErrorKind::NotFound => Ok(()),
        _ => Err(Failure::new("plugin-state-inventory-changed")),
    }
}

/// Verify existing namespace, authority pointer and candidate names through
/// the product's read view. This is metadata/opaque byte evidence only.
struct RootWitness {
    entries: Inventory,
    head: String,
    manifest_names: Vec<String>,
}

pub(super) struct PluginStateWitness(RootWitness);

impl PluginStateWitness {
    pub(super) fn contains(&self, name: &str) -> bool {
        self.0.entries.contains_key(name)
    }

    /// The plugin-state HEAD and immutable candidate set can legitimately
    /// change with Project Saved HEAD unchanged. Recheck them near the
    /// final publication fence, without creating or modifying state.
    pub(super) fn check_namespace(
        &self,
        root: &RootedDir,
        source: bool,
        metadata: &BTreeMap<String, FileProof>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        if state_entries(&inventory(root, source, cancelled)?) != self.0.entries {
            return Err(Failure::new("plugin-state-inventory-changed"));
        }
        for name in std::iter::once(HEAD.to_owned()).chain(
            self.0
                .manifest_names
                .iter()
                .map(|name| format!("{MANIFESTS}{name}")),
        ) {
            let expected = metadata
                .get(&name)
                .ok_or(Failure::new("invalid-plugin-state-root"))?;
            if file_proof(root, &name, cancelled, None)? != *expected {
                return Err(Failure::new("plugin-state-source-changed"));
            }
        }
        Ok(())
    }

    pub(super) fn reopen(&self, bundle: &DirectoryBundleStore) -> Result<()> {
        // The bundle factory binds the lazy ordinary state store without
        // executing or implicitly creating any plugin-state directory.
        let store = bundle.plugin_state_read_view();
        let head = store
            .head()
            .map_err(|_| Failure::new("plugin-state-reopen-failed"))?;
        let names = store
            .manifest_names()
            .map_err(|_| Failure::new("plugin-state-reopen-failed"))?;
        if head.as_deref() != Some(self.0.head.as_str()) || names != self.0.manifest_names {
            return Err(Failure::new("plugin-state-reopen-mismatch"));
        }
        Ok(())
    }
}

pub(super) struct Profile {
    witness: RootWitness,
    by_saved_head: BTreeMap<String, Vec<Candidate>>,
    metadata: BTreeMap<String, FileProof>,
    content: BTreeMap<String, String>,
    lengths: BTreeMap<String, u64>,
    pinned_assets: BTreeSet<ContentDigest>,
}

impl Profile {
    pub(super) fn read(
        root: &RootedDir,
        all_entries: &Inventory,
        project_id: ProjectId,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Self>> {
        let entries = state_entries(all_entries);
        if entries.is_empty() {
            return Ok(None);
        }
        if entries.get(ROOT) != Some(&NodeKind::Dir)
            || entries.get("plugin-state/manifests") != Some(&NodeKind::Dir)
            || entries.get("plugin-state/blobs") != Some(&NodeKind::Dir)
            || entries.get(HEAD) != Some(&NodeKind::File)
        {
            return Err(Failure::new("invalid-plugin-state-root"));
        }
        let head_bytes = read_small(root, HEAD, 1024, cancelled)?;
        let head = std::str::from_utf8(&head_bytes)
            .map_err(|_| Failure::new("invalid-plugin-state-head"))?
            .trim()
            .to_owned();
        if !is_manifest_name(&head) {
            return Err(Failure::new("invalid-plugin-state-head"));
        }
        let mut metadata = BTreeMap::from([(HEAD.to_owned(), FileProof::of(&head_bytes))]);
        let mut content = BTreeMap::new();
        let mut by_saved_head: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
        let mut manifest_names = Vec::new();
        // The selector needs immutable bytes. Bound the aggregate retained
        // manifest metadata, not just each of potentially many files.
        let mut remaining = SMALL_LIMIT;
        for name in entries.keys() {
            interrupted(cancelled)?;
            if let Some(manifest_name) = name.strip_prefix(MANIFESTS) {
                let bytes = read_small(root, name, remaining, cancelled)?;
                remaining = remaining
                    .checked_sub(bytes.len() as u64)
                    .ok_or(Failure::new("metadata-limit"))?;
                let manifest = parse_plugin_state_manifest(&bytes)
                    .map_err(|_| Failure::new("invalid-plugin-state-manifest"))?;
                if manifest.schema_version != PLUGIN_STATE_SCHEMA_VERSION
                    || plugin_state_manifest_name(&bytes) != manifest_name
                {
                    return Err(Failure::new("invalid-plugin-state-manifest"));
                }
                if manifest.project_id != project_id {
                    return Err(Failure::new("foreign-plugin-state-manifest"));
                }
                let revision = ProjectRevision(manifest.project_revision);
                let saved_head = manifest
                    .project_head
                    .filter(|head| {
                        snapshot_revision(head) == Some(revision)
                            && all_entries.contains_key(&format!("snapshots/{head}"))
                    })
                    .ok_or(Failure::new("uncorrelated-plugin-state-manifest"))?;
                metadata.insert(name.clone(), FileProof::of(&bytes));
                by_saved_head
                    .entry(saved_head)
                    .or_default()
                    .push((manifest_name.to_owned(), bytes));
                manifest_names.push(manifest_name.to_owned());
            } else if let Some(hex) = name.strip_prefix(BLOBS) {
                // Preserve valid unreferenced objects too; never drop
                // immutable opaque bytes from a same-identity copy.
                content.insert(name.clone(), format!("sha256:{hex}"));
            }
        }
        if !manifest_names.contains(&head) {
            return Err(Failure::new("invalid-plugin-state-head"));
        }
        Ok(Some(Self {
            witness: RootWitness {
                entries,
                head,
                manifest_names,
            },
            by_saved_head,
            metadata,
            content,
            lengths: BTreeMap::new(),
            pinned_assets: BTreeSet::new(),
        }))
    }

    pub(super) fn add_snapshot(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        head: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let Some(candidates) = self.by_saved_head.remove(head) else {
            if project.routing.processors.is_empty() {
                return Ok(());
            }
            return Err(Failure::new("missing-correlated-plugin-state"));
        };
        // Use the same authoritative correlation and total ordering as
        // restore; no preference for mutable plugin HEAD or file mtime.
        let selected = select_correlated_plugin_state_manifest(
            &candidates,
            project.project_id,
            revision.0,
            Some(head),
        )
        .map_err(|_| Failure::new("invalid-plugin-state-selection"))?;
        for (_, bytes) in &candidates {
            interrupted(cancelled)?;
            let manifest = parse_plugin_state_manifest(bytes)
                .map_err(|_| Failure::new("invalid-plugin-state-manifest"))?;
            self.check_records(project, revision, &manifest)?;
        }
        // The selected capture must cover the authored bytes. An older
        // matching candidate cannot supply the selected state's evidence.
        for (id, owner) in &project.plugin_instances.instances {
            let Some(state) = &owner.authored_state else {
                continue;
            };
            let matches = selected.manifest.entries.iter().any(|record| {
                record.processor_id == *id
                    && matches!(
                        &record.outcome,
                        PluginStateOutcome::Captured { blob_digest, blob_len, .. }
                            if *blob_digest == state.digest() && *blob_len == state.byte_len()
                    )
            });
            if !matches {
                return Err(Failure::new("unsupported-authored-plugin-state"));
            }
            self.require_blob(state.digest(), state.byte_len())?;
        }
        Ok(())
    }

    fn check_records(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        manifest: &PluginStateManifest,
    ) -> Result<()> {
        if !manifest
            .entries
            .iter()
            .map(|record| record.processor_id)
            .eq(project.routing.processors.keys().copied())
        {
            return Err(Failure::new("invalid-plugin-state-record-set"));
        }
        for record in &manifest.entries {
            self.check_record(project, revision, record)?;
        }
        Ok(())
    }

    fn check_record(
        &mut self,
        project: &Project,
        revision: ProjectRevision,
        record: &PluginStateRecord,
    ) -> Result<()> {
        let Some(processor) = project.routing.processors.get(&record.processor_id) else {
            return Err(Failure::new("invalid-plugin-state-binding"));
        };
        let ProcessorBinding::Resolved(plugin) = &processor.binding else {
            return Err(Failure::new("unsupported-plugin-state-binding"));
        };
        let Some(binding) = &record.binding else {
            return Err(Failure::new("invalid-plugin-state-binding"));
        };
        if record.project_revision != revision.0
            || binding.descriptor != plugin.descriptor
            || binding.version != plugin.version
            || binding.capability_revision != plugin.capability_revision
        {
            return Err(Failure::new("invalid-plugin-state-binding"));
        }
        let PluginStateOutcome::Captured {
            quality,
            blob_digest,
            blob_len,
        } = &record.outcome
        else {
            return Err(Failure::new("unsupported-plugin-state-outcome"));
        };
        if !quality.exact_eligible() {
            return Err(Failure::new("unsupported-plugin-state-dependencies"));
        }
        if let Some(reason) = record.external_dependencies.non_exact_reason() {
            return Err(Failure::new(match reason {
                PluginStateExternalDependencyNonExact::AssetUnresolvable => {
                    "unavailable-plugin-state-dependency"
                }
                _ => "unsupported-plugin-state-dependencies",
            }));
        }
        self.require_blob(*blob_digest, *blob_len)?;
        let PluginStateExternalDependencyEvidence::Referenced { assets } =
            &record.external_dependencies
        else {
            return Ok(());
        };
        let mut seen = BTreeSet::new();
        for asset in assets {
            if asset.reference.processor != record.processor_id {
                return Err(Failure::new("foreign-plugin-state-dependency"));
            }
            if asset.reference.locator.trim().is_empty() || !seen.insert(&asset.reference) {
                return Err(Failure::new("invalid-plugin-state-dependency"));
            }
            if let PluginExternalAssetPin::Pinned { digest } = asset.pin {
                self.pinned_assets.insert(digest);
            }
        }
        Ok(())
    }

    fn require_blob(&mut self, digest: ContentDigest, length: u64) -> Result<()> {
        let name = format!("{BLOBS}{}", digest_hex(&digest));
        if self.content.get(&name) != Some(&digest.to_string()) {
            return Err(Failure::new("missing-plugin-state-blob"));
        }
        if self
            .lengths
            .insert(name, length)
            .is_some_and(|old| old != length)
        {
            return Err(Failure::new("conflicting-plugin-state-blob-length"));
        }
        Ok(())
    }

    pub(super) fn finish(
        self,
        root: &RootedDir,
        metadata: &mut BTreeMap<String, FileProof>,
        content: &mut BTreeMap<String, String>,
        lengths: &mut BTreeMap<String, u64>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(SavedProfile, PluginStateWitness)> {
        if !self.by_saved_head.is_empty() {
            return Err(Failure::new("uncorrelated-plugin-state-manifest"));
        }
        // Locators belong to the plugin. Only bytes already in this
        // bundle's plugin CAS travel with the backup. The ordinary copy
        // and readback proofs cover these same content addresses again.
        for digest in &self.pinned_assets {
            let name = format!("{BLOBS}{}", digest_hex(digest));
            if !self.content.contains_key(&name) {
                return Err(Failure::new("missing-plugin-state-dependency"));
            }
            if file_proof(root, &name, cancelled, None)?.sha256 != digest.to_string() {
                return Err(Failure::new("corrupt-plugin-state-dependency"));
            }
        }
        let profile = if self.pinned_assets.is_empty() {
            SavedProfile::Opaque
        } else {
            SavedProfile::OpaquePinned
        };
        metadata.extend(self.metadata);
        content.extend(self.content);
        lengths.extend(self.lengths);
        Ok((profile, PluginStateWitness(self.witness)))
    }
}

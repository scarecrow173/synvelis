//! TIM-04 VCS history plugin-state manifest correlation oracles.
//!
//! These tests cover VcsStaged/VcsCommitted copy restore against immutable
//! `SnapshotEnvelope.revision` metadata retained by the resolver. They use
//! headless in-memory/directory fixtures only: no real VCS provider,
//! plugin ABI, GUI, or external process.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use synvelis_project::*;

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(1), "song"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn apply_op(c: &mut ProjectController, op: ProjectOp) {
    let revision = c.live_revision();
    c.apply(Command {
        expected_revision: revision,
        op,
    })
    .unwrap();
}

fn plugin_project() -> (ProjectController, ProcessorId) {
    let mut c = controller();
    apply_op(
        &mut c,
        ProjectOp::AddTrack {
            name: "drums".into(),
        },
    );
    let track = *c.live().tracks.keys().next().unwrap();
    apply_op(&mut c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c
        .live()
        .routing
        .strips
        .values()
        .find(|strip| strip.owner == StripOwner::Track(track))
        .map(|strip| strip.id)
        .expect("track strip");
    apply_op(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "fx".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: "fixture-fx".into(),
                version: "1.0".into(),
                capability_revision: 1,
            }),
            sidechain_input: false,
        },
    );
    let processor = *c.live().routing.processors.keys().next().unwrap();
    (c, processor)
}

fn envelope_bytes(c: &ProjectController) -> Vec<u8> {
    serde_json::to_vec(&SnapshotEnvelope {
        schema_version: SCHEMA_VERSION,
        project_id: c.live().project_id,
        revision: c.live_revision(),
        project: c.live().clone(),
    })
    .unwrap()
}

/// A schema-v12 fixture with a real routing model. v12 predates plugin
/// instance identities, variant sets, and render policy; migration must
/// project those fields while preserving envelope revision metadata.
fn as_v12_envelope(c: &ProjectController) -> serde_json::Value {
    let mut envelope = serde_json::json!({
        "schema_version": 12,
        "project_id": c.live().project_id,
        "revision": c.live_revision(),
        "project": serde_json::to_value(c.live()).unwrap(),
    });
    let project = envelope["project"].as_object_mut().unwrap();
    project.remove("plugin_instances");
    project.remove("variant_sets");
    project.remove("render_policy");
    envelope
}

#[derive(Default)]
struct FakeVcs {
    files: BTreeMap<String, VcsFileRead>,
    generation: IndexGeneration,
}

impl FakeVcs {
    fn new(generation: &str) -> Self {
        Self {
            generation: IndexGeneration(generation.into()),
            ..Self::default()
        }
    }

    fn file_key(locator: &VcsLocator, path: &str) -> String {
        match locator {
            VcsLocator::Staged { .. } => format!("staged:{path}"),
            VcsLocator::Committed { fixed_revision, .. } => {
                format!("committed:{fixed_revision}:{path}")
            }
        }
    }

    fn put_file(&mut self, locator: &VcsLocator, path: &str, bytes: Vec<u8>) {
        self.files
            .insert(Self::file_key(locator, path), VcsFileRead::Present(bytes));
    }
}

impl VcsBytesPort for FakeVcs {
    fn index_generation(&self, _repository_id: &str) -> Result<IndexGeneration, VcsPortError> {
        Ok(self.generation.clone())
    }

    fn read_file(&self, locator: &VcsLocator, path: &str) -> Result<VcsFileRead, VcsPortError> {
        Ok(self
            .files
            .get(&Self::file_key(locator, path))
            .cloned()
            .unwrap_or(VcsFileRead::Absent))
    }

    fn read_blob(&self, _locator: &VcsLocator, _digest: &str) -> Result<BlobRead, VcsPortError> {
        Ok(BlobRead::Absent)
    }
}

fn committed_vcs_locator(repo: &str, rev: &str, path: &str) -> VcsLocator {
    VcsLocator::Committed {
        repository_id: repo.into(),
        fixed_revision: rev.into(),
        project_path: path.into(),
    }
}

fn staged_vcs_locator(repo: &str, path: &str, generation: &str) -> VcsLocator {
    VcsLocator::Staged {
        repository_id: repo.into(),
        project_path: path.into(),
        index_generation: IndexGeneration(generation.into()),
    }
}

fn committed_snapshot(_c: &ProjectController, bytes: Vec<u8>, rev: &str) -> ImmutableSnapshot {
    let path = "project/song.synv";
    let locator = committed_vcs_locator("repo-1", rev, path);
    let mut port = FakeVcs::new("index-generation-is-not-a-project-revision");
    port.put_file(&locator, path, bytes);
    SnapshotResolver::new()
        .resolve_vcs(
            &port,
            &SnapshotLocator::VcsCommitted {
                repository_id: "repo-1".into(),
                fixed_revision: rev.into(),
                project_path: path.into(),
            },
            &SnapshotCancel::new(),
        )
        .unwrap()
}

fn staged_snapshot(_c: &ProjectController, bytes: Vec<u8>) -> ImmutableSnapshot {
    let path = "project/song.synv";
    let locator = staged_vcs_locator("repo-1", path, "999");
    let mut port = FakeVcs::new("999");
    port.put_file(&locator, path, bytes);
    SnapshotResolver::new()
        .resolve_vcs(
            &port,
            &SnapshotLocator::VcsStaged {
                repository_id: "repo-1".into(),
                project_path: path.into(),
                index_generation: None,
            },
            &SnapshotCancel::new(),
        )
        .unwrap()
}

struct MapBlobs {
    map: BTreeMap<String, Vec<u8>>,
}

impl RestoreBlobSource for MapBlobs {
    fn read_blob(&self, digest: &str, _cancel: &SnapshotCancel) -> Result<BlobRead, String> {
        Ok(match self.map.get(digest) {
            Some(bytes) => BlobRead::Present(bytes.clone()),
            None => BlobRead::Absent,
        })
    }

    fn stat_blob(&self, digest: &str) -> Result<Option<u64>, String> {
        Ok(self.map.get(digest).map(|bytes| bytes.len() as u64))
    }
}

fn empty_blobs() -> MapBlobs {
    MapBlobs {
        map: BTreeMap::new(),
    }
}

fn tmp_dir(tag: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-tim04-vcs-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn request(snapshot: ImmutableSnapshot, output_dir: PathBuf, restore_id: &str) -> RestoreRequest {
    RestoreRequest {
        restore_id: restore_id.into(),
        snapshot,
        output_dir,
        new_project_id: ProjectId::new(777),
        missing_assets: MissingAssetsPolicy::Fail,
    }
}

struct StoreBackedPluginState {
    root: PathBuf,
    manifest_name: String,
    manifest_bytes: Vec<u8>,
}

impl RestorePluginStateSource for StoreBackedPluginState {
    fn head_manifest(&self) -> Result<Option<(String, Vec<u8>)>, String> {
        Ok(Some((
            self.manifest_name.clone(),
            self.manifest_bytes.clone(),
        )))
    }

    fn manifest_names(&self) -> Result<Vec<String>, String> {
        let store = DirectoryPluginStateStore::create(&self.root).map_err(|e| e.to_string())?;
        PluginStateStore::manifest_names(&store).map_err(|e| e.to_string())
    }

    fn read_manifest(&self, name: &str) -> Result<Vec<u8>, String> {
        let store = DirectoryPluginStateStore::create(&self.root).map_err(|e| e.to_string())?;
        PluginStateStore::read_manifest(&store, name).map_err(|e| e.to_string())
    }

    fn read_blob(&self, digest: &ContentDigest) -> Result<Vec<u8>, String> {
        let store = DirectoryPluginStateStore::create(&self.root).map_err(|e| e.to_string())?;
        PluginStateStore::read_blob(&store, digest).map_err(|e| e.to_string())
    }
}

struct ScriptPluginState {
    head: (String, Vec<u8>),
    candidates: Vec<(String, Vec<u8>)>,
    blobs: BTreeMap<String, Vec<u8>>,
}

impl RestorePluginStateSource for ScriptPluginState {
    fn head_manifest(&self) -> Result<Option<(String, Vec<u8>)>, String> {
        Ok(Some(self.head.clone()))
    }

    fn manifest_candidates(&self) -> Result<Vec<(String, Vec<u8>)>, String> {
        Ok(self.candidates.clone())
    }

    fn read_blob(&self, digest: &ContentDigest) -> Result<Vec<u8>, String> {
        self.blobs
            .get(&digest.to_string())
            .cloned()
            .ok_or_else(|| format!("missing blob {digest}"))
    }
}

fn store_source(root: &Path) -> StoreBackedPluginState {
    let store = DirectoryPluginStateStore::create(root).unwrap();
    let head = store.head().unwrap().expect("store head");
    let manifest_bytes = PluginStateStore::read_manifest(&store, &head).unwrap();
    StoreBackedPluginState {
        root: root.to_path_buf(),
        manifest_name: head,
        manifest_bytes,
    }
}

fn write_plugin_state_generation(
    store: &mut DirectoryPluginStateStore,
    c: &ProjectController,
    processor_id: ProcessorId,
    project_revision: u64,
    project_head: Option<String>,
    blob: &[u8],
) -> (String, Vec<u8>, ContentDigest) {
    write_plugin_state_generation_with_ordering(
        store,
        c,
        processor_id,
        project_revision,
        project_head,
        None,
        blob,
    )
}

fn write_plugin_state_generation_with_ordering(
    store: &mut DirectoryPluginStateStore,
    c: &ProjectController,
    processor_id: ProcessorId,
    project_revision: u64,
    project_head: Option<String>,
    ordering_key: Option<PluginStateOrderingKey>,
    blob: &[u8],
) -> (String, Vec<u8>, ContentDigest) {
    let blob_digest = ContentDigest::sha256(blob);
    store.put_blob(&blob_digest, blob).unwrap();
    let manifest = PluginStateManifest {
        schema_version: PLUGIN_STATE_SCHEMA_VERSION,
        project_id: c.live().project_id,
        project_revision,
        project_head,
        ordering_key,
        entries: vec![PluginStateRecord {
            processor_id,
            binding: None,
            project_revision,
            stored_at: "fixture".into(),
            outcome: PluginStateOutcome::Captured {
                quality: StateCaptureQuality::Quiescent,
                blob_digest,
                blob_len: blob.len() as u64,
            },
            detail: None,
            external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
        }],
    };
    let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    let manifest_name = store.save_manifest(&manifest_bytes).unwrap();
    (manifest_name, manifest_bytes, blob_digest)
}

fn ordering_key(sequence: u64) -> PluginStateOrderingKey {
    PluginStateOrderingKey::new(std::num::NonZeroU64::new(sequence).unwrap())
}

fn restore_with_source(
    snapshot: ImmutableSnapshot,
    source: &dyn RestorePluginStateSource,
    tag: &str,
) -> (Result<RestoreReceipt, RestoreError>, PathBuf, PathBuf) {
    let blobs = empty_blobs();
    let parent = tmp_dir(tag);
    let dest = parent.join("copy");
    let ports = RestorePorts {
        blobs: &blobs,
        plugin_state: Some(source),
        storage: None,
        branch_content: None,
    };
    let result = restore_as_copy(
        &request(snapshot, dest.clone(), tag),
        &ports,
        &SnapshotCancel::new(),
    );
    (result, parent, dest)
}

fn copy_error(
    snapshot: ImmutableSnapshot,
    source: &dyn RestorePluginStateSource,
    tag: &str,
) -> RestoreError {
    let (result, parent, dest) = restore_with_source(snapshot, source, tag);
    let err = result.expect_err("copy must fail closed");
    assert!(!dest.exists(), "failed copy must not publish a bundle");
    let _ = std::fs::remove_dir_all(&parent);
    err
}

fn read_published_envelope(dest: &Path) -> SnapshotEnvelope {
    let head = std::fs::read_to_string(dest.join("HEAD")).unwrap();
    let bytes = std::fs::read(dest.join("snapshots").join(head.trim())).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn committed_copy_selects_unique_historical_manifest_by_envelope_revision() {
    let (c, processor) = plugin_project();
    let revision = c.live_revision();
    let snapshot = committed_snapshot(
        &c,
        envelope_bytes(&c),
        "vcs-commit-999-not-a-project-revision",
    );
    assert_eq!(snapshot.origin, SnapshotOrigin::VcsCommitted);
    assert_eq!(snapshot.projection.source_revision(), Some(revision));

    let store_dir = tmp_dir("committed-store");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    let (old_name, old_manifest_bytes, old_blob_digest) = write_plugin_state_generation(
        &mut store,
        &c,
        processor,
        revision.0,
        Some(snapshot_name(revision)),
        b"old-plugin-state",
    );
    let (new_name, _new_manifest_bytes, _new_blob_digest) = write_plugin_state_generation(
        &mut store,
        &c,
        processor,
        revision.0 + 1,
        None,
        b"new-plugin-state",
    );
    assert_eq!(store.head().unwrap().as_deref(), Some(new_name.as_str()));
    let source = store_source(&store_dir);

    let (result, parent, dest) = restore_with_source(snapshot.clone(), &source, "committed-pos");
    let receipt = result.expect("unique correlated manifest copies");
    assert_eq!(receipt.outcome, RestoreOutcome::Published);
    assert_eq!(receipt.project_revision, revision);
    assert_eq!(receipt.snapshot_name, snapshot_name(revision));

    let copied_store = DirectoryPluginStateStore::create(dest.join("plugin-state")).unwrap();
    let copied_head = copied_store.head().unwrap().unwrap();
    assert_eq!(copied_head, old_name);
    assert_eq!(
        PluginStateStore::read_manifest(&copied_store, &copied_head).unwrap(),
        old_manifest_bytes,
        "manifest bytes must be verbatim historical bytes"
    );
    assert_eq!(
        PluginStateStore::read_blob(&copied_store, &old_blob_digest).unwrap(),
        b"old-plugin-state"
    );
    assert_eq!(
        store.head().unwrap().as_deref(),
        Some(new_name.as_str()),
        "copy must not move the mutable source plugin-state HEAD"
    );

    let copied_manifest: PluginStateManifest = serde_json::from_slice(&old_manifest_bytes).unwrap();
    assert_eq!(copied_manifest.project_id, c.live().project_id);
    assert_ne!(copied_manifest.project_id, ProjectId::new(777));

    let envelope = read_published_envelope(&dest);
    assert_eq!(envelope.revision, revision);
    assert_eq!(
        envelope.project.plugin_instances,
        snapshot.projection.project().plugin_instances,
        "plugin instance identity/stable IDs survive VCS historical copy"
    );

    let _ = std::fs::remove_dir_all(&parent);
    let _ = std::fs::remove_dir_all(&store_dir);
}

#[test]
fn staged_copy_selects_unique_manifest_without_saved_head_metadata() {
    let (c, processor) = plugin_project();
    let revision = c.live_revision();
    let snapshot = staged_snapshot(&c, envelope_bytes(&c));
    assert_eq!(snapshot.origin, SnapshotOrigin::VcsStaged);
    assert_eq!(snapshot.projection.source_revision(), Some(revision));

    let store_dir = tmp_dir("staged-store");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    let (old_name, old_manifest_bytes, old_blob_digest) = write_plugin_state_generation(
        &mut store,
        &c,
        processor,
        revision.0,
        None,
        b"staged-plugin-state",
    );
    let (new_name, _new_manifest_bytes, _new_blob_digest) = write_plugin_state_generation(
        &mut store,
        &c,
        processor,
        revision.0 + 1,
        None,
        b"later-plugin-state",
    );
    let source = store_source(&store_dir);

    let (result, parent, dest) = restore_with_source(snapshot, &source, "staged-pos");
    let receipt = result.expect("staged copy selects unique revision match");
    assert_eq!(receipt.project_revision, revision);
    let copied_store = DirectoryPluginStateStore::create(dest.join("plugin-state")).unwrap();
    let copied_head = copied_store.head().unwrap().unwrap();
    assert_eq!(copied_head, old_name);
    assert_eq!(
        PluginStateStore::read_manifest(&copied_store, &copied_head).unwrap(),
        old_manifest_bytes
    );
    assert_eq!(
        PluginStateStore::read_blob(&copied_store, &old_blob_digest).unwrap(),
        b"staged-plugin-state"
    );
    assert_eq!(
        store.head().unwrap().as_deref(),
        Some(new_name.as_str()),
        "staged copy must not rewind or advance the source HEAD"
    );

    let _ = std::fs::remove_dir_all(&parent);
    let _ = std::fs::remove_dir_all(&store_dir);
}

#[test]
fn migrated_vcs_snapshot_uses_source_bytes_revision_after_projection() {
    let (c, processor) = plugin_project();
    let revision = c.live_revision();
    let v12_bytes = serde_json::to_vec(&as_v12_envelope(&c)).unwrap();
    let snapshot = committed_snapshot(&c, v12_bytes, "legacy-commit");
    assert_eq!(snapshot.identity.schema_version, 12);
    assert_eq!(snapshot.projection.projection_version(), SCHEMA_VERSION);
    assert_eq!(snapshot.projection.source_revision(), Some(revision));
    assert!(
        !snapshot.projection.project().routing.processors.is_empty(),
        "the migrated fixture must keep its processor"
    );

    let store_dir = tmp_dir("migrated-store");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    let (_name, manifest_bytes, _digest) = write_plugin_state_generation(
        &mut store,
        &c,
        processor,
        revision.0,
        None,
        b"migrated-state",
    );
    let source = store_source(&store_dir);
    let (result, parent, dest) = restore_with_source(snapshot, &source, "migrated-pos");
    let receipt = result.expect("migrated snapshot correlates by source envelope revision");
    assert_eq!(receipt.project_revision, revision);
    let copied_store = DirectoryPluginStateStore::create(dest.join("plugin-state")).unwrap();
    let copied_head = copied_store.head().unwrap().unwrap();
    assert_eq!(
        PluginStateStore::read_manifest(&copied_store, &copied_head).unwrap(),
        manifest_bytes
    );

    let _ = std::fs::remove_dir_all(&parent);
    let _ = std::fs::remove_dir_all(&store_dir);
}

#[test]
fn vcs_copy_negative_candidates_fail_closed() {
    let (c, processor) = plugin_project();
    let revision = c.live_revision();
    let snapshot = committed_snapshot(&c, envelope_bytes(&c), "negative-commit");
    let store_dir = tmp_dir("negative-store");

    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    write_plugin_state_generation(
        &mut store,
        &c,
        processor,
        revision.0 + 1,
        None,
        b"newer-only",
    );
    let source = store_source(&store_dir);
    let err = copy_error(snapshot.clone(), &source, "neg-no-match");
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("no immutable plugin manifest correlates")),
        "{err:?}"
    );

    let _ = std::fs::remove_dir_all(&store_dir);
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    let (_name, first_bytes, _digest) = write_plugin_state_generation(
        &mut store,
        &c,
        processor,
        revision.0,
        None,
        b"same-revision",
    );
    let mut first: PluginStateManifest = serde_json::from_slice(&first_bytes).unwrap();
    first.entries[0].stored_at = "first".into();
    store
        .save_manifest(&serde_json::to_vec(&first).unwrap())
        .unwrap();
    let source = store_source(&store_dir);
    let err = copy_error(snapshot.clone(), &source, "neg-ambiguous");
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("2 immutable plugin manifests")),
        "{err:?}"
    );

    let _ = std::fs::remove_dir_all(&store_dir);
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    let (_name, bytes, _digest) = write_plugin_state_generation(
        &mut store,
        &c,
        processor,
        revision.0,
        None,
        b"foreign-state",
    );
    let mut foreign: PluginStateManifest = serde_json::from_slice(&bytes).unwrap();
    foreign.project_id = ProjectId::new(999);
    store
        .save_manifest(&serde_json::to_vec(&foreign).unwrap())
        .unwrap();
    let _ = std::fs::remove_file(
        store_dir
            .join("manifests")
            .join(plugin_state_manifest_name(&bytes)),
    );
    let source = store_source(&store_dir);
    let err = copy_error(snapshot.clone(), &source, "neg-foreign");
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("foreign candidates: 1")),
        "{err:?}"
    );

    let _ = std::fs::remove_dir_all(&store_dir);
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    write_plugin_state_generation(&mut store, &c, processor, revision.0, None, b"valid-state");
    store.save_manifest(b"not-json").unwrap();
    let source = store_source(&store_dir);
    let err = copy_error(snapshot.clone(), &source, "neg-corrupt");
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("parse")),
        "{err:?}"
    );

    let _ = std::fs::remove_dir_all(&store_dir);
}

#[test]
fn vcs_copy_invalid_manifest_and_blob_failures_do_not_publish() {
    let (c, processor) = plugin_project();
    let revision = c.live_revision();
    let snapshot = committed_snapshot(&c, envelope_bytes(&c), "invalid-commit");
    let store_dir = tmp_dir("invalid-store");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    let (valid_name, valid_bytes, valid_blob_digest) =
        write_plugin_state_generation(&mut store, &c, processor, revision.0, None, b"valid-state");
    let mut valid_blobs = BTreeMap::new();
    valid_blobs.insert(valid_blob_digest.to_string(), b"valid-state".to_vec());
    let source =
        |candidates: Vec<(String, Vec<u8>)>, blobs: BTreeMap<String, Vec<u8>>| ScriptPluginState {
            head: (valid_name.clone(), valid_bytes.clone()),
            candidates,
            blobs,
        };

    let err = copy_error(
        snapshot.clone(),
        &source(
            vec![("not-a-plugin-manifest".into(), valid_bytes.clone())],
            valid_blobs.clone(),
        ),
        "neg-invalid-name",
    );
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("invalid plugin manifest candidate name")),
        "{err:?}"
    );

    let err = copy_error(
        snapshot.clone(),
        &source(
            vec![(
                plugin_state_manifest_name(b"other bytes"),
                valid_bytes.clone(),
            )],
            valid_blobs.clone(),
        ),
        "neg-name-digest",
    );
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("does not match its content-derived name")),
        "{err:?}"
    );

    let mut unsupported: PluginStateManifest = serde_json::from_slice(&valid_bytes).unwrap();
    unsupported.schema_version += 1;
    let unsupported_bytes = serde_json::to_vec(&unsupported).unwrap();
    let unsupported_name = plugin_state_manifest_name(&unsupported_bytes);
    let err = copy_error(
        snapshot.clone(),
        &source(
            vec![(unsupported_name, unsupported_bytes)],
            valid_blobs.clone(),
        ),
        "neg-schema",
    );
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("unsupported schema_version")),
        "{err:?}"
    );

    let err = copy_error(
        snapshot.clone(),
        &source(
            vec![(valid_name.clone(), valid_bytes.clone())],
            BTreeMap::new(),
        ),
        "neg-missing-blob",
    );
    assert!(matches!(err, RestoreError::Io { .. }), "{err:?}");

    let mut corrupt_blobs = BTreeMap::new();
    corrupt_blobs.insert(valid_blob_digest.to_string(), b"corrupt-state".to_vec());
    let err = copy_error(
        snapshot,
        &source(
            vec![(valid_name.clone(), valid_bytes.clone())],
            corrupt_blobs,
        ),
        "neg-corrupt-blob",
    );
    assert!(
        matches!(err, RestoreError::Validation { ref detail } if detail.contains("plugin blob digest mismatch")),
        "{err:?}"
    );

    let _ = std::fs::remove_dir_all(&store_dir);
}

#[test]
fn vcs_copy_without_resolver_revision_metadata_fails_closed() {
    let (c, processor) = plugin_project();
    let revision = c.live_revision();
    let mut snapshot = committed_snapshot(&c, envelope_bytes(&c), "metadata-commit");
    snapshot.projection = ReadOnlyProjectProjection::new(
        snapshot.projection.source_schema_version(),
        snapshot.projection.project().clone(),
    );
    assert_eq!(snapshot.projection.source_revision(), None);

    let store_dir = tmp_dir("metadata-store");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    write_plugin_state_generation(&mut store, &c, processor, revision.0, None, b"valid-state");
    let source = store_source(&store_dir);
    let err = copy_error(snapshot, &source, "neg-no-metadata");
    assert!(
        matches!(err, RestoreError::InvalidRequest { ref detail } if detail.contains("revision metadata")),
        "{err:?}"
    );
    let _ = std::fs::remove_dir_all(&store_dir);
}

#[test]
fn unsupported_legacy_vcs_schema_fails_before_manifest_selection() {
    let (c, _processor) = plugin_project();
    let mut envelope = serde_json::to_value(SnapshotEnvelope {
        schema_version: SCHEMA_VERSION,
        project_id: c.live().project_id,
        revision: c.live_revision(),
        project: c.live().clone(),
    })
    .unwrap();
    envelope["schema_version"] = serde_json::json!(4);
    let bytes = serde_json::to_vec(&envelope).unwrap();
    let path = "project/song.synv";
    let locator = committed_vcs_locator("repo-1", "legacy-commit", path);
    let mut port = FakeVcs::new("gen");
    port.put_file(&locator, path, bytes);
    let err = SnapshotResolver::new()
        .resolve_vcs(
            &port,
            &SnapshotLocator::VcsCommitted {
                repository_id: "repo-1".into(),
                fixed_revision: "legacy-commit".into(),
                project_path: path.into(),
            },
            &SnapshotCancel::new(),
        )
        .expect_err("unsupported legacy schema must fail at resolution");
    assert!(matches!(err, SnapshotError::UnsupportedSchema { found: 4 }));
}

#[test]
fn saved_project_head_mismatch_remains_fail_closed() {
    let (c, processor) = plugin_project();
    let revision = c.live_revision();
    let mut snapshot = SnapshotResolver::new()
        .capture_live(&c, revision, &SnapshotCancel::new(), None)
        .unwrap();
    snapshot.identity.locator = FixedSnapshotLocator::Saved {
        project_id: c.live().project_id,
        head: snapshot_name(revision),
    };

    let store_dir = tmp_dir("head-mismatch-store");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    write_plugin_state_generation(
        &mut store,
        &c,
        processor,
        revision.0,
        Some("wrong-head.json".into()),
        b"wrong-head-state",
    );
    let source = store_source(&store_dir);
    let err = copy_error(snapshot, &source, "neg-head-mismatch");
    assert!(
        matches!(err, RestoreError::PluginStateSelection { .. }),
        "{err:?}"
    );
    let _ = std::fs::remove_dir_all(&store_dir);
}

#[test]
fn ordered_vcs_candidates_select_highest_key_independent_of_enumeration() {
    let (c, processor) = plugin_project();
    let revision = c.live_revision();
    let snapshot = committed_snapshot(&c, envelope_bytes(&c), "ordered-commit");
    let store_dir = tmp_dir("ordered-store");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    let (old_name, old_bytes, old_digest) = write_plugin_state_generation_with_ordering(
        &mut store,
        &c,
        processor,
        revision.0,
        None,
        Some(ordering_key(1)),
        b"ordered-old",
    );
    let (new_name, new_bytes, new_digest) = write_plugin_state_generation_with_ordering(
        &mut store,
        &c,
        processor,
        revision.0,
        None,
        Some(ordering_key(2)),
        b"ordered-new",
    );
    let mut blobs = BTreeMap::new();
    blobs.insert(old_digest.to_string(), b"ordered-old".to_vec());
    blobs.insert(new_digest.to_string(), b"ordered-new".to_vec());
    let forward = vec![(old_name, old_bytes), (new_name.clone(), new_bytes.clone())];
    let mut reverse = forward.clone();
    reverse.reverse();

    for (tag, candidates) in [("forward", forward), ("reverse", reverse)] {
        let source = ScriptPluginState {
            head: (new_name.clone(), new_bytes.clone()),
            candidates,
            blobs: blobs.clone(),
        };
        let (result, parent, dest) = restore_with_source(snapshot.clone(), &source, tag);
        result.expect("distinct ordered candidates select the highest key");
        let copied_store = DirectoryPluginStateStore::create(dest.join("plugin-state")).unwrap();
        let copied_head = copied_store.head().unwrap().unwrap();
        assert_eq!(
            PluginStateStore::read_manifest(&copied_store, &copied_head).unwrap(),
            new_bytes,
            "{tag}: enumeration order must not change the selected bytes"
        );
        let _ = std::fs::remove_dir_all(&parent);
    }
    let _ = std::fs::remove_dir_all(&store_dir);
}

#[test]
fn duplicate_mixed_and_malformed_ordering_candidates_fail_closed() {
    let (c, processor) = plugin_project();
    let revision = c.live_revision();
    let snapshot = committed_snapshot(&c, envelope_bytes(&c), "ordered-negative-commit");
    let store_dir = tmp_dir("ordered-negative-store");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    let (_legacy_name, legacy_bytes, legacy_digest) =
        write_plugin_state_generation(&mut store, &c, processor, revision.0, None, b"legacy-state");
    let (_ordered_name, ordered_bytes, ordered_digest) =
        write_plugin_state_generation_with_ordering(
            &mut store,
            &c,
            processor,
            revision.0,
            None,
            Some(ordering_key(2)),
            b"ordered-state",
        );
    let mut blobs = BTreeMap::new();
    blobs.insert(legacy_digest.to_string(), b"legacy-state".to_vec());
    blobs.insert(ordered_digest.to_string(), b"ordered-state".to_vec());
    let source = |candidates: Vec<(String, Vec<u8>)>| ScriptPluginState {
        head: (
            plugin_state_manifest_name(&ordered_bytes),
            ordered_bytes.clone(),
        ),
        candidates,
        blobs: blobs.clone(),
    };
    let named = |bytes: &Vec<u8>| (plugin_state_manifest_name(bytes), bytes.clone());

    let mut duplicate_manifest: PluginStateManifest =
        serde_json::from_slice(&ordered_bytes).unwrap();
    duplicate_manifest.entries[0].stored_at = "duplicate-key".into();
    let duplicate_bytes = serde_json::to_vec(&duplicate_manifest).unwrap();
    let err = copy_error(
        snapshot.clone(),
        &source(vec![named(&ordered_bytes), named(&duplicate_bytes)]),
        "dup-ordering-key",
    );
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("duplicate ordering key")),
        "{err:?}"
    );

    let err = copy_error(
        snapshot.clone(),
        &source(vec![named(&legacy_bytes), named(&ordered_bytes)]),
        "mixed-ordering-key",
    );
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("lack ordering metadata")),
        "{err:?}"
    );

    let malformed_text = String::from_utf8(ordered_bytes.clone())
        .unwrap()
        .replace("\"ordering_key\":2", "\"ordering_key\":0");
    let malformed_bytes = malformed_text.into_bytes();
    let err = copy_error(
        snapshot,
        &source(vec![named(&malformed_bytes)]),
        "malformed-ordering-key",
    );
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("parse")),
        "{err:?}"
    );
    let _ = std::fs::remove_dir_all(&store_dir);
}

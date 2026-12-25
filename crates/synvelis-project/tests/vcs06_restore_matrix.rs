//! VCS-06 (issue #97): restore fixture rows not covered by
//! `vcs05_restore.rs` — interrupted-staging resume, tampered/foreign/
//! orphan staging conflicts, plugin-state required/copy paths,
//! traversal leaf rejection, and case-conflicting siblings.
//!
//! Real OS durability certification, real provider/plugin-host E2E,
//! and consumer lanes stay `NotRun`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use synvelis_project::controller::{Command, ProjectController};
use synvelis_project::id::{CounterIdGenerator, ProcessorId, ProjectId};
use synvelis_project::ops::ProjectOp;
use synvelis_project::plugin_state::{
    DirectoryPluginStateStore, PluginStateExternalDependencyEvidence, PluginStateManifest,
    PluginStateOutcome, PluginStateRecord, PluginStateStore, StateCaptureQuality,
    plugin_state_manifest_name,
};
use synvelis_project::project::Project;
use synvelis_project::restore::{
    MissingAssetsPolicy, RestoreBlobSource, RestoreError, RestoreOutcome, RestorePorts,
    RestoreRequest, restore_as_copy,
};
use synvelis_project::routing::{PluginRef, ProcessorBinding, StripOwner};
use synvelis_project::snapshot::{
    BlobProbe, BlobRead, ContentDigest, FixedSnapshotLocator, ImmutableSnapshot, SnapshotCancel,
    SnapshotResolver,
};
use synvelis_project::store::snapshot_name;

// ── fixtures (mirrors vcs05_restore.rs) ───────────────────────────

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(1), "song"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn apply_op(c: &mut ProjectController, op: ProjectOp) {
    let rev = c.live_revision();
    c.apply(Command {
        expected_revision: rev,
        op,
    })
    .unwrap();
}

struct AllPresentProbe;

impl BlobProbe for AllPresentProbe {
    fn probe(&self, _digest: &str) -> BlobRead {
        BlobRead::Present(vec![0])
    }
}

fn snap_live(c: &ProjectController) -> ImmutableSnapshot {
    SnapshotResolver::new()
        .capture_live(
            c,
            c.live_revision(),
            &SnapshotCancel::new(),
            Some(&AllPresentProbe),
        )
        .unwrap()
}

const PAYLOAD_A: &[u8] = b"fake-media-payload";
const PAYLOAD_B: &[u8] = b"fake-media-payload-2";

/// Project with two real-digest assets + sources + track/lane — two
/// blob reads give the interrupt fixture a deterministic mid-
/// materialize cancel point.
fn media_project() -> (ProjectController, Vec<String>) {
    let mut c = controller();
    apply_op(
        &mut c,
        ProjectOp::AddTrack {
            name: "drums".into(),
        },
    );
    let track = *c.live().tracks.keys().next().unwrap();
    apply_op(&mut c, ProjectOp::AddLane { track_id: track });
    let mut digests = Vec::new();
    for payload in [PAYLOAD_A, PAYLOAD_B] {
        let digest = ContentDigest::sha256(payload).to_string();
        apply_op(
            &mut c,
            ProjectOp::RegisterAsset {
                digest: digest.clone(),
            },
        );
        let asset = *c.live().assets.keys().next_back().unwrap();
        apply_op(
            &mut c,
            ProjectOp::RegisterSource {
                asset_id: asset,
                content_digest: digest.clone(),
            },
        );
        digests.push(digest);
    }
    (c, digests)
}

/// Project with a resolved plugin processor (plugin-state required).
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
        .find(|s| s.owner == StripOwner::Track(track))
        .map(|s| s.id)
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
    let pid = *c.live().routing.processors.keys().next().unwrap();
    (c, pid)
}

struct MapBlobs {
    map: std::collections::BTreeMap<String, Vec<u8>>,
}

impl RestoreBlobSource for MapBlobs {
    fn read_blob(&self, digest: &str, _cancel: &SnapshotCancel) -> Result<BlobRead, String> {
        Ok(match self.map.get(digest) {
            Some(b) => BlobRead::Present(b.clone()),
            None => BlobRead::Absent,
        })
    }
    fn stat_blob(&self, digest: &str) -> Result<Option<u64>, String> {
        Ok(self.map.get(digest).map(|b| b.len() as u64))
    }
}

/// Cancels a cloned [`SnapshotCancel`] (the clone shares the flag)
/// during the first blob read — simulates an interrupt *after* the
/// staging manifest was written but before materialize completes.
struct InterruptOnceBlobs {
    inner: MapBlobs,
    cancel: SnapshotCancel,
    armed: AtomicBool,
}

impl RestoreBlobSource for InterruptOnceBlobs {
    fn read_blob(&self, digest: &str, cancel: &SnapshotCancel) -> Result<BlobRead, String> {
        if !self.armed.swap(true, Ordering::SeqCst) {
            self.cancel.cancel();
        }
        self.inner.read_blob(digest, cancel)
    }
    fn stat_blob(&self, digest: &str) -> Result<Option<u64>, String> {
        self.inner.stat_blob(digest)
    }
}

fn tmp_dir(tag: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-vcs06-{tag}-{}-{}",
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

fn media_ports(blobs: &MapBlobs) -> RestorePorts<'_> {
    RestorePorts {
        blobs,
        plugin_state: None,
        storage: None,
        branch_content: None,
    }
}

fn media_blobs() -> MapBlobs {
    MapBlobs {
        map: [
            (
                ContentDigest::sha256(PAYLOAD_A).to_string(),
                PAYLOAD_A.to_vec(),
            ),
            (
                ContentDigest::sha256(PAYLOAD_B).to_string(),
                PAYLOAD_B.to_vec(),
            ),
        ]
        .into_iter()
        .collect(),
    }
}

fn staging_dir(parent: &Path, leaf: &str, restore_id: &str) -> PathBuf {
    parent.join(format!(".{leaf}.restore-{restore_id}"))
}

/// Runs a restore expected to be interrupted mid-materialize and
/// returns the error; asserts the staging tree remains and no
/// destination was published.
fn interrupt_restore(
    snap: &ImmutableSnapshot,
    dest: &Path,
    staging: &Path,
    rid: &str,
) -> RestoreError {
    let cancel = SnapshotCancel::new();
    let flaky = InterruptOnceBlobs {
        inner: media_blobs(),
        cancel: cancel.clone(),
        armed: AtomicBool::new(false),
    };
    let ports = RestorePorts {
        blobs: &flaky,
        plugin_state: None,
        storage: None,
        branch_content: None,
    };
    let err = restore_as_copy(
        &request(snap.clone(), dest.to_path_buf(), rid),
        &ports,
        &cancel,
    )
    .expect_err("interrupted restore must fail");
    assert!(staging.exists(), "staging must remain for resume");
    assert!(!dest.exists());
    err
}

// ── VCS-RESTORE-03: crash / resume / readback ─────────────────────

#[test]
fn interrupted_staging_resumes_to_published() {
    let (c, _digests) = media_project();
    let snap = snap_live(&c);
    let parent = tmp_dir("resume");
    let dest = parent.join("copy-r");
    let staging = staging_dir(&parent, "copy-r", "r-r");

    let err = interrupt_restore(&snap, &dest, &staging, "r-r");
    assert!(
        matches!(err, RestoreError::Cancelled | RestoreError::Io { .. }),
        "unexpected interrupt error: {err:?}"
    );

    // Resume with a healthy source: same request → Published.
    let blobs = media_blobs();
    let ports = media_ports(&blobs);
    let receipt = restore_as_copy(
        &request(snap, dest.clone(), "r-r"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap();
    assert_eq!(receipt.outcome, RestoreOutcome::Published);
    assert!(dest.join("HEAD").exists());
    assert!(dest.join("restore-receipt.json").exists());
    assert!(!staging.exists(), "staging consumed by publish");
    let _ = std::fs::remove_dir_all(&parent);
}

// Model the durable journal states on either side of the rename after
// real materialization. This is a filesystem recovery-state fixture,
// not a claim that we killed a process at the rename instruction.
struct ValidatedCopy {
    root: PathBuf,
    dest: PathBuf,
    staging: PathBuf,
    req: RestoreRequest,
    renamed: bool,
}

impl ValidatedCopy {
    fn new(tag: &str, renamed: bool) -> Self {
        let (source, _) = media_project();
        let root = tmp_dir(tag);
        let dest = root.join("copy");
        let req = request(snap_live(&source), dest.clone(), "validated-case");
        let blobs = media_blobs();
        let original = restore_as_copy(&req, &media_ports(&blobs), &SnapshotCancel::new()).unwrap();
        assert_eq!(original.outcome, RestoreOutcome::Published);
        mark_validated_journal(&dest);
        let staging = staging_dir(&root, "copy", "validated-case");
        if !renamed {
            std::fs::rename(&dest, &staging).unwrap();
        }
        Self {
            root,
            dest,
            staging,
            req,
            renamed,
        }
    }

    fn active(&self) -> &Path {
        if self.renamed {
            &self.dest
        } else {
            &self.staging
        }
    }

    fn retry(&self) -> Result<synvelis_project::restore::RestoreReceipt, RestoreError> {
        let blobs = media_blobs();
        restore_as_copy(&self.req, &media_ports(&blobs), &SnapshotCancel::new())
    }

    fn assert_refused_without_change(&self) {
        let before = restore_tree_bytes(&self.root);
        let result = self.retry();
        assert!(
            matches!(&result, Err(RestoreError::Validation { .. })),
            "unacknowledged validated copy must be reverified, got {result:?}"
        );
        assert_eq!(restore_tree_bytes(&self.root), before);
        assert_eq!(self.dest.exists(), self.renamed);
        assert_eq!(self.staging.exists(), !self.renamed);
        assert!(!self.active().join("restore-receipt.json").exists());
    }

    fn assert_finalizes_once(&self) {
        let receipt = self.retry().unwrap();
        assert_eq!(receipt.outcome, RestoreOutcome::Published);
        assert_eq!(receipt.assets.copied, 2);
        assert_eq!(receipt.new_project_id, self.req.new_project_id);
        assert!(!self.staging.exists());
        let head = std::fs::read_to_string(self.dest.join("HEAD")).unwrap();
        assert_eq!(head.trim(), receipt.snapshot_name);
        let envelope: synvelis_project::store::SnapshotEnvelope = serde_json::from_slice(
            &std::fs::read(self.dest.join("snapshots").join(head.trim())).unwrap(),
        )
        .unwrap();
        let mut expected = self.req.snapshot.projection.project().clone();
        expected.project_id = self.req.new_project_id;
        assert_eq!(envelope.project, expected);
        assert_eq!(envelope.revision, receipt.project_revision);
        for payload in [PAYLOAD_A, PAYLOAD_B] {
            assert_eq!(
                std::fs::read(restore_asset_path(&self.dest, payload)).unwrap(),
                payload
            );
        }
        let before = restore_tree_bytes(&self.root);
        assert_eq!(self.retry().unwrap().outcome, RestoreOutcome::Replayed);
        assert_eq!(restore_tree_bytes(&self.root), before);
    }
}

fn mark_validated_journal(dest: &Path) {
    let path = dest.join("restore.json");
    let mut journal: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(journal["stage"], "published");
    journal["stage"] = serde_json::Value::String("validated".into());
    journal["receipt"] = serde_json::Value::Null;
    std::fs::write(&path, serde_json::to_vec(&journal).unwrap()).unwrap();
    std::fs::remove_file(dest.join("restore-receipt.json")).unwrap();
}

impl Drop for ValidatedCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn restore_asset_path(root: &Path, bytes: &[u8]) -> PathBuf {
    let digest = ContentDigest::sha256(bytes).to_string();
    root.join("blobs")
        .join("sha256")
        .join(digest.trim_start_matches("sha256:"))
}

fn restore_tree_bytes(root: &Path) -> std::collections::BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut result = std::collections::BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let key = path.strip_prefix(root).unwrap().to_path_buf();
            if path.is_dir() {
                result.insert(key, None);
                dirs.push(path);
            } else {
                result.insert(key, Some(std::fs::read(path).unwrap()));
            }
        }
    }
    result
}

fn validated_asset_corruption(renamed: bool) {
    let copy = ValidatedCopy::new("validated-asset", renamed);
    let path = restore_asset_path(copy.active(), PAYLOAD_A);
    let mut wrong = PAYLOAD_A.to_vec();
    wrong[0] ^= 0xff;
    std::fs::write(&path, &wrong).unwrap();
    copy.assert_refused_without_change();
    std::fs::remove_file(&path).unwrap();
    copy.assert_refused_without_change();
    // The already-validated copy is not rematerialized implicitly:
    // resume is possible only once its original exact bytes are present.
    std::fs::write(&path, PAYLOAD_A).unwrap();
    copy.assert_finalizes_once();
}

#[test]
fn validated_restore_refuses_wrong_asset_before_rename() {
    validated_asset_corruption(false);
}

#[test]
fn validated_restore_refuses_wrong_asset_after_rename() {
    validated_asset_corruption(true);
}

#[test]
fn validated_restore_refuses_changed_fixed_fork_content() {
    for renamed in [false, true] {
        let copy = ValidatedCopy::new("validated-fork-content", renamed);
        let head = std::fs::read_to_string(copy.active().join("HEAD")).unwrap();
        let path = copy.active().join("snapshots").join(head.trim());
        let original = std::fs::read(&path).unwrap();
        let mut envelope: synvelis_project::store::SnapshotEnvelope =
            serde_json::from_slice(&original).unwrap();
        envelope.project.name = "different same-ID project".into();
        // A well-formed, internally valid Project is not necessarily
        // the exact fork owned by this fixed restore request.
        envelope.project.validate_references().unwrap();
        std::fs::write(&path, serde_json::to_vec(&envelope).unwrap()).unwrap();
        copy.assert_refused_without_change();
        std::fs::write(&path, original).unwrap();
        copy.assert_finalizes_once();
    }
}

#[test]
fn validated_restore_missing_plugin_tree_never_creates_directories() {
    for renamed in [false, true] {
        let (source_project, processor) = plugin_project();
        let root = tmp_dir("validated-plugin-tree");
        let state_root = root.join("source-state");
        let mut source_store = DirectoryPluginStateStore::create(&state_root).unwrap();
        let payload = b"fixture-opaque-plugin-state";
        let (manifest_name, manifest_bytes, digest) = write_plugin_state_generation(
            &mut source_store,
            &source_project,
            processor,
            source_project.live_revision().0,
            None,
            payload,
        );
        let source = StoreBackedPluginState {
            root: state_root,
            manifest_name,
            manifest_bytes,
        };
        let dest = root.join("copy");
        let req = request(
            snap_live(&source_project),
            dest.clone(),
            "validated-plugin-case",
        );
        let blobs = MapBlobs {
            map: std::collections::BTreeMap::new(),
        };
        let ports = RestorePorts {
            blobs: &blobs,
            plugin_state: Some(&source),
            storage: None,
            branch_content: None,
        };
        let original = restore_as_copy(&req, &ports, &SnapshotCancel::new()).unwrap();
        assert_eq!(original.outcome, RestoreOutcome::Published);
        mark_validated_journal(&dest);
        let staging = staging_dir(&root, "copy", "validated-plugin-case");
        if !renamed {
            std::fs::rename(&dest, &staging).unwrap();
        }
        let pending = if renamed { &dest } else { &staging };
        let plugin_dir = pending.join("plugin-state");
        let held = root.join("held-plugin-state");
        std::fs::rename(&plugin_dir, &held).unwrap();
        let before = restore_tree_bytes(&root);
        let result = restore_as_copy(&req, &ports, &SnapshotCancel::new());
        assert!(
            matches!(
                &result,
                Err(RestoreError::Validation { .. } | RestoreError::Io { .. })
            ),
            "missing plugin-state must refuse the pending publication, got {result:?}"
        );
        assert!(!plugin_dir.exists());
        assert!(!pending.join("restore-receipt.json").exists());
        assert_eq!(restore_tree_bytes(&root), before);
        std::fs::rename(&held, &plugin_dir).unwrap();
        let receipt = restore_as_copy(&req, &ports, &SnapshotCancel::new()).unwrap();
        assert_eq!(receipt.outcome, RestoreOutcome::Published);
        assert!(receipt.plugin_state.is_some());
        let restored = DirectoryPluginStateStore::create(dest.join("plugin-state")).unwrap();
        assert_eq!(restored.read_blob(&digest).unwrap(), payload);
        assert!(!staging.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn published_restore_replays_recorded_receipt_after_later_project_save() {
    let copy = ValidatedCopy::new("published-later-save", true);
    let receipt = copy.retry().unwrap();
    assert_eq!(receipt.outcome, RestoreOutcome::Published);
    let mut bundle =
        synvelis_project::store::DirectoryBundleStore::open_existing(&copy.dest).unwrap();
    let mut user = controller();
    user.load(&bundle).unwrap();
    assert_eq!(user.live().project_id, receipt.new_project_id);
    apply_op(
        &mut user,
        ProjectOp::SetProjectName {
            name: "legitimate subsequent edit".into(),
        },
    );
    user.save(&mut bundle).unwrap();
    let later = std::fs::read_to_string(copy.dest.join("HEAD")).unwrap();
    assert_ne!(later.trim(), receipt.snapshot_name);
    let before = restore_tree_bytes(&copy.root);
    let replay = copy.retry().unwrap();
    assert_eq!(replay.outcome, RestoreOutcome::Replayed);
    assert_eq!(replay.project_revision, receipt.project_revision);
    assert_eq!(
        replay.source_snapshot_digest,
        receipt.source_snapshot_digest
    );
    assert_eq!(restore_tree_bytes(&copy.root), before);
}

#[test]
fn tampered_staging_fails_resume_and_keeps_destination_absent() {
    let (c, _digests) = media_project();
    let snap = snap_live(&c);
    let parent = tmp_dir("tamper");
    let dest = parent.join("copy-t");
    let staging = staging_dir(&parent, "copy-t", "r-t");

    interrupt_restore(&snap, &dest, &staging, "r-t");

    // Corrupt the staged snapshot envelope — resume re-materializes
    // idempotently, but `publish_file` refuses an existing file whose
    // bytes differ, so readback verification must reject the resume
    // before anything is published. (HEAD uses `publish_replace` and
    // would be healed; the envelope is `CreateNew`-verified.)
    let head = std::fs::read_to_string(staging.join("HEAD")).unwrap();
    let envelope = staging.join("snapshots").join(head.trim());
    assert!(
        envelope.exists(),
        "staged envelope written during materialize"
    );
    std::fs::write(&envelope, b"tampered-envelope-bytes").unwrap();

    let blobs = media_blobs();
    let ports = media_ports(&blobs);
    let err = restore_as_copy(
        &request(snap, dest.clone(), "r-t"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            RestoreError::Validation { .. }
                | RestoreError::Io { .. }
                | RestoreError::MissingAsset { .. }
        ),
        "unexpected error: {err:?}"
    );
    assert!(!dest.exists());
    assert!(
        staging.exists(),
        "failed resume keeps staging for inspection"
    );
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn foreign_staging_manifest_conflicts() {
    let (c_a, _digests) = media_project();
    let snap_a = snap_live(&c_a);
    let parent = tmp_dir("foreign");
    let dest = parent.join("copy-f");
    let staging = staging_dir(&parent, "copy-f", "r-f");

    // Interrupt restore A mid-materialize.
    interrupt_restore(&snap_a, &dest, &staging, "r-f");

    // A *different* snapshot under the same restore_id must not
    // silently resume A's staging tree.
    let mut c_b = controller();
    apply_op(
        &mut c_b,
        ProjectOp::SetProjectName {
            name: "other".into(),
        },
    );
    let snap_b = snap_live(&c_b);
    let blobs = media_blobs();
    let ports = media_ports(&blobs);
    let err = restore_as_copy(
        &request(snap_b, dest.clone(), "r-f"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(
        matches!(err, RestoreError::StagingConflict { .. }),
        "{err:?}"
    );
    assert!(!dest.exists());
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn orphan_staging_dir_conflicts() {
    let (c, _digests) = media_project();
    let snap = snap_live(&c);
    let parent = tmp_dir("orphan");
    let dest = parent.join("copy-o");
    // Staging dir exists but holds no manifest — never deleted blindly.
    std::fs::create_dir_all(staging_dir(&parent, "copy-o", "r-o")).unwrap();
    let blobs = MapBlobs {
        map: std::collections::BTreeMap::default(),
    };
    let ports = media_ports(&blobs);
    let err = restore_as_copy(
        &request(snap, dest.clone(), "r-o"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(
        matches!(err, RestoreError::StagingConflict { .. }),
        "{err:?}"
    );
    assert!(!dest.exists());
    let _ = std::fs::remove_dir_all(&parent);
}

// ── VCS-RESTORE-04: plugin state ──────────────────────────────────

#[test]
fn processor_project_requires_plugin_state_source() {
    let (c, _pid) = plugin_project();
    let snap = snap_live(&c);
    let parent = tmp_dir("psreq");
    let dest = parent.join("copy-p");
    let blobs = MapBlobs {
        map: std::collections::BTreeMap::default(),
    };
    let ports = RestorePorts {
        blobs: &blobs,
        plugin_state: None,
        storage: None,
        branch_content: None,
    };
    let err = restore_as_copy(
        &request(snap, dest.clone(), "r-p"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(
        matches!(err, RestoreError::PluginStateRequired { .. }),
        "{err:?}"
    );
    assert!(!dest.exists());
    let _ = std::fs::remove_dir_all(&parent);
}

/// Serves a real `DirectoryPluginStateStore` layout back as the
/// restore read port.
struct StoreBackedPluginState {
    root: PathBuf,
    manifest_name: String,
    manifest_bytes: Vec<u8>,
}

impl synvelis_project::restore::RestorePluginStateSource for StoreBackedPluginState {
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

/// Directly scripted restore read port used to inject malformed
/// immutable candidates and blob read failures that a validating
/// directory store layout would not intentionally create.
struct ScriptPluginState {
    head: (String, Vec<u8>),
    candidates: Vec<(String, Vec<u8>)>,
    blobs: std::collections::BTreeMap<String, Vec<u8>>,
}

impl synvelis_project::restore::RestorePluginStateSource for ScriptPluginState {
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

/// Publishes one captured plugin-state manifest generation into
/// `store`, returning its content-derived name/bytes and blob digest.
fn write_plugin_state_generation(
    store: &mut DirectoryPluginStateStore,
    c: &ProjectController,
    processor_id: ProcessorId,
    project_revision: u64,
    project_head: Option<String>,
    blob: &[u8],
) -> (String, Vec<u8>, ContentDigest) {
    let blob_digest = ContentDigest::sha256(blob);
    store.put_blob(&blob_digest, blob).unwrap();
    let manifest = PluginStateManifest {
        schema_version: synvelis_project::plugin_state::PLUGIN_STATE_SCHEMA_VERSION,
        project_id: c.live().project_id,
        project_revision,
        project_head,
        ordering_key: None,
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

#[test]
fn plugin_state_manifest_and_blobs_are_copied() {
    let (c, pid) = plugin_project();
    let snap = snap_live(&c);

    // Build an authentic plugin-state store: one Captured record
    // pointing at a content-addressed blob.
    let blob = b"plugin-state-payload".to_vec();
    let blob_digest = ContentDigest::sha256(&blob);
    let store_dir = tmp_dir("psstore");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    store.put_blob(&blob_digest, &blob).unwrap();
    let manifest = PluginStateManifest {
        schema_version: synvelis_project::plugin_state::PLUGIN_STATE_SCHEMA_VERSION,
        project_id: c.live().project_id,
        project_revision: c.live_revision().0,
        project_head: None,
        ordering_key: None,
        entries: vec![PluginStateRecord {
            processor_id: pid,
            binding: None,
            project_revision: c.live_revision().0,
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
    assert_eq!(manifest_name, plugin_state_manifest_name(&manifest_bytes));

    let source = StoreBackedPluginState {
        root: store_dir.clone(),
        manifest_name,
        manifest_bytes,
    };
    let blobs = MapBlobs {
        map: std::collections::BTreeMap::default(),
    };
    let parent = tmp_dir("pscopy");
    let dest = parent.join("copy-ps");
    let ports = RestorePorts {
        blobs: &blobs,
        plugin_state: Some(&source),
        storage: None,
        branch_content: None,
    };
    let receipt = restore_as_copy(
        &request(snap, dest.clone(), "r-ps"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap();
    assert_eq!(receipt.outcome, RestoreOutcome::Published);
    let report = receipt.plugin_state.expect("plugin-state report");
    assert_ne!(report.manifest_name, "");

    // The published bundle carries the plugin-state tree.
    let ps_dir = dest.join("plugin-state");
    assert!(
        ps_dir
            .join("manifests")
            .read_dir()
            .unwrap()
            .next()
            .is_some()
    );
    assert!(ps_dir.join("blobs").read_dir().unwrap().next().is_some());
    let _ = std::fs::remove_dir_all(&parent);
    let _ = std::fs::remove_dir_all(&store_dir);
}

#[test]
fn copy_restore_selects_historical_manifest_not_advanced_head() {
    let (c, pid) = plugin_project();
    let historical_revision = c.live_revision().0;
    let snap = snap_live(&c);
    let store_dir = tmp_dir("pshiststore");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();

    let (_old_name, old_manifest_bytes, old_blob_digest) = write_plugin_state_generation(
        &mut store,
        &c,
        pid,
        historical_revision,
        None,
        b"old-plugin-state",
    );
    let (new_name, new_manifest_bytes, _new_blob_digest) = write_plugin_state_generation(
        &mut store,
        &c,
        pid,
        historical_revision + 1,
        None,
        b"new-plugin-state",
    );
    assert_eq!(store.head().unwrap().as_deref(), Some(new_name.as_str()));

    let source = StoreBackedPluginState {
        root: store_dir.clone(),
        manifest_name: new_name.clone(),
        manifest_bytes: new_manifest_bytes,
    };
    let blobs = MapBlobs {
        map: std::collections::BTreeMap::default(),
    };
    let parent = tmp_dir("pshistcopy");
    let dest = parent.join("copy-pshist");
    let ports = RestorePorts {
        blobs: &blobs,
        plugin_state: Some(&source),
        storage: None,
        branch_content: None,
    };
    let receipt = restore_as_copy(
        &request(snap, dest.clone(), "r-pshist"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap();
    assert_eq!(receipt.outcome, RestoreOutcome::Published);

    let copied_store = DirectoryPluginStateStore::create(dest.join("plugin-state")).unwrap();
    let copied_head = copied_store.head().unwrap().unwrap();
    let copied_manifest = copied_store.read_manifest(&copied_head).unwrap();
    assert_eq!(
        copied_manifest, old_manifest_bytes,
        "historical copy must not copy the advanced source HEAD manifest"
    );
    assert_eq!(
        copied_store.read_blob(&old_blob_digest).unwrap(),
        b"old-plugin-state"
    );
    assert_eq!(
        store.head().unwrap().as_deref(),
        Some(new_name.as_str()),
        "copy must not rewind or advance the source store HEAD"
    );
    let _ = std::fs::remove_dir_all(&parent);
    let _ = std::fs::remove_dir_all(&store_dir);
}

fn copy_error(store_dir: &Path, snap: ImmutableSnapshot, tag: &str) -> RestoreError {
    let store = DirectoryPluginStateStore::create(store_dir).unwrap();
    let head = store.head().unwrap().expect("head");
    let manifest_bytes = PluginStateStore::read_manifest(&store, &head).unwrap();
    let source = StoreBackedPluginState {
        root: store_dir.to_path_buf(),
        manifest_name: head,
        manifest_bytes,
    };
    let blobs = MapBlobs {
        map: std::collections::BTreeMap::default(),
    };
    let parent = tmp_dir(tag);
    let dest = parent.join("copy");
    let ports = RestorePorts {
        blobs: &blobs,
        plugin_state: Some(&source),
        storage: None,
        branch_content: None,
    };
    let err = restore_as_copy(
        &request(snap, dest.clone(), tag),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(!dest.exists());
    let _ = std::fs::remove_dir_all(&parent);
    err
}

#[test]
fn copy_restore_rejects_missing_ambiguous_and_corrupt_candidates() {
    let (c, pid) = plugin_project();
    let revision = c.live_revision().0;
    let snap = snap_live(&c);
    let store_dir = tmp_dir("psnegstore");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();

    // No candidate at the snapshot revision.
    let (_newer_name, newer_bytes, _newer_digest) =
        write_plugin_state_generation(&mut store, &c, pid, revision + 1, None, b"newer");
    let mut foreign: PluginStateManifest = serde_json::from_slice(&newer_bytes).unwrap();
    foreign.project_id = ProjectId::new(999);
    foreign.project_revision = revision;
    foreign.entries[0].project_revision = revision;
    store
        .save_manifest(&serde_json::to_vec(&foreign).unwrap())
        .unwrap();
    let err = copy_error(&store_dir, snap.clone(), "r-ps-nomatch");
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("foreign candidates: 1")),
        "{err:?}"
    );

    // Two distinct immutable bytes can carry the same revision; no ordering
    // exists in schema v1, so restore must not guess.
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    let (_name, bytes, _digest) =
        write_plugin_state_generation(&mut store, &c, pid, revision, None, b"same-revision");
    let mut first: PluginStateManifest = serde_json::from_slice(&bytes).unwrap();
    first.entries[0].stored_at = "fixture-first".into();
    store
        .save_manifest(&serde_json::to_vec(&first).unwrap())
        .unwrap();
    let err = copy_error(&store_dir, snap.clone(), "r-ps-ambiguous");
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("2 immutable plugin manifests")),
        "{err:?}"
    );

    // A corrupt visible candidate poisons selection even when another
    // candidate would match: enumeration must not silently skip it.
    let _ = std::fs::remove_dir_all(&store_dir);
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    write_plugin_state_generation(&mut store, &c, pid, revision, None, b"valid");
    store.save_manifest(b"not-json").unwrap();
    let err = copy_error(&store_dir, snap.clone(), "r-ps-corrupt");
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("parse")),
        "{err:?}"
    );

    // TIM-04 VCS history correlation intentionally changed the old pin
    // that rejected every VCS locator here. VcsStaged/VcsCommitted now
    // use immutable envelope revision metadata; their positive and
    // fail-closed oracles live in `tim04_vcs_history_manifest_correlation.rs`.
    let _ = std::fs::remove_dir_all(&store_dir);
}

fn script_copy_error(
    snap: ImmutableSnapshot,
    source: &ScriptPluginState,
    tag: &str,
) -> RestoreError {
    let blobs = MapBlobs {
        map: std::collections::BTreeMap::default(),
    };
    let parent = tmp_dir(tag);
    let dest = parent.join("copy");
    let ports = RestorePorts {
        blobs: &blobs,
        plugin_state: Some(source),
        storage: None,
        branch_content: None,
    };
    let err = restore_as_copy(
        &request(snap, dest.clone(), tag),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(!dest.exists(), "failed copy must not publish a bundle");
    let _ = std::fs::remove_dir_all(&parent);
    err
}

#[test]
fn copy_restore_rejects_invalid_candidates_and_blob_failures_fail_closed() {
    let (c, pid) = plugin_project();
    let revision = c.live_revision().0;
    let snap = snap_live(&c);
    let store_dir = tmp_dir("psinvalidstore");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    let (valid_name, valid_bytes, valid_blob_digest) =
        write_plugin_state_generation(&mut store, &c, pid, revision, None, b"valid-state");
    let valid_blob = b"valid-state".to_vec();
    let mut valid_blobs = std::collections::BTreeMap::new();
    valid_blobs.insert(valid_blob_digest.to_string(), valid_blob.clone());

    let source = |candidates: Vec<(String, Vec<u8>)>,
                  blobs: std::collections::BTreeMap<String, Vec<u8>>| {
        ScriptPluginState {
            head: (valid_name.clone(), valid_bytes.clone()),
            candidates,
            blobs,
        }
    };

    // A restore read port must not be able to smuggle an invalid manifest
    // name into the publish bundle.
    let err = script_copy_error(
        snap.clone(),
        &source(
            vec![("not-a-plugin-manifest".into(), valid_bytes.clone())],
            valid_blobs.clone(),
        ),
        "r-ps-invalid-name",
    );
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("invalid plugin manifest candidate name")),
        "{err:?}"
    );

    // A valid-looking object name must match the candidate bytes'
    // content-derived immutable name.
    let err = script_copy_error(
        snap.clone(),
        &source(
            vec![(
                plugin_state_manifest_name(b"other bytes"),
                valid_bytes.clone(),
            )],
            valid_blobs.clone(),
        ),
        "r-ps-name-digest-mismatch",
    );
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("does not match its content-derived name")),
        "{err:?}"
    );

    // Schema version is validated before bytes are copied.
    let mut unsupported: PluginStateManifest = serde_json::from_slice(&valid_bytes).unwrap();
    unsupported.schema_version += 1;
    let unsupported_bytes = serde_json::to_vec(&unsupported).unwrap();
    let unsupported_name = plugin_state_manifest_name(&unsupported_bytes);
    let err = script_copy_error(
        snap.clone(),
        &source(
            vec![(unsupported_name, unsupported_bytes)],
            valid_blobs.clone(),
        ),
        "r-ps-unsupported-schema",
    );
    assert!(
        matches!(err, RestoreError::PluginStateSelection { ref detail } if detail.contains("unsupported schema_version")),
        "{err:?}"
    );

    // A referenced blob absent from the source must not produce a partial
    // publish bundle.
    let err = script_copy_error(
        snap.clone(),
        &source(
            vec![(valid_name.clone(), valid_bytes.clone())],
            std::collections::BTreeMap::new(),
        ),
        "r-ps-missing-blob",
    );
    assert!(matches!(err, RestoreError::Io { .. }), "{err:?}");

    // Source bytes that do not match the referenced content digest are
    // rejected before the manifest is published.
    let mut corrupt_blobs = std::collections::BTreeMap::new();
    corrupt_blobs.insert(valid_blob_digest.to_string(), b"corrupt-state".to_vec());
    let err = script_copy_error(
        snap,
        &source(
            vec![(valid_name.clone(), valid_bytes.clone())],
            corrupt_blobs,
        ),
        "r-ps-corrupt-blob",
    );
    assert!(
        matches!(err, RestoreError::Validation { ref detail } if detail.contains("plugin blob digest mismatch")),
        "{err:?}"
    );
    let _ = std::fs::remove_dir_all(&store_dir);
}

#[test]
fn copy_restore_saved_head_correlation_is_required() {
    let (c, pid) = plugin_project();
    let revision = c.live_revision().0;
    let head = snapshot_name(c.live_revision());
    let mut snap = snap_live(&c);
    snap.identity.locator = FixedSnapshotLocator::Saved {
        project_id: c.live().project_id,
        head: head.clone(),
    };
    let store_dir = tmp_dir("pssavedstore");
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    write_plugin_state_generation(&mut store, &c, pid, revision, Some(head), b"saved-state");

    let blobs = MapBlobs {
        map: std::collections::BTreeMap::default(),
    };
    let parent = tmp_dir("pssavedcopy");
    let dest = parent.join("copy");
    let source = StoreBackedPluginState {
        root: store_dir.clone(),
        manifest_name: store.head().unwrap().unwrap(),
        manifest_bytes: PluginStateStore::read_manifest(&store, &store.head().unwrap().unwrap())
            .unwrap(),
    };
    let ports = RestorePorts {
        blobs: &blobs,
        plugin_state: Some(&source),
        storage: None,
        branch_content: None,
    };
    let receipt = restore_as_copy(
        &request(snap, dest.clone(), "r-ps-saved"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap();
    assert_eq!(receipt.outcome, RestoreOutcome::Published);
    let _ = std::fs::remove_dir_all(&parent);

    let _ = std::fs::remove_dir_all(&store_dir);
    let mut store = DirectoryPluginStateStore::create(&store_dir).unwrap();
    write_plugin_state_generation(
        &mut store,
        &c,
        pid,
        revision,
        Some("wrong-head.json".into()),
        b"wrong-head-state",
    );
    let mut snap = snap_live(&c);
    snap.identity.locator = FixedSnapshotLocator::Saved {
        project_id: c.live().project_id,
        head: snapshot_name(c.live_revision()),
    };
    let err = copy_error(&store_dir, snap, "r-ps-head-mismatch");
    assert!(
        matches!(err, RestoreError::PluginStateSelection { .. }),
        "{err:?}"
    );
    let _ = std::fs::remove_dir_all(&store_dir);
}

// ── VCS-RESTORE-05: destination traversal / case conflicts ─────────

#[test]
fn dotdot_leaf_is_rejected_before_any_write() {
    let (c, _digests) = media_project();
    let snap = snap_live(&c);
    let parent = tmp_dir("dotdot");
    let blobs = MapBlobs {
        map: std::collections::BTreeMap::default(),
    };
    let ports = media_ports(&blobs);
    let err = restore_as_copy(
        &request(snap, parent.join(".."), "r-dd"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(
        matches!(err, RestoreError::InvalidRequest { .. }),
        "{err:?}"
    );
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn case_conflicting_sibling_is_rejected() {
    let (c, _digests) = media_project();
    let snap = snap_live(&c);
    let parent = tmp_dir("case");
    // Sibling differing only by ASCII case — rejected on every FS
    // because the conflict scan is lexical, not FS-dependent.
    std::fs::create_dir_all(parent.join("Copy-Case")).unwrap();
    let blobs = MapBlobs {
        map: std::collections::BTreeMap::default(),
    };
    let ports = media_ports(&blobs);
    let err = restore_as_copy(
        &request(snap, parent.join("copy-case"), "r-cc"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(
        matches!(err, RestoreError::DestinationExists { .. }),
        "{err:?}"
    );
    assert!(parent.join("Copy-Case").exists());
    let _ = std::fs::remove_dir_all(&parent);
}

// ── VCS-RESTORE-REAL (Windows FS fault subset) ────────────────────
//
// Real Windows share-mode/readonly faults against the staging
// tree. These rows are Windows-only by construction: `share_mode`
// is a Win32 concept and a read-only *directory* attribute is not
// enforceable through `std::fs` on Windows (NTFS ignores it for
// child creation), so the honest fault targets are files inside
// the staging tree — the same boundary `store_publish.rs` uses.
// Non-Windows legs of these rows stay `NotRun`.

/// The staging manifest filename — the on-disk journal contract
/// (`restore.json` inside `.<leaf>.restore-<id>/`).
#[cfg(windows)]
const STAGING_MANIFEST: &str = "restore.json";

/// Interrupts a restore, then holds `staging/restore.json` with
/// every share denied (`share_mode(0)`). Resume must fail with a
/// typed [`RestoreError::Io`] before any mutation, keep the staging
/// tree, and publish normally once the handle is released.
#[cfg(windows)]
#[test]
fn locked_staging_manifest_fails_typed_and_resume_recovers() {
    use std::os::windows::fs::OpenOptionsExt;

    let (c, _digests) = media_project();
    let snap = snap_live(&c);
    let parent = tmp_dir("fslock");
    let dest = parent.join("copy-fl");
    let staging = staging_dir(&parent, "copy-fl", "r-fl");
    interrupt_restore(&snap, &dest, &staging, "r-fl");

    let manifest = staging.join(STAGING_MANIFEST);
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&manifest)
        .expect("exclusive hold on staging manifest");

    let blobs = media_blobs();
    let ports = media_ports(&blobs);
    let err = restore_as_copy(
        &request(snap.clone(), dest.clone(), "r-fl"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(
        matches!(err, RestoreError::Io { .. }),
        "locked manifest must be a typed Io failure: {err:?}"
    );
    assert!(staging.exists(), "staging must survive the fault");
    assert!(!dest.exists(), "nothing may publish under the fault");

    drop(held);
    let receipt = restore_as_copy(
        &request(snap, dest.clone(), "r-fl"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap();
    assert_eq!(receipt.outcome, RestoreOutcome::Published);
    assert!(dest.join("HEAD").exists());
    assert!(!staging.exists(), "staging consumed by publish");
    let _ = std::fs::remove_dir_all(&parent);
}

/// Same exclusive-hold row at the rename boundary: `staging/HEAD`
/// is held with `FILE_SHARE_READ` only (the `store_publish.rs`
/// pattern) — reads still classify, but the atomic replace in
/// `publish_replace` cannot complete. The failure is typed and the
/// staging tree remains resumable.
#[cfg(windows)]
#[test]
fn locked_staging_head_blocks_publish_rename_and_recovers() {
    use std::os::windows::fs::OpenOptionsExt;

    let (c, _digests) = media_project();
    let snap = snap_live(&c);
    let parent = tmp_dir("fshead");
    let dest = parent.join("copy-fh");
    let staging = staging_dir(&parent, "copy-fh", "r-fh");
    interrupt_restore(&snap, &dest, &staging, "r-fh");

    // HEAD exists after the interrupted materialize (envelope +
    // HEAD publish before the first blob read).
    let head = staging.join("HEAD");
    assert!(head.exists(), "interrupted staging must hold HEAD");
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1) // FILE_SHARE_READ: reads pass, replace fails
        .open(&head)
        .expect("share-read hold on staging HEAD");

    let blobs = media_blobs();
    let ports = media_ports(&blobs);
    let err = restore_as_copy(
        &request(snap.clone(), dest.clone(), "r-fh"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(
        matches!(err, RestoreError::Io { .. }),
        "locked HEAD must fail typed before publish: {err:?}"
    );
    assert!(staging.exists(), "staging must survive the fault");
    assert!(!dest.exists(), "nothing may publish under the fault");

    drop(lock);
    let receipt = restore_as_copy(
        &request(snap, dest.clone(), "r-fh"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap();
    assert_eq!(receipt.outcome, RestoreOutcome::Published);
    let _ = std::fs::remove_dir_all(&parent);
}

/// Read-only staging manifest: reads still succeed, but the
/// `publish_replace` bookkeeping write cannot replace the read-only
/// file — the resume fails typed *before* the publish rename, the
/// destination stays absent, and clearing the attribute recovers.
#[cfg(windows)]
#[test]
fn readonly_staging_manifest_is_rejected_before_publish() {
    let (c, _digests) = media_project();
    let snap = snap_live(&c);
    let parent = tmp_dir("fsro");
    let dest = parent.join("copy-ro");
    let staging = staging_dir(&parent, "copy-ro", "r-ro");
    interrupt_restore(&snap, &dest, &staging, "r-ro");

    let manifest = staging.join(STAGING_MANIFEST);
    let original_perms = std::fs::metadata(&manifest).unwrap().permissions();
    let mut perms = original_perms.clone();
    perms.set_readonly(true);
    std::fs::set_permissions(&manifest, perms).unwrap();

    let blobs = media_blobs();
    let ports = media_ports(&blobs);
    let err = restore_as_copy(
        &request(snap.clone(), dest.clone(), "r-ro"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap_err();
    assert!(
        matches!(err, RestoreError::Io { .. }),
        "read-only manifest must be a typed Io failure: {err:?}"
    );
    assert!(staging.exists(), "staging must survive the fault");
    assert!(!dest.exists(), "publish must not complete under the fault");

    std::fs::set_permissions(&manifest, original_perms).unwrap();
    let receipt = restore_as_copy(
        &request(snap, dest.clone(), "r-ro"),
        &ports,
        &SnapshotCancel::new(),
    )
    .unwrap();
    assert_eq!(receipt.outcome, RestoreOutcome::Published);
    let _ = std::fs::remove_dir_all(&parent);
}

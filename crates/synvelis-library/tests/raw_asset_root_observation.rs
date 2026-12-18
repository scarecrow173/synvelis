//! Non-destructive diagnostics for Synvelis #1148; never call `gc_orphans` here.

mod common;

use std::{collections::BTreeSet, fs};

use synvelis_library::{
    AssetProvider, ImportIntent, ImportStore, LocalBlobDir, LocalFolderProvider,
    StagedBlobPublisher, import_verified,
};
use synvelis_project::{
    AssetId, Command, CounterIdGenerator, DirectoryBundleStore, Error, IdGenerator, ImportId,
    Operation, Project, ProjectController, ProjectId, ProjectOp, ProjectStore, SnapshotEnvelope,
    SourceState,
    snapshot::ContentDigest,
    store::raw_asset_roots::{ProjectRawAssetRoot as Root, RawAssetRootError},
};

use common::{TempTree, aref, cx, pid};

fn controller(project_id: ProjectId) -> ProjectController {
    ProjectController::new(
        Project::new(project_id, "roots"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn apply(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .expect("project command");
}

#[test]
fn observes_real_saved_and_redo_roots_without_touching_bundle() {
    let tree = TempTree::new("raw-roots-saved");
    let payload = b"actual verified import";
    tree.write("provider/a.bin", payload);
    let provider = LocalFolderProvider::new(pid(1), tree.join("provider")).unwrap();
    let pin = provider.pin(&aref(pid(1), "a.bin"), &cx()).unwrap();
    let bundle = tree.join("bundle");
    let mut store = DirectoryBundleStore::create(&bundle).unwrap();
    let imports = ImportStore::new(bundle.join("staging"), bundle.join("media"));
    let blobs = LocalBlobDir::new(imports.blob_dir());
    let project_id = ProjectId::new(1);
    let mut editor = controller(project_id);
    let import_id = ImportId::new(77);
    let outcome = import_verified(
        &provider,
        &ImportIntent {
            import_id,
            expected_project_revision: editor.live_revision(),
            source: pin,
            target: None,
        },
        &imports,
        &blobs,
        &StagedBlobPublisher,
        &mut editor,
        &cx(),
    )
    .unwrap();
    let sha = ContentDigest::sha256(payload);
    assert_eq!(sha.to_string(), outcome.content_digest.to_string());
    let blob = imports.blob_path(&outcome.content_digest);
    let manifest = imports.staging_dir(import_id).join("import-manifest.json");
    let manifest_bytes = fs::read(&manifest).unwrap();
    let saved = editor.save(&mut store).unwrap();
    let envelope = store.read_snapshot(&saved.head).unwrap();
    let head_path = bundle.join("HEAD");
    let head_bytes = fs::read(&head_path).unwrap();

    assert!(editor.undo().unwrap());
    assert!(editor.live().assets.is_empty());
    assert!(editor.live().sources.is_empty());
    let undone = editor.live_revision();
    let overview = store
        .observe_project_raw_asset_roots(&bundle, project_id, &editor)
        .unwrap();
    assert_eq!(overview.live_revision, undone);
    assert_eq!(overview.bundle, bundle);
    assert_eq!(
        overview.sha256[&sha],
        BTreeSet::from([Root::History, Root::Saved])
    );
    let observed_saved = overview.saved.unwrap();
    assert_eq!(observed_saved.state, saved);
    assert_eq!(
        observed_saved.envelope_digest,
        ContentDigest::sha256(&envelope)
    );

    // The original controller still has actual Redo; a separately reopened
    // controller sees the exact saved object and reads the real SHA file.
    let mut reopened = controller(project_id);
    reopened.load(&store).unwrap();
    assert_eq!(reopened.saved(), Some(&saved));
    assert_eq!(
        reopened.live().assets[&outcome.commit.asset_id].digest,
        sha.to_string()
    );
    assert_eq!(fs::read(&blob).unwrap().as_slice(), payload);
    assert!(editor.redo().unwrap());
    assert_eq!(
        editor.live().assets[&outcome.commit.asset_id].digest,
        sha.to_string()
    );

    // Real editing after another Undo clears Redo; the same blob is
    // now solely a Saved root, even while the original manifest exists.
    assert!(editor.undo().unwrap());
    apply(
        &mut editor,
        ProjectOp::AddTrack {
            name: "new edit".into(),
        },
    );
    let saved_only = store
        .observe_project_raw_asset_roots(&bundle, project_id, &editor)
        .unwrap();
    assert_eq!(saved_only.sha256[&sha], BTreeSet::from([Root::Saved]));
    assert!(!editor.redo().unwrap());
    assert_eq!(fs::read(&head_path).unwrap(), head_bytes);
    assert_eq!(store.read_snapshot(&saved.head).unwrap(), envelope);
    assert_eq!(fs::read(&manifest).unwrap(), manifest_bytes);
    assert_eq!(fs::read(&blob).unwrap().as_slice(), payload);
    assert!(!bundle.join("HEAD.lock").exists());
}

#[test]
fn persisted_import_receipt_keeps_its_own_digest_after_media_retargeting() {
    let tree = TempTree::new("raw-roots-import-receipt");
    let old_bytes = b"original imported bytes";
    let new_bytes = b"replacement imported bytes";
    tree.write("provider/old", old_bytes);
    tree.write("provider/new", new_bytes);
    let provider = LocalFolderProvider::new(pid(1), tree.join("provider")).unwrap();
    let bundle = tree.join("bundle");
    let mut store = DirectoryBundleStore::create(&bundle).unwrap();
    let imports = ImportStore::new(bundle.join("staging"), bundle.join("media"));
    let blobs = LocalBlobDir::new(imports.blob_dir());
    let project_id = ProjectId::new(1);
    let mut editor = controller(project_id);
    let mut import = |name, id| {
        let pin = provider.pin(&aref(pid(1), name), &cx()).unwrap();
        import_verified(
            &provider,
            &ImportIntent {
                import_id: ImportId::new(id),
                expected_project_revision: editor.live_revision(),
                source: pin,
                target: None,
            },
            &imports,
            &blobs,
            &StagedBlobPublisher,
            &mut editor,
            &cx(),
        )
        .unwrap()
    };
    let first = import("old", 77);
    let second = import("new", 78);
    let old = ContentDigest::sha256(old_bytes);
    let new = ContentDigest::sha256(new_bytes);

    // Build a valid saved project in which both current media records
    // use the replacement; only the original applied-import receipt
    // refers to the first blob. No edit history survives a fresh load.
    let mut changed = editor.live().clone();
    changed
        .assets
        .get_mut(&first.commit.asset_id)
        .unwrap()
        .digest = new.to_string();
    changed
        .sources
        .get_mut(&first.commit.source_id)
        .unwrap()
        .content_digest = new.to_string();
    let saved = ProjectController::new(
        changed,
        Box::new(CounterIdGenerator::new(editor.snapshot_id_watermark())),
    )
    .save(&mut store)
    .unwrap();
    let mut reopened = controller(project_id);
    reopened.load(&store).unwrap();
    assert!(!reopened.undo().unwrap());
    assert_eq!(reopened.saved(), Some(&saved));
    assert_eq!(
        reopened.live().applied_imports[&ImportId::new(77)].content_hash,
        old.to_string()
    );
    let report = store
        .observe_project_raw_asset_roots(&bundle, project_id, &reopened)
        .unwrap();
    let live_saved = BTreeSet::from([Root::Live, Root::Saved]);
    assert_eq!(report.sha256.get(&old), Some(&live_saved));
    assert_eq!(report.sha256.get(&new), Some(&live_saved));
    assert_eq!(report.sha256.len(), 2);
    assert_eq!(
        fs::read(imports.blob_path(&first.content_digest)).unwrap(),
        old_bytes
    );
    assert_eq!(
        fs::read(imports.blob_path(&second.content_digest)).unwrap(),
        new_bytes
    );
}

#[test]
fn source_digest_and_canonical_asset_duplicates_are_independent_roots() {
    let tree = TempTree::new("raw-roots-source");
    let store = DirectoryBundleStore::create(tree.path()).unwrap();
    let project_id = ProjectId::new(1);
    let mut editor = controller(project_id);
    let asset = ContentDigest::sha256(b"asset bytes");
    let source = ContentDigest::sha256(b"distinct playable source bytes");
    let tagged = asset.to_string();
    let upper = format!("sha256:{}", tagged["sha256:".len()..].to_ascii_uppercase());
    apply(&mut editor, ProjectOp::RegisterAsset { digest: upper });
    let asset_id = *editor.live().assets.keys().next().unwrap();
    apply(
        &mut editor,
        ProjectOp::RegisterSource {
            asset_id,
            content_digest: source.to_string(),
        },
    );
    let source_id = *editor.live().sources.keys().next().unwrap();
    apply(
        &mut editor,
        ProjectOp::SetSourceState {
            source_id,
            state: SourceState::Verified,
        },
    );
    apply(&mut editor, ProjectOp::RegisterAsset { digest: tagged });
    let weak = "1234567890abcdef";
    apply(
        &mut editor,
        ProjectOp::RegisterAsset {
            digest: weak.into(),
        },
    );
    let observed = store
        .observe_project_raw_asset_roots(tree.path(), project_id, &editor)
        .unwrap();
    assert!(observed.saved.is_none());
    assert_eq!(observed.sha256.len(), 2);
    assert_eq!(
        observed.sha256[&asset],
        BTreeSet::from([Root::Live, Root::History])
    );
    assert_eq!(
        observed.sha256[&source],
        BTreeSet::from([Root::Live, Root::History])
    );
    assert_eq!(
        observed.other_identities[weak],
        BTreeSet::from([Root::Live])
    );

    apply(
        &mut editor,
        ProjectOp::RegisterAsset {
            digest: "sha256:bad".into(),
        },
    );
    assert!(matches!(
        store.observe_project_raw_asset_roots(tree.path(), project_id, &editor),
        Err(RawAssetRootError::InvalidSha256)
    ));
    assert!(store.head().unwrap().is_none());
}

// A fixture operation through the production Controller, to exercise a
// history-only digest without exposing a new product editing operation.
struct ReplaceAssetDigest(AssetId, String);

impl Operation for ReplaceAssetDigest {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        if project.assets.contains_key(&self.0) {
            Ok(())
        } else {
            Err(Error::NotFound("fixture asset".into()))
        }
    }

    fn apply(&self, project: &mut Project, _ids: &mut dyn IdGenerator) -> Result<(), Error> {
        let asset = project
            .assets
            .get_mut(&self.0)
            .ok_or_else(|| Error::NotFound("fixture asset".into()))?;
        asset.digest.clone_from(&self.1);
        Ok(())
    }
}

#[test]
fn undo_only_root_is_seen_without_invoking_undo() {
    let tree = TempTree::new("raw-roots-undo");
    let store = DirectoryBundleStore::create(tree.path()).unwrap();
    let project_id = ProjectId::new(1);
    let mut editor = controller(project_id);
    let old = ContentDigest::sha256(b"old");
    let new = ContentDigest::sha256(b"new");
    apply(
        &mut editor,
        ProjectOp::RegisterAsset {
            digest: old.to_string(),
        },
    );
    let id = *editor.live().assets.keys().next().unwrap();
    editor
        .apply(Command {
            expected_revision: editor.live_revision(),
            op: ReplaceAssetDigest(id, new.to_string()),
        })
        .unwrap();
    let revision = editor.live_revision();
    let observed = store
        .observe_project_raw_asset_roots(tree.path(), project_id, &editor)
        .unwrap();
    assert_eq!(observed.sha256[&old], BTreeSet::from([Root::History]));
    assert_eq!(observed.sha256[&new], BTreeSet::from([Root::Live]));
    assert_eq!(editor.live_revision(), revision);
    assert_eq!(editor.live().assets[&id].digest, new.to_string());
    assert!(!editor.redo().unwrap());
    assert!(editor.undo().unwrap());
    assert_eq!(editor.live().assets[&id].digest, old.to_string());
}

#[test]
fn refuses_foreign_bundle_or_body_and_unreadable_or_stale_saved_head() {
    let tree = TempTree::new("raw-roots-deny");
    let bundle = tree.join("bundle");
    let another = tree.mkdir("different");
    let mut store = DirectoryBundleStore::create(&bundle).unwrap();
    let project_id = ProjectId::new(1);
    let mut editor = controller(project_id);
    let saved = editor.save(&mut store).unwrap();

    assert!(matches!(
        store.observe_project_raw_asset_roots(&another, project_id, &editor),
        Err(RawAssetRootError::ForeignBundle)
    ));
    assert!(matches!(
        store.observe_project_raw_asset_roots(&bundle, ProjectId::new(2), &editor),
        Err(RawAssetRootError::ForeignProject)
    ));
    let new_owner = controller(project_id);
    assert!(matches!(
        store.observe_project_raw_asset_roots(&bundle, project_id, &new_owner),
        Err(RawAssetRootError::SavedBasisMismatch)
    ));

    let snapshot = bundle.join("snapshots").join(&saved.head);
    let original = fs::read(&snapshot).unwrap();
    fs::write(&snapshot, b"not an envelope").unwrap();
    assert!(matches!(
        store.observe_project_raw_asset_roots(&bundle, project_id, &editor),
        Err(RawAssetRootError::Snapshot(_))
    ));
    assert_eq!(fs::read(&snapshot).unwrap().as_slice(), b"not an envelope");

    let mut wrong_body: SnapshotEnvelope = serde_json::from_slice(&original).unwrap();
    wrong_body.project.project_id = ProjectId::new(2);
    fs::write(&snapshot, serde_json::to_vec(&wrong_body).unwrap()).unwrap();
    assert!(matches!(
        store.observe_project_raw_asset_roots(&bundle, project_id, &editor),
        Err(RawAssetRootError::ForeignProject)
    ));

    let mut wrong_revision: SnapshotEnvelope = serde_json::from_slice(&original).unwrap();
    wrong_revision.revision.0 += 1;
    fs::write(&snapshot, serde_json::to_vec(&wrong_revision).unwrap()).unwrap();
    assert!(matches!(
        store.observe_project_raw_asset_roots(&bundle, project_id, &editor),
        Err(RawAssetRootError::SavedBasisMismatch)
    ));
    fs::write(&snapshot, &original).unwrap();
    let head = bundle.join("HEAD");
    fs::remove_file(&head).unwrap();
    assert!(matches!(
        store.observe_project_raw_asset_roots(&bundle, project_id, &editor),
        Err(RawAssetRootError::SavedBasisMismatch)
    ));
    assert!(!head.exists());
    assert_eq!(editor.saved(), Some(&saved));
    assert_eq!(fs::read(&snapshot).unwrap(), original);
    assert!(!bundle.join("HEAD.lock").exists());
}

#[cfg(unix)]
#[test]
fn dangling_head_is_not_an_empty_unsaved_store() {
    let tree = TempTree::new("raw-roots-head-link");
    let store = DirectoryBundleStore::create(tree.path()).unwrap();
    let project_id = ProjectId::new(1);
    let editor = controller(project_id);
    let head = tree.join("HEAD");
    std::os::unix::fs::symlink(tree.join("nonexistent"), &head).unwrap();
    assert!(matches!(
        store.observe_project_raw_asset_roots(tree.path(), project_id, &editor),
        Err(RawAssetRootError::NonRegularEntry("HEAD"))
    ));
    assert!(
        fs::symlink_metadata(&head)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

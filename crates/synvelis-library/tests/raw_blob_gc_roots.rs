//! Acceptance regression tests for explicit raw-blob orphan collection
//! (synvelis#1148). These tests use real bundle snapshots, real import
//! manifests, and independently read the bytes under the SHA-256 names.

mod common;

use std::fs;

use sha2::Digest as _;
use synvelis_library::{
    AssetProvider, BlobRetainReason, ContentDigest, DigestAlgorithm, ImportError, ImportIntent,
    ImportStore, LocalBlobDir, LocalFolderProvider, PublishDurability, StagedBlobPublisher,
    gc_orphans_scoped, import_verified,
};
use synvelis_project::{
    Command, CounterIdGenerator, DirectoryBundleStore, Error, IdGenerator, ImportId, Operation,
    Project, ProjectController, ProjectId, ProjectOp,
};

use common::{TempTree, aref, cx, pid};

fn sha256_of(bytes: &[u8]) -> ContentDigest {
    ContentDigest::new(DigestAlgorithm::Sha256, &sha2::Sha256::digest(bytes))
}

fn controller(project_id: ProjectId) -> ProjectController {
    ProjectController::new(
        Project::new(project_id, "gc roots"),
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

fn bundle_fixture(tag: &str) -> (TempTree, std::path::PathBuf, DirectoryBundleStore, ImportStore) {
    let tree = TempTree::new(tag);
    let bundle = tree.join("bundle");
    let snapshots = DirectoryBundleStore::create(&bundle).unwrap();
    let imports = ImportStore::new(bundle.join("staging"), bundle.join("media"));
    (tree, bundle, snapshots, imports)
}

fn publish_blob(imports: &ImportStore, bytes: &[u8]) -> ContentDigest {
    let digest = sha256_of(bytes);
    StagedBlobPublisher
        .publish_verified_buffer(
            bytes,
            &digest,
            &imports.blob_path(&digest),
            PublishDurability::FileSync,
            &cx(),
        )
        .unwrap();
    digest
}

fn import_file(
    provider: &LocalFolderProvider,
    imports: &ImportStore,
    blobs: &LocalBlobDir,
    editor: &mut ProjectController,
    import_id: ImportId,
    locator: &str,
) -> synvelis_library::ImportOutcome {
    let pin = provider.pin(&aref(pid(1), locator), &cx()).unwrap();
    import_verified(
        provider,
        &ImportIntent {
            import_id,
            expected_project_revision: editor.live_revision(),
            source: pin,
            target: None,
        },
        imports,
        blobs,
        &StagedBlobPublisher,
        editor,
        &cx(),
    )
    .unwrap()
}

fn assert_job_state(error: ImportError, needle: &str) {
    match error {
        ImportError::JobState { detail } => assert!(
            detail.contains(needle),
            "expected `{needle}` in refusal detail `{detail}`"
        ),
        other => panic!("expected job-state refusal, got {other}"),
    }
}

#[test]
fn gc_keeps_actual_saved_head_and_history_after_import_manifest_prune() {
    let (tree, bundle, mut snapshots, imports) = bundle_fixture("gc-saved-history");
    let blobs = LocalBlobDir::new(imports.blob_dir());
    tree.write("provider/a.bin", b"imported A bytes");
    let provider = LocalFolderProvider::new(pid(1), tree.join("provider")).unwrap();
    let project_id = ProjectId::new(1);
    let mut editor = controller(project_id);
    let import_id = ImportId::new(501);
    let imported = import_file(
        &provider,
        &imports,
        &blobs,
        &mut editor,
        import_id,
        "a.bin",
    );
    let imported_bytes = b"imported A bytes";
    let imported_path = imports.blob_path(&imported.content_digest);
    let orphan = publish_blob(&imports, b"true orphan B bytes");
    let orphan_path = imports.blob_path(&orphan);
    let foreign = imports.blob_dir().join("sha256").join("foreign-note.txt");
    fs::write(&foreign, b"not a sha256 object").unwrap();
    let saved = editor.save(&mut snapshots).unwrap();
    let head_bytes = fs::read(bundle.join("HEAD")).unwrap();
    let live_revision = editor.live_revision();

    let first = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut editor).unwrap();

    assert_eq!(first.deleted_blobs, vec![orphan.to_string()]);
    assert!(!orphan_path.exists());
    assert_eq!(first.deleted_staging, vec![import_id]);
    assert!(!imports.staging_dir(import_id).exists());
    assert!(first.retained_blobs.iter().any(|(identity, reason)| {
        *identity == imported.content_digest.to_string()
            && *reason == BlobRetainReason::ReferencedByProject
    }));
    assert_eq!(fs::read(&imported_path).unwrap().as_slice(), imported_bytes);
    assert_eq!(fs::read(&foreign).unwrap(), b"not a sha256 object");
    assert_eq!(editor.live_revision(), live_revision);
    assert_eq!(editor.saved(), Some(&saved));
    assert_eq!(fs::read(bundle.join("HEAD")).unwrap(), head_bytes);

    assert!(editor.undo().unwrap());
    assert!(editor.live().assets.is_empty());
    let revision_before_gc = editor.live_revision();
    let second = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut editor).unwrap();
    assert!(second.deleted_blobs.is_empty());
    assert!(second.deleted_staging.is_empty());
    assert!(second.retained_blobs.iter().any(|(identity, reason)| {
        *identity == imported.content_digest.to_string()
            && *reason == BlobRetainReason::ReferencedByHistory
    }));
    assert_eq!(editor.live_revision(), revision_before_gc);
    assert_eq!(fs::read(&imported_path).unwrap().as_slice(), imported_bytes);

    let mut reopened = controller(project_id);
    reopened.load(&snapshots).unwrap();
    assert_eq!(reopened.saved(), Some(&saved));
    assert_eq!(
        reopened.live().assets[&imported.commit.asset_id].digest,
        imported.content_digest.to_string()
    );
    assert_eq!(fs::read(&imported_path).unwrap().as_slice(), imported_bytes);
    assert!(editor.redo().unwrap());
    assert_eq!(fs::read(&imported_path).unwrap().as_slice(), imported_bytes);

    assert!(editor.undo().unwrap());
    apply(
        &mut editor,
        ProjectOp::SetProjectName {
            name: "discard redo".into(),
        },
    );
    assert!(!editor.redo().unwrap());
    let third = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut editor).unwrap();
    assert!(third.deleted_blobs.is_empty());
    assert!(third.retained_blobs.iter().any(|(identity, reason)| {
        *identity == imported.content_digest.to_string()
            && *reason == BlobRetainReason::ReferencedBySaved
    }));
    let mut reopened_again = controller(project_id);
    reopened_again.load(&snapshots).unwrap();
    assert_eq!(
        reopened_again.live().sources[&imported.commit.source_id].content_digest,
        imported.content_digest.to_string()
    );
    assert_eq!(fs::read(&imported_path).unwrap().as_slice(), imported_bytes);
    assert_eq!(fs::read(bundle.join("HEAD")).unwrap(), head_bytes);
}

struct ReplaceAssetDigest(synvelis_project::AssetId, String);

impl Operation for ReplaceAssetDigest {
    fn validate(&self, project: &Project) -> Result<(), Error> {
        if project.assets.contains_key(&self.0) {
            Ok(())
        } else {
            Err(Error::NotFound("fixture asset".into()))
        }
    }

    fn apply(&self, project: &mut Project, _ids: &mut dyn IdGenerator) -> Result<(), Error> {
        project
            .assets
            .get_mut(&self.0)
            .ok_or_else(|| Error::NotFound("fixture asset".into()))?
            .digest
            .clone_from(&self.1);
        Ok(())
    }
}

#[test]
fn gc_keeps_undo_only_and_shared_manifest_roots() {
    let (_tree, bundle, mut snapshots, imports) = bundle_fixture("gc-undo-manifest");
    let project_id = ProjectId::new(1);
    let mut editor = controller(project_id);
    let old = publish_blob(&imports, b"old undo-only bytes");
    let new = publish_blob(&imports, b"new live bytes");
    let orphan = publish_blob(&imports, b"orphan after closed roots");
    apply(
        &mut editor,
        ProjectOp::RegisterAsset {
            digest: old.to_string(),
        },
    );
    let asset_id = *editor.live().assets.keys().next().unwrap();
    editor
        .apply(Command {
            expected_revision: editor.live_revision(),
            op: ReplaceAssetDigest(asset_id, new.to_string()),
        })
        .unwrap();

    let first = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut editor).unwrap();
    assert_eq!(first.deleted_blobs, vec![orphan.to_string()]);
    assert!(first.retained_blobs.iter().any(|(identity, reason)| {
        *identity == old.to_string() && *reason == BlobRetainReason::ReferencedByHistory
    }));
    assert!(first.retained_blobs.iter().any(|(identity, reason)| {
        *identity == new.to_string() && *reason == BlobRetainReason::ReferencedByProject
    }));

    editor.save(&mut snapshots).unwrap();
    editor.load(&snapshots).unwrap();
    assert!(editor.history_states().all(|state| state.assets.is_empty()));
    let second = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut editor).unwrap();
    assert_eq!(second.deleted_blobs, vec![old.to_string()]);
    assert!(second.retained_blobs.iter().any(|(identity, reason)| {
        *identity == new.to_string() && *reason == BlobRetainReason::ReferencedByProject
    }));

    // A real committed import whose in-memory project owner is dropped is
    // still protected by its surviving manifest. Another owner with no
    // project reference may collect only after that final root is gone.
    let (tree, bundle, snapshots, imports) = bundle_fixture("gc-manifest-shared");
    let blobs = LocalBlobDir::new(imports.blob_dir());
    tree.write("provider/shared.bin", b"shared manifest bytes");
    let provider = LocalFolderProvider::new(pid(1), tree.join("provider")).unwrap();
    let mut owner = controller(ProjectId::new(1));
    let first_import = import_file(
        &provider,
        &imports,
        &blobs,
        &mut owner,
        ImportId::new(910),
        "shared.bin",
    );
    let second_import = import_file(
        &provider,
        &imports,
        &blobs,
        &mut owner,
        ImportId::new(911),
        "shared.bin",
    );
    assert_eq!(first_import.content_digest, second_import.content_digest);
    let shared = first_import.content_digest.clone();
    let shared_path = imports.blob_path(&shared);
    drop(owner);

    let mut empty_owner = controller(ProjectId::new(1));
    let protected = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut empty_owner).unwrap();
    assert!(protected.deleted_blobs.is_empty());
    assert!(protected.retained_blobs.iter().any(|(identity, reason)| {
        *identity == shared.to_string() && *reason == BlobRetainReason::ActiveImport
    }));
    assert!(shared_path.exists());

    fs::remove_dir_all(imports.staging_dir(ImportId::new(910))).unwrap();
    let still_shared = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut empty_owner).unwrap();
    assert!(still_shared.deleted_blobs.is_empty());
    assert!(shared_path.exists());
    fs::remove_dir_all(imports.staging_dir(ImportId::new(911))).unwrap();
    let final_sweep = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut empty_owner).unwrap();
    assert_eq!(final_sweep.deleted_blobs, vec![shared.to_string()]);
    assert!(!shared_path.exists());
}

#[test]
fn gc_refuses_incomplete_foreign_or_unowned_roots_without_mutation() {
    let (_tree, bundle, snapshots, imports) = bundle_fixture("gc-refuse-foreign-store");
    let orphan = publish_blob(&imports, b"foreign-store orphan");
    let orphan_path = imports.blob_path(&orphan);
    let outside = ImportStore::new(
        std::env::temp_dir().join(format!("synvelis-gc-outside-staging-{}", std::process::id())),
        std::env::temp_dir().join(format!("synvelis-gc-outside-media-{}", std::process::id())),
    );
    let mut editor = controller(ProjectId::new(1));
    let error = gc_orphans_scoped(&outside, &bundle, &snapshots, &mut editor).unwrap_err();
    assert_job_state(error, "outside the selected bundle");
    assert_eq!(fs::read(&orphan_path).unwrap(), b"foreign-store orphan");

    let collected = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut editor).unwrap();
    assert_eq!(collected.deleted_blobs, vec![orphan.to_string()]);

    let (_tree, bundle, mut snapshots, imports) = bundle_fixture("gc-refuse-corrupt-manifest");
    let blobs = LocalBlobDir::new(imports.blob_dir());
    let tree = TempTree::new("gc-refuse-corrupt-provider");
    tree.write("provider/a.bin", b"corrupt manifest bytes");
    let provider = LocalFolderProvider::new(pid(1), tree.join("provider")).unwrap();
    let mut editor = controller(ProjectId::new(1));
    let imported = import_file(
        &provider,
        &imports,
        &blobs,
        &mut editor,
        ImportId::new(930),
        "a.bin",
    );
    let manifest = imports
        .staging_dir(ImportId::new(930))
        .join("import-manifest.json");
    fs::write(&manifest, b"not json").unwrap();
    let orphan = publish_blob(&imports, b"must survive corrupt roots");
    let error = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut editor).unwrap_err();
    assert_job_state(error, "import manifest");
    assert!(imports.blob_path(&imported.content_digest).exists());
    assert!(imports.blob_path(&orphan).exists());
    assert_eq!(fs::read(&manifest).unwrap(), b"not json");

    editor.save(&mut snapshots).unwrap();
    let lock = bundle.join("HEAD.lock");
    fs::write(&lock, "held by another writer").unwrap();
    let error = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut editor).unwrap_err();
    assert_job_state(error, "writer lease");
    assert!(imports.blob_path(&imported.content_digest).exists());
    assert!(imports.blob_path(&orphan).exists());
    fs::remove_file(&lock).unwrap();

    let mut foreign_editor = controller(ProjectId::new(2));
    let error = gc_orphans_scoped(&imports, &bundle, &snapshots, &mut foreign_editor).unwrap_err();
    assert_job_state(error, "project");
    assert!(imports.blob_path(&imported.content_digest).exists());
    assert!(imports.blob_path(&orphan).exists());
}

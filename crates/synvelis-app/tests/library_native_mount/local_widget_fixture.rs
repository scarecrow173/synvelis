//! Shared actual `LocalFolder` and saved-Project oracle for widget tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ruviform_ui::BackendReport;
use synvelis_library::{
    AssetProvider, LocalFolderProvider, PrincipalId, ProviderDescriptor, ProviderId,
    ProviderRegistry,
};
use synvelis_project::{DirectoryBundleStore, Project, ProjectStore, SnapshotEnvelope};
use synvelis_workspace::{LibraryBackend, LibraryJobTerminal, LibraryJobWire};

// One two-sample synthetic PCM16 signal; no musical content.
pub(crate) const SELECTED: &[u8] = b"RIFF\x28\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\xbb\x00\x00\x00\x77\x01\x00\x02\x00\x10\x00data\x04\x00\x00\x00\x00\x10\x00\xf0";

pub(crate) struct Fixture {
    root: PathBuf,
    pub(crate) library: PathBuf,
    pub(crate) project: PathBuf,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        Self::with_other(true)
    }

    #[cfg(all(windows, feature = "real-os-scenario"))]
    pub(crate) fn single() -> Self {
        Self::with_other(false)
    }

    fn with_other(other: bool) -> Self {
        let root = synvelis_test_support::test_tmp_dir().join(format!(
            "sv1821-mounted-import-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let library = root.join("library");
        let project = root.join("project");
        fs::create_dir_all(&library).unwrap();
        fs::create_dir(&project).unwrap();
        fs::write(library.join("selected.wav"), SELECTED).unwrap();
        if other {
            fs::write(library.join("other.wav"), b"other local fixture").unwrap();
        }
        Self {
            root,
            library,
            project,
        }
    }

    pub(crate) fn app(&self) -> synvelis_app::SynvelisApp {
        self.configure(synvelis_app::SynvelisApp::new_with_local_bundle_imports(
            BackendReport::available("gpui", "local-import-fixture".to_owned()),
        ))
    }

    pub(crate) fn app_with_publisher(
        &self,
        publisher: Arc<dyn synvelis_library::BlobPublisher>,
    ) -> synvelis_app::SynvelisApp {
        // This explicit test port uses the real local provider, selected
        // bundle, and normal importer; only publication timing is gated.
        let mut app = self.configure(synvelis_app::SynvelisApp::new(BackendReport::available(
            "gpui",
            "local-import-gated-fixture".to_owned(),
        )));
        let store = synvelis_library::ImportStore::new(
            self.project.join("staging"),
            self.project.join("media"),
        );
        let blobs = Arc::new(synvelis_library::LocalBlobDir::new(store.blob_dir()));
        app.set_library_import(synvelis_app::LibraryImportServices {
            store,
            blobs,
            publisher,
        });
        app
    }

    fn configure(&self, mut app: synvelis_app::SynvelisApp) -> synvelis_app::SynvelisApp {
        let provider = LocalFolderProvider::new(ProviderId::new(1), &self.library).unwrap();
        let mut registry = ProviderRegistry::new();
        registry
            .register(
                ProviderDescriptor {
                    id: ProviderId::new(1),
                    kind: provider.kind(),
                    display_name: "local fixture".into(),
                },
                Arc::new(provider),
            )
            .unwrap();
        app.set_library_backend(LibraryBackend {
            registry: Arc::new(registry),
            principal: PrincipalId::new("test").unwrap(),
            cache: None,
        });
        app.project_new(self.project.to_str().unwrap(), Some("Mounted import"))
            .unwrap();
        app
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(crate) fn imported_project(project: &Project, job: &LibraryJobWire, digest: &str) {
    let Some(LibraryJobTerminal::CommittedLive {
        import_id,
        asset_id,
        source_id,
        clip_id,
        content_digest,
        byte_len,
        ..
    }) = &job.terminal
    else {
        panic!("actual committed terminal required");
    };
    assert_eq!(project.assets.len(), 1);
    assert_eq!(project.sources.len(), 1);
    assert_eq!(project.applied_imports.len(), 1);
    assert_eq!(content_digest, digest);
    assert_eq!(*byte_len, SELECTED.len() as u64);
    assert!(clip_id.is_none(), "ordinary Import is still byte-only");
    let (id, applied) = project.applied_imports.iter().next().unwrap();
    assert_eq!(id.to_tagged(), import_id.as_str());
    assert_eq!(applied.content_hash, format!("sha256:{digest}"));
    assert_eq!(applied.asset_id.to_tagged(), asset_id.as_str());
    assert_eq!(applied.source_id.to_tagged(), source_id.as_str());
    let asset = &project.assets[&applied.asset_id];
    let source = &project.sources[&applied.source_id];
    assert_eq!(asset.digest, format!("sha256:{digest}"));
    assert_eq!(source.asset_id, applied.asset_id);
    assert_eq!(source.content_digest, asset.digest);
}

pub(crate) fn assert_saved(
    path: &Path,
    job: &LibraryJobWire,
    expected_revision: u64,
    digest: &str,
) {
    let store = DirectoryBundleStore::open_existing(path).unwrap();
    let head = store.head().unwrap().unwrap();
    let snapshot: SnapshotEnvelope =
        serde_json::from_slice(&store.read_snapshot(&head).unwrap()).unwrap();
    assert_eq!(snapshot.revision.0, expected_revision);
    imported_project(&snapshot.project, job, digest);
    assert_eq!(
        fs::read(path.join("media/blobs/sha256").join(digest)).unwrap(),
        SELECTED
    );
}

//! Actual GPUI simulated widget path through the product Shell, local
//! provider, verified importer, shared mounted jobs and saved bundle.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ruviform_ui::BackendReport;
use sha2::{Digest as _, Sha256};
use synvelis_app::{main_view_id, main_view_targets, mount_main_view};
use synvelis_library::{
    AssetProvider, LocalFolderProvider, PrincipalId, ProviderDescriptor, ProviderId,
    ProviderRegistry,
};
use synvelis_project::{DirectoryBundleStore, Project, ProjectStore, SnapshotEnvelope};
use synvelis_workspace::{
    LibraryBackend, LibraryJobKind, LibraryJobState, LibraryJobTerminal, LibraryJobWire,
};

use super::{
    DrawnPlan, Duration, GpuiGuiTest, MountSpec, MultiProduct, NativeShell, PROVIDER_TAG,
    PendingMount, Rc, RefCell, ViewMountPin, ViewSpec, WindowDriver, WindowId, WindowSpec,
    instance_of, library_label, mount_library_view, open_view, proj, settle_multi,
};

// One two-sample synthetic PCM16 signal; no musical content.
const SELECTED: &[u8] = b"RIFF\x28\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\xbb\x00\x00\x00\x77\x01\x00\x02\x00\x10\x00data\x04\x00\x00\x00\x00\x10\x00\xf0";

struct Fixture {
    root: PathBuf,
    library: PathBuf,
    project: PathBuf,
}

impl Fixture {
    fn new() -> Self {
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
        fs::write(library.join("other.wav"), b"other local fixture").unwrap();
        Self {
            root,
            library,
            project,
        }
    }

    fn app(&self) -> synvelis_app::SynvelisApp {
        let mut app = synvelis_app::SynvelisApp::new_with_local_bundle_imports(
            BackendReport::available("gpui", "local-import-fixture".to_owned()),
        );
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

fn table(gui: &GpuiGuiTest, window: WindowId, key: &str) -> Vec<Vec<Option<String>>> {
    let drawn = gui
        .observer()
        .drawn(window)
        .expect("actual mounted GPUI draw");
    let plan = &drawn
        .components
        .iter()
        .find(|component| component.key.0 == key)
        .unwrap_or_else(|| panic!("missing mounted table {key}"))
        .plan;
    let DrawnPlan::Table { rows, .. } = plan else {
        panic!("expected drawn table {key}");
    };
    rows.clone()
}

struct Mounted {
    gui: GpuiGuiTest,
    product: Rc<RefCell<MultiProduct>>,
    main: WindowId,
    first: WindowId,
    first_view: String,
    ledger: Arc<std::sync::Mutex<synvelis_workspace::LibraryJobLedger>>,
}

impl Mounted {
    fn new(mut app: synvelis_app::SynvelisApp) -> Self {
        let first_view = open_view(&mut app);
        let instance = instance_of(&first_view);
        let spec: ViewSpec =
            serde_json::from_value(proj(&mut app, &first_view)["spec"].clone()).unwrap();
        let state = app.main_screen_cell();
        let vcs = app.vcs_screen_cell();
        let automation = app.automation_screen_cell();
        let epochs = app.attach_epoch_allocator();
        let main_host = mount_main_view(&epochs, &state.borrow()).unwrap();
        let library_host = mount_library_view(&epochs, instance, spec.clone()).unwrap();
        let (epoch, generation) = (library_host.attach_epoch(), library_host.generation());
        let ledger = app.workspace().library().jobs();
        let mut gui = GpuiGuiTest::new();
        let main = gui
            .observer_mut()
            .driver_mut()
            .create_mounted_window(&WindowSpec::default(), main_host)
            .unwrap();
        let first = gui
            .observer_mut()
            .driver_mut()
            .create_mounted_window(&WindowSpec::default(), library_host)
            .unwrap();
        let mounts = Rc::new(RefCell::new(vec![
            PendingMount {
                window: main,
                view_id: main_view_id(),
                targets: main_view_targets(),
                spec_kind: MountSpec::Main,
                attached: false,
            },
            PendingMount {
                window: first,
                view_id: first_view.clone(),
                targets: Vec::new(),
                spec_kind: MountSpec::Library(instance, Box::new(spec)),
                attached: false,
            },
        ]));
        let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
        shell.install_gpui_library_delivery(
            gui.observer().driver().clone(),
            [ViewMountPin::new(first, instance, epoch, generation)],
        );
        shell.install_runtime_mounts(Rc::clone(&mounts), state, vcs, automation);
        let product = Rc::new(RefCell::new(MultiProduct { shell, mounts }));
        settle_multi(&mut gui, &product);
        assert!(product.borrow().mounts.borrow().iter().all(|m| m.attached));
        Self {
            gui,
            product,
            main,
            first,
            first_view,
            ledger,
        }
    }

    fn invoke(&mut self, window: WindowId, key: &str) {
        self.gui
            .observer()
            .try_invoke(window, &key.into())
            .unwrap_or_else(|e| panic!("actual mounted button {key}: {e}"));
        settle_multi(&mut self.gui, &self.product);
    }

    fn second(&mut self) -> WindowId {
        self.invoke(self.first, "library.window.open");
        let mounts = self.product.borrow().mounts.clone();
        let mounts = mounts.borrow();
        assert_eq!(mounts.len(), 3);
        let second = mounts
            .iter()
            .find(|m| m.window != self.first && m.window != self.main)
            .expect("second actual Library host");
        assert!(second.attached);
        assert_ne!(second.view_id, self.first_view);
        assert_eq!(
            self.product.borrow().shell.view_window(&second.view_id),
            Some(second.window)
        );
        second.window
    }

    fn browse_select(&mut self, window: WindowId, name: &str) {
        self.invoke(window, &format!("library.provider.{PROVIDER_TAG}"));
        self.invoke(window, "library.browse.refresh");
        let rows = table(&self.gui, window, "library.entries");
        let row = rows
            .iter()
            .position(|cells| cells.first().and_then(Option::as_deref) == Some(name))
            .expect("selected path is drawn by the actual table");
        self.gui
            .observer()
            .try_select_row(window, &"library.entries".into(), row)
            .unwrap();
        settle_multi(&mut self.gui, &self.product);
        assert_eq!(
            library_label(&self.gui, window, "library.detail.selected"),
            format!("selected: {name}")
        );
    }

    fn committed(&mut self, second: WindowId, after_epoch: u64) -> LibraryJobWire {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            settle_multi(&mut self.gui, &self.product);
            let jobs = self.ledger.lock().unwrap().snapshot();
            assert!(jobs.len() <= 1, "one import identity must own one job");
            if let Some(job) = jobs
                .into_iter()
                .next()
                .filter(|job| job.state == LibraryJobState::Done && job.epoch > after_epoch)
            {
                assert!(
                    matches!(
                        job.terminal.as_ref(),
                        Some(LibraryJobTerminal::CommittedLive { .. })
                    ),
                    "unexpected actual import terminal: {:?}",
                    job.terminal
                );
                let first_rows = table(&self.gui, self.first, "library.jobs.table");
                let second_rows = table(&self.gui, second, "library.jobs.table");
                if first_rows == second_rows
                    && first_rows.len() == 1
                    && first_rows[0][0].as_deref() == Some(job.job_key.as_str())
                    && first_rows[0][3].as_deref() == Some("done")
                    && first_rows[0][6]
                        .as_deref()
                        .is_some_and(|v| v.starts_with("committed-live "))
                {
                    return job;
                }
            }
            assert!(
                Instant::now() < deadline,
                "mounted jobs did not reach the same actual terminal"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn imported_project(project: &Project, job: &LibraryJobWire, digest: &str) {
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

fn assert_saved(path: &Path, job: &LibraryJobWire, expected_revision: u64, digest: &str) {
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

#[test]
fn gpui_local_import_from_widgets_shares_one_job_and_saved_blob_between_windows() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let before = app.workspace().session().revision().0;
    let initial_head = fs::read(fixture.project.join("HEAD")).unwrap();
    let digest = format!("{:x}", Sha256::digest(SELECTED));
    let mut mounted = Mounted::new(app);
    let first = mounted.first;
    let main = mounted.main;
    let second = mounted.second();
    mounted.browse_select(first, "selected.wav");
    mounted.browse_select(second, "other.wav");
    mounted.invoke(first, "library.detail.pin.button");
    assert!(
        library_label(&mounted.gui, first, "library.detail.pin")
            .starts_with("pin: conditional-strong ")
    );
    assert_eq!(
        library_label(&mounted.gui, second, "library.detail.pin"),
        "pin: idle"
    );
    assert_eq!(
        fs::read(fixture.project.join("HEAD")).unwrap(),
        initial_head
    );

    mounted.invoke(first, "library.import.submit");
    let first_job = mounted.committed(second, 0);
    assert_eq!(first_job.kind, LibraryJobKind::ImportSubmit);
    assert_eq!(first_job.view, instance_of(&mounted.first_view).to_string());
    assert!(matches!(
        first_job.terminal.as_ref(),
        Some(LibraryJobTerminal::CommittedLive { revision, reused: false, .. })
            if *revision == before + 1
    ));
    assert_eq!(
        fs::read(fixture.project.join("HEAD")).unwrap(),
        initial_head
    );
    assert_eq!(
        library_label(&mounted.gui, second, "library.detail.selected"),
        "selected: other.wav"
    );
    assert_eq!(
        library_label(&mounted.gui, second, "library.import.state"),
        "import: idle"
    );

    mounted.invoke(first, "library.import.submit");
    let replay = mounted.committed(second, first_job.epoch);
    assert_eq!(first_job.job_key, replay.job_key);
    assert!(matches!(
        replay.terminal.as_ref(),
        Some(LibraryJobTerminal::CommittedLive { revision, reused: true, .. })
            if *revision == before + 1
    ));

    mounted.invoke(main, "project.save");
    assert_ne!(
        fs::read(fixture.project.join("HEAD")).unwrap(),
        initial_head
    );
    assert_saved(&fixture.project, &first_job, before + 1, &digest);
    drop(mounted);

    fs::remove_dir_all(&fixture.library).unwrap();
    let mut reopened = synvelis_app::SynvelisApp::new_with_local_bundle_imports(
        BackendReport::available("gpui", "fresh-local-import".to_owned()),
    );
    reopened
        .project_open(fixture.project.to_str().unwrap())
        .unwrap();
    assert_eq!(reopened.workspace().session().revision().0, before + 1);
    imported_project(
        reopened.workspace().session().project(),
        &first_job,
        &digest,
    );
    assert_saved(&fixture.project, &first_job, before + 1, &digest);
}

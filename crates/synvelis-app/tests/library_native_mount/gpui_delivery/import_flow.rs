//! Actual GPUI simulated widget path through the product Shell, local
//! provider, verified importer, shared mounted jobs and saved bundle.

use std::fs;
use std::sync::Arc;
use std::time::Instant;

use ruviform_ui::BackendReport;
use sha2::{Digest as _, Sha256};
use synvelis_app::{main_view_id, main_view_targets, mount_main_view};
use synvelis_workspace::{LibraryJobKind, LibraryJobState, LibraryJobTerminal, LibraryJobWire};

use crate::local_widget_fixture::{Fixture, SELECTED, assert_saved, imported_project};

use super::{
    DrawnPlan, Duration, GpuiGuiTest, MountSpec, MultiProduct, NativeShell, PROVIDER_TAG,
    PendingMount, Rc, RefCell, ViewMountPin, ViewSpec, WindowDriver, WindowId, WindowSpec,
    instance_of, library_label, mount_library_view, open_view, proj, select_page, settle_multi,
};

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
        self.page(window, 1);
        assert_eq!(
            library_label(&self.gui, window, "library.detail.selected"),
            format!("selected: {name}")
        );
    }

    fn page(&mut self, window: WindowId, index: usize) {
        select_page(&mut self.gui, &self.product, window, index);
    }

    fn committed(&mut self, second: WindowId, after_epoch: u64) -> LibraryJobWire {
        self.page(self.first, 2);
        self.page(second, 2);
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
                    let first = library_label(&self.gui, self.first, "library.jobs.summary");
                    let sibling = library_label(&self.gui, second, "library.jobs.summary");
                    assert_eq!(first, sibling);
                    assert!(first.contains("committed-live"));
                    assert!(first.contains("Save is separate"));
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
    mounted.page(second, 1);
    assert_eq!(
        library_label(&mounted.gui, second, "library.detail.selected"),
        "selected: other.wav"
    );
    assert_eq!(
        library_label(&mounted.gui, second, "library.import.state"),
        "import: idle"
    );

    mounted.page(first, 1);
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

struct ReleaseOnDrop(Arc<crate::common::library::Gate>);
impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        self.0.open();
    }
}

impl Mounted {
    fn wait_job(&mut self, window: WindowId, terminal: bool) -> LibraryJobWire {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            settle_multi(&mut self.gui, &self.product);
            let jobs = self.ledger.lock().unwrap().snapshot();
            if let Some(job) = jobs.into_iter().next() {
                let done = job.state == LibraryJobState::Done;
                let rows = table(&self.gui, window, "library.jobs.table");
                if done == terminal && rows.first().is_some_and(|row| {
                    row[0].as_deref() == Some(job.job_key.as_str())
                        && if terminal {
                            row[6].as_deref() == Some("cancelled resumable=true")
                        } else {
                            row[4].as_deref() == Some("materializing")
                        }
                }) {
                    return job;
                }
            }
            assert!(Instant::now() < deadline, "actual mounted job progress not acknowledged");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn gpui_jobs_tab_shares_visible_cancel_and_owner_retry() {
    use crate::common::library::{Gate, GatePublisher};
    let gate = Gate::new();
    let release = ReleaseOnDrop(Arc::clone(&gate));
    let fixture = Fixture::new();
    let app = fixture.app_with_publisher(Arc::new(GatePublisher::new(Arc::clone(&gate))));
    let before = app.workspace().session().revision().0;
    let initial_head = fs::read(fixture.project.join("HEAD")).unwrap();
    let digest = format!("{:x}", Sha256::digest(SELECTED));
    let mut mounted = Mounted::new(app);
    let first = mounted.first;
    let second = mounted.second();
    mounted.browse_select(first, "selected.wav");
    mounted.browse_select(second, "other.wav");
    mounted.invoke(first, "library.detail.pin.button");
    mounted.invoke(first, "library.import.submit");
    mounted.page(second, 2);
    let parked = mounted.wait_job(second, false);
    assert_eq!(parked.view, instance_of(&mounted.first_view).to_string());
    assert!(library_label(&mounted.gui, first, "library.jobs.summary").contains("materializing"));
    mounted.invoke(second, &format!("library.job.cancel.{}", parked.job_key));
    let cancelled = mounted.wait_job(second, true);
    assert_eq!(cancelled.epoch, parked.epoch);
    assert!(matches!(cancelled.terminal, Some(LibraryJobTerminal::Cancelled { resumable: true, .. })));
    assert_eq!(fs::read(fixture.project.join("HEAD")).unwrap(), initial_head);
    drop(release);
    mounted.invoke(first, "library.import.retry");
    let committed = mounted.committed(second, parked.epoch);
    assert_eq!(committed.job_key, parked.job_key);
    assert_eq!(committed.kind, LibraryJobKind::ImportRetry);
    assert!(matches!(committed.terminal.as_ref(), Some(LibraryJobTerminal::CommittedLive { revision, reused: false, .. }) if *revision == before + 1));
    mounted.page(second, 1);
    assert_eq!(library_label(&mounted.gui, second, "library.detail.selected"), "selected: other.wav");
    assert_eq!(library_label(&mounted.gui, second, "library.detail.pin"), "pin: idle");
    mounted.invoke(mounted.main, "project.save");
    assert_saved(&fixture.project, &committed, before + 1, &digest);
}

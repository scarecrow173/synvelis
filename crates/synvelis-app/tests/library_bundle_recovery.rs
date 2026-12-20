//! Native local import binding across New/Open/Reload (#89), exercised
//! through the same App constructor and import actions used by the native bin.
//! Default-feature tests: no window, process environment changes or remote provider.

mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::library::{
    FakeProvider, Gate, PROVIDER_TAG, action, action_json, app_with_import_gate, import_key, job,
    open_view, raw_job, shared_job_ledger, wait_raw_commit_boundary,
};
use ruviform_ui::ipc::{Event, codes};
use ruviform_ui::{BackendReport, CallOutcome, DataRegistry, UiRuntime};
use serde_json::{Value, json};
use synvelis_app::{AppError, AppService, SynvelisApp, main_view_id};
use synvelis_library::{
    AssetProvider, AssetStat, BrowsePage, BrowseRequest, ImportManifest, ImportStage, ImportStore,
    PinnedAssetRef, PinnedRead, PrincipalId, ProviderCapabilities, ProviderContext,
    ProviderDescriptor, ProviderError, ProviderId, ProviderKind, ProviderRegistry, RemoteAssetRef,
};
use synvelis_project::ImportId;
use synvelis_workspace::LibraryBackend;

const IMPORT_ID: u64 = 41;
const A_BYTES: &[u8] = b"bundle A controlled PCM-independent data";
const B_BYTES: &[u8] = b"bundle B controlled PCM-independent data";

struct OwnedDir(PathBuf);

impl Drop for OwnedDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Bundle {
    root: OwnedDir,
    manifest: PathBuf,
    initial_manifest: Vec<u8>,
    blob: PathBuf,
    digest: String,
    tagged_digest: String,
}

impl Bundle {
    fn path(&self) -> &str {
        self.root.0.to_str().expect("fixture bundle path")
    }
}

fn parked_bundle(name: &str, bytes: &[u8]) -> (SynvelisApp, Bundle) {
    let gate = Gate::new();
    gate.open();
    let (mut app, root) = app_with_import_gate(
        name,
        gate,
        vec![FakeProvider::new(1, true, true, true).with_asset_bytes(bytes)],
    );
    fs::create_dir(&root).expect("claim an exclusive fixture root");
    app.project_new(root.to_str().expect("fixture bundle path"), Some(name))
        .expect("create the bundle at the exact wired store root");
    let view = open_view(&mut app);
    action(
        &mut app,
        &view,
        json!({ "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    action(&mut app, &view, json!({ "action": "browse.refresh" }));
    action_json(
        &mut app,
        &view,
        json!({
            "action": "import.submit",
            "import_id": IMPORT_ID,
            "locator": "loc-a",
            "allow_full_object": true,
        }),
    );
    let parked = wait_raw_commit_boundary(&app, &import_key(IMPORT_ID));
    assert_eq!(parked["pending_commit"], true, "{parked}");
    // Parking is recorded after the worker joins. From here cleanup does not
    // race the real publisher, even if a later assertion fails.
    let root = OwnedDir(root);
    app.project_save().expect("persist the owed import");
    let store = ImportStore::new(root.0.join("staging"), root.0.join("media"));
    let id = ImportId::new(u128::from(IMPORT_ID));
    let manifest = store.staging_dir(id).join("import-manifest.json");
    let initial_manifest = fs::read(&manifest).expect("published manifest");
    let row: ImportManifest =
        serde_json::from_slice(&initial_manifest).expect("decode real manifest");
    assert_eq!(row.import_id, id);
    assert_eq!(
        row.expected_project_revision,
        app.workspace().session().revision()
    );
    assert!(matches!(
        row.stage,
        ImportStage::Published | ImportStage::Committed
    ));
    let digest = row.content_digest.expect("actual measured digest");
    let blob = store.blob_path(&digest);
    assert_eq!(fs::read(&blob).expect("published bytes"), bytes);
    (
        app,
        Bundle {
            root,
            manifest,
            initial_manifest,
            blob,
            digest: digest.hex().to_owned(),
            tagged_digest: digest.to_string(),
        },
    )
}

fn assert_same_project_numbers(a: &SynvelisApp, b: &SynvelisApp) {
    let a = a.project_info();
    let b = b.project_info();
    assert_eq!(a["project_id"], b["project_id"]);
    assert_eq!(a["revision"], b["revision"]);
    assert_ne!(a["name"], b["name"]);
}

fn native_app(provider: Arc<dyn AssetProvider>) -> SynvelisApp {
    let mut registry = ProviderRegistry::new();
    registry
        .register(
            ProviderDescriptor {
                id: provider.id(),
                kind: provider.kind(),
                display_name: "Controlled local import fixture".to_owned(),
            },
            provider,
        )
        .expect("register fixture provider");
    let mut app = SynvelisApp::new_with_local_bundle_imports(BackendReport::available(
        "test",
        "native local bundle".to_owned(),
    ));
    app.set_library_backend(LibraryBackend {
        registry: Arc::new(registry),
        principal: PrincipalId::new("test").unwrap(),
        cache: None,
    });
    app
}

fn native_open(bundle: &Bundle) -> SynvelisApp {
    let mut app = native_app(Arc::new(FakeProvider::new(1, true, true, true)));
    app.project_open(bundle.path())
        .expect("select the initial native bundle");
    app
}

#[test]
fn open_replays_only_the_selected_bundles_own_published_bytes() {
    let (a_app, a) = parked_bundle("scope-a", A_BYTES);
    let (b_app, b) = parked_bundle("scope-b", B_BYTES);
    assert_same_project_numbers(&a_app, &b_app);
    assert_ne!(a.digest, b.digest);
    drop(a_app);
    drop(b_app);
    let mut app = native_open(&a);

    app.project_open(b.path()).expect("select B");
    let key = import_key(IMPORT_ID);
    let restored = job(&mut app, &key).expect("run the normal reconcile on B");
    let live_digest = app
        .workspace()
        .session()
        .project()
        .applied_imports
        .get(&ImportId::new(u128::from(IMPORT_ID)))
        .map(|record| record.content_hash.as_str());
    let receipt_digest = restored["terminal"]["content_digest"].as_str();
    let a_manifest_after = fs::read(&a.manifest).expect("read original A manifest");
    let unchanged_a = a_manifest_after == a.initial_manifest;
    assert_eq!(restored["terminal"]["kind"], "committed-live", "{restored}");
    assert_eq!(
        (receipt_digest, live_digest, unchanged_a),
        (
            Some(b.digest.as_str()),
            Some(b.tagged_digest.as_str()),
            true
        ),
        "selected B must replay its own bytes without rewriting A; A digest={}, B digest={}, receipt={restored}",
        a.digest,
        b.digest
    );
    assert_eq!(fs::read(&a.blob).unwrap(), A_BYTES);
    assert_eq!(fs::read(&b.blob).unwrap(), B_BYTES);
}

#[test]
fn open_does_not_supply_a_foreign_manifest_when_the_selected_one_is_missing() {
    let (a_app, a) = parked_bundle("missing-a", A_BYTES);
    let (b_app, b) = parked_bundle("missing-b", B_BYTES);
    assert_same_project_numbers(&a_app, &b_app);
    drop(a_app);
    drop(b_app);
    let mut app = native_open(&a);
    fs::rename(&b.manifest, b.manifest.with_file_name("fixture-held.json"))
        .expect("leave B's sidecar but withhold only B's manifest");
    let a_ledger = shared_job_ledger(&app);

    app.project_open(b.path()).expect("select B");
    let b_ledger = shared_job_ledger(&app);
    assert!(!Arc::ptr_eq(&a_ledger, &b_ledger));
    let key = import_key(IMPORT_ID);
    let restored = raw_job(&b_ledger, &key).expect("read the restored row without reconciling");
    assert_eq!(
        restored["pending_commit"], false,
        "B without a manifest must not arm replay from A's same-key manifest: {restored}"
    );
    assert_eq!(restored["state"], "done");
    assert_ne!(restored["terminal"]["kind"], "committed-live");
    assert!(
        app.workspace()
            .session()
            .project()
            .applied_imports
            .is_empty()
    );
    assert_eq!(fs::read(&a.manifest).unwrap(), a.initial_manifest);
    assert_eq!(fs::read(&b.blob).unwrap(), B_BYTES);
}

#[test]
fn failed_open_keeps_the_old_ports_and_ledger() {
    let (a_app, a) = parked_bundle("failed-a", A_BYTES);
    let (b_app, b) = parked_bundle("failed-b", B_BYTES);
    assert_same_project_numbers(&a_app, &b_app);
    drop(a_app);
    drop(b_app);
    let mut app = native_open(&a);
    fs::write(b.root.0.join("plugin-docks.json"), b"{not-json")
        .expect("fail late in B preflight, after library job restore");
    let before = app.project_info();
    let ledger = shared_job_ledger(&app);
    let key = import_key(IMPORT_ID);
    let parked = raw_job(&ledger, &key).expect("A's still-owed import");

    let failure = app.project_open(b.path()).expect_err("B is malformed");
    assert!(
        failure.to_string().contains("plugin-docks.json"),
        "{failure}"
    );
    assert_eq!(app.project_info(), before);
    assert!(Arc::ptr_eq(&ledger, &shared_job_ledger(&app)));
    assert_eq!(raw_job(&ledger, &key), Some(parked));
    assert_eq!(fs::read(&a.manifest).unwrap(), a.initial_manifest);

    let committed = job(&mut app, &key).expect("A still reconciles through its original ports");
    assert_eq!(
        committed["terminal"]["kind"], "committed-live",
        "{committed}"
    );
    assert_eq!(
        committed["terminal"]["content_digest"].as_str(),
        Some(a.digest.as_str())
    );
    assert_eq!(fs::read(&b.manifest).unwrap(), b.initial_manifest);
    assert_eq!(fs::read(&b.blob).unwrap(), B_BYTES);
}

fn fresh_dir(tag: &str) -> OwnedDir {
    let path = synvelis_test_support::test_tmp_dir().join(format!(
        "sv89-native-import-{tag}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).expect("claim a fresh scratch directory");
    OwnedDir(path)
}

fn submit_params(app: &mut SynvelisApp) -> Value {
    let view = open_view(app);
    action(
        app,
        &view,
        json!({ "action": "provider.select", "provider": PROVIDER_TAG }),
    );
    action(app, &view, json!({ "action": "browse.refresh" }));
    json!({
        "view_id": view,
        "action": "import.submit",
        "import_id": IMPORT_ID,
        "locator": "loc-a",
        "allow_full_object": true,
    })
}

#[test]
fn queued_runtime_plan_blocks_new_open_and_reload_until_dropped() {
    let (b_app, b) = parked_bundle("queued-b", B_BYTES);
    drop(b_app);
    let a = fresh_dir("queued-a");
    let mut app = native_app(Arc::new(FakeProvider::new(1, true, true, true)));
    app.project_new(a.0.to_str().unwrap(), Some("queued A"))
        .unwrap();
    let params = submit_params(&mut app);
    let pending = app
        .library_action_call(&params)
        .expect("actual job admission");
    assert!(matches!(&pending, CallOutcome::Job(_)));
    let ledger = shared_job_ledger(&app);
    let key = import_key(IMPORT_ID);
    let queued = raw_job(&ledger, &key).expect("queued row without reconciling");
    assert_eq!(queued["state"], "queued");
    assert_eq!(queued["stage"], "queued");
    let before = app.project_info();
    let unused = a.0.join("must-not-create");

    assert!(matches!(
        app.project_open(b.path()),
        Err(AppError::LibraryImportBusy)
    ));
    assert!(matches!(
        app.project_reload(),
        Err(AppError::LibraryImportBusy)
    ));
    assert!(matches!(
        app.project_new(unused.to_str().unwrap(), None),
        Err(AppError::LibraryImportBusy)
    ));
    assert!(!unused.try_exists().unwrap());
    assert_eq!(app.project_info(), before);
    assert!(Arc::ptr_eq(&ledger, &shared_job_ledger(&app)));

    let mut runtime = UiRuntime::new(DataRegistry::new());
    runtime.register_service(AppService::new(app)).unwrap();
    let new_params = json!({
        "view_id": main_view_id(),
        "target": "synvelis.project.bundle",
        "action": "new",
        "params": { "path": unused.to_str().unwrap() },
    });
    let events = runtime.dispatch_op(
        "native-new",
        "syn.project.bundle_action",
        new_params.clone(),
    );
    let [
        Event::Result {
            ok: false,
            error: Some(error),
            ..
        },
    ] = events.as_slice()
    else {
        panic!("native bundle form should refuse the busy switch");
    };
    assert_eq!(error.code, codes::SERVICE_ERROR);
    assert!(error.message.contains("asset import is still running"));
    assert!(
        !unused.try_exists().unwrap(),
        "form must not reserve the path"
    );

    // The runtime did not execute the held closure. Dropping it must release
    // the publisher even while the old ledger still contains a queued row.
    assert_eq!(raw_job(&ledger, &key), Some(queued.clone()));
    drop(pending);
    assert_eq!(raw_job(&ledger, &key), Some(queued));
    let retry = runtime.dispatch_op("native-new-retry", "syn.project.bundle_action", new_params);
    assert!(matches!(retry.as_slice(), [Event::Result { ok: true, .. }]));
    assert!(
        unused.join("HEAD").is_file(),
        "same native destination was created on retry"
    );
    let events = runtime.dispatch_op("native-open", "syn.project.open", json!({"path": b.path()}));
    let [
        Event::Result {
            ok: true,
            data: Some(info),
            ..
        },
    ] = events.as_slice()
    else {
        panic!("the actual App service should open B after the job is dropped");
    };
    assert_eq!(info["name"], "queued-b");
}

struct GatedProvider {
    inner: FakeProvider,
    entered: mpsc::SyncSender<()>,
    release: Arc<Gate>,
}

impl AssetProvider for GatedProvider {
    fn id(&self) -> ProviderId {
        self.inner.id()
    }
    fn kind(&self) -> ProviderKind {
        self.inner.kind()
    }
    fn capabilities(&self, asset: Option<&RemoteAssetRef>) -> ProviderCapabilities {
        self.inner.capabilities(asset)
    }
    fn browse(
        &self,
        request: &BrowseRequest,
        cx: &ProviderContext,
    ) -> Result<BrowsePage, ProviderError> {
        self.inner.browse(request, cx)
    }
    fn stat(
        &self,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<AssetStat, ProviderError> {
        self.inner.stat(asset, cx)
    }
    fn pin(
        &self,
        asset: &RemoteAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedAssetRef, ProviderError> {
        self.inner.pin(asset, cx)
    }
    fn open_pinned(
        &self,
        pin: &PinnedAssetRef,
        cx: &ProviderContext,
    ) -> Result<PinnedRead, ProviderError> {
        self.entered
            .send(())
            .map_err(|_| ProviderError::unsupported("open_pinned", "fixture disconnected"))?;
        // Deliberately delayed provider: a cancel signal alone cannot finish
        // its real worker call. Bounded so an unexpected test panic cannot
        // leave a blocked worker forever.
        let started = Instant::now();
        while !self.release.is_open() {
            if started.elapsed() > Duration::from_secs(8) {
                return Err(ProviderError::unsupported(
                    "open_pinned",
                    "fixture gate timed out",
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
        cx.check_interrupts()?;
        self.inner.open_pinned(pin, cx)
    }
}

#[test]
fn active_direct_worker_remains_busy_after_cancel_until_real_exit() {
    let (b_app, b) = parked_bundle("active-b", B_BYTES);
    drop(b_app);
    let a = fresh_dir("active-a");
    let (entered, notified) = mpsc::sync_channel(1);
    let release = Gate::new();
    let mut app = native_app(Arc::new(GatedProvider {
        inner: FakeProvider::new(1, true, true, true),
        entered,
        release: Arc::clone(&release),
    }));
    app.project_new(a.0.to_str().unwrap(), Some("active A"))
        .unwrap();
    let params = submit_params(&mut app);
    app.op_library_action(&params)
        .expect("spawn the real direct job");
    if let Err(error) = notified.recv_timeout(Duration::from_secs(5)) {
        release.open();
        // On an unexpected setup failure, do not recursively remove a tree
        // the not-yet-observed worker could still be writing.
        std::mem::forget(a);
        panic!("worker never entered its pinned provider: {error}");
    }
    let before = app.project_info();
    let ledger = shared_job_ledger(&app);
    let busy_open = app.project_open(b.path());
    let cancel = app.op_library_action(&json!({
        "view_id": params["view_id"],
        "action": "import.cancel",
        "import_id": IMPORT_ID,
    }));
    let busy_reload = app.project_reload();
    let unchanged = app.project_info() == before && Arc::ptr_eq(&ledger, &shared_job_ledger(&app));
    release.open();

    let terminal = wait_raw_commit_boundary(&app, &import_key(IMPORT_ID));
    assert!(matches!(busy_open, Err(AppError::LibraryImportBusy)));
    assert!(matches!(busy_reload, Err(AppError::LibraryImportBusy)));
    assert!(unchanged);
    assert_eq!(cancel.unwrap()["status"], "cancel-requested");
    assert_eq!(terminal["terminal"]["kind"], "cancelled", "{terminal}");
    // The ledger terminal comes after the nested writer joins, but may precede
    // destruction of the outer JobPlan by a scheduling tick. Retry the actual
    // guarded route rather than treating the receipt as lease evidence.
    let start = Instant::now();
    loop {
        match app.project_open(b.path()) {
            Ok(info) => {
                assert_eq!(info["name"], "active-b");
                break;
            }
            Err(AppError::LibraryImportBusy) if start.elapsed() < Duration::from_secs(2) => {
                thread::sleep(Duration::from_millis(10));
            }
            other => panic!("B must open after the actual writer exits: {other:?}"),
        }
    }
}

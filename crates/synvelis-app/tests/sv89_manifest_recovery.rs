//! ALIB-05 manifest-targeted recovery acceptance tests (synvelis#89).
//!
//! Restart is the sv643 headless stand-in: app/session state is rebuilt
//! over the same durable staging/media roots; workers are never resumed.
//! Recovery starts only when `import.retry`/`import.rebase` names the
//! durable import explicitly, and the manifest pin remains authoritative.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::library::*;
use ruviform_ui::BackendReport;
use serde_json::{Value, json};
use sha2::Digest as _;

use synvelis_app::{LibraryImportServices, SynvelisApp};
use synvelis_library::{
    BlobPublishError, BlobPublishReceipt, BlobPublisher, ContentDigest, DigestAlgorithm,
    PrincipalId, PublishDurability, StagedBlobPublisher,
};
use synvelis_project::ImportId;
use synvelis_workspace::LibraryBackend;

fn project_dir(tag: &str) -> PathBuf {
    synvelis_test_support::test_tmp_dir().join(format!(
        "sv89-proj-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn tagged_import(import_id: u64) -> String {
    format!("import-{import_id:032x}")
}

fn manifest_file(dir: &Path, import_id: u64) -> PathBuf {
    dir.join("staging")
        .join(tagged_import(import_id))
        .join("import-manifest.json")
}

fn manifest_json(dir: &Path, import_id: u64) -> Value {
    serde_json::from_slice(&std::fs::read(manifest_file(dir, import_id)).expect("manifest bytes"))
        .expect("manifest json")
}

fn asset_digest() -> String {
    ContentDigest::new(DigestAlgorithm::Sha256, &sha2::Sha256::digest(ASSET_BYTES)).to_string()
}

fn select_provider(app: &mut SynvelisApp, view: &str) {
    action(
        app,
        view,
        json!({ "action": "provider.select", "provider": PROVIDER_TAG }),
    );
}

fn submit(app: &mut SynvelisApp, view: &str, import_id: u64) {
    action_json(
        app,
        view,
        json!({
            "action": "import.submit",
            "import_id": import_id,
            "locator": "loc-a",
            "allow_full_object": true,
        }),
    );
}

fn targeted_retry(app: &mut SynvelisApp, view: &str, import_id: u64) -> Value {
    action_json(
        app,
        view,
        json!({ "action": "import.retry", "import_id": import_id }),
    )
}

fn reopen_import_app_with(
    dir: &Path,
    provider: Arc<FakeProvider>,
    publisher: Arc<dyn BlobPublisher>,
) -> SynvelisApp {
    let store = synvelis_library::ImportStore::new(dir.join("staging"), dir.join("media"));
    let blobs = synvelis_library::LocalBlobDir::new(store.blob_dir());
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.set_library_backend(LibraryBackend {
        registry: registry_with_arc(provider),
        principal: PrincipalId::new("test").unwrap(),
        cache: None,
    });
    app.set_library_import(LibraryImportServices {
        store,
        blobs: Arc::new(blobs),
        publisher,
    });
    app
}

fn failonce_fixture(
    tag: &str,
    import_id: u64,
) -> (SynvelisApp, PathBuf, PathBuf, String, Arc<FakeProvider>) {
    let provider = Arc::new(FakeProvider::new(1, true, true, true));
    let (mut app, dir) = app_with_publisher_arcs(
        tag,
        Arc::new(FailOncePublisher::new()),
        vec![provider.clone()],
    );
    let proj = project_dir(tag);
    app.project_new(&proj.to_string_lossy(), Some("p"))
        .expect("project_new");
    let view = open_view(&mut app);
    select_provider(&mut app, &view);
    submit(&mut app, &view, import_id);
    let terminal = wait_job(&mut app, &import_key(import_id));
    assert_eq!(terminal["terminal"]["kind"], "recoverable");
    app.project_save().expect("project_save");
    (app, dir, proj, view, provider)
}

fn project_import_counts(app: &SynvelisApp) -> (usize, usize, usize) {
    let project = app.workspace().session().project();
    (
        project.assets.len(),
        project.sources.len(),
        project.applied_imports.len(),
    )
}

fn manifest_row(app: &mut SynvelisApp, import_id: u64) -> Option<Value> {
    app.op_library_imports(&json!({}))
        .expect("syn.library.imports")["imports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["import_id"].as_str() == Some(tagged_import(import_id).as_str()))
        .cloned()
}

#[test]
fn rejected_and_duplicate_imports_preserve_id_watermark_and_terminal_receipts() {
    let gate = Gate::new();
    let (mut app, dir) = app_with_publisher_arcs(
        "admission",
        Arc::new(GatePublisher::new(gate.clone())),
        vec![Arc::new(FakeProvider::new(1, true, true, true))],
    );
    let view = open_view(&mut app);
    select_provider(&mut app, &view);
    let watermark = |app: &SynvelisApp| {
        app.workspace()
            .session()
            .controller()
            .snapshot_id_watermark()
    };
    let before = watermark(&app);
    targeted_retry(&mut app, &view, 900);
    assert_eq!(
        common::library::proj(&mut app, &view)["state"]["import"]["reason"],
        "manifest-missing"
    );
    assert!(job(&mut app, &import_key(900)).is_none());
    assert_eq!(watermark(&app), before);

    submit(&mut app, &view, 901);
    wait_stage(&mut app, &import_key(901), "materializing");
    let accepted_width = watermark(&app) - before;
    assert!(accepted_width > 0);
    for action in [
        json!({"action":"import.submit","import_id":901,"locator":"loc-a"}),
        json!({"action":"import.retry","import_id":901}),
    ] {
        assert_eq!(action_json(&mut app, &view, action)["status"], "in-flight");
    }
    assert_eq!(watermark(&app), before + accepted_width);
    gate.open();
    let receipt = wait_job(&mut app, &import_key(901));
    assert_eq!(receipt["terminal"]["kind"], "committed-live");
    let committed = watermark(&app);
    let counts = project_import_counts(&app);
    action_json(
        &mut app,
        &view,
        json!({"action":"import.submit","import_id":901,"locator":""}),
    );
    assert_eq!(
        common::library::proj(&mut app, &view)["state"]["fault"]["reason"],
        "malformed"
    );
    assert_eq!(job(&mut app, &import_key(901)).as_ref(), Some(&receipt));
    assert_eq!(watermark(&app), committed);
    assert_eq!(project_import_counts(&app), counts);

    // Duplicate requests must not silently consume *future* reservation bands.
    submit(&mut app, &view, 902);
    assert_eq!(watermark(&app), committed + accepted_width);
    assert_eq!(
        wait_job(&mut app, &import_key(902))["terminal"]["kind"],
        "committed-live"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn publish_interruption_targeted_retry_recovers_once_without_repin() {
    let gate = Gate::new();
    let provider = Arc::new(FakeProvider::new(1, true, true, true));
    let (mut app, dir) = app_with_publisher_arcs(
        "publish-interrupt",
        Arc::new(GatePublisher::new(gate)),
        vec![provider.clone()],
    );
    let proj = project_dir("publish-interrupt");
    app.project_new(&proj.to_string_lossy(), Some("p"))
        .expect("project_new");
    let view = open_view(&mut app);
    select_provider(&mut app, &view);
    submit(&mut app, &view, 10);
    wait_stage(&mut app, &import_key(10), "materializing");
    assert_eq!(provider.pin_calls(), 1);
    assert_eq!(provider.open_pinned_calls(), 1);
    app.project_save().expect("project_save");
    drop(app);

    let mut app2 = reopen_import_app_with(&dir, provider.clone(), Arc::new(StagedBlobPublisher));
    app2.project_open(&proj.to_string_lossy())
        .expect("project_open");
    let restored = job(&mut app2, &import_key(10)).expect("restored job");
    assert_eq!(restored["terminal"]["kind"], "recoverable");
    assert_eq!(restored["terminal"]["reason"], "interrupted");
    assert_eq!(project_import_counts(&app2), (0, 0, 0));
    let row = manifest_row(&mut app2, 10).expect("manifest row");
    assert_eq!(row["stage"], "verified");
    assert_eq!(row["recovery"]["manifest_valid"], true);
    assert_eq!(row["recovery"]["targeted_retry"], true);
    assert_eq!(row["recovery"]["targeted_rebase"], true);
    assert_eq!(row["recovery"]["rebase_required"], false);
    assert_eq!(row["recovery"]["job_in_flight"], false);

    let view2 = open_view(&mut app2);
    let ack = targeted_retry(&mut app2, &view2, 10);
    assert_eq!(ack["job_key"], import_key(10));
    let terminal = wait_job(&mut app2, &import_key(10));
    assert_eq!(terminal["terminal"]["kind"], "committed-live");
    assert_eq!(terminal["terminal"]["import_id"], tagged_import(10));
    assert_eq!(terminal["terminal"]["reused"], false);
    assert_eq!(
        terminal["terminal"]["content_digest"],
        asset_digest().strip_prefix("sha256:").unwrap()
    );
    assert_eq!(
        terminal["terminal"]["byte_len"].as_u64(),
        Some(ASSET_BYTES.len() as u64)
    );
    assert_eq!(project_import_counts(&app2), (1, 1, 1));
    assert_eq!(provider.pin_calls(), 1);
    assert_eq!(provider.open_pinned_calls(), 1);

    let project = app2.workspace().session().project();
    let applied = project.applied_imports[&ImportId::new(10)].clone();
    assert_eq!(applied.content_hash, asset_digest());
    assert_eq!(
        applied.asset_id.to_tagged(),
        terminal["terminal"]["asset_id"].as_str().unwrap()
    );
    assert_eq!(
        applied.source_id.to_tagged(),
        terminal["terminal"]["source_id"].as_str().unwrap()
    );
    assert_eq!(
        jobs(&mut app2)
            .iter()
            .filter(|j| j["job_key"].as_str() == Some(import_key(10).as_str()))
            .count(),
        1
    );
    let row = manifest_row(&mut app2, 10).expect("committed row");
    assert_eq!(row["stage"], "committed");
    assert_eq!(row["applied"], true);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn manifest_without_sidecar_job_is_job_null_and_targeted_retry_converges() {
    let gate = Gate::new();
    let provider = Arc::new(FakeProvider::new(1, true, true, true));
    let (mut app, dir) = app_with_publisher_arcs(
        "no-sidecar",
        Arc::new(GatePublisher::new(gate)),
        vec![provider.clone()],
    );
    let proj = project_dir("no-sidecar");
    app.project_new(&proj.to_string_lossy(), Some("p"))
        .expect("project_new");
    app.project_save().expect("initial project_save");
    let view = open_view(&mut app);
    select_provider(&mut app, &view);
    submit(&mut app, &view, 11);
    wait_stage(&mut app, &import_key(11), "materializing");
    drop(app);

    let mut app2 = reopen_import_app_with(&dir, provider, Arc::new(StagedBlobPublisher));
    app2.project_open(&proj.to_string_lossy())
        .expect("project_open");
    assert!(job(&mut app2, &import_key(11)).is_none());
    let row = manifest_row(&mut app2, 11).expect("manifest row");
    assert_eq!(row["job"], Value::Null);
    assert_eq!(row["stage"], "verified");
    assert_eq!(row["applied"], false);
    assert_eq!(row["recovery"]["manifest_valid"], true);
    assert_eq!(row["recovery"]["targeted_retry"], true);
    assert_eq!(row["recovery"]["job_in_flight"], false);

    let view2 = open_view(&mut app2);
    action_json(&mut app2, &view2, json!({ "action": "import.retry" }));
    let projection = common::library::proj(&mut app2, &view2);
    assert_eq!(projection["state"]["fault"]["reason"], "malformed");
    assert!(job(&mut app2, &import_key(11)).is_none());

    targeted_retry(&mut app2, &view2, 11);
    let terminal = wait_job(&mut app2, &import_key(11));
    assert_eq!(terminal["terminal"]["kind"], "committed-live");
    assert_eq!(project_import_counts(&app2), (1, 1, 1));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn stale_reopen_targeted_rebase_then_retry_commits_once() {
    let gate = Gate::new();
    let provider = Arc::new(FakeProvider::new(1, true, true, true));
    let (mut app, dir) = app_with_publisher_arcs(
        "stale-rebase",
        Arc::new(GatePublisher::new(gate.clone())),
        vec![provider.clone()],
    );
    let proj = project_dir("stale-rebase");
    app.project_new(&proj.to_string_lossy(), Some("p"))
        .expect("project_new");
    let view = open_view(&mut app);
    select_provider(&mut app, &view);
    submit(&mut app, &view, 12);
    wait_stage(&mut app, &import_key(12), "materializing");
    gate.open();
    let parked = wait_raw_commit_boundary(&app, &import_key(12));
    assert_eq!(parked["pending_commit"], true);
    app.project_set_ppqn(&json!({
        "old_ppqn": 960,
        "new_ppqn": 480,
        "policy": "exact",
    }))
    .expect("project_set_ppqn");
    assert_eq!(app.project_info()["revision"], 1);
    app.project_save().expect("project_save");
    drop(app);

    let mut app2 = reopen_import_app_with(&dir, provider, Arc::new(StagedBlobPublisher));
    app2.project_open(&proj.to_string_lossy())
        .expect("project_open");
    let stale = job(&mut app2, &import_key(12)).expect("restored job");
    assert_eq!(stale["terminal"]["kind"], "stale-revision");
    assert_eq!(stale["terminal"]["expected"], 0);
    assert_eq!(stale["terminal"]["actual"], 1);
    assert_eq!(project_import_counts(&app2), (0, 0, 0));
    let row = manifest_row(&mut app2, 12).expect("manifest row");
    assert_eq!(row["recovery"]["rebase_required"], true);

    let view2 = open_view(&mut app2);
    action(
        &mut app2,
        &view2,
        json!({
            "action": "import.rebase",
            "import_id": 12,
            "expected_project_revision": 1,
        }),
    );
    targeted_retry(&mut app2, &view2, 12);
    let terminal = wait_job(&mut app2, &import_key(12));
    assert_eq!(terminal["terminal"]["kind"], "committed-live");
    assert_eq!(terminal["terminal"]["reused"], false);
    assert_eq!(app2.project_info()["revision"], 2);
    assert_eq!(project_import_counts(&app2), (1, 1, 1));
    let row = manifest_row(&mut app2, 12).expect("committed row");
    assert_eq!(row["applied"], true);
    assert_eq!(row["recovery"]["rebase_required"], false);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn restored_resumable_cancelled_import_accepts_explicit_targeted_retry() {
    let gate = Gate::new();
    let provider = Arc::new(FakeProvider::new(1, true, true, true));
    let (mut app, dir) = app_with_publisher_arcs(
        "cancelled-retry",
        Arc::new(GatePublisher::new(gate)),
        vec![provider.clone()],
    );
    let proj = project_dir("cancelled-retry");
    app.project_new(&proj.to_string_lossy(), Some("p"))
        .expect("project_new");
    let view = open_view(&mut app);
    select_provider(&mut app, &view);
    submit(&mut app, &view, 13);
    wait_stage(&mut app, &import_key(13), "materializing");
    action(
        &mut app,
        &view,
        json!({ "action": "import.cancel", "import_id": 13 }),
    );
    app.project_save().expect("project_save");
    drop(app);

    let mut app2 = reopen_import_app_with(&dir, provider, Arc::new(StagedBlobPublisher));
    app2.project_open(&proj.to_string_lossy())
        .expect("project_open");
    let restored = job(&mut app2, &import_key(13)).expect("restored job");
    assert_eq!(restored["terminal"]["kind"], "cancelled");
    assert_eq!(restored["terminal"]["resumable"], true);

    let view2 = open_view(&mut app2);
    targeted_retry(&mut app2, &view2, 13);
    let terminal = wait_job(&mut app2, &import_key(13));
    assert_eq!(terminal["terminal"]["kind"], "committed-live");
    assert_eq!(project_import_counts(&app2), (1, 1, 1));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn invalid_recovery_manifests_fail_typed_without_receipt_or_commit() {
    let (mut app, dir, proj, view, _provider) = failonce_fixture("invalid-manifest", 14);
    let path = manifest_file(&dir, 14);
    let original = std::fs::read(&path).expect("read valid manifest");

    let assert_typed_failure = |app: &mut SynvelisApp, expected: &str| {
        targeted_retry(app, &view, 14);
        let projection = common::library::proj(app, &view);
        assert_eq!(projection["state"]["import"]["state"], "failed");
        assert_eq!(projection["state"]["import"]["reason"], expected);
        assert_eq!(projection["state"]["fault"]["kind"], expected);
        assert_eq!(project_import_counts(app), (0, 0, 0));
        assert_eq!(app.project_info()["revision"], 0);
        assert!(job(app, &import_key(14)).is_none());
    };

    std::fs::write(&path, "{not-json").expect("corrupt manifest");
    assert_typed_failure(&mut app, "manifest-corrupt");
    let corrupt_row = manifest_row(&mut app, 14).expect("corrupt row still inspects");
    assert_eq!(corrupt_row["recovery"]["manifest_valid"], false);
    assert_eq!(corrupt_row["recovery"]["targeted_retry"], false);

    std::fs::write(&path, &original).expect("restore manifest");
    let mut foreign: Value = serde_json::from_slice(&original).expect("parse manifest");
    foreign["import_id"] = json!(tagged_import(15));
    std::fs::write(&path, serde_json::to_vec_pretty(&foreign).unwrap()).expect("foreign manifest");
    assert_typed_failure(&mut app, "manifest-foreign-id");

    std::fs::write(&path, &original).expect("restore manifest");
    let mut unknown: Value = serde_json::from_slice(&original).expect("parse manifest");
    unknown["format_version"] = json!(999);
    std::fs::write(&path, serde_json::to_vec_pretty(&unknown).unwrap()).expect("unknown format");
    assert_typed_failure(&mut app, "manifest-unknown-format");

    std::fs::write(&path, &original).expect("restore manifest");
    let mut unknown_field: Value = serde_json::from_slice(&original).expect("parse manifest");
    unknown_field["future_extension"] = json!({"opaque": true});
    std::fs::write(&path, serde_json::to_vec_pretty(&unknown_field).unwrap())
        .expect("unknown-field manifest");
    assert_typed_failure(&mut app, "manifest-unknown-field");

    std::fs::remove_file(&path).expect("remove manifest");
    assert_typed_failure(&mut app, "manifest-missing");
    std::fs::write(&path, &original).expect("restore manifest");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn missing_pin_provider_is_unknown_provider_without_fallback() {
    let (app, dir, proj, _view, _provider) = failonce_fixture("missing-provider", 16);
    assert_eq!(project_import_counts(&app), (0, 0, 0));
    drop(app);

    let fallback = Arc::new(FakeProvider::new(2, true, true, true));
    let mut app2 = reopen_import_app_with(&dir, fallback.clone(), Arc::new(StagedBlobPublisher));
    app2.project_open(&proj.to_string_lossy())
        .expect("project_open");
    let view2 = open_view(&mut app2);
    targeted_retry(&mut app2, &view2, 16);
    let projection = common::library::proj(&mut app2, &view2);
    assert_eq!(projection["state"]["fault"]["reason"], "unknown-provider");
    assert!(job(&mut app2, &import_key(16)).is_none());
    assert_eq!(project_import_counts(&app2), (0, 0, 0));
    assert_eq!(app2.project_info()["revision"], 0);
    assert_eq!(fallback.pin_calls(), 0);
    assert_eq!(fallback.open_pinned_calls(), 0);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

struct CountingGatePublisher {
    gate: Arc<Gate>,
    calls: AtomicUsize,
}

impl BlobPublisher for CountingGatePublisher {
    fn publish(
        &self,
        staged_source: &Path,
        expected: &ContentDigest,
        expected_len: u64,
        destination: &Path,
        durability: PublishDurability,
        cx: &synvelis_library::ProviderContext,
    ) -> Result<BlobPublishReceipt, BlobPublishError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        while !self.gate.is_open() {
            cx.check_interrupts()
                .map_err(BlobPublishError::Interrupted)?;
            std::thread::sleep(JOB_WAIT_INTERVAL);
        }
        StagedBlobPublisher.publish(
            staged_source,
            expected,
            expected_len,
            destination,
            durability,
            cx,
        )
    }
}

#[test]
fn same_key_targeted_retry_dedups_in_flight_without_duplicate_worker() {
    let (app, dir, proj, _view, provider) = failonce_fixture("targeted-dedup", 17);
    drop(app);

    let gate = Gate::new();
    let publisher = Arc::new(CountingGatePublisher {
        gate: gate.clone(),
        calls: AtomicUsize::new(0),
    });
    let mut app2 = reopen_import_app_with(&dir, provider, publisher.clone());
    app2.project_open(&proj.to_string_lossy())
        .expect("project_open");
    let view2 = open_view(&mut app2);
    targeted_retry(&mut app2, &view2, 17);
    wait_stage(&mut app2, &import_key(17), "materializing");
    bounded_wait(
        "counting publisher entry",
        || (publisher.calls.load(Ordering::SeqCst) == 1).then_some(()),
        || "publisher was never entered after the materializing report".to_string(),
    );

    let duplicate = targeted_retry(&mut app2, &view2, 17);
    assert_eq!(duplicate["status"], "in-flight");
    assert_eq!(publisher.calls.load(Ordering::SeqCst), 1);
    let ledger = shared_job_ledger(&app2);
    let entries = ledger
        .lock()
        .unwrap()
        .snapshot()
        .into_iter()
        .filter(|j| j.job_key == import_key(17))
        .count();
    assert_eq!(entries, 1);

    gate.open();
    let terminal = wait_job(&mut app2, &import_key(17));
    assert_eq!(terminal["terminal"]["kind"], "committed-live");
    assert_eq!(publisher.calls.load(Ordering::SeqCst), 1);
    assert_eq!(project_import_counts(&app2), (1, 1, 1));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn inflight_rebase_is_rejected_and_post_done_rebase_still_converges() {
    let gate = Gate::new();
    let provider = Arc::new(FakeProvider::new(1, true, true, true));
    let (mut app, dir) = app_with_publisher_arcs(
        "inflight-rebase",
        Arc::new(GatePublisher::new(gate.clone())),
        vec![provider],
    );
    let proj = project_dir("inflight-rebase");
    app.project_new(&proj.to_string_lossy(), Some("p"))
        .expect("project_new");
    let view = open_view(&mut app);
    select_provider(&mut app, &view);
    submit(&mut app, &view, 21);
    wait_stage(&mut app, &import_key(21), "materializing");
    assert_eq!(manifest_json(&dir, 21)["expected_project_revision"], 0);

    // Move the live project while the worker holds its in-memory copy.
    app.project_set_ppqn(&json!({
        "old_ppqn": 960,
        "new_ppqn": 480,
        "policy": "exact",
    }))
    .expect("unrelated project edit");
    assert_eq!(app.project_info()["revision"], 1);

    let rejected = action_json(
        &mut app,
        &view,
        json!({
            "action": "import.rebase",
            "import_id": 21,
            "expected_project_revision": 1,
        }),
    );
    assert_eq!(rejected["status"], "in-flight");
    assert_eq!(
        manifest_json(&dir, 21)["expected_project_revision"],
        0,
        "an in-flight rebase must not rewrite the durable manifest"
    );

    gate.open();
    let stale = wait_job(&mut app, &import_key(21));
    assert_eq!(stale["terminal"]["kind"], "stale-revision");
    assert_eq!(stale["terminal"]["expected"], 0);
    assert_eq!(stale["terminal"]["actual"], 1);
    assert_eq!(project_import_counts(&app), (0, 0, 0));

    action(
        &mut app,
        &view,
        json!({
            "action": "import.rebase",
            "import_id": 21,
            "expected_project_revision": 1,
        }),
    );
    assert_eq!(manifest_json(&dir, 21)["expected_project_revision"], 1);
    targeted_retry(&mut app, &view, 21);
    let committed = wait_job(&mut app, &import_key(21));
    assert_eq!(committed["terminal"]["kind"], "committed-live");
    assert_eq!(committed["terminal"]["reused"], false);
    assert_eq!(project_import_counts(&app), (1, 1, 1));
    assert_eq!(app.project_info()["revision"], 2);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn restored_noncommit_job_with_corrupt_manifest_is_not_resumable() {
    let gate = Gate::new();
    let provider = Arc::new(FakeProvider::new(1, true, true, true));
    let (mut app, dir) = app_with_publisher_arcs(
        "restore-corrupt",
        Arc::new(GatePublisher::new(gate)),
        vec![provider.clone()],
    );
    let proj = project_dir("restore-corrupt");
    app.project_new(&proj.to_string_lossy(), Some("p"))
        .expect("project_new");
    let view = open_view(&mut app);
    select_provider(&mut app, &view);
    submit(&mut app, &view, 22);
    wait_stage(&mut app, &import_key(22), "materializing");
    app.project_save().expect("project_save");
    std::fs::write(manifest_file(&dir, 22), "{not-json").expect("corrupt manifest");
    drop(app);

    let mut app2 = reopen_import_app_with(&dir, provider, Arc::new(StagedBlobPublisher));
    app2.project_open(&proj.to_string_lossy())
        .expect("project_open");
    let restored = job(&mut app2, &import_key(22)).expect("restored job");
    assert_eq!(restored["terminal"]["kind"], "failed");
    assert_eq!(restored["terminal"]["reason"], "interrupted");
    let row = manifest_row(&mut app2, 22).expect("corrupt row still inspects");
    assert_eq!(row["recovery"]["manifest_valid"], false);
    assert_eq!(row["recovery"]["targeted_retry"], false);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn restored_commit_pending_job_with_corrupt_manifest_is_not_resumable() {
    let gate = Gate::new();
    let provider = Arc::new(FakeProvider::new(1, true, true, true));
    let (mut app, dir) = app_with_publisher_arcs(
        "restore-corrupt-commit-pending",
        Arc::new(GatePublisher::new(gate.clone())),
        vec![provider.clone()],
    );
    let proj = project_dir("restore-corrupt-commit-pending");
    app.project_new(&proj.to_string_lossy(), Some("p"))
        .expect("project_new");
    let view = open_view(&mut app);
    select_provider(&mut app, &view);
    submit(&mut app, &view, 23);
    wait_stage(&mut app, &import_key(23), "materializing");
    gate.open();
    let parked = wait_raw_commit_boundary(&app, &import_key(23));
    assert_eq!(parked["pending_commit"], true);
    app.project_save().expect("project_save");
    std::fs::write(manifest_file(&dir, 23), "{not-json").expect("corrupt manifest");
    drop(app);

    let mut app2 = reopen_import_app_with(&dir, provider, Arc::new(StagedBlobPublisher));
    app2.project_open(&proj.to_string_lossy())
        .expect("project_open");
    let restored = job(&mut app2, &import_key(23)).expect("restored job");
    assert_eq!(restored["terminal"]["kind"], "failed");
    assert_eq!(restored["terminal"]["reason"], "interrupted");
    let row = manifest_row(&mut app2, 23).expect("corrupt row still inspects");
    assert_eq!(row["recovery"]["manifest_valid"], false);
    assert_eq!(row["recovery"]["targeted_retry"], false);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

#[test]
fn already_applied_targeted_retry_only_reuses_receipt() {
    let (mut app, dir) = app_with_import("already-applied");
    let proj = project_dir("already-applied");
    app.project_new(&proj.to_string_lossy(), Some("p"))
        .expect("project_new");
    let view = open_view(&mut app);
    select_provider(&mut app, &view);
    submit(&mut app, &view, 18);
    let first = wait_job(&mut app, &import_key(18));
    assert_eq!(first["terminal"]["kind"], "committed-live");
    let counts = project_import_counts(&app);
    app.project_set_ppqn(&json!({
        "old_ppqn": 960,
        "new_ppqn": 480,
        "policy": "exact",
    }))
    .expect("unrelated project edit");
    let revision_after_edit = app.project_info()["revision"].clone();
    assert_ne!(revision_after_edit, first["terminal"]["revision"]);

    targeted_retry(&mut app, &view, 18);
    let second = wait_job(&mut app, &import_key(18));
    assert_eq!(second["terminal"]["kind"], "committed-live");
    assert_eq!(second["terminal"]["reused"], true);
    assert_eq!(
        second["terminal"]["asset_id"], first["terminal"]["asset_id"],
        "idempotent replay keeps the original asset identity"
    );
    assert_eq!(
        second["terminal"]["source_id"], first["terminal"]["source_id"],
        "idempotent replay keeps the original source identity"
    );
    assert_eq!(project_import_counts(&app), counts);
    assert_eq!(app.project_info()["revision"], revision_after_edit);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}

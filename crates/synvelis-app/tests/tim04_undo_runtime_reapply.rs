//! TIM-04 undo/redo runtime re-apply oracles (synvelis#128).
//!
//! These tests drive the production `syn.project.undo` /
//! `syn.project.redo` op path. Byte application is observed through the
//! fixture plugin's independent restore/lifecycle logs, not through receipt
//! self-reporting alone.

mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

use ruviform_ui::BackendReport;
use serde_json::Value;
use synvelis_app::{ProductPlugin, SessionRoutingEngine, SynvelisApp, compose_routing_engine};
use synvelis_player::driver::PumpPolicy;
use synvelis_project::{PluginStateOutcome, ProjectOp, StateCaptureQuality};
use synvelis_workspace::EnginePort;

use common::tim04_plugin_state::{
    INITIAL_BYTES, LifecycleLog, RestoreFaults, RestoreLog, STATE_BYTES, TEST_PARAMS, TestFactory,
    compose_and_activate, insert_processor, republish_manifest_with, scratch, session_config,
};

struct UndoFixture {
    root: PathBuf,
    bundle: PathBuf,
    app: SynvelisApp,
    processor: synvelis_project::ProcessorId,
    restored: RestoreLog,
    lifecycle: LifecycleLog,
    create_count: Arc<AtomicUsize>,
}

fn new_fixture(name: &str, faults: RestoreFaults) -> UndoFixture {
    let root = scratch(name);
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04-undo"))
        .unwrap();
    let processor = insert_processor(&mut app);
    let restored: RestoreLog = Arc::new(Mutex::new(Vec::new()));
    let lifecycle: LifecycleLog = Arc::new(Mutex::new(Vec::new()));
    let create_count = Arc::new(AtomicUsize::new(0));
    compose_and_activate(
        &mut app,
        &root,
        TestFactory {
            create_count: Arc::clone(&create_count),
            restored: Arc::clone(&restored),
            lifecycle: Arc::clone(&lifecycle),
            faults,
        },
    );
    let info = app.project_save().unwrap();
    assert_eq!(info["plugin_state"]["status"], "published");
    UndoFixture {
        root,
        bundle,
        app,
        processor,
        restored,
        lifecycle,
        create_count,
    }
}

fn factory(fixture: &UndoFixture, faults: RestoreFaults) -> TestFactory {
    TestFactory {
        create_count: Arc::clone(&fixture.create_count),
        restored: Arc::clone(&fixture.restored),
        lifecycle: Arc::clone(&fixture.lifecycle),
        faults,
    }
}

fn attach_bare_engine(app: &mut SynvelisApp, root: &std::path::Path) {
    app.attach_routing_engine(SessionRoutingEngine::new(session_config(
        root.join("media"),
    )));
}

fn reattach_fixture_engine(fixture: &mut UndoFixture, faults: RestoreFaults) {
    let factory = factory(fixture, faults);
    let root = fixture.root.clone();
    let mut engine = compose_routing_engine(
        &mut fixture.app,
        session_config(root.join("media")),
        vec![ProductPlugin {
            factory: Box::new(factory),
            params: TEST_PARAMS.to_vec(),
        }],
    );
    let revision = fixture.app.workspace().session().revision();
    engine.on_project_revision(fixture.app.workspace().session().project(), revision);
    engine.run(2, PumpPolicy::Every(1)).unwrap();
}

/// Replaces the fixture's processing-time `BestEffort` manifest with one
/// exact-eligible manifest carrying identical state bytes, then uses a
/// no-capture save of unchanged content to re-scan that visible candidate
/// into the live provenance. This constructs the exact-eligible saved-state
/// fixture required by D02 without editing immutable bytes in place.
fn republish_exact_and_reannotate(fixture: &mut UndoFixture, faults: RestoreFaults) {
    let exact_name = republish_manifest_with(&fixture.bundle, |manifest| {
        for entry in &mut manifest.entries {
            if let PluginStateOutcome::Captured { quality, .. } = &mut entry.outcome {
                *quality = StateCaptureQuality::Coordinated;
            }
        }
    });
    let manifests = fixture.bundle.join("plugin-state").join("manifests");
    for entry in fs::read_dir(&manifests).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().and_then(|name| name.to_str()) != Some(exact_name.as_str()) {
            fs::remove_file(path).unwrap();
        }
    }
    attach_bare_engine(&mut fixture.app, &fixture.root);
    let info = fixture.app.project_save().unwrap();
    assert_eq!(info["plugin_state"]["status"], "not_captured");
    reattach_fixture_engine(fixture, faults);
}

fn remove_processor(fixture: &mut UndoFixture) {
    let session = fixture.app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::RemoveProcessor {
                processor_id: fixture.processor,
            },
            session.revision(),
        )
        .unwrap();
}

fn undo_receipt(app: &SynvelisApp) -> Value {
    app.project_info()["plugin_state_undo_restore"].clone()
}

fn assert_applied_receipt(receipt: &Value, operation: &str) {
    assert_eq!(receipt["operation"], operation, "receipt: {receipt}");
    assert_eq!(receipt["content_outcome"], "applied");
    assert!(
        receipt["before_revision"].as_u64().unwrap() < receipt["after_revision"].as_u64().unwrap(),
        "receipt revisions: {receipt}"
    );
    assert_eq!(receipt["recreation"]["kind"], "recreation_observed");
    let restore = &receipt["state_restore"];
    assert_eq!(restore["operation"], operation, "receipt: {receipt}");
    assert_eq!(restore["selection"], "selected", "receipt: {receipt}");
    assert_eq!(
        restore["admission"], "standard_planned",
        "receipt: {receipt}"
    );
    assert_eq!(restore["execution"], "applied", "receipt: {receipt}");
    assert_eq!(restore["verdict"], "restored", "receipt: {receipt}");
    assert_eq!(restore["records"][0]["outcome"], "applied");
    assert_eq!(restore["records"][0]["capture_quality"], "coordinated");
    assert_eq!(restore["records"][0]["parameter_enumeration"], "current");
    assert_eq!(restore["atomicity"], "non_atomic_rollback_unavailable");
}

fn assert_restored_exact_bytes(fixture: &UndoFixture) {
    let restored = fixture.restored.lock().unwrap();
    assert!(
        restored.iter().any(|bytes| bytes == STATE_BYTES),
        "independent restore log did not observe exact saved bytes: {restored:?}"
    );
    assert!(
        restored.iter().all(|bytes| bytes != INITIAL_BYTES),
        "fresh-instance bytes were treated as restore evidence: {restored:?}"
    );
}

fn assert_restore_lifecycle(fixture: &UndoFixture) {
    let events = fixture.lifecycle.lock().unwrap();
    let restore = events
        .iter()
        .position(|event| *event == "restore_state")
        .expect("restore_state missing");
    assert!(
        restore >= 2,
        "restore lacks stop/deactivate prefix: {events:?}"
    );
    assert_eq!(
        events[restore - 2..],
        [
            "stop_processing",
            "deactivate",
            "restore_state",
            "enumerate_parameters",
            "activate",
            "start_processing"
        ],
        "independent lifecycle order: {events:?}"
    );
}

fn emit_oracle_evidence(case: &str, fixture: &UndoFixture, receipt: &Value, oracle: &Value) {
    let restored = fixture.restored.lock().unwrap();
    let lifecycle = fixture.lifecycle.lock().unwrap();
    let exact_hits = restored
        .iter()
        .filter(|bytes| bytes.as_slice() == STATE_BYTES)
        .count();
    let restored_payloads = restored
        .iter()
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .collect::<Vec<_>>();
    let evidence = serde_json::json!({
        "event": "tim04_undo_oracle",
        "case": case,
        "observed": {
            "operation": receipt["operation"],
            "before_revision": receipt["before_revision"],
            "after_revision": receipt["after_revision"],
            "before_generation": receipt["before_generation"],
            "after_generation": receipt["after_generation"],
            "recreation": receipt["recreation"],
            "restore_call_count": restored.len(),
            "exact_state_byte_hits": exact_hits,
            "restored_payloads": restored_payloads,
            "lifecycle_events": *lifecycle,
            "create_count": fixture.create_count.load(std::sync::atomic::Ordering::Relaxed),
        },
        "oracle": oracle,
        "receipt": receipt,
    });
    println!("TIM04_UNDO_EVIDENCE {evidence}");
}

#[test]
fn d01_no_recreation_undo_does_not_reapply() {
    let mut fixture = new_fixture("d01", RestoreFaults::empty());
    republish_exact_and_reannotate(&mut fixture, RestoreFaults::empty());
    let before_creates = fixture
        .create_count
        .load(std::sync::atomic::Ordering::Relaxed);
    let session = fixture.app.workspace_mut().session_mut();
    session
        .apply(
            ProjectOp::SetProjectName {
                name: "d01-renamed".into(),
            },
            session.revision(),
        )
        .unwrap();
    fixture.restored.lock().unwrap().clear();

    let result = fixture.app.op_project_undo().unwrap();
    assert_eq!(result["undone"], true);
    assert_eq!(
        result.as_object().unwrap().len(),
        1,
        "boolean wire compatibility"
    );
    let receipt = undo_receipt(&fixture.app);
    assert_eq!(receipt["operation"], "undo");
    assert_eq!(receipt["recreation"]["kind"], "no_recreation_observed");
    assert_eq!(receipt["state_restore"]["verdict"], "no_op");
    assert_eq!(receipt["state_restore"]["failure_reason"], "no_recreation");
    let transition = &receipt["endpoint_transitions"][0];
    assert!(transition["before"].is_object(), "receipt: {receipt}");
    assert_eq!(
        transition["before"], transition["after"],
        "receipt: {receipt}"
    );
    assert!(fixture.restored.lock().unwrap().is_empty());
    assert_eq!(
        fixture
            .create_count
            .load(std::sync::atomic::Ordering::Relaxed),
        before_creates,
        "parameter/content-only undo instantiated a plugin"
    );
    emit_oracle_evidence(
        "D01",
        &fixture,
        &receipt,
        &serde_json::json!({"positive_control": "endpoint identity and create count unchanged"}),
    );
}

#[test]
fn d02_undo_recreation_reapplies_exact_bytes() {
    let mut fixture = new_fixture("d02-undo", RestoreFaults::empty());
    republish_exact_and_reannotate(&mut fixture, RestoreFaults::empty());
    fixture.restored.lock().unwrap().clear();
    fixture.lifecycle.lock().unwrap().clear();
    remove_processor(&mut fixture);

    let result = fixture.app.op_project_undo().unwrap();
    assert_eq!(result["undone"], true);
    let receipt = undo_receipt(&fixture.app);
    assert_applied_receipt(&receipt, "undo");
    assert!(receipt["endpoint_transitions"][0]["before"].is_null());
    assert!(receipt["endpoint_transitions"][0]["after"].is_object());
    assert_ne!(
        receipt["before_generation"], receipt["after_generation"],
        "runtime replacement generation evidence missing: {receipt}"
    );
    assert_restored_exact_bytes(&fixture);
    assert_restore_lifecycle(&fixture);
    emit_oracle_evidence(
        "D02-undo",
        &fixture,
        &receipt,
        &serde_json::json!({"byte_control": "independent restore log exact hit"}),
    );
}

#[test]
fn d02_redo_recreation_reapplies_exact_bytes() {
    let root = scratch("d02-redo");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04-redo"))
        .unwrap();
    let restored: RestoreLog = Arc::new(Mutex::new(Vec::new()));
    let lifecycle: LifecycleLog = Arc::new(Mutex::new(Vec::new()));
    let create_count = Arc::new(AtomicUsize::new(0));
    let faults = RestoreFaults::empty();
    let make_factory = || TestFactory {
        create_count: Arc::clone(&create_count),
        restored: Arc::clone(&restored),
        lifecycle: Arc::clone(&lifecycle),
        faults,
    };
    let mut engine = compose_and_activate(&mut app, &root, make_factory());
    let processor = insert_processor(&mut app);
    let inserted_revision = app.workspace().session().revision();
    engine.on_project_revision(app.workspace().session().project(), inserted_revision);
    engine.run(2, PumpPolicy::Every(1)).unwrap();
    let info = app.project_save().unwrap();
    assert_eq!(info["plugin_state"]["status"], "published");
    let mut fixture = UndoFixture {
        root,
        bundle,
        app,
        processor,
        restored,
        lifecycle,
        create_count,
    };
    republish_exact_and_reannotate(&mut fixture, faults);
    fixture.restored.lock().unwrap().clear();
    fixture.lifecycle.lock().unwrap().clear();

    let undone = fixture.app.op_project_undo().unwrap();
    assert_eq!(undone["undone"], true);
    assert!(fixture.restored.lock().unwrap().is_empty());
    let redone = fixture.app.op_project_redo().unwrap();
    assert_eq!(redone["redone"], true);
    let receipt = undo_receipt(&fixture.app);
    assert_applied_receipt(&receipt, "redo");
    assert!(receipt["endpoint_transitions"][0]["before"].is_null());
    assert!(receipt["endpoint_transitions"][0]["after"].is_object());
    assert_restored_exact_bytes(&fixture);
    assert_restore_lifecycle(&fixture);
    emit_oracle_evidence(
        "D02-redo",
        &fixture,
        &receipt,
        &serde_json::json!({"byte_control": "independent restore log exact hit"}),
    );
}

#[test]
fn d04_ambiguous_manifest_is_fail_closed_without_bytes() {
    let mut fixture = new_fixture("d04", RestoreFaults::empty());
    republish_exact_and_reannotate(&mut fixture, RestoreFaults::empty());
    republish_manifest_with(&fixture.bundle, |_manifest| {});
    attach_bare_engine(&mut fixture.app, &fixture.root.clone());
    let info = fixture.app.project_save().unwrap();
    assert_eq!(info["plugin_state"]["status"], "not_captured");
    reattach_fixture_engine(&mut fixture, RestoreFaults::empty());
    fixture.restored.lock().unwrap().clear();
    remove_processor(&mut fixture);

    let result = fixture.app.op_project_undo().unwrap();
    assert_eq!(result["undone"], true);
    let receipt = undo_receipt(&fixture.app);
    assert_eq!(receipt["recreation"]["kind"], "recreation_observed");
    assert_eq!(receipt["state_restore"]["verdict"], "failed");
    assert_eq!(
        receipt["state_restore"]["selection"],
        "invalid_or_ambiguous"
    );
    assert_eq!(
        receipt["state_restore"]["failure_reason"], "undo_redo_manifest_ambiguous",
        "receipt: {receipt}"
    );
    assert!(fixture.restored.lock().unwrap().is_empty());
    emit_oracle_evidence(
        "D04",
        &fixture,
        &receipt,
        &serde_json::json!({"fault": "two valid correlated manifests", "ordering_guessed": false}),
    );
}

fn blob_path(fixture: &UndoFixture) -> PathBuf {
    fs::read_dir(fixture.bundle.join("plugin-state").join("blobs"))
        .unwrap()
        .next()
        .expect("one blob")
        .unwrap()
        .path()
}

fn assert_blob_pre_execution_failure(
    fixture: &UndoFixture,
    receipt: &Value,
    reason: &str,
    kind: &str,
) {
    assert_eq!(
        receipt["state_restore"]["verdict"], "failed",
        "receipt: {receipt}"
    );
    assert_eq!(
        receipt["state_restore"]["failure_reason"], reason,
        "receipt: {receipt}"
    );
    assert_eq!(
        receipt["state_restore"]["records"][0]["outcome"],
        "pre_execution_skipped"
    );
    assert!(
        receipt["state_restore"]["failure_causes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cause| cause["kind"] == "pre_execution"
                && cause["outcome"]["outcome"] == "failed"
                && cause["outcome"]["kind"] == kind),
        "exact {kind} cause missing: {receipt}"
    );
    assert!(fixture.restored.lock().unwrap().is_empty());
}

#[test]
fn d05_missing_blob_is_fail_closed_without_bytes() {
    let mut fixture = new_fixture("d05-missing", RestoreFaults::empty());
    republish_exact_and_reannotate(&mut fixture, RestoreFaults::empty());
    let path = blob_path(&fixture);
    let pre_fault_read_exact = fs::read(&path).unwrap() == STATE_BYTES;
    assert!(pre_fault_read_exact);
    fs::remove_file(path).unwrap();
    fixture.restored.lock().unwrap().clear();
    remove_processor(&mut fixture);

    let result = fixture.app.op_project_undo().unwrap();
    assert_eq!(result["undone"], true);
    let receipt = undo_receipt(&fixture.app);
    assert_blob_pre_execution_failure(&fixture, &receipt, "blob_missing", "missing");
    emit_oracle_evidence(
        "D05-missing",
        &fixture,
        &receipt,
        &serde_json::json!({"pre_fault_read_exact": pre_fault_read_exact, "fault": "blob file removed"}),
    );
}

#[test]
fn d05_corrupt_blob_is_fail_closed_without_bytes() {
    let mut fixture = new_fixture("d05-corrupt", RestoreFaults::empty());
    republish_exact_and_reannotate(&mut fixture, RestoreFaults::empty());
    let path = blob_path(&fixture);
    let pre_fault_read_exact = fs::read(&path).unwrap() == STATE_BYTES;
    assert!(pre_fault_read_exact);
    fs::write(path, b"corrupt-bytes").unwrap();
    fixture.restored.lock().unwrap().clear();
    remove_processor(&mut fixture);

    let result = fixture.app.op_project_undo().unwrap();
    assert_eq!(result["undone"], true);
    let receipt = undo_receipt(&fixture.app);
    assert_blob_pre_execution_failure(&fixture, &receipt, "blob_corrupt", "corrupt");
    emit_oracle_evidence(
        "D05-corrupt",
        &fixture,
        &receipt,
        &serde_json::json!({"pre_fault_read_exact": pre_fault_read_exact, "fault": "blob bytes overwritten"}),
    );
}

#[test]
fn d08_reenumerate_failure_stops_after_byte_application() {
    let mut faults = RestoreFaults::empty();
    faults.insert(RestoreFaults::FAIL_ENUMERATE_AFTER_RESTORE);
    let mut fixture = new_fixture("d08", faults);
    republish_exact_and_reannotate(&mut fixture, faults);
    fixture.restored.lock().unwrap().clear();
    fixture.lifecycle.lock().unwrap().clear();
    remove_processor(&mut fixture);

    let result = fixture.app.op_project_undo().unwrap();
    assert_eq!(result["undone"], true);
    let receipt = undo_receipt(&fixture.app);
    assert_eq!(receipt["content_outcome"], "applied");
    assert_eq!(
        receipt["state_restore"]["verdict"], "failed",
        "receipt: {receipt}"
    );
    assert_eq!(
        receipt["state_restore"]["failure_reason"],
        "lifecycle_failed"
    );
    let record = &receipt["state_restore"]["records"][0];
    assert_eq!(record["outcome"], "failed");
    assert_eq!(record["lifecycle_stage"], "reenumerate_parameters");
    assert_eq!(record["rollback"], "unavailable");
    assert_restored_exact_bytes(&fixture);
    let events = fixture.lifecycle.lock().unwrap().clone();
    let restore = events
        .iter()
        .position(|event| *event == "restore_state")
        .unwrap();
    assert_eq!(
        events[restore - 2..],
        [
            "stop_processing",
            "deactivate",
            "restore_state",
            "enumerate_parameters"
        ],
        "fault lifecycle prefix: {events:?}"
    );
    assert_eq!(
        events.iter().filter(|event| **event == "activate").count(),
        1,
        "only the fresh instance's initial activation may appear: {events:?}"
    );
    emit_oracle_evidence(
        "D08",
        &fixture,
        &receipt,
        &serde_json::json!({"fault": "enumerate_parameters error after restore_state", "activate_after_restore": false}),
    );
}

//! TIM-04 (issue #128): plugin-state snapshot consistency — quality
//! classification, content-addressed store, save/restore receipts,
//! Strict fail-closed, indeterminate publish reconciliation and
//! copy-restore quality preservation, all over mock ports/stores.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use synvelis_project::plugin_state::{
    PLUGIN_STATE_SCHEMA_VERSION, PluginStateRebindReason, PluginStateRestoreAdmissionFailure,
    PluginStateStoreOperation, PluginStateStorePublishEffect, plugin_state_manifest_name,
};
use synvelis_project::store::InMemoryStore;
use synvelis_project::*;

// ── Fixtures ─────────────────────────────────────────────────────

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0), "p"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn cmd(c: &ProjectController, op: ProjectOp) -> Command<ProjectOp> {
    Command {
        expected_revision: c.live_revision(),
        op,
    }
}

/// Adds a track and one processor with `binding`; returns its id.
fn add_processor(c: &mut ProjectController, name: &str, binding: ProcessorBinding) -> ProcessorId {
    c.apply(cmd(c, ProjectOp::AddTrack { name: name.into() }))
        .unwrap();
    let track = *c.live().tracks.keys().next_back().unwrap();
    c.apply(cmd(c, ProjectOp::AddTrackStrip { track_id: track }))
        .unwrap();
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    c.apply(cmd(
        c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: name.into(),
            binding,
            sidechain_input: false,
        },
    ))
    .unwrap();
    *c.live().routing.processors.keys().next_back().unwrap()
}

fn plugin_ref(name: &str) -> PluginRef {
    PluginRef {
        descriptor: format!("vendor.{name}"),
        version: "1.0.0".into(),
        capability_revision: 7,
    }
}

fn resolved(name: &str) -> ProcessorBinding {
    ProcessorBinding::Resolved(plugin_ref(name))
}

fn binding_for(reference: &PluginRef) -> PluginStateBinding {
    PluginStateBinding {
        descriptor: reference.descriptor.clone(),
        version: reference.version.clone(),
        capability_revision: reference.capability_revision,
        host_runtime_instance: "mock-host".into(),
        graph_generation: 3,
    }
}

/// Restore call log shared between port and assertions.
type RestoredLog = Rc<RefCell<Vec<(ProcessorId, Vec<u8>)>>>;

/// Scripted port: per-processor capture results, restore outcomes
/// and a call log proving which processors the session asked.
#[derive(Default)]
struct MockPort {
    bindings: BTreeMap<ProcessorId, PluginStateBinding>,
    captures: BTreeMap<ProcessorId, Result<PluginStateCapture, PluginStateCaptureError>>,
    restore_error: BTreeMap<ProcessorId, PluginStateCaptureError>,
    calls: Rc<RefCell<Vec<String>>>,
    restored: RestoredLog,
}

impl MockPort {
    fn capture_ok(blob: &[u8], quality: StateCaptureQuality) -> PluginStateCapture {
        Self::capture_ok_with_dependencies(
            blob,
            quality,
            PluginStateExternalDependencyEvidence::SelfContained,
        )
    }

    fn capture_ok_with_dependencies(
        blob: &[u8],
        quality: StateCaptureQuality,
        external_dependencies: PluginStateExternalDependencyEvidence,
    ) -> PluginStateCapture {
        PluginStateCapture {
            blob: blob.to_vec(),
            achieved: quality,
            observation: CaptureObservation {
                processing: quality == StateCaptureQuality::BestEffort,
                stable_boundary: quality != StateCaptureQuality::BestEffort,
            },
            detail: None,
            external_dependencies,
        }
    }

    fn bind_all(&mut self, project: &Project, ids: &[ProcessorId]) {
        for id in ids {
            let Some(processor) = project.routing.processors.get(id) else {
                continue;
            };
            if let ProcessorBinding::Resolved(reference) = &processor.binding {
                self.bindings.insert(*id, binding_for(reference));
            }
        }
    }
}

impl PluginStatePort for MockPort {
    fn describe(&self, processor: ProcessorId) -> Option<PluginStateBinding> {
        self.bindings.get(&processor).cloned()
    }

    fn capture(
        &mut self,
        processor: ProcessorId,
        _mode: CaptureMode,
    ) -> Result<PluginStateCapture, PluginStateCaptureError> {
        self.calls.borrow_mut().push(format!("capture:{processor}"));
        self.captures
            .get(&processor)
            .cloned()
            .unwrap_or_else(|| Ok(Self::capture_ok(b"state", StateCaptureQuality::Coordinated)))
    }

    fn restore(
        &mut self,
        processor: ProcessorId,
        bytes: &[u8],
    ) -> Result<(), PluginStateCaptureError> {
        self.calls.borrow_mut().push(format!("restore:{processor}"));
        if let Some(error) = self.restore_error.get(&processor) {
            return Err(error.clone());
        }
        self.restored.borrow_mut().push((processor, bytes.to_vec()));
        Ok(())
    }
}

fn save_request(c: &ProjectController, policy: StateQualityPolicy) -> PluginStateSaveRequest<'_> {
    PluginStateSaveRequest {
        project: c.live(),
        project_revision: c.live_revision().0,
        project_head: c.saved().map(|s| s.head.clone()),
        mode: CaptureMode::Coordinated,
        policy,
        stored_at: "2026-11-09T00:00:00Z".into(),
    }
}

fn restore_request(
    c: &ProjectController,
    manifest: Option<String>,
) -> PluginStateRestoreRequest<'_> {
    PluginStateRestoreRequest {
        manifest,
        project: c.live(),
    }
}

fn read_published_manifest<S: PluginStateStore>(store: &S, name: &str) -> PluginStateManifest {
    let bytes = store.read_manifest(name).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn republish_manifest<S: PluginStateStore>(
    store: &mut S,
    manifest: &PluginStateManifest,
) -> String {
    let bytes = serde_json::to_vec(manifest).unwrap();
    store.save_manifest(&bytes).unwrap()
}

fn dependency_reference(processor: ProcessorId) -> PluginExternalAssetRef {
    PluginExternalAssetRef {
        processor,
        kind: PluginExternalAssetKind::Preset,
        locator: "factory/preset-a".into(),
    }
}

fn referenced_dependency(
    processor: ProcessorId,
    pin: PluginExternalAssetPin,
) -> PluginStateExternalDependencyEvidence {
    PluginStateExternalDependencyEvidence::Referenced {
        assets: vec![PluginExternalAssetPinEvidence {
            reference: dependency_reference(processor),
            pin,
        }],
    }
}

fn save_memory_fixture(
    blob: &[u8],
) -> (
    ProjectController,
    ProcessorId,
    PluginStateSession<MockPort, InMemoryPluginStateStore>,
    String,
) {
    let (c, processor, port) = captured_matrix_fixture(blob, StateCaptureQuality::Coordinated);
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    (c, processor, session, receipt.manifest_name.unwrap())
}

fn strict_admission_failures(error: &PluginStateError) -> &[PluginStateRestoreAdmissionFailure] {
    let PluginStateError::RestoreAdmissionRejected { failures, .. } = error else {
        panic!("expected RestoreAdmissionRejected, got {error:?}");
    };
    failures
}

fn assert_strict_admission_failure(
    error: &PluginStateError,
    expected: impl Fn(&PluginStateRestoreAdmissionFailure) -> bool,
) {
    let failures = strict_admission_failures(error);
    assert!(
        failures.iter().any(expected),
        "expected admission failure kind missing from {failures:?}"
    );
}

/// Store wrapper injecting publish-effect faults while delegating
/// to a real inner store — exercises the session's reconcile paths.
struct FaultStore {
    inner: InMemoryPluginStateStore,
    /// `Some(true)` = publish then report Indeterminate;
    /// `Some(false)` = report Indeterminate without publishing.
    manifest_indeterminate: Option<bool>,
    blob_indeterminate: Option<bool>,
}

impl FaultStore {
    fn new() -> Self {
        Self {
            inner: InMemoryPluginStateStore::new(),
            manifest_indeterminate: None,
            blob_indeterminate: None,
        }
    }
}

impl PluginStateStore for FaultStore {
    fn publish_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError> {
        self.inner.publish_manifest(bytes)
    }

    fn update_head(&mut self, name: &str) -> Result<(), PluginStateStoreError> {
        self.inner.update_head(name)
    }

    fn save_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError> {
        match self.manifest_indeterminate {
            Some(true) => {
                // Publish for real, then report the effect as
                // undetermined — the session must reconcile by
                // HEAD readback.
                self.inner.save_manifest(bytes)?;
                Err(PluginStateStoreError::Indeterminate {
                    operation: PluginStateStoreOperation::HeadUpdate,
                })
            }
            Some(false) => Err(PluginStateStoreError::Indeterminate {
                operation: PluginStateStoreOperation::HeadUpdate,
            }),
            None => self.inner.save_manifest(bytes),
        }
    }

    fn head(&self) -> Result<Option<String>, PluginStateStoreError> {
        self.inner.head()
    }

    fn read_manifest(&self, name: &str) -> Result<Vec<u8>, PluginStateStoreError> {
        PluginStateStore::read_manifest(&self.inner, name)
    }

    fn put_blob(
        &mut self,
        digest: &ContentDigest,
        bytes: &[u8],
    ) -> Result<(), PluginStateStoreError> {
        match self.blob_indeterminate {
            Some(publish) => {
                if publish {
                    self.inner.put_blob(digest, bytes)?;
                }
                Err(PluginStateStoreError::Indeterminate {
                    operation: PluginStateStoreOperation::BlobPublish,
                })
            }
            None => self.inner.put_blob(digest, bytes),
        }
    }

    fn read_blob(&self, digest: &ContentDigest) -> Result<Vec<u8>, PluginStateStoreError> {
        PluginStateStore::read_blob(&self.inner, digest)
    }
}

// ── Permission-denial matrix store ───────────────────────────────

fn injected_permission_denied(operation: PluginStateStoreOperation) -> PluginStateStoreError {
    let effect = match operation {
        PluginStateStoreOperation::BlobPublish
        | PluginStateStoreOperation::ManifestPublish
        | PluginStateStoreOperation::HeadUpdate => PluginStateStorePublishEffect::NotPublished,
        PluginStateStoreOperation::HeadRead
        | PluginStateStoreOperation::ManifestRead
        | PluginStateStoreOperation::BlobRead => PluginStateStorePublishEffect::NotApplicable,
    };
    PluginStateStoreError::PermissionDenied {
        operation,
        effect,
        detail: format!("deterministic fault injection at {operation}"),
    }
}

/// Deterministic store-boundary fault seam for the permission
/// matrix. Unlike an OS permission probe, every denial is injected
/// before the denied write takes effect; the indeterminate cases
/// separately control whether the bytes/HEAD effect was applied.
/// The store keeps its objects in memory so tests can inspect the
/// exact manifest/blob set without filesystem or OS-account
/// dependencies.
struct MatrixStore {
    manifests: BTreeMap<String, Vec<u8>>,
    blobs: BTreeMap<String, Vec<u8>>,
    head_name: Option<String>,
    denied: BTreeSet<PluginStateStoreOperation>,
    denied_after_successes: BTreeMap<PluginStateStoreOperation, u64>,
    calls: Rc<RefCell<Vec<PluginStateStoreOperation>>>,
    blob_indeterminate: Option<bool>,
    head_indeterminate: Option<bool>,
}

impl MatrixStore {
    fn new() -> Self {
        Self {
            manifests: BTreeMap::new(),
            blobs: BTreeMap::new(),
            head_name: None,
            denied: BTreeSet::new(),
            denied_after_successes: BTreeMap::new(),
            calls: Rc::new(RefCell::new(Vec::new())),
            blob_indeterminate: None,
            head_indeterminate: None,
        }
    }

    fn deny(&mut self, operation: PluginStateStoreOperation) {
        self.denied.insert(operation);
    }

    fn deny_after_successes(&mut self, operation: PluginStateStoreOperation, successes: u64) {
        self.denied_after_successes.insert(operation, successes);
    }

    fn denied_now(&self, operation: PluginStateStoreOperation) -> bool {
        let prior_calls = self
            .calls
            .borrow()
            .iter()
            .filter(|called| **called == operation)
            .count() as u64;
        self.denied.contains(&operation)
            || self
                .denied_after_successes
                .get(&operation)
                .is_some_and(|successes| prior_calls >= *successes)
    }

    fn check(&mut self, operation: PluginStateStoreOperation) -> Result<(), PluginStateStoreError> {
        let denied = self.denied_now(operation);
        self.calls.borrow_mut().push(operation);
        if denied {
            return Err(injected_permission_denied(operation));
        }
        Ok(())
    }

    fn manifest_set(&self) -> BTreeMap<String, Vec<u8>> {
        self.manifests.clone()
    }

    fn blob_set(&self) -> BTreeMap<String, Vec<u8>> {
        self.blobs.clone()
    }

    fn immutable_copy(&self) -> Self {
        Self {
            manifests: self.manifests.clone(),
            blobs: self.blobs.clone(),
            head_name: self.head_name.clone(),
            denied: BTreeSet::new(),
            denied_after_successes: BTreeMap::new(),
            calls: Rc::new(RefCell::new(Vec::new())),
            blob_indeterminate: None,
            head_indeterminate: None,
        }
    }
}

impl PluginStateStore for MatrixStore {
    fn publish_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError> {
        self.check(PluginStateStoreOperation::ManifestPublish)?;
        let name = plugin_state_manifest_name(bytes);
        self.manifests.insert(name.clone(), bytes.to_vec());
        Ok(name)
    }

    fn update_head(&mut self, name: &str) -> Result<(), PluginStateStoreError> {
        self.check(PluginStateStoreOperation::HeadUpdate)?;
        if !is_manifest_name(name) {
            return Err(PluginStateStoreError::Failed(format!(
                "invalid manifest name {name:?}"
            )));
        }
        self.head_name = Some(name.to_owned());
        Ok(())
    }

    fn save_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError> {
        // Direct denial is an admission-control failure injected
        // before any write. This is deliberate: the protection
        // oracle must not depend on whether a real OS happens to
        // deny a rename early or late. Partial effects are covered
        // by the separate indeterminate injection below.
        if self
            .denied
            .contains(&PluginStateStoreOperation::ManifestPublish)
        {
            self.calls
                .borrow_mut()
                .push(PluginStateStoreOperation::ManifestPublish);
            return Err(injected_permission_denied(
                PluginStateStoreOperation::ManifestPublish,
            ));
        }
        if self.denied.contains(&PluginStateStoreOperation::HeadUpdate) {
            self.calls
                .borrow_mut()
                .push(PluginStateStoreOperation::HeadUpdate);
            return Err(injected_permission_denied(
                PluginStateStoreOperation::HeadUpdate,
            ));
        }

        self.calls
            .borrow_mut()
            .push(PluginStateStoreOperation::ManifestPublish);
        let name = plugin_state_manifest_name(bytes);
        self.manifests.insert(name.clone(), bytes.to_vec());
        self.calls
            .borrow_mut()
            .push(PluginStateStoreOperation::HeadUpdate);
        if let Some(applied) = self.head_indeterminate {
            if applied {
                self.head_name = Some(name.clone());
            }
            return Err(PluginStateStoreError::Indeterminate {
                operation: PluginStateStoreOperation::HeadUpdate,
            });
        }
        self.head_name = Some(name.clone());
        Ok(name)
    }

    fn head(&self) -> Result<Option<String>, PluginStateStoreError> {
        let denied = self.denied_now(PluginStateStoreOperation::HeadRead);
        self.calls
            .borrow_mut()
            .push(PluginStateStoreOperation::HeadRead);
        if denied {
            return Err(injected_permission_denied(
                PluginStateStoreOperation::HeadRead,
            ));
        }
        Ok(self.head_name.clone())
    }

    fn read_manifest(&self, name: &str) -> Result<Vec<u8>, PluginStateStoreError> {
        let denied = self.denied_now(PluginStateStoreOperation::ManifestRead);
        self.calls
            .borrow_mut()
            .push(PluginStateStoreOperation::ManifestRead);
        if denied {
            return Err(injected_permission_denied(
                PluginStateStoreOperation::ManifestRead,
            ));
        }
        if !is_manifest_name(name) {
            return Err(PluginStateStoreError::Failed(format!(
                "invalid manifest name {name:?}"
            )));
        }
        self.manifests
            .get(name)
            .cloned()
            .ok_or(PluginStateStoreError::NotFound)
    }

    fn put_blob(
        &mut self,
        digest: &ContentDigest,
        bytes: &[u8],
    ) -> Result<(), PluginStateStoreError> {
        self.check(PluginStateStoreOperation::BlobPublish)?;
        if let Some(applied) = self.blob_indeterminate {
            if applied {
                self.blobs.insert(digest_hex(digest), bytes.to_vec());
            }
            return Err(PluginStateStoreError::Indeterminate {
                operation: PluginStateStoreOperation::BlobPublish,
            });
        }
        self.blobs.insert(digest_hex(digest), bytes.to_vec());
        Ok(())
    }

    fn read_blob(&self, digest: &ContentDigest) -> Result<Vec<u8>, PluginStateStoreError> {
        let denied = self.denied_now(PluginStateStoreOperation::BlobRead);
        self.calls
            .borrow_mut()
            .push(PluginStateStoreOperation::BlobRead);
        if denied {
            return Err(injected_permission_denied(
                PluginStateStoreOperation::BlobRead,
            ));
        }
        self.blobs
            .get(&digest_hex(digest))
            .cloned()
            .ok_or(PluginStateStoreError::NotFound)
    }
}

fn captured_matrix_fixture(
    blob: &[u8],
    quality: StateCaptureQuality,
) -> (ProjectController, ProcessorId, MockPort) {
    let mut c = controller();
    let processor = add_processor(&mut c, "matrix", resolved("matrix"));
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[processor]);
    port.captures
        .insert(processor, Ok(MockPort::capture_ok(blob, quality)));
    (c, processor, port)
}

fn save_matrix_fixture(
    blob: &[u8],
) -> (
    ProjectController,
    ProcessorId,
    PluginStateSession<MockPort, MatrixStore>,
) {
    let (c, processor, port) = captured_matrix_fixture(blob, StateCaptureQuality::Coordinated);
    let mut session = PluginStateSession::new(port, MatrixStore::new());
    session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    (c, processor, session)
}

// ── Save: quality classes & policy ───────────────────────────────

#[test]
fn stores_enumerate_immutable_manifests_after_head_advances() {
    let first = br#"{"schema_version":1,"generation":"first"}"#.to_vec();
    let second = br#"{"schema_version":1,"generation":"second"}"#.to_vec();

    let mut memory = InMemoryPluginStateStore::default();
    let first_name = memory.save_manifest(&first).unwrap();
    let second_name = memory.save_manifest(&second).unwrap();
    assert_eq!(
        memory.head().unwrap().as_deref(),
        Some(second_name.as_str())
    );
    let names = PluginStateStore::manifest_names(&memory).unwrap();
    let mut expected = vec![first_name.clone(), second_name.clone()];
    expected.sort_unstable();
    assert_eq!(names, expected);
    assert_eq!(
        PluginStateStore::read_manifest(&memory, &first_name).unwrap(),
        first
    );

    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("synvelis-plugin-state-list-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut directory = DirectoryPluginStateStore::create(&root).unwrap();
    directory.save_manifest(&first).unwrap();
    directory.save_manifest(&second).unwrap();
    assert_eq!(PluginStateStore::manifest_names(&directory).unwrap(), names);
    assert_eq!(
        PluginStateStore::read_manifest(&directory, &first_name).unwrap(),
        first
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn bundle_plugin_state_read_view_is_lazy_and_sees_later_verified_publication() {
    use synvelis_project::store::DirectoryBundleStore;

    let root = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-plugin-state-read-view-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let bundle = DirectoryBundleStore::create(&root).unwrap();
    let read = bundle.plugin_state_read_view();
    assert!(!root.join("plugin-state").exists());

    let bytes = b"authored state";
    let digest = ContentDigest::sha256(bytes);
    assert!(matches!(
        PluginStateStore::read_blob(&read, &digest),
        Err(PluginStateStoreError::NotFound)
    ));
    assert!(!root.join("plugin-state").exists());

    // The composition may keep this view for the process lifetime; it
    // must see state written later by a separate trusted bundle writer.
    let mut writer = bundle.plugin_state_store().unwrap();
    writer.put_blob(&digest, bytes).unwrap();
    assert_eq!(read.read_blob_bounded(&digest, bytes.len()).unwrap(), bytes);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn standard_save_records_all_quality_classes_and_publishes() {
    let mut c = controller();
    let coord = add_processor(&mut c, "coord", resolved("coord"));
    let quiet = add_processor(&mut c, "quiet", resolved("quiet"));
    let best = add_processor(&mut c, "best", resolved("best"));
    let unsup = add_processor(&mut c, "unsup", resolved("unsup"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[coord, quiet, best, unsup]);
    port.captures.insert(
        coord,
        Ok(MockPort::capture_ok(
            b"c-state",
            StateCaptureQuality::Coordinated,
        )),
    );
    port.captures.insert(
        quiet,
        Ok(MockPort::capture_ok(
            b"q-state",
            StateCaptureQuality::Quiescent,
        )),
    );
    port.captures.insert(
        best,
        Ok(MockPort::capture_ok(
            b"b-state",
            StateCaptureQuality::BestEffort,
        )),
    );
    port.captures
        .insert(unsup, Err(PluginStateCaptureError::Unsupported));

    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();

    assert_eq!(receipt.summary.processors, 4);
    assert_eq!(receipt.summary.exact, 2);
    assert_eq!(receipt.summary.degraded, 1);
    assert_eq!(receipt.summary.unsupported, 1);
    assert_eq!(receipt.summary.failed, 0);
    assert!(!receipt.summary.exact_eligible());
    assert!(!receipt.reconciled);
    assert_eq!(receipt.records.len(), 4);
    // Records carry binding + revision + stored_at evidence.
    for record in &receipt.records {
        assert!(record.binding.is_some());
        assert_eq!(record.project_revision, c.live_revision().0);
        assert_eq!(record.stored_at, "2026-11-09T00:00:00Z");
    }
    // HEAD points at the published manifest; blobs are content-addressed.
    let name = receipt.manifest_name.clone().unwrap();
    assert_eq!(session.store().head().unwrap(), Some(name.clone()));
    let manifest_bytes = PluginStateStore::read_manifest(session.store(), &name).unwrap();
    let manifest: PluginStateManifest = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(manifest.schema_version, PLUGIN_STATE_SCHEMA_VERSION);
    assert_eq!(manifest.project_revision, c.live_revision().0);
    assert_eq!(
        receipt.manifest_digest,
        Some(ContentDigest::sha256(&manifest_bytes))
    );
    // Unsupported record has no blob reference.
    let unsup_record = receipt
        .records
        .iter()
        .find(|r| r.processor_id == unsup)
        .unwrap();
    assert!(matches!(
        unsup_record.outcome,
        PluginStateOutcome::Unsupported
    ));
}

#[test]
fn strict_save_rejects_degraded_and_publishes_nothing() {
    let mut c = controller();
    let coord = add_processor(&mut c, "coord", resolved("coord"));
    let best = add_processor(&mut c, "best", resolved("best"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[coord, best]);
    port.captures.insert(
        best,
        Ok(MockPort::capture_ok(b"b", StateCaptureQuality::BestEffort)),
    );

    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let error = session
        .save(&save_request(&c, StateQualityPolicy::Strict))
        .unwrap_err();
    match error {
        PluginStateError::QualityRejected { summary } => {
            assert_eq!(summary.degraded, 1);
            assert!(!summary.exact_eligible());
        }
        other => panic!("expected QualityRejected, got {other}"),
    }
    // Nothing published: no HEAD, no manifests, no blobs.
    assert_eq!(session.store().head().unwrap(), None);
}

#[test]
fn quality_summary_requires_consistent_counts_and_expected_coverage() {
    let exact_two = PluginStateQualitySummary {
        processors: 2,
        exact: 2,
        degraded: 0,
        unsupported: 0,
        failed: 0,
    };
    assert!(exact_two.exact_eligible());
    assert!(exact_two.exact_eligible_for_processors(2));
    assert!(!exact_two.exact_eligible_for_processors(1));

    let missing_coverage = PluginStateQualitySummary {
        processors: 2,
        exact: 1,
        degraded: 0,
        unsupported: 0,
        failed: 0,
    };
    assert!(!missing_coverage.internally_consistent());
    assert!(!missing_coverage.exact_eligible());

    let vacuous = PluginStateQualitySummary {
        processors: 0,
        exact: 0,
        degraded: 0,
        unsupported: 0,
        failed: 0,
    };
    assert!(vacuous.exact_eligible());
    assert!(vacuous.exact_eligible_for_processors(0));
    assert!(!vacuous.exact_eligible_for_processors(1));
}

#[test]
fn strict_save_accepts_exact_quality() {
    let mut c = controller();
    let coord = add_processor(&mut c, "coord", resolved("coord"));
    let quiet = add_processor(&mut c, "quiet", resolved("quiet"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[coord, quiet]);

    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Strict))
        .unwrap();
    assert!(receipt.summary.exact_eligible());
    assert!(receipt.manifest_name.is_some());
}

#[test]
fn typed_failures_record_without_blobs() {
    let mut c = controller();
    let crash = add_processor(&mut c, "crash", resolved("crash"));
    let timeout = add_processor(&mut c, "timeout", resolved("timeout"));
    let denied = add_processor(&mut c, "denied", resolved("denied"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[crash, timeout, denied]);
    for (id, kind) in [
        (crash, PluginStateFailureKind::Crashed),
        (timeout, PluginStateFailureKind::Timeout),
        (denied, PluginStateFailureKind::PermissionDenied),
    ] {
        port.captures
            .insert(id, Err(PluginStateCaptureError::Failed(kind)));
    }

    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    assert_eq!(receipt.summary.failed, 3);
    for record in &receipt.records {
        let PluginStateOutcome::Failed { kind } = record.outcome else {
            panic!("expected Failed outcome");
        };
        assert!(
            [
                PluginStateFailureKind::Crashed,
                PluginStateFailureKind::Timeout,
                PluginStateFailureKind::PermissionDenied
            ]
            .contains(&kind)
        );
    }
    // Strict rejects the same evidence.
    let error = session
        .save(&save_request(&c, StateQualityPolicy::Strict))
        .unwrap_err();
    assert!(matches!(error, PluginStateError::QualityRejected { .. }));
}

#[test]
fn unresolved_binding_and_missing_instance_fail_unavailable_without_port_call() {
    let mut c = controller();
    add_processor(
        &mut c,
        "missing",
        ProcessorBinding::Unresolved {
            descriptor: "vendor.gone".into(),
        },
    );
    add_processor(&mut c, "noinst", resolved("noinst"));

    let port = MockPort::default();
    let calls = Rc::clone(&port.calls);
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    assert_eq!(receipt.summary.failed, 2);
    for record in &receipt.records {
        assert!(matches!(
            record.outcome,
            PluginStateOutcome::Failed {
                kind: PluginStateFailureKind::Unavailable
            }
        ));
        // No live instance was described — no binding evidence.
        assert!(record.binding.is_none());
    }
    let calls = calls.borrow();
    // Neither processor reached the port's capture — there is no
    // live instance to ask (unresolved binding / unknown instance).
    assert!(calls.iter().all(|c| !c.starts_with("capture:")));
}

// ── Restore ──────────────────────────────────────────────────────

#[test]
fn restore_roundtrip_restores_captured_and_reports_rest() {
    let mut c = controller();
    let a = add_processor(&mut c, "a", resolved("a"));
    let b = add_processor(&mut c, "b", resolved("b"));
    let unsup = add_processor(&mut c, "u", resolved("u"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[a, b, unsup]);
    port.captures
        .insert(unsup, Err(PluginStateCaptureError::Unsupported));
    let restored = Rc::clone(&port.restored);

    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let name = receipt.manifest_name.unwrap();

    // Mutate the "plugin" state, then restore from HEAD.
    let restore = session.restore(&restore_request(&c, None)).unwrap();
    assert_eq!(restore.manifest_name, name);
    assert_eq!(restore.records.len(), 3);
    for record in &restore.records {
        match record.processor_id {
            p if p == unsup => assert!(matches!(
                record.outcome,
                PluginStateRestoreOutcome::Unsupported
            )),
            _ => assert!(matches!(
                record.outcome,
                PluginStateRestoreOutcome::Restored
            )),
        }
    }
    // Both captured blobs reached the port verbatim.
    let restored = restored.borrow();
    assert_eq!(restored.len(), 2);
    assert!(restored.iter().all(|(_, b)| b == b"state"));
}

#[test]
fn restore_detects_blob_corruption_and_missing_blob() {
    let mut c = controller();
    let a = add_processor(&mut c, "a", resolved("a"));
    let b = add_processor(&mut c, "b", resolved("b"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[a, b]);
    port.captures.insert(
        a,
        Ok(MockPort::capture_ok(
            b"aaa",
            StateCaptureQuality::Coordinated,
        )),
    );
    port.captures.insert(
        b,
        Ok(MockPort::capture_ok(
            b"bbb",
            StateCaptureQuality::Coordinated,
        )),
    );

    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();

    // Tamper: overwrite a's blob bytes in the store's inner map via
    // a second store sharing nothing — instead corrupt through the
    // public surface: delete is impossible, so rebuild a store with
    // tampered bytes by hand using the manifest's digest.
    let manifest_name = session.store().head().unwrap().unwrap();
    let manifest_bytes = PluginStateStore::read_manifest(session.store(), &manifest_name).unwrap();
    let manifest: PluginStateManifest = serde_json::from_slice(&manifest_bytes).unwrap();
    let a_digest = manifest
        .entries
        .iter()
        .find(|e| e.processor_id == a)
        .map(|e| match e.outcome {
            PluginStateOutcome::Captured { blob_digest, .. } => blob_digest,
            _ => panic!(),
        })
        .unwrap();
    // b's blob intentionally absent → Missing (no digest lookup needed).

    // Corrupt store: same manifest, wrong blob bytes for a, absent for b.
    let mut corrupt = InMemoryPluginStateStore::new();
    corrupt.save_manifest(&manifest_bytes).unwrap();
    corrupt.put_blob(&a_digest, b"tampered").unwrap();
    // b's blob intentionally absent → Missing.

    // Swap the session's store: build a fresh session over the same port.
    let (port, _) = session.into_parts();
    let mut session2 = PluginStateSession::new(port, corrupt);
    let receipt = session2
        .restore(&PluginStateRestoreRequest {
            manifest: Some(manifest_name),
            project: c.live(),
        })
        .unwrap();
    let a_out = receipt
        .records
        .iter()
        .find(|r| r.processor_id == a)
        .unwrap();
    let b_out = receipt
        .records
        .iter()
        .find(|r| r.processor_id == b)
        .unwrap();
    assert!(matches!(
        a_out.outcome,
        PluginStateRestoreOutcome::Failed {
            kind: PluginStateFailureKind::Corrupt
        }
    ));
    assert!(matches!(
        b_out.outcome,
        PluginStateRestoreOutcome::Failed {
            kind: PluginStateFailureKind::Missing
        }
    ));
    // The port's restore log stays empty — corrupt/missing blobs are
    // rejected before the plugin sees any bytes.
    let (port, _) = session2.into_parts();
    assert!(port.restored.borrow().is_empty());
}

#[test]
fn restore_reports_missing_states_for_processors_absent_from_manifest() {
    let mut c = controller();
    let a = add_processor(&mut c, "a", resolved("a"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[a]);
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();

    // Add a second processor after the save — it is absent from the
    // manifest and must be reported, not skipped.
    let b = add_processor(&mut c, "b", resolved("b"));
    let receipt = session.restore(&restore_request(&c, None)).unwrap();
    assert_eq!(receipt.missing_states, vec![b]);
}

#[test]
fn copy_restore_preserves_records_quality_and_digests() {
    let mut c = controller();
    let a = add_processor(&mut c, "a", resolved("a"));
    let best = add_processor(&mut c, "b", resolved("b"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[a, best]);
    port.captures.insert(
        best,
        Ok(MockPort::capture_ok(
            b"degraded",
            StateCaptureQuality::BestEffort,
        )),
    );
    let restored = Rc::clone(&port.restored);

    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let name = receipt.manifest_name.clone().unwrap();

    // "Copy restore": clone the whole store (immutable bytes) into a
    // fresh session — records, quality and digests must be
    // identical (undo/history/copy-restore quality preservation).
    let store_copy = session.store().clone();
    let (port, _) = session.into_parts();
    let mut session2 = PluginStateSession::new(port, store_copy);
    let receipt2 = session2
        .restore(&PluginStateRestoreRequest {
            manifest: Some(name),
            project: c.live(),
        })
        .unwrap();
    assert_eq!(receipt2.manifest_digest, receipt.manifest_digest.unwrap());
    assert_eq!(receipt2.records.len(), 2);
    assert!(
        receipt2
            .records
            .iter()
            .all(|r| matches!(r.outcome, PluginStateRestoreOutcome::Restored))
    );
    assert_eq!(restored.borrow().len(), 2);
}

#[test]
fn ordered_save_manifest_roundtrip_assigns_monotonic_scoped_keys() {
    let (c, _processor, port) =
        captured_matrix_fixture(b"same-state", StateCaptureQuality::Coordinated);
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let first = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let second = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let first_name = first.manifest_name.unwrap();
    let second_name = second.manifest_name.unwrap();
    assert_ne!(first_name, second_name);

    for (name, expected) in [(&first_name, 1_u64), (&second_name, 2_u64)] {
        let bytes = PluginStateStore::read_manifest(session.store(), name).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["ordering_key"], serde_json::json!(expected));
        let manifest = parse_plugin_state_manifest(&bytes).unwrap();
        assert_eq!(
            manifest.ordering_key.map(|key| key.sequence().get()),
            Some(expected)
        );
        assert_eq!(manifest.schema_version, PLUGIN_STATE_SCHEMA_VERSION);
    }
}

#[test]
fn legacy_unordered_and_ordered_schema_v1_both_restore() {
    let (c, processor, port) =
        captured_matrix_fixture(b"legacy-compatible", StateCaptureQuality::Coordinated);
    let mut setup = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = setup
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let ordered_name = receipt.manifest_name.unwrap();
    let ordered_bytes = PluginStateStore::read_manifest(setup.store(), &ordered_name).unwrap();
    let (_port, base_store) = setup.into_parts();

    let mut legacy_json: serde_json::Value = serde_json::from_slice(&ordered_bytes).unwrap();
    let object = legacy_json.as_object_mut().unwrap();
    object.remove("ordering_key");
    for entry in legacy_json["entries"].as_array_mut().unwrap() {
        entry
            .as_object_mut()
            .unwrap()
            .remove("external_dependencies");
    }
    let legacy_bytes = serde_json::to_vec(&legacy_json).unwrap();
    let mut store = base_store.clone();
    let legacy_name = store.save_manifest(&legacy_bytes).unwrap();

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[processor]);
    let mut session = PluginStateSession::new(port, store);
    for (name, expected_key, expected_evidence) in [
        (
            ordered_name,
            true,
            PluginStateExternalDependencyEvidence::SelfContained,
        ),
        (
            legacy_name,
            false,
            PluginStateExternalDependencyEvidence::Unknown,
        ),
    ] {
        let receipt = session
            .restore(&restore_request(&c, Some(name.clone())))
            .unwrap();
        assert_eq!(receipt.records.len(), 1);
        assert_eq!(receipt.records[0].external_dependencies, expected_evidence);
        let bytes = PluginStateStore::read_manifest(session.store(), &name).unwrap();
        let manifest = parse_plugin_state_manifest(&bytes).unwrap();
        assert_eq!(manifest.ordering_key.is_some(), expected_key);
    }
}

#[test]
fn ordering_allocation_scopes_by_project_revision_and_rejects_visible_poison() {
    let (c, _processor, port) =
        captured_matrix_fixture(b"scoped-state", StateCaptureQuality::Coordinated);
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let first = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap()
        .manifest_name
        .unwrap();
    let first_bytes = PluginStateStore::read_manifest(session.store(), &first).unwrap();

    let (_port, mut store) = session.into_parts();
    let mut other_revision: serde_json::Value = serde_json::from_slice(&first_bytes).unwrap();
    other_revision["project_revision"] = serde_json::json!(c.live_revision().0 + 1);
    other_revision["ordering_key"] = serde_json::json!(9);
    store
        .save_manifest(&serde_json::to_vec(&other_revision).unwrap())
        .unwrap();
    let mut port = MockPort::default();
    let processor = *c.live().routing.processors.keys().next().unwrap();
    port.bind_all(c.live(), &[processor]);
    port.captures.insert(
        processor,
        Ok(MockPort::capture_ok(
            b"scoped-state",
            StateCaptureQuality::Coordinated,
        )),
    );
    let mut session = PluginStateSession::new(port, store);
    let second = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap()
        .manifest_name
        .unwrap();
    let second_bytes = PluginStateStore::read_manifest(session.store(), &second).unwrap();
    let second_json: serde_json::Value = serde_json::from_slice(&second_bytes).unwrap();
    assert_eq!(second_json["ordering_key"], serde_json::json!(2));

    let (_port, mut poisoned_store) = session.into_parts();
    poisoned_store.save_manifest(b"not json").unwrap();
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[processor]);
    port.captures.insert(
        processor,
        Ok(MockPort::capture_ok(
            b"scoped-state",
            StateCaptureQuality::Coordinated,
        )),
    );
    let mut session = PluginStateSession::new(port, poisoned_store);
    let error = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap_err();
    assert!(
        matches!(error, PluginStateError::Manifest(ref detail) if detail.contains("parse")),
        "{error:?}"
    );
}

#[test]
fn old_schema_v1_reader_rejects_ordered_bytes_without_data_loss() {
    #[derive(Debug, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct OldReaderManifest {
        schema_version: u32,
        project_id: ProjectId,
        project_revision: u64,
        #[serde(default)]
        project_head: Option<String>,
        entries: Vec<PluginStateRecord>,
    }

    let (c, _processor, port) =
        captured_matrix_fixture(b"old-reader", StateCaptureQuality::Coordinated);
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let name = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap()
        .manifest_name
        .unwrap();
    let ordered_bytes = PluginStateStore::read_manifest(session.store(), &name).unwrap();
    let error = serde_json::from_slice::<OldReaderManifest>(&ordered_bytes).unwrap_err();
    assert!(
        error.to_string().contains("unknown field `ordering_key`"),
        "{error}"
    );

    let mut legacy: serde_json::Value = serde_json::from_slice(&ordered_bytes).unwrap();
    legacy.as_object_mut().unwrap().remove("ordering_key");
    let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
    let decoded = serde_json::from_slice::<OldReaderManifest>(&legacy_bytes).unwrap();
    assert_eq!(decoded.schema_version, PLUGIN_STATE_SCHEMA_VERSION);
    assert_eq!(decoded.project_id, c.live().project_id);
    assert_eq!(decoded.project_revision, c.live_revision().0);
    assert_eq!(decoded.project_head, None);
    assert_eq!(decoded.entries.len(), 1);
}

#[test]
fn malformed_ordering_metadata_is_rejected_before_restore() {
    let (c, processor, port) =
        captured_matrix_fixture(b"ordered-state", StateCaptureQuality::Coordinated);
    let mut setup = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = setup
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let ordered_name = receipt.manifest_name.unwrap();
    let ordered_bytes = PluginStateStore::read_manifest(setup.store(), &ordered_name).unwrap();
    let (_port, base_store) = setup.into_parts();
    let ordered_text = String::from_utf8(ordered_bytes).unwrap();
    assert!(ordered_text.contains("\"ordering_key\":1"));

    for replacement in ["0", "\"text\"", "null"] {
        let altered_text = ordered_text.replace(
            "\"ordering_key\":1",
            &format!("\"ordering_key\":{replacement}"),
        );
        let mut store = base_store.clone();
        let altered_name = store.save_manifest(altered_text.as_bytes()).unwrap();
        let mut port = MockPort::default();
        port.bind_all(c.live(), &[processor]);
        let restored = Rc::clone(&port.restored);
        let mut session = PluginStateSession::new(port, store);
        let error = session
            .restore(&restore_request(&c, Some(altered_name)))
            .unwrap_err();
        assert!(
            matches!(error, PluginStateError::Manifest(ref detail) if detail.contains("parse")),
            "{error:?} for replacement {replacement}"
        );
        assert!(restored.borrow().is_empty());
    }
}

// ── Restore admission ────────────────────────────────────────────

#[test]
fn strict_restore_rejects_non_exact_quality_before_any_restore() {
    fn strict_error_for_capture(
        capture: Result<PluginStateCapture, PluginStateCaptureError>,
    ) -> (PluginStateError, RestoredLog) {
        let mut c = controller();
        let processor = add_processor(&mut c, "quality", resolved("quality"));
        let mut port = MockPort::default();
        port.bind_all(c.live(), &[processor]);
        port.captures.insert(processor, capture);
        let restored = Rc::clone(&port.restored);
        let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
        session
            .save(&save_request(&c, StateQualityPolicy::Standard))
            .unwrap();
        let error = session
            .restore_with_policy(&restore_request(&c, None), StateQualityPolicy::Strict)
            .unwrap_err();
        (error, restored)
    }

    let (error, restored) = strict_error_for_capture(Ok(MockPort::capture_ok(
        b"degraded",
        StateCaptureQuality::BestEffort,
    )));
    assert_strict_admission_failure(&error, |failure| {
        matches!(failure, PluginStateRestoreAdmissionFailure::Degraded { .. })
    });
    assert!(restored.borrow().is_empty());

    let (error, restored) = strict_error_for_capture(Err(PluginStateCaptureError::Unsupported));
    assert_strict_admission_failure(&error, |failure| {
        matches!(
            failure,
            PluginStateRestoreAdmissionFailure::Unsupported { .. }
        )
    });
    assert!(restored.borrow().is_empty());

    let (error, restored) = strict_error_for_capture(Err(PluginStateCaptureError::Failed(
        PluginStateFailureKind::CaptureFailed,
    )));
    assert_strict_admission_failure(&error, |failure| {
        matches!(failure, PluginStateRestoreAdmissionFailure::Failed { .. })
    });
    assert!(restored.borrow().is_empty());
}

#[test]
fn strict_restore_rejects_coverage_count_and_duplicate_inconsistency_before_mutation() {
    // A processor added after capture is missing live coverage.
    let mut c = controller();
    let a = add_processor(&mut c, "a", resolved("a"));
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[a]);
    let restored = Rc::clone(&port.restored);
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let missing = add_processor(&mut c, "missing", resolved("missing"));

    let error = session
        .restore_with_policy(&restore_request(&c, None), StateQualityPolicy::Strict)
        .unwrap_err();
    assert_strict_admission_failure(&error, |failure| {
        matches!(
            failure,
            PluginStateRestoreAdmissionFailure::MissingLiveCoverage { processor_id }
                if *processor_id == missing
        )
    });
    assert_strict_admission_failure(&error, |failure| {
        matches!(
            failure,
            PluginStateRestoreAdmissionFailure::CoverageCountMismatch {
                records: 1,
                distinct_processors: 1,
                live_processors: 2,
            }
        )
    });
    assert!(restored.borrow().is_empty());

    // Two records for `a` cannot masquerade as coverage of `b` merely
    // because the total record count equals the live processor count.
    let mut c = controller();
    let a = add_processor(&mut c, "a", resolved("a"));
    let b = add_processor(&mut c, "b", resolved("b"));
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[a, b]);
    let restored = Rc::clone(&port.restored);
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let original_name = receipt.manifest_name.unwrap();

    let (port, mut store) = session.into_parts();
    let mut manifest = read_published_manifest(&store, &original_name);
    let a_record = manifest
        .entries
        .iter()
        .find(|entry| entry.processor_id == a)
        .cloned()
        .unwrap();
    manifest.entries = vec![a_record.clone(), a_record];
    let duplicate_name = republish_manifest(&mut store, &manifest);
    let mut session = PluginStateSession::new(port, store);

    let error = session
        .restore_with_policy(
            &restore_request(&c, Some(duplicate_name)),
            StateQualityPolicy::Strict,
        )
        .unwrap_err();
    assert_strict_admission_failure(&error, |failure| {
        matches!(
            failure,
            PluginStateRestoreAdmissionFailure::DuplicateProcessorRecord { processor_id }
                if *processor_id == a
        )
    });
    assert_strict_admission_failure(&error, |failure| {
        matches!(
            failure,
            PluginStateRestoreAdmissionFailure::MissingLiveCoverage { processor_id }
                if *processor_id == b
        )
    });
    assert_strict_admission_failure(&error, |failure| {
        matches!(
            failure,
            PluginStateRestoreAdmissionFailure::CoverageCountMismatch {
                records: 2,
                distinct_processors: 1,
                live_processors: 2,
            }
        )
    });
    assert!(restored.borrow().is_empty());
}

#[test]
fn external_dependency_evidence_schema_v1_roundtrip_and_absence_is_unknown() {
    let processor = ProcessorId::new(71);
    let pinned = referenced_dependency(
        processor,
        PluginExternalAssetPin::Pinned {
            digest: ContentDigest::sha256(b"preset-a"),
        },
    );
    for evidence in [
        PluginStateExternalDependencyEvidence::Unknown,
        PluginStateExternalDependencyEvidence::SelfContained,
        pinned,
        referenced_dependency(processor, PluginExternalAssetPin::Unpinned),
    ] {
        let record = PluginStateRecord {
            processor_id: processor,
            binding: None,
            project_revision: 1,
            stored_at: "fixture".into(),
            outcome: PluginStateOutcome::Captured {
                quality: StateCaptureQuality::Coordinated,
                blob_digest: ContentDigest::sha256(b"state"),
                blob_len: 5,
            },
            external_dependencies: evidence.clone(),
            detail: None,
        };
        let json = serde_json::to_value(&record).unwrap();
        if evidence.is_unknown() {
            assert!(json.get("external_dependencies").is_none());
        } else {
            assert!(json["external_dependencies"].is_object());
        }
        let decoded: PluginStateRecord = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(decoded.external_dependencies, evidence);

        let mut legacy = json;
        legacy
            .as_object_mut()
            .unwrap()
            .remove("external_dependencies");
        let decoded_legacy: PluginStateRecord = serde_json::from_value(legacy).unwrap();
        assert_eq!(
            decoded_legacy.external_dependencies,
            PluginStateExternalDependencyEvidence::Unknown
        );
    }
}

#[test]
fn strict_restore_rejects_non_exact_external_dependency_before_any_restore() {
    fn assert_rejected(
        make_evidence: impl Fn(ProcessorId) -> PluginStateExternalDependencyEvidence,
        expected_reason: PluginStateExternalDependencyNonExact,
    ) {
        let mut c = controller();
        let uncertain = add_processor(&mut c, "uncertain", resolved("uncertain"));
        let exact = add_processor(&mut c, "exact", resolved("exact"));
        let mut port = MockPort::default();
        port.bind_all(c.live(), &[uncertain, exact]);
        let evidence = make_evidence(uncertain);
        port.captures.insert(
            uncertain,
            Ok(MockPort::capture_ok_with_dependencies(
                b"uncertain-state",
                StateCaptureQuality::Coordinated,
                evidence,
            )),
        );
        let restored = Rc::clone(&port.restored);
        let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
        session
            .save(&save_request(&c, StateQualityPolicy::Standard))
            .unwrap();

        let error = session
            .restore_with_policy(&restore_request(&c, None), StateQualityPolicy::Strict)
            .unwrap_err();
        assert_strict_admission_failure(&error, |failure| {
            matches!(
                failure,
                PluginStateRestoreAdmissionFailure::ExternalDependency {
                    processor_id,
                    reason,
                } if *processor_id == uncertain && *reason == expected_reason
            )
        });
        assert!(restored.borrow().is_empty());
    }

    assert_rejected(
        |_| PluginStateExternalDependencyEvidence::Unknown,
        PluginStateExternalDependencyNonExact::EvidenceUnknown,
    );
    assert_rejected(
        |_| PluginStateExternalDependencyEvidence::Referenced { assets: vec![] },
        PluginStateExternalDependencyNonExact::EmptyInventory,
    );
    for (pin, reason) in [
        (
            PluginExternalAssetPin::Unknown,
            PluginStateExternalDependencyNonExact::AssetPinUnknown,
        ),
        (
            PluginExternalAssetPin::Unpinned,
            PluginStateExternalDependencyNonExact::AssetUnpinned,
        ),
        (
            PluginExternalAssetPin::Live,
            PluginStateExternalDependencyNonExact::AssetLive,
        ),
        (
            PluginExternalAssetPin::Unresolvable,
            PluginStateExternalDependencyNonExact::AssetUnresolvable,
        ),
    ] {
        assert_rejected(|processor| referenced_dependency(processor, pin), reason);
    }
}

#[test]
fn strict_restore_accepts_pinned_inventory_and_restores_verified_bytes() {
    let mut c = controller();
    let processor = add_processor(&mut c, "pinned", resolved("pinned"));
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[processor]);
    port.captures.insert(
        processor,
        Ok(MockPort::capture_ok_with_dependencies(
            b"pinned-state",
            StateCaptureQuality::Coordinated,
            referenced_dependency(
                processor,
                PluginExternalAssetPin::Pinned {
                    digest: ContentDigest::sha256(b"preset-a"),
                },
            ),
        )),
    );
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();

    let receipt = session
        .restore_with_policy(&restore_request(&c, None), StateQualityPolicy::Strict)
        .unwrap();
    assert!(matches!(
        receipt.records[0].outcome,
        PluginStateRestoreOutcome::Restored
    ));
    assert_eq!(session.port().restored.borrow()[0].1, b"pinned-state");
}

#[test]
fn standard_restore_continues_non_exact_dependency_with_typed_receipt() {
    let mut c = controller();
    let processor = add_processor(&mut c, "unpinned", resolved("unpinned"));
    let evidence = referenced_dependency(processor, PluginExternalAssetPin::Unpinned);
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[processor]);
    port.captures.insert(
        processor,
        Ok(MockPort::capture_ok_with_dependencies(
            b"unpinned-state",
            StateCaptureQuality::Coordinated,
            evidence.clone(),
        )),
    );
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();

    let receipt = session.restore(&restore_request(&c, None)).unwrap();
    assert!(matches!(
        receipt.records[0].outcome,
        PluginStateRestoreOutcome::Restored
    ));
    assert_eq!(receipt.records[0].external_dependencies, evidence);
    assert!(!receipt.records[0].external_dependencies.exact_eligible());
    assert_eq!(session.port().restored.borrow()[0].1, b"unpinned-state");
}

#[test]
fn legacy_manifest_without_dependency_evidence_is_unknown_in_strict_and_standard() {
    let (c, processor, session, original_name) = save_memory_fixture(b"legacy-state");
    let restored = Rc::clone(&session.port().restored);
    let (port, mut store) = session.into_parts();
    let original_bytes = PluginStateStore::read_manifest(&store, &original_name).unwrap();
    let mut legacy_json: serde_json::Value = serde_json::from_slice(&original_bytes).unwrap();
    for entry in legacy_json["entries"].as_array_mut().unwrap() {
        entry
            .as_object_mut()
            .unwrap()
            .remove("external_dependencies");
    }
    let legacy_bytes = serde_json::to_vec(&legacy_json).unwrap();
    let legacy_name = store.save_manifest(&legacy_bytes).unwrap();
    let mut session = PluginStateSession::new(port, store);
    let request = restore_request(&c, Some(legacy_name));

    let error = session
        .restore_with_policy(&request, StateQualityPolicy::Strict)
        .unwrap_err();
    assert_strict_admission_failure(&error, |failure| {
        matches!(
            failure,
            PluginStateRestoreAdmissionFailure::ExternalDependency {
                processor_id: id,
                reason: PluginStateExternalDependencyNonExact::EvidenceUnknown,
            } if *id == processor
        )
    });
    assert!(restored.borrow().is_empty());

    let receipt = session.restore(&request).unwrap();
    assert!(matches!(
        receipt.records[0].outcome,
        PluginStateRestoreOutcome::Restored
    ));
    assert_eq!(
        receipt.records[0].external_dependencies,
        PluginStateExternalDependencyEvidence::Unknown
    );
    assert_eq!(restored.borrow()[0].1, b"legacy-state");
}

#[test]
fn strict_restore_accepts_exact_identity_and_ignores_volatile_runtime_identity() {
    let (c, processor, mut session, _) = save_memory_fixture(b"exact-state");
    {
        let live = session.port_mut().bindings.get_mut(&processor).unwrap();
        live.host_runtime_instance = "restarted-host".into();
        live.graph_generation = 99;
    }

    let receipt = session
        .restore_with_policy(&restore_request(&c, None), StateQualityPolicy::Strict)
        .unwrap();
    assert!(matches!(
        receipt.records[0].outcome,
        PluginStateRestoreOutcome::Restored
    ));
    assert_eq!(session.port().restored.borrow()[0].1, b"exact-state");
}

fn assert_needs_rebind(
    receipt: &PluginStateRestoreReceipt,
    processor_id: ProcessorId,
    reason: PluginStateRebindReason,
) {
    let record = receipt
        .records
        .iter()
        .find(|record| record.processor_id == processor_id)
        .unwrap();
    assert!(
        matches!(
            record.outcome,
            PluginStateRestoreOutcome::NeedsRebind { reason: actual } if actual == reason
        ),
        "expected NeedsRebind::{reason:?}, got {:?}",
        record.outcome
    );
}

#[test]
fn standard_restore_identity_admission_is_fail_closed_per_record() {
    // A captured record without binding evidence is inadmissible.
    let (c, processor, session, original_name) = save_memory_fixture(b"state");
    let restored = Rc::clone(&session.port().restored);
    let (port, mut store) = session.into_parts();
    let mut manifest = read_published_manifest(&store, &original_name);
    manifest.entries[0].binding = None;
    let altered_name = republish_manifest(&mut store, &manifest);
    let mut session = PluginStateSession::new(port, store);
    let receipt = session
        .restore(&restore_request(&c, Some(altered_name)))
        .unwrap();
    assert_needs_rebind(
        &receipt,
        processor,
        PluginStateRebindReason::MissingCapturedBinding,
    );
    assert!(restored.borrow().is_empty());

    // A record naming a semantic processor absent from the current
    // project is a removed processor, not a substitution candidate.
    let (c, processor, session, original_name) = save_memory_fixture(b"state");
    let restored = Rc::clone(&session.port().restored);
    let (port, mut store) = session.into_parts();
    let mut manifest = read_published_manifest(&store, &original_name);
    let removed = ProcessorId::new(999_999);
    manifest.entries[0].processor_id = removed;
    let altered_name = republish_manifest(&mut store, &manifest);
    let mut session = PluginStateSession::new(port, store);
    let receipt = session
        .restore(&restore_request(&c, Some(altered_name)))
        .unwrap();
    assert_needs_rebind(&receipt, removed, PluginStateRebindReason::ProcessorRemoved);
    assert!(restored.borrow().is_empty());
    assert_eq!(receipt.missing_states, vec![processor]);

    // An unresolved project binding is fail-closed even if a port
    // binding still exists.
    let (mut c, processor, mut session, _) = save_memory_fixture(b"state");
    let restored = Rc::clone(&session.port().restored);
    c.apply(cmd(
        &c,
        ProjectOp::SetProcessorBinding {
            processor_id: processor,
            binding: ProcessorBinding::Unresolved {
                descriptor: "vendor.state".into(),
            },
        },
    ))
    .unwrap();
    let receipt = session.restore(&restore_request(&c, None)).unwrap();
    assert_needs_rebind(
        &receipt,
        processor,
        PluginStateRebindReason::ProjectBindingUnresolved,
    );
    assert!(restored.borrow().is_empty());

    // No live port binding means there is no instance whose identity
    // can be admitted.
    let (c, processor, mut session, _) = save_memory_fixture(b"state");
    let restored = Rc::clone(&session.port().restored);
    session.port_mut().bindings.remove(&processor);
    let receipt = session.restore(&restore_request(&c, None)).unwrap();
    assert_needs_rebind(
        &receipt,
        processor,
        PluginStateRebindReason::LiveBindingAbsent,
    );
    assert!(restored.borrow().is_empty());
}

#[test]
fn standard_restore_detects_each_stable_identity_mismatch_before_blob_bytes() {
    for (field, reason) in [
        ("descriptor", PluginStateRebindReason::DescriptorMismatch),
        ("version", PluginStateRebindReason::VersionMismatch),
        (
            "capability",
            PluginStateRebindReason::CapabilityRevisionMismatch,
        ),
    ] {
        let (c, processor, mut session, _) = save_memory_fixture(b"state");
        let restored = Rc::clone(&session.port().restored);
        {
            let live = session.port_mut().bindings.get_mut(&processor).unwrap();
            match field {
                "descriptor" => live.descriptor = "vendor.other".into(),
                "version" => live.version = "2.0.0".into(),
                "capability" => live.capability_revision = 8,
                _ => unreachable!(),
            }
        }
        let receipt = session.restore(&restore_request(&c, None)).unwrap();
        assert_needs_rebind(&receipt, processor, reason);
        assert!(
            restored.borrow().is_empty(),
            "{field} mismatch applied bytes"
        );
    }

    // The project binding is independently authoritative: mutating
    // only it, while the live binding still matches the capture, is
    // enough to reject restore.
    let (mut c, processor, mut session, _) = save_memory_fixture(b"state");
    let restored = Rc::clone(&session.port().restored);
    let ProcessorBinding::Resolved(mut changed) =
        c.live().routing.processors[&processor].binding.clone()
    else {
        panic!("fixture binding must be resolved");
    };
    changed.version = "2.0.0".into();
    c.apply(cmd(
        &c,
        ProjectOp::SetProcessorBinding {
            processor_id: processor,
            binding: ProcessorBinding::Resolved(changed),
        },
    ))
    .unwrap();
    let receipt = session.restore(&restore_request(&c, None)).unwrap();
    assert_needs_rebind(
        &receipt,
        processor,
        PluginStateRebindReason::VersionMismatch,
    );
    assert!(restored.borrow().is_empty());
}

#[test]
fn rebind_blocks_bytes_until_original_identity_matches_again() {
    let mut c = controller();
    let original_ref = plugin_ref("a");
    let processor = add_processor(
        &mut c,
        "a",
        ProcessorBinding::Resolved(original_ref.clone()),
    );
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[processor]);
    let restored = Rc::clone(&port.restored);
    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();

    // Rebind the same semantic processor to plugin B. Both the
    // authored project binding and the live port binding change, so
    // captured A-state must not reach B.
    let replacement_ref = PluginRef {
        descriptor: "vendor.b".into(),
        version: "1.0.0".into(),
        capability_revision: 7,
    };
    c.apply(cmd(
        &c,
        ProjectOp::SetProcessorBinding {
            processor_id: processor,
            binding: ProcessorBinding::Resolved(replacement_ref.clone()),
        },
    ))
    .unwrap();
    session
        .port_mut()
        .bindings
        .insert(processor, binding_for(&replacement_ref));

    let strict_error = session
        .restore_with_policy(&restore_request(&c, None), StateQualityPolicy::Strict)
        .unwrap_err();
    assert_strict_admission_failure(&strict_error, |failure| {
        matches!(
            failure,
            PluginStateRestoreAdmissionFailure::NeedsRebind {
                processor_id: actual,
                reason: PluginStateRebindReason::DescriptorMismatch,
            } if *actual == processor
        )
    });
    assert!(restored.borrow().is_empty());

    let standard = session.restore(&restore_request(&c, None)).unwrap();
    assert_needs_rebind(
        &standard,
        processor,
        PluginStateRebindReason::DescriptorMismatch,
    );
    assert!(restored.borrow().is_empty());

    // Restoring the original binding makes the stable identity match
    // again; only then may the captured bytes reach the plugin.
    c.apply(cmd(
        &c,
        ProjectOp::SetProcessorBinding {
            processor_id: processor,
            binding: ProcessorBinding::Resolved(original_ref.clone()),
        },
    ))
    .unwrap();
    session
        .port_mut()
        .bindings
        .insert(processor, binding_for(&original_ref));
    let receipt = session
        .restore_with_policy(&restore_request(&c, None), StateQualityPolicy::Strict)
        .unwrap();
    assert!(matches!(
        receipt.records[0].outcome,
        PluginStateRestoreOutcome::Restored
    ));
    assert_eq!(restored.borrow().len(), 1);
    assert_eq!(restored.borrow()[0].1, b"state");
}

// ── Indeterminate publish reconciliation ─────────────────────────

#[test]
fn indeterminate_manifest_publish_reconciles_via_head_readback() {
    let mut c = controller();
    let a = add_processor(&mut c, "a", resolved("a"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[a]);
    // Inject before session construction: publish for real, then
    // report Indeterminate — the session must reconcile by readback.
    let mut store = FaultStore::new();
    store.manifest_indeterminate = Some(true);
    let mut session = PluginStateSession::new(port, store);

    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    assert!(receipt.reconciled);
    assert!(receipt.manifest_name.is_some());
    assert_eq!(
        session.store().head().unwrap(),
        receipt.manifest_name.clone()
    );
}

#[test]
fn indeterminate_manifest_publish_without_effect_stays_error() {
    let mut c = controller();
    let a = add_processor(&mut c, "a", resolved("a"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[a]);
    let mut store = FaultStore::new();
    store.manifest_indeterminate = Some(false); // report Indeterminate, publish nothing
    let mut session = PluginStateSession::new(port, store);

    let error = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap_err();
    assert!(matches!(
        error,
        PluginStateError::Store(PluginStateStoreError::Indeterminate { operation: _ })
    ));
    // HEAD was never repointed — previous state (none) intact.
    assert_eq!(session.store().head().unwrap(), None);
}

#[test]
fn indeterminate_blob_put_reconciles_and_unreconciled_aborts_before_manifest() {
    let mut c = controller();
    let a = add_processor(&mut c, "a", resolved("a"));

    // Case 1: blob put publishes then reports Indeterminate → readback
    // proves it → save proceeds.
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[a]);
    port.captures.insert(
        a,
        Ok(MockPort::capture_ok(
            b"blob",
            StateCaptureQuality::Coordinated,
        )),
    );
    let mut store = FaultStore::new();
    store.blob_indeterminate = Some(true);
    let mut session = PluginStateSession::new(port, store);
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    assert!(!receipt.reconciled); // blob reconcile is silent; manifest was definite
    assert!(receipt.manifest_name.is_some());

    // Case 2: blob put reports Indeterminate without publishing →
    // readback fails → save aborts BEFORE manifest publish; HEAD
    // stays empty.
    let mut port2 = MockPort::default();
    port2.bind_all(c.live(), &[a]);
    port2.captures.insert(
        a,
        Ok(MockPort::capture_ok(
            b"blob",
            StateCaptureQuality::Coordinated,
        )),
    );
    let mut store2 = FaultStore::new();
    store2.blob_indeterminate = Some(false);
    let mut session2 = PluginStateSession::new(port2, store2);
    let error = session2
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap_err();
    assert!(matches!(
        error,
        PluginStateError::Store(PluginStateStoreError::Indeterminate { operation: _ })
    ));
    assert_eq!(session2.store().head().unwrap(), None);
}

// ── Permission denial matrix ─────────────────────────────────────

#[test]
fn permission_denied_save_matrix_protects_previous_state() {
    for operation in [
        PluginStateStoreOperation::BlobPublish,
        PluginStateStoreOperation::ManifestPublish,
        PluginStateStoreOperation::HeadUpdate,
    ] {
        for policy in [StateQualityPolicy::Strict, StateQualityPolicy::Standard] {
            let (c, processor, session) = save_matrix_fixture(b"exact-state-v1");
            let (mut port, mut store) = session.into_parts();
            let before_head = store.head().unwrap();
            let before_manifests = store.manifest_set();
            let before_blobs = store.blob_set();
            port.captures.insert(
                processor,
                Ok(MockPort::capture_ok(
                    b"exact-state-v2",
                    StateCaptureQuality::Coordinated,
                )),
            );
            store.deny(operation);
            let mut session = PluginStateSession::new(port, store);

            let error = session.save(&save_request(&c, policy)).unwrap_err();
            let PluginStateError::Store(PluginStateStoreError::PermissionDenied {
                operation: actual,
                effect,
                ..
            }) = error
            else {
                panic!("expected typed permission denial at {operation}, got {error:?}");
            };
            assert_eq!(actual, operation);
            assert_eq!(effect, PluginStateStorePublishEffect::NotPublished);

            assert_eq!(session.store().head().unwrap(), before_head);
            assert_eq!(session.store().manifest_set(), before_manifests);
            // Content-addressed blobs are immutable: every pre-existing
            // blob must keep the same bytes under the same digest. A
            // denied later stage may leave an unreferenced new blob as
            // garbage, but it is not reachable from the unchanged HEAD
            // and is therefore not a valid saved state.
            let after_blobs = session.store().blob_set();
            for (digest, bytes) in &before_blobs {
                assert_eq!(after_blobs.get(digest), Some(bytes));
            }
            let empty_digest = digest_hex(&ContentDigest::sha256(b""));
            assert!(!after_blobs.contains_key(&empty_digest));
        }
    }
}

#[test]
fn strict_quality_gate_precedes_store_denial_while_standard_reaches_store() {
    let mut c = controller();
    let exact = add_processor(&mut c, "exact", resolved("exact"));
    let degraded = add_processor(&mut c, "degraded", resolved("degraded"));
    let unsupported = add_processor(&mut c, "unsupported", resolved("unsupported"));
    let failed = add_processor(&mut c, "failed", resolved("failed"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[exact, degraded, unsupported, failed]);
    port.captures.insert(
        degraded,
        Ok(MockPort::capture_ok(
            b"degraded",
            StateCaptureQuality::BestEffort,
        )),
    );
    port.captures
        .insert(unsupported, Err(PluginStateCaptureError::Unsupported));
    port.captures.insert(
        failed,
        Err(PluginStateCaptureError::Failed(
            PluginStateFailureKind::CaptureFailed,
        )),
    );

    let mut strict_store = MatrixStore::new();
    strict_store.deny(PluginStateStoreOperation::ManifestPublish);
    let strict_calls = Rc::clone(&strict_store.calls);
    let mut strict_session = PluginStateSession::new(port, strict_store);
    let strict_error = strict_session
        .save(&save_request(&c, StateQualityPolicy::Strict))
        .unwrap_err();
    assert!(matches!(
        strict_error,
        PluginStateError::QualityRejected { .. }
    ));
    assert!(strict_calls.borrow().is_empty());

    let (port, _) = strict_session.into_parts();
    let mut standard_store = MatrixStore::new();
    standard_store.deny(PluginStateStoreOperation::ManifestPublish);
    let standard_calls = Rc::clone(&standard_store.calls);
    let mut standard_session = PluginStateSession::new(port, standard_store);
    let standard_error = standard_session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap_err();
    assert!(matches!(
        standard_error,
        PluginStateError::Store(PluginStateStoreError::PermissionDenied {
            operation: PluginStateStoreOperation::ManifestPublish,
            ..
        })
    ));
    let calls = standard_calls.borrow();
    assert!(calls.contains(&PluginStateStoreOperation::BlobPublish));
    assert!(calls.contains(&PluginStateStoreOperation::ManifestPublish));
}

#[test]
fn permission_denied_restore_matrix_is_typed_and_fail_closed() {
    for operation in [
        PluginStateStoreOperation::HeadRead,
        PluginStateStoreOperation::ManifestRead,
    ] {
        let (c, _, session) = save_matrix_fixture(b"restore-state");
        let (_, mut store) = session.into_parts();
        store.deny(operation);
        let manifest = store.head().unwrap_or(None);
        let mut session = PluginStateSession::new(MockPort::default(), store);
        let request = PluginStateRestoreRequest {
            manifest: if operation == PluginStateStoreOperation::ManifestRead {
                manifest
            } else {
                None
            },
            project: c.live(),
        };
        let error = session.restore(&request).unwrap_err();
        assert!(matches!(
            error,
            PluginStateError::Store(PluginStateStoreError::PermissionDenied {
                operation: actual,
                effect: PluginStateStorePublishEffect::NotApplicable,
                ..
            }) if actual == operation
        ));
    }

    let (c, _processor, session) = save_matrix_fixture(b"restore-state");
    let (port, mut store) = session.into_parts();
    let restored = Rc::clone(&port.restored);
    store.deny(PluginStateStoreOperation::BlobRead);
    let mut session = PluginStateSession::new(port, store);
    let receipt = session.restore(&restore_request(&c, None)).unwrap();
    assert!(matches!(
        receipt.records[0].outcome,
        PluginStateRestoreOutcome::StoreFailed {
            operation: PluginStateStoreOperation::BlobRead,
            kind: PluginStateFailureKind::PermissionDenied,
        }
    ));
    assert!(restored.borrow().is_empty());

    // A plugin-port refusal is intentionally not the same outcome
    // shape as host/store-side blob read denial. This mock only
    // validates the session type boundary; it is not evidence that a
    // real ABI plugin can originate PermissionDenied.
    let (c, processor, session) = save_matrix_fixture(b"restore-state");
    let (mut port, store) = session.into_parts();
    port.restore_error.insert(
        processor,
        PluginStateCaptureError::Failed(PluginStateFailureKind::PermissionDenied),
    );
    let mut session = PluginStateSession::new(port, store);
    let receipt = session.restore(&restore_request(&c, None)).unwrap();
    assert!(matches!(
        receipt.records[0].outcome,
        PluginStateRestoreOutcome::Failed {
            kind: PluginStateFailureKind::PermissionDenied,
        }
    ));
}

#[test]
fn indeterminate_blob_publish_with_denied_readback_is_unreconciled_and_fail_closed() {
    let (c, processor, session) = save_matrix_fixture(b"old-exact-state");
    let (mut port, mut store) = session.into_parts();
    let before_head = store.head().unwrap();
    let before_manifests = store.manifest_set();
    let before_blobs = store.blob_set();
    port.captures.insert(
        processor,
        Ok(MockPort::capture_ok(
            b"new-exact-state",
            StateCaptureQuality::Coordinated,
        )),
    );
    store.blob_indeterminate = Some(true);
    store.deny(PluginStateStoreOperation::BlobRead);
    let mut session = PluginStateSession::new(port, store);

    let error = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap_err();
    let PluginStateError::ReadbackFailed {
        publish_error,
        readback_error,
    } = error
    else {
        panic!("expected readback failure, got {error:?}");
    };
    assert!(matches!(
        publish_error,
        PluginStateStoreError::Indeterminate {
            operation: PluginStateStoreOperation::BlobPublish,
        }
    ));
    assert!(matches!(
        readback_error,
        PluginStateStoreError::PermissionDenied {
            operation: PluginStateStoreOperation::BlobRead,
            ..
        }
    ));

    assert_eq!(session.store().head().unwrap(), before_head);
    assert_eq!(session.store().manifest_set(), before_manifests);
    let after_blobs = session.store().blob_set();
    assert!(after_blobs.len() > before_blobs.len());
    let new_digest = ContentDigest::sha256(b"new-exact-state");
    assert!(after_blobs.contains_key(&digest_hex(&new_digest)));
}

#[test]
fn indeterminate_head_update_with_denied_readback_never_becomes_success() {
    for readback_operation in [
        PluginStateStoreOperation::HeadRead,
        PluginStateStoreOperation::ManifestRead,
    ] {
        let (c, processor, session) = save_matrix_fixture(b"old-head-state");
        let (mut port, mut store) = session.into_parts();
        let before_head = store.head().unwrap();
        let before_manifests = store.manifest_set();
        port.captures.insert(
            processor,
            Ok(MockPort::capture_ok(
                b"new-head-state",
                StateCaptureQuality::Coordinated,
            )),
        );
        store.head_indeterminate = Some(true);
        let allow_allocation_read = store
            .calls
            .borrow()
            .iter()
            .filter(|operation| **operation == readback_operation)
            .count() as u64
            + 1;
        store.deny_after_successes(readback_operation, allow_allocation_read);
        let mut session = PluginStateSession::new(port, store);

        let error = session
            .save(&save_request(&c, StateQualityPolicy::Standard))
            .unwrap_err();
        let PluginStateError::ReadbackFailed {
            publish_error,
            readback_error,
        } = error
        else {
            panic!("expected readback failure, got {error:?}");
        };
        assert!(matches!(
            publish_error,
            PluginStateStoreError::Indeterminate {
                operation: PluginStateStoreOperation::HeadUpdate,
            }
        ));
        assert!(matches!(
            readback_error,
            PluginStateStoreError::PermissionDenied {
                operation: actual,
                ..
            } if actual == readback_operation
        ));

        // The injected effect was applied, so HEAD/advanced manifest
        // objects may exist, but the save is neither a success nor a
        // proven non-publish. Evidence keeps it unreconciled.
        assert_ne!(session.store().head_name, before_head);
        assert!(session.store().manifest_set().len() > before_manifests.len());
    }
}

// ── Directory store ──────────────────────────────────────────────

#[test]
fn directory_store_roundtrip_and_head_file() {
    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("synvelis-tim04-ps-{}-dir", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);

    let mut c = controller();
    let a = add_processor(&mut c, "a", resolved("a"));
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[a]);
    port.captures.insert(
        a,
        Ok(MockPort::capture_ok(
            b"dir-state",
            StateCaptureQuality::Coordinated,
        )),
    );
    let restored = Rc::clone(&port.restored);

    let store = DirectoryPluginStateStore::create(&root).unwrap();
    let mut session = PluginStateSession::new(port, store);
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let name = receipt.manifest_name.clone().unwrap();

    // HEAD file on disk names the manifest; manifest + blob exist.
    let head = std::fs::read_to_string(root.join("HEAD")).unwrap();
    assert_eq!(head.trim(), name);
    assert!(root.join("manifests").join(&name).exists());
    let manifest: PluginStateManifest =
        serde_json::from_slice(&std::fs::read(root.join("manifests").join(&name)).unwrap())
            .unwrap();
    let digest = match &manifest.entries[0].outcome {
        PluginStateOutcome::Captured { blob_digest, .. } => *blob_digest,
        _ => panic!(),
    };
    assert!(root.join("blobs").join(digest_hex(&digest)).exists());

    // Restore through the same directory store.
    session
        .restore(&PluginStateRestoreRequest {
            manifest: None,
            project: c.live(),
        })
        .unwrap();
    assert_eq!(restored.borrow().len(), 1);
    assert_eq!(restored.borrow()[0].1, b"dir-state");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn directory_store_exact_republish_cleans_only_its_completed_stage() {
    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("synvelis-tim04-repeat-{}-dir", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut store = DirectoryPluginStateStore::create(&root).unwrap();
    let original = b"completed opaque capture";
    let digest = ContentDigest::sha256(original);
    store.put_blob(&digest, original).unwrap();

    let mut c = controller();
    let processor = add_processor(&mut c, "repeat", resolved("repeat"));
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[processor]);
    port.captures.insert(
        processor,
        Ok(MockPort::capture_ok(
            original,
            StateCaptureQuality::Coordinated,
        )),
    );
    let mut session = PluginStateSession::new(port, store);
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let name = receipt.manifest_name.unwrap();
    let (_, mut store) = session.into_parts();

    // An unrelated already-retained fixture is not owned by this call.
    // The successful replay must never scan/delete existing siblings.
    let previous = root.join("blobs/older-stage.fixture");
    std::fs::write(&previous, b"previous retained fixture").unwrap();
    let manifest = PluginStateStore::read_manifest(&store, &name).unwrap();
    let head = std::fs::read(root.join("HEAD")).unwrap();
    store.put_blob(&digest, original).unwrap();
    assert_eq!(store.publish_manifest(&manifest).unwrap(), name);
    assert_eq!(
        PluginStateStore::read_blob(&store, &digest).unwrap(),
        original
    );
    assert_eq!(
        PluginStateStore::read_manifest(&store, &name).unwrap(),
        manifest
    );
    assert_eq!(std::fs::read(root.join("HEAD")).unwrap(), head);
    assert_eq!(
        std::fs::read(&previous).unwrap(),
        b"previous retained fixture"
    );

    let names = |dir: &str| {
        std::fs::read_dir(root.join(dir))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        names("blobs"),
        BTreeSet::from([digest_hex(&digest), "older-stage.fixture".into()])
    );
    assert_eq!(names("manifests"), BTreeSet::from([name]));

    // Differing bytes are still a collision, never an idempotent success.
    assert!(store.put_blob(&digest, b"different bytes").is_err());
    assert_eq!(
        PluginStateStore::read_blob(&store, &digest).unwrap(),
        original
    );
    assert_eq!(std::fs::read(root.join("HEAD")).unwrap(), head);
    assert_eq!(
        std::fs::read(&previous).unwrap(),
        b"previous retained fixture"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn manifest_name_is_content_derived_and_validated() {
    let bytes = br#"{"schema_version":1}"#;
    let name = plugin_state_manifest_name(bytes);
    assert!(is_manifest_name(&name));
    assert!(name.starts_with("ps-"));
    assert_eq!(
        std::path::Path::new(&name)
            .extension()
            .and_then(|e| e.to_str()),
        Some("json")
    );
    assert!(!is_manifest_name("../evil"));
    assert!(!is_manifest_name("ps-short.json"));
    // Identical bytes → identical name (idempotent re-save).
    assert_eq!(name, plugin_state_manifest_name(bytes));
}

// ── TIM-04 project-side quality/failure matrix ───────────────────

#[derive(Clone, Copy)]
enum SaveMatrixInput {
    Captured(StateCaptureQuality),
    Unsupported,
    Failed(PluginStateFailureKind),
}

impl SaveMatrixInput {
    fn case(self) -> &'static str {
        match self {
            Self::Captured(StateCaptureQuality::Coordinated) => "capture.coordinated",
            Self::Captured(StateCaptureQuality::Quiescent) => "capture.quiescent",
            Self::Captured(StateCaptureQuality::BestEffort) => "capture.best_effort",
            Self::Captured(StateCaptureQuality::Unsupported) => "capture.unsupported_quality",
            Self::Unsupported => "capture.unsupported",
            Self::Failed(PluginStateFailureKind::CaptureFailed) => "capture.failed.capture_failed",
            Self::Failed(PluginStateFailureKind::Timeout) => "capture.failed.timeout",
            Self::Failed(PluginStateFailureKind::PermissionDenied) => {
                "capture.failed.permission_denied"
            }
            Self::Failed(PluginStateFailureKind::Crashed) => "capture.failed.crashed",
            Self::Failed(PluginStateFailureKind::Corrupt) => "capture.failed.corrupt",
            Self::Failed(PluginStateFailureKind::Unavailable) => "capture.failed.unavailable",
            Self::Failed(PluginStateFailureKind::Missing) => "capture.failed.missing",
        }
    }

    fn blob(self) -> Vec<u8> {
        format!("{}-state", self.case()).into_bytes()
    }

    fn install(self, port: &mut MockPort, processor: ProcessorId) {
        let result = match self {
            Self::Captured(quality) => Ok(PluginStateCapture {
                blob: self.blob(),
                achieved: quality,
                observation: CaptureObservation {
                    processing: quality == StateCaptureQuality::BestEffort,
                    stable_boundary: quality != StateCaptureQuality::BestEffort,
                },
                detail: None,
                external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
            }),
            Self::Unsupported => Err(PluginStateCaptureError::Unsupported),
            Self::Failed(kind) => Err(PluginStateCaptureError::Failed(kind)),
        };
        port.captures.insert(processor, result);
    }

    const fn exact_eligible(self) -> bool {
        match self {
            Self::Captured(StateCaptureQuality::Coordinated | StateCaptureQuality::Quiescent) => {
                true
            }
            Self::Captured(StateCaptureQuality::BestEffort | StateCaptureQuality::Unsupported)
            | Self::Unsupported
            | Self::Failed(_) => false,
        }
    }

    fn expected_summary(self) -> PluginStateQualitySummary {
        let mut summary = PluginStateQualitySummary {
            processors: 1,
            ..PluginStateQualitySummary::default()
        };
        match self {
            Self::Captured(quality) if quality.exact_eligible() => summary.exact = 1,
            Self::Captured(_) => summary.degraded = 1,
            Self::Unsupported => summary.unsupported = 1,
            Self::Failed(_) => summary.failed = 1,
        }
        summary
    }
}

fn policy_case(policy: StateQualityPolicy) -> &'static str {
    match policy {
        StateQualityPolicy::Standard => "standard",
        StateQualityPolicy::Strict => "strict",
    }
}

fn outcome_matches_save_input(input: SaveMatrixInput, outcome: &PluginStateOutcome) -> bool {
    match (input, outcome) {
        (
            SaveMatrixInput::Captured(expected),
            PluginStateOutcome::Captured {
                quality,
                blob_digest,
                blob_len,
            },
        ) => {
            let bytes = input.blob();
            *quality == expected
                && *blob_digest == ContentDigest::sha256(&bytes)
                && *blob_len == bytes.len() as u64
        }
        (SaveMatrixInput::Unsupported, PluginStateOutcome::Unsupported) => true,
        (SaveMatrixInput::Failed(expected), PluginStateOutcome::Failed { kind }) => {
            *kind == expected
        }
        _ => false,
    }
}

fn assert_save_matrix_row(
    case: &str,
    input: SaveMatrixInput,
    policy: StateQualityPolicy,
    result: Result<PluginStateReceipt, PluginStateError>,
    session: &PluginStateSession<MockPort, MatrixStore>,
    processor: ProcessorId,
) {
    let strict_rejected = policy == StateQualityPolicy::Strict && !input.exact_eligible();
    if strict_rejected {
        let error = result.unwrap_err();
        assert!(
            matches!(error, PluginStateError::QualityRejected { .. }),
            "{case}: expected QualityRejected, got {error:?}"
        );
        assert!(
            session.store().calls.borrow().is_empty(),
            "{case}: Strict quality rejection touched the store"
        );
        assert_eq!(session.store().head().unwrap(), None, "{case}: HEAD moved");
        assert!(
            session.store().manifest_set().is_empty(),
            "{case}: manifest published"
        );
        assert!(
            session.store().blob_set().is_empty(),
            "{case}: blob published"
        );
        return;
    }

    let receipt = result.unwrap();
    assert_eq!(
        receipt.summary,
        input.expected_summary(),
        "{case}: summary mismatch"
    );
    assert_eq!(receipt.records.len(), 1, "{case}: record count");
    assert!(
        outcome_matches_save_input(input, &receipt.records[0].outcome),
        "{case}: typed outcome mismatch: {:?}",
        receipt.records[0].outcome
    );
    assert_eq!(
        receipt.records[0].project_revision, receipt.project_revision,
        "{case}: record revision diverged from receipt"
    );

    let name = receipt.manifest_name.clone().unwrap();
    assert_eq!(
        session.store().head().unwrap(),
        Some(name.clone()),
        "{case}: HEAD does not name the receipt manifest"
    );
    let manifest_bytes = PluginStateStore::read_manifest(session.store(), &name).unwrap();
    assert_eq!(
        receipt.manifest_digest,
        Some(ContentDigest::sha256(&manifest_bytes)),
        "{case}: manifest digest mismatch"
    );
    let manifest: PluginStateManifest = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(
        manifest.entries, receipt.records,
        "{case}: persisted records differ from receipt"
    );

    let blobs = session.store().blob_set();
    if matches!(input, SaveMatrixInput::Captured(_)) {
        let bytes = input.blob();
        let digest = digest_hex(&ContentDigest::sha256(&bytes));
        assert_eq!(
            blobs.get(&digest),
            Some(&bytes),
            "{case}: captured blob bytes missing or altered"
        );
    } else {
        assert!(
            blobs.is_empty(),
            "{case}: blob-less outcome produced a blob: {blobs:?}"
        );
    }
    let empty_digest = digest_hex(&ContentDigest::sha256(b""));
    assert!(
        !blobs.contains_key(&empty_digest),
        "{case}: empty/fake digest was published"
    );
    assert_eq!(
        session.port().calls.borrow().as_slice(),
        [format!("capture:{processor}")],
        "{case}: unexpected port call log"
    );
}

#[test]
fn save_quality_failure_matrix_is_typed_and_fail_closed() {
    let inputs = [
        SaveMatrixInput::Captured(StateCaptureQuality::Coordinated),
        SaveMatrixInput::Captured(StateCaptureQuality::Quiescent),
        SaveMatrixInput::Captured(StateCaptureQuality::BestEffort),
        SaveMatrixInput::Unsupported,
        SaveMatrixInput::Failed(PluginStateFailureKind::CaptureFailed),
        SaveMatrixInput::Failed(PluginStateFailureKind::Timeout),
        SaveMatrixInput::Failed(PluginStateFailureKind::PermissionDenied),
        SaveMatrixInput::Failed(PluginStateFailureKind::Crashed),
    ];
    for input in inputs {
        for policy in [StateQualityPolicy::Standard, StateQualityPolicy::Strict] {
            let case = format!("save.{}.{}", input.case(), policy_case(policy));
            let mut c = controller();
            let processor = add_processor(&mut c, "matrix", resolved("matrix"));
            let mut port = MockPort::default();
            port.bind_all(c.live(), &[processor]);
            input.install(&mut port, processor);
            let mut session = PluginStateSession::new(port, MatrixStore::new());
            let result = session.save(&save_request(&c, policy));
            assert_save_matrix_row(&case, input, policy, result, &session, processor);
        }
    }
}

#[derive(Clone, Copy)]
enum RestoreMatrixFault {
    None,
    Port(PluginStateFailureKind),
    CorruptBlob,
    MissingBlob,
    BlobReadDenied,
    ManifestReadDenied,
    HeadReadDenied,
}

impl RestoreMatrixFault {
    fn case(self) -> &'static str {
        match self {
            Self::None => "restore.control.valid_blob",
            Self::Port(PluginStateFailureKind::CaptureFailed) => "restore.port.capture_failed",
            Self::Port(PluginStateFailureKind::Timeout) => "restore.port.timeout",
            Self::Port(PluginStateFailureKind::PermissionDenied) => {
                "restore.port.permission_denied"
            }
            Self::Port(PluginStateFailureKind::Crashed) => "restore.port.crashed",
            Self::Port(_) => "restore.port.other",
            Self::CorruptBlob => "restore.blob.corrupt",
            Self::MissingBlob => "restore.blob.missing",
            Self::BlobReadDenied => "restore.store.blob_read_permission_denied",
            Self::ManifestReadDenied => "restore.store.manifest_read_permission_denied",
            Self::HeadReadDenied => "restore.store.head_read_permission_denied",
        }
    }
}

fn captured_digest_for(manifest: &PluginStateManifest, processor: ProcessorId) -> ContentDigest {
    let record = manifest
        .entries
        .iter()
        .find(|entry| entry.processor_id == processor)
        .unwrap();
    match record.outcome {
        PluginStateOutcome::Captured { blob_digest, .. } => blob_digest,
        ref other => panic!("expected captured record, got {other:?}"),
    }
}

fn assert_restore_matrix_store_denial(
    fault: RestoreMatrixFault,
    result: Result<PluginStateRestoreReceipt, PluginStateError>,
    session: &PluginStateSession<MockPort, MatrixStore>,
) {
    let case = fault.case();
    let operation = match fault {
        RestoreMatrixFault::ManifestReadDenied => PluginStateStoreOperation::ManifestRead,
        RestoreMatrixFault::HeadReadDenied => PluginStateStoreOperation::HeadRead,
        _ => unreachable!(),
    };
    let error = match result {
        Err(error) => error,
        Ok(receipt) => panic!("{case}: expected typed denial, got receipt {receipt:?}"),
    };
    assert!(
        matches!(
            error,
            PluginStateError::Store(PluginStateStoreError::PermissionDenied {
                operation: actual,
                effect: PluginStateStorePublishEffect::NotApplicable,
                ..
            }) if actual == operation
        ),
        "{case}: expected typed {operation:?} denial, got {error:?}"
    );
    if matches!(fault, RestoreMatrixFault::ManifestReadDenied) {
        assert!(
            !session
                .store()
                .calls
                .borrow()
                .contains(&PluginStateStoreOperation::HeadRead),
            "{case}: explicit-manifest restore called HeadRead"
        );
    }
    assert!(
        !session
            .port()
            .calls
            .borrow()
            .iter()
            .any(|call| call.starts_with("restore:")),
        "{case}: denied read reached the plugin port"
    );
}

fn assert_restore_matrix_outcome(fault: RestoreMatrixFault, receipt: &PluginStateRestoreReceipt) {
    let case = fault.case();
    assert_eq!(receipt.records.len(), 1, "{case}: record count");
    let outcome = &receipt.records[0].outcome;
    match fault {
        RestoreMatrixFault::None => assert!(
            matches!(outcome, PluginStateRestoreOutcome::Restored),
            "{case}: expected Restored, got {outcome:?}"
        ),
        RestoreMatrixFault::Port(kind) => assert!(
            matches!(
                outcome,
                PluginStateRestoreOutcome::Failed { kind: actual } if *actual == kind
            ),
            "{case}: expected plugin-port failure {kind:?}, got {outcome:?}"
        ),
        RestoreMatrixFault::CorruptBlob => assert!(
            matches!(
                outcome,
                PluginStateRestoreOutcome::Failed {
                    kind: PluginStateFailureKind::Corrupt,
                }
            ),
            "{case}: expected Corrupt, got {outcome:?}"
        ),
        RestoreMatrixFault::MissingBlob => assert!(
            matches!(
                outcome,
                PluginStateRestoreOutcome::Failed {
                    kind: PluginStateFailureKind::Missing,
                }
            ),
            "{case}: expected Missing, got {outcome:?}"
        ),
        RestoreMatrixFault::BlobReadDenied => assert!(
            matches!(
                outcome,
                PluginStateRestoreOutcome::StoreFailed {
                    operation: PluginStateStoreOperation::BlobRead,
                    kind: PluginStateFailureKind::PermissionDenied,
                }
            ),
            "{case}: expected typed BlobRead denial, got {outcome:?}"
        ),
        RestoreMatrixFault::ManifestReadDenied | RestoreMatrixFault::HeadReadDenied => {
            unreachable!()
        }
    }
}

fn assert_restore_matrix_port_calls(
    fault: RestoreMatrixFault,
    session: &PluginStateSession<MockPort, MatrixStore>,
) {
    let case = fault.case();
    let restore_calls = session
        .port()
        .calls
        .borrow()
        .iter()
        .filter(|call| call.starts_with("restore:"))
        .count();
    match fault {
        RestoreMatrixFault::None | RestoreMatrixFault::Port(_) => {
            assert_eq!(restore_calls, 1, "{case}: verified blob did not reach port");
        }
        RestoreMatrixFault::CorruptBlob
        | RestoreMatrixFault::MissingBlob
        | RestoreMatrixFault::BlobReadDenied => {
            assert_eq!(
                restore_calls, 0,
                "{case}: corrupt/missing/unreadable blob reached port"
            );
        }
        RestoreMatrixFault::ManifestReadDenied | RestoreMatrixFault::HeadReadDenied => {
            unreachable!()
        }
    }
}

fn assert_restore_matrix_result(
    fault: RestoreMatrixFault,
    result: Result<PluginStateRestoreReceipt, PluginStateError>,
    session: &PluginStateSession<MockPort, MatrixStore>,
) {
    let case = fault.case();
    if matches!(
        fault,
        RestoreMatrixFault::ManifestReadDenied | RestoreMatrixFault::HeadReadDenied
    ) {
        assert_restore_matrix_store_denial(fault, result, session);
        return;
    }

    let receipt = result.unwrap_or_else(|error| panic!("{case}: unexpected error {error:?}"));
    assert_restore_matrix_outcome(fault, &receipt);
    assert_restore_matrix_port_calls(fault, session);
}

#[test]
fn restore_failure_matrix_distinguishes_port_blob_and_store_faults() {
    let faults = [
        RestoreMatrixFault::None,
        RestoreMatrixFault::Port(PluginStateFailureKind::CaptureFailed),
        RestoreMatrixFault::Port(PluginStateFailureKind::Timeout),
        RestoreMatrixFault::Port(PluginStateFailureKind::PermissionDenied),
        RestoreMatrixFault::Port(PluginStateFailureKind::Crashed),
        RestoreMatrixFault::CorruptBlob,
        RestoreMatrixFault::MissingBlob,
        RestoreMatrixFault::BlobReadDenied,
        RestoreMatrixFault::ManifestReadDenied,
        RestoreMatrixFault::HeadReadDenied,
    ];
    for fault in faults {
        let (c, processor, session) = save_matrix_fixture(b"restore-matrix-state");
        let (mut port, mut store) = session.into_parts();
        let manifest_name = store.head().unwrap().unwrap();
        store.calls.borrow_mut().clear();
        match fault {
            RestoreMatrixFault::Port(kind) => {
                port.restore_error
                    .insert(processor, PluginStateCaptureError::Failed(kind));
            }
            RestoreMatrixFault::CorruptBlob => {
                let manifest = read_published_manifest(&store, &manifest_name);
                let digest = captured_digest_for(&manifest, processor);
                store
                    .blobs
                    .insert(digest_hex(&digest), b"tampered".to_vec());
            }
            RestoreMatrixFault::MissingBlob => {
                let manifest = read_published_manifest(&store, &manifest_name);
                let digest = captured_digest_for(&manifest, processor);
                store.blobs.remove(&digest_hex(&digest));
            }
            RestoreMatrixFault::BlobReadDenied => store.deny(PluginStateStoreOperation::BlobRead),
            RestoreMatrixFault::ManifestReadDenied => {
                store.deny(PluginStateStoreOperation::ManifestRead);
            }
            RestoreMatrixFault::HeadReadDenied => {
                store.deny(PluginStateStoreOperation::HeadRead);
            }
            RestoreMatrixFault::None => {}
        }
        let manifest = if matches!(fault, RestoreMatrixFault::ManifestReadDenied) {
            Some(manifest_name)
        } else {
            None
        };
        let mut session = PluginStateSession::new(port, store);
        let result = session.restore(&restore_request(&c, manifest));
        assert_restore_matrix_result(fault, result, &session);
    }
}

fn two_processor_matrix_fixture() -> (
    ProjectController,
    ProcessorId,
    ProcessorId,
    PluginStateSession<MockPort, MatrixStore>,
    String,
) {
    let mut c = controller();
    let first = add_processor(&mut c, "first", resolved("first"));
    let second = add_processor(&mut c, "second", resolved("second"));
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[first, second]);
    port.captures.insert(
        first,
        Ok(MockPort::capture_ok(
            b"first-exact",
            StateCaptureQuality::Coordinated,
        )),
    );
    port.captures.insert(
        second,
        Ok(MockPort::capture_ok(
            b"second-exact",
            StateCaptureQuality::Coordinated,
        )),
    );
    let mut session = PluginStateSession::new(port, MatrixStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    (c, first, second, session, receipt.manifest_name.unwrap())
}

#[derive(Clone, Copy)]
enum StrictBlobMatrixFault {
    CorruptSecond,
    MissingSecond,
    BlobReadDenied,
}

impl StrictBlobMatrixFault {
    const fn case(self) -> &'static str {
        match self {
            Self::CorruptSecond => "strict_restore.blob.corrupt_second",
            Self::MissingSecond => "strict_restore.blob.missing_second",
            Self::BlobReadDenied => "strict_restore.store.blob_read_permission_denied",
        }
    }
}

fn inject_second_blob_fault(
    store: &mut MatrixStore,
    manifest_name: &str,
    second: ProcessorId,
    fault: StrictBlobMatrixFault,
) {
    let manifest = read_published_manifest(store, manifest_name);
    let digest = captured_digest_for(&manifest, second);
    match fault {
        StrictBlobMatrixFault::CorruptSecond => {
            store
                .blobs
                .insert(digest_hex(&digest), b"corrupt-second".to_vec());
        }
        StrictBlobMatrixFault::MissingSecond => {
            store.blobs.remove(&digest_hex(&digest));
        }
        StrictBlobMatrixFault::BlobReadDenied => {
            store.deny(PluginStateStoreOperation::BlobRead);
        }
    }
}

#[test]
fn strict_restore_blob_integrity_matrix_is_fail_closed_before_mutation() {
    for fault in [
        StrictBlobMatrixFault::CorruptSecond,
        StrictBlobMatrixFault::MissingSecond,
        StrictBlobMatrixFault::BlobReadDenied,
    ] {
        let case = fault.case();
        let (c, _first, second, session, manifest_name) = two_processor_matrix_fixture();
        let (port, mut store) = session.into_parts();
        let restored = Rc::clone(&port.restored);
        inject_second_blob_fault(&mut store, &manifest_name, second, fault);
        let mut session = PluginStateSession::new(port, store);
        let error = session
            .restore_with_policy(&restore_request(&c, None), StateQualityPolicy::Strict)
            .unwrap_err();
        match fault {
            StrictBlobMatrixFault::CorruptSecond => {
                assert_strict_admission_failure(&error, |failure| {
                    matches!(
                        failure,
                        PluginStateRestoreAdmissionFailure::BlobCorrupt { processor_id }
                            if *processor_id == second
                    )
                });
            }
            StrictBlobMatrixFault::MissingSecond => {
                assert_strict_admission_failure(&error, |failure| {
                    matches!(
                        failure,
                        PluginStateRestoreAdmissionFailure::BlobMissing { processor_id }
                            if *processor_id == second
                    )
                });
            }
            StrictBlobMatrixFault::BlobReadDenied => {
                assert!(
                    matches!(
                        error,
                        PluginStateError::Store(PluginStateStoreError::PermissionDenied {
                            operation: PluginStateStoreOperation::BlobRead,
                            ..
                        })
                    ),
                    "{case}: expected typed BlobRead denial, got {error:?}"
                );
            }
        }
        assert!(
            restored.borrow().is_empty(),
            "{case}: Strict restore partially mutated plugins"
        );
    }
}

#[test]
fn strict_restore_reports_blob_faults_alongside_quality_admission_failures() {
    let (c, first, second, session, manifest_name) = two_processor_matrix_fixture();
    let (port, mut store) = session.into_parts();
    let restored = Rc::clone(&port.restored);
    let mut manifest = read_published_manifest(&store, &manifest_name);
    let PluginStateOutcome::Captured { quality, .. } = &mut manifest.entries[0].outcome else {
        panic!("first fixture record must be captured");
    };
    *quality = StateCaptureQuality::BestEffort;
    let degraded_manifest = serde_json::to_vec(&manifest).unwrap();
    let degraded_name = store.save_manifest(&degraded_manifest).unwrap();
    let second_digest = captured_digest_for(&manifest, second);
    store
        .blobs
        .insert(digest_hex(&second_digest), b"corrupt-second-mixed".to_vec());
    let mut session = PluginStateSession::new(port, store);
    let error = session
        .restore_with_policy(
            &restore_request(&c, Some(degraded_name)),
            StateQualityPolicy::Strict,
        )
        .unwrap_err();
    let failures = strict_admission_failures(&error);
    assert_eq!(
        failures.len(),
        2,
        "mixed admission failures were not aggregated: {failures:?}"
    );
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            PluginStateRestoreAdmissionFailure::Degraded { processor_id }
                if *processor_id == first
        )),
        "degraded admission failure missing: {failures:?}"
    );
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            PluginStateRestoreAdmissionFailure::BlobCorrupt { processor_id }
                if *processor_id == second
        )),
        "blob corruption admission failure missing: {failures:?}"
    );
    assert!(
        restored.borrow().is_empty(),
        "mixed admission rejection partially mutated plugins"
    );
}

#[test]
fn strict_restore_aggregates_multiple_blob_integrity_failures() {
    let (c, first, second, session, manifest_name) = two_processor_matrix_fixture();
    let (port, mut store) = session.into_parts();
    let restored = Rc::clone(&port.restored);
    let manifest = read_published_manifest(&store, &manifest_name);
    let first_digest = captured_digest_for(&manifest, first);
    let second_digest = captured_digest_for(&manifest, second);
    store
        .blobs
        .insert(digest_hex(&first_digest), b"corrupt-first".to_vec());
    store.blobs.remove(&digest_hex(&second_digest));
    let mut session = PluginStateSession::new(port, store);
    let error = session
        .restore_with_policy(&restore_request(&c, None), StateQualityPolicy::Strict)
        .unwrap_err();
    let failures = strict_admission_failures(&error);
    assert_eq!(
        failures.len(),
        2,
        "blob admission failures were not aggregated: {failures:?}"
    );
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            PluginStateRestoreAdmissionFailure::BlobCorrupt { processor_id }
                if *processor_id == first
        )),
        "first corrupt blob missing: {failures:?}"
    );
    assert!(
        failures.iter().any(|failure| matches!(
            failure,
            PluginStateRestoreAdmissionFailure::BlobMissing { processor_id }
                if *processor_id == second
        )),
        "second missing blob missing: {failures:?}"
    );
    assert!(
        restored.borrow().is_empty(),
        "multi-blob admission rejection partially mutated plugins"
    );
}

#[test]
fn standard_restore_blob_faults_remain_conditional_per_record() {
    for fault in [
        StrictBlobMatrixFault::CorruptSecond,
        StrictBlobMatrixFault::MissingSecond,
        StrictBlobMatrixFault::BlobReadDenied,
    ] {
        let case = fault.case().replace("strict_restore", "standard_restore");
        let (c, first, second, session, manifest_name) = two_processor_matrix_fixture();
        let (port, mut store) = session.into_parts();
        let restored = Rc::clone(&port.restored);
        inject_second_blob_fault(&mut store, &manifest_name, second, fault);
        let mut session = PluginStateSession::new(port, store);
        let receipt = session.restore(&restore_request(&c, None)).unwrap();
        let first_outcome = &receipt.records[0].outcome;
        let second_outcome = &receipt.records[1].outcome;
        assert_eq!(receipt.records[0].processor_id, first, "{case}: order");
        assert_eq!(receipt.records[1].processor_id, second, "{case}: order");
        match fault {
            StrictBlobMatrixFault::CorruptSecond | StrictBlobMatrixFault::MissingSecond => {
                assert!(
                    matches!(first_outcome, PluginStateRestoreOutcome::Restored),
                    "{case}: valid first record did not restore: {first_outcome:?}"
                );
                let expected_kind = match fault {
                    StrictBlobMatrixFault::CorruptSecond => PluginStateFailureKind::Corrupt,
                    StrictBlobMatrixFault::MissingSecond => PluginStateFailureKind::Missing,
                    StrictBlobMatrixFault::BlobReadDenied => unreachable!(),
                };
                assert!(
                    matches!(
                        second_outcome,
                        PluginStateRestoreOutcome::Failed { kind } if *kind == expected_kind
                    ),
                    "{case}: expected {expected_kind:?}, got {second_outcome:?}"
                );
                assert_eq!(
                    restored.borrow().as_slice(),
                    [(first, b"first-exact".to_vec())],
                    "{case}: conditional restore applied wrong bytes"
                );
            }
            StrictBlobMatrixFault::BlobReadDenied => {
                for outcome in [first_outcome, second_outcome] {
                    assert!(
                        matches!(
                            outcome,
                            PluginStateRestoreOutcome::StoreFailed {
                                operation: PluginStateStoreOperation::BlobRead,
                                kind: PluginStateFailureKind::PermissionDenied,
                            }
                        ),
                        "{case}: expected typed BlobRead denial, got {outcome:?}"
                    );
                }
                assert!(
                    restored.borrow().is_empty(),
                    "{case}: denied blob bytes reached the port"
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
enum CopyBlobFault {
    None,
    Corrupt,
    Missing,
}

impl CopyBlobFault {
    const fn case(self) -> &'static str {
        match self {
            Self::None => "copy_restore.valid_blob",
            Self::Corrupt => "copy_restore.blob.corrupt",
            Self::Missing => "copy_restore.blob.missing",
        }
    }
}

fn inject_copy_blob_fault(copied: &mut MatrixStore, digest_key: &str, fault: CopyBlobFault) {
    match fault {
        CopyBlobFault::None => {}
        CopyBlobFault::Corrupt => {
            copied
                .blobs
                .insert(digest_key.to_owned(), b"copy-corrupt".to_vec());
        }
        CopyBlobFault::Missing => {
            copied.blobs.remove(digest_key);
        }
    }
}

#[test]
fn copy_restore_quality_matrix_preserves_typed_evidence() {
    for fault in [
        CopyBlobFault::None,
        CopyBlobFault::Corrupt,
        CopyBlobFault::Missing,
    ] {
        let case = fault.case();
        let (c, processor, session) = save_matrix_fixture(b"copy-exact-state");
        let (port, store) = session.into_parts();
        let manifest_name = store.head().unwrap().unwrap();
        let manifest_bytes = PluginStateStore::read_manifest(&store, &manifest_name).unwrap();
        let manifest = read_published_manifest(&store, &manifest_name);
        let digest = captured_digest_for(&manifest, processor);
        let digest_key = digest_hex(&digest);
        let original_blob = store.blob_set().get(&digest_key).unwrap().clone();
        let original_blob_set = store.blob_set();
        let mut copied = store.immutable_copy();
        inject_copy_blob_fault(&mut copied, &digest_key, fault);
        let mut copied_session = PluginStateSession::new(port, copied);
        let request = restore_request(&c, Some(manifest_name.clone()));
        let standard = copied_session.restore(&request).unwrap();
        assert_eq!(
            standard.manifest_digest,
            ContentDigest::sha256(&manifest_bytes),
            "{case}: copied manifest digest changed"
        );
        match fault {
            CopyBlobFault::None => {
                assert!(
                    matches!(
                        standard.records[0].outcome,
                        PluginStateRestoreOutcome::Restored
                    ),
                    "{case}: valid copy did not restore"
                );
                assert_eq!(
                    copied_session.store().blob_set(),
                    original_blob_set,
                    "{case}: immutable blob bytes changed"
                );
                assert_eq!(
                    copied_session.port().restored.borrow()[0].1,
                    original_blob,
                    "{case}: copied bytes differ at the port"
                );
                let strict = copied_session
                    .restore_with_policy(&request, StateQualityPolicy::Strict)
                    .unwrap();
                assert!(
                    matches!(
                        strict.records[0].outcome,
                        PluginStateRestoreOutcome::Restored
                    ),
                    "{case}: valid copy was not Strict-restored"
                );
                assert_eq!(
                    copied_session.port().restored.borrow()[1].1,
                    original_blob,
                    "{case}: Strict restore did not use the copied verified bytes"
                );
            }
            CopyBlobFault::Corrupt | CopyBlobFault::Missing => {
                let expected_kind = match fault {
                    CopyBlobFault::Corrupt => PluginStateFailureKind::Corrupt,
                    CopyBlobFault::Missing => PluginStateFailureKind::Missing,
                    CopyBlobFault::None => unreachable!(),
                };
                let outcome = &standard.records[0].outcome;
                assert!(
                    matches!(
                        outcome,
                        PluginStateRestoreOutcome::Failed { kind } if *kind == expected_kind
                    ),
                    "{case}: copied fault was promoted or relabeled: {outcome:?}"
                );
                assert!(
                    copied_session.port().restored.borrow().is_empty(),
                    "{case}: corrupt/missing copied bytes reached the port"
                );
                let error = copied_session
                    .restore_with_policy(&request, StateQualityPolicy::Strict)
                    .unwrap_err();
                assert_strict_admission_failure(&error, |failure| match (fault, failure) {
                    (
                        CopyBlobFault::Corrupt,
                        PluginStateRestoreAdmissionFailure::BlobCorrupt { processor_id },
                    )
                    | (
                        CopyBlobFault::Missing,
                        PluginStateRestoreAdmissionFailure::BlobMissing { processor_id },
                    ) => *processor_id == processor,
                    _ => false,
                });
            }
        }
    }
}

fn assert_undo_capture_evidence(manifest: &PluginStateManifest) {
    assert!(
        matches!(
            manifest.entries[0].outcome,
            PluginStateOutcome::Captured {
                quality: StateCaptureQuality::Coordinated,
                ..
            }
        ),
        "exact capture quality missing from immutable evidence"
    );
    assert!(
        matches!(
            manifest.entries[1].outcome,
            PluginStateOutcome::Captured {
                quality: StateCaptureQuality::BestEffort,
                ..
            }
        ),
        "degraded capture quality was promoted in immutable evidence"
    );
    assert!(
        matches!(
            manifest.entries[2].outcome,
            PluginStateOutcome::Failed {
                kind: PluginStateFailureKind::Timeout,
            }
        ),
        "failed capture kind missing from immutable evidence"
    );
}

#[test]
fn undo_redo_history_snapshots_do_not_mutate_plugin_state_evidence() {
    let mut c = controller();
    let exact = add_processor(&mut c, "exact", resolved("exact"));
    let degraded = add_processor(&mut c, "degraded", resolved("degraded"));
    let failed = add_processor(&mut c, "failed", resolved("failed"));
    let mut project_store = InMemoryStore::new();
    c.save(&mut project_store).unwrap();
    let project_head = c.saved().unwrap().head.clone();
    let capture_revision = c.live_revision().0;

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[exact, degraded, failed]);
    port.captures.insert(
        exact,
        Ok(MockPort::capture_ok(
            b"undo-exact",
            StateCaptureQuality::Coordinated,
        )),
    );
    port.captures.insert(
        degraded,
        Ok(MockPort::capture_ok(
            b"undo-degraded",
            StateCaptureQuality::BestEffort,
        )),
    );
    port.captures.insert(
        failed,
        Err(PluginStateCaptureError::Failed(
            PluginStateFailureKind::Timeout,
        )),
    );
    let mut session = PluginStateSession::new(port, MatrixStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let manifest_name = receipt.manifest_name.unwrap();
    let before_head = session.store().head().unwrap();
    let before_manifests = session.store().manifest_set();
    let before_blobs = session.store().blob_set();
    let before_manifest_bytes =
        PluginStateStore::read_manifest(session.store(), &manifest_name).unwrap();
    let before_manifest: PluginStateManifest =
        serde_json::from_slice(&before_manifest_bytes).unwrap();
    assert_eq!(before_manifest.project_revision, capture_revision);
    assert_eq!(before_manifest.project_head, Some(project_head));
    assert_undo_capture_evidence(&before_manifest);

    let calls_before = session.port().calls.borrow().clone();
    let history_before = c.history_states().count();

    c.apply(cmd(
        &c,
        ProjectOp::SetProjectName {
            name: "undo-probe".into(),
        },
    ))
    .unwrap();
    assert!(c.undo().unwrap(), "undo fixture operation");
    assert!(c.redo().unwrap(), "redo fixture operation");
    assert!(
        c.history_states().count() > history_before,
        "fixture operation did not create a history snapshot"
    );

    assert_eq!(session.store().head().unwrap(), before_head);
    assert_eq!(session.store().manifest_set(), before_manifests);
    assert_eq!(session.store().blob_set(), before_blobs);
    let after_manifest_bytes =
        PluginStateStore::read_manifest(session.store(), &manifest_name).unwrap();
    assert_eq!(after_manifest_bytes, before_manifest_bytes);
    let after_manifest: PluginStateManifest =
        serde_json::from_slice(&after_manifest_bytes).unwrap();
    assert_eq!(after_manifest.entries, before_manifest.entries);
    assert_eq!(
        session.port().calls.borrow().as_slice(),
        calls_before.as_slice(),
        "undo/redo/history caused an implicit plugin-state capture or restore"
    );
}

#[test]
fn copy_history_matrix_head_advance_preserves_old_immutable_manifest() {
    let (c, processor, session) = save_matrix_fixture(b"history-v1");
    let (mut port, store) = session.into_parts();
    let first_name = store.head().unwrap().unwrap();
    let first_manifest_bytes = PluginStateStore::read_manifest(&store, &first_name).unwrap();
    let first_digest = ContentDigest::sha256(&first_manifest_bytes);
    port.captures.insert(
        processor,
        Ok(MockPort::capture_ok(
            b"history-v2",
            StateCaptureQuality::Coordinated,
        )),
    );
    let mut session = PluginStateSession::new(port, store);
    let second = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let second_name = second.manifest_name.unwrap();
    assert_ne!(first_name, second_name);
    assert_eq!(session.store().head().unwrap(), Some(second_name));
    assert!(
        session.store().manifest_set().contains_key(&first_name),
        "HEAD advance dropped the immutable historical manifest"
    );
    assert_eq!(
        PluginStateStore::read_manifest(session.store(), &first_name).unwrap(),
        first_manifest_bytes,
        "historical manifest bytes changed after HEAD advance"
    );

    let (port, store) = session.into_parts();
    let copied = store.immutable_copy();
    let mut copied_session = PluginStateSession::new(port, copied);
    let receipt = copied_session
        .restore_with_policy(
            &restore_request(&c, Some(first_name.clone())),
            StateQualityPolicy::Strict,
        )
        .unwrap();
    assert_eq!(receipt.manifest_digest, first_digest);
    assert!(
        matches!(
            receipt.records[0].outcome,
            PluginStateRestoreOutcome::Restored
        ),
        "historical immutable manifest stopped being restorable"
    );
    assert_ne!(
        copied_session.store().head().unwrap(),
        Some(first_name),
        "mutable HEAD was mistaken for the historical evidence"
    );
}

#[test]
fn directory_store_blob_path_directory_fault_is_store_failed_not_missing() {
    let root = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-tim04-ps-{}-blob-dir-fault",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);

    let mut c = controller();
    let processor = add_processor(&mut c, "a", resolved("a"));
    let mut port = MockPort::default();
    port.bind_all(c.live(), &[processor]);
    port.captures.insert(
        processor,
        Ok(MockPort::capture_ok(
            b"directory-fault-state",
            StateCaptureQuality::Coordinated,
        )),
    );
    let restored = Rc::clone(&port.restored);

    let store = DirectoryPluginStateStore::create(&root).unwrap();
    let mut session = PluginStateSession::new(port, store);
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();
    let manifest_name = receipt.manifest_name.clone().unwrap();
    let manifest: PluginStateManifest = serde_json::from_slice(
        &std::fs::read(root.join("manifests").join(&manifest_name)).unwrap(),
    )
    .unwrap();
    let digest = match &manifest.entries[0].outcome {
        PluginStateOutcome::Captured { blob_digest, .. } => *blob_digest,
        other => panic!("expected captured blob outcome, got {other:?}"),
    };
    let blob_path = root.join("blobs").join(digest_hex(&digest));
    assert_eq!(
        std::fs::read(&blob_path).unwrap(),
        b"directory-fault-state",
        "positive control readback"
    );

    let positive_plan = session
        .prepare_restore_with_policy(
            &PluginStateRestoreRequest {
                manifest: Some(manifest_name.clone()),
                project: c.live(),
            },
            StateQualityPolicy::Standard,
        )
        .unwrap();
    assert!(matches!(
        positive_plan.records[0].action,
        synvelis_project::plugin_state::PluginStateRestorePlanAction::Apply { .. }
    ));

    std::fs::remove_file(&blob_path).unwrap();
    std::fs::create_dir(&blob_path).unwrap();
    assert!(
        std::fs::read(&blob_path).is_err(),
        "directory replacement must make blob bytes unreadable"
    );

    let fault_plan = session
        .prepare_restore_with_policy(
            &PluginStateRestoreRequest {
                manifest: Some(manifest_name),
                project: c.live(),
            },
            StateQualityPolicy::Standard,
        )
        .unwrap();
    match &fault_plan.records[0].action {
        synvelis_project::plugin_state::PluginStateRestorePlanAction::Skip {
            outcome:
                PluginStateRestoreOutcome::StoreFailed {
                    operation: PluginStateStoreOperation::BlobRead,
                    ..
                },
        } => {}
        other => panic!("expected typed StoreFailed/blob_read, got {other:?}"),
    }
    assert!(!matches!(
        fault_plan.records[0].action,
        synvelis_project::plugin_state::PluginStateRestorePlanAction::Skip {
            outcome: PluginStateRestoreOutcome::Failed {
                kind: PluginStateFailureKind::Missing,
            },
        }
    ));
    assert!(
        restored.borrow().is_empty(),
        "planning must not reach the restore hook"
    );

    let _ = std::fs::remove_dir(&blob_path);
    let _ = std::fs::remove_dir_all(&root);
}

// ── Recipe-facing evidence projection (Issue #128 structured slice) ──

/// `PluginStateEvidence` is the per-processor projection a save
/// receipt or manifest hands to recipe surfaces: every record field
/// survives except store/port diagnostics, and exact-eligibility is
/// the same rule the capture half applies — never upgraded.
#[test]
fn evidence_projection_preserves_records_and_drops_diagnostics() {
    let mut c = controller();
    let exact = add_processor(&mut c, "exact", resolved("exact"));
    let degraded = add_processor(&mut c, "degraded", resolved("degraded"));
    let failed = add_processor(&mut c, "failed", resolved("failed"));

    let mut port = MockPort::default();
    port.bind_all(c.live(), &[exact, degraded, failed]);
    port.captures.insert(
        exact,
        Ok(MockPort::capture_ok(b"e", StateCaptureQuality::Coordinated)),
    );
    port.captures.insert(
        degraded,
        Ok(MockPort::capture_ok(b"d", StateCaptureQuality::BestEffort)),
    );
    port.captures.insert(
        failed,
        Err(PluginStateCaptureError::Failed(
            PluginStateFailureKind::Timeout,
        )),
    );

    let mut session = PluginStateSession::new(port, InMemoryPluginStateStore::new());
    let receipt = session
        .save(&save_request(&c, StateQualityPolicy::Standard))
        .unwrap();

    // Receipt and manifest project the same evidence in record order.
    let manifest =
        read_published_manifest(session.store(), receipt.manifest_name.as_deref().unwrap());
    let from_receipt = receipt.evidences();
    let from_manifest = manifest.evidences();
    assert_eq!(from_receipt, from_manifest);
    assert_eq!(from_receipt.len(), receipt.records.len());
    for (evidence, record) in from_receipt.iter().zip(&receipt.records) {
        assert_eq!(evidence.processor_id, record.processor_id);
        assert_eq!(evidence.binding, record.binding);
        assert_eq!(evidence.project_revision, record.project_revision);
        assert_eq!(evidence.stored_at, record.stored_at);
        assert_eq!(evidence.outcome, record.outcome);
        assert_eq!(evidence.external_dependencies, record.external_dependencies);
    }

    // Diagnostics never reach recipe-facing evidence.
    let mut with_detail = receipt.records[0].clone();
    with_detail.detail = Some("port diagnostic".into());
    let projected = PluginStateEvidence::of_record(&with_detail);
    assert_eq!(projected.processor_id, with_detail.processor_id);
    assert_eq!(projected.outcome, with_detail.outcome);

    // Exact-eligibility is per-record and never upgraded.
    let by_processor: BTreeMap<ProcessorId, &PluginStateEvidence> =
        from_receipt.iter().map(|e| (e.processor_id, e)).collect();
    assert!(by_processor[&exact].exact_eligible());
    assert!(!by_processor[&degraded].exact_eligible());
    assert!(!by_processor[&failed].exact_eligible());
    assert_eq!(
        by_processor[&exact].quality(),
        Some(StateCaptureQuality::Coordinated)
    );
    assert_eq!(
        by_processor[&degraded].quality(),
        Some(StateCaptureQuality::BestEffort)
    );
    assert_eq!(by_processor[&failed].quality(), None);
    assert_eq!(by_processor[&failed].blob_digest(), None);

    // `of_evidence` aggregates to the same counts `of` produces for
    // the persisted records — the summary can never disagree with
    // the evidence it summarizes.
    assert_eq!(
        PluginStateQualitySummary::of_evidence(&from_receipt),
        PluginStateQualitySummary::of(&receipt.records)
    );
    assert_eq!(
        PluginStateQualitySummary::of_evidence(&from_receipt),
        receipt.summary
    );
    assert!(!PluginStateQualitySummary::of_evidence(&from_receipt).exact_eligible());
}

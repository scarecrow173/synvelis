//! TIM-04 restore-at-attach project/state oracle (synvelis#128):
//! canonical manifest selection and lifecycle-neutral restore planning.

use std::collections::BTreeMap;
use std::num::NonZeroU64;

use synvelis_project::plugin_state::{
    PLUGIN_STATE_SCHEMA_VERSION, PluginStateManifestSelectionFailureKind,
    PluginStateRestorePlanAction, select_correlated_plugin_state_manifest,
};
use synvelis_project::*;

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(42), "restore-at-attach"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn cmd(c: &ProjectController, op: ProjectOp) -> Command<ProjectOp> {
    Command {
        expected_revision: c.live_revision(),
        op,
    }
}

fn add_processor(c: &mut ProjectController) -> ProcessorId {
    c.apply(cmd(c, ProjectOp::AddTrack { name: "t".into() }))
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
            name: "fx".into(),
            binding: ProcessorBinding::Resolved(plugin_ref()),
            sidechain_input: false,
        },
    ))
    .unwrap();
    *c.live().routing.processors.keys().next_back().unwrap()
}

fn plugin_ref() -> PluginRef {
    PluginRef {
        descriptor: "org.synvelis.test.restore-at-attach".into(),
        version: "1.0.0".into(),
        capability_revision: 7,
    }
}

fn binding() -> PluginStateBinding {
    let reference = plugin_ref();
    PluginStateBinding {
        descriptor: reference.descriptor,
        version: reference.version,
        capability_revision: reference.capability_revision,
        host_runtime_instance: "mock-host".into(),
        graph_generation: 1,
    }
}

fn manifest(
    c: &ProjectController,
    processor: ProcessorId,
    blob: &[u8],
    ordering: Option<u64>,
) -> PluginStateManifest {
    PluginStateManifest {
        schema_version: PLUGIN_STATE_SCHEMA_VERSION,
        project_id: c.live().project_id,
        project_revision: c.live_revision().0,
        project_head: Some("snapshot-head".into()),
        ordering_key: ordering
            .map(|key| PluginStateOrderingKey::new(NonZeroU64::new(key).unwrap())),
        entries: vec![PluginStateRecord {
            processor_id: processor,
            binding: Some(binding()),
            project_revision: c.live_revision().0,
            stored_at: "2026-12-07T00:00:00Z".into(),
            outcome: PluginStateOutcome::Captured {
                quality: StateCaptureQuality::Coordinated,
                blob_digest: ContentDigest::sha256(blob),
                blob_len: blob.len() as u64,
            },
            external_dependencies: PluginStateExternalDependencyEvidence::SelfContained,
            detail: None,
        }],
    }
}

fn named_bytes(manifest: &PluginStateManifest) -> (String, Vec<u8>) {
    let bytes = serde_json::to_vec(manifest).unwrap();
    (plugin_state_manifest_name(&bytes), bytes)
}

#[derive(Default)]
struct MockPort {
    bindings: BTreeMap<ProcessorId, PluginStateBinding>,
    restore_calls: usize,
}

impl PluginStatePort for MockPort {
    fn describe(&self, processor: ProcessorId) -> Option<PluginStateBinding> {
        self.bindings.get(&processor).cloned()
    }

    fn capture(
        &mut self,
        _processor: ProcessorId,
        _mode: CaptureMode,
    ) -> Result<PluginStateCapture, PluginStateCaptureError> {
        Err(PluginStateCaptureError::Unsupported)
    }

    fn restore(
        &mut self,
        _processor: ProcessorId,
        _bytes: &[u8],
    ) -> Result<(), PluginStateCaptureError> {
        self.restore_calls += 1;
        Ok(())
    }
}

fn prepare_fixture(
    blob: &[u8],
    stored_blob: Option<&[u8]>,
) -> (
    ProjectController,
    ProcessorId,
    PluginStateSession<MockPort, InMemoryPluginStateStore>,
    String,
) {
    let mut c = controller();
    let processor = add_processor(&mut c);
    let manifest = manifest(&c, processor, blob, Some(1));
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let mut store = InMemoryPluginStateStore::new();
    if let Some(stored_blob) = stored_blob {
        store
            .put_blob(&ContentDigest::sha256(blob), stored_blob)
            .unwrap();
    }
    let name = store.save_manifest(&bytes).unwrap();
    let mut port = MockPort::default();
    port.bindings.insert(processor, binding());
    let session = PluginStateSession::new(port, store);
    (c, processor, session, name)
}

fn restore_request<'a>(c: &'a ProjectController, manifest: &str) -> PluginStateRestoreRequest<'a> {
    PluginStateRestoreRequest {
        manifest: Some(manifest.into()),
        project: c.live(),
    }
}

#[test]
fn selection_uses_highest_ordering_key_and_rejects_ambiguous_sets() {
    let mut c = controller();
    let processor = add_processor(&mut c);
    let one = manifest(&c, processor, b"one", Some(1));
    let two = manifest(&c, processor, b"two", Some(2));
    let one = named_bytes(&one);
    let two = named_bytes(&two);
    let candidates = vec![one.clone(), two.clone()];
    let selected = select_correlated_plugin_state_manifest(
        &candidates,
        c.live().project_id,
        c.live_revision().0,
        Some("snapshot-head"),
    )
    .unwrap();
    assert_eq!(selected.name, two.0);
    assert_eq!(selected.manifest.ordering_key.unwrap().sequence().get(), 2);

    let duplicate = vec![one.clone(), one.clone()];
    let error = select_correlated_plugin_state_manifest(
        &duplicate,
        c.live().project_id,
        c.live_revision().0,
        Some("snapshot-head"),
    )
    .unwrap_err();
    assert_eq!(
        error.kind,
        PluginStateManifestSelectionFailureKind::DuplicateOrderingKey
    );

    let mut legacy_a = manifest(&c, processor, b"legacy-a", None);
    let mut legacy_b = manifest(&c, processor, b"legacy-b", None);
    legacy_a.entries[0].detail = Some("a".into());
    legacy_b.entries[0].detail = Some("b".into());
    let candidates = vec![named_bytes(&legacy_a), named_bytes(&legacy_b)];
    let error = select_correlated_plugin_state_manifest(
        &candidates,
        c.live().project_id,
        c.live_revision().0,
        Some("snapshot-head"),
    )
    .unwrap_err();
    assert_eq!(
        error.kind,
        PluginStateManifestSelectionFailureKind::AmbiguousUnordered
    );
}

#[test]
fn invalid_visible_candidate_is_fail_closed_before_correlation() {
    let mut c = controller();
    let processor = add_processor(&mut c);
    let good = named_bytes(&manifest(&c, processor, b"good", Some(1)));
    let mut foreign = manifest(&c, processor, b"foreign", Some(1));
    foreign.project_id = ProjectId::new(999);
    let (foreign_name, mut foreign_bytes) = named_bytes(&foreign);
    foreign_bytes.pop();
    let error = select_correlated_plugin_state_manifest(
        &[good, (foreign_name, foreign_bytes)],
        c.live().project_id,
        c.live_revision().0,
        Some("snapshot-head"),
    )
    .unwrap_err();
    assert_eq!(
        error.kind,
        PluginStateManifestSelectionFailureKind::InvalidCandidate
    );
}

#[test]
fn prepare_restore_returns_verified_bytes_without_calling_restore_hook() {
    let (c, processor, mut session, name) = prepare_fixture(b"state-bytes", Some(b"state-bytes"));
    let plan = session
        .prepare_restore_with_policy(&restore_request(&c, &name), StateQualityPolicy::Standard)
        .unwrap();
    assert_eq!(plan.manifest_name, name);
    assert_eq!(plan.records.len(), 1);
    assert_eq!(plan.records[0].processor_id, processor);
    assert_eq!(
        plan.records[0].capture_quality,
        Some(StateCaptureQuality::Coordinated)
    );
    let PluginStateRestorePlanAction::Apply { bytes } = &plan.records[0].action else {
        panic!("expected verified apply plan: {:?}", plan.records[0]);
    };
    assert_eq!(bytes, b"state-bytes");
    assert_eq!(session.port().restore_calls, 0);
}

#[test]
fn missing_and_corrupt_blobs_are_typed_pre_execution_skips() {
    let (c, _processor, mut session, name) = prepare_fixture(b"missing", None);
    let plan = session
        .prepare_restore_with_policy(&restore_request(&c, &name), StateQualityPolicy::Standard)
        .unwrap();
    assert!(matches!(
        plan.records[0].action,
        PluginStateRestorePlanAction::Skip {
            outcome: PluginStateRestoreOutcome::Failed {
                kind: PluginStateFailureKind::Missing
            }
        }
    ));
    assert_eq!(session.port().restore_calls, 0);

    let (c, processor, mut session, name) = prepare_fixture(b"expected", Some(b"corrupt"));
    let plan = session
        .prepare_restore_with_policy(&restore_request(&c, &name), StateQualityPolicy::Standard)
        .unwrap();
    assert_eq!(plan.records[0].processor_id, processor);
    assert!(matches!(
        plan.records[0].action,
        PluginStateRestorePlanAction::Skip {
            outcome: PluginStateRestoreOutcome::Failed {
                kind: PluginStateFailureKind::Corrupt
            }
        }
    ));
    assert_eq!(session.port().restore_calls, 0);
}

#[test]
fn identity_mismatch_is_needs_rebind_before_bytes_are_planned() {
    let (c, processor, mut session, name) = prepare_fixture(b"state", Some(b"state"));
    let mut rebound = binding();
    rebound.version = "2.0.0".into();
    session.port_mut().bindings.insert(processor, rebound);
    let plan = session
        .prepare_restore_with_policy(&restore_request(&c, &name), StateQualityPolicy::Standard)
        .unwrap();
    assert!(matches!(
        plan.records[0].action,
        PluginStateRestorePlanAction::Skip {
            outcome: PluginStateRestoreOutcome::NeedsRebind { .. }
        }
    ));
    assert_eq!(session.port().restore_calls, 0);
}

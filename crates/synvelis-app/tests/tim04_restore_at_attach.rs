//! TIM-04 restore-at-attach acceptance (synvelis#128): production
//! open/reload wiring selects a saved manifest and applies verified bytes
//! through the composition-owned lifecycle path.

use std::fs;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ruviform_audio_core::ChannelLayout;
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventList,
    ParamFlags, ParamId, ParamInfo, ParamInfoOwned, Plugin, PluginDescriptor, PluginFactory,
    PluginProcessor, PrepareError, ProcessConfig, ProcessContext, ProcessResult, TransportInfo,
    erase,
};
use ruviform_plugin_host::HostError;
use ruviform_ui::BackendReport;

use synvelis_app::composition::{
    ProductPluginComposition, ProductRoutingReattachPolicy,
    arm_restore_coverage_extra_processor_for_fault_test, compose_product_routing_with_policy,
};
use synvelis_app::{ProductPlugin, SessionEngineConfig, SynvelisApp, compose_routing_engine};
use synvelis_player::driver::PumpPolicy;
use synvelis_project::{
    BuildBudget, BuildMode, DirectoryBundleStore, PluginRef, PluginStateManifest,
    PluginStateOrderingKey, PluginStateOutcome, PluginStateStore, ProcessorBinding, ProcessorId,
    ProjectController, ProjectOp, ProjectRevision, RoutingActivationState, StateCaptureQuality,
    parse_plugin_state_manifest,
};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-tim04raa-{}-{}-{}",
        name,
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn session_config(media_root: PathBuf) -> SessionEngineConfig {
    SessionEngineConfig {
        media_root,
        engine: synvelis_player::lowering::EngineConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: 256,
        },
        prefetch: ruviform_media_reader::PrefetchConfig {
            block_frames: 256,
            block_count: 8,
            channels: 2,
            sample_rate: 48_000,
        },
        budget: BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        mode: BuildMode::Realtime,
        runtime_instance: synvelis_project::RuntimeInstanceId(1),
        device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    }
}

const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim04-restore-at-attach",
    name: "TIM-04 Restore At Attach",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};

const STATE_BYTES: &[u8] = b"tim04-restore-at-attach-state-v1";
const INITIAL_BYTES: &[u8] = b"tim04-fresh-instance-initial-state";

const TEST_PARAMS: [ParamInfo; 1] = [ParamInfo {
    id: ParamId(7),
    name: "Gain",
    unit: "",
    min_value: 0.0,
    max_value: 1.0,
    default_value: 0.0,
    flags: ParamFlags::AUTOMATABLE,
}];

const STEREO_BUSES: [BusDescriptor; 2] = [
    BusDescriptor {
        direction: BusDirection::Input,
        layout: ChannelLayout::Stereo,
        name: "Main In",
        role: BusRole::Main,
        enabled: true,
    },
    BusDescriptor {
        direction: BusDirection::Output,
        layout: ChannelLayout::Stereo,
        name: "Main Out",
        role: BusRole::Main,
        enabled: true,
    },
];

type RestoreLog = Arc<Mutex<Vec<Vec<u8>>>>;
type LifecycleLog = Arc<Mutex<Vec<&'static str>>>;

#[derive(Copy, Clone, Default)]
struct RestoreFaults(u8);

impl RestoreFaults {
    const FAIL_RESTORE: Self = Self(1);
    const FAIL_ACTIVATE_AFTER_RESTORE: Self = Self(1 << 1);
    const FAIL_START_AFTER_RESTORE: Self = Self(1 << 2);

    fn empty() -> Self {
        Self::default()
    }

    fn insert(&mut self, fault: Self) {
        self.0 |= fault.0;
    }

    fn contains(self, fault: Self) -> bool {
        self.0 & fault.0 != 0
    }
}

struct TestPlugin {
    state: Vec<u8>,
    restored: RestoreLog,
    lifecycle: LifecycleLog,
    faults: RestoreFaults,
    restore_state_seen: bool,
}

impl PluginProcessor for TestPlugin {
    fn prepare(
        &mut self,
        _config: &ProcessConfig,
        _context: &mut ProcessContext,
    ) -> Result<(), PrepareError> {
        self.lifecycle.lock().unwrap().push("activate");
        if self
            .faults
            .contains(RestoreFaults::FAIL_ACTIVATE_AFTER_RESTORE)
            && self.restore_state_seen
        {
            return Err(PrepareError::ActivationFailed);
        }
        Ok(())
    }

    fn process<I, O>(
        &mut self,
        _inputs: &[I],
        _outputs: &mut [O],
        _events: EventList<'_>,
        _transport: Option<TransportInfo>,
        _context: &mut ProcessContext,
    ) -> ProcessResult
    where
        I: BufferView,
        O: BufferViewMut,
    {
        ProcessResult::CONTINUE
    }
}

impl Plugin for TestPlugin {
    fn descriptor(&self) -> PluginDescriptor {
        DESCRIPTOR
    }
    fn params(&self) -> &[ParamInfo] {
        &TEST_PARAMS
    }
    fn enumerate_parameters(&mut self) -> Result<Vec<ParamInfoOwned>, HostError> {
        self.lifecycle.lock().unwrap().push("enumerate_parameters");
        Ok(TEST_PARAMS.iter().map(ParamInfoOwned::from).collect())
    }
    fn start_processing(&mut self) -> Result<(), HostError> {
        self.lifecycle.lock().unwrap().push("start_processing");
        if self
            .faults
            .contains(RestoreFaults::FAIL_START_AFTER_RESTORE)
            && self.restore_state_seen
        {
            return Err(HostError::PluginFailed);
        }
        Ok(())
    }
    fn stop_processing(&mut self) -> Result<(), HostError> {
        self.lifecycle.lock().unwrap().push("stop_processing");
        Ok(())
    }
    fn deactivate(&mut self) -> Result<(), HostError> {
        self.lifecycle.lock().unwrap().push("deactivate");
        Ok(())
    }
    fn buses(&self) -> Option<&[BusDescriptor]> {
        Some(&STEREO_BUSES)
    }
    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        Ok(self.state.clone())
    }
    fn restore_state(&mut self, state: &[u8]) -> Result<(), HostError> {
        self.lifecycle.lock().unwrap().push("restore_state");
        self.restore_state_seen = true;
        if self.faults.contains(RestoreFaults::FAIL_RESTORE) {
            return Err(HostError::PluginFailed);
        }
        self.state = state.to_vec();
        self.restored.lock().unwrap().push(state.to_vec());
        Ok(())
    }
}

struct TestFactory {
    create_count: Arc<AtomicUsize>,
    restored: RestoreLog,
    lifecycle: LifecycleLog,
    faults: RestoreFaults,
}

impl PluginFactory for TestFactory {
    fn descriptor(&self) -> PluginDescriptor {
        DESCRIPTOR
    }
    fn create(&self) -> Box<dyn ErasedPlugin> {
        let count = self.create_count.fetch_add(1, Ordering::Relaxed);
        // The first instance is the capture-time instance. Later fresh
        // instances start from different bytes so only a real restore can
        // make the independent restore log contain STATE_BYTES.
        let state = if count == 0 {
            STATE_BYTES.to_vec()
        } else {
            INITIAL_BYTES.to_vec()
        };
        erase(TestPlugin {
            state,
            restored: Arc::clone(&self.restored),
            lifecycle: Arc::clone(&self.lifecycle),
            faults: self.faults,
            restore_state_seen: false,
        })
    }
    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        let count = self.create_count.fetch_add(1, Ordering::Relaxed);
        let state = if count == 0 {
            STATE_BYTES.to_vec()
        } else {
            INITIAL_BYTES.to_vec()
        };
        Some(ruviform_plugin_core::erase_sendable(TestPlugin {
            state,
            restored: Arc::clone(&self.restored),
            lifecycle: Arc::clone(&self.lifecycle),
            faults: self.faults,
            restore_state_seen: false,
        }))
    }
}

fn apply(c: &mut ProjectController, op: ProjectOp) -> ProjectRevision {
    c.apply(synvelis_project::Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap()
}

fn insert_processor(app: &mut SynvelisApp) -> ProcessorId {
    let c = app.workspace_mut().session_mut().controller_mut();
    apply(c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    apply(
        c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "fx".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: DESCRIPTOR.id.into(),
                version: "0.1.0".into(),
                capability_revision: 0,
            }),
            sidechain_input: false,
        },
    );
    *c.live().routing.processors.keys().next_back().unwrap()
}

fn compose_and_activate(app: &mut SynvelisApp, root: &std::path::Path, factory: TestFactory) {
    let engine = compose_routing_engine(
        app,
        session_config(root.join("media")),
        vec![ProductPlugin {
            factory: Box::new(factory),
            params: TEST_PARAMS.to_vec(),
        }],
    );
    let rev = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "tim04-restore".into(),
            },
            rev,
        )
        .unwrap();
    engine.run(2, PumpPolicy::Every(1)).unwrap();
    let receipt = engine.receipt().expect("receipt after run");
    assert!(
        matches!(receipt.state, RoutingActivationState::Active { .. }),
        "expected Active receipt, got {:?}",
        receipt.state
    );
}

fn stateful_policy(
    restored: RestoreLog,
    create_count: Arc<AtomicUsize>,
) -> ProductRoutingReattachPolicy {
    stateful_policy_with_lifecycle(
        restored,
        create_count,
        Arc::new(Mutex::new(Vec::new())),
        false,
    )
}

fn stateful_policy_with_lifecycle(
    restored: RestoreLog,
    create_count: Arc<AtomicUsize>,
    lifecycle: LifecycleLog,
    fail_restore: bool,
) -> ProductRoutingReattachPolicy {
    stateful_policy_with_faults(
        restored,
        create_count,
        lifecycle,
        fail_restore,
        false,
        false,
    )
}

fn stateful_policy_with_faults(
    restored: RestoreLog,
    create_count: Arc<AtomicUsize>,
    lifecycle: LifecycleLog,
    fail_restore: bool,
    fail_activate_after_restore: bool,
    fail_start_after_restore: bool,
) -> ProductRoutingReattachPolicy {
    let mut faults = RestoreFaults::empty();
    if fail_restore {
        faults.insert(RestoreFaults::FAIL_RESTORE);
    }
    if fail_activate_after_restore {
        faults.insert(RestoreFaults::FAIL_ACTIVATE_AFTER_RESTORE);
    }
    if fail_start_after_restore {
        faults.insert(RestoreFaults::FAIL_START_AFTER_RESTORE);
    }
    ProductRoutingReattachPolicy::new(move || {
        Ok(ProductPluginComposition::in_process(vec![ProductPlugin {
            factory: Box::new(TestFactory {
                create_count: Arc::clone(&create_count),
                restored: Arc::clone(&restored),
                lifecycle: Arc::clone(&lifecycle),
                faults,
            }),
            params: TEST_PARAMS.to_vec(),
        }]))
    })
}

fn empty_policy() -> ProductRoutingReattachPolicy {
    ProductRoutingReattachPolicy::new(|| Ok(ProductPluginComposition::empty()))
}

fn republish_manifest_with(bundle: &Path, mutate: impl FnOnce(&mut PluginStateManifest)) -> String {
    let bundle_store = DirectoryBundleStore::create(bundle).unwrap();
    let mut store = bundle_store.plugin_state_store().unwrap();
    let source = store
        .manifest_names()
        .unwrap()
        .into_iter()
        .map(|name| (name.clone(), store.read_manifest(&name).unwrap()))
        .max_by_key(|(_, bytes)| {
            parse_plugin_state_manifest(bytes)
                .unwrap()
                .ordering_key
                .unwrap()
                .sequence()
        })
        .map(|(_, bytes)| bytes)
        .unwrap();
    let mut manifest = parse_plugin_state_manifest(&source).unwrap();
    mutate(&mut manifest);
    let next = manifest
        .ordering_key
        .unwrap()
        .sequence()
        .get()
        .checked_add(1)
        .unwrap();
    manifest.ordering_key = Some(PluginStateOrderingKey::new(NonZeroU64::new(next).unwrap()));
    let bytes = serde_json::to_vec(&manifest).unwrap();
    store.publish_manifest(&bytes).unwrap()
}

fn republish_manifest_quality(bundle: &Path, quality: StateCaptureQuality) {
    republish_manifest_with(bundle, move |manifest| {
        for entry in &mut manifest.entries {
            if let PluginStateOutcome::Captured {
                quality: captured, ..
            } = &mut entry.outcome
            {
                *captured = quality;
            }
        }
    });
}

fn saved_project_fixture(
    name: &str,
) -> (PathBuf, PathBuf, SynvelisApp, RestoreLog, Arc<AtomicUsize>) {
    saved_project_fixture_with_processors(name, 1)
}

fn saved_project_fixture_with_processors(
    name: &str,
    processor_count: usize,
) -> (PathBuf, PathBuf, SynvelisApp, RestoreLog, Arc<AtomicUsize>) {
    let root = scratch(name);
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
    for _ in 0..processor_count {
        insert_processor(&mut app);
    }
    let restored: RestoreLog = Arc::new(Mutex::new(Vec::new()));
    let create_count = Arc::new(AtomicUsize::new(0));
    compose_and_activate(
        &mut app,
        &root,
        TestFactory {
            create_count: Arc::clone(&create_count),
            restored: Arc::clone(&restored),
            lifecycle: Arc::new(Mutex::new(Vec::new())),
            faults: RestoreFaults::empty(),
        },
    );
    let info = app.project_save().unwrap();
    assert_eq!(
        info["plugin_state"]["status"], "published",
        "save receipt: {}",
        info["plugin_state"]
    );
    // Exact-positive restore cases use an exact-eligible captured manifest.
    // The original processing-time capture remains BestEffort evidence and is
    // exercised explicitly by the degraded-quality oracle below.
    republish_manifest_quality(&bundle, StateCaptureQuality::Coordinated);
    (root, bundle, app, restored, create_count)
}

#[test]
fn project_reload_restores_saved_state_through_lifecycle_receipt() {
    let (_root, _bundle, mut app, restored, create_count) = saved_project_fixture("reload");
    let lifecycle: LifecycleLog = Arc::new(Mutex::new(Vec::new()));
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy_with_lifecycle(
            Arc::clone(&restored),
            Arc::clone(&create_count),
            Arc::clone(&lifecycle),
            false,
        ),
    )
    .unwrap();

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["operation"], "reload");
    assert_eq!(receipt["selection"], "selected", "receipt: {receipt}");
    assert_eq!(
        receipt["admission"], "standard_planned",
        "receipt: {receipt}"
    );
    assert_eq!(receipt["execution"], "applied", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "restored", "receipt: {receipt}");
    assert_eq!(receipt["records"][0]["outcome"], "applied");
    assert_eq!(receipt["records"][0]["lifecycle_stage"], "completed");
    assert_eq!(
        receipt["records"][0]["parameter_enumeration"], "current",
        "receipt: {receipt}"
    );
    assert_eq!(
        receipt["atomicity"], "non_atomic_rollback_unavailable",
        "rollback reality must remain explicit"
    );
    assert!(
        restored
            .lock()
            .unwrap()
            .iter()
            .any(|bytes| bytes == STATE_BYTES),
        "independent restore log did not observe saved bytes: {:?}",
        restored.lock().unwrap()
    );
    assert!(
        restored
            .lock()
            .unwrap()
            .iter()
            .all(|bytes| bytes != INITIAL_BYTES)
    );
    let events = lifecycle.lock().unwrap();
    let restore_index = events
        .iter()
        .position(|event| *event == "restore_state")
        .expect("independent lifecycle log must observe restore_state");
    assert!(
        restore_index >= 2,
        "restore hook has no stop/deactivate prefix: {events:?}"
    );
    assert_eq!(
        events[restore_index - 2..],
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
    drop(events);

    let info = app.project_info();
    assert_eq!(info["plugin_state_restore"]["verdict"], "restored");
}

#[test]
fn restore_hook_failure_is_failed_lifecycle_not_partial_success() {
    let (_root, _bundle, mut app, restored, create_count) = saved_project_fixture("fail-restore");
    let lifecycle: LifecycleLog = Arc::new(Mutex::new(Vec::new()));
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy_with_lifecycle(
            Arc::clone(&restored),
            Arc::clone(&create_count),
            Arc::clone(&lifecycle),
            true,
        ),
    )
    .unwrap();

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["selection"], "selected", "receipt: {receipt}");
    assert_eq!(receipt["execution"], "failed", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "failed", "receipt: {receipt}");
    assert_eq!(receipt["failure_reason"], "lifecycle_failed");
    assert_eq!(receipt["records"][0]["outcome"], "failed");
    assert_eq!(receipt["records"][0]["lifecycle_stage"], "restore_state");
    assert_eq!(receipt["records"][0]["rollback"], "unavailable");
    assert_eq!(receipt["atomicity"], "non_atomic_rollback_unavailable");
    assert!(restored.lock().unwrap().is_empty());
    let events = lifecycle.lock().unwrap();
    let restore_index = events
        .iter()
        .position(|event| *event == "restore_state")
        .expect("failure injection must reach restore_state");
    assert!(
        restore_index >= 2,
        "restore failure has no stop/deactivate prefix: {events:?}"
    );
    assert_eq!(
        &events[restore_index - 2..],
        &["stop_processing", "deactivate", "restore_state"],
        "failure path must stop at restore_state: {events:?}"
    );
}

#[test]
fn best_effort_capture_quality_is_degraded_not_restored() {
    let (_root, bundle, mut app, restored, create_count) =
        saved_project_fixture("best-effort-quality");
    republish_manifest_quality(&bundle, StateCaptureQuality::BestEffort);
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy(Arc::clone(&restored), Arc::clone(&create_count)),
    )
    .unwrap();

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["records"][0]["outcome"], "applied");
    assert_eq!(receipt["records"][0]["capture_quality"], "best_effort");
    assert_eq!(receipt["execution"], "degraded", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "degraded", "receipt: {receipt}");
    assert_eq!(receipt["failure_reason"], "capture_quality_degraded");
    assert!(
        restored
            .lock()
            .unwrap()
            .iter()
            .any(|bytes| bytes == STATE_BYTES),
        "degraded oracle is vacuous: saved bytes never reached the restore hook"
    );
}

#[test]
fn mixed_unsupported_processor_is_partial_not_restored() {
    let (_root, bundle, mut app, restored, create_count) =
        saved_project_fixture_with_processors("mixed-unsupported", 2);
    republish_manifest_with(&bundle, |manifest| {
        for (index, entry) in manifest.entries.iter_mut().enumerate() {
            let PluginStateOutcome::Captured {
                blob_digest,
                blob_len,
                ..
            } = entry.outcome.clone()
            else {
                panic!("fixture entries must start captured");
            };
            entry.outcome = if index == 0 {
                PluginStateOutcome::Unsupported
            } else {
                PluginStateOutcome::Captured {
                    quality: StateCaptureQuality::Coordinated,
                    blob_digest,
                    blob_len,
                }
            };
        }
    });
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy(Arc::clone(&restored), Arc::clone(&create_count)),
    )
    .unwrap();

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["records"].as_array().unwrap().len(), 2);
    assert_eq!(receipt["records"][0]["outcome"], "pre_execution_skipped");
    assert_eq!(
        receipt["records"][0]["pre_execution"]["outcome"],
        "unsupported"
    );
    assert_eq!(receipt["records"][1]["outcome"], "applied");
    assert_eq!(receipt["execution"], "partial", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "degraded", "receipt: {receipt}");
    assert_eq!(receipt["failure_reason"], "partial_restore");
    assert_ne!(receipt["verdict"], "restored");
    let applied_states = restored.lock().unwrap();
    assert_eq!(
        applied_states.len(),
        1,
        "partial oracle must apply exactly one record"
    );
    assert_eq!(applied_states[0], INITIAL_BYTES);
}

#[test]
fn project_new_is_typed_noop_and_missing_saved_state_is_typed_skip() {
    let root = scratch("noop");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    compose_product_routing_with_policy(&mut app, None, empty_policy()).unwrap();
    let info = app
        .project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["verdict"], "no_op", "receipt: {receipt}");
    assert_eq!(receipt["failure_reason"], "new_project_no_saved_state");

    insert_processor(&mut app);
    app.project_save().unwrap();
    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["verdict"], "skipped", "receipt: {receipt}");
    assert_eq!(receipt["selection"], "no_candidates", "receipt: {receipt}");
    assert_eq!(receipt["failure_reason"], "no_candidates");
}

#[test]
fn empty_registry_after_saved_state_is_artifact_unavailable_not_success() {
    let (_root, _bundle, mut app, _restored, _create_count) =
        saved_project_fixture("empty-registry");
    compose_product_routing_with_policy(&mut app, None, empty_policy()).unwrap();
    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["selection"], "selected", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "unavailable", "receipt: {receipt}");
    assert_eq!(receipt["failure_reason"], "artifact_unavailable");
    assert!(restored_never_called(&info));
}

fn restored_never_called(info: &serde_json::Value) -> bool {
    info["engine_reattach"]["state_restore"]["records"]
        .as_array()
        .is_none_or(Vec::is_empty)
}

#[test]
fn corrupt_blob_is_failed_pre_execution_restore_not_restored() {
    let (_root, bundle, mut app, restored, create_count) = saved_project_fixture("corrupt");
    let blobs = bundle.join("plugin-state").join("blobs");
    let blob_path = fs::read_dir(&blobs)
        .unwrap()
        .next()
        .expect("one blob")
        .unwrap()
        .path();
    fs::write(blob_path, b"corrupt-bytes").unwrap();
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy(Arc::clone(&restored), Arc::clone(&create_count)),
    )
    .unwrap();

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["selection"], "selected", "receipt: {receipt}");
    assert_eq!(
        receipt["admission"], "standard_planned",
        "receipt: {receipt}"
    );
    assert_ne!(receipt["verdict"], "restored", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "failed", "receipt: {receipt}");
    assert_eq!(
        receipt["failure_reason"], "blob_corrupt",
        "receipt: {receipt}"
    );
    assert_eq!(receipt["records"][0]["outcome"], "pre_execution_skipped");
    assert!(
        receipt["failure_causes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cause| cause["kind"] == "pre_execution"
                && cause["outcome"]["outcome"] == "failed"
                && cause["outcome"]["kind"] == "corrupt"),
        "exact corrupt cause missing: {receipt}"
    );
    assert!(
        restored.lock().unwrap().is_empty(),
        "corrupt bytes reached the plugin restore hook"
    );
}

#[test]
fn missing_blob_is_distinct_pre_execution_restore_failure() {
    let (_root, bundle, mut app, restored, create_count) = saved_project_fixture("missing-blob");
    let blobs = bundle.join("plugin-state").join("blobs");
    let blob_path = fs::read_dir(&blobs)
        .unwrap()
        .next()
        .expect("one blob")
        .unwrap()
        .path();
    fs::remove_file(blob_path).unwrap();
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy(Arc::clone(&restored), Arc::clone(&create_count)),
    )
    .unwrap();

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["selection"], "selected", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "failed", "receipt: {receipt}");
    assert_eq!(
        receipt["failure_reason"], "blob_missing",
        "receipt: {receipt}"
    );
    assert_eq!(receipt["records"][0]["outcome"], "pre_execution_skipped");
    assert!(
        receipt["failure_causes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cause| cause["kind"] == "pre_execution"
                && cause["outcome"]["outcome"] == "failed"
                && cause["outcome"]["kind"] == "missing"),
        "exact missing cause missing: {receipt}"
    );
    assert!(
        restored.lock().unwrap().is_empty(),
        "missing blob reached the plugin restore hook"
    );
}

#[test]
fn stable_identity_mismatch_is_binding_unavailable_not_store_failure() {
    let (_root, bundle, mut app, restored, create_count) = saved_project_fixture("rebind");
    republish_manifest_with(&bundle, |manifest| {
        for entry in &mut manifest.entries {
            if let Some(binding) = &mut entry.binding {
                binding.version = "0.2.0".into();
            }
        }
    });
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy(Arc::clone(&restored), Arc::clone(&create_count)),
    )
    .unwrap();

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["selection"], "selected", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "failed", "receipt: {receipt}");
    assert_eq!(
        receipt["failure_reason"], "binding_unavailable",
        "receipt: {receipt}"
    );
    assert_eq!(receipt["records"][0]["outcome"], "pre_execution_skipped");
    assert!(
        receipt["failure_causes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cause| cause["kind"] == "pre_execution"
                && cause["outcome"]["outcome"] == "needs_rebind"),
        "exact needs-rebind cause missing: {receipt}"
    );
    assert!(
        restored.lock().unwrap().is_empty(),
        "identity-mismatched bytes reached the plugin restore hook"
    );
}

#[test]
fn project_open_uses_same_restore_receipt_vocabulary() {
    let (_root, bundle, mut app, restored, create_count) = saved_project_fixture("open");
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy(Arc::clone(&restored), Arc::clone(&create_count)),
    )
    .unwrap();

    let info = app.project_open(bundle.to_str().unwrap()).unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["operation"], "open");
    assert_eq!(receipt["selection"], "selected", "receipt: {receipt}");
    assert_eq!(receipt["execution"], "applied", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "restored", "receipt: {receipt}");
    assert!(
        restored
            .lock()
            .unwrap()
            .iter()
            .any(|bytes| bytes == STATE_BYTES),
        "open did not apply saved bytes"
    );
}

#[test]
fn boot_composition_after_project_open_restores_saved_state() {
    let (_root, bundle, app, restored, create_count) = saved_project_fixture("boot");
    drop(app);
    let mut booted = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    booted.project_open(bundle.to_str().unwrap()).unwrap();
    compose_product_routing_with_policy(
        &mut booted,
        Some(bundle.clone()),
        stateful_policy(Arc::clone(&restored), Arc::clone(&create_count)),
    )
    .unwrap();

    let receipt = booted.project_info()["plugin_state_restore"].clone();
    assert_eq!(receipt["operation"], "boot");
    assert_eq!(receipt["selection"], "selected", "receipt: {receipt}");
    assert_eq!(receipt["execution"], "applied", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "restored", "receipt: {receipt}");
    assert!(
        restored
            .lock()
            .unwrap()
            .iter()
            .any(|bytes| bytes == STATE_BYTES),
        "boot did not apply saved bytes"
    );
}

#[test]
fn coverage_gap_only_is_degraded_without_blocking_byte_application() {
    let (_root, _bundle, mut app, restored, create_count) = saved_project_fixture("coverage-only");
    arm_restore_coverage_extra_processor_for_fault_test(ProcessorId::new(u128::MAX - 4_242));
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy(Arc::clone(&restored), Arc::clone(&create_count)),
    )
    .unwrap();

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["coverage_issue_count"], 1, "receipt: {receipt}");
    assert_eq!(
        receipt["coverage_issues"][0]["kind"], "endpoint_without_project_processor",
        "coverage stream must be measured: {receipt}"
    );
    assert_eq!(
        receipt["records"][0]["outcome"], "applied",
        "receipt: {receipt}"
    );
    assert_eq!(receipt["records"][0]["parameter_enumeration"], "current");
    assert_eq!(receipt["execution"], "degraded", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "degraded", "receipt: {receipt}");
    assert_eq!(receipt["failure_reason"], "coverage_mismatch");
    assert!(
        receipt["failure_causes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cause| cause["kind"] == "coverage_mismatch"),
        "coverage cause missing: {receipt}"
    );
    assert!(
        restored
            .lock()
            .unwrap()
            .iter()
            .any(|bytes| bytes == STATE_BYTES),
        "coverage oracle is vacuous: saved bytes never reached the restore hook"
    );
}

#[test]
fn activate_failure_during_restore_stops_before_start_processing() {
    let (_root, _bundle, mut app, restored, create_count) = saved_project_fixture("fail-activate");
    let lifecycle: LifecycleLog = Arc::new(Mutex::new(Vec::new()));
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy_with_faults(
            Arc::clone(&restored),
            Arc::clone(&create_count),
            Arc::clone(&lifecycle),
            false,
            true,
            false,
        ),
    )
    .unwrap();

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["execution"], "failed", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "failed", "receipt: {receipt}");
    assert_eq!(receipt["failure_reason"], "lifecycle_failed");
    assert_eq!(receipt["records"][0]["lifecycle_stage"], "activate");
    assert_eq!(receipt["records"][0]["rollback"], "unavailable");
    assert_eq!(receipt["atomicity"], "non_atomic_rollback_unavailable");
    assert!(
        restored
            .lock()
            .unwrap()
            .iter()
            .any(|bytes| bytes == STATE_BYTES),
        "activate fault never passed through restore_state"
    );
    let events = lifecycle.lock().unwrap();
    let restore_index = events
        .iter()
        .rposition(|event| *event == "restore_state")
        .expect("restore hook must be observed before activate failure");
    assert_eq!(
        &events[restore_index - 2..],
        &[
            "stop_processing",
            "deactivate",
            "restore_state",
            "enumerate_parameters",
            "activate"
        ],
        "activate failure must stop before start_processing: {events:?}"
    );
}

#[test]
fn start_failure_during_restore_stops_after_activate() {
    let (_root, _bundle, mut app, restored, create_count) = saved_project_fixture("fail-start");
    let lifecycle: LifecycleLog = Arc::new(Mutex::new(Vec::new()));
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy_with_faults(
            Arc::clone(&restored),
            Arc::clone(&create_count),
            Arc::clone(&lifecycle),
            false,
            false,
            true,
        ),
    )
    .unwrap();

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["execution"], "failed", "receipt: {receipt}");
    assert_eq!(receipt["verdict"], "failed", "receipt: {receipt}");
    assert_eq!(receipt["failure_reason"], "lifecycle_failed");
    assert_eq!(receipt["records"][0]["lifecycle_stage"], "start_processing");
    assert_eq!(receipt["records"][0]["rollback"], "unavailable");
    assert!(
        restored
            .lock()
            .unwrap()
            .iter()
            .any(|bytes| bytes == STATE_BYTES),
        "start fault never passed through restore_state"
    );
    let events = lifecycle.lock().unwrap();
    let restore_index = events
        .iter()
        .rposition(|event| *event == "restore_state")
        .expect("restore hook must be observed before start failure");
    assert_eq!(
        &events[restore_index - 2..],
        &[
            "stop_processing",
            "deactivate",
            "restore_state",
            "enumerate_parameters",
            "activate",
            "start_processing"
        ],
        "start failure must stop at start_processing: {events:?}"
    );
}

#[test]
fn bundle_blob_filesystem_read_fault_is_typed_store_failure() {
    let (_root, bundle, mut app, restored, create_count) = saved_project_fixture("blob-fs-fault");
    compose_product_routing_with_policy(
        &mut app,
        None,
        stateful_policy(Arc::clone(&restored), Arc::clone(&create_count)),
    )
    .unwrap();

    let positive = app.project_reload().unwrap();
    let positive_receipt = &positive["engine_reattach"]["state_restore"];
    assert_eq!(
        positive_receipt["verdict"], "restored",
        "positive control: {positive_receipt}"
    );
    let positive_restore_count = restored.lock().unwrap().len();
    assert!(
        positive_restore_count > 0,
        "positive control never restored bytes"
    );

    let blob_dir = bundle.join("plugin-state").join("blobs");
    let blob_path = fs::read_dir(&blob_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_file())
        .expect("published blob file");
    let digest = synvelis_project::ContentDigest::sha256(STATE_BYTES);
    assert_eq!(
        blob_path.file_name().unwrap().to_str().unwrap(),
        synvelis_project::digest_hex(&digest)
    );
    assert_eq!(
        fs::read(&blob_path).unwrap(),
        STATE_BYTES,
        "positive readback"
    );
    fs::remove_file(&blob_path).unwrap();
    fs::create_dir(&blob_path).unwrap();
    assert!(
        fs::read(&blob_path).is_err(),
        "filesystem fault did not make blob unreadable"
    );

    let info = app.project_reload().unwrap();
    let receipt = &info["engine_reattach"]["state_restore"];
    assert_eq!(receipt["verdict"], "failed", "receipt: {receipt}");
    assert_eq!(
        receipt["failure_reason"], "store_failed",
        "receipt: {receipt}"
    );
    assert_eq!(receipt["records"][0]["outcome"], "pre_execution_skipped");
    assert_eq!(
        receipt["records"][0]["pre_execution"]["outcome"], "store_failed",
        "exact cause: {receipt}"
    );
    assert_eq!(
        receipt["records"][0]["pre_execution"]["operation"], "blob_read",
        "exact operation: {receipt}"
    );
    assert_eq!(
        restored.lock().unwrap().len(),
        positive_restore_count,
        "restore hook must not be reached after blob read fault"
    );
    let _ = fs::remove_dir(&blob_path);
}

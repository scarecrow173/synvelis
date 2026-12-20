//! Shared TIM-04 headless plugin-state fixture helpers.

use std::fs;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ruviform_audio_core::ChannelLayout;
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventList,
    ParamFlags, ParamId, ParamInfo, ParamInfoOwned, Plugin, PluginDescriptor, PluginFactory,
    PluginProcessor, PrepareError, ProcessConfig, ProcessContext, ProcessResult,
    StateCaptureCapability, StateCaptureContext, StateCaptureResponse, TransportInfo, erase,
};
use ruviform_plugin_host::HostError;
use ruviform_ui::BackendReport;

use synvelis_app::composition::{ProductPluginComposition, ProductRoutingReattachPolicy};
use synvelis_app::{ProductPlugin, SessionEngineConfig, SynvelisApp, compose_routing_engine};
use synvelis_player::driver::PumpPolicy;
use synvelis_project::{
    BuildBudget, BuildMode, DirectoryBundleStore, PluginRef, PluginStateManifest,
    PluginStateOrderingKey, PluginStateOutcome, PluginStateStore, ProcessorBinding, ProcessorId,
    ProjectController, ProjectOp, ProjectRevision, RoutingActivationState, StateCaptureQuality,
    parse_plugin_state_manifest,
};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) fn scratch(name: &str) -> PathBuf {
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

pub(crate) fn session_config(media_root: PathBuf) -> SessionEngineConfig {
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

pub(crate) const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim04-restore-at-attach",
    name: "TIM-04 Restore At Attach",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};

pub(crate) const STATE_BYTES: &[u8] = b"tim04-restore-at-attach-state-v1";
pub(crate) const INITIAL_BYTES: &[u8] = b"tim04-fresh-instance-initial-state";

pub(crate) const TEST_PARAMS: [ParamInfo; 1] = [ParamInfo {
    id: ParamId(7),
    name: "Gain",
    unit: "",
    min_value: 0.0,
    max_value: 1.0,
    default_value: 0.0,
    flags: ParamFlags::AUTOMATABLE,
}];

pub(crate) const STEREO_BUSES: [BusDescriptor; 2] = [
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

pub(crate) type RestoreLog = Arc<Mutex<Vec<Vec<u8>>>>;
pub(crate) type LifecycleLog = Arc<Mutex<Vec<&'static str>>>;

#[derive(Copy, Clone, Default)]
pub(crate) struct RestoreFaults(u8);

impl RestoreFaults {
    pub(crate) const FAIL_RESTORE: Self = Self(1);
    pub(crate) const FAIL_ACTIVATE_AFTER_RESTORE: Self = Self(1 << 1);
    pub(crate) const FAIL_START_AFTER_RESTORE: Self = Self(1 << 2);
    pub(crate) const FAIL_ENUMERATE_AFTER_RESTORE: Self = Self(1 << 3);

    pub(crate) fn empty() -> Self {
        Self::default()
    }

    pub(crate) fn insert(&mut self, fault: Self) {
        self.0 |= fault.0;
    }

    fn contains(self, fault: Self) -> bool {
        self.0 & fault.0 != 0
    }
}

pub(crate) struct TestPlugin {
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
        if self
            .faults
            .contains(RestoreFaults::FAIL_ENUMERATE_AFTER_RESTORE)
            && self.restore_state_seen
        {
            return Err(HostError::PluginFailed);
        }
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
    fn state_capture_capability(&self) -> StateCaptureCapability {
        StateCaptureCapability::declared()
    }
    fn begin_state_capture(&mut self, _context: StateCaptureContext) -> Result<(), HostError> {
        Ok(())
    }
    fn capture_state_with_agreement(
        &mut self,
        context: StateCaptureContext,
    ) -> Result<StateCaptureResponse, HostError> {
        Ok(StateCaptureResponse {
            bytes: self.state.clone(),
            token: context.token(),
        })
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

pub(crate) struct TestFactory {
    pub(crate) create_count: Arc<AtomicUsize>,
    pub(crate) restored: RestoreLog,
    pub(crate) lifecycle: LifecycleLog,
    pub(crate) faults: RestoreFaults,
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

pub(crate) fn insert_processor(app: &mut SynvelisApp) -> ProcessorId {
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

pub(crate) fn compose_and_activate(
    app: &mut SynvelisApp,
    root: &std::path::Path,
    factory: TestFactory,
) -> synvelis_app::SessionRoutingEngine {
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
    engine
}

pub(crate) fn stateful_policy(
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

pub(crate) fn stateful_policy_with_lifecycle(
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

pub(crate) fn stateful_policy_with_faults(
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

pub(crate) fn empty_policy() -> ProductRoutingReattachPolicy {
    ProductRoutingReattachPolicy::new(|| Ok(ProductPluginComposition::empty()))
}

pub(crate) fn republish_manifest_with(
    bundle: &Path,
    mutate: impl FnOnce(&mut PluginStateManifest),
) -> String {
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

pub(crate) fn republish_manifest_quality(bundle: &Path, quality: StateCaptureQuality) {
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

pub(crate) fn saved_project_fixture(
    name: &str,
) -> (PathBuf, PathBuf, SynvelisApp, RestoreLog, Arc<AtomicUsize>) {
    saved_project_fixture_with_processors(name, 1)
}

pub(crate) fn saved_project_fixture_with_processors(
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
    (root, bundle, app, restored, create_count)
}

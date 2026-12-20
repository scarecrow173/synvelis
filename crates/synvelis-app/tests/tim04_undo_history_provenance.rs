//! TIM-04 save-path wiring acceptance (synvelis#128 slice A): the
//! production `syn.project.save` path captures plugin state through the
//! composition-owned host, persists it into the bundle `plugin-state/`
//! subtree, correlates the manifest with the landed project
//! revision/head, and surfaces an honest typed receipt in
//! `syn.project.save` / `syn.project.info`.
//!
//! The fixture composes through [`compose_routing_engine`] — the same
//! production root `synvelis-native` uses — and drives saves through
//! `SynvelisApp::project_save`, never through the test-only
//! `StatefulRoutingComposition::capture_plugin_state` seam.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ruviform_audio_core::ChannelLayout;
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventList,
    ParamInfo, Plugin, PluginDescriptor, PluginFactory, PluginProcessor, PrepareError,
    ProcessConfig, ProcessContext, ProcessResult, TransportInfo, erase, erase_sendable,
};
use ruviform_plugin_host::HostError;
use ruviform_ui::BackendReport;

use synvelis_app::{ProductPlugin, SessionEngineConfig, SynvelisApp, compose_routing_engine};
use synvelis_player::driver::PumpPolicy;
use synvelis_project::{
    BuildBudget, BuildMode, PluginRef, ProcessorBinding, ProcessorId, ProjectController, ProjectOp,
    ProjectRevision, RoutingActivationState,
};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-tim04sw-{}-{}-{}",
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

const STATEFUL_DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim04-save-stateful",
    name: "TIM-04 Stateful",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};

const STATE_BYTES: &[u8] = b"tim04-plugin-state-v1";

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

struct TestPlugin {
    descriptor: &'static PluginDescriptor,
    stateful: bool,
}

impl PluginProcessor for TestPlugin {
    fn prepare(
        &mut self,
        _config: &ProcessConfig,
        _context: &mut ProcessContext,
    ) -> Result<(), PrepareError> {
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
        *self.descriptor
    }
    fn params(&self) -> &[ParamInfo] {
        &[]
    }
    fn buses(&self) -> Option<&[BusDescriptor]> {
        Some(&STEREO_BUSES)
    }
    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        if self.stateful {
            Ok(STATE_BYTES.to_vec())
        } else {
            Err(HostError::Unsupported)
        }
    }
}

struct TestFactory {
    descriptor: &'static PluginDescriptor,
    stateful: bool,
}

impl PluginFactory for TestFactory {
    fn descriptor(&self) -> PluginDescriptor {
        *self.descriptor
    }
    fn create(&self) -> Box<dyn ErasedPlugin> {
        erase(TestPlugin {
            descriptor: self.descriptor,
            stateful: self.stateful,
        })
    }
    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        Some(erase_sendable(TestPlugin {
            descriptor: self.descriptor,
            stateful: self.stateful,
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

fn insert_processor(app: &mut SynvelisApp, descriptor: &PluginDescriptor) -> ProcessorId {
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
                descriptor: descriptor.id.into(),
                version: "0.1.0".into(),
                capability_revision: 0,
            }),
            sidechain_input: false,
        },
    );
    *c.live().routing.processors.keys().next_back().unwrap()
}

/// Composes the production routing engine over the test factory and
/// drives it to RT-observed activation. Returns the active generation.
fn compose_and_activate(
    app: &mut SynvelisApp,
    root: &std::path::Path,
    factory: TestFactory,
) -> u64 {
    let engine = compose_routing_engine(
        app,
        session_config(root.join("media")),
        vec![ProductPlugin {
            factory: Box::new(factory),
            params: Vec::new(),
        }],
    );
    let rev = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "tim04".into(),
            },
            rev,
        )
        .unwrap();
    engine.run(2, PumpPolicy::Every(1)).unwrap();
    let receipt = engine.receipt().expect("receipt after run");
    match receipt.state {
        RoutingActivationState::Active { generation, .. } => generation,
        ref other => panic!("expected Active receipt, got {other:?}"),
    }
}

fn plugin_state_dir(bundle: &std::path::Path) -> PathBuf {
    bundle.join("plugin-state")
}

use synvelis_project::controller::history_provenance::{
    ManifestCorrelation, ManifestUnknownEvidence, NotCapturedEvidence,
};
use synvelis_project::plugin_state::plugin_state_manifest_name;

/// Unique production publish is reflected as manifest-correlation
/// provenance, and undo carries that provenance with the saved content.
#[test]
fn production_save_marks_unique_manifest_selected_and_undo_carries_provenance() {
    let root = scratch("prov-selected");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
    insert_processor(&mut app, &STATEFUL_DESCRIPTOR);
    compose_and_activate(
        &mut app,
        &root,
        TestFactory {
            descriptor: &STATEFUL_DESCRIPTOR,
            stateful: true,
        },
    );

    let info = app.project_save().unwrap();
    let ps = &info["plugin_state"];
    assert_eq!(ps["status"], "published", "receipt: {ps}");
    let manifest_name = ps["manifest_name"].as_str().unwrap().to_string();
    let manifest_digest = ps["manifest_digest"].as_str().unwrap().to_string();
    let saved_revision = ps["project_revision"].as_u64().unwrap();

    let provenance = app.workspace().session().live_content_provenance();
    assert_eq!(
        provenance.content_revision(),
        ProjectRevision(saved_revision)
    );
    match provenance.manifest_correlation() {
        ManifestCorrelation::Selected {
            manifest_name: actual_name,
            manifest_digest: actual_digest,
        } => {
            assert_eq!(actual_name, &manifest_name);
            assert_eq!(actual_digest.to_string(), manifest_digest);
        }
        other => panic!("expected selected provenance, got {other:?}"),
    }

    let rev = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "after-save".into(),
            },
            rev,
        )
        .unwrap();
    assert!(matches!(
        app.workspace()
            .session()
            .live_content_provenance()
            .manifest_correlation(),
        ManifestCorrelation::Unsaved
    ));
    assert!(app.workspace_mut().session_mut().undo().unwrap());
    let restored = app.workspace().session().live_content_provenance();
    assert_eq!(restored.content_revision(), ProjectRevision(saved_revision));
    assert!(
        app.workspace().session().revision().0 > saved_revision,
        "undo must advance the live revision instead of rewinding it"
    );
    assert!(matches!(
        restored.manifest_correlation(),
        ManifestCorrelation::Selected { .. }
    ));
}

/// No capture-capable composition keeps project save successful while
/// provenance records positive not-captured evidence.
#[test]
fn production_save_without_capture_composition_is_not_captured_not_unknown() {
    let root = scratch("prov-not-captured");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();

    let info = app.project_save().unwrap();
    assert_eq!(info["saved"], true);
    assert_eq!(info["plugin_state"]["status"], "not_captured");
    assert_eq!(
        info["plugin_state"]["not_captured_reason"],
        "processors_empty"
    );
    assert!(matches!(
        app.workspace()
            .session()
            .live_content_provenance()
            .manifest_correlation(),
        ManifestCorrelation::NotCaptured {
            evidence: NotCapturedEvidence::CaptureNotAttempted
        }
    ));
    assert!(info.get("history_provenance").is_none());
}

/// A second valid manifest for the same project/revision/head makes
/// schema-v1 correlation ambiguous without turning the production save
/// itself into a failure.
#[test]
fn production_save_with_multiple_matching_manifests_is_ambiguous_fail_closed() {
    let root = scratch("prov-ambiguous");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
    insert_processor(&mut app, &STATEFUL_DESCRIPTOR);
    compose_and_activate(
        &mut app,
        &root,
        TestFactory {
            descriptor: &STATEFUL_DESCRIPTOR,
            stateful: true,
        },
    );

    let first = app.project_save().unwrap();
    assert_eq!(first["plugin_state"]["status"], "published");
    let first_name = first["plugin_state"]["manifest_name"].as_str().unwrap();
    let manifest_path = plugin_state_dir(&bundle).join("manifests").join(first_name);
    let mut tampered = fs::read(&manifest_path).unwrap();
    assert_eq!(tampered.pop(), Some(b'}'));
    tampered.extend_from_slice(b" }");
    let tampered_name = plugin_state_manifest_name(&tampered);
    assert_ne!(tampered_name, first_name);
    fs::write(
        plugin_state_dir(&bundle)
            .join("manifests")
            .join(&tampered_name),
        tampered,
    )
    .unwrap();

    let second = app.project_save().unwrap();
    assert_eq!(
        second["plugin_state"]["status"], "published",
        "ambiguous correlation must not rewrite the capture/publish receipt"
    );
    assert_eq!(second["saved"], true);
    match app
        .workspace()
        .session()
        .live_content_provenance()
        .manifest_correlation()
    {
        ManifestCorrelation::Ambiguous { evidence } => {
            let names = match evidence {
                synvelis_project::controller::history_provenance::ManifestAmbiguityEvidence::MultipleMatchingManifests { candidate_names } => candidate_names,
            };
            assert!(names.len() >= 2, "ambiguous names: {names:?}");
            assert!(names.contains(&tampered_name));
        }
        other => panic!("expected ambiguous provenance, got {other:?}"),
    }
}

/// A store-level capture/publish failure keeps the landed project save
/// successful but cannot become selected provenance. The scan failure is
/// explicit unknown evidence rather than silent success.
#[test]
fn production_save_with_plugin_state_store_failure_is_unknown_not_selected() {
    let root = scratch("prov-store-failure");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
    insert_processor(&mut app, &STATEFUL_DESCRIPTOR);
    compose_and_activate(
        &mut app,
        &root,
        TestFactory {
            descriptor: &STATEFUL_DESCRIPTOR,
            stateful: true,
        },
    );
    fs::write(bundle.join("plugin-state"), b"not a directory").unwrap();

    let info = app.project_save().unwrap();
    assert_eq!(info["saved"], true);
    assert_eq!(info["plugin_state"]["status"], "failed");
    assert_eq!(info["plugin_state"]["failure"]["kind"], "store");
    match app
        .workspace()
        .session()
        .live_content_provenance()
        .manifest_correlation()
    {
        ManifestCorrelation::Unknown { evidence } => assert!(matches!(
            evidence,
            ManifestUnknownEvidence::ScanFailed { .. }
        )),
        other => panic!("store failure must not become selected: {other:?}"),
    }
}

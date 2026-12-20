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

use serde_json::Value;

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

const STATELESS_DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim04-save-stateless",
    name: "TIM-04 Stateless",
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

/// Positive production path: capture-capable live composition, save
/// correlation, bundle readback and receipt surface all agree.
#[test]
fn save_with_live_capture_composition_publishes_correlated_manifest() {
    let root = scratch("capture");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
    insert_processor(&mut app, &STATEFUL_DESCRIPTOR);
    let generation = compose_and_activate(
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
    assert_eq!(ps["policy"], "standard");
    assert_eq!(ps["capture_generation"].as_u64().unwrap(), generation);
    assert_eq!(
        ps["project_revision"].as_u64().unwrap(),
        info["revision"].as_u64().unwrap(),
        "manifest correlation must use the landed revision"
    );
    let manifest_name = ps["manifest_name"].as_str().unwrap();
    assert!(
        manifest_name.starts_with("ps-"),
        "manifest name: {manifest_name}"
    );
    let project_head = ps["project_head"].as_str().unwrap();
    assert_ne!(project_head, "");

    // Bundle readback: HEAD names the receipt's manifest; the manifest
    // bytes digest-match the receipt and correlate the same head.
    let state_dir = plugin_state_dir(&bundle);
    let head = fs::read_to_string(state_dir.join("HEAD")).unwrap();
    assert_eq!(head.trim(), manifest_name);
    let manifest_bytes = fs::read(state_dir.join("manifests").join(manifest_name)).unwrap();
    let manifest: Value = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(
        manifest["project_revision"].as_u64().unwrap(),
        ps["project_revision"].as_u64().unwrap()
    );
    assert_eq!(manifest["project_head"].as_str().unwrap(), project_head);
    let expected_name = synvelis_project::plugin_state::plugin_state_manifest_name(&manifest_bytes);
    assert_eq!(
        expected_name, manifest_name,
        "manifest name is content-derived"
    );
    // Digest-level readback: the receipt's `manifest_digest` is the
    // digest of the bytes actually read back from the bundle — never
    // just a self-consistent file name.
    let readback_digest = synvelis_project::ContentDigest::sha256(&manifest_bytes).to_string();
    assert_eq!(
        readback_digest,
        ps["manifest_digest"].as_str().unwrap(),
        "receipt manifest_digest must match the readback bytes digest"
    );

    // Exactly one captured record; blob bytes read back verbatim and
    // digest-match the record. Quality is recorded, never inflated.
    assert_eq!(ps["summary"]["processors"], 1);
    let record = &ps["records"][0];
    assert_eq!(record["outcome"]["outcome"], "captured", "record: {record}");
    let quality = record["outcome"]["quality"].as_str().unwrap();
    assert!(
        matches!(quality, "coordinated" | "quiescent" | "best_effort"),
        "unexpected quality {quality}"
    );
    let digest = record["outcome"]["blob_digest"].as_str().unwrap();
    let hex = digest.strip_prefix("sha256:").unwrap();
    let blob = fs::read(state_dir.join("blobs").join(hex)).unwrap();
    assert_eq!(blob, STATE_BYTES);
    assert_eq!(
        synvelis_project::ContentDigest::sha256(&blob).to_string(),
        digest,
        "blob readback bytes must digest-match the manifest record"
    );
    if quality == "best_effort" {
        assert_eq!(
            ps["summary"]["exact"], 0,
            "BestEffort never counts as exact"
        );
    }

    // `saved` stays the project fact; the receipt is additive and the
    // same object surfaces through `syn.project.info`.
    assert_eq!(info["saved"], true);
    let info2 = app.project_info();
    assert_eq!(info2["plugin_state"]["manifest_name"], ps["manifest_name"]);
}

/// A stateless plugin publishes an honest `unsupported` record under
/// `Standard` — never exact, never a blob-less fake digest.
#[test]
fn save_with_stateless_plugin_records_unsupported_not_exact() {
    let root = scratch("stateless");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
    insert_processor(&mut app, &STATELESS_DESCRIPTOR);
    compose_and_activate(
        &mut app,
        &root,
        TestFactory {
            descriptor: &STATELESS_DESCRIPTOR,
            stateful: false,
        },
    );

    let info = app.project_save().unwrap();
    let ps = &info["plugin_state"];
    assert_eq!(ps["status"], "published", "receipt: {ps}");
    assert_eq!(ps["summary"]["processors"], 1);
    assert_eq!(ps["summary"]["unsupported"], 1);
    assert_eq!(ps["summary"]["exact"], 0);
    let record = &ps["records"][0];
    assert_eq!(record["outcome"]["outcome"], "unsupported");
    assert!(record["outcome"].get("blob_digest").is_none());
}

/// No capture composition (no engine at all): the project save itself
/// succeeds and the receipt says `not_captured` with the typed reason —
/// no plugin-state tree is created.
#[test]
fn save_without_capture_composition_is_honest_not_captured() {
    let root = scratch("nocomposition");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
    insert_processor(&mut app, &STATEFUL_DESCRIPTOR);

    let info = app.project_save().unwrap();
    assert_eq!(info["saved"], true);
    let ps = &info["plugin_state"];
    assert_eq!(ps["status"], "not_captured", "receipt: {ps}");
    assert_eq!(ps["not_captured_reason"], "composition_unavailable");
    assert!(ps.get("manifest_name").is_none());
    assert!(!plugin_state_dir(&bundle).join("HEAD").exists());
}

/// No routing processors at all: typed `no_plugin_processors`, no empty
/// manifest posing as exact evidence.
#[test]
fn save_without_plugin_processors_reports_no_plugin_processors() {
    let root = scratch("noplugins");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();

    let info = app.project_save().unwrap();
    let ps = &info["plugin_state"];
    assert_eq!(ps["status"], "not_captured", "receipt: {ps}");
    assert_eq!(ps["not_captured_reason"], "processors_empty");
    assert!(ps.get("manifest_name").is_none());
    assert!(!plugin_state_dir(&bundle).exists());
}

/// Before the first save of a session, `project_info` carries no
/// `plugin_state` field — absence never implies exactness.
#[test]
fn project_info_has_no_plugin_state_before_first_save() {
    let root = scratch("nosaveyet");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    let info = app
        .project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
    assert!(
        info.get("plugin_state").is_none(),
        "new project must not carry a receipt"
    );
    assert!(app.project_info().get("plugin_state").is_none());
}

/// Negative oracle: a project-save CAS conflict fails the save and
/// leaves the plugin-state HEAD exactly where the previous successful
/// save put it — no manifest claims a head that never landed.
#[test]
fn project_save_conflict_publishes_no_false_manifest() {
    let root = scratch("conflict");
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
    let first_manifest = first["plugin_state"]["manifest_name"]
        .as_str()
        .unwrap()
        .to_string();
    let state_dir = plugin_state_dir(&bundle);
    let head_before = fs::read_to_string(state_dir.join("HEAD")).unwrap();
    let manifests_before = fs::read_dir(state_dir.join("manifests")).unwrap().count();

    // A competing writer moves the bundle HEAD — the controller's CAS
    // expectation no longer matches, so the next save must fail.
    fs::write(bundle.join("HEAD"), "snap-conflicting-write").unwrap();
    let result = app.project_save();
    assert!(result.is_err(), "CAS conflict must fail the project save");

    // No new manifest, no HEAD movement: the failed save published
    // nothing into the plugin-state tree.
    let head_after = fs::read_to_string(state_dir.join("HEAD")).unwrap();
    assert_eq!(head_after, head_before);
    assert_eq!(head_after.trim(), first_manifest);
    let manifests_after = fs::read_dir(state_dir.join("manifests")).unwrap().count();
    assert_eq!(manifests_after, manifests_before);
}

/// Repeated saves correlate each new manifest with its own landed
/// revision/head — a stale manifest is never re-claimed.
#[test]
fn repeated_save_correlates_the_new_landed_head() {
    let root = scratch("repeat");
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
    let rev = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "tim04-b".into(),
            },
            rev,
        )
        .unwrap();
    let second = app.project_save().unwrap();

    let first_rev = first["plugin_state"]["project_revision"].as_u64().unwrap();
    let second_rev = second["plugin_state"]["project_revision"].as_u64().unwrap();
    assert!(
        second_rev > first_rev,
        "revisions must advance: {first_rev} -> {second_rev}"
    );
    assert_ne!(
        first["plugin_state"]["project_head"], second["plugin_state"]["project_head"],
        "each save lands a distinct head"
    );
    let state_dir = plugin_state_dir(&bundle);
    let head = fs::read_to_string(state_dir.join("HEAD")).unwrap();
    assert_eq!(
        head.trim(),
        second["plugin_state"]["manifest_name"].as_str().unwrap()
    );
}

/// Capture composition is installed but routing never reached the
/// RT-observed Active state: typed `generation_inactive`, no manifest.
#[test]
fn save_without_active_generation_reports_generation_inactive() {
    let root = scratch("inactive");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
    insert_processor(&mut app, &STATEFUL_DESCRIPTOR);
    let engine = compose_routing_engine(
        &mut app,
        session_config(root.join("media")),
        vec![ProductPlugin {
            factory: Box::new(TestFactory {
                descriptor: &STATEFUL_DESCRIPTOR,
                stateful: true,
            }),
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
    // Never `run` the engine: the activation receipt never reaches the
    // RT-observed Active state, so capture must refuse honestly.
    let active = engine.receipt().and_then(|receipt| match receipt.state {
        RoutingActivationState::Active { generation, .. } => Some(generation),
        _ => None,
    });
    assert_eq!(active, None, "precondition: no active generation");

    let info = app.project_save().unwrap();
    assert_eq!(info["saved"], true);
    let ps = &info["plugin_state"];
    assert_eq!(ps["status"], "not_captured", "receipt: {ps}");
    assert_eq!(ps["not_captured_reason"], "generation_inactive");
    assert!(ps.get("manifest_name").is_none());
    assert!(!plugin_state_dir(&bundle).join("HEAD").exists());
}

/// An unresolved binding never produces captured or exact evidence —
/// the save either degrades to a typed `not_captured` or publishes a
/// blob-less failed record, but never a fake exact state.
#[test]
fn save_with_unresolved_binding_never_records_exact_state() {
    let root = scratch("unresolved");
    let bundle = root.join("proj");
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".to_string()));
    app.project_new(bundle.to_str().unwrap(), Some("tim04"))
        .unwrap();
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
            binding: ProcessorBinding::Unresolved {
                descriptor: STATEFUL_DESCRIPTOR.id.into(),
            },
            sidechain_input: false,
        },
    );
    let engine = compose_routing_engine(
        &mut app,
        session_config(root.join("media")),
        vec![ProductPlugin {
            factory: Box::new(TestFactory {
                descriptor: &STATEFUL_DESCRIPTOR,
                stateful: true,
            }),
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
    // Drive the engine best-effort; whether activation succeeds or the
    // unresolved processor fails the publish closed, the oracle below
    // is the same: no captured/exact evidence may appear.
    let _ = engine.run(2, PumpPolicy::Every(1));

    let info = app.project_save().unwrap();
    assert_eq!(info["saved"], true);
    let ps = &info["plugin_state"];
    if ps["status"] == "published" {
        assert_eq!(
            ps["summary"]["exact"], 0,
            "unresolved binding must never count as exact: {ps}"
        );
        for record in ps["records"].as_array().unwrap() {
            assert_ne!(
                record["outcome"]["outcome"], "captured",
                "unresolved binding must never capture: {record}"
            );
        }
    } else {
        assert_eq!(
            ps["status"], "not_captured",
            "unresolved must degrade honestly, got: {ps}"
        );
    }
}

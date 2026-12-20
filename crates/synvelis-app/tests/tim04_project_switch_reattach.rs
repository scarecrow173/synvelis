//! TIM04-UH-B00 project-switch engine re-attach oracle (synvelis#128).
//! The tests drive production project operations and the production
//! composition policy seam, never a test-only re-attach path.

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use ruviform_audio_core::ChannelLayout;
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventList,
    ParamInfo, Plugin, PluginDescriptor, PluginFactory, PluginProcessor, PrepareError,
    ProcessConfig, ProcessContext, ProcessResult, TransportInfo, erase, erase_sendable,
};
use ruviform_plugin_host::{HostError, OutOfProcessSpec};
use ruviform_ui::ipc::{ErrorBody, Event as UiEvent};
use ruviform_ui::{
    BackendReport, CallOutcome, DataRegistry, OpInfo, Service, ServiceContext, UiRuntime,
};
use synvelis_app::composition::{
    ProductOutOfProcessPlugin, ProductPluginComposition, ProductPluginRegistryRebuildError,
    ProductRoutingReattachPolicy, compose_product_routing, compose_product_routing_with_policy,
};
use synvelis_app::{AppService, OPS, ProductPlugin, SynvelisApp};
use synvelis_project::{PluginRef, ProcessorBinding, ProcessorId, ProjectOp};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-tim04ra-{}-{}-{}",
        name,
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

struct SharedService(Rc<std::cell::RefCell<AppService>>);

impl Service for SharedService {
    fn ops(&self) -> &'static [OpInfo] {
        OPS
    }

    fn call(
        &mut self,
        op: &str,
        params: &Value,
        ctx: &mut ServiceContext<'_>,
    ) -> Result<CallOutcome, ErrorBody> {
        self.0.borrow_mut().call(op, params, ctx)
    }
}

struct Fixture {
    svc: Rc<std::cell::RefCell<AppService>>,
    rt: UiRuntime,
}

fn fixture() -> Fixture {
    let app = SynvelisApp::new(BackendReport::available("webview", "test-0.1".to_string()));
    let svc = Rc::new(std::cell::RefCell::new(AppService::new(app)));
    let mut rt = UiRuntime::new(DataRegistry::new());
    rt.register_service(SharedService(Rc::clone(&svc)))
        .expect("register AppService");
    Fixture { svc, rt }
}

fn call(rt: &mut UiRuntime, op: &str, params: Value) -> (bool, Option<Value>, Option<ErrorBody>) {
    let events = rt.dispatch_op("test-1", op, params);
    events
        .iter()
        .find_map(|e| match e {
            UiEvent::Result {
                ok, data, error, ..
            } => Some((*ok, data.clone(), error.clone())),
            _ => None,
        })
        .expect("one result event")
}

fn control_status(fx: &mut Fixture) -> Value {
    let (ok, data, error) = call(&mut fx.rt, "syn.control.status", json!({}));
    assert!(ok, "syn.control.status failed: {error:?}");
    data.expect("status data")
}

fn empty_policy(counter: Rc<Cell<usize>>) -> ProductRoutingReattachPolicy {
    ProductRoutingReattachPolicy::new(move || {
        counter.set(counter.get() + 1);
        Ok(ProductPluginComposition::empty())
    })
}

fn install_empty_policy(app: &mut SynvelisApp, counter: Rc<Cell<usize>>) {
    compose_product_routing_with_policy(app, None, empty_policy(counter))
        .expect("empty boot policy");
}

#[test]
fn project_new_open_and_reload_emit_typed_reattach_receipts() {
    let mut fx = fixture();
    compose_product_routing(fx.svc.borrow_mut().app_mut(), None);

    let first = scratch("first");
    let info = fx
        .svc
        .borrow_mut()
        .app_mut()
        .project_new(first.to_str().unwrap(), Some("first"))
        .expect("project.new");
    let receipt = &info["engine_reattach"];
    assert_eq!(receipt["operation"], "new");
    assert_eq!(receipt["outcome"], "attached");
    assert_eq!(receipt["registry_rebuild"], "empty");
    assert_eq!(receipt["media_root"], "available");
    assert_eq!(receipt["engine_attached"], true);
    assert_eq!(receipt["revision_publish"], "published");
    assert_eq!(receipt["endpoint_state"], "published_inactive");
    assert_eq!(receipt["endpoint_count"], 0);
    assert_eq!(receipt["report_drain"], "installed");
    assert_eq!(receipt["capture_composition"], "installed");
    assert_eq!(receipt["plugin_editor_host"], "installed");
    assert!(
        receipt.get("media_path").is_none(),
        "receipt carries no path"
    );

    let status = control_status(&mut fx);
    assert_eq!(status["engine"], true);
    assert_eq!(status["generation"], receipt["generation"]);
    assert!(status["active_generation"].is_null());
    assert_eq!(status["drain"]["attached"], false);

    let opened = scratch("opened");
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_new(opened.to_str().unwrap(), Some("opened"))
        .expect("seed opened project");
    let info = fx
        .svc
        .borrow_mut()
        .app_mut()
        .project_open(opened.to_str().unwrap())
        .expect("project.open");
    assert_eq!(info["engine_reattach"]["operation"], "open");
    assert_eq!(info["engine_reattach"]["outcome"], "attached");

    let info = fx
        .svc
        .borrow_mut()
        .app_mut()
        .project_reload()
        .expect("project.reload");
    assert_eq!(info["engine_reattach"]["operation"], "reload");
    assert_eq!(info["engine_reattach"]["outcome"], "attached");
}

#[test]
fn rebuildable_policy_is_rebuilt_for_every_project_switch() {
    let fx = fixture();
    let counter = Rc::new(Cell::new(0));
    install_empty_policy(fx.svc.borrow_mut().app_mut(), Rc::clone(&counter));
    assert_eq!(counter.get(), 1, "boot validates the rebuildable policy");

    let one = scratch("one");
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_new(one.to_str().unwrap(), Some("one"))
        .expect("project.new");
    assert_eq!(counter.get(), 2);

    let two = scratch("two");
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_new(two.to_str().unwrap(), Some("two"))
        .expect("seed project.open");
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_open(two.to_str().unwrap())
        .expect("project.open");
    assert!(
        counter.get() >= 4,
        "each project switch rebuilds a fresh registry composition"
    );
}

#[test]
fn registry_rebuild_failure_is_typed_and_leaves_no_stale_pairing() {
    let mut fx = fixture();
    let counter = Rc::new(Cell::new(0));
    let policy_counter = Rc::clone(&counter);
    let policy = ProductRoutingReattachPolicy::new(move || {
        policy_counter.set(policy_counter.get() + 1);
        if policy_counter.get() == 1 {
            Ok(ProductPluginComposition::empty())
        } else {
            Err(ProductPluginRegistryRebuildError::new(
                "injected rebuild failure",
            ))
        }
    });
    compose_product_routing_with_policy(fx.svc.borrow_mut().app_mut(), None, policy)
        .expect("boot rebuild succeeds");

    let bundle = scratch("registry-failure");
    let info = fx
        .svc
        .borrow_mut()
        .app_mut()
        .project_new(bundle.to_str().unwrap(), Some("failure"))
        .expect("project operation remains successful");
    let receipt = &info["engine_reattach"];
    assert_eq!(receipt["outcome"], "not_attached");
    assert_eq!(receipt["registry_rebuild"], "failed");
    assert_eq!(receipt["media_root"], "not_evaluated");
    assert_eq!(receipt["failure_reason"], "registry_rebuild_failed");
    assert_eq!(receipt["engine_attached"], false);
    assert_eq!(receipt["plugin_editor_host"], "not_installed");

    let status = control_status(&mut fx);
    assert_eq!(status["engine"], false);
    assert!(status["generation"].is_null());
    assert_eq!(status["drain"]["attached"], false);
}

#[test]
fn unavailable_media_root_is_typed_and_leaves_no_stale_pairing() {
    let mut fx = fixture();
    compose_product_routing(fx.svc.borrow_mut().app_mut(), None);
    let bundle = scratch("media-file");
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_new(bundle.to_str().unwrap(), Some("media"))
        .expect("seed project");
    let media = bundle.join("media");
    if media.is_dir() {
        fs::remove_dir_all(&media).unwrap();
    }
    fs::write(&media, b"not a directory").unwrap();

    let info = fx
        .svc
        .borrow_mut()
        .app_mut()
        .project_open(bundle.to_str().unwrap())
        .expect("project operation remains successful");
    let receipt = &info["engine_reattach"];
    assert_eq!(receipt["outcome"], "not_attached");
    assert_eq!(receipt["registry_rebuild"], "empty");
    assert_eq!(receipt["media_root"], "unavailable");
    assert_eq!(receipt["failure_reason"], "media_root_unavailable");
    assert_eq!(receipt["engine_attached"], false);
    assert_eq!(receipt["plugin_editor_host"], "not_installed");

    let status = control_status(&mut fx);
    assert_eq!(status["engine"], false);
    assert!(status["generation"].is_null());
    assert_eq!(status["drain"]["attached"], false);
}

const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim04-reattach",
    name: "TIM-04 Reattach",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};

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

struct TestPlugin;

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
        DESCRIPTOR
    }
    fn params(&self) -> &[ParamInfo] {
        &[]
    }
    fn buses(&self) -> Option<&[BusDescriptor]> {
        Some(&STEREO_BUSES)
    }
    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        Ok(b"state".to_vec())
    }
}

struct TestFactory;

impl PluginFactory for TestFactory {
    fn descriptor(&self) -> PluginDescriptor {
        DESCRIPTOR
    }
    fn create(&self) -> Box<dyn ErasedPlugin> {
        erase(TestPlugin)
    }
    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        Some(erase_sendable(TestPlugin))
    }
}

fn plugin_policy(counter: Rc<Cell<usize>>) -> ProductRoutingReattachPolicy {
    ProductRoutingReattachPolicy::new(move || {
        counter.set(counter.get() + 1);
        Ok(ProductPluginComposition::in_process(vec![ProductPlugin {
            factory: Box::new(TestFactory),
            params: Vec::new(),
        }]))
    })
}

fn insert_processor(app: &mut SynvelisApp) -> ProcessorId {
    let c = app.workspace_mut().session_mut().controller_mut();
    let apply = |c: &mut synvelis_project::ProjectController, op: ProjectOp| {
        c.apply(synvelis_project::Command {
            expected_revision: c.live_revision(),
            op,
        })
        .unwrap()
    };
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

#[test]
fn open_rebinds_plugin_endpoints_on_the_new_generation() {
    let mut fx = fixture();
    let counter = Rc::new(Cell::new(0));
    compose_product_routing_with_policy(
        fx.svc.borrow_mut().app_mut(),
        None,
        plugin_policy(Rc::clone(&counter)),
    )
    .expect("plugin boot policy");
    let bundle = scratch("plugin-open");
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_new(bundle.to_str().unwrap(), Some("plugin"))
        .expect("project.new");
    insert_processor(fx.svc.borrow_mut().app_mut());
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_save()
        .expect("save processor revision");

    let info = fx
        .svc
        .borrow_mut()
        .app_mut()
        .project_open(bundle.to_str().unwrap())
        .expect("project.open");
    let receipt = &info["engine_reattach"];
    assert_eq!(receipt["operation"], "open");
    assert_eq!(receipt["outcome"], "attached");
    assert_eq!(receipt["registry_rebuild"], "rebuilt");
    assert_eq!(receipt["revision_publish"], "published");
    assert_eq!(receipt["endpoint_state"], "published_inactive");
    assert_eq!(receipt["endpoint_count"], 1);
    assert_eq!(receipt["report_drain"], "installed");
    assert_eq!(receipt["capture_composition"], "installed");
    assert_eq!(receipt["plugin_editor_host"], "installed");

    let status = control_status(&mut fx);
    assert_eq!(status["engine"], true);
    assert_eq!(status["generation"], receipt["generation"]);
    assert!(status["active_generation"].is_null());
}

#[test]
fn composition_failure_is_typed_and_leaves_no_stale_pairing() {
    let mut fx = fixture();
    let counter = Rc::new(Cell::new(0));
    let policy_counter = Rc::clone(&counter);
    let policy = ProductRoutingReattachPolicy::new(move || {
        policy_counter.set(policy_counter.get() + 1);
        if policy_counter.get() == 1 {
            return Ok(ProductPluginComposition::empty());
        }
        let route = || ProductOutOfProcessPlugin {
            spec: OutOfProcessSpec::new(DESCRIPTOR, std::ffi::OsString::from("missing-runner")),
            params: Vec::new(),
        };
        Ok(ProductPluginComposition {
            plugins: Vec::new(),
            out_of_process: vec![route(), route()],
            boundaries: Vec::new(),
        })
    });
    compose_product_routing_with_policy(fx.svc.borrow_mut().app_mut(), None, policy)
        .expect("boot rebuild succeeds");

    let bundle = scratch("composition-failure");
    let info = fx
        .svc
        .borrow_mut()
        .app_mut()
        .project_new(bundle.to_str().unwrap(), Some("composition"))
        .expect("project operation remains successful");
    let receipt = &info["engine_reattach"];
    assert_eq!(receipt["outcome"], "not_attached");
    assert_eq!(receipt["registry_rebuild"], "rebuilt");
    assert_eq!(receipt["media_root"], "available");
    assert_eq!(receipt["failure_reason"], "composition_failed");
    assert_eq!(receipt["engine_attached"], false);
    assert_eq!(receipt["plugin_editor_host"], "not_installed");

    let status = control_status(&mut fx);
    assert_eq!(status["engine"], false);
    assert!(status["generation"].is_null());
    assert_eq!(status["drain"]["attached"], false);
}

fn insert_unresolved_processor(app: &mut SynvelisApp) -> ProcessorId {
    let c = app.workspace_mut().session_mut().controller_mut();
    let apply = |c: &mut synvelis_project::ProjectController, op: ProjectOp| {
        c.apply(synvelis_project::Command {
            expected_revision: c.live_revision(),
            op,
        })
        .unwrap()
    };
    apply(c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    apply(
        c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "missing".into(),
            binding: ProcessorBinding::Unresolved {
                descriptor: "org.synvelis.test.missing".into(),
            },
            sidechain_input: false,
        },
    );
    *c.live().routing.processors.keys().next_back().unwrap()
}

#[test]
fn catch_up_publish_failure_is_degraded_typed_evidence() {
    let mut fx = fixture();
    compose_product_routing(fx.svc.borrow_mut().app_mut(), None);
    let bundle = scratch("publish-failure");
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_new(bundle.to_str().unwrap(), Some("publish"))
        .expect("project.new");
    insert_unresolved_processor(fx.svc.borrow_mut().app_mut());
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_save()
        .expect("save unresolved processor revision");

    let info = fx
        .svc
        .borrow_mut()
        .app_mut()
        .project_open(bundle.to_str().unwrap())
        .expect("project.open");
    let receipt = &info["engine_reattach"];
    assert_eq!(receipt["outcome"], "degraded");
    assert_eq!(receipt["revision_publish"], "failed");
    assert_eq!(receipt["failure_reason"], "initial_revision_publish_failed");
    assert_eq!(receipt["engine_attached"], true);
    assert_eq!(receipt["generation"], Value::Null);
    assert_eq!(receipt["endpoint_state"], "not_published");
    assert_eq!(receipt["endpoint_count"], 0);
    assert_eq!(receipt["report_drain"], "installed");
    assert_eq!(receipt["capture_composition"], "installed");
    assert_eq!(receipt["plugin_editor_host"], "installed");

    let status = control_status(&mut fx);
    assert_eq!(status["engine"], true);
    assert!(status["generation"].is_null());
    assert!(status["surface"].is_null());
}

#[test]
fn plugin_dock_restore_uses_fresh_reattached_host() {
    let fx = fixture();
    let counter = Rc::new(Cell::new(0));
    let policy_counter = Rc::clone(&counter);
    let policy = ProductRoutingReattachPolicy::new(move || {
        policy_counter.set(policy_counter.get() + 1);
        if policy_counter.get() <= 2 {
            Ok(ProductPluginComposition::in_process(vec![ProductPlugin {
                factory: Box::new(TestFactory),
                params: Vec::new(),
            }]))
        } else {
            Ok(ProductPluginComposition::empty())
        }
    });
    compose_product_routing_with_policy(fx.svc.borrow_mut().app_mut(), None, policy)
        .expect("boot policy");
    let bundle = scratch("dock-fresh-host");
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_new(bundle.to_str().unwrap(), Some("dock"))
        .expect("project.new");
    let processor = insert_processor(fx.svc.borrow_mut().app_mut());
    fx.svc
        .borrow_mut()
        .app_mut()
        .project_save()
        .expect("save processor revision");

    let (project_id, instance) = {
        let app = fx.svc.borrow();
        let app = app.app();
        let project = app.workspace().session().project();
        let instance = project.plugin_instances.instances[&processor].id.get();
        (
            app.project_info()["project_id"]
                .as_str()
                .expect("tagged project id")
                .to_owned(),
            instance,
        )
    };
    let sidecar = json!({
        "format": "synvelis-plugin-docks/1",
        "project_id": project_id,
        "panels": [{
            "view_id": "view-9",
            "snapshot": {
                "instance": instance,
                "placement": "docked",
                "size": [800.0, 600.0],
                "origin": [0.0, 0.0],
                "scale_factor": 1.0,
                "visible": true,
            },
        }],
    });
    fs::write(
        bundle.join("plugin-docks.json"),
        serde_json::to_vec_pretty(&sidecar).unwrap(),
    )
    .unwrap();

    let info = fx
        .svc
        .borrow_mut()
        .app_mut()
        .project_open(bundle.to_str().unwrap())
        .expect("project.open");
    assert_eq!(info["engine_reattach"]["engine_attached"], true);
    assert_eq!(info["plugin_docks"]["restored"], 0);
    assert_eq!(
        info["plugin_docks"]["rejected"][0]["reason"], "unknown_instance",
        "restore must not accept the instance through the retired host pairing: {info}"
    );
}

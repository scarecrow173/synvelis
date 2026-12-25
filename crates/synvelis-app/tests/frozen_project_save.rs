//! #1145: actual `AppService`, independent owner delivery barriers, real bundle CAS.

use std::{
    cell::RefCell,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use ruviform_ui::{
    BackendReport, CallOutcome, DataRegistry, OpInfo, Service, ServiceContext, UiRuntime,
    dock::ViewInstanceId,
    ipc::{ErrorBody, Event},
};
use serde_json::{Value, json};
use synvelis_app::{AppService, SessionEngineConfig, SynvelisApp, compose_routing_engine};
use synvelis_project::{
    Command, CounterIdGenerator, DirectoryBundleStore, PluginRef, ProcessorBinding, Project,
    ProjectController, ProjectId, ProjectOp, ProjectStore, snapshot::ContentDigest, snapshot_name,
};

use synvelis_workspace::LibraryJobKind;

struct SharedService(Rc<RefCell<AppService>>);
impl Service for SharedService {
    fn ops(&self) -> &'static [OpInfo] {
        self.0.borrow().ops()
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

static FIXTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn claim_fixture_root(parent: &Path, sequence: &AtomicU64) -> PathBuf {
    loop {
        let nonce = sequence.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!("sv1145-{}-{nonce}", std::process::id()));
        // Claim ownership atomically. A previous run may have left a
        // directory (including after PID reuse); never reuse or remove it.
        match fs::create_dir(&candidate) {
            Ok(()) => return candidate,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => panic!(
                "create frozen-save fixture root {}: {error}",
                candidate.display()
            ),
        }
    }
}

struct Fixture {
    rt: UiRuntime,
    service: Rc<RefCell<AppService>>,
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = claim_fixture_root(&synvelis_test_support::test_tmp_dir(), &FIXTURE_SEQUENCE);
        let bundle = root.join("bundle");
        let service = Rc::new(RefCell::new(AppService::new(SynvelisApp::new(
            BackendReport::available("headless-frozen-save", "test".into()),
        ))));
        let mut rt = UiRuntime::new(DataRegistry::new());
        rt.register_service(SharedService(Rc::clone(&service)))
            .unwrap();
        let mut fixture = Self {
            rt,
            service,
            root,
            bundle,
        };
        fixture.call(
            "syn.project.new",
            json!({ "path": fixture.bundle, "name": "base" }),
        );
        fixture
    }
    fn call(&mut self, op: &str, params: Value) -> Value {
        let events = self.rt.dispatch_op("frozen-save", op, params);
        if op.starts_with("syn.project.save.") || op == "syn.window.lifecycle" {
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, Event::Job { .. })),
                "a frozen-save step must not report a separate render or runtime job"
            );
        }
        events
            .into_iter()
            .find_map(|event| {
                if let Event::Result {
                    ok, data, error, ..
                } = event
                {
                    assert!(ok, "{op}: {error:?}");
                    data
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("no result for {op}"))
    }
    fn begin(&mut self, retry: Option<&Value>) -> u64 {
        let info = self.call("syn.project.save.status", json!({}));
        let accepted = self.call(
            "syn.project.save.begin",
            json!({
                "project_id": info["project_id"], "owner_epoch": info["owner_epoch"],
                "expected_revision": info["revision"], "retry": retry
            }),
        );
        assert_eq!(accepted["state"], "accepted", "{accepted}");
        accepted["job"].as_u64().unwrap()
    }
    fn status(&mut self, job: u64) -> Value {
        self.call("syn.project.save.status", json!({ "job": job }))
    }
    fn advance(&self, job: u64) {
        self.service.borrow_mut().app_mut().advance_frozen_save(job);
    }
    fn named(&self, name: &str) {
        let mut app = self.service.borrow_mut();
        let session = app.app_mut().workspace_mut().session_mut();
        session
            .apply(
                ProjectOp::SetProjectName {
                    name: name.to_owned(),
                },
                session.revision(),
            )
            .unwrap();
    }
    fn add_library_job(&self, name: &str) {
        let service = self.service.borrow();
        let ledger = service.app().workspace().library().jobs();
        ledger.lock().unwrap().begin(
            name.to_owned(),
            LibraryJobKind::PreviewFetch,
            ViewInstanceId::new(1).unwrap(),
            None,
            None,
        );
    }
    fn saved_library_jobs(&self) -> Vec<String> {
        let value: Value =
            serde_json::from_slice(&fs::read(self.bundle.join("library-jobs.json")).unwrap())
                .unwrap();
        value["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|job| job["job_key"].as_str().unwrap().to_owned())
            .collect()
    }
    fn compose_plugin_free(&self) {
        let mut service = self.service.borrow_mut();
        let _engine = compose_routing_engine(
            service.app_mut(),
            SessionEngineConfig {
                media_root: self.bundle.join("media"),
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
                budget: synvelis_project::BuildBudget {
                    max_nodes: 4_096,
                    max_connections: 16_384,
                    max_frames: 512,
                },
                mode: synvelis_project::BuildMode::Realtime,
                runtime_instance: synvelis_project::RuntimeInstanceId(1),
                device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
                engine_config_generation: 1,
            },
            Vec::new(),
        );
    }
    fn insert_opaque_processor(&self) {
        let mut service = self.service.borrow_mut();
        let session = service.app_mut().workspace_mut().session_mut();
        session
            .apply(
                ProjectOp::AddTrack {
                    name: "Opaque plug-in".into(),
                },
                session.revision(),
            )
            .unwrap();
        let track_id = *session.project().tracks.keys().next_back().unwrap();
        session
            .apply(ProjectOp::AddTrackStrip { track_id }, session.revision())
            .unwrap();
        let strip_id = session
            .project()
            .routing
            .strip_of_track(track_id)
            .unwrap()
            .id;
        session
            .apply(
                ProjectOp::InsertProcessor {
                    strip_id,
                    index: 0,
                    name: "Opaque".into(),
                    binding: ProcessorBinding::Resolved(PluginRef {
                        descriptor: "org.synvelis.test.frozen-save-opaque".into(),
                        version: "0.1.0".into(),
                        capability_revision: 0,
                    }),
                    sidechain_input: false,
                },
                session.revision(),
            )
            .unwrap();
    }
    fn snapshot_leaves(&self) -> Vec<std::ffi::OsString> {
        let mut entries: Vec<_> = fs::read_dir(self.bundle.join("snapshots"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        entries.sort();
        entries
    }

    fn head(&self) -> String {
        self.store().head().unwrap().unwrap()
    }
    fn store(&self) -> DirectoryBundleStore {
        DirectoryBundleStore::open_existing(&self.bundle).unwrap()
    }
    fn await_prepare(&mut self, job: u64) -> Value {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let state = self.status(job);
            if state["state"] != "accepted" {
                return state;
            }
            assert!(Instant::now() < until, "worker did not deliver preparation");
            self.advance(job);
            std::thread::yield_now();
        }
    }
    fn deliver(&mut self, job: u64) -> Value {
        self.advance(job);
        self.status(job)
    }
    fn history(&self) -> Vec<Project> {
        self.service
            .borrow()
            .app()
            .workspace()
            .session()
            .controller()
            .history_states()
            .cloned()
            .collect()
    }
    fn persisted(&self, head: &str, name: &str, digest: &Value) {
        let store = self.store();
        assert_eq!(store.head().unwrap().as_deref(), Some(head));
        let snapshot = store.read_snapshot(head).unwrap();
        assert_eq!(fs::read(self.bundle.join("main.json")).unwrap(), snapshot);
        assert_eq!(*digest, ContentDigest::sha256(&snapshot).to_string());
        let mut reopened = ProjectController::new(
            Project::new(ProjectId::new(0), "fresh"),
            Box::new(CounterIdGenerator::new(0)),
        );
        reopened.load(&store).unwrap();
        assert_eq!(reopened.live().name, name);
        assert_eq!(reopened.saved().unwrap().head, head);
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn frozen_save_fixture_roots_are_claimed_concurrently_without_reusing_existing_dir() {
    use std::{collections::BTreeSet, sync::Barrier, thread};
    // Distinct, owned parent; deliberately force a stale-candidate collision
    // independently of actual system-clock granularity.
    let parent = claim_fixture_root(&synvelis_test_support::test_tmp_dir(), &FIXTURE_SEQUENCE);
    let stale = parent.join(format!("sv1145-{}-0", std::process::id()));
    fs::create_dir(&stale).unwrap();
    fs::write(stale.join("sentinel"), b"prior owner").unwrap();
    let sequence = AtomicU64::new(0);
    let barrier = Barrier::new(4);
    let claimed = thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    claim_fixture_root(&parent, &sequence)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect::<BTreeSet<_>>()
    });
    assert_eq!(claimed.len(), 4);
    assert_eq!(sequence.load(Ordering::Relaxed), 5);
    assert!(!claimed.contains(&stale));
    assert!(claimed.iter().all(|path| path.is_dir()));
    assert_eq!(fs::read(stale.join("sentinel")).unwrap(), b"prior owner");
    fs::remove_dir_all(parent).unwrap();
}

#[test]
fn frozen_save_overlapping_jobs_never_rewind_and_keep_live_dirty() {
    for newer_first in [true, false] {
        let mut f = Fixture::new();
        f.compose_plugin_free();
        for rev in 1..=119 {
            f.named(&format!("r{rev}"));
        }
        f.call("syn.project.save", json!({}));
        let base = f.head();
        assert_eq!(base, "r119.json");
        f.named("r120");
        f.add_library_job("preview-r120");
        let older = f.begin(None);
        f.named("r121");
        f.add_library_job("preview-r121");
        let newer = f.begin(None);
        f.add_library_job("preview-after-admission");
        assert_eq!(f.status(older)["expected_head"], base);
        assert_eq!(f.status(newer)["expected_head"], base);
        f.named("r122");
        f.named("r123");
        let history = f.history();
        let recording = f.call("syn.recording.info", json!({}));

        // Both actual workers prepare while Live has moved. Preparation
        // alone has no I/O authority to change HEAD. The two owner delivery
        // barriers control the ordering independently of thread schedules.
        let older_prepared = f.await_prepare(older);
        let newer_prepared = f.await_prepare(newer);
        assert_eq!(older_prepared["state"], "prepared");
        assert_eq!(newer_prepared["state"], "prepared");
        assert_eq!(f.head(), base);
        let (first, second, winning_head, winning_name) = if newer_first {
            (newer, older, "r121.json", "r121")
        } else {
            (older, newer, "r120.json", "r120")
        };
        let winner = f.deliver(first);
        assert_eq!(winner["state"], "durable");
        assert_eq!(winner["saved_head"], winning_head);
        let loser = f.deliver(second);
        assert_eq!(loser["state"], "conflict");
        assert_eq!(loser["actual"], winning_head);
        f.persisted(winning_head, winning_name, &winner["snapshot_sha256"]);
        let saved_jobs = f.saved_library_jobs();
        assert!(saved_jobs.iter().any(|job| job == "preview-r120"));
        assert_eq!(
            saved_jobs.iter().any(|job| job == "preview-r121"),
            newer_first
        );
        assert!(
            !saved_jobs
                .iter()
                .any(|job| job == "preview-after-admission")
        );
        assert_eq!(f.deliver(first), winner);
        assert_eq!(f.deliver(second), loser);
        if !newer_first {
            let retry = f.begin(Some(
                &json!({ "job": newer, "expected_head": winning_head }),
            ));
            assert_eq!(
                f.await_prepare(retry)["snapshot_sha256"],
                newer_prepared["snapshot_sha256"]
            );
            let retried = f.deliver(retry);
            assert_eq!(retried["state"], "durable");
            f.persisted("r121.json", "r121", &retried["snapshot_sha256"]);
            let saved_jobs = f.saved_library_jobs();
            assert!(saved_jobs.iter().any(|job| job == "preview-r121"));
            assert!(
                !saved_jobs
                    .iter()
                    .any(|job| job == "preview-after-admission")
            );
        }
        let info = f.call("syn.project.info", json!({}));
        assert_eq!(info["revision"], 123);
        assert_eq!(info["name"], "r123");
        assert_eq!(f.history(), history);
        assert_eq!(f.call("syn.recording.info", json!({})), recording);
        assert_eq!(f.head(), "r121.json");
    }
}

#[test]
fn frozen_save_rejects_retired_owner_and_separates_publish_from_side_effects() {
    let mut f = Fixture::new();
    let base = f.head();
    f.named("retired, same bundle");
    let retired = f.begin(None);
    assert_eq!(f.await_prepare(retired)["state"], "prepared");
    let old_scope = f.call("syn.project.save.status", json!({}));
    f.call("syn.project.reload", json!({}));
    let new_scope = f.call("syn.project.save.status", json!({}));
    assert_eq!(old_scope["project_id"], new_scope["project_id"]);
    assert_ne!(old_scope["owner_epoch"], new_scope["owner_epoch"]);
    assert_eq!(
        f.call(
            "syn.project.save.begin",
            json!({
                "project_id": new_scope["project_id"], "expected_revision": new_scope["revision"],
                "owner_epoch": old_scope["owner_epoch"],
            })
        )["state"],
        "stale-request"
    );
    assert_eq!(f.deliver(retired)["state"], "retired");
    assert_eq!(f.head(), base);

    f.named("cancelled");
    let cancelled = f.begin(None);
    assert_eq!(f.await_prepare(cancelled)["state"], "prepared");
    assert_eq!(
        f.call("syn.project.save.cancel", json!({ "job": cancelled }))["state"],
        "cancelled"
    );
    assert_eq!(f.deliver(cancelled)["state"], "cancelled");
    assert_eq!(f.head(), base);

    f.named("before-head obstruction");
    let obstructed = f.begin(None);
    let prep = f.await_prepare(obstructed);
    let blocked =
        f.bundle
            .join("snapshots")
            .join(snapshot_name(synvelis_project::ProjectRevision(
                prep["revision"].as_u64().unwrap(),
            )));
    fs::create_dir(&blocked).unwrap();
    assert_eq!(f.deliver(obstructed)["state"], "before-head-failed");
    assert_eq!(f.head(), base);
    fs::remove_dir(&blocked).unwrap();

    f.named("external writer wins");
    let external_loser = f.begin(None);
    assert_eq!(f.await_prepare(external_loser)["state"], "prepared");
    let mut store = f.store();
    let mut other = ProjectController::new(
        Project::new(ProjectId::new(0), "external"),
        Box::new(CounterIdGenerator::new(0)),
    );
    other.load(&store).unwrap();
    other
        .apply(Command {
            op: ProjectOp::SetProjectName {
                name: "external persisted".into(),
            },
            expected_revision: other.live_revision(),
        })
        .unwrap();
    let external = other.save(&mut store).unwrap();
    let loser = f.deliver(external_loser);
    assert_eq!(loser["state"], "conflict");
    assert_eq!(loser["actual"], external.head);
    assert_eq!(f.head(), external.head);
    f.call("syn.project.reload", json!({}));

    let durable_head = assert_post_head_failure_keeps_live_and_redo(&mut f);

    f.named("retired in another bundle");
    let other_owner = f.begin(None);
    assert_eq!(f.await_prepare(other_owner)["state"], "prepared");
    let other_bundle = f.root.join("other-project");
    f.call(
        "syn.project.new",
        json!({ "path": other_bundle, "name": "different owner" }),
    );
    assert_eq!(f.deliver(other_owner)["state"], "retired");
    assert_eq!(f.head(), durable_head);
}

fn assert_post_head_failure_keeps_live_and_redo(f: &mut Fixture) -> String {
    f.named("durable even if main fails");
    let post_head = f.begin(None);
    // Keep a later Live change and a real nonempty redo stack while the
    // captured snapshot completes. This undo can collect a worker result,
    // but the distinct next owner turn is the first eligible HEAD attempt.
    f.named("kept live after HEAD");
    f.named("undone redo control");
    assert_eq!(f.call("syn.project.undo", json!({}))["undone"], true);
    let live_before = f.call("syn.project.info", json!({}));
    assert_eq!(live_before["name"], "kept live after HEAD");
    let history_before = f.history();
    let recording_before = f.call("syn.recording.info", json!({}));
    assert_eq!(f.await_prepare(post_head)["state"], "prepared");
    let main = f.bundle.join("main.json");
    fs::remove_file(&main).unwrap();
    fs::create_dir(&main).unwrap();
    f.call("syn.window.lifecycle", json!({ "event": "tick" }));
    let outcome = f.status(post_head);
    assert_eq!(outcome["state"], "durable");
    assert_eq!(outcome["sidecars"]["main.json"], "failed");
    assert_eq!(outcome["sidecars"]["library-jobs.json"], "published");
    assert_eq!(outcome["sidecars"]["plugin-docks.json"], "published");
    assert_eq!(outcome["head"], f.head());
    assert_eq!(f.deliver(post_head), outcome);
    fs::remove_dir(main).unwrap();
    let live_after = f.call("syn.project.info", json!({}));
    assert_eq!(live_after["revision"], live_before["revision"]);
    assert_eq!(live_after["name"], live_before["name"]);
    assert_eq!(f.history(), history_before);
    assert_eq!(f.call("syn.recording.info", json!({})), recording_before);
    assert_eq!(f.call("syn.project.redo", json!({}))["redone"], true);
    assert_eq!(
        f.call("syn.project.info", json!({}))["name"],
        "undone redo control"
    );
    assert_eq!(f.head(), outcome["head"].as_str().unwrap());

    outcome["head"].as_str().unwrap().to_owned()
}

#[test]
fn frozen_save_opaque_processor_is_unsupported_before_preparation_or_head_io() {
    let mut f = Fixture::new();
    let old_head = f.head();
    let old_leaves = f.snapshot_leaves();
    let sidecars = ["main.json", "library-jobs.json", "plugin-docks.json"];
    let old_bytes = sidecars.map(|name| fs::read(f.bundle.join(name)).unwrap());
    f.insert_opaque_processor();
    let scope = f.call("syn.project.save.status", json!({}));
    assert_eq!(scope["available"], false);
    let refused = f.call(
        "syn.project.save.begin",
        json!({
            "project_id": scope["project_id"], "owner_epoch": scope["owner_epoch"],
            "expected_revision": scope["revision"]
        }),
    );
    assert_eq!(
        refused,
        json!({ "state": "unsupported-opaque-plugin-state" })
    );
    f.call("syn.window.lifecycle", json!({ "event": "tick" }));
    assert_eq!(f.head(), old_head);
    assert_eq!(f.snapshot_leaves(), old_leaves);
    assert_eq!(
        sidecars.map(|name| fs::read(f.bundle.join(name)).unwrap()),
        old_bytes
    );
}

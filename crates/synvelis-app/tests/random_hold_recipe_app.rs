//! End-to-end product IPC and revision/identity boundaries, without hardware.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use ruviform_media_core::{MediaTime, TimeBase};
use ruviform_ui::ipc::{ErrorBody, Event};
use ruviform_ui::{
    BackendReport, CallOutcome, DataRegistry, OpInfo, Service, ServiceContext, UiRuntime,
};
use serde_json::{Value, json};
use synvelis_app::{AppService, SynvelisApp};
use synvelis_project::{
    BeatPoint, ControlOwner, ControlPosition, ModulationSourceId, ParameterRole, Polarity, Project,
    ProjectOp, SourceKind, Transform, evaluate_control_at,
};

const OP: &str = "syn.control.random_hold";

struct Shared(Rc<RefCell<AppService>>);

impl Service for Shared {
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

struct Fixture {
    runtime: UiRuntime,
    service: Rc<RefCell<AppService>>,
    root: PathBuf,
}

impl Fixture {
    fn new(case: &str) -> Self {
        let root = synvelis_test_support::test_tmp_dir()
            .join(format!("synvelis-hold-{}-{case}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let backend = BackendReport::available("headless", "test".into());
        let service = Rc::new(RefCell::new(AppService::new(SynvelisApp::new(backend))));
        let mut runtime = UiRuntime::new(DataRegistry::new());
        runtime
            .register_service(Shared(Rc::clone(&service)))
            .unwrap();
        let mut fixture = Self {
            runtime,
            service,
            root,
        };
        let bundle = fixture.root.join("project");
        fixture.ok(
            "syn.project.new",
            json!({"path": bundle, "name": "sample and hold"}),
        );
        fixture
    }

    fn call(&mut self, op: &str, params: Value) -> Result<Value, ErrorBody> {
        self.runtime
            .dispatch_op("hold-test", op, params)
            .into_iter()
            .find_map(|event| {
                let Event::Result {
                    ok, data, error, ..
                } = event
                else {
                    return None;
                };
                Some(if ok {
                    Ok(data.unwrap_or(Value::Null))
                } else {
                    Err(error.unwrap())
                })
            })
            .expect("command must return one result")
    }

    fn ok(&mut self, op: &str, params: Value) -> Value {
        self.call(op, params).unwrap()
    }

    fn fail(&mut self, params: Value) -> ErrorBody {
        self.call(OP, params).unwrap_err()
    }

    fn state(&self) -> (Project, u64) {
        let service = self.service.borrow();
        let session = service.app().workspace().session();
        (session.project().clone(), session.revision().0)
    }

    fn project_op(&self, op: ProjectOp) {
        let mut service = self.service.borrow_mut();
        let session = service.app_mut().workspace_mut().session_mut();
        session.apply(op, session.revision()).unwrap();
    }

    fn inspect(&mut self, source_id: &Value) -> Value {
        self.ok(OP, json!({"action":"inspect", "source_id":source_id}))
    }

    fn create(&mut self, recipe: &Value) -> Value {
        let state = self.ok(OP, json!({"action":"list"}));
        self.ok(
            OP,
            json!({"action":"create", "basis": state["basis"], "recipe": recipe}),
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn recipe(seed: &str, width: &str) -> Value {
    json!({
        "version": "random-hold-v1",
        "seed": seed,
        "hold_frames": width,
        "frames_per_second": 48_000_u32,
    })
}

fn apply(source_id: &Value, basis: &Value, recipe: &Value) -> Value {
    json!({"action":"apply", "source_id":source_id, "basis":basis, "recipe":recipe})
}

fn kind(error: &ErrorBody) -> &str {
    error.details.as_ref().unwrap()["modulation_error"]["kind"]
        .as_str()
        .unwrap()
}

#[test]
fn portable_recipe_changes_existing_edge_output_one_undo_save_and_reload() {
    let mut fixture = Fixture::new("portable");
    let original = recipe("0", "128");
    let edited = recipe("0", "64");
    let first = fixture.create(&original);
    let source_id = &first["source_id"];
    let source = ModulationSourceId::from_tagged(source_id.as_str().unwrap()).unwrap();
    let target = fixture
        .state()
        .0
        .control
        .targets
        .values()
        .find(|target| {
            target.role == ParameterRole::Fader && matches!(target.owner, ControlOwner::Strip(_))
        })
        .unwrap()
        .id;
    fixture.project_op(ProjectOp::AddModulationAssignment {
        source,
        target,
        depth: 1.0,
        depth_source: None,
        polarity: Polarity::Bipolar,
        transform: Transform::Identity,
        enabled: true,
    });
    let before = fixture.state();
    let existing = fixture.inspect(source_id);
    let coord = ControlPosition::at(
        BeatPoint::ZERO,
        MediaTime::new(64, TimeBase::sample_rate(48_000).unwrap()),
    );
    let raw = |project: &Project| {
        evaluate_control_at(project, target, coord, None)
            .unwrap()
            .contributions[0]
            .raw
            .to_bits()
    };
    // Literal bits from the SDK's V1 seed-zero cell oracle; no evaluation of the
    // edited preset is used to derive the expected value.
    assert_eq!(raw(&before.0), 0x3fd4_50b3_9b93_839e);
    let request = apply(source_id, &existing["basis"], &edited);
    let receipt = fixture.ok(OP, request);
    let after = fixture.state();
    assert_eq!(after.1, before.1 + 1);
    assert_eq!(after.0.control.assignments, before.0.control.assignments);
    assert_eq!(
        after.0.control.sources[&source].owner,
        before.0.control.sources[&source].owner
    );
    assert_eq!(receipt["source_id"], *source_id);
    assert_eq!(receipt["recipe"], edited);
    assert_eq!(receipt["changed"], true);
    assert_eq!(raw(&after.0), 0x3fd3_56f9_4c0a_ce30);

    let no_op = fixture.ok(OP, apply(source_id, &receipt["basis"], &edited));
    assert_eq!(no_op["changed"], false);
    assert_eq!(fixture.state(), after);
    fixture.ok("syn.project.undo", json!({}));
    assert_eq!(fixture.state().0, before.0);
    fixture.ok("syn.project.redo", json!({}));
    assert_eq!(fixture.state().0, after.0);
    fixture.ok("syn.project.save", json!({}));
    fixture.ok("syn.project.reload", json!({}));
    assert_eq!(fixture.inspect(source_id)["recipe"], edited);
    assert_eq!(raw(&fixture.state().0), 0x3fd3_56f9_4c0a_ce30);
}

#[test]
fn reopened_owner_and_stale_revision_are_distinct_no_edit_paths() {
    let mut fixture = Fixture::new("owners");
    let created = fixture.create(&recipe("18446744073709551615", "18446744073709551615"));
    let source = &created["source_id"];
    assert_eq!(fixture.inspect(source)["recipe"], created["recipe"]);
    fixture.project_op(ProjectOp::SetProjectName {
        name: "new revision".into(),
    });
    let before = fixture.state();
    let stale = fixture.fail(apply(source, &created["basis"], &recipe("0", "1")));
    assert_eq!(kind(&stale), "stale_revision");
    assert_eq!(fixture.state(), before);
    fixture.ok("syn.project.save", json!({}));
    let current = fixture.inspect(source);
    fixture.ok("syn.project.reload", json!({}));
    let reopened = fixture.state();
    let stale = fixture.fail(apply(source, &current["basis"], &recipe("0", "1")));
    assert_eq!(kind(&stale), "stale_owner");
    assert_eq!(fixture.state(), reopened);
    let fresh = fixture.inspect(source);
    assert_eq!(fresh["recipe"], created["recipe"]);
    assert_eq!(
        fixture.ok(OP, apply(source, &fresh["basis"], &recipe("0", "1")))["changed"],
        true
    );
}

#[test]
fn malformed_preset_wrong_source_and_rolling_transport_never_edit_or_stop() {
    let mut fixture = Fixture::new("invalid");
    let fresh = fixture.create(&recipe("0", "128"));
    let source = &fresh["source_id"];
    let current = fixture.state();
    for (field, malformed, reason) in [
        ("version", json!("random-hold-v2"), "unsupported_version"),
        ("seed", json!(9_007_199_254_740_993_u64), "invalid_request"),
        ("seed", json!("01"), "invalid_recipe"),
        ("seed", json!("18446744073709551616"), "invalid_recipe"),
        ("hold_frames", json!("0"), "invalid_recipe"),
        ("frames_per_second", json!(0), "invalid_request"),
    ] {
        let mut draft = recipe("1", "64");
        draft[field] = malformed;
        assert_eq!(
            kind(&fixture.fail(apply(source, &fresh["basis"], &draft))),
            reason
        );
        assert_eq!(fixture.state(), current);
    }
    fixture.project_op(ProjectOp::AddModulationSource {
        owner: ControlOwner::Project,
        kind: SourceKind::Macro { value: 0.25 },
    });
    let with_macro = fixture.state();
    let existing_macro = with_macro
        .0
        .control
        .sources
        .values()
        .find(|source| matches!(source.kind, SourceKind::Macro { .. }))
        .unwrap()
        .id;
    let list = fixture.ok(OP, json!({"action":"list"}));
    assert_eq!(list["sources"].as_array().unwrap().len(), 1);
    let attempted = fixture.fail(apply(
        &json!(existing_macro.to_tagged()),
        &list["basis"],
        &recipe("0", "1"),
    ));
    assert_eq!(kind(&attempted), "source_kind");
    assert_eq!(fixture.state(), with_macro);
    fixture.ok("syn.transport.set", json!({"playing":true}));
    let rolling = fixture.fail(apply(source, &list["basis"], &recipe("0", "1")));
    assert!(rolling.message.contains("transport is playing"));
    assert!(
        fixture
            .service
            .borrow()
            .app()
            .workspace()
            .session()
            .transport()
            .playing
    );
    assert_eq!(fixture.state(), with_macro);
}

#[test]
fn bounded_listing_returns_each_hold_once_by_exclusive_stable_id() {
    let mut fixture = Fixture::new("list");
    for seed in 0..65 {
        fixture.project_op(ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::RandomHoldV1 {
                seed,
                hold_frames: 64_u64.try_into().unwrap(),
                frames_per_second: 48_000_u32.try_into().unwrap(),
            },
        });
    }
    let before = fixture.state();
    let page = fixture.ok(OP, json!({"action":"list"}));
    let rows = page["sources"].as_array().unwrap();
    assert_eq!(rows.len(), 64);
    assert_eq!(rows[0]["recipe"]["seed"], "0");
    assert_eq!(rows[63]["source_id"], page["next_after"]);
    let end = fixture.ok(OP, json!({"action":"list", "after":page["next_after"]}));
    assert_eq!(end["sources"].as_array().unwrap().len(), 1);
    assert_eq!(end["sources"][0]["recipe"]["seed"], "64");
    assert!(end["next_after"].is_null());
    assert_eq!(end["basis"], page["basis"]);
    assert_eq!(fixture.state(), before);
}

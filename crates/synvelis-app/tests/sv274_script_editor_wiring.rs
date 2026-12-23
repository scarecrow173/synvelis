//! NR-04 headless composition: real shell and mounted `ViewHost`, fake driver.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use ruviform_ui::behavior::CommandPhase;
use ruviform_ui::ipc::{ErrorBody, Event, Intent, codes};
use ruviform_ui::view::{ComponentKey, ComponentSpec, ViewEvent, ViewHost, ViewSpec};
use ruviform_ui::{
    BackendReport, DriverEvent, UiError, WindowDriver, WindowId, WindowLifecycle, WindowSpec,
};
use ruviform_ui_test::FakeDriver;
use serde_json::{Value, json};
use synvelis_app::binding::COMMAND_INTENT_OP;
use synvelis_app::script_editor::ScriptEditorHost;
use synvelis_app::{NativeShell, SynvelisApp};
use synvelis_workspace::script_editor::{
    AnalyzeRequest, AnalyzeResult, AnalyzerCapabilities, AnalyzerDescriptor, AnalyzerError,
    DiagnosticLevel, ScriptApiModel, ScriptBackendVersion, ScriptEditorAuthority, ScriptLanguageId,
    SourceRevision,
};

const SOURCE: &str = "play()";
const VISUAL_OP: &str = "syn.script-editor.visual";
const ACTION_OP: &str = "syn.script-editor.action";

#[derive(Clone, Default)]
struct HeadlessHost(Rc<RefCell<BTreeMap<WindowId, ViewHost>>>);

impl ScriptEditorHost for HeadlessHost {
    fn mount(
        &mut self,
        driver: &mut dyn WindowDriver,
        spec: &WindowSpec,
        host: ViewHost,
    ) -> Result<WindowId, UiError> {
        let window = driver.create_window(spec)?;
        self.0.borrow_mut().insert(window, host);
        Ok(window)
    }

    fn update(&mut self, window: WindowId, spec: ViewSpec) -> Result<(), UiError> {
        let mut hosts = self.0.borrow_mut();
        let host = hosts.get_mut(&window).unwrap();
        host.update(spec, host.generation()).unwrap();
        Ok(())
    }
}

struct Fixture {
    shell: NativeShell,
    driver: FakeDriver,
    host: HeadlessHost,
    main: WindowId,
    seq: u64,
}

impl Fixture {
    fn new(authority: Option<ScriptEditorAuthority>) -> Self {
        let mut app = SynvelisApp::new(BackendReport::available("fake", "test".to_owned()));
        if let Some(authority) = authority {
            app = app.with_script_editor_authority(authority);
        }
        let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
        let host = HeadlessHost::default();
        shell.install_script_editor_host(host.clone());
        let mut driver = FakeDriver::new();
        let main = driver.create_window(&WindowSpec::default()).unwrap();
        let mut fixture = Self {
            shell,
            driver,
            host,
            main,
            seq: 0,
        };
        fixture.event(main, WindowLifecycle::Ready);
        fixture
    }

    fn event(&mut self, window: WindowId, event: WindowLifecycle) {
        self.driver.inject(DriverEvent::Windowed { window, event });
        self.driver
            .pump(&mut |event, driver| self.shell.handle(event, driver));
    }

    fn dispatch_with_events(
        &mut self,
        window: WindowId,
        intent: Intent,
    ) -> (Result<Value, ErrorBody>, Vec<Event>) {
        let id = intent.id.clone();
        self.event(window, WindowLifecycle::Action(intent));
        let results = self.driver.events_for(window);
        let mut matching = results.iter().filter_map(|event| match event {
            Event::Result {
                id: result_id,
                ok,
                data,
                error,
                ..
            } if *result_id == id => Some(if *ok {
                Ok(data.clone().unwrap_or_default())
            } else {
                Err(error.clone().unwrap())
            }),
            _ => None,
        });
        let result = matching
            .next()
            .unwrap_or_else(|| panic!("missing result for {id}"));
        assert!(matching.next().is_none(), "duplicate result for {id}");
        (result, results.into_iter().cloned().collect())
    }

    fn dispatch(&mut self, window: WindowId, intent: Intent) -> Result<Value, ErrorBody> {
        self.dispatch_with_events(window, intent).0
    }

    fn op(&mut self, op: &str, params: Value) -> Result<Value, ErrorBody> {
        self.seq += 1;
        self.dispatch(
            self.main,
            Intent::new(format!("test-{}", self.seq), op, params),
        )
    }

    fn open(&mut self) -> (String, WindowId) {
        self.open_source(SOURCE, 4)
    }

    fn open_source(&mut self, source: &str, cursor: usize) -> (String, WindowId) {
        let open = self.op(VISUAL_OP, json!({
            "action": "open", "name": "fixture", "language": "luau", "text": source, "cursor": cursor,
        })).unwrap();
        let view = open["view_id"].as_str().unwrap().to_owned();
        let (window, instance) = {
            let hosts = self.host.0.borrow();
            let (&window, host) = hosts.iter().next_back().expect("open mounted a host");
            (window, host.view_id())
        };
        assert_eq!(view, format!("view-{}", instance.get()));
        let dock = self.op("syn.window.list", json!({})).unwrap();
        assert!(
            dock["detached_views"]
                .as_array()
                .unwrap()
                .contains(&json!(view))
        );
        self.event(window, WindowLifecycle::Ready);
        let dock = self.op("syn.window.list", json!({})).unwrap();
        assert!(
            dock["docked_views"]
                .as_array()
                .unwrap()
                .contains(&json!({"view_id": view, "window_id": window.to_string()}))
        );
        (view, window)
    }

    fn component(&self, window: WindowId, name: &str) -> Option<ComponentSpec> {
        fn find(node: &ComponentSpec, key: &str) -> Option<ComponentSpec> {
            match node {
                ComponentSpec::Panel(panel) => {
                    panel.children.iter().find_map(|child| find(child, key))
                }
                ComponentSpec::Label(label) if label.key.0 == key => Some(node.clone()),
                ComponentSpec::Table(table) if table.key.0 == key => Some(node.clone()),
                ComponentSpec::Button(button) if button.key.0 == key => Some(node.clone()),
                ComponentSpec::TextArea(area) if area.key.0 == key => Some(node.clone()),
                _ => None,
            }
        }
        find(&self.host.0.borrow()[&window].spec().unwrap().root, name)
    }

    fn label(&self, window: WindowId, name: &str) -> String {
        let Some(ComponentSpec::Label(label)) = self.component(window, name) else {
            panic!("missing label {name}");
        };
        label.text
    }

    fn command_with_events(
        &mut self,
        window: WindowId,
        input: impl FnOnce(&mut ViewHost),
    ) -> (Result<Value, ErrorBody>, Vec<Event>) {
        let intent = self.take_view_command(window, input);
        self.dispatch_with_events(window, intent)
    }

    fn take_view_command(&mut self, window: WindowId, input: impl FnOnce(&mut ViewHost)) -> Intent {
        let mut hosts = self.host.0.borrow_mut();
        let host = hosts.get_mut(&window).unwrap();
        input(host);
        let mut events = host
            .drain_events()
            .into_iter()
            .filter_map(|event| match event {
                ViewEvent::Intent {
                    intent,
                    command_id,
                    expect_receipt,
                } => Some(Intent::new(
                    command_id.clone(),
                    COMMAND_INTENT_OP,
                    json!({"command_id": command_id, "expect_receipt": expect_receipt, "intent": intent}),
                )),
                _ => None,
            });
        let intent = events.next().expect("input emitted a command");
        assert!(events.next().is_none());
        intent
    }

    fn command(
        &mut self,
        window: WindowId,
        input: impl FnOnce(&mut ViewHost),
    ) -> Result<Value, ErrorBody> {
        self.command_with_events(window, input).0
    }

    fn press(&mut self, window: WindowId, key: &str) -> Result<Value, ErrorBody> {
        let Some(ComponentSpec::Button(button)) = self.component(window, key) else {
            panic!("missing button {key}");
        };
        assert!(button.params.is_none());
        self.command(window, |host| {
            host.dispatch_action(
                host.generation(),
                &button.key,
                button.target,
                &button.action,
                None,
            )
            .unwrap();
        })
    }
}

fn authority(
    analyze: impl Fn(&AnalyzeRequest) -> Result<(AnalyzeResult, AnalyzerDescriptor), AnalyzerError>
    + 'static,
) -> ScriptEditorAuthority {
    let snapshot = serde_json::from_str(include_str!(
        "../../synvelis-script/tests/fixtures/registry_snapshot.json"
    ))
    .unwrap();
    let surface = serde_json::from_value(json!({
        "schema_version": 1,
        "entries": [{
            "name": "play",
            "capability": { "id": "synvelis.transport.play", "version": { "major": 1, "minor": 0 } },
            "visibility": "public",
        }],
    })).unwrap();
    ScriptEditorAuthority::new(
        &ScriptApiModel::build(&snapshot, &surface).unwrap(),
        analyze,
    )
    .unwrap()
}

fn analyzed(revision: SourceRevision) -> (AnalyzeResult, AnalyzerDescriptor) {
    let language = ScriptLanguageId::luau();
    (
        AnalyzeResult {
            source_revision: revision,
            diagnostics: vec![],
            completions: Some(vec![]),
        },
        AnalyzerDescriptor {
            analyzer_id: "fixture".to_owned(),
            language: language.clone(),
            version: ScriptBackendVersion {
                impl_version: "1".to_owned(),
                contract_version: 1,
            },
            capabilities: AnalyzerCapabilities {
                diagnostics: DiagnosticLevel::SyntaxAndType,
                completion: true,
                max_source_bytes: 0,
                supported_languages: vec![language],
            },
        },
    )
}

#[test]
fn open_mount_select_toggle_analyze_and_close_share_the_service_path() {
    let requests = Rc::new(RefCell::new(Vec::new()));
    let authority = authority({
        let requests = Rc::clone(&requests);
        move |request| {
            requests.borrow_mut().push(request.clone());
            Ok(analyzed(request.source.revision))
        }
    });
    let mut fixture = Fixture::new(Some(authority));
    let (view, window) = fixture.open();
    assert!(matches!(
        fixture.component(window, "svscript.editor.source"),
        Some(ComponentSpec::TextArea(editor)) if editor.text == SOURCE && editor.document_id == view
    ));
    let epoch = fixture.host.0.borrow()[&window].attach_epoch();

    let state = fixture
        .command(window, |host| {
            host.select_row(
                host.generation(),
                &ComponentKey("svscript.api.table".to_owned()),
                0,
            )
            .unwrap();
        })
        .unwrap();
    assert_eq!(state["state"]["selected_api"], 0);
    assert!(
        fixture
            .label(window, "svscript.editor.api-detail")
            .starts_with("play")
    );
    fixture.press(window, "svscript.editor.api-toggle").unwrap();
    assert!(fixture.component(window, "svscript.api.table").is_none());
    fixture.press(window, "svscript.editor.api-toggle").unwrap();
    assert!(fixture.component(window, "svscript.api.table").is_some());

    let result = fixture.press(window, "svscript.editor.analyze").unwrap();
    assert_eq!(result["status"], "applied");
    assert_eq!(result["analyzer_status"], "ready");
    assert!(
        fixture
            .label(window, "svscript.editor.analyzer")
            .contains("fixture 1")
    );
    assert_eq!(fixture.host.0.borrow()[&window].attach_epoch(), epoch);
    let requests = requests.borrow();
    let [request] = requests.as_slice() else {
        panic!("expected exactly one analysis request")
    };
    assert_eq!(request.source.text, SOURCE);
    assert_eq!(request.source.revision, SourceRevision(0));
    assert_eq!(request.language, ScriptLanguageId::luau());
    assert_eq!(request.cursor.unwrap().byte_offset, 4);
    assert_eq!(
        request.wanted.diagnostics,
        Some(DiagnosticLevel::SyntaxAndType)
    );
    assert!(request.wanted.completion);
    assert!(
        request
            .type_definitions
            .iter()
            .any(|definition| definition.source.contains("play"))
    );

    assert_eq!(
        fixture
            .op(VISUAL_OP, json!({"action": "close", "view_id": view}))
            .unwrap()["closed"],
        true
    );
    assert_eq!(fixture.driver.windows(), vec![fixture.main]);
    let dock = fixture.op("syn.window.list", json!({})).unwrap();
    assert_eq!(dock["docked_views"], json!([]));
    assert_eq!(dock["detached_views"], json!([]));
    let error = fixture
        .op(
            ACTION_OP,
            json!({
                "view_id": view, "target": "svscript.editor", "action": "analyze",
            }),
        )
        .unwrap_err();
    assert_eq!(error.code, codes::INVALID_PARAMS);
    let (reopened, _) = fixture.open();
    assert_ne!(view, reopened);
}

#[test]
fn successful_action_result_is_an_applied_receipt_and_keeps_selection() {
    let authority = authority(|request| Ok(analyzed(request.source.revision)));
    let mut fixture = Fixture::new(Some(authority));
    let (_, window) = fixture.open();
    let key = ComponentKey("svscript.api.table".to_owned());
    let (result, events) = fixture.command_with_events(window, |host| {
        host.select_row(host.generation(), &key, 0).unwrap();
    });
    let result = result.unwrap();
    assert_eq!(result["status"], "applied");
    assert_eq!(result["analyzer_status"], "idle");
    let results: Vec<&Event> = events
        .iter()
        .filter(|event| {
            matches!(
                event,
                Event::Result {
                    ok: true,
                    data: Some(data),
                    ..
                } if data.get("state").is_some()
            )
        })
        .collect();
    assert_eq!(results.len(), 1, "exactly one action result event");
    let mut hosts = fixture.host.0.borrow_mut();
    let host = hosts.get_mut(&window).unwrap();
    assert!(
        host.deliver_event(results[0]),
        "the routed result must decode as a live command receipt"
    );
    let snapshot = host.observe(&key).expect("selected table snapshot");
    assert_eq!(snapshot.selected, Some(0));
    assert_eq!(snapshot.phase, CommandPhase::Applied);
}

#[test]
fn absent_authority_is_visible_and_analyze_does_not_succeed() {
    let mut fixture = Fixture::new(None);
    let (_, window) = fixture.open();
    assert!(
        fixture
            .label(window, "svscript.editor.analyzer")
            .contains("unavailable")
    );
    let error = fixture
        .press(window, "svscript.editor.analyze")
        .unwrap_err();
    assert_eq!(error.code, codes::UNAVAILABLE);
    assert_eq!(error.details.unwrap()["status"], "unavailable");
}

#[test]
fn failed_reanalysis_removes_the_mounted_selection_and_rejects_the_old_row() {
    use synvelis_automation::analyzer::{AnalyzerRegistry, LuauPortAnalyzer};

    let mut registry = AnalyzerRegistry::new();
    registry
        .register(Box::new(LuauPortAnalyzer::new()))
        .unwrap();
    let attempts = Cell::new(0);
    let authority = authority(move |request| {
        let attempt = attempts.get() + 1;
        attempts.set(attempt);
        if attempt == 2 {
            Err(AnalyzerError::Unavailable)
        } else {
            registry.analyze_described(request)
        }
    });
    let mut fixture = Fixture::new(Some(authority));
    let source = "synvelisPlay";
    let (view, window) = fixture.open_source(source, source.len());
    fixture.press(window, "svscript.editor.analyze").unwrap();
    let key = ComponentKey("svscript.completions.table".to_owned());
    fixture
        .command(window, |host| {
            host.select_row(host.generation(), &key, 0).unwrap();
        })
        .unwrap();
    let detail = "svscript.editor.completion-detail";
    assert!(fixture.label(window, detail).contains(source));

    let failure = fixture
        .press(window, "svscript.editor.analyze")
        .unwrap_err();
    assert_eq!(failure.code, codes::UNAVAILABLE);
    assert_eq!(fixture.label(window, detail), "no selection");
    assert!(matches!(
        fixture.component(window, &key.0),
        Some(ComponentSpec::Table(table)) if table.rows.is_empty()
    ));
    let rejected = fixture
        .op(
            ACTION_OP,
            json!({
                "view_id": view, "target": "svscript.completions",
                "action": "select", "params": { "row": 0 },
            }),
        )
        .unwrap_err();
    assert_eq!(rejected.code, codes::INVALID_PARAMS);

    fixture.press(window, "svscript.editor.analyze").unwrap();
    assert_eq!(fixture.label(window, detail), "no selection");
    assert!(matches!(
        fixture.component(window, &key.0),
        Some(ComponentSpec::Table(table)) if !table.rows.is_empty()
    ));
}

#[test]
fn stale_and_unsupported_outcomes_refresh_the_mounted_spec() {
    let stale_returned = Cell::new(false);
    let authority = authority(move |request| {
        if stale_returned.replace(true) {
            Err(AnalyzerError::Unsupported {
                capability: "completion".to_owned(),
            })
        } else {
            Ok(analyzed(SourceRevision(request.source.revision.0 + 1)))
        }
    });
    let mut fixture = Fixture::new(Some(authority));
    let (_, window) = fixture.open();
    let error = fixture
        .press(window, "svscript.editor.analyze")
        .unwrap_err();
    assert_eq!(error.details.unwrap()["status"], "stale");
    assert!(
        fixture
            .label(window, "svscript.editor.analyzer")
            .contains("stale")
    );
    let error = fixture
        .press(window, "svscript.editor.analyze")
        .unwrap_err();
    assert_eq!(
        error.details.unwrap(),
        json!({"status": "unsupported", "analyzer_status": "unsupported", "detail": "completion"})
    );
    assert!(
        fixture
            .label(window, "svscript.editor.analyzer")
            .contains("unsupported")
    );
}

struct RejectScriptMount;

impl ScriptEditorHost for RejectScriptMount {
    fn mount(
        &mut self,
        _driver: &mut dyn WindowDriver,
        _spec: &WindowSpec,
        _host: ViewHost,
    ) -> Result<WindowId, UiError> {
        Err(UiError::host("injected editor window failure"))
    }

    fn update(&mut self, _window: WindowId, _spec: ViewSpec) -> Result<(), UiError> {
        panic!("failed mount cannot receive an update");
    }
}

fn launcher_fixture() -> Fixture {
    use synvelis_app::{MainScreenState, main_view_id, main_view_targets, mount_main_view};

    let mut fixture = Fixture::new(None);
    let main = fixture.main;
    fixture
        .shell
        .attach_view(
            &mut fixture.driver,
            main,
            &main_view_id(),
            &main_view_targets(),
        )
        .unwrap();
    let host = mount_main_view(
        &fixture.shell.attach_epoch_allocator(),
        &MainScreenState::default(),
    )
    .expect("product main");
    fixture.host.0.borrow_mut().insert(main, host);
    fixture
}

#[test]
fn toolbar_launch_rejects_a_failed_window_without_leaking_a_detached_draft() {
    let mut fixture = launcher_fixture();
    let main = fixture.main;
    fixture.shell.install_script_editor_host(RejectScriptMount);
    let before = fixture.op("syn.window.list", json!({})).unwrap()["detached_views"].clone();
    let rejected = fixture.press(main, "script.open").unwrap_err();
    assert!(rejected.message.contains("injected editor window failure"));
    assert_eq!(
        fixture.op("syn.window.list", json!({})).unwrap()["detached_views"],
        before
    );
    assert_eq!(fixture.driver.windows(), vec![main]);
}

#[test]
fn pending_toolbar_launch_rolls_back_when_either_window_closes_before_ready() {
    for close_source in [false, true] {
        let mut fixture = launcher_fixture();
        let main = fixture.main;
        let other = fixture
            .driver
            .create_window(&WindowSpec::default())
            .unwrap();
        fixture.event(other, WindowLifecycle::Ready);
        let before = fixture.op("syn.window.list", json!({})).unwrap()["detached_views"].clone();
        let key = ComponentKey::from("script.open");
        let Some(ComponentSpec::Button(button)) = fixture.component(main, &key.0) else {
            panic!("missing launcher");
        };
        let intent = fixture.take_view_command(main, |host| {
            host.dispatch_action(host.generation(), &key, button.target, &button.action, None)
                .unwrap();
        });
        let command_id = intent.id.clone();
        fixture.event(main, WindowLifecycle::Action(intent));
        assert!(
            !fixture
                .driver
                .events_for(main)
                .iter()
                .any(|e| matches!(e, Event::Result { id, .. } if id == &command_id))
        );
        assert_eq!(
            fixture.op("syn.window.list", json!({})).unwrap()["detached_views"]
                .as_array()
                .unwrap()
                .len(),
            before.as_array().unwrap().len() + 1
        );
        let editor = fixture
            .driver
            .windows()
            .into_iter()
            .find(|w| *w != main && *w != other)
            .unwrap();
        fixture
            .driver
            .destroy_window(if close_source { main } else { editor })
            .unwrap();
        fixture
            .driver
            .pump(&mut |event, driver| fixture.shell.handle(event, driver));
        let listing = fixture
            .dispatch(
                other,
                Intent::new("after-close", "syn.window.list", json!({})),
            )
            .unwrap();
        let mut expected = before.as_array().unwrap().clone();
        if close_source {
            // Default window-close policy pools the already attached main
            // view. It must never pool the *unattached* draft.
            expected.push(json!(synvelis_app::main_view_id()));
        }
        assert_eq!(listing["detached_views"], json!(expected));
        assert!(!fixture.driver.windows().contains(&editor));
        if !close_source {
            let results: Vec<_> = fixture
                .driver
                .events_for(main)
                .into_iter()
                .filter(|e| matches!(e, Event::Result { id, .. } if id == &command_id))
                .collect();
            assert!(matches!(
                results.as_slice(),
                [Event::Result { ok: false, .. }]
            ));
        }
    }
}

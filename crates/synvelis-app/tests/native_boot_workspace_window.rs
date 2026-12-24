//! Exercises the native startup reservation path with a deterministic driver.
//! No OS window, actual window-manager placement or physical DPI is asserted.

#[path = "../src/bin/synvelis-native/workspace_window.rs"]
mod workspace_window;

use ruviform_ui::{BackendReport, LogicalPosition, LogicalSize, UiError, WindowDriver, WindowSpec};
use ruviform_ui_test::FakeDriver;
use serde_json::json;
use synvelis_app::{HeadlessWindowHost, SynvelisApp};
use synvelis_project::{CounterIdGenerator, Project, ProjectController, ProjectId};
use synvelis_workspace::{ProjectSession, ViewType, WorkspaceManager, WorkspaceSnapshot};

fn fresh_app() -> SynvelisApp {
    SynvelisApp::new(BackendReport::available("test", "fake driver".to_owned()))
}

#[test]
fn native_boot_palette_reservation_survives_workspace_capture_and_recall() {
    let mut app = fresh_app();
    let mut driver = FakeDriver::new();
    let main = WindowSpec {
        title: "Synvelis".into(),
        ..WindowSpec::default()
    };
    let palette = WindowSpec {
        title: "Synvelis — Action Palette".into(),
        logical_size: LogicalSize::new(1100, 720),
        position: Some(LogicalPosition::new(160, 160)),
        resizable: true,
    };
    let view = app
        .op_autx_visual(&json!({"action":"open","surface":"action-palette"}))
        .unwrap()["view_id"]
        .clone();
    let first = workspace_window::reserve(&mut app, &main, |s| driver.create_window(s)).unwrap();
    let second =
        workspace_window::reserve(&mut app, &palette, |s| driver.create_window(s)).unwrap();
    assert_ne!(first, second);
    for id in [second, first] {
        // The already adopted record is not replaced by generic lifecycle defaults.
        for event in ["created", "ready"] {
            app.op_window_lifecycle(&json!({"window_id":id.to_string(),"event":event}))
                .unwrap();
        }
    }
    app.op_view_attach(&json!({"window_id":second.to_string(),"view_id":view}))
        .unwrap();
    let before = app.workspace().capture().unwrap();
    let initial = &before.layout.windows[1];
    assert_eq!(
        before.window_titles,
        ["Synvelis", "Synvelis — Action Palette"]
    );
    assert_eq!(
        (initial.x, initial.y, initial.width, initial.height),
        (160, 160, 1100, 720)
    );
    assert!(initial.monitor.is_none());
    for params in [
        json!({"event":"moved","x":-240,"y":70}),
        json!({"event":"resized","width":901,"height":611}),
        json!({"event":"ready"}),
    ] {
        let mut params = params;
        params["window_id"] = json!(second.to_string());
        app.op_window_lifecycle(&params).unwrap();
    }
    let wire = app.workspace().capture().unwrap().to_json().unwrap();
    let snap = WorkspaceSnapshot::from_json(&wire).unwrap();
    let moved = &snap.layout.windows[1];
    assert_eq!(
        (moved.x, moved.y, moved.width, moved.height),
        (-240, 70, 901, 611)
    );
    let [published] = &snap.views[..] else {
        panic!("expected one real automation view")
    };
    assert_eq!(published.kind, ViewType::ActionPalette);
    let id = ruviform_ui::dock::ViewInstanceId::new(published.id).unwrap();
    let project = Project::new(ProjectId::new(177), "restore");
    let session = ProjectSession::new(ProjectController::new(
        project,
        Box::new(CounterIdGenerator::new(1)),
    ));
    let mut reopened = WorkspaceManager::new(HeadlessWindowHost::default(), session);
    reopened.restore(&snap, &[]).unwrap();
    let [primary, auxiliary] = reopened.windows() else {
        panic!("expected two restored windows")
    };
    assert_eq!(primary.title, "Synvelis");
    assert_eq!(auxiliary.title, "Synvelis — Action Palette");
    assert_eq!(reopened.dock().owner_of(id), Some(auxiliary.id));
    assert_eq!(
        reopened.registry().descriptor(id).unwrap().kind,
        ViewType::ActionPalette
    );
}

#[test]
fn failed_native_boot_reservation_cannot_create_a_workspace_record() {
    let mut app = fresh_app();
    let err = workspace_window::reserve(&mut app, &WindowSpec::default(), |_| {
        Err(UiError::BackendUnavailable {
            message: "reservation refused".into(),
        })
    })
    .unwrap_err();
    assert!(matches!(err, UiError::BackendUnavailable { .. }));
    assert!(app.workspace().capture().unwrap().layout.windows.is_empty());
}

#[test]
fn unsupported_native_inspector_recall_preserves_the_mounted_project_window() {
    use ruviform_ui::WindowHandle;
    use synvelis_workspace::{WorkspaceError, WorkspacePreset};

    let mut app = fresh_app();
    let mut driver = FakeDriver::new();
    let spec = WindowSpec {
        title: "Synvelis".into(),
        ..WindowSpec::default()
    };
    let main = workspace_window::reserve(&mut app, &spec, |s| driver.create_window(s)).unwrap();
    app.op_window_lifecycle(&json!({"event":"ready","window_id":main.to_string()}))
        .unwrap();
    app.op_view_attach(&json!({"view_id": "view-1", "window_id":main.to_string()}))
        .unwrap();
    let preset = WorkspacePreset::from_json(include_str!(
        "../../../assets/workspaces/synvelis.mixing.json"
    ))
    .unwrap();
    let before = app.workspace().capture().unwrap().to_json().unwrap();
    let watermark = app.workspace().view_id_watermark();
    let revision = app.workspace().session().revision();
    let graph_builds = app.workspace().session().engine().graph_builds();

    for _ in 0..2 {
        let result = app.workspace_mut().apply_preset(&preset, &[]);
        assert!(matches!(
            result,
            Err(WorkspaceError::Ui(UiError::BackendUnavailable { .. }))
        ));
        assert_eq!(
            app.workspace().capture().unwrap().to_json().unwrap(),
            before
        );
        assert_eq!(app.workspace().host.windows(), [main]);
        assert_eq!(driver.windows(), [main]);
        assert_eq!(app.workspace().view_id_watermark(), watermark);
        assert_eq!(app.workspace().session().revision(), revision);
        assert_eq!(
            app.workspace().session().engine().graph_builds(),
            graph_builds
        );
    }
}

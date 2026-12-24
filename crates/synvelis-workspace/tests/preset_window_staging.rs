//! A later palette/Inspector reservation can fail after a successful first
//! replacement. Only windows belonging to this attempt may be retired.

use ruviform_ui::ipc::Event;
use ruviform_ui::{
    CloseDecision, DockTarget, MonitorInfo, UiError, WindowConfig, WindowHandle, WindowId,
};
use synvelis_project::{CounterIdGenerator, Project, ProjectController, ProjectId};
use synvelis_workspace::{
    FakeWindowHost, ProjectSession, ViewType, WorkspaceError, WorkspaceManager, WorkspacePreset,
};

#[derive(Default)]
struct StagingHost {
    inner: FakeWindowHost,
    reject_inspector: bool,
    reject_cleanup: bool,
}

impl WindowHandle for StagingHost {
    fn post_event(&mut self, w: WindowId, e: &Event) {
        self.inner.post_event(w, e);
    }
    fn resize(&mut self, w: WindowId, width: u32, height: u32) -> Result<(), UiError> {
        self.inner.resize(w, width, height)
    }
    fn focus(&mut self, w: WindowId, focused: bool) -> Result<(), UiError> {
        self.inner.focus(w, focused)
    }
    fn create_window(&mut self, c: &WindowConfig) -> Result<WindowId, UiError> {
        if self.reject_inspector && c.title == "Inspector / Signal Flow" {
            return Err(UiError::backend_unavailable(
                "inspector reservation refused",
            ));
        }
        self.inner.create_window(c)
    }
    fn request_close(&mut self, w: WindowId) {
        self.inner.request_close(w);
    }
    fn respond_close(&mut self, w: WindowId, d: CloseDecision) -> Result<(), UiError> {
        self.inner.respond_close(w, d)
    }
    fn destroy_window(&mut self, w: WindowId) -> Result<(), UiError> {
        if self.reject_cleanup {
            return Err(UiError::host("cleanup refused"));
        }
        self.inner.destroy_window(w)
    }
    fn windows(&self) -> Vec<WindowId> {
        self.inner.windows()
    }
    fn monitors(&self) -> Vec<MonitorInfo> {
        self.inner.monitors()
    }
    fn exit(&mut self) {
        self.inner.exit();
    }
}

fn live() -> (
    WorkspaceManager<StagingHost>,
    WindowId,
    ruviform_ui::ViewInstanceId,
    WorkspacePreset,
) {
    let project = Project::new(ProjectId::new(177), "staging");
    let controller = ProjectController::new(project, Box::new(CounterIdGenerator::new(1)));
    let mut ws = WorkspaceManager::new(StagingHost::default(), ProjectSession::new(controller));
    let old = ws.create_window("Old mixer", 910, 610).unwrap();
    let mixer = ws
        .spawn_view(ViewType::Mixer, "Existing mixer", DockTarget::Window(old))
        .unwrap();
    let preset = WorkspacePreset::from_json(include_str!(
        "../../../assets/workspaces/synvelis.mixing.json"
    ))
    .unwrap();
    (ws, old, mixer, preset)
}

#[test]
fn failed_second_inspector_reservation_releases_only_staged_windows_and_can_retry() {
    let (mut ws, old, mixer, preset) = live();
    let before = ws.capture().unwrap().to_json().unwrap();
    let watermark = ws.view_id_watermark();
    ws.host.reject_inspector = true;
    assert!(matches!(
        ws.apply_preset(&preset, &[]),
        Err(WorkspaceError::Ui(UiError::BackendUnavailable { .. }))
    ));
    assert_eq!(ws.host.windows(), [old]);
    assert_eq!(ws.host.inner.destroys.len(), 1);
    assert_ne!(ws.host.inner.destroys[0], old);
    assert_eq!(ws.dock().owner_of(mixer), Some(old));
    assert_eq!(ws.capture().unwrap().to_json().unwrap(), before);
    assert_eq!(ws.view_id_watermark(), watermark);
    ws.host.reject_inspector = false;
    let r = ws.apply_preset(&preset, &[]).unwrap();
    assert_eq!(r.windows.len(), 2);
    assert_eq!(ws.host.windows(), r.windows);
    assert!(!ws.host.windows().contains(&old));
    assert_eq!(ws.dock().owner_of(mixer), Some(r.windows[0]));
    assert_eq!(r.adopted, [mixer]);
    assert_eq!(r.spawned.len(), 2);
    assert!(
        r.spawned
            .iter()
            .any(|id| ws.descriptor(*id).unwrap().kind == ViewType::Inspector
                && ws.dock().owner_of(*id) == Some(r.windows[1]))
    );
}

#[test]
fn failed_staged_window_cleanup_retains_its_live_record_and_reports_both_errors() {
    let (mut ws, old, mixer, preset) = live();
    ws.host.reject_inspector = true;
    ws.host.reject_cleanup = true;
    let err = ws.apply_preset(&preset, &[]).unwrap_err().to_string();
    assert!(
        err.contains("inspector reservation refused") && err.contains("cleanup refused"),
        "{err}"
    );
    let live = ws.host.windows();
    assert_eq!(live.len(), 2);
    assert_eq!(ws.windows().iter().map(|w| w.id).collect::<Vec<_>>(), live);
    assert_eq!(ws.dock().owner_of(mixer), Some(old));
    assert_eq!(ws.view_id_watermark(), mixer.get());
}

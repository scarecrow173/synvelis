//! Adoption-seam tests — `adopt_window`/`adopt_view` register
//! driver/composition-root-created windows and already-mounted views
//! without ever invoking host window creation.

use ruviform_ui::dock::{
    DockError, DockTarget, ViewInstanceId, WindowCloseDisposition, WindowGeometry,
};
use ruviform_ui::event::HostEvent;
use ruviform_ui::window::{MonitorInfo, WindowHandle, WindowId};
use synvelis_project::{CounterIdGenerator, Project, ProjectController, ProjectId};
use synvelis_workspace::{
    FakeWindowHost, ProjectSession, ViewType, WorkspaceError, WorkspaceManager,
};

type Ws = WorkspaceManager<FakeWindowHost>;

fn fresh_ws() -> Ws {
    let project = Project::new(ProjectId::new(0xA11CE), "adopt-test");
    let controller = ProjectController::new(project, Box::new(CounterIdGenerator::new(1)));
    WorkspaceManager::new(
        FakeWindowHost::with_monitors(vec![MonitorInfo {
            name: Some("primary".to_string()),
            width: 2560,
            height: 1440,
            x: 0,
            y: 0,
            scale_factor: 1.0,
        }]),
        ProjectSession::new(controller),
    )
}

fn geom() -> WindowGeometry {
    WindowGeometry {
        x: 10,
        y: 20,
        width: 1280,
        height: 800,
        monitor: None,
    }
}

fn win(raw: u64) -> WindowId {
    WindowId::new(raw).expect("nonzero window id")
}

fn view(raw: u64) -> ViewInstanceId {
    ViewInstanceId::new(raw).expect("nonzero view id")
}

fn definition(v: ViewInstanceId) -> ruviform_ui::DockView {
    use ruviform_ui::view::{
        A11ySpec, ComponentKey, ComponentSpec, ComponentVisualState, LabelSpec,
    };
    ruviform_ui::DockView {
        title: v.to_string(),
        body: ComponentSpec::Label(LabelSpec {
            key: ComponentKey(format!("body-{v}")),
            text: v.to_string(),
            visual: ComponentVisualState::default(),
            a11y: A11ySpec::default(),
        }),
    }
}

#[test]
fn staged_move_requires_the_live_workspace_token_and_preserves_focus_on_abort() {
    use ruviform_ui::{
        DockEvent, DockExternalRelocator, DockExternalRequest, DockHostStamp, DockRelocationError,
        WindowSpec,
        view::{AttachEpochAllocator, ViewHost},
    };
    use std::time::Duration;

    let mut ws = fresh_ws();
    let (main, float) = (win(1), win(2));
    let (editor, deck) = (view(1), view(2));
    for window in [main, float] {
        ws.adopt_reserved_window(window, &WindowSpec::default())
            .unwrap();
    }
    for v in [editor, deck] {
        ws.adopt_view(
            v,
            ViewType::Arrangement,
            "view",
            Some(DockTarget::Window(main)),
        )
        .unwrap();
    }
    ws.on_window_event(main, &HostEvent::Focused(true)).unwrap();
    assert_eq!(ws.focus().active_view, Some(deck));
    let old = ws.dock().tree(main).unwrap().clone();
    let revision = ws.session().revision();
    let mut controller = DockExternalRelocator::new("adopt").with_interaction_limits(|_, _| None);
    let mut epochs = AttachEpochAllocator::new();
    let mut host = ViewHost::new(editor, epochs.mint());
    let projection = controller
        .project(ws.dock(), main, |v| Some(definition(v)))
        .unwrap()
        .unwrap();
    host.mount(projection.spec().clone()).unwrap();
    for cancel_token in [true, false] {
        ws.drain_dock_events();
        let token = ws.begin_transfer(deck, DockTarget::Window(float)).unwrap();
        let request = DockExternalRequest {
            token,
            deadline: Duration::from_secs(1),
            provisional: true,
            endpoints: [
                Some(DockHostStamp {
                    epoch: host.attach_epoch(),
                    generation: host.generation(),
                }),
                None,
            ],
        };
        let mount = ws
            .prepare_dock_relocation(
                &mut controller,
                request,
                None,
                |window| ViewHost::new(if window == main { editor } else { deck }, epochs.mint()),
                |v| Some(definition(v)),
            )
            .unwrap();
        assert_eq!(ws.dock().owner_of(deck), Some(main));
        assert_eq!(ws.dock().tree(main), Some(&old));
        assert!(ws.dock().tree(float).is_none());
        if cancel_token {
            ws.abort_transfer(token).unwrap();
        }
        let result = mount.finish(
            || Duration::ZERO,
            |hosts| {
                assert!(hosts.iter().all(|h| h.spec().is_some()));
                Ok(())
            },
            |permit| ws.resolve_dock_relocation(&mut controller, permit),
        );
        if cancel_token {
            let failure = result.unwrap_err();
            assert!(matches!(failure.cause, DockRelocationError::Stale));
            assert_eq!(failure.cleanup_window(), Some(float));
            assert_eq!(ws.dock().tree(main), Some(&old));
            assert!(ws.dock().tree(float).is_none());
            assert_eq!(ws.focus().active_view, Some(deck));
        } else {
            let (report, ()) = result.unwrap();
            assert_eq!(
                (report.view, report.from, report.to),
                (deck, Some(main), float)
            );
            assert_eq!(ws.focus().active_view, Some(editor));
            assert_eq!(ws.dock().owner_of(deck), Some(float));
        }
        assert!(!ws.dock().is_transferring(deck));
        assert_eq!(ws.session().revision(), revision);
        assert_eq!(
            ws.drain_dock_events()
                .iter()
                .filter(|e| matches!(e, DockEvent::MoveCommitted { .. }))
                .count(),
            usize::from(!cancel_token)
        );
    }
}

#[test]
fn adopt_window_registers_without_host_creation() {
    let mut ws = fresh_ws();
    let id = win(7);

    ws.adopt_window(id, "driven", geom()).expect("adopt");

    let record = ws
        .windows()
        .iter()
        .find(|w| w.id == id)
        .expect("window record");
    assert_eq!(record.title, "driven");
    assert_eq!(record.geometry.width, 1280);
    assert_eq!(record.geometry.x, 10);
    assert!(!record.veto_close);
    assert_eq!(record.disposition, WindowCloseDisposition::DetachViews);
    assert!(ws.dock().is_registered(id));
    // Adoption is a ledger operation only — the host never created
    // (or even knows about) this window.
    assert_eq!(ws.host.windows().len(), 0);
}

#[test]
fn adopt_window_rejects_duplicate() {
    let mut ws = fresh_ws();
    let id = win(3);
    ws.adopt_window(id, "first", geom()).expect("adopt");

    let err = ws
        .adopt_window(id, "second", geom())
        .expect_err("duplicate adopt must fail");
    assert!(matches!(err, WorkspaceError::DuplicateWindow(w) if w == id));

    // A host-created window occupies the same id space — adopting
    // its id is a duplicate too.
    let created = ws.create_window("host", 640, 480).expect("create");
    let err = ws
        .adopt_window(created, "again", geom())
        .expect_err("adopting a created id must fail");
    assert!(matches!(err, WorkspaceError::DuplicateWindow(w) if w == created));
}

#[test]
fn adopt_view_attaches_to_window_target() {
    let mut ws = fresh_ws();
    let w = win(1);
    ws.adopt_window(w, "main", geom()).expect("adopt window");

    let v = view(4);
    ws.adopt_view(v, ViewType::Arrangement, "arr", Some(DockTarget::Window(w)))
        .expect("adopt view");

    assert!(ws.registry().contains(v));
    let desc = ws.descriptor(v).expect("descriptor");
    assert_eq!(desc.kind, ViewType::Arrangement);
    assert_eq!(desc.title, "arr");
    assert_eq!(ws.dock().owner_of(v), Some(w));
    assert!(!ws.dock().is_detached(v));
    assert!(ws.states().get(v).is_some());
}

#[test]
fn adopt_view_without_target_lands_in_pool() {
    let mut ws = fresh_ws();
    let v = view(2);

    ws.adopt_view(v, ViewType::Mixer, "mix", None)
        .expect("adopt pooled view");

    assert!(ws.registry().contains(v));
    assert!(ws.dock().is_detached(v));
    assert_eq!(ws.dock().owner_of(v), None);
    assert!(ws.states().get(v).is_some());
}

#[test]
fn adopt_view_rejects_duplicates() {
    let mut ws = fresh_ws();
    let w = win(1);
    ws.adopt_window(w, "main", geom()).expect("adopt window");

    let v = view(5);
    ws.adopt_view(v, ViewType::Inspector, "insp", Some(DockTarget::Window(w)))
        .expect("first adopt");

    // Second adopt of the same id — whether to a window or the pool —
    // is a dock-level DuplicateView.
    for target in [Some(DockTarget::Window(w)), None] {
        let err = ws
            .adopt_view(v, ViewType::Inspector, "insp", target)
            .expect_err("duplicate view adopt must fail");
        assert!(matches!(
            err,
            WorkspaceError::Dock(DockError::DuplicateView { view, .. }) if view == v
        ));
    }

    // An id already minted by spawn_view collides the same way.
    let spawned = ws
        .spawn_view(ViewType::Mixer, "mix", DockTarget::Window(w))
        .expect("spawn");
    let err = ws
        .adopt_view(spawned, ViewType::Mixer, "mix", None)
        .expect_err("adopting a spawned id must fail");
    assert!(matches!(
        err,
        WorkspaceError::Dock(DockError::DuplicateView { view, .. }) if view == spawned
    ));
}

#[test]
fn adopt_view_rejects_unadopted_window_target() {
    let mut ws = fresh_ws();
    let err = ws
        .adopt_view(
            view(9),
            ViewType::Arrangement,
            "arr",
            Some(DockTarget::Window(win(99))),
        )
        .expect_err("target window must be adopted first");
    assert!(matches!(
        err,
        WorkspaceError::Dock(DockError::UnknownWindow { .. })
    ));
    // The failed adopt leaves no registry/state residue.
    assert!(!ws.registry().contains(view(9)));
}

#[test]
fn adopt_view_advances_next_view_past_adopted_ids() {
    let mut ws = fresh_ws();
    ws.adopt_view(view(41), ViewType::Arrangement, "arr", None)
        .expect("adopt");

    let spawned = ws
        .spawn_detached_view(ViewType::Mixer, "mix")
        .expect("spawn");
    assert!(spawned.get() > 41, "spawned id {spawned} must pass 41");
}

#[test]
fn adopted_window_destroyed_detaches_views_to_pool() {
    let mut ws = fresh_ws();
    let w = win(2);
    ws.adopt_window(w, "temp", geom()).expect("adopt window");
    let v = view(6);
    ws.adopt_view(v, ViewType::SignalFlow, "flow", Some(DockTarget::Window(w)))
        .expect("adopt view");

    ws.on_window_event(w, &HostEvent::Destroyed)
        .expect("destroyed");

    // Default DetachViews: the view survives in the pool, registry
    // and state intact; the window record is gone.
    assert!(ws.dock().is_detached(v));
    assert!(ws.registry().contains(v));
    assert!(ws.states().get(v).is_some());
    assert!(ws.windows().iter().all(|r| r.id != w));
    assert!(!ws.dock().is_registered(w));
}

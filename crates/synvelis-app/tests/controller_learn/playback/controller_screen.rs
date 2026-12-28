//! Product Controller Map/Inspector read-side projection using the actual
//! App controller owner, existing Mock MIDI devices and real callback cadence.

use super::*;
#[path = "controller_screen/learn.rs"]
mod learn;
use ruviform_audio_core::midi_output::{MidiOutputInfo, mock::MockBackend as OutputBackend};
use ruviform_ui::view::{CellValue, ComponentSpec, ViewSpec};
use serde_json::json;
use synvelis_app::{main_screen_spec, main_view_id};

fn spec(app: &SynvelisApp) -> ViewSpec {
    main_screen_spec(&app.main_screen_cell().borrow())
}

fn component<'a>(root: &'a ComponentSpec, wanted: &str) -> Option<&'a ComponentSpec> {
    match root {
        ComponentSpec::Panel(panel) => {
            if panel.key.0 == wanted {
                Some(root)
            } else {
                panel
                    .children
                    .iter()
                    .find_map(|child| component(child, wanted))
            }
        }
        ComponentSpec::Split(split) => {
            if split.key.0 == wanted {
                Some(root)
            } else {
                split
                    .children
                    .iter()
                    .find_map(|child| component(child, wanted))
            }
        }
        ComponentSpec::Tabs(tabs) => {
            if tabs.key.0 == wanted {
                Some(root)
            } else {
                tabs.tabs
                    .iter()
                    .find_map(|tab| component(&tab.child, wanted))
            }
        }
        ComponentSpec::Table(table) if table.key.0 == wanted => Some(root),
        ComponentSpec::Label(label) if label.key.0 == wanted => Some(root),
        ComponentSpec::Button(button) if button.key.0 == wanted => Some(root),
        _ => None,
    }
}

fn rows(view: &ViewSpec, key: &str) -> Vec<Vec<String>> {
    let Some(ComponentSpec::Table(table)) = component(&view.root, key) else {
        panic!("missing production table {key}");
    };
    assert!(table.selection.is_none(), "the projection is read-only");
    table
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| match cell {
                    Some(CellValue::Text(text)) => text.clone(),
                    _ => panic!("expected textual controller evidence"),
                })
                .collect()
        })
        .collect()
}

fn label<'a>(view: &'a ViewSpec, key: &str) -> &'a str {
    let Some(ComponentSpec::Label(label)) = component(&view.root, key) else {
        panic!("missing production label {key}");
    };
    &label.text
}

fn row_for<'a>(rows: &'a [Vec<String>], id: &str) -> &'a [String] {
    rows.iter().find(|row| row[0] == id).expect("authored row")
}

fn inspect_master(f: &mut DomainFixture) {
    f.app.op_window_adopt(&json!({"window_id": "w1"})).unwrap();
    f.app
        .op_view_attach(&json!({"view_id": main_view_id(), "window_id": "w1"}))
        .unwrap();
    f.app
        .op_control_subscribe(&json!({"view_id": main_view_id(), "target": f.ta.to_tagged()}))
        .unwrap();
}

fn configure_feedback(f: &mut DomainFixture) {
    let session = f.app.workspace_mut().session_mut();
    let expected = session.project().control.controller_mappings[&f.ma].clone();
    let mut spec = expected.spec();
    spec.feedback_address = Some(ControllerCcAddress::absolute7(2, 75).unwrap());
    session
        .apply(
            ProjectOp::ReplaceControllerMapping {
                mapping_id: f.ma,
                expected,
                spec,
            },
            session.revision(),
        )
        .unwrap();
}

fn assert_map_identity(view: &ViewSpec, f: &DomainFixture) {
    let maps = rows(view, "controller.map.mappings");
    assert_eq!(maps.len(), 2);
    let a = row_for(&maps, &f.ma.to_tagged());
    let b = row_for(&maps, &f.mb.to_tagged());
    assert_eq!(a[1], f.a.to_tagged());
    assert_eq!(b[1], f.b.to_tagged());
    assert_eq!(a[2], "MIDI1 Ch 3 CC 74");
    assert_eq!(b[2], a[2]);
    assert!(a[3].contains(&f.ta.to_tagged()));
    assert!(b[3].contains(&f.tb.to_tagged()));
    assert_ne!(a[3], b[3]);
    assert_eq!(a[4], "Enabled; Writable target");
    assert_eq!(a[5], "Pickup; 0 → 1");
    let inspector = rows(view, "controller.inspector.mappings");
    assert_eq!(inspector, vec![a.to_vec()]);
    assert!(label(view, "controller.inspector.status").contains(&f.ta.to_tagged()));
    let rev = revision(&f.app).0;
    assert!(label(view, "controller.map.status").starts_with(&format!("Project revision {rev} —")));
    assert!(
        label(view, "controller.inspector.status").contains(&format!("Project revision {rev} —"))
    );
}

#[test]
fn controller_map_labels_a_late_rolling_cc_as_blocked() {
    let mut f = rolling::rolling();
    inspect_master(&mut f);
    f.enqueue_cc(Some(127), None);
    rolling::advance(&mut f, 32);
    let sources = rows(&spec(&f.app), "controller.map.sources");
    assert_eq!(
        row_for(&sources, &f.a.to_tagged())[4],
        "Blocked late CC at project frame 274"
    );
    assert_eq!(
        row_for(&sources, &f.b.to_tagged())[4],
        "No current observation"
    );
}

#[test]
fn controller_map_and_inspector_use_same_authored_rows_and_directional_current_observations() {
    let mut f = DomainFixture::new(AutomationMode::Off);
    inspect_master(&mut f);
    f.tick(0, Some(0), None);
    assert_eq!(f.status(f.a), Some(ControllerDomainStatus::PickupWaiting));
    let initial = spec(&f.app);
    assert_map_identity(&initial, &f);
    let sources = rows(&initial, "controller.map.sources");
    let a = row_for(&sources, &f.a.to_tagged());
    let b = row_for(&sources, &f.b.to_tagged());
    assert_eq!(a[2], "Open input: identical label (mock:a)");
    assert_eq!(b[2], "Open input: identical label (mock:b)");
    assert_eq!(a[3], "No current output observation");
    assert_eq!(b[3], a[3]);
    assert_eq!(a[4], "PickupWaiting");
    assert_eq!(b[4], "No current observation");
    assert_eq!(
        row_for(
            &rows(&initial, "controller.map.mappings"),
            &f.ma.to_tagged()
        )[7],
        "Not configured"
    );

    configure_feedback(&mut f);
    let mut backend = OutputBackend::new();
    let output = backend.add_port(MidiOutputInfo::new(
        "out-a".into(),
        "feedback port".into(),
        MidiPortOrigin::Virtual,
        MidiPortCapabilities::midi1_unstamped(),
    ));
    let choices = f
        .app
        .enumerate_controller_outputs("mock-out", &backend)
        .unwrap();
    f.app.attach_controller_output(f.a, &choices[0]).unwrap();
    f.tick(20, None, None);
    assert_eq!(output.sent_count(), 1);
    let rev = revision(&f.app);
    let before = f.app.workspace().session().project().clone();
    let observed = spec(&f.app);
    assert_map_identity(&observed, &f);
    let sources = rows(&observed, "controller.map.sources");
    assert_eq!(
        row_for(&sources, &f.a.to_tagged())[3],
        "Open output: feedback port (out-a)"
    );
    assert_eq!(
        row_for(&sources, &f.b.to_tagged())[3],
        "No current output observation"
    );
    let mapping_rows = rows(&observed, "controller.map.mappings");
    let a = row_for(&mapping_rows, &f.ma.to_tagged());
    assert_eq!(a[6], "MIDI1 Ch 3 CC 75");
    assert_eq!(a[7], "Backend accepted 64");
    assert_eq!(revision(&f.app), rev);
    assert_eq!(f.app.workspace().session().project(), &before);
    assert_eq!(output.sent_count(), 1, "screen reads do not send");

    assert!(f.app.revoke_controller_input(f.a));
    let remaining = spec(&f.app);
    let sources = rows(&remaining, "controller.map.sources");
    assert_eq!(
        row_for(&sources, &f.a.to_tagged())[2],
        "No open input handle"
    );
    assert_eq!(
        row_for(&sources, &f.a.to_tagged())[3],
        "Open output: feedback port (out-a)"
    );
    assert_eq!(
        row_for(&sources, &f.b.to_tagged())[2],
        "Open input: identical label (mock:b)"
    );
    assert_map_identity(&remaining, &f);
    assert_eq!(revision(&f.app), rev, "runtime closure is not unlearn");
    assert_eq!(f.app.workspace().session().project(), &before);

    let session = f.app.workspace_mut().session_mut();
    let expected = session.project().control.controller_mappings[&f.ma].clone();
    session
        .apply(
            ProjectOp::RemoveControllerMapping {
                mapping_id: f.ma,
                expected,
            },
            session.revision(),
        )
        .unwrap();
    let removed = spec(&f.app);
    assert_eq!(rows(&removed, "controller.map.mappings").len(), 1);
    assert_eq!(
        rows(&removed, "controller.inspector.mappings"),
        Vec::<Vec<String>>::new()
    );
    assert!(f.app.workspace_mut().session_mut().undo().unwrap());
    assert_map_identity(&spec(&f.app), &f);
    assert!(f.app.workspace_mut().session_mut().redo().unwrap());
    assert_eq!(
        rows(&spec(&f.app), "controller.inspector.mappings"),
        Vec::<Vec<String>>::new()
    );
}

#[cfg(feature = "gpui-test")]
#[test]
fn controller_map_real_app_projection_mounts_in_gpui_simulated_window() {
    use ruviform_ui::view::{AttachEpochAllocator, ComponentKey, ViewHost};
    use ruviform_ui::{WindowSpec, ipc::Event};
    use ruviform_ui_gpui::{GpuiGuiTest, ViewMount};
    use ruviform_ui_test::{SemanticGuiTest, TargetQuery};

    let mut f = DomainFixture::new(AutomationMode::Off);
    inspect_master(&mut f);
    let view = synvelis_app::main_view_instance();
    let projection = spec(&f.app);
    assert_map_identity(&projection, &f);
    let Some(ComponentSpec::Tabs(tabs)) = component(&projection.root, "screen.tabs") else {
        panic!("the Controller Map belongs to the production tab strip");
    };
    let index = tabs
        .tabs
        .iter()
        .position(|tab| tab.key.0 == "tab.controller_map")
        .unwrap();
    let mut gui = GpuiGuiTest::new();
    let mut host = ViewHost::new(view, AttachEpochAllocator::new().mint());
    host.mount(projection).unwrap();
    host.drain_events();
    let window = gui
        .observer_mut()
        .driver_mut()
        .create_view_window(&WindowSpec::default(), ViewMount { host, theme: None })
        .unwrap();
    gui.settle().unwrap();
    let tabs_key = ComponentKey("screen.tabs".into());
    let tabs = gui
        .resolve_target(&TargetQuery::new(window, view).component(tabs_key.clone()))
        .unwrap();
    gui.select_tab(&tabs, &tabs_key, index).unwrap();
    gui.settle().unwrap();
    let intents = gui.drain_intents();
    let [selection] = intents.as_slice() else {
        panic!("one simulated tab-selection intent expected");
    };
    // This adapter fixture mounts the actual App-issued projection, but
    // has no NativeShell. Acknowledge only the simulated tab selection,
    // as the existing GPUI scenario lane does; no controller edit receipt.
    gui.post_event(
        &tabs,
        &Event::Result {
            id: selection.command_id.clone(),
            ok: true,
            data: Some(json!({"status": "applied"})),
            error: None,
        },
    )
    .unwrap();
    gui.settle().unwrap();
    assert_eq!(gui.observe(&tabs, &tabs_key).unwrap().selected, Some(index));
    let row_key = ComponentKey("controller.map.mappings".into());
    let target = gui
        .resolve_target(&TargetQuery::new(window, view).component(row_key.clone()))
        .unwrap();
    let snapshot = gui.observe(&target, &row_key).unwrap();
    assert!(snapshot.mounted);
    assert!(snapshot.selected.is_none());
    assert!(gui.select_row(&target, &row_key, 0).is_err());
}

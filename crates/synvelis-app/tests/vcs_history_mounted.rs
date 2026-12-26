//! Mounted immutable VCS History controls (#1884). The fixture owns a local
//! Git worktree; no remotes or external services. The passive #95 projection
//! remains separately tested.

mod common;

#[cfg(any(feature = "gpui-test", all(windows, feature = "real-os-scenario")))]
#[path = "vcs_history_mounted/product.rs"]
mod product;
#[cfg(feature = "gpui-test")]
#[path = "vcs_history_mounted/gpui.rs"]
mod gpui;
#[cfg(all(windows, feature = "real-os-scenario"))]
#[path = "vcs_history_mounted/real.rs"]
mod real;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::ipc::{Event, Intent};
use ruviform_ui::view::{ComponentKey, ComponentSpec, ViewEvent, ViewSpec};
use ruviform_ui::{DriverEvent, WindowId, WindowLifecycle};
use ruviform_ui_test::FakeDriver;
use serde_json::{Value, json};
use synvelis_app::{NativeShell, VcsScreenState, history_screen_spec, mount_vcs_history_view};

type Screens = Rc<RefCell<BTreeMap<ViewInstanceId, VcsScreenState>>>;

fn instance(view: &str) -> ViewInstanceId {
    ViewInstanceId::new(view.strip_prefix("view-").unwrap().parse().unwrap()).unwrap()
}

fn current(screens: &Screens, view: ViewInstanceId) -> VcsScreenState {
    screens.borrow()[&view].clone()
}

fn history_key(spec: &ViewSpec) -> ComponentKey {
    fn find(component: &ComponentSpec) -> Option<ComponentKey> {
        match component {
            ComponentSpec::Table(table) if table.key.0.starts_with("vcs.history.") => Some(table.key.clone()),
            ComponentSpec::Panel(panel) => panel.children.iter().find_map(find),
            ComponentSpec::Split(split) => split.children.iter().find_map(find),
            _ => None,
        }
    }
    find(&spec.root).expect("actionable mounted history table")
}

fn deliver(shell: &mut NativeShell, driver: &mut FakeDriver, window: WindowId, intent: Intent) {
    driver.inject(DriverEvent::Windowed {
        window,
        event: WindowLifecycle::Action(intent),
    });
    driver.pump(&mut |ev, d| shell.handle(ev, d));
}

fn result(driver: &FakeDriver, window: WindowId, id: &str) -> (bool, Option<Value>) {
    driver.events_for(window).iter().filter_map(|event| match event {
        Event::Result { id: actual, ok, data, .. } if actual == id => Some((*ok, data.clone())),
        _ => None,
    }).next_back().expect("typed command result")
}

/// A real ViewHost minted this row command from the displayed first
/// page. Loading the next page retires its listing even when row zero
/// happens to name the same commit. Delayed input may not retarget.
#[test]
fn delayed_mounted_row_rejects_a_changed_history_page() {
    let mut app = common::vcs::fixture_backend();
    let view = common::vcs::open(&mut app);
    let inst = instance(&view);
    common::vcs::action_on(&mut app, &view, json!({"action":"refresh"}));
    let screens = app.vcs_screen_cell();
    let state = current(&screens, inst);
    assert_eq!(state.view.as_ref().unwrap().rows.len(), 2);
    let key = history_key(&history_screen_spec(&state));
    let mut host = mount_vcs_history_view(&app.attach_epoch_allocator(), inst, &state).unwrap();
    host.select_row(host.generation(), &key, 0).unwrap();
    let mut intents = host.drain_events().into_iter().filter_map(|event| match event {
        ViewEvent::Intent { intent, command_id, expect_receipt } => Some(Intent::new(command_id.clone(), "rvf.ui.command.v1", json!({
            "command_id":command_id,"expect_receipt":expect_receipt,"intent":intent
        }))),
        _ => None,
    });
    let pending = intents.next().unwrap();
    assert!(intents.next().is_none());
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    let mut driver = FakeDriver::new();
    let window = shell.open_main(&mut driver).unwrap();
    for event in [WindowLifecycle::Created, WindowLifecycle::Ready] {
        driver.inject(DriverEvent::Windowed {window,event});
        driver.pump(&mut |ev,d|shell.handle(ev,d));
    }
    shell.attach_view(&mut driver, window, &view, &[]).unwrap();
    deliver(&mut shell,&mut driver,window,Intent::new("more","syn.vcs.visual",json!({"action":"load_more","view_id":view})));
    assert!(result(&driver,window,"more").0);
    let after = current(&screens,inst);
    assert_eq!(after.view.as_ref().unwrap().rows.len(),4);
    assert_ne!(history_key(&history_screen_spec(&after)), key);
    let id = pending.id.clone();
    deliver(&mut shell,&mut driver,window,pending);
    assert!(!result(&driver,window,&id).0);
    let after_rejection = current(&screens,inst).view.unwrap();
    assert_eq!(after_rejection.selected,None);
    assert!(after_rejection.selection.is_none());
    assert_eq!(after_rejection.project_revision,state.view.unwrap().project_revision);
}

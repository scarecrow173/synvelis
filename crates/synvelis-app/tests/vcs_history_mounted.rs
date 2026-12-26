//! Mounted immutable VCS History controls (#1884). The fixture owns a local
//! Git worktree; no remotes or external services. The passive #95 projection
//! remains separately tested.

mod common;

#[cfg(feature = "gpui-test")]
#[path = "vcs_history_mounted/gpui.rs"]
mod gpui;
#[path = "vcs_history_mounted/product.rs"]
mod product;
#[cfg(all(windows, feature = "real-os-scenario"))]
#[path = "vcs_history_mounted/real.rs"]
mod real;
#[path = "vcs_history_mounted/two_windows_headless.rs"]
mod two_windows_headless;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::ipc::{Event, Intent};
use ruviform_ui::view::{ComponentKey, ComponentSpec, ViewEvent, ViewHost, ViewSpec};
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
            ComponentSpec::Table(table) if table.key.0.starts_with("vcs.history.") => {
                Some(table.key.clone())
            }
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
    driver
        .events_for(window)
        .iter()
        .filter_map(|event| match event {
            Event::Result {
                id: actual,
                ok,
                data,
                ..
            } if actual == id => Some((*ok, data.clone())),
            _ => None,
        })
        .next_back()
        .expect("typed command result")
}

/// A real `ViewHost` minted this row command from the displayed first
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
    let mut intents = host
        .drain_events()
        .into_iter()
        .filter_map(|event| match event {
            ViewEvent::Intent {
                intent,
                command_id,
                expect_receipt,
            } => Some(Intent::new(
                command_id.clone(),
                "rvf.ui.command.v1",
                json!({
                    "command_id":command_id,"expect_receipt":expect_receipt,"intent":intent
                }),
            )),
            _ => None,
        });
    let pending = intents.next().unwrap();
    assert!(intents.next().is_none());
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    let mut driver = FakeDriver::new();
    let window = shell.open_main(&mut driver).unwrap();
    for event in [WindowLifecycle::Created, WindowLifecycle::Ready] {
        driver.inject(DriverEvent::Windowed { window, event });
        driver.pump(&mut |ev, d| shell.handle(ev, d));
    }
    shell.attach_view(&mut driver, window, &view, &[]).unwrap();
    deliver(
        &mut shell,
        &mut driver,
        window,
        Intent::new(
            "more",
            "syn.vcs.visual",
            json!({"action":"load_more","view_id":view}),
        ),
    );
    assert!(result(&driver, window, "more").0);
    let after = current(&screens, inst);
    assert_eq!(after.view.as_ref().unwrap().rows.len(), 4);
    assert_ne!(history_key(&history_screen_spec(&after)), key);
    let id = pending.id.clone();
    deliver(&mut shell, &mut driver, window, pending);
    assert!(!result(&driver, window, &id).0);
    let after_rejection = current(&screens, inst).view.unwrap();
    assert_eq!(after_rejection.selected, None);
    assert!(after_rejection.selection.is_none());
    assert_eq!(
        after_rejection.project_revision,
        state.view.unwrap().project_revision
    );
}

fn minted(host: &mut ViewHost) -> Intent {
    let mut intents = host
        .drain_events()
        .into_iter()
        .filter_map(|event| match event {
            ViewEvent::Intent {
                intent,
                command_id,
                expect_receipt,
            } => Some(Intent::new(
                command_id.clone(),
                "rvf.ui.command.v1",
                json!({"command_id": command_id, "expect_receipt": expect_receipt, "intent": intent}),
            )),
            _ => None,
        });
    let command = intents.next().expect("one genuine mounted command");
    assert!(intents.next().is_none());
    command
}

struct Headless {
    shell: NativeShell,
    driver: FakeDriver,
    window: WindowId,
    inst: ViewInstanceId,
    screens: Screens,
    host: ViewHost,
}

impl Headless {
    fn send(&mut self, intent: Intent, expected: bool) -> Option<Value> {
        let id = intent.id.clone();
        deliver(&mut self.shell, &mut self.driver, self.window, intent);
        let (ok, data) = result(&self.driver, self.window, &id);
        assert_eq!(ok, expected, "actual mounted command {id}: {data:?}");
        let spec = history_screen_spec(&current(&self.screens, self.inst));
        self.host.update(spec, self.host.generation()).unwrap();
        data
    }

    fn api(&mut self, id: &str, op: &str) -> Value {
        self.send(Intent::new(id, op, json!({})), true).unwrap()
    }

    fn button(&mut self, key: &str) {
        self.host
            .invoke(self.host.generation(), &key.into())
            .unwrap();
        let intent = minted(&mut self.host);
        let _ = self.send(intent, true);
    }

    fn row(&mut self, oid: &str) {
        let state = current(&self.screens, self.inst);
        let key = history_key(&history_screen_spec(&state));
        let row = state
            .view
            .unwrap()
            .rows
            .iter()
            .position(|r| r.commit_oid == oid)
            .unwrap();
        self.host
            .select_row(self.host.generation(), &key, row)
            .unwrap();
        let intent = minted(&mut self.host);
        let _ = self.send(intent, true);
        assert_eq!(
            current(&self.screens, self.inst)
                .view
                .unwrap()
                .selected
                .as_deref(),
            Some(oid)
        );
    }
}

fn changed_real_listing(ui: &mut Headless, fixture: &product::Fixture) {
    let history = current(&ui.screens, ui.inst).view.unwrap();
    assert_eq!(history.rows.len(), 4);
    let merge_row = history
        .rows
        .iter()
        .position(|row| row.commit_oid == fixture.merge)
        .unwrap();
    assert_eq!(
        history.rows[merge_row].parents,
        [fixture.left.clone(), fixture.right.clone()]
    );
    // A controlled fixture-only external ref update replaces history.
    // The delayed input came from the old genuine mounted ViewHost.
    let spec = history_screen_spec(&current(&ui.screens, ui.inst));
    ui.host
        .select_row(ui.host.generation(), &history_key(&spec), merge_row)
        .unwrap();
    let stale = minted(&mut ui.host);
    fixture.set_fixture_head(&fixture.left);
    let moved = product::disk_proof(&fixture.root);
    ui.button("vcs.refresh");
    let replaced = current(&ui.screens, ui.inst).view.unwrap();
    assert_ne!(history.rows, replaced.rows);
    assert!(
        replaced
            .rows
            .iter()
            .all(|row| row.commit_oid != fixture.merge)
    );
    let _ = ui.send(stale, false);
    assert_eq!(current(&ui.screens, ui.inst).view.unwrap().selected, None);
    assert_eq!(product::disk_proof(&fixture.root), moved);
    fixture.set_fixture_head(&fixture.merge);
    ui.button("vcs.refresh");
    fixture.assert_disk();
}

fn repin_real_pair(ui: &mut Headless, fixture: &product::Fixture) {
    use synvelis_workspace::VcsViewMode;
    ui.row(&fixture.merge);
    ui.button("vcs.pin.b");
    ui.button(&format!("vcs.parent.{}", fixture.right));
    let old = current(&ui.screens, ui.inst).view.unwrap();
    let old_key = fixture.assert_compare(&old, &fixture.right, VcsViewMode::SideBySide);
    // Capture an old selection's actual button press; deliver it only
    // after the user chooses another row.
    ui.host
        .invoke(ui.host.generation(), &"vcs.pin.a".into())
        .unwrap();
    let pending = minted(&mut ui.host);
    ui.row(&fixture.base);
    let _ = ui.send(pending, false);
    assert_eq!(
        fixture.assert_compare(
            &current(&ui.screens, ui.inst).view.unwrap(),
            &fixture.right,
            VcsViewMode::SideBySide
        ),
        old_key
    );
    ui.button("vcs.pin.a");
    let next = current(&ui.screens, ui.inst).view.unwrap();
    assert_ne!(
        fixture.assert_compare(&next, &fixture.base, VcsViewMode::SideBySide),
        old_key
    );
}

#[test]
fn mounted_real_git_history_rejects_delayed_pin_and_keeps_live_authority() {
    let fixture = product::Fixture::new();
    let mut app = fixture.app();
    let before = app.project_info();
    let control = app.op_control_status();
    let (view, inst, screens, host, _) = product::prepare(&mut app);
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    let mut driver = FakeDriver::new();
    let window = shell.open_main(&mut driver).unwrap();
    for event in [WindowLifecycle::Created, WindowLifecycle::Ready] {
        driver.inject(DriverEvent::Windowed { window, event });
        driver.pump(&mut |ev, d| shell.handle(ev, d));
    }
    shell.attach_view(&mut driver, window, &view, &[]).unwrap();
    let mut ui = Headless {
        shell,
        driver,
        window,
        inst,
        screens,
        host,
    };
    ui.button("vcs.refresh");
    changed_real_listing(&mut ui, &fixture);
    repin_real_pair(&mut ui, &fixture);
    assert_eq!(ui.api("project-info", "syn.project.info"), before);
    let after_control = ui.api("control-info", "syn.control.status");
    for key in [
        "engine",
        "generation",
        "active_generation",
        "frame_base",
        "surface",
    ] {
        assert_eq!(
            after_control[key], control[key],
            "unmodified engine field {key}"
        );
    }
    fixture.assert_disk();
    // Explicit Undo after the read-only flow still undoes the fixture
    // edit, not a hidden History gesture or compare mutation.
    let _ = ui.api("undo-fixture-edit", "syn.project.undo");
    assert_eq!(ui.api("post-undo", "syn.project.info")["name"], "merge");
    let _ = ui.api("redo-fixture-edit", "syn.project.redo");
    assert_eq!(
        ui.api("post-redo", "syn.project.info")["name"],
        "live-not-saved"
    );
    fixture.assert_disk();
}

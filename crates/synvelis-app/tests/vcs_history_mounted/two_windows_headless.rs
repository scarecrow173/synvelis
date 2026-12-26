//! Two view-local History mounts with actual Git and typed shell results.

use std::time::Duration;

use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::ipc::Intent;
use ruviform_ui::view::ViewHost;
use ruviform_ui::{DriverEvent, WindowDriver, WindowId, WindowLifecycle, WindowSpec};
use ruviform_ui_test::FakeDriver;
use serde_json::json;
use synvelis_app::{NativeShell, history_screen_spec};
use synvelis_workspace::{VcsHistoryView, VcsViewMode};

use super::product::{Fixture, prepare};
use super::{Screens, current, deliver, history_key, minted, result};

struct Mount {
    view: String,
    inst: ViewInstanceId,
    window: WindowId,
    host: ViewHost,
}

struct Pair {
    shell: NativeShell,
    driver: FakeDriver,
    screens: Screens,
    mounts: [Mount; 2],
}

fn ready(shell: &mut NativeShell, driver: &mut FakeDriver, window: WindowId) {
    for event in [WindowLifecycle::Created, WindowLifecycle::Ready] {
        driver.inject(DriverEvent::Windowed { window, event });
        driver.pump(&mut |event, driver| shell.handle(event, driver));
    }
}

impl Pair {
    fn new(fixture: &Fixture) -> Self {
        let mut app = fixture.app();
        let (first_view, first_inst, screens, first_host, _) = prepare(&mut app);
        let (second_view, second_inst, _, second_host, _) = prepare(&mut app);
        assert_ne!(first_inst, second_inst);
        let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
        let mut driver = FakeDriver::new();
        let first = shell.open_main(&mut driver).unwrap();
        ready(&mut shell, &mut driver, first);
        let second = driver.create_window(&WindowSpec::default()).unwrap();
        ready(&mut shell, &mut driver, second);
        shell
            .attach_view(&mut driver, first, &first_view, &[])
            .unwrap();
        shell
            .attach_view(&mut driver, second, &second_view, &[])
            .unwrap();
        Self {
            shell,
            driver,
            screens,
            mounts: [
                Mount {
                    view: first_view,
                    inst: first_inst,
                    window: first,
                    host: first_host,
                },
                Mount {
                    view: second_view,
                    inst: second_inst,
                    window: second,
                    host: second_host,
                },
            ],
        }
    }

    fn view(&self, index: usize) -> VcsHistoryView {
        current(&self.screens, self.mounts[index].inst)
            .view
            .unwrap()
    }

    fn send(&mut self, index: usize, intent: Intent, expected: bool) {
        let id = intent.id.clone();
        let mount = &self.mounts[index];
        deliver(&mut self.shell, &mut self.driver, mount.window, intent);
        let (ok, data) = result(&self.driver, mount.window, &id);
        assert_eq!(ok, expected, "typed History command result {id}");
        if expected {
            let data = data.expect("typed Applied payload");
            assert_eq!(data["status"], "applied");
            assert_eq!(data["view_id"], mount.view);
        }
        for mount in &mut self.mounts {
            let spec = history_screen_spec(&current(&self.screens, mount.inst));
            mount.host.update(spec, mount.host.generation()).unwrap();
        }
    }

    fn button(&mut self, index: usize, key: &str) {
        let host = &mut self.mounts[index].host;
        host.invoke(host.generation(), &key.into()).unwrap();
        let intent = minted(host);
        self.send(index, intent, true);
    }

    fn pending_row(&mut self, index: usize, oid: &str) -> Intent {
        let mount = &mut self.mounts[index];
        let state = current(&self.screens, mount.inst);
        let key = history_key(&history_screen_spec(&state));
        let row = state
            .view
            .unwrap()
            .rows
            .iter()
            .position(|row| row.commit_oid == oid)
            .unwrap();
        mount
            .host
            .select_row(mount.host.generation(), &key, row)
            .unwrap();
        minted(&mut mount.host)
    }

    fn row(&mut self, index: usize, oid: &str) {
        let pending = self.pending_row(index, oid);
        self.send(index, pending, true);
        assert_eq!(self.view(index).selected.as_deref(), Some(oid));
    }

    fn pin_parent(&mut self, index: usize, fixture: &Fixture, oid: &str) -> String {
        self.row(index, &fixture.merge);
        self.button(index, "vcs.pin.b");
        assert!(self.view(index).selection.is_none());
        self.button(index, &format!("vcs.parent.{oid}"));
        let view = self.view(index);
        assert_eq!(
            view.selection.as_ref().unwrap().chosen_parent.as_deref(),
            Some(&oid[..12])
        );
        fixture.assert_compare(&view, oid, VcsViewMode::SideBySide)
    }

    fn close_second(&mut self) {
        let mount = &self.mounts[1];
        deliver(
            &mut self.shell,
            &mut self.driver,
            mount.window,
            Intent::new(
                "close-second-history",
                "syn.vcs.visual",
                json!({"action": "close", "view_id": mount.view}),
            ),
        );
        assert!(result(&self.driver, mount.window, "close-second-history").0);
        assert!(!self.screens.borrow().contains_key(&mount.inst));
    }
}

#[test]
fn two_history_views_keep_distinct_pinned_parents_and_typed_owner_receipts() {
    let fixture = Fixture::new();
    let mut pair = Pair::new(&fixture);
    pair.button(0, "vcs.refresh");
    pair.button(1, "vcs.refresh");
    let second_empty = pair.view(1);
    assert!(second_empty.selection.is_none());
    let right_key = pair.pin_parent(0, &fixture, &fixture.right);
    assert_eq!(pair.view(1), second_empty);
    let first = pair.view(0);
    let left_key = pair.pin_parent(1, &fixture, &fixture.left);
    assert_ne!(right_key, left_key);
    assert_eq!(pair.view(0), first);

    // A genuine row command minted in the first mount cannot be
    // delivered to the other attached WindowId, even with same listing.
    let other = pair.view(1);
    let delayed = pair.pending_row(0, &fixture.base);
    pair.send(1, delayed, false);
    assert_eq!(pair.view(0), first);
    assert_eq!(pair.view(1), other);

    pair.button(1, "vcs.mode.focus");
    pair.row(1, &fixture.base);
    assert_eq!(
        fixture.assert_compare(&pair.view(1), &fixture.left, VcsViewMode::ChangeFocus),
        left_key
    );
    assert_eq!(pair.view(0), first);
    pair.close_second();
    assert_eq!(pair.view(0), first);
    fixture.assert_disk();
}

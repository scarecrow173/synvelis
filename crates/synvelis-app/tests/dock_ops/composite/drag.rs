use super::*;
use ruviform_ui::{DockDestination, DockTarget, DropZone};
use ruviform_ui_gpui::SimulatedInput as Input;
use synvelis_app::{main_view_instance, secondary_view_instance};

#[path = "../../common/dock_pointer.rs"]
mod pointer;
use pointer::{FLOAT_X, FLOAT_Y, desktop, frame, main_zone, press_deck};

impl Fixture {
    fn tick(&mut self) {
        self.product
            .borrow_mut()
            .event(DriverEvent::Tick, self.gui.observer_mut().driver_mut());
    }

    fn pump(&mut self) {
        for _ in 0..3 {
            self.tick();
            self.settle();
        }
    }

    fn visible_in(&self, window: WindowId, suffix: &str) -> Option<ComponentKey> {
        self.gui
            .observer()
            .drawn(window)?
            .components
            .iter()
            .find(|c| c.key.0.ends_with(suffix))
            .map(|c| c.key.clone())
    }

    fn deck_owner(&self) -> WindowId {
        let product = self.product.borrow();
        assert_eq!(product.shell.view_window("view-1"), Some(self.window));
        let owner = product.shell.view_window("view-2").unwrap();
        let mounts = product.mounts.borrow();
        assert_eq!(mounts.len(), 2);
        for m in mounts.iter() {
            assert!(m.attached);
            assert_eq!(product.shell.view_window(&m.view_id), Some(m.window));
        }
        owner
    }

    fn check_docked(&self) {
        assert_eq!(self.deck_owner(), self.window);
        assert_eq!(self.gui.observer().driver().windows(), [self.window]);
        assert!(self.visible(":transport2.play").is_some());
        assert!(self.visible(":screen2.dock.detach").is_some());
    }

    fn check_detached(&self) -> WindowId {
        let other = self.deck_owner();
        assert_ne!(other, self.window);
        assert_eq!(self.gui.observer().driver().windows().len(), 2);
        assert!(self.visible(":transport2.play").is_none());
        assert!(self.visible(":project.save").is_some());
        assert!(self.visible_in(other, ":transport2.play").is_some());
        assert!(self.visible_in(other, ":screen2.dock.redock").is_some());
        other
    }
}

#[test]
fn mounted_deck_buttons_relocate_and_retire_only_the_empty_window() {
    let mut f = Fixture::new();
    f.check_docked();
    f.select(0);
    let nested = f.snapshot(":screen.tabs").0;
    f.gui
        .observer()
        .try_select_tab(f.window, &nested, 1)
        .unwrap();
    f.settle();
    assert!(f.visible(":transport.play").is_some());
    f.select(1);
    let old = f.invoke(":screen2.dock.detach");
    f.pump();
    let other = f.check_detached();
    assert!(f.visible(":transport.play").is_some());
    let key = f.visible_in(other, ":screen2.dock.redock").unwrap();
    f.gui.observer().try_invoke(other, &key).unwrap();
    f.settle();
    f.pump();
    f.check_docked();
    assert_ne!(f.visible(":screen2.dock.detach").unwrap(), old);
    f.select(0);
    assert!(f.visible(":transport.play").is_some());
    assert!(f.visible(":transport2.play").is_none());
    f.invoke(":transport.play");
    assert_eq!(f.status(), "Playing");
    f.invoke(":transport.stop");
    assert_eq!(f.status(), "Stopped");
}

impl Fixture {
    fn input(&mut self, source: WindowId, input: Input) {
        let ui = self.gui.observer_mut();
        let current = frame(ui, source);
        ui.simulate(&current, input).unwrap();
        self.settle();
    }

    fn begin_drag(&mut self, source: WindowId, x: f64, y: f64) {
        let size = frame(self.gui.observer_mut(), self.window).viewport;
        desktop(self.gui.observer_mut(), self.window, size, 0);
        self.pump();
        press_deck(self.gui.observer_mut(), source);
        self.settle();
        assert!(frame(self.gui.observer_mut(), source).captured);
        self.input(source, Input::CapturedMove { x, y });
    }

    fn release_detach(&mut self) {
        let (x, y) = (f64::from(FLOAT_X), f64::from(FLOAT_Y));
        self.begin_drag(self.window, x, y);
        assert!(matches!(
            self.gui.observer().driver().dock_preview(),
            Some(DockDestination::Detach(_))
        ));
        self.input(self.window, Input::CapturedUp { x, y });
    }
}

#[test]
fn captured_deck_header_detaches_then_redocks_over_existing_main_tab() {
    let mut f = Fixture::new();
    f.release_detach();
    let size = frame(f.gui.observer_mut(), f.window).viewport;
    f.tick();
    assert_eq!(f.gui.observer().driver().windows().len(), 2);
    assert_eq!(f.deck_owner(), f.window);
    desktop(f.gui.observer_mut(), f.window, size, 0);
    f.pump();
    let deck = f.check_detached();
    assert_eq!(
        frame(f.gui.observer_mut(), f.window).leaves[0].views(),
        &[main_view_instance()]
    );
    assert_eq!(
        frame(f.gui.observer_mut(), deck).leaves[0].views(),
        &[secondary_view_instance()]
    );
    let left = frame(f.gui.observer_mut(), f.window).leaves[0].body().x + 3. - f64::from(FLOAT_X);
    let (_, y) = main_zone(f.gui.observer_mut(), f.window);
    let published = f
        .product
        .borrow()
        .shell
        .inspect_dock(|_, _, pair| pair.unwrap().operation);
    f.begin_drag(deck, left, y);
    assert_eq!(
        f.gui.observer().driver().dock_preview(),
        Some(DockDestination::Redock(DockTarget::Zone {
            window: f.window,
            anchor: main_view_instance(),
            zone: DropZone::Left,
        }))
    );
    f.input(deck, Input::CapturedUp { x: left, y });
    f.pump();
    assert_eq!(f.check_detached(), deck);
    f.product.borrow().shell.inspect_dock(|_, pending, pair| {
        assert!(pending.is_none());
        assert_eq!(pair.unwrap().operation, published);
    });
    let (x, y) = main_zone(f.gui.observer_mut(), f.window);
    f.begin_drag(deck, x, y);
    assert_eq!(
        f.gui.observer().driver().dock_preview(),
        Some(DockDestination::Redock(DockTarget::Zone {
            window: f.window,
            anchor: main_view_instance(),
            zone: DropZone::Tab,
        }))
    );
    f.input(deck, Input::CapturedUp { x, y });
    f.pump();
    f.check_docked();
    assert_eq!(
        frame(f.gui.observer_mut(), f.window).leaves[0].views(),
        &[main_view_instance(), secondary_view_instance()]
    );
}

#[derive(Debug, PartialEq)]
struct Original {
    pin: ViewMountPin,
    layout: ruviform_ui::DockTree,
    views: serde_json::Value,
    play: ComponentKey,
}

impl Fixture {
    fn original(&self) -> Original {
        self.check_docked();
        let host = self.gui.observer().observe(self.window).unwrap();
        let (layout, views) = self
            .product
            .borrow()
            .shell
            .inspect_dock(|app, pending, pair| {
                let dock = app.workspace().dock();
                assert!(pending.is_none() && pair.is_none());
                assert_eq!(dock.owner_of(secondary_view_instance()), Some(self.window));
                assert!(!dock.is_transferring(secondary_view_instance()));
                (dock.tree(self.window).unwrap().clone(), app.op_view_list())
            });
        Original {
            pin: ViewMountPin::new(self.window, host.view, host.attach_epoch, host.generation),
            layout,
            views,
            play: self.visible(":transport2.play").unwrap(),
        }
    }
}

#[test]
fn escape_outside_and_stale_desktop_leave_both_original_tabs_alive() {
    let mut f = Fixture::new();
    let original = f.original();
    f.begin_drag(f.window, f64::from(FLOAT_X), f64::from(FLOAT_Y));
    assert!(f.gui.observer().driver().dock_preview().is_some());
    f.input(f.window, Input::Key("escape".into()));
    f.pump();
    assert!(!frame(f.gui.observer_mut(), f.window).captured);
    assert!(f.gui.observer().driver().dock_preview().is_none());
    assert_eq!(f.original(), original);

    f.begin_drag(f.window, -800., -300.);
    assert!(f.gui.observer().driver().dock_preview().is_none());
    f.input(f.window, Input::CapturedUp { x: -800., y: -300. });
    f.pump();
    assert_eq!(f.original(), original);

    f.release_detach();
    let size = frame(f.gui.observer_mut(), f.window).viewport;
    desktop(f.gui.observer_mut(), f.window, size, 75);
    f.pump();
    assert_eq!(f.original(), original);
    f.invoke(":transport2.play");
    assert_eq!(f.status(), "Playing");
}

#[test]
fn destroyed_provisional_before_ready_retains_the_original_root_and_allows_retry() {
    let mut f = Fixture::new();
    let original = f.original();
    f.release_detach();
    let size = frame(f.gui.observer_mut(), f.window).viewport;
    f.tick();
    let target = f.product.borrow().shell.inspect_dock(|app, pending, _| {
        assert!(
            app.workspace()
                .dock()
                .is_transferring(secondary_view_instance())
        );
        pending.unwrap().operation().target()
    });
    assert_ne!(target, f.window);
    desktop(f.gui.observer_mut(), f.window, size, 0);
    f.gui
        .observer_mut()
        .driver_mut()
        .destroy_window(target)
        .unwrap();
    f.pump();
    assert_eq!(f.original(), original);
    assert!(f.gui.observer().observe(target).is_none());
    f.release_detach();
    f.tick();
    desktop(f.gui.observer_mut(), f.window, size, 0);
    f.pump();
    let other = f.check_detached();
    assert_ne!(other, target);
}

impl Fixture {
    fn action(&mut self, window: WindowId, intent: ruviform_ui::ipc::Intent) {
        self.product.borrow_mut().event(
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Action(intent),
            },
            self.gui.observer_mut().driver_mut(),
        );
        self.settle();
    }

    fn play_then_stop(&mut self, window: WindowId) -> ruviform_ui::ipc::Intent {
        let before = self.gui.observer().intents().len();
        for (suffix, expected) in [
            (":transport2.play", "Playing"),
            (":transport2.stop", "Stopped"),
        ] {
            let key = self.visible_in(window, suffix).unwrap();
            self.gui.observer().try_invoke(window, &key).unwrap();
            self.settle();
            assert_eq!(self.status(), expected);
        }
        let intents = self.gui.observer().intents();
        assert_eq!(intents.len(), before + 2);
        intents[before].clone()
    }

    fn reject_retired(&mut self, former: WindowId, stale: &ruviform_ui::ipc::Intent) {
        let current = self.deck_owner();
        let button = self.visible_in(current, ":transport2.play").unwrap();
        let phase = |f: &Self| {
            f.gui
                .observer()
                .observe(current)
                .unwrap()
                .components
                .into_iter()
                .find(|c| c.key == button)
                .unwrap()
                .snapshot
                .phase
        };
        let before = phase(self);
        self.action(former, stale.clone());
        self.action(current, stale.clone());
        let mut foreign = stale.clone();
        let claimed = self.gui.observer().observe(current).unwrap().view;
        foreign.params["intent"]["origin_view"] =
            serde_json::json!(format!("view-{}", claimed.get()));
        self.action(current, foreign);
        self.gui.observer_mut().driver_mut().post_event(
            current,
            &Event::result_ok(&stale.id, serde_json::json!({"status":"applied"})),
        );
        self.settle();
        assert_eq!(phase(self), before);
        assert_eq!(self.status(), "Stopped");
    }
}

#[test]
fn retired_host_receipts_and_invocations_cannot_replay_on_either_live_channel() {
    let mut f = Fixture::new();
    let original = f.play_then_stop(f.window);
    f.invoke(":screen2.dock.detach");
    f.pump();
    let other = f.check_detached();
    f.reject_retired(f.window, &original);
    let detached = f.play_then_stop(other);
    let back = f.visible_in(other, ":screen2.dock.redock").unwrap();
    f.gui.observer().try_invoke(other, &back).unwrap();
    f.settle();
    f.pump();
    f.check_docked();
    f.reject_retired(other, &detached);
    f.reject_retired(f.window, &original);
    let current = f.play_then_stop(f.window);
    assert_ne!(current.id, original.id);
    assert_ne!(current.id, detached.id);
}

#[test]
fn unscoped_ipc_cannot_bypass_the_dock_pair_or_replace_the_main_tab() {
    use ruviform_ui::ipc::Intent;
    let mut f = Fixture::new();
    f.invoke(":screen2.dock.detach");
    f.pump();
    let other = f.check_detached();
    let views = |f: &Fixture| {
        f.product
            .borrow()
            .shell
            .inspect_dock(|app, _, _| app.op_view_list())
    };
    let before = views(&f);
    for (op, view, target) in [
        ("syn.window.dock_prepare", "view-2", f.window),
        ("syn.view.attach", "view-2", f.window),
        ("syn.view.close", "view-2", f.window),
        ("syn.view.detach", "view-2", f.window),
        ("syn.view.attach", "view-2", other),
        ("syn.view.attach", "view-1", f.window),
    ] {
        f.action(
            other,
            Intent::new(
                "unscoped",
                op,
                serde_json::json!({
                    "window_id": target.to_string(), "view_id":view
                }),
            ),
        );
        f.pump();
        assert_eq!(views(&f), before, "{op} {view} {target}");
        assert_eq!(f.check_detached(), other);
    }
    f.play_then_stop(other);
}

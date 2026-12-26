//! Ordinary mounted `ViewHost` → `NativeShell` → App Learn interaction with
//! two actual RF mock controller inputs and a real split callback.
use super::*;
#[path = "learn/availability.rs"]
mod availability;
#[cfg(feature = "gpui-test")]
#[path = "learn/composite_gpui.rs"]
mod composite_gpui;
#[path = "learn/output.rs"]
mod output;
#[path = "learn/persistence.rs"]
mod persistence;
#[cfg(all(windows, feature = "real-os-scenario"))]
#[path = "learn/real_window.rs"]
mod real_window;
#[path = "learn/unlearn.rs"]
mod unlearn;
use ruviform_ui::{
    DriverEvent, WindowDriver, WindowId, WindowLifecycle, WindowSpec,
    behavior::CommandReceipt,
    ipc::{Event, Intent},
    view::{ComponentKey, ViewEvent, ViewHost},
};
use ruviform_ui_test::FakeDriver;
use std::{cell::RefCell, rc::Rc, time::Duration};
use synvelis_app::{
    MainScreenState, NativeShell, main_view_targets, mount_main_view, secondary_view_id,
    secondary_view_targets,
};

struct Mounted {
    _root: Scratch,
    control: synvelis_app::SessionRoutingControl,
    callback: synvelis_app::SessionRoutingCallback,
    pa: MockPort,
    pb: MockPort,
    shell: NativeShell,
    driver: FakeDriver,
    host: ViewHost,
    main: WindowId,
    sibling: WindowId,
    screen: Rc<RefCell<MainScreenState>>,
    a: ControllerSourceId,
    b: ControllerSourceId,
    ta: ParameterTargetId,
    tb: ParameterTargetId,
    ma: ControllerMappingId,
    mb: ControllerMappingId,
    events: Vec<Option<TimedMidiInput>>,
}

fn with_cc(mut event: TimedMidiInput, number: u8) -> TimedMidiInput {
    event.event.kind = MidiKind::ControlChange {
        controller: MidiController::new(number).unwrap(),
        value: MidiValue::from_u7(64),
    };
    event
}

impl Mounted {
    fn new(f: DomainFixture) -> Self {
        Self::with_tick(f, Duration::from_millis(16))
    }

    fn with_tick(f: DomainFixture, tick: Duration) -> Self {
        let events = f.app.controller_observed_clock().map_or_else(
            || vec![None, None, None],
            |(clock, _)| {
                let start = clock.frame();
                vec![
                    Some(cc(&f.app, DOMAIN, start + 1, 64)),
                    Some(with_cc(cc(&f.app, OTHER, start + BLOCK as u64 + 1, 64), 75)),
                    Some(with_cc(
                        cc(&f.app, DOMAIN, start + 2 * BLOCK as u64 + 1, 64),
                        76,
                    )),
                ]
            },
        );
        let screen = f.app.main_screen_cell();
        let host = mount_main_view(&f.app.attach_epoch_allocator(), &screen.borrow()).unwrap();
        let mut shell = NativeShell::new(f.app, tick).unwrap();
        let mut driver = FakeDriver::new();
        let main = driver.create_window(&WindowSpec::default()).unwrap();
        let sibling = driver.create_window(&WindowSpec::default()).unwrap();
        for window in [main, sibling] {
            driver.inject(DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Ready,
            });
        }
        driver.pump(&mut |event, driver| shell.handle(event, driver));
        shell
            .attach_view(&mut driver, main, &main_view_id(), &main_view_targets())
            .unwrap();
        shell
            .attach_view(
                &mut driver,
                sibling,
                &secondary_view_id(),
                &secondary_view_targets(),
            )
            .unwrap();
        let mut mounted = Self {
            _root: f.root,
            control: f.control,
            callback: f.callback,
            pa: f.pa,
            pb: f.pb,
            shell,
            driver,
            host,
            main,
            sibling,
            screen,
            a: f.a,
            b: f.b,
            ta: f.ta,
            tb: f.tb,
            ma: f.ma,
            mb: f.mb,
            events,
        };
        mounted.refresh();
        let spec = mounted.current();
        let Some(ComponentSpec::Tabs(tabs)) = component(&spec.root, "screen.tabs") else {
            panic!("production tab strip");
        };
        let index = tabs
            .tabs
            .iter()
            .position(|tab| tab.key.0 == "tab.controller_map")
            .unwrap();
        mounted
            .host
            .select_tab(
                mounted.host.generation(),
                &ComponentKey("screen.tabs".into()),
                index,
            )
            .unwrap();
        mounted.deliver();
        mounted
    }

    fn current(&self) -> ViewSpec {
        main_screen_spec(&self.screen.borrow())
    }

    fn refresh(&mut self) {
        let spec = self.current();
        self.host.update(spec, self.host.generation()).unwrap();
    }

    fn dispatch(&mut self, event: DriverEvent) {
        self.driver.inject(event);
        self.driver
            .pump(&mut |event, driver| self.shell.handle(event, driver));
    }

    fn deliver(&mut self) {
        for queued in self.host.drain_events_with_origin() {
            let (event, origin) = queued.into_parts();
            let ViewEvent::Intent {
                intent,
                command_id,
                expect_receipt,
            } = event
            else {
                continue;
            };
            let origin = origin.expect("mounted product intent");
            assert_eq!(origin.view(), synvelis_app::main_view_instance());
            assert!(origin.matches(&self.host));
            self.dispatch(DriverEvent::Windowed {
                window: self.main,
                event: WindowLifecycle::Action(Intent::new(
                    command_id.clone(),
                    "rvf.ui.command.v1",
                    json!({
                        "command_id": command_id,
                        "expect_receipt": expect_receipt,
                        "intent": intent,
                    }),
                )),
            });
            let receipt = self
                .driver
                .events_for(self.main)
                .iter()
                .rev()
                .find_map(|event| match event {
                    Event::Result { id, ok, error, .. } if id == &command_id => {
                        assert!(*ok, "{error:?}");
                        CommandReceipt::from_result(event)
                    }
                    _ => None,
                })
                .expect("real mounted service receipt");
            self.host.apply_receipt(&receipt);
        }
        self.refresh();
    }

    fn choose(&mut self, key: &str, id: &str) {
        let spec = self.current();
        let Some(ComponentSpec::Table(table)) = component(&spec.root, key) else {
            panic!("missing selectable Learn table {key}");
        };
        let selected = table
            .rows
            .iter()
            .position(|row| row[0] == Some(CellValue::Text(id.to_string())))
            .unwrap();
        self.host
            .select_row(self.host.generation(), &ComponentKey(key.into()), selected)
            .unwrap();
        self.deliver();
    }

    fn press(&mut self, name: &str) {
        self.host
            .invoke(self.host.generation(), &ComponentKey(name.into()))
            .unwrap();
        self.deliver();
    }

    fn begin(&mut self, source: ControllerSourceId, target: ParameterTargetId) {
        self.choose("controller.learn.sources", &source.to_tagged());
        self.choose("controller.learn.targets", &target.to_tagged());
        self.press("controller.learn.begin");
        let spec = self.current();
        assert!(label(&spec, "controller.learn.status").contains(&source.to_tagged()));
        assert!(label(&spec, "controller.learn.status").contains(&target.to_tagged()));
        assert!(component(&spec.root, "controller.learn.confirm").is_none());
    }

    fn instrument(&mut self, index: usize, source: ControllerSourceId) {
        let event = self.events[index].take().unwrap();
        if source == self.a {
            self.pa.push(event);
        } else {
            self.pb.push(event);
        }
        let _ = self.control.pump_prefetch();
        self.callback.process(BLOCK).unwrap();
        self.dispatch(DriverEvent::Tick);
        self.refresh();
    }

    fn map_revision(&self) -> u64 {
        label(&self.current(), "controller.map.status")
            .strip_prefix("Project revision ")
            .unwrap()
            .split_once(" — ")
            .unwrap()
            .0
            .parse()
            .unwrap()
    }

    fn map_rows(&self) -> Vec<Vec<String>> {
        rows(&self.current(), "controller.map.mappings")
    }
}

#[test]
fn mounted_learn_keeps_fixed_target_through_focus_and_explicit_replace_create_cancel() {
    let mut f = Mounted::new(DomainFixture::new(AutomationMode::Off));
    let original = f.map_rows();
    let revision = f.map_revision();
    f.begin(f.a, f.tb);
    assert_eq!(f.map_revision(), revision);
    f.instrument(0, f.a);
    let candidate = f.current();
    assert!(label(&candidate, "controller.learn.review").contains("MIDI1 Ch 3 CC 74"));
    assert!(label(&candidate, "controller.learn.conflict").contains(&f.ma.to_tagged()));
    assert!(component(&candidate.root, "controller.learn.confirm").is_none());
    assert_eq!(f.map_rows(), original);

    f.dispatch(DriverEvent::Windowed {
        window: f.sibling,
        event: WindowLifecycle::Focused(true),
    });
    f.refresh();
    assert!(label(&f.current(), "controller.learn.status").contains(&f.tb.to_tagged()));
    f.press("controller.learn.replace");
    assert_eq!(f.map_revision(), revision + 1);
    let replaced = f.map_rows();
    assert!(row_for(&replaced, &f.ma.to_tagged())[3].contains(&f.tb.to_tagged()));
    assert_eq!(
        row_for(&replaced, &f.mb.to_tagged()),
        row_for(&original, &f.mb.to_tagged())
    );
    f.press("project.undo");
    assert_eq!(f.map_rows(), original);

    let rev = f.map_revision();
    f.begin(f.b, f.ta);
    f.instrument(1, f.b);
    let candidate = f.current();
    assert!(label(&candidate, "controller.learn.review").contains("MIDI1 Ch 3 CC 75"));
    assert!(component(&candidate.root, "controller.learn.replace").is_none());
    assert_eq!(f.map_revision(), rev);
    f.press("controller.learn.confirm");
    assert_eq!(f.map_revision(), rev + 1);
    let created = f.map_rows();
    assert_eq!(created.len(), 3);
    let new = created
        .iter()
        .find(|row| row[2] == "MIDI1 Ch 3 CC 75")
        .unwrap();
    assert_eq!(new[1], f.b.to_tagged());
    assert!(new[3].contains(&f.ta.to_tagged()));

    let rev = f.map_revision();
    f.begin(f.a, f.ta);
    f.instrument(2, f.a);
    let cancel_candidate = f.current();
    assert!(label(&cancel_candidate, "controller.learn.review").contains("MIDI1 Ch 3 CC 76"));
    assert!(
        component(&cancel_candidate.root, "controller.learn.confirm").is_some(),
        "expected fresh cancel candidate; App: {}; screen: {}; notice: {}; slots: {:?}; pending raw A/B: {}/{}",
        label(&cancel_candidate, "controller.map.learn"),
        label(&cancel_candidate, "controller.learn.status"),
        label(&cancel_candidate, "controller.learn.notice"),
        rows(&cancel_candidate, "controller.map.sources"),
        f.pa.pending_len(),
        f.pb.pending_len(),
    );
    f.press("controller.learn.cancel");
    assert_eq!(f.map_rows(), created);
    assert_eq!(f.map_revision(), rev);

    f.begin(f.a, f.ta);
    f.dispatch(DriverEvent::Windowed {
        window: f.main,
        event: WindowLifecycle::Destroyed,
    });
    let closed = f.current();
    assert!(label(&closed, "controller.map.learn").contains("Cancelled"));
    assert!(component(&closed.root, "controller.learn.confirm").is_none());
    assert!(component(&closed.root, "controller.learn.begin").is_none());
    assert!(component(&closed.root, "controller.learn.replace").is_none());
    assert_eq!(
        rows(&closed, "controller.learn.sources"),
        [] as [Vec<String>; 0]
    );
    assert_eq!(
        rows(&closed, "controller.learn.targets"),
        [] as [Vec<String>; 0]
    );
    assert_eq!(f.map_rows(), created);
    assert_eq!(f.map_revision(), rev);
}

//! Real production `ViewHost` + `NativeShell` + `ProjectSession`, with a controlled
//! typed Y' fixtures and a detached native Matroska worker. No physical display or audio.

use std::{cell::RefCell, rc::Rc, time::Duration};

use ruviform_ui::{
    DriverEvent, WindowDriver, WindowId, WindowLifecycle,
    ipc::{Event, Intent},
    view::{ComponentKey, ViewEvent, ViewHost},
};
use ruviform_ui_test::FakeDriver;
use serde_json::{Value, json};
use synvelis_app::{
    MainScreenState, NativeShell, main_screen_spec, main_view_id, main_view_targets,
    mount_main_view,
};

#[path = "common/picture_cut_review.rs"]
mod picture_cut_review;
use picture_cut_review::{Commits, fixture};

const TABLE: &str = "picture.cut_candidates";
const ADOPT: &str = "picture.cut_candidates.adopt";
const NEXT: &str = "picture.cut_candidates.next";

struct Mounted {
    shell: NativeShell,
    driver: FakeDriver,
    screen: Rc<RefCell<MainScreenState>>,
    host: ViewHost,
    window: WindowId,
    commits: Commits,
}

fn ready_window(shell: &mut NativeShell, driver: &mut FakeDriver, window: WindowId) {
    // FakeDriver emits Created itself. Ready must go through the driver
    // pump, which marks the channel ready before forwarding to the shell.
    driver.inject(DriverEvent::Windowed {
        window,
        event: WindowLifecycle::Ready,
    });
    assert!(
        driver
            .pump(&mut |event, driver| shell.handle(event, driver))
            .is_empty()
    );
    assert!(driver.ready(window));
    assert!(shell.is_ready(window));
}

impl Mounted {
    fn new() -> Self {
        Self::with_candidates(2)
    }

    fn with_candidates(candidates: u16) -> Self {
        let (app, commits) = fixture("fake", candidates);
        Self::from_app(app, commits)
    }

    fn from_app(app: synvelis_app::SynvelisApp, commits: Commits) -> Self {
        let screen = app.main_screen_cell();
        let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
        let mut driver = FakeDriver::new();
        let window = shell.open_main(&mut driver).unwrap();
        ready_window(&mut shell, &mut driver, window);
        shell
            .attach_view(&mut driver, window, &main_view_id(), &main_view_targets())
            .unwrap();
        let host = mount_main_view(&shell.attach_epoch_allocator(), &screen.borrow()).unwrap();
        Self {
            shell,
            driver,
            screen,
            host,
            window,
            commits,
        }
    }

    fn refresh(&mut self) {
        self.host
            .update(
                main_screen_spec(&self.screen.borrow()),
                self.host.generation(),
            )
            .unwrap();
    }

    fn start_native_and_wait(&mut self) {
        let analyze = self.invoke("picture.cut_candidates.analyze");
        assert_eq!(
            self.send(self.window, analyze, true).unwrap()["analyzing"],
            true
        );
        for _ in 0..500 {
            self.refresh();
            if self.host.observe(&ComponentKey::from(TABLE)).is_some() {
                break;
            }
            self.driver.inject(DriverEvent::Tick);
            let shell = &mut self.shell;
            assert!(
                self.driver
                    .pump(&mut |event, driver| shell.handle(event, driver))
                    .is_empty()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        self.refresh();
        assert!(self.host.observe(&ComponentKey::from(TABLE)).is_some());
    }

    fn take_intent(&mut self) -> Intent {
        let mut emitted = self.host.drain_events().into_iter().filter_map(|event| match event {
            ViewEvent::Intent { intent, command_id, expect_receipt } => {
                assert!(expect_receipt);
                Some(Intent::new(command_id.clone(), "rvf.ui.command.v1", json!({
                    "command_id": command_id, "expect_receipt": expect_receipt, "intent": intent,
                })))
            }
            _ => None,
        });
        let intent = emitted.next().expect("actual ViewHost command");
        assert!(emitted.next().is_none());
        intent
    }

    fn select(&mut self, row: usize) -> Intent {
        self.host
            .select_row(self.host.generation(), &ComponentKey::from(TABLE), row)
            .unwrap();
        self.take_intent()
    }

    fn adopt(&mut self) -> Intent {
        self.invoke(ADOPT)
    }

    fn invoke(&mut self, component: &str) -> Intent {
        self.host
            .invoke(self.host.generation(), &ComponentKey::from(component))
            .unwrap();
        self.take_intent()
    }

    fn send(&mut self, window: WindowId, intent: Intent, ok: bool) -> Option<Value> {
        let id = intent.id.clone();
        let before = self.driver.events_for(window).len();
        self.driver.inject(DriverEvent::Windowed {
            window,
            event: WindowLifecycle::Action(intent),
        });
        let shell = &mut self.shell;
        assert!(
            self.driver
                .pump(&mut |event, driver| shell.handle(event, driver))
                .is_empty()
        );
        let results = self.driver.events_for(window);
        let mut found = results[before..].iter().filter_map(|event| match event {
            Event::Result {
                id: reply,
                ok,
                data,
                ..
            } if *reply == id => Some((*ok, data.clone())),
            _ => None,
        });
        let (observed, data) = found.next().expect("actual service result");
        assert_eq!(observed, ok, "{id}");
        assert!(found.next().is_none(), "one result per command");
        data
    }
}

#[test]
fn mounted_typed_review_only_commits_the_explicit_choice_and_undo() {
    let mut mounted = Mounted::new();
    let window = mounted.window;
    let screen = serde_json::to_string(&main_screen_spec(&mounted.screen.borrow())).unwrap();
    assert!(screen.contains("6 @ 1/25 s") && screen.contains("7 @ 1/25 s"));
    assert!(mounted.host.observe(&ComponentKey::from(ADOPT)).is_none());
    assert!(mounted.commits.borrow().is_empty());

    let select = mounted.select(1);
    assert_eq!(mounted.send(window, select, true).unwrap()["selected"], 1);
    assert!(mounted.commits.borrow().is_empty());
    mounted.refresh();
    let adopt = mounted.adopt();
    assert_eq!(mounted.send(window, adopt, true).unwrap()["adopted"], 1);
    assert_eq!(mounted.commits.borrow().as_slice().len(), 1);
    assert_eq!(mounted.commits.borrow()[0].1, [4240]);
    mounted.refresh();
    assert!(mounted.host.observe(&ComponentKey::from(TABLE)).is_none());

    mounted.send(
        window,
        Intent::new("picture-undo", "syn.project.undo", json!({})),
        true,
    );
    let commits = mounted.commits.borrow();
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[1].1, [] as [i64; 0]);
}

#[test]
fn old_adopt_from_changed_selection_or_other_window_cannot_commit() {
    let mut mounted = Mounted::new();
    let window = mounted.window;
    let select = mounted.select(0);
    mounted.send(window, select, true);
    mounted.refresh();
    let old_adopt = mounted.adopt();

    let select = mounted.select(1);
    mounted.send(window, select, true);
    mounted.refresh();
    let live_adopt = mounted.adopt();
    mounted.send(window, old_adopt, false);

    let sibling = mounted
        .driver
        .create_window(&ruviform_ui::WindowSpec::default())
        .unwrap();
    ready_window(&mut mounted.shell, &mut mounted.driver, sibling);
    let owner_events = mounted.driver.events_for(window).len();
    assert!(mounted.send(sibling, live_adopt.clone(), false).is_none());
    assert_eq!(mounted.driver.events_for(window).len(), owner_events);
    mounted.send(
        window,
        Intent::new("raw-cut", "syn.picture.cuts.action", json!({})),
        false,
    );
    assert!(mounted.commits.borrow().is_empty());

    mounted.send(window, live_adopt.clone(), true);
    mounted.send(window, live_adopt, false);
    assert_eq!(mounted.commits.borrow().len(), 1);
    assert_eq!(mounted.commits.borrow()[0].1, [4240]);
}

#[test]
fn old_page_row_cannot_be_reinterpreted_as_new_page_candidate() {
    let mut mounted = Mounted::with_candidates(261);
    let window = mounted.window;
    let delayed_row_zero = mounted.select(0);
    let next = mounted.invoke(NEXT);
    assert_eq!(mounted.send(window, next, true).unwrap()["offset"], 256);
    mounted.refresh();

    mounted.send(window, delayed_row_zero, false);
    assert!(mounted.host.observe(&ComponentKey::from(ADOPT)).is_none());
    assert!(mounted.commits.borrow().is_empty());

    let select = mounted.select(0);
    mounted.send(window, select, true);
    mounted.refresh();
    let adopt = mounted.adopt();
    mounted.send(window, adopt, true);
    assert_eq!(mounted.commits.borrow().len(), 1);
    assert_eq!(mounted.commits.borrow()[0].1, [493_840]);
}

#[test]
fn native_worker_projects_real_pts_and_adopts_only_the_explicit_cue() {
    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-app-native-cut-{}", std::process::id()));
    let (app, commits) = picture_cut_review::native_bundle("fake", &root);
    // The mounted user command, not a direct decoder/test call, starts the
    // worker. No asset path, source identity, Cue or result crosses the wire.
    let mut mounted = Mounted::from_app(app, commits);
    let window = mounted.window;
    assert!(mounted.host.observe(&ComponentKey::from(TABLE)).is_none());
    mounted.start_native_and_wait();
    let screen = serde_json::to_string(&main_screen_spec(&mounted.screen.borrow())).unwrap();
    assert!(screen.contains("200000000 @ 1/1000000000 s"));
    assert!(screen.contains("240000000 @ 1/1000000000 s"));
    assert!(screen.contains("840/1020"));
    assert!(mounted.host.observe(&ComponentKey::from(ADOPT)).is_none());
    assert!(mounted.commits.borrow().is_empty());

    let select = mounted.select(0);
    assert_eq!(mounted.send(window, select, true).unwrap()["selected"], 0);
    assert!(mounted.commits.borrow().is_empty());
    mounted.refresh();
    let adopt = mounted.adopt();
    assert_eq!(mounted.send(window, adopt, true).unwrap()["adopted"], 1);
    assert_eq!(mounted.commits.borrow().len(), 1);
    assert_eq!(mounted.commits.borrow()[0].1, [2320]);
    mounted.refresh();
    assert!(mounted.host.observe(&ComponentKey::from(TABLE)).is_none());
    mounted.send(
        window,
        Intent::new("native-picture-undo", "syn.project.undo", json!({})),
        true,
    );
    let commits = mounted.commits.borrow();
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[1].1, [] as [i64; 0]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn reattaching_arrangement_retires_native_evidence_even_for_the_same_project() {
    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-app-native-cut-reattach-{}", std::process::id()));
    let (app, commits) = picture_cut_review::native_bundle("fake", &root);
    let mut mounted = Mounted::from_app(app, commits);
    let window = mounted.window;
    mounted.start_native_and_wait();
    let select = mounted.select(0);
    mounted.send(window, select, true);
    mounted.refresh();
    let delayed = mounted.adopt();
    mounted.send(
        window,
        Intent::new(
            "retire-cut-owner",
            "syn.view.detach",
            json!({ "view_id": main_view_id() }),
        ),
        true,
    );
    mounted
        .shell
        .attach_view(
            &mut mounted.driver,
            window,
            &main_view_id(),
            &main_view_targets(),
        )
        .unwrap();
    mounted.refresh();
    assert!(mounted.host.observe(&ComponentKey::from(TABLE)).is_none());
    assert!(mounted.host.observe(&ComponentKey::from(ADOPT)).is_none());
    assert!(
        mounted
            .host
            .observe(&ComponentKey::from("picture.cut_candidates.analyze"))
            .is_some()
    );
    mounted.send(window, delayed, false);
    assert!(mounted.commits.borrow().is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

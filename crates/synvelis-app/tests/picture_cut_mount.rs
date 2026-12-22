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
use picture_cut_review::{Commits, app_for_controller, controller_for_asset, fixture};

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

// Same wire fixture as Workspace's native cut review. This is real mixed
// PCM + two I420 tracks, and stream ordinal 1 resolves to TrackNumber 7.
const NATIVE_MKV: &[u8] = &[
    0x1a, 0x45, 0xdf, 0xa3, 0xa3, 0x42, 0x82, 0x88, 0x6d, 0x61, 0x74, 0x72, 0x6f, 0x73, 0x6b, 0x61,
    0x42, 0x87, 0x81, 0x04, 0x42, 0x85, 0x81, 0x02, 0x42, 0x86, 0x81, 0x01, 0x42, 0xf7, 0x81, 0x01,
    0x42, 0xf2, 0x81, 0x04, 0x42, 0xf3, 0x81, 0x08, 0x18, 0x53, 0x80, 0x67, 0x40, 0xe7, 0x15, 0x49,
    0xa9, 0x66, 0x9b, 0x4d, 0x80, 0x87, 0x66, 0x69, 0x78, 0x74, 0x75, 0x72, 0x65, 0x57, 0x41, 0x87,
    0x66, 0x69, 0x78, 0x74, 0x75, 0x72, 0x65, 0x2a, 0xd7, 0xb1, 0x83, 0x0f, 0x42, 0x40, 0x16, 0x54,
    0xae, 0x6b, 0x40, 0x95, 0xae, 0xc8, 0xd7, 0x81, 0x02, 0x73, 0xc5, 0x81, 0x66, 0x83, 0x81, 0x01,
    0x86, 0x8e, 0x56, 0x5f, 0x55, 0x4e, 0x43, 0x4f, 0x4d, 0x50, 0x52, 0x45, 0x53, 0x53, 0x45, 0x44,
    0x23, 0xe3, 0x83, 0x84, 0x02, 0x62, 0x5a, 0x00, 0xe0, 0xa4, 0xb0, 0x81, 0x02, 0xba, 0x81, 0x02,
    0x2e, 0xb5, 0x24, 0x84, 0x49, 0x34, 0x32, 0x30, 0x55, 0xb0, 0x90, 0x55, 0xb1, 0x81, 0x01, 0x55,
    0xba, 0x81, 0x01, 0x55, 0xb9, 0x81, 0x02, 0x55, 0xbb, 0x81, 0x01, 0x9a, 0x81, 0x02, 0xae, 0xc9,
    0xd7, 0x81, 0x07, 0x73, 0xc5, 0x82, 0x03, 0x85, 0x83, 0x81, 0x01, 0x86, 0x8e, 0x56, 0x5f, 0x55,
    0x4e, 0x43, 0x4f, 0x4d, 0x50, 0x52, 0x45, 0x53, 0x53, 0x45, 0x44, 0x23, 0xe3, 0x83, 0x84, 0x02,
    0x62, 0x5a, 0x00, 0xe0, 0xa4, 0xb0, 0x81, 0x02, 0xba, 0x81, 0x02, 0x2e, 0xb5, 0x24, 0x84, 0x49,
    0x34, 0x32, 0x30, 0x55, 0xb0, 0x90, 0x55, 0xb1, 0x81, 0x01, 0x55, 0xba, 0x81, 0x01, 0x55, 0xb9,
    0x81, 0x02, 0x55, 0xbb, 0x81, 0x01, 0x9a, 0x81, 0x02, 0x1f, 0x43, 0xb6, 0x75, 0xa7, 0xe7, 0x81,
    0xc8, 0xa3, 0x8a, 0x82, 0x00, 0x00, 0x80, 0x63, 0x62, 0x61, 0x60, 0x80, 0x80, 0xa3, 0x8a, 0x87,
    0x00, 0x00, 0x80, 0x14, 0x14, 0xe6, 0xe6, 0x80, 0x80, 0xa3, 0x8a, 0x87, 0x00, 0x28, 0x80, 0xe6,
    0xe6, 0x14, 0x14, 0x80, 0x80,
];

fn mixed_native_mkv() -> Vec<u8> {
    // Add real mono 48kHz PCM audio as TrackNumber 1 before both video
    // tracks and one interleaved PCM block. The Project ordinal is still
    // video-only and must select TrackNumber 7 (not ordinal + 1).
    let mut bytes = NATIVE_MKV.to_vec();
    let audio = [
        0xae, 0xa8, 0xd7, 0x81, 0x01, 0x73, 0xc5, 0x81, 0x01, 0x83, 0x81, 0x02, 0x86, 0x8d, b'A',
        b'_', b'P', b'C', b'M', b'/', b'I', b'N', b'T', b'/', b'L', b'I', b'T', 0xe1, 0x8d, 0xb5,
        0x84, 0x47, 0x3b, 0x80, 0x00, 0x9f, 0x81, 0x01, 0x62, 0x64, 0x81, 0x10,
    ];
    let block = [0xa3, 0x86, 0x81, 0x00, 0x00, 0x80, 0x00, 0x00];
    let tracks = bytes
        .windows(6)
        .position(|b| b == [0x16, 0x54, 0xae, 0x6b, 0x40, 0x95])
        .unwrap();
    bytes[tracks + 5] += u8::try_from(audio.len()).unwrap();
    bytes.splice(tracks + 6..tracks + 6, audio);
    let cluster = bytes
        .windows(8)
        .position(|b| b == [0x1f, 0x43, 0xb6, 0x75, 0xa7, 0xe7, 0x81, 0xc8])
        .unwrap();
    bytes[cluster + 4] += u8::try_from(block.len()).unwrap();
    bytes.splice(cluster + 8..cluster + 8, block);
    let segment = bytes
        .windows(6)
        .position(|b| b == [0x18, 0x53, 0x80, 0x67, 0x40, 0xe7])
        .unwrap();
    let encoded_size = 0x40e7_u16 + u16::try_from(audio.len() + block.len()).unwrap();
    bytes[segment + 4..segment + 6].copy_from_slice(&encoded_size.to_be_bytes());
    bytes
}

#[test]
fn native_worker_projects_real_pts_and_adopts_only_the_explicit_cue() {
    use synvelis_project::{SourceId, snapshot::ContentDigest};
    use synvelis_workspace::picture_cuts::CutThreshold;

    let root = synvelis_test_support::test_tmp_dir()
        .join(format!("sv-app-native-cut-{}", std::process::id()));
    let bytes = mixed_native_mkv();
    let digest = ContentDigest::sha256(&bytes);
    let digest_string = digest.to_string();
    let parent = root.join("blobs/sha256");
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::write(
        parent.join(digest_string.strip_prefix("sha256:").unwrap()),
        bytes,
    )
    .unwrap();
    let controller = controller_for_asset(digest, 1, 2);
    let (mut app, commits) = app_for_controller("fake", controller);
    app.start_native_picture_cut_review(
        root.clone(),
        SourceId::new(3),
        7,
        48000,
        CutThreshold::default(),
        0..10_000,
    )
    .unwrap();
    // Seal the app and attach its production surface *without* ever opening
    // the blob or installing a typed result on this test's owner thread.
    let mut mounted = Mounted::from_app(app, commits);
    for _ in 0..500 {
        mounted.refresh();
        if mounted.host.observe(&ComponentKey::from(TABLE)).is_some() {
            break;
        }
        mounted.driver.inject(DriverEvent::Tick);
        let shell = &mut mounted.shell;
        assert!(
            mounted
                .driver
                .pump(&mut |event, driver| shell.handle(event, driver))
                .is_empty()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    mounted.refresh();
    assert!(mounted.host.observe(&ComponentKey::from(TABLE)).is_some());
    let screen = serde_json::to_string(&main_screen_spec(&mounted.screen.borrow())).unwrap();
    assert!(screen.contains("200000000 @ 1/1000000000 s"));
    assert!(screen.contains("240000000 @ 1/1000000000 s"));
    assert!(screen.contains("840/1020"));
    assert!(mounted.host.observe(&ComponentKey::from(ADOPT)).is_none());
    assert!(mounted.commits.borrow().is_empty());

    let window = mounted.window;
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

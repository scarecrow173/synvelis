//! Real production `ViewHost` + `NativeShell` + `ProjectSession`, with a controlled
//! typed Y' fixture. This does not exercise a decoder, physical display or audio.

use std::{cell::RefCell, rc::Rc, time::Duration};

use ruviform_media_core::{MediaTime, TimeBase};
use ruviform_ui::{
    BackendReport, DriverEvent, WindowDriver, WindowId, WindowLifecycle,
    ipc::{Event, Intent},
    view::{ComponentKey, ViewEvent, ViewHost},
};
use ruviform_ui_test::FakeDriver;
use ruviform_video_core::{
    ColorInfo, ColorPrimaries, ColorRange, MatrixCoefficients, PixelFormat,
    TransferCharacteristics, VideoFrame,
};
use serde_json::{Value, json};
use synvelis_app::{
    MainScreenState, NativeShell, SynvelisApp, main_screen_spec, main_view_id, main_view_targets,
    mount_main_view,
};
use synvelis_project::{
    Asset, AssetId, CounterIdGenerator, Project, ProjectController, ProjectId, ProjectRevision,
    Source, SourceId, SourceState,
    cue::CueAnchor,
    picture::{PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview},
    snapshot::ContentDigest,
};
use synvelis_workspace::{
    ProjectSession,
    picture_cuts::{CutReview, CutThreshold},
    session::EnginePort,
};

const TABLE: &str = "picture.cut_candidates";
const ADOPT: &str = "picture.cut_candidates.adopt";
const NEXT: &str = "picture.cut_candidates.next";
type Commits = Rc<RefCell<Vec<(ProjectRevision, Vec<i64>)>>>;

struct ObserveCommits(Commits);

impl EnginePort for ObserveCommits {
    fn on_project_revision(&mut self, p: &Project, revision: ProjectRevision) {
        let samples = p
            .cues
            .values()
            .map(|cue| match cue.anchor {
                CueAnchor::Absolute { frame, rate: 48000 } => frame,
                _ => panic!("expected exact project sample Cue"),
            })
            .collect();
        self.0.borrow_mut().push((revision, samples));
    }

    fn graph_builds(&self) -> u64 {
        self.0.borrow().len().try_into().unwrap()
    }

    fn last_built_revision(&self) -> ProjectRevision {
        self.0
            .borrow()
            .last()
            .map_or(ProjectRevision(0), |(revision, _)| *revision)
    }
}

fn frame(pts: i64, y: [u8; 4]) -> VideoFrame {
    let mut f = VideoFrame::new_owned(
        PixelFormat::Yuv420p,
        2,
        2,
        MediaTime::new(pts, TimeBase::new(1, 25).unwrap()),
    )
    .unwrap();
    f.set_color(ColorInfo {
        primaries: ColorPrimaries::Bt709,
        transfer: TransferCharacteristics::Bt709,
        matrix: MatrixCoefficients::Bt709,
        range: ColorRange::Full,
        hdr: None,
    });
    f.plane_mut(0).unwrap().data_mut().copy_from_slice(&y);
    f
}

fn fixture(backend: &'static str, candidates: u16) -> (SynvelisApp, Commits) {
    let duration = (i64::from(candidates) + 1).max(8);
    let digest = ContentDigest::sha256(b"controlled 2x2 planar cut-review fixture");
    let asset = AssetId::new(2);
    let source = SourceId::new(3);
    let mut p = Project::new(ProjectId::new(1), "picture review mount");
    p.assets.insert(
        asset,
        Asset {
            id: asset,
            digest: digest.to_string(),
        },
    );
    p.sources.insert(
        source,
        Source {
            id: source,
            asset_id: asset,
            content_digest: digest.to_string(),
            state: SourceState::Verified,
        },
    );
    let mut c = ProjectController::new(p, Box::new(CounterIdGenerator::new(50)));
    let clock = PictureClock { num: 1, den: 25 };
    PictureReview::prepare(
        &c,
        Some(PictureEditV1 {
            sequence_clock: clock,
            origin: PictureOrigin::Sample {
                frame: 400,
                rate: 48000,
            },
            items: vec![PictureItem::Clip(PictureRef {
                asset_id: asset,
                asset_digest: digest,
                stream_id: 0,
                source_time_base: clock,
                source_in: 5,
                duration,
                source_end: 5 + duration + 17,
                vfr: None,
            })],
        }),
    )
    .unwrap()
    .accept(&mut c)
    .unwrap();
    let epoch = 7;
    let mut review = CutReview::begin(&c, source, epoch, 48000, CutThreshold::default()).unwrap();
    for i in 0..=candidates {
        let y = if i % 2 == 0 {
            [20, 20, 230, 230]
        } else {
            [230, 230, 20, 20]
        };
        review
            .push(digest, epoch, Some(frame(5 + i64::from(i), y)))
            .unwrap();
    }
    let commits = Rc::default();
    let mut app = SynvelisApp::new(BackendReport::available(backend, "picture-cuts".to_owned()));
    *app.workspace_mut().session_mut() =
        ProjectSession::with_engine(c, Box::new(ObserveCommits(Rc::clone(&commits))));
    app.install_picture_cut_review(review, epoch, 0..1_000_000)
        .unwrap();
    (app, commits)
}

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

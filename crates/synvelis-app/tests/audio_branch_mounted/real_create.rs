//! Actual native local alternative creation and explicit candidate mute.

use super::super::fixture::{assert_authoring_inventory, assert_foreign_muted_pcm};
use super::*;
use std::sync::atomic::AtomicU8;

const CREATE: &str = "audio-branches.create";
const MUTE: &str = "audio-branches.edit-muted";
const AUDIBLE: &str = "audio-branches.edit-audible";

#[derive(Clone, Debug)]
struct AuthorObservation {
    base: Observation,
    buttons: BTreeMap<String, String>,
    checkpoint: u8,
}

type AuthorObserved = Arc<Mutex<Option<AuthorObservation>>>;

impl AuthorObservation {
    fn read(state: &MainScreenState, engine: &SessionRoutingEngine, checkpoint: u8) -> Self {
        let buttons = match state.audio_branches.as_deref() {
            Some(ruviform_ui::view::ComponentSpec::Panel(panel)) => panel
                .children
                .iter()
                .filter_map(|child| {
                    if let ruviform_ui::view::ComponentSpec::Button(button) = child {
                        Some((button.key.0.clone(), button.target.clone()))
                    } else {
                        None
                    }
                })
                .collect(),
            _ => BTreeMap::new(),
        };
        Self {
            base: Observation::read(state, engine, "unused", false),
            buttons,
            checkpoint,
        }
    }
}

fn setup_author(
    driver: &mut GpuiDriver,
    latest: AuthorObserved,
    receipts: Receipts,
    request: Arc<AtomicU8>,
    tx: &mpsc::Sender<Startup>,
) -> Result<NativeHandler, UiError> {
    let Fixture {
        app,
        _root: root,
        bundle,
        clip,
        foreign_clip,
        adopted,
        candidate,
        engine,
        initial_revision,
        project,
        ..
    } = fixture("audio-branch-native-author");
    let set = *project.variant_sets.keys().next().unwrap();
    assert_eq!(project.variant_sets.len(), 1);
    let expected_info = app.project_info();
    let disk = inventory(&bundle);
    let screen = app.main_screen_cell();
    let mut applied = screen.borrow().clone();
    let host = mount_main_view(&app.attach_epoch_allocator(), &applied)
        .expect("actual product main mount");
    let window = driver.create_mounted_window(
        &WindowSpec {
            title: "Synvelis AudioClip alternative authoring".into(),
            logical_size: LogicalSize::new(1000, 660),
            position: Some(LogicalPosition::new(16, 16)),
            ..WindowSpec::default()
        },
        host,
    )?;
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();

    tx.send(Startup {
        window,
        clip,
        foreign_clip,
        set,
        adopted,
        candidate,
        revision: initial_revision,
        expected_info,
        bundle,
        disk,
    })
    .unwrap();
    let mut attached = false;
    let mut checkpoint = 0;
    Ok(Box::new(move |event, driver| {
        let _ = &root;
        let ready = matches!(&event, DriverEvent::Windowed {
            window: current, event: WindowLifecycle::Ready,
        } if *current == window);
        let tick = matches!(&event, DriverEvent::Tick);
        let mut driver = ObservingDriver {
            actual: driver,
            receipts: &receipts,
        };
        shell.handle(event, &mut driver);
        if ready && !attached {
            shell
                .attach_view(&mut driver, window, &main_view_id(), &main_view_targets())
                .unwrap();
            attached = true;
            read_project_info(&mut shell, &mut driver, window, "native-author-before");
        }
        if !attached {
            return;
        }
        if tick {
            let next = request.swap(0, Ordering::AcqRel);
            if next != 0 {
                match next {
                    1 => assert_pcm(&engine),
                    2 => assert_foreign_muted_pcm(&engine),
                    _ => panic!("unexpected test checkpoint {next}"),
                }
                read_project_info(
                    &mut shell,
                    &mut driver,
                    window,
                    &format!("native-author-check-{next}"),
                );
                checkpoint = next;
            }
        }
        let state = screen.borrow().clone();
        if state != applied {
            driver
                .update_mounted_window(window, main_screen_spec(&state))
                .unwrap();
            applied = state.clone();
        }
        *latest.lock().unwrap() = Some(AuthorObservation::read(&state, &engine, checkpoint));
    }))
}

struct AuthorCase<'a> {
    start: &'a Startup,
    latest: &'a AuthorObserved,
    receipts: &'a Receipts,
    request: &'a AtomicU8,
}

impl AuthorCase<'_> {
    fn wait(
        &self,
        gui: &mut RealOsGuiTest,
        check: impl Fn(&AuthorObservation) -> bool,
    ) -> AuthorObservation {
        assert!(
            settle_until(
                gui,
                |_| self.latest.lock().unwrap().as_ref().is_some_and(&check),
                120
            )
            .unwrap(),
            "actual authoring projection did not advance: {:?}",
            *self.latest.lock().unwrap()
        );
        self.latest
            .lock()
            .unwrap()
            .clone()
            .expect("actual mounted authoring")
    }

    fn perform(&self, gui: &mut RealOsGuiTest, key: &str) -> Value {
        let observed = self.wait(gui, |obs| obs.buttons.contains_key(key));
        invoke(gui, self.start, self.receipts, key, &observed.buttons[key])
    }

    fn checkpoint(&self, gui: &mut RealOsGuiTest, next: u8, rev: u64) -> AuthorObservation {
        self.request.store(next, Ordering::Release);
        let observation = self.wait(gui, |obs| obs.checkpoint == next);
        let info = receipt(
            gui,
            self.receipts,
            self.start.window,
            &format!("native-author-check-{next}"),
        );
        let mut expected = self.start.expected_info.clone();
        expected["revision"] = json!(rev);
        assert_eq!(info, expected);
        observation
    }

    fn create(
        &self,
        gui: &mut RealOsGuiTest,
        fork: bool,
        expected: u64,
    ) -> (VariantSetId, BranchPin, BranchPin) {
        let value = self.perform(gui, CREATE);
        assert_eq!(value["created"], fork);
        assert_eq!(value["revision"], json!(expected));
        assert_eq!(value["undo_steps"], 1);
        let set = serde_json::from_value(value["set"].clone()).unwrap();
        let parent = serde_json::from_value(value["adopted"].clone()).unwrap();
        let new = serde_json::from_value(value["candidate"].clone()).unwrap();
        let obs = self.wait(gui, |obs| obs.buttons.contains_key(CREATE));
        assert!(obs.base.pinned.is_none() && obs.base.compare_target.is_none());
        (set, parent, new)
    }

    fn pin(&self, gui: &mut RealOsGuiTest, fixed: &BranchPin) {
        let value = self.perform(
            gui,
            &format!("audio-branches.pin.{}", fixed.branch.to_tagged()),
        );
        assert_eq!(value["pinned"], json!(fixed));
        let expected = format!(
            "Pinned: {} rev {}",
            fixed.branch.to_tagged(),
            fixed.revision.raw()
        );
        self.wait(gui, |obs| {
            obs.base.pinned.as_deref() == Some(expected.as_str())
        });
    }

    fn edit(
        &self,
        gui: &mut RealOsGuiTest,
        fixed: &BranchPin,
        muted: bool,
        expected: u64,
    ) -> BranchPin {
        self.pin(gui, fixed);
        let value = self.perform(gui, if muted { MUTE } else { AUDIBLE });
        assert_eq!(value["edited"], true);
        assert_eq!(value["muted"], muted);
        assert_eq!(value["revision"], json!(expected));
        assert_eq!(value["undo_steps"], 1);
        let next: BranchPin = serde_json::from_value(value["candidate"].clone()).unwrap();
        assert_eq!(next.branch, fixed.branch);
        assert_eq!(next.revision.raw(), fixed.revision.raw() + 1);
        let observed = self.wait(gui, |obs| obs.buttons.contains_key(CREATE));
        assert!(
            observed.base.pinned.is_none()
                && observed.base.result.is_none()
                && observed.base.compare_target.is_none()
        );
        next
    }
}

fn actual_author(gui: &mut RealOsGuiTest, case: &AuthorCase<'_>) -> Option<usize> {
    let start = case.start;
    if !preflight(gui, start.window) {
        return None;
    }
    let initial = case.wait(gui, |_| true);
    assert_eq!(initial.base.rows, 2);
    assert_eq!(
        receipt(gui, case.receipts, start.window, "native-author-before"),
        start.expected_info
    );
    select(gui, start, case.receipts, 1, 2);
    let selected = format!("Clip: {}", start.foreign_clip.to_tagged());
    case.wait(gui, |obs| {
        obs.base.selection.as_deref() == Some(selected.as_str()) && obs.buttons.contains_key(CREATE)
    });
    let rev = start.revision.0;
    let (set, adopted, first) = case.create(gui, true, rev + 1);
    assert_ne!(set, start.set);
    let (same, parent, second) = case.create(gui, false, rev + 2);
    assert_eq!(same, set);
    assert_eq!(parent, adopted);
    assert_ne!(first.branch, second.branch);
    let muted = case.edit(gui, &second, true, rev + 3);
    let audible = case.edit(gui, &muted, false, rev + 4);
    let edited = case.edit(gui, &audible, true, rev + 5);
    let checked = case.checkpoint(gui, 1, rev + 5);
    checked.base.assert_same_live_engine(&initial.base);
    let metadata = assert_authoring_inventory(&start.bundle, &start.disk);
    case.pin(gui, &edited);
    let before = capture(gui, start.window).expect("actual before comparison");
    let compared = case.perform(gui, "audio-branches.compare");
    assert_eq!(compared["left"], json!(adopted));
    assert_eq!(compared["right"], json!(edited));
    let shown = case.wait(gui, |obs| obs.base.first_change.is_some());
    assert_first_change(&shown.base);
    let pixels = changed_pixels(gui, start.window, &before);
    assert_eq!(inventory(&start.bundle), metadata);
    case.perform(gui, "audio-branches.preview");
    assert_eq!(inventory(&start.bundle), metadata);
    let confirmed = case.perform(gui, "audio-branches.confirm");
    assert_eq!(confirmed["adopted"], true);
    let result: synvelis_project::variant::AdoptReceipt =
        serde_json::from_value(confirmed["receipt"].clone()).unwrap();
    assert_eq!(result.branch, edited.branch);
    assert_eq!(result.variant_set, set);
    assert_eq!(result.before_revision.0, rev + 5);
    assert_eq!(result.after_revision.0, rev + 6);
    assert_eq!(result.project.undo_steps, 1);
    let project_id = synvelis_project::ProjectId::from_tagged(
        start.expected_info["project_id"].as_str().unwrap(),
    )
    .unwrap();
    let _ = super::super::fixture::assert_committed_inventory(
        &start.bundle,
        &metadata,
        &result,
        project_id,
    );
    let checked = case.checkpoint(gui, 2, rev + 6);
    assert_eq!(checked.base.map.project_revision.0, rev + 6);
    assert_eq!(checked.base.built_revision.0, rev + 6);
    Some(pixels)
}

#[test]
#[ignore = "requires an actual Windows interactive desktop and pointer/pixel capture"]
fn real_windows_audio_create_add_edit_candidate_and_explicit_confirm() {
    let latest: AuthorObserved = Arc::new(Mutex::new(None));
    let receipts: Receipts = Arc::new(Mutex::new(Vec::new()));
    let request = Arc::new(AtomicU8::new(0));
    let setup_latest = Arc::clone(&latest);
    let setup_receipts = Arc::clone(&receipts);
    let setup_request = Arc::clone(&request);
    let (tx, rx) = mpsc::channel();
    let mut ran = false;
    let result = RealOsGuiTest::run_with_app(
        RealWindowOptions::default(),
        move |driver| setup_author(driver, setup_latest, setup_receipts, setup_request, &tx),
        |gui, windows| {
            ran = true;
            let start = rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(windows, &[start.window]);
            actual_author(
                gui,
                &AuthorCase {
                    start: &start,
                    latest: &latest,
                    receipts: &receipts,
                    request: &request,
                },
            )
        },
    );
    match result {
        Ok(Some(pixels)) => println!(
            "AUDIO_BRANCH_AUTHOR_REAL verdict=PASS: owned Win32 pointer Fork/Add/Pin/mute/unmute/Repin/Compare/Preview/Confirm; exact receipts, metadata-only disk and engine before Confirm, independent actual PCM after; pixels={pixels}"
        ),
        Ok(None) => {
            println!("AUDIO_BRANCH_AUTHOR_REAL verdict=NOTRUN: native preflight unavailable");
        }
        Err(error) if !ran => println!("AUDIO_BRANCH_AUTHOR_REAL verdict=NOTRUN: startup {error}"),
        Err(error) => panic!("native AudioClip authoring failed after startup: {error}"),
    }
}

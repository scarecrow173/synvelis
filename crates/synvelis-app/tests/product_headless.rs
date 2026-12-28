//! Mounted Synvelis product screens driven via Ruviform's persistent GPUI
//! session. Simulated pointer events and true offscreen frames are distinct;
//! neither is Windows native GUI, native plugin, hardware, or IME evidence.
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use ruviform_ui::behavior::CommandPhase;
use ruviform_ui::view::ComponentKey;
use ruviform_ui::{BackendReport, LogicalSize, WindowId, WindowSpec};
use ruviform_ui_gpui::{DrawnPlan, GpuiObserver, SimulatedInput, ViewMount};
use ruviform_ui_test::{ScenarioTarget, TestApp};
use synvelis_app::uitest::SynvelisTestApp;
use synvelis_app::{
    MainScreenState, MountSpec, NativeShell, PendingMount, SynvelisApp, main_view_id,
    main_view_targets, mount_main_view, mount_secondary_view, secondary_view_id,
    secondary_view_targets,
};
use synvelis_theme::{ResolvedTheme, ThemePreferences};

#[path = "../src/bin/synvelis-native/appearance.rs"]
mod appearance;
use appearance::LiveAppearance;

#[path = "common/picture_cut_review.rs"]
mod picture_cut_review;

#[path = "product_headless/dock.rs"]
mod dock;

const DECK_PLAY: &str = "transport2.play";
const DECK_STOP: &str = "transport2.stop";
const STATUS: &str = "transport.status";
const VIEWPORT: LogicalSize = LogicalSize::new(960, 640);

struct PreferenceFixture {
    dir: PathBuf,
}

impl PreferenceFixture {
    fn new(label: &str) -> Self {
        let tag = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = synvelis_test_support::test_tmp_dir()
            .join(format!("sv177-{label}-{}-{tag}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        Self { dir }
    }

    fn path(&self) -> PathBuf {
        self.dir.join("appearance.json")
    }

    fn read(&self) -> ThemePreferences {
        ThemePreferences::from_json(&std::fs::read_to_string(self.path()).unwrap()).unwrap()
    }
}

impl Drop for PreferenceFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Mounted {
    ui: GpuiObserver,
    adapter: Rc<RefCell<SynvelisTestApp>>,
    screen: Rc<RefCell<MainScreenState>>,
    main: WindowId,
    deck: WindowId,
}

impl Mounted {
    fn new(ui: GpuiObserver, theme: Option<&ResolvedTheme>) -> Self {
        Self::compose(ui, theme, None)
    }

    fn with_live_appearance(ui: GpuiObserver, appearance: LiveAppearance) -> Self {
        Self::compose(ui, None, Some(appearance))
    }

    fn compose(
        ui: GpuiObserver,
        theme: Option<&ResolvedTheme>,
        appearance: Option<LiveAppearance>,
    ) -> Self {
        let app = SynvelisApp::new(BackendReport::available(
            "gpui",
            ruviform_ui_gpui::version().to_owned(),
        ));
        Self::compose_app(ui, app, theme, appearance)
    }

    fn compose_app(
        ui: GpuiObserver,
        app: SynvelisApp,
        theme: Option<&ResolvedTheme>,
        appearance: Option<LiveAppearance>,
    ) -> Self {
        Self::compose_views(ui, app, theme, appearance, false)
    }

    fn compose_views(
        mut ui: GpuiObserver,
        app: SynvelisApp,
        theme: Option<&ResolvedTheme>,
        appearance: Option<LiveAppearance>,
        docked: bool,
    ) -> Self {
        let screen = app.main_screen_cell();
        let vcs = app.vcs_screen_cell();
        let automation = app.automation_screen_cell();
        let epochs = app.attach_epoch_allocator();
        let main_host = mount_main_view(&epochs, &screen.borrow()).expect("production main spec");
        let picture_output = app.picture_output();
        let pin = (
            main_host.view_id(),
            main_host.attach_epoch(),
            main_host.generation(),
        );
        let spec = WindowSpec {
            logical_size: VIEWPORT,
            ..WindowSpec::default()
        };
        let mut mount = |host| {
            if let Some(appearance) = &appearance {
                assert!(!appearance.is_busy());
                appearance.mount(ui.driver_mut(), &spec, host)
            } else {
                ui.driver_mut().create_view_window(
                    &spec,
                    ViewMount {
                        host,
                        theme: theme.cloned(),
                    },
                )
            }
        };
        let main = mount(main_host).expect("mount main");
        let deck = if docked {
            main
        } else {
            let host =
                mount_secondary_view(&epochs, &screen.borrow()).expect("production deck spec");
            mount(host).expect("mount deck")
        };
        let mut shell = NativeShell::new(app, Duration::from_millis(16)).expect("seal app service");
        shell.install_picture_mount(
            ui.driver().clone(),
            ruviform_ui_gpui::ViewMountPin::new(main, pin.0, pin.1, pin.2),
            picture_output,
        );
        if let Some(appearance) = appearance {
            shell.install_appearance_host(appearance.host(ui.driver().clone()));
        }
        let driver = ui.driver().clone();
        let adapter = SynvelisTestApp::new(
            shell,
            vec![
                PendingMount {
                    window: main,
                    view_id: main_view_id(),
                    targets: main_view_targets(),
                    spec_kind: MountSpec::Main,
                    attached: false,
                },
                PendingMount {
                    window: deck,
                    view_id: secondary_view_id(),
                    targets: secondary_view_targets(),
                    spec_kind: MountSpec::Secondary,
                    attached: false,
                },
            ],
            Rc::clone(&screen),
            vcs,
            automation,
            Box::new(move |window, spec| driver.update_view(window, spec)),
        );
        let mut mounted = Self {
            ui,
            adapter: Rc::new(RefCell::new(adapter)),
            screen,
            main,
            deck,
        };
        mounted.settle();
        mounted
    }

    fn settle(&mut self) {
        let adapter = Rc::clone(&self.adapter);
        self.ui
            .settle(move |event, driver| adapter.borrow_mut().on_event(event, driver));
        let deck = self.deck;
        self.ui
            .settle_until(8, Duration::ZERO, |ui| {
                Ok(ui.observe(deck).is_some_and(|view| view.inbox_len == 0))
            })
            .expect("bounded delivery of GPUI window and app events");
    }

    fn target(&self, window: WindowId) -> ScenarioTarget {
        let view = self.ui.observe(window).expect("mounted view");
        ScenarioTarget {
            window,
            view: view.view,
            attach_epoch: view.attach_epoch,
            generation: view.generation,
            component: None,
        }
    }

    fn assert_status(&self, expected: &str) {
        assert_eq!(
            self.screen.borrow().transport.status.as_deref(),
            Some(expected)
        );
        let draw = self.ui.drawn(self.deck).expect("observed deck");
        let status = draw
            .components
            .iter()
            .find(|c| c.key.0 == STATUS)
            .expect("rendered readout");
        assert!(matches!(&status.plan, DrawnPlan::Label { text } if text.starts_with(expected)));
    }

    fn play_height(&mut self) -> f64 {
        let pin = self.target(self.deck);
        self.ui.inspect_frame(&pin).unwrap().clipped[&ComponentKey::from(DECK_PLAY)].height
    }

    fn click(&mut self, key: &str, action: &str) {
        let target = self.target(self.deck);
        let key = ComponentKey::from(key);
        let frame = self
            .ui
            .inspect_frame(&target)
            .expect("actual GPUI paint ledger");
        assert!(
            frame.clipped.contains_key(&key),
            "visible focusable {key:?}"
        );
        let before = self.ui.intents().len();
        self.ui
            .simulate(&frame, SimulatedInput::Click(key.clone()))
            .expect("toolkit hit");
        self.settle();

        let intents = self.ui.intents();
        assert_eq!(
            intents.len(),
            before + 1,
            "no duplicate or background command"
        );
        assert_eq!(intents[before].params["intent"]["action"], action);
        let phase = |mounted: &Self| {
            let view = mounted.ui.observe(mounted.deck).expect("post-command deck");
            view.components
                .iter()
                .find(|c| c.key == key)
                .expect("same control")
                .snapshot
                .phase
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while matches!(phase(self), CommandPhase::Pending | CommandPhase::Accepted)
            && std::time::Instant::now() < deadline
        {
            self.adapter
                .borrow_mut()
                .on_event(ruviform_ui::DriverEvent::Tick, self.ui.driver_mut());
            self.settle();
            // The product worker runs real file I/O; the GUI test clock
            // alone cannot advance it. No production wait on this path.
            std::thread::park_timeout(Duration::from_millis(1));
        }
        let outcome = phase(self);
        assert!(
            matches!(outcome, CommandPhase::Applied | CommandPhase::Observed),
            "{outcome:?}"
        );
        assert_eq!(
            self.target(self.deck),
            target,
            "in-place update retains host pins"
        );
    }
}

#[test]
fn deck_pointer_delivery_reaches_the_synvelis_transport_and_projected_view() {
    let mut mounted = Mounted::new(GpuiObserver::new(), None);
    assert_ne!(
        mounted.target(mounted.main).view,
        mounted.target(mounted.deck).view
    );
    mounted.assert_status("Stopped");
    mounted.click(DECK_PLAY, "play");
    mounted.assert_status("Playing");
    mounted.click(DECK_STOP, "stop");
    mounted.assert_status("Stopped");
}

#[test]
fn appearance_choices_get_applied_receipts_via_the_product_view() {
    let mut mounted = Mounted::with_live_appearance(
        GpuiObserver::new(),
        LiveAppearance::new(None, None).expect("bundled theme"),
    );
    mounted.click("appearance.light", "light");
    mounted.click("appearance.compact", "compact");
    mounted.assert_status("Stopped");
}

#[test]
fn persisted_appearance_reopens_from_product_commands_without_gpu_readback() {
    let preferences = PreferenceFixture::new("toolkit");
    let mut mounted = Mounted::with_live_appearance(
        GpuiObserver::new(),
        LiveAppearance::new(None, Some(preferences.path())).unwrap(),
    );
    assert!(!preferences.path().exists(), "startup is read-only");
    let comfortable_height = mounted.play_height();
    let main = mounted.target(mounted.main);
    let deck = mounted.target(mounted.deck);
    mounted.click(DECK_PLAY, "play");
    mounted.click("appearance.light", "light");
    let light = preferences.read();
    assert_eq!(light.selection.mode, "light");
    assert_eq!(light.selection.density, "comfortable");
    mounted.click("appearance.compact", "compact");
    let compact = preferences.read();
    assert_eq!(compact.selection.mode, "light");
    assert_eq!(compact.selection.density, "compact");
    let compact_height = mounted.play_height();
    assert!(compact_height < comfortable_height);
    assert_eq!(mounted.target(mounted.main), main);
    assert_eq!(mounted.target(mounted.deck), deck);
    mounted.assert_status("Playing");
    mounted.click(DECK_STOP, "stop");
    drop(mounted);

    let mut reopened = Mounted::with_live_appearance(
        GpuiObserver::new(),
        LiveAppearance::new(None, Some(preferences.path())).unwrap(),
    );
    assert_eq!(
        preferences.read(),
        compact,
        "restore does not rewrite the selection"
    );
    assert_eq!(reopened.play_height(), compact_height);
    reopened.assert_status("Stopped");
}

#[cfg(all(
    feature = "gpui-offscreen-test",
    any(target_os = "linux", target_os = "macos")
))]
mod offscreen {
    use super::*;
    use ruviform_ui_gpui::OffscreenFrame;
    use ruviform_ui_test::golden::{CapturePath, RgbaImage};
    use synvelis_theme::{ThemeCatalog, ThemeSelection};

    fn rgba_pixels(image: &RgbaImage) -> &[[u8; 4]] {
        let (pixels, remainder) = image.pixels().as_chunks::<4>();
        assert_eq!(remainder, b"");
        pixels
    }

    #[test]
    #[ignore = "requires a real offscreen GPU backend (Linux software Vulkan is sufficient)"]
    fn two_product_windows_draw_for_each_theme_density_and_viewport() {
        let catalog = ThemeCatalog::bundled().expect("bundled product documents");
        for mode in ["dark", "light"] {
            for density in ["comfortable", "compact"] {
                let theme = catalog
                    .resolve(&ThemeSelection {
                        theme: "synvelis".to_owned(),
                        mode: mode.to_owned(),
                        density: density.to_owned(),
                    })
                    .expect("complete product theme");
                let mut mounted = Mounted::new(
                    GpuiObserver::offscreen().expect("offscreen renderer"),
                    Some(&theme),
                );
                for window in [mounted.main, mounted.deck] {
                    for (scale, dimensions) in [(1.0, (960, 640)), (1.5, (1440, 960))] {
                        mounted
                            .ui
                            .set_offscreen_viewport(window, VIEWPORT, scale)
                            .expect("viewport");
                        mounted.settle();
                        let frame = mounted
                            .ui
                            .capture_offscreen(window)
                            .expect("GPUI GPU readback");
                        assert_eq!(frame.theme_mode.as_deref(), Some(mode));
                        assert_eq!(frame.observation.window, window);
                        assert_eq!(OffscreenFrame::CAPTURE_PATH, CapturePath::Offscreen);
                        let image = frame.frame.image;
                        assert_eq!((image.width(), image.height()), dimensions);
                        let pixels = rgba_pixels(&image);
                        assert!(
                            pixels.iter().any(|p| p[3] > 0 && *p != pixels[0]),
                            "non-flat visible production framebuffer: {mode}/{density}, {window}, {scale}"
                        );
                        let decoded = RgbaImage::from_png(&image.to_png().expect("encode capture"))
                            .expect("decode capture");
                        assert_eq!(decoded.pixels(), image.pixels());
                    }
                }
            }
        }
    }

    fn select_picture_tab(mounted: &mut Mounted, strip: &ComponentKey) {
        use ruviform_ui_test::scenario::inspect::SemanticId;

        let main = mounted.main;
        let target = mounted.target(main);
        let picture = SemanticId::Tab {
            strip: strip.clone(),
            key: "tab.picture".into(),
        };
        let headers = |ui: &mut GpuiObserver| {
            let tree = ui.inspect_frame(&target).unwrap().semantic;
            tree.visible
                .children
                .into_iter()
                .find(|node| matches!(&node.id, SemanticId::Component { key } if key == strip))
                .expect("mounted main tab strip")
                .children
        };
        let steps_left = headers(&mut mounted.ui)
            .iter()
            .rev()
            .position(|tab| tab.id == picture)
            .expect("mounted Picture tab");
        for key in std::iter::once("end").chain(std::iter::repeat_n("left", steps_left)) {
            mounted.ui.press_tab_key(main, strip, key).unwrap();
            mounted.settle();
        }
        let selected = headers(&mut mounted.ui)
            .into_iter()
            .find(|tab| tab.selected == Some(true))
            .expect("selected main tab");
        assert_eq!(selected.id, picture);
    }

    #[test]
    #[ignore = "requires real offscreen GPU readback; this is not a physical window assertion"]
    fn real_avi_reaches_the_product_picture_tab_from_the_project_blob_store() {
        use std::sync::Arc;
        use synvelis_library::{ImportStore, LocalBlobDir, StagedBlobPublisher};
        use synvelis_project::{
            Asset, AssetId, CounterIdGenerator, Project, ProjectController, ProjectId,
            picture::{
                PictureClock, PictureEditV1, PictureItem, PictureOrigin, PictureRef, PictureReview,
            },
            snapshot::ContentDigest,
        };
        let fixture = PreferenceFixture::new("picture-preview");
        let avi = synvelis_test_support::picture_avi::video_avi(1, 25, 4, 40_000, [0; 4]);
        let digest = ContentDigest::sha256(&avi);
        let store = ImportStore::new(fixture.dir.join("staging"), fixture.dir.join("media"));
        let blob = store.blob_path(&synvelis_library::ContentDigest::new(
            synvelis_library::DigestAlgorithm::Sha256,
            digest.as_bytes(),
        ));
        std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
        std::fs::write(blob, avi).unwrap();
        let asset = AssetId::new(4);
        let mut project = Project::new(ProjectId::new(75), "reference");
        project.assets.insert(
            asset,
            Asset {
                id: asset,
                digest: digest.to_string(),
            },
        );
        let mut c = ProjectController::new(project, Box::new(CounterIdGenerator::new(5)));
        let clock = PictureClock { num: 1, den: 25 };
        PictureReview::prepare(
            &c,
            Some(PictureEditV1 {
                sequence_clock: clock,
                origin: PictureOrigin::Sample {
                    frame: 0,
                    rate: 48_000,
                },
                items: vec![PictureItem::Clip(PictureRef {
                    asset_id: asset,
                    asset_digest: digest,
                    stream_id: 0,
                    source_time_base: clock,
                    source_in: 0,
                    duration: 4,
                    source_end: 4,
                    vfr: None,
                })],
            }),
        )
        .unwrap()
        .accept(&mut c)
        .unwrap();
        let mut app = SynvelisApp::new(BackendReport::available("gpui", "real AVI".to_owned()));
        *app.workspace_mut().session_mut() = synvelis_workspace::ProjectSession::new(c);
        app.set_library_import(synvelis_app::LibraryImportServices {
            blobs: Arc::new(LocalBlobDir::new(store.blob_dir())),
            store,
            publisher: Arc::new(StagedBlobPublisher),
        });
        let mut mounted = Mounted::compose_app(GpuiObserver::offscreen().unwrap(), app, None, None);
        let main = mounted.main;
        mounted
            .ui
            .set_offscreen_viewport(main, VIEWPORT, 1.0)
            .unwrap();
        mounted.settle();
        // At least a solid tile's worth of the decoded first frame, not a
        // label, a synthetic drawing, or an echo of the CPU bytes.
        let visible = |m: &mut Mounted| {
            let image = m.ui.capture_offscreen(main).unwrap().frame.image;
            rgba_pixels(&image)
                .iter()
                .filter(|&&rgba| rgba == [21, 7, 3, 255])
                .count()
                >= 1024
        };
        assert!(
            !visible(&mut mounted),
            "Arrangement must not show the picture slot"
        );
        let strip = ComponentKey::from("screen.tabs");
        select_picture_tab(&mut mounted, &strip);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            mounted
                .adapter
                .borrow_mut()
                .on_event(ruviform_ui::DriverEvent::Tick, mounted.ui.driver_mut());
            mounted.settle();
            if visible(&mut mounted) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "real decoded pixels never reached the selected Picture tab"
            );
            std::thread::park_timeout(Duration::from_millis(5));
        }
        mounted.ui.press_tab_key(main, &strip, "home").unwrap();
        mounted.settle();
        assert!(!visible(&mut mounted), "hidden tab must not paint");
    }

    fn status_band(image: &RgbaImage, end_row: usize) -> &[u8] {
        &image.pixels()[..4 * (image.width() as usize) * end_row]
    }

    #[test]
    #[ignore = "requires a real offscreen GPU backend (Linux software Vulkan is sufficient)"]
    fn live_transport_motion_changes_the_visible_deck_without_remount() {
        let mut mounted =
            Mounted::new(GpuiObserver::offscreen().expect("offscreen renderer"), None);
        let deck = mounted.deck;
        mounted
            .ui
            .set_offscreen_viewport(deck, VIEWPORT, 1.0)
            .expect("viewport");
        mounted.settle();
        mounted.assert_status("Stopped");
        let before = mounted
            .ui
            .capture_offscreen(deck)
            .expect("stopped framebuffer");
        let target = mounted.target(deck);
        let frame = mounted
            .ui
            .inspect_frame(&target)
            .expect("measure Play button");
        let key = ComponentKey::from(DECK_PLAY);
        let button_y = frame.clipped[&key].y.floor();
        assert!(button_y >= 1.0 && button_y <= f64::from(VIEWPORT.height));
        // Limit the oracle to the band above the first button. A changed
        // focus border in the button area cannot fake a visible status update.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let end_row = button_y as usize;
        mounted.click(DECK_PLAY, "play");
        mounted.assert_status("Playing");
        let after = mounted
            .ui
            .capture_offscreen(deck)
            .expect("playing framebuffer");
        assert_eq!(
            before.observation.attach_epoch,
            after.observation.attach_epoch
        );
        assert_eq!(before.observation.generation, after.observation.generation);
        assert_ne!(
            status_band(&before.frame.image, end_row),
            status_band(&after.frame.image, end_row)
        );
        mounted.click(DECK_STOP, "stop");
        mounted.assert_status("Stopped");
    }

    #[test]
    #[ignore = "requires a real offscreen GPU backend (Linux software Vulkan is sufficient)"]
    fn user_theme_commands_apply_to_both_fixed_mounts_and_persist_without_touching_transport() {
        let preferences = PreferenceFixture::new("offscreen");
        let mut mounted = Mounted::with_live_appearance(
            GpuiObserver::offscreen().expect("offscreen renderer"),
            LiveAppearance::new(None, Some(preferences.path())).expect("bundled theme"),
        );
        assert!(
            !preferences.path().exists(),
            "starting up must not write user preferences"
        );
        let [main, deck] = [mounted.main, mounted.deck];
        for window in [main, deck] {
            mounted
                .ui
                .set_offscreen_viewport(window, VIEWPORT, 1.0)
                .unwrap();
            mounted.settle();
        }
        let main_dark = mounted.ui.capture_offscreen(main).unwrap();
        let deck_dark = mounted.ui.capture_offscreen(deck).unwrap();
        assert_eq!(main_dark.theme_mode.as_deref(), Some("dark"));
        assert_eq!(deck_dark.theme_mode.as_deref(), Some("dark"));
        mounted.click(DECK_PLAY, "play");
        mounted.assert_status("Playing");

        mounted.click("appearance.light", "light");
        let main_light = mounted.ui.capture_offscreen(main).unwrap();
        let deck_light = mounted.ui.capture_offscreen(deck).unwrap();
        assert_eq!(main_light.theme_mode.as_deref(), Some("light"));
        assert_eq!(deck_light.theme_mode.as_deref(), Some("light"));
        assert_ne!(
            main_light.frame.image.pixels(),
            main_dark.frame.image.pixels()
        );
        assert_ne!(
            deck_light.frame.image.pixels(),
            deck_dark.frame.image.pixels()
        );
        assert_eq!(
            main_light.observation.attach_epoch,
            main_dark.observation.attach_epoch
        );
        assert_eq!(
            deck_light.observation.generation,
            deck_dark.observation.generation
        );

        let pin = mounted.target(deck);
        let button = ComponentKey::from(DECK_PLAY);
        let before = mounted.ui.inspect_frame(&pin).unwrap().clipped[&button];
        mounted.click("appearance.compact", "compact");
        let after = mounted.ui.inspect_frame(&pin).unwrap().clipped[&button];
        assert!(
            after.height < before.height,
            "compacted Play {before:?} → {after:?}"
        );
        mounted.assert_status("Playing");
        let saved = preferences.read();
        assert_eq!(saved.selection.mode, "light");
        assert_eq!(saved.selection.density, "compact");
        mounted.click(DECK_STOP, "stop");
        mounted.assert_status("Stopped");
        drop(mounted);

        let mut reopened = Mounted::with_live_appearance(
            GpuiObserver::offscreen().expect("reopened offscreen renderer"),
            LiveAppearance::new(None, Some(preferences.path()))
                .expect("restore versioned preferences"),
        );
        reopened
            .ui
            .set_offscreen_viewport(reopened.deck, VIEWPORT, 1.0)
            .unwrap();
        reopened.settle();
        let restored = reopened.ui.capture_offscreen(reopened.deck).unwrap();
        assert_eq!(restored.theme_mode.as_deref(), Some("light"));
        let pin = reopened.target(reopened.deck);
        let restored_play = reopened.ui.inspect_frame(&pin).unwrap().clipped[&button];
        assert_eq!(restored_play.height, after.height);
    }
}

fn paint_label(mounted: &Mounted, key: &str) -> String {
    let draw = mounted.ui.drawn(mounted.main).expect("main view painted");
    draw.components
        .into_iter()
        .find_map(|component| {
            if component.key.0 == key
                && let DrawnPlan::Label { text } = component.plan
            {
                Some(text)
            } else {
                None
            }
        })
        .expect("visible label")
}

fn submit_hold_recipe(mounted: &mut Mounted, action: &str, value: &str) {
    let prefix = format!("hold-recipe.{action}.");
    let draw = mounted.ui.drawn(mounted.main).expect("mounted recipe spec");
    let key = draw
        .components
        .into_iter()
        .find(|part| part.key.0.starts_with(&prefix))
        .expect("visible scoped input")
        .key;
    let target = mounted.target(mounted.main);
    let frame = mounted.ui.inspect_frame(&target).unwrap();
    mounted
        .ui
        .simulate(&frame, SimulatedInput::Click(key.clone()))
        .expect("GPUI input click");
    assert_eq!(mounted.ui.focused_input(mounted.main).as_ref(), Some(&key));
    for glyph in value.chars() {
        let frame = mounted.ui.inspect_frame(&target).unwrap();
        mounted
            .ui
            .simulate(&frame, SimulatedInput::Character(glyph))
            .expect("GPUI text key");
    }
    let draw = mounted
        .ui
        .drawn(mounted.main)
        .expect("input draft rendered");
    let plan = draw.components.iter().find(|part| part.key == key).unwrap();
    assert!(
        matches!(&plan.plan, DrawnPlan::Input { text, .. } if text == value),
        "GPUI draft differs from simulated keys: {plan:?}"
    );
    let before = mounted.ui.intents().len();
    let frame = mounted.ui.inspect_frame(&target).unwrap();
    mounted
        .ui
        .simulate(&frame, SimulatedInput::Key("enter".to_owned()))
        .expect("GPUI Enter");
    mounted.settle();
    let intents = mounted.ui.intents();
    assert_eq!(intents.len(), before + 1, "exactly one form submission");
    assert_eq!(intents[before].params["intent"]["action"], action);
    assert_eq!(intents[before].params["intent"]["params"]["recipe"], value);
}

#[test]
fn random_hold_recipe_view_applies_one_undoable_edit_with_simulated_gpui_input() {
    use ruviform_ui::view::ComponentSpec;

    let mut mounted = Mounted::new(GpuiObserver::new(), None);
    let ComponentSpec::Panel(main) =
        synvelis_app::screens::main_screen_spec(&mounted.screen.borrow()).root
    else {
        panic!("product root panel");
    };
    let ComponentSpec::Tabs(tabs) = &main.children[1] else {
        panic!("main tabs")
    };
    let modulation = tabs
        .tabs
        .iter()
        .position(|tab| tab.key.0 == "tab.modulation")
        .expect("product Modulation tab");
    // Select the tab at the semantic host level. Form focus, text, Enter and
    // Undo below use GPUI events, not a direct call to the recipe service.
    mounted
        .ui
        .try_select_tab(mounted.main, &tabs.key, modulation)
        .unwrap();
    mounted.settle();

    submit_hold_recipe(&mut mounted, "create", "18446744073709551615,128,48000");
    assert_eq!(
        paint_label(&mounted, "hold-recipe.status"),
        "Created source."
    );
    let original = paint_label(&mounted, "hold-recipe.selected");
    assert!(
        original.ends_with("(18446744073709551615, 128, 48000)"),
        "{original}"
    );

    submit_hold_recipe(&mut mounted, "apply", "2,64,48000");
    assert_eq!(
        paint_label(&mounted, "hold-recipe.status"),
        "Recipe applied."
    );
    let applied = paint_label(&mounted, "hold-recipe.selected");
    let source = original.split_once(" (").unwrap().0;
    assert_eq!(applied, format!("{source} (2, 64, 48000)"));

    submit_hold_recipe(&mut mounted, "apply", "2,0,48000");
    assert!(
        paint_label(&mounted, "hold-recipe.status").contains("recipe.hold_frames must be positive")
    );
    assert_eq!(paint_label(&mounted, "hold-recipe.selected"), applied);

    let target = mounted.target(mounted.main);
    let frame = mounted.ui.inspect_frame(&target).unwrap();
    mounted
        .ui
        .simulate(
            &frame,
            SimulatedInput::Click(ComponentKey::from("project.undo")),
        )
        .unwrap();
    mounted.settle();
    assert_eq!(paint_label(&mounted, "hold-recipe.selected"), original);
}

#[path = "product_headless/picture_cut.rs"]
mod picture_cut;

//! Windows Hosted actual input for explicit, same-source `AudioClip` adoption.
//! Old read-only comparison coverage remains independent. No semantic input fallback.
use super::*;
use std::sync::atomic::AtomicU8;

use synvelis_player::{PumpPolicy, fixture::fixture_sample_f32};

const PREVIEW: &str = "audio-branches.preview";
const CONFIRM: &str = "audio-branches.confirm";
const CANCEL: &str = "audio-branches.cancel";
const CONSEQUENCE: &str = "audio-branches.adopt-consequence";

#[derive(Clone, Debug)]
struct AdoptObservation {
    base: Observation,
    preview: Option<String>,
    confirm: Option<String>,
    cancel: Option<String>,
    consequence: Option<TableSpec>,
    checkpoint: u8,
}

type AdoptObserved = Arc<Mutex<Option<AdoptObservation>>>;

fn consequence(state: &MainScreenState) -> Option<TableSpec> {
    let ruviform_ui::view::ComponentSpec::Panel(panel) = state.audio_branches.as_deref()? else {
        return None;
    };
    panel.children.iter().find_map(|child| match child {
        ruviform_ui::view::ComponentSpec::Table(table) if table.key.0 == CONSEQUENCE => {
            Some(table.clone())
        }
        _ => None,
    })
}

impl AdoptObservation {
    fn read(
        state: &MainScreenState,
        engine: &SessionRoutingEngine,
        pin_key: &str,
        checkpoint: u8,
    ) -> Self {
        let target = |key| button(state, key).map(|b| b.target);
        Self {
            base: Observation::read(state, engine, pin_key, false),
            preview: target(PREVIEW),
            confirm: target(CONFIRM),
            cancel: target(CANCEL),
            consequence: consequence(state),
            checkpoint,
        }
    }
}

fn assert_adopted_pcm(engine: &SessionRoutingEngine) {
    engine.with_probe_bridge(|bridge| bridge.engine_mut().seek(0));
    let actual = engine.run(2, PumpPolicy::Every(1)).unwrap().pcm;
    assert_eq!(actual.len(), 2);
    for (channel, plane) in actual.iter().enumerate() {
        assert_eq!(plane.len(), 128);
        for (frame, sample) in plane.iter().enumerate() {
            // Adopted placement is muted; the simultaneously retained
            // placement uses the same original but an independent offset.
            let expected = if (50..100).contains(&frame) {
                0.5 * fixture_sample_f32(channel, 200 + frame - 50)
            } else {
                0.0
            };
            assert_eq!(sample.to_bits(), expected.to_bits(), "{channel}:{frame}");
        }
    }
}

fn setup_adopt(
    driver: &mut GpuiDriver,
    latest: AdoptObserved,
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
    } = fixture("audio-branch-native-adopt");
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
            title: "Synvelis AudioClip explicit adoption".into(),
            logical_size: LogicalSize::new(1000, 660),
            position: Some(LogicalPosition::new(16, 16)),
            ..WindowSpec::default()
        },
        host,
    )?;
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    let pin_key = format!("audio-branches.pin.{}", candidate.branch.to_tagged());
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
            read_project_info(&mut shell, &mut driver, window, "native-adopt-before");
        }
        if !attached {
            return;
        }
        if tick {
            let next = request.swap(0, Ordering::AcqRel);
            if next != 0 {
                match next {
                    1 | 2 => assert_pcm(&engine),
                    3 => assert_adopted_pcm(&engine),
                    _ => panic!("unexpected test checkpoint {next}"),
                }
                read_project_info(
                    &mut shell,
                    &mut driver,
                    window,
                    &format!("native-adopt-check-{next}"),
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
        *latest.lock().unwrap() = Some(AdoptObservation::read(
            &state, &engine, &pin_key, checkpoint,
        ));
    }))
}

fn wait_adopt(
    gui: &mut RealOsGuiTest,
    latest: &AdoptObserved,
    check: impl Fn(&AdoptObservation) -> bool,
) -> AdoptObservation {
    assert!(
        settle_until(
            gui,
            |_| latest.lock().unwrap().as_ref().is_some_and(&check),
            120
        )
        .unwrap(),
        "actual adoption projection did not advance: {:?}",
        *latest.lock().unwrap()
    );
    latest
        .lock()
        .unwrap()
        .clone()
        .expect("actual app observation")
}

fn checkpoint(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    latest: &AdoptObserved,
    receipts: &Receipts,
    request: &AtomicU8,
    next: u8,
) -> (AdoptObservation, Value) {
    request.store(next, Ordering::Release);
    let observed = wait_adopt(gui, latest, |obs| obs.checkpoint == next);
    let info = receipt(
        gui,
        receipts,
        start.window,
        &format!("native-adopt-check-{next}"),
    );
    let disk = inventory(&start.bundle);
    if next == 3 {
        // Normal adopt may freeze the old live branch in immutable storage.
        // Every existing byte remains exact; only new branch content is allowed.
        for (path, bytes) in &start.disk {
            assert_eq!(disk.get(path), Some(bytes), "changed pre-existing {path:?}");
        }
        for path in disk.keys().filter(|path| !start.disk.contains_key(*path)) {
            assert!(
                path.starts_with("branch-content"),
                "unexpected added {path:?}"
            );
        }
    } else {
        assert_eq!(disk, start.disk);
    }
    (observed, info)
}

fn pin_compare(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    latest: &AdoptObserved,
    receipts: &Receipts,
    initial: &Observation,
) -> AdoptObservation {
    select(gui, start, receipts, 0, 2);
    let selected_label = format!("Clip: {}", start.clip.to_tagged());
    let selected = wait_adopt(gui, latest, |obs| {
        obs.base.selection.as_deref() == Some(selected_label.as_str())
            && obs.base.pin_target.is_some()
    });
    selected.base.assert_same_live_engine(initial);
    assert!(selected.confirm.is_none());
    let pin_key = format!("audio-branches.pin.{}", start.candidate.branch.to_tagged());
    let pin = invoke(
        gui,
        start,
        receipts,
        &pin_key,
        selected.base.pin_target.as_deref().unwrap(),
    );
    assert_eq!(pin["pinned"], json!(start.candidate));
    let selected = wait_adopt(gui, latest, |obs| obs.base.compare_target.is_some());
    assert!(selected.confirm.is_none());
    let compared = invoke(
        gui,
        start,
        receipts,
        "audio-branches.compare",
        selected.base.compare_target.as_deref().unwrap(),
    );
    assert_eq!(compared["compared"], json!(true));
    assert_eq!(compared["set"], json!(start.set));
    assert_eq!(compared["left"], json!(start.adopted));
    assert_eq!(compared["right"], json!(start.candidate));
    let compared = wait_adopt(gui, latest, |obs| obs.preview.is_some());
    compared.base.assert_same_live_engine(initial);
    assert!(compared.confirm.is_none() && compared.consequence.is_none());
    compared
}

fn preview(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    latest: &AdoptObserved,
    receipts: &Receipts,
    offer: &AdoptObservation,
) -> AdoptObservation {
    let target = offer.preview.as_deref().expect("explicit Preview offer");
    let value = invoke(gui, start, receipts, PREVIEW, target);
    assert_eq!(value["previewed"], json!(true));
    let shown = wait_adopt(gui, latest, |obs| {
        obs.confirm.is_some() && obs.cancel.is_some() && obs.consequence.is_some()
    });
    let table = shown.consequence.as_ref().unwrap();
    assert_eq!(table.key.0, CONSEQUENCE);
    assert_eq!(table.columns, ["Field", "Before", "After"]);
    assert!(table.selection.is_none());
    assert_eq!(
        table.rows,
        vec![vec![
            Some(CellValue::Text("muted".into())),
            Some(CellValue::Text("false".into())),
            Some(CellValue::Text("true".into())),
        ]]
    );
    assert_ne!(shown.confirm.as_deref(), Some(target));
    shown
}

fn consequence_pixels(gui: &mut RealOsGuiTest, window: WindowId, before: &RgbaImage) -> u64 {
    let key = ComponentKey(CONSEQUENCE.into());
    let target = gui
        .resolve_target(&TargetQuery::new(window, main_view_instance()).component(key.clone()))
        .unwrap();
    let paint = gui.painted_component(&target, &key).unwrap();
    assert_eq!(paint.status, PaintedComponentStatus::Disabled);
    assert!(paint.visible && !paint.enabled);
    assert!(gui.observe(&target, &key).unwrap().selected.is_none());
    let rect = paint
        .bounds
        .expect("actual consequence bounds")
        .capture_physical;
    let geometry = gui.window_geometry(window).unwrap();
    let fg = gui.os_foreground_state(window).unwrap();
    assert!(fg.is_target && fg.foreground_process_id == Some(std::process::id()));
    let hwnd = fg.target_os_handle.expect("actual owned HWND");
    let center = (
        format!(
            "{:.0}",
            f64::from(geometry.origin_x) + rect.x + rect.width / 2.0
        )
        .parse()
        .unwrap(),
        format!(
            "{:.0}",
            f64::from(geometry.origin_y) + rect.y + rect.height / 2.0
        )
        .parse()
        .unwrap(),
    );
    verify_owned_point(hwnd, center);
    let after = capture(gui, window).expect("actual visible confirmation consequence");
    assert_eq!(
        (before.width(), before.height()),
        (after.width(), after.height())
    );
    assert!(
        rect.x >= 0.0
            && rect.y >= 0.0
            && rect.width > 0.0
            && rect.height > 0.0
            && rect.x + rect.width <= f64::from(after.width())
            && rect.y + rect.height <= f64::from(after.height()),
        "actual consequence clips: {rect:?}"
    );
    let mut first: Option<[u8; 4]> = None;
    let mut nonblank = false;
    let mut changed = 0;
    for y in 0..after.height() {
        let cy = f64::from(y) + 0.5;
        if cy < rect.y || cy >= rect.y + rect.height {
            continue;
        }
        for x in 0..after.width() {
            let cx = f64::from(x) + 0.5;
            if cx < rect.x || cx >= rect.x + rect.width {
                continue;
            }
            let pixel = after.pixel(x, y).unwrap();
            if let Some(base) = first {
                nonblank |= pixel[..3] != base[..3];
            } else {
                first = Some(pixel);
            }
            if before.pixel(x, y).unwrap()[..3] != pixel[..3] {
                changed += 1;
            }
        }
    }
    assert!(nonblank && changed > 0);
    eprintln!("AudioBranch-adopt actual read-only consequence {rect:?}, changed pixels={changed}");
    changed
}

fn actual_adopt(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    latest: &AdoptObserved,
    receipts: &Receipts,
    request: &AtomicU8,
) -> Option<u64> {
    if !preflight(gui, start.window) {
        return None;
    }
    let initial = wait_adopt(gui, latest, |_| true);
    assert_eq!(initial.base.rows, 2);
    assert_ne!(start.clip, start.foreign_clip);
    assert_eq!(initial.base.map.project_revision, start.revision);
    assert_eq!(
        receipt(gui, receipts, start.window, "native-adopt-before"),
        start.expected_info
    );
    assert_eq!(inventory(&start.bundle), start.disk);
    let offer = pin_compare(gui, start, latest, receipts, &initial.base);
    let compared_result = offer.base.result.clone();
    let before = capture(gui, start.window).unwrap();
    let shown = preview(gui, start, latest, receipts, &offer);
    let pixels = consequence_pixels(gui, start.window, &before);
    let (checked, info) = checkpoint(gui, start, latest, receipts, request, 1);
    checked.base.assert_same_live_engine(&initial.base);
    assert_eq!(info, start.expected_info);
    let first_confirm = shown.confirm.expect("first confirmation target");
    let cancelled = invoke(
        gui,
        start,
        receipts,
        CANCEL,
        shown.cancel.as_deref().unwrap(),
    );
    assert_eq!(cancelled["cancelled"], json!(true));
    let offer = wait_adopt(gui, latest, |obs| {
        obs.confirm.is_none() && obs.cancel.is_none() && obs.preview.is_some()
    });
    assert!(offer.consequence.is_none());
    assert_eq!(offer.base.result, compared_result);
    let (checked, info) = checkpoint(gui, start, latest, receipts, request, 2);
    checked.base.assert_same_live_engine(&initial.base);
    assert_eq!(info, start.expected_info);
    let shown = preview(gui, start, latest, receipts, &offer);
    assert_ne!(shown.confirm.as_deref(), Some(first_confirm.as_str()));
    shown.base.assert_same_live_engine(&initial.base);

    let confirmed = invoke(
        gui,
        start,
        receipts,
        CONFIRM,
        shown.confirm.as_deref().unwrap(),
    );
    assert_eq!(confirmed["adopted"], json!(true));
    let receipt: synvelis_project::variant::AdoptReceipt =
        serde_json::from_value(confirmed["receipt"].clone()).expect("actual typed adopt receipt");
    let next_revision = start.revision.0.checked_add(1).unwrap();
    assert_eq!(receipt.variant_set, start.set);
    assert_eq!(receipt.branch, start.candidate.branch);
    assert_eq!(receipt.before_revision, start.revision);
    assert_eq!(receipt.after_revision.0, next_revision);
    assert!(receipt.project.committed);
    assert_eq!(receipt.project.revision, receipt.after_revision);
    assert_eq!(receipt.project.undo_steps, 1);
    let adopted_label = format!(
        "Adopted: {} rev {}",
        start.candidate.branch.to_tagged(),
        start.candidate.revision.0.checked_add(1).unwrap()
    );
    let after = wait_adopt(gui, latest, |obs| {
        obs.base.adopted.as_deref() == Some(adopted_label.as_str())
            && obs.confirm.is_none()
            && obs.base.map.project_revision.0 == next_revision
    });
    assert!(after.cancel.is_none() && after.consequence.is_none());
    let (after, info) = checkpoint(gui, start, latest, receipts, request, 3);
    assert_eq!(after.base.map.project_revision.0, next_revision);
    assert_eq!(after.base.built_revision.0, next_revision);
    let mut expected = start.expected_info.clone();
    expected["revision"] = json!(next_revision);
    assert_eq!(info, expected);
    Some(pixels)
}

#[test]
#[ignore = "requires an actual Windows interactive desktop and pointer/pixel capture"]
fn real_windows_selected_audio_clip_preview_cancel_confirm_adopt() {
    let latest: AdoptObserved = Arc::new(Mutex::new(None));
    let receipts: Receipts = Arc::new(Mutex::new(Vec::new()));
    let request = Arc::new(AtomicU8::new(0));
    let setup_latest = Arc::clone(&latest);
    let setup_receipts = Arc::clone(&receipts);
    let setup_request = Arc::clone(&request);
    let (tx, rx) = mpsc::channel();
    let mut ran = false;
    let result = RealOsGuiTest::run_with_app(
        RealWindowOptions::default(),
        move |driver| setup_adopt(driver, setup_latest, setup_receipts, setup_request, &tx),
        |gui, windows| {
            ran = true;
            let start = rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(windows, &[start.window]);
            actual_adopt(gui, &start, &latest, &receipts, &request)
        },
    );
    match result {
        Ok(Some(pixels)) => println!(
            "AUDIO_BRANCH_ADOPT_REAL verdict=PASS: actual Win32 Preview/Cancel/fresh Preview/Confirm pointer and exact receipts, visible consequence, one revision, unchanged original/Saved bytes, independent selected/foreign ordinary PCM; pixels={pixels}"
        ),
        Ok(None) => {
            println!("AUDIO_BRANCH_ADOPT_REAL verdict=NOTRUN: native preflight unavailable")
        }
        Err(error) if !ran => println!("AUDIO_BRANCH_ADOPT_REAL verdict=NOTRUN: startup {error}"),
        Err(error) => panic!("native AudioClip adoption failed after startup: {error}"),
    }
}

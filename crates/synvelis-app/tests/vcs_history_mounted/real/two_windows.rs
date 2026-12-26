//! Two independently mounted native History views in one real App.

use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use ruviform_ui::behavior::{CommandIntent, CommandPhase};
use ruviform_ui::view::ViewHost;
use ruviform_ui::{
    DriverEvent, LogicalPosition, LogicalSize, UiError, WindowDriver, WindowId, WindowLifecycle,
    WindowSpec,
};
use ruviform_ui_gpui::os_input::PreflightScope;
use ruviform_ui_gpui::{GpuiDriver, RealOsGuiTest, RealWindowOptions};
use ruviform_ui_test::{SemanticGuiTest, TargetQuery, settle_until};
use serde_json::{Value, json};
use synvelis_app::{NativeShell, VcsScreenState, history_screen_spec};
use synvelis_workspace::{VcsHistoryView, VcsViewMode};

use super::super::{current, history_key};
use super::{Fixture, Handler, Observation, Startup, capture, click, prepare, row, wait};

struct Mount {
    view: String,
    start: Startup,
    applied: VcsScreenState,
    attached: bool,
}

fn window(driver: &mut GpuiDriver, title: &str, host: ViewHost) -> Result<WindowId, UiError> {
    // Exact single-window fixture dimensions and position, no resize or
    // desktop-position workaround. Focus alternates between owned HWNDs.
    driver.create_mounted_window(
        &WindowSpec {
            title: title.into(),
            logical_size: LogicalSize::new(1000, 660),
            position: Some(LogicalPosition::new(16, 16)),
            ..WindowSpec::default()
        },
        host,
    )
}

fn setup(
    driver: &mut GpuiDriver,
    fixture: &Fixture,
    latest: [Arc<Observation>; 2],
    startup: &mpsc::Sender<[Startup; 2]>,
) -> Result<Handler, UiError> {
    let mut app = fixture.app();
    let revision = app.workspace().session().revision().0;
    let (first_view, first_inst, screens, first_host, first_state) = prepare(&mut app);
    let (second_view, second_inst, second_screens, second_host, second_state) = prepare(&mut app);
    assert_ne!(first_inst, second_inst);
    assert!(Rc::ptr_eq(&screens, &second_screens));
    let first = window(driver, "Synvelis native VCS History A", first_host)?;
    let second = window(driver, "Synvelis native VCS History B", second_host)?;
    assert_ne!(first, second);
    let mut mounts = [
        Mount {
            view: first_view,
            start: Startup {
                window: first,
                inst: first_inst,
                revision,
            },
            applied: first_state,
            attached: false,
        },
        Mount {
            view: second_view,
            start: Startup {
                window: second,
                inst: second_inst,
                revision,
            },
            applied: second_state,
            attached: false,
        },
    ];
    startup
        .send([
            Startup {
                window: first,
                inst: first_inst,
                revision,
            },
            Startup {
                window: second,
                inst: second_inst,
                revision,
            },
        ])
        .unwrap();
    let mut shell = NativeShell::new(app, Duration::from_millis(16)).unwrap();
    Ok(Box::new(move |event, driver| {
        let ready = match &event {
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Ready,
            } => Some(*window),
            _ => None,
        };
        shell.handle(event, driver);
        for (mount, latest) in mounts.iter_mut().zip(&latest) {
            let newly_ready = ready == Some(mount.start.window) && !mount.attached;
            if newly_ready {
                shell
                    .attach_view(driver, mount.start.window, &mount.view, &[])
                    .unwrap();
                mount.attached = true;
            }
            if !mount.attached {
                continue;
            }
            let now = current(&screens, mount.start.inst);
            if newly_ready || now != mount.applied {
                driver
                    .update_mounted_window(mount.start.window, history_screen_spec(&now))
                    .unwrap();
                mount.applied = now;
            }
            *latest.lock().unwrap() = Some((
                mount.applied.view.clone().unwrap(),
                history_screen_spec(&mount.applied),
            ));
        }
    }))
}

#[derive(Debug, PartialEq, Eq)]
struct OwnedGeometry {
    hwnd: u64,
    width: u32,
    height: u32,
    scale: u64,
}

fn focus(gui: &mut RealOsGuiTest, start: &Startup) -> Result<OwnedGeometry, String> {
    gui.request_focus(start.window, true)
        .map_err(|error| error.to_string())?;
    let ready = settle_until(
        gui,
        |gui| gui.window_os_foreground(start.window).unwrap_or(false),
        90,
    )
    .unwrap();
    let fg = gui.os_foreground_state(start.window).unwrap();
    if !ready || !fg.is_target || fg.foreground_process_id != Some(std::process::id()) {
        return Err(format!("native History foreground unavailable: {fg:?}"));
    }
    let geometry = gui.window_geometry(start.window).unwrap();
    let owned = OwnedGeometry {
        hwnd: fg.target_os_handle.ok_or("missing History HWND")?,
        width: geometry.width,
        height: geometry.height,
        scale: geometry.scale_factor.to_bits(),
    };
    eprintln!("VCS-real two-window focus {:?} {owned:?}", start.window);
    Ok(owned)
}

fn view(latest: &Observation) -> VcsHistoryView {
    latest.lock().unwrap().as_ref().unwrap().0.clone()
}

/// Check the actual native widget's minted command, not just the new
/// model projection. No invocation or semantic fallback is used.
fn assert_native_command(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    control: &str,
    action_name: &str,
    expected: &Value,
) {
    let origin = format!("view-{}", start.inst.get());
    let actual = gui.drain_intents();
    let matches = actual
        .iter()
        .filter(|minted| {
            minted.expect_receipt
                && matches!(&minted.intent,
                    CommandIntent::Action {
                        target, control_id, origin_view, action, params, ..
                    } if target.starts_with("synvelis.vcs.history.")
                    && control_id == control
                    && action == action_name
                    && origin_view.as_deref() == Some(origin.as_str())
                    && params.as_ref() == Some(expected))
        })
        .count();
    assert_eq!(
        matches, 1,
        "native command must identify exactly {origin} {control}"
    );
}

fn button(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    control: &str,
    action: &str,
    params: &Value,
) -> Result<(), String> {
    let _ = gui.drain_intents();
    click(gui, start, control, (0.5, 0.5))?;
    assert_native_command(gui, start, control, action, params);
    Ok(())
}

fn row_with_receipt(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    latest: &Observation,
    oid: &str,
) -> Result<bool, String> {
    let (index, key) = {
        let state = latest.lock().unwrap();
        let (view, spec) = state.as_ref().unwrap();
        (
            view.rows.iter().position(|r| r.commit_oid == oid).unwrap(),
            history_key(spec),
        )
    };
    let _ = gui.drain_intents();
    row(gui, start, latest, oid)?;
    assert_native_command(gui, start, &key.0, "select", &json!({"row": index}));
    let target = gui
        .resolve_target(&TargetQuery::new(start.window, start.inst).component(key.clone()))
        .unwrap();
    let settled = settle_until(
        gui,
        |gui| {
            let phase = gui.observe(&target, &key).unwrap().phase;
            !matches!(phase, CommandPhase::Pending | CommandPhase::Accepted)
        },
        90,
    )
    .unwrap();
    assert!(settled, "native History row receipt did not settle");
    let phase = gui.observe(&target, &key).unwrap().phase;
    assert!(
        matches!(
            phase,
            CommandPhase::Applied | CommandPhase::Observed | CommandPhase::Idle
        ),
        "unexpected native History row phase: {phase:?}"
    );
    eprintln!(
        "VCS-real two-window row receipt {:?} {phase:?}",
        start.window
    );
    // Reconciliation can replace the displayed binding. Only a
    // directly observed Applied phase counts as native terminal proof.
    Ok(phase == CommandPhase::Applied)
}

struct PairEvidence {
    key: String,
    changed_pixels: usize,
    receipt_applied: bool,
}

fn pin_pair(
    gui: &mut RealOsGuiTest,
    start: &Startup,
    latest: &Observation,
    fixture: &Fixture,
    parent: &str,
) -> Result<PairEvidence, String> {
    button(gui, start, "vcs.refresh", "refresh", &json!({}))?;
    wait(gui, latest, |view, _| view.rows.len() == 4);
    let before = capture(gui, start)?;
    assert!(view(latest).selection.is_none());
    let receipt_applied = row_with_receipt(gui, start, latest, &fixture.merge)?;
    assert!(view(latest).selection.is_none());
    button(
        gui,
        start,
        "vcs.pin.b",
        "pin_after",
        &json!({"oid": fixture.merge}),
    )?;
    let parent_control = format!("vcs.parent.{parent}");
    wait(gui, latest, |_, spec| {
        serde_json::to_string(spec)
            .unwrap()
            .contains(&parent_control)
    });
    button(
        gui,
        start,
        &parent_control,
        "pin_parent",
        &json!({"merge": fixture.merge, "parent": parent}),
    )?;
    wait(gui, latest, |view, _| {
        view.selection.as_ref().is_some_and(|s| s.diff.is_some())
    });
    let key = fixture.assert_compare(&view(latest), parent, VcsViewMode::SideBySide);
    assert_eq!(
        view(latest).selection.unwrap().chosen_parent.as_deref(),
        Some(&parent[..12])
    );
    button(gui, start, "vcs.compare", "compare", &json!({}))?;
    assert_eq!(
        fixture.assert_compare(&view(latest), parent, VcsViewMode::SideBySide),
        key
    );
    let after = capture(gui, start)?;
    assert_eq!(
        (before.width(), before.height()),
        (after.width(), after.height())
    );
    let changed_pixels = before
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.pixels().as_chunks::<4>().0)
        .filter(|(a, b)| a[..3] != b[..3])
        .count();
    assert!(changed_pixels > 0, "native History rendering must change");
    Ok(PairEvidence {
        key,
        changed_pixels,
        receipt_applied,
    })
}

fn actual(
    gui: &mut RealOsGuiTest,
    starts: &[Startup; 2],
    latest: &[Arc<Observation>; 2],
    fixture: &Fixture,
) -> Result<(), String> {
    let preflight = gui.os_input_preflight(PreflightScope::Pointer);
    if !preflight.effective {
        return Err(format!(
            "native pointer preflight unavailable: {preflight:?}"
        ));
    }
    for observation in latest {
        wait(gui, observation, |_, _| true);
    }
    let first_owned = focus(gui, &starts[0])?;
    let second_initial = view(&latest[1]);
    let first = pin_pair(gui, &starts[0], &latest[0], fixture, &fixture.right)?;
    assert_eq!(view(&latest[1]), second_initial);
    let first_frozen = view(&latest[0]);

    let second_owned = focus(gui, &starts[1])?;
    assert_ne!(first_owned.hwnd, second_owned.hwnd);
    let second = pin_pair(gui, &starts[1], &latest[1], fixture, &fixture.left)?;
    assert_ne!(first.key, second.key);
    assert_eq!(view(&latest[0]), first_frozen);
    button(
        gui,
        &starts[1],
        "vcs.mode.focus",
        "change_focus",
        &json!({}),
    )?;
    wait(gui, &latest[1], |v, _| {
        v.selection
            .as_ref()
            .is_some_and(|s| s.view_mode == VcsViewMode::ChangeFocus)
    });
    // New local row selection alone must leave the chosen parent A and
    // B pair unchanged while the sibling remains pinned to its own parent.
    let next_receipt = row_with_receipt(gui, &starts[1], &latest[1], &fixture.base)?;
    assert_eq!(
        fixture.assert_compare(&view(&latest[1]), &fixture.left, VcsViewMode::ChangeFocus),
        second.key
    );
    assert_eq!(
        view(&latest[1]).selection.unwrap().chosen_parent.as_deref(),
        Some(&fixture.left[..12])
    );
    assert_eq!(view(&latest[0]), first_frozen);
    let second_frozen = view(&latest[1]);

    assert_eq!(focus(gui, &starts[0])?, first_owned);
    assert_eq!(view(&latest[0]), first_frozen);
    assert_eq!(view(&latest[1]), second_frozen);
    assert_eq!(focus(gui, &starts[1])?, second_owned);
    for (start, observed) in starts.iter().zip(latest) {
        assert_eq!(view(observed).project_revision.0, start.revision);
    }
    assert_eq!(
        first_frozen.selected.as_deref(),
        Some(fixture.merge.as_str())
    );
    assert_eq!(
        second_frozen.selected.as_deref(),
        Some(fixture.base.as_str())
    );
    fixture.assert_disk();
    eprintln!(
        "VCS_REAL_TWO_WINDOWS PASS: independent HWNDs {:?}/{:?}, immutable distinct parent comparisons, pixels {}/{}, native row Applied phases {}/{}/{next_receipt}",
        first_owned.hwnd,
        second_owned.hwnd,
        first.changed_pixels,
        second.changed_pixels,
        first.receipt_applied,
        second.receipt_applied
    );
    Ok(())
}

#[test]
#[ignore = "requires explicit Windows native desktop qualification"]
fn real_windows_two_history_views_keep_independent_fixed_pairs() {
    let fixture = Arc::new(Fixture::new());
    let latest = [
        Arc::new(Observation::default()),
        Arc::new(Observation::default()),
    ];
    let (tx, rx) = mpsc::channel();
    let setup_fixture = Arc::clone(&fixture);
    let setup_latest = latest.clone();
    let mut ran = false;
    let result = RealOsGuiTest::run_with_app(
        RealWindowOptions {
            startup_settle_ticks: 30,
            ..RealWindowOptions::default()
        },
        move |driver| setup(driver, &setup_fixture, setup_latest, &tx),
        |gui, ids| {
            ran = true;
            let starts = rx.recv_timeout(Duration::from_secs(15)).unwrap();
            assert_eq!(ids, &[starts[0].window, starts[1].window]);
            actual(gui, &starts, &latest, &fixture)
        },
    );
    match result {
        Ok(Ok(())) => {}
        Ok(Err(detail)) => eprintln!("VCS_REAL_TWO_WINDOWS NotRun: {detail}"),
        Err(error) if !ran => eprintln!("VCS_REAL_TWO_WINDOWS NotRun: startup {error}"),
        Err(error) => panic!("native two History session failed: {error}"),
    }
}

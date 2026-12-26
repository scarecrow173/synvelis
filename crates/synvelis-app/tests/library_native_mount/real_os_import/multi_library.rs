//! Distinct actual Library windows; the second is opened by the product.

use std::fs;
use std::sync::Mutex;

use ruviform_ui::WindowId;
use ruviform_ui::dock::ViewInstanceId;
use ruviform_ui::view::{CellValue, ComponentKey, ComponentSpec, TableSpec, ViewSpec};
use ruviform_ui_gpui::os_input::PreflightScope;
use ruviform_ui_gpui::{CaptureRect, RealOsGuiTest};
use ruviform_ui_test::golden::RgbaImage;
use ruviform_ui_test::{SemanticGuiTest, TargetQuery, settle_until};
use synvelis_workspace::LibraryJobWire;

use super::uia_tabs::{Page, select_page, selected};
use super::{
    Applied, Completion, Startup, browse_select, capture, click, committed, component, label,
    pin_selected, require_client, run_case, save_actual, wait_applied,
};
use crate::local_widget_fixture::Fixture;

pub(super) fn open_second(
    gui: &mut RealOsGuiTest,
    startup: &Startup,
    observation: &Mutex<Applied>,
) -> Result<(WindowId, ViewInstanceId), String> {
    click(
        gui,
        startup.library,
        startup.view,
        "library.window.open",
        (0.5, 0.5),
    )?;
    let ready = settle_until(
        gui,
        |_| {
            let observation = observation.lock().unwrap();
            observation.ready && observation.libraries.len() == 2
        },
        90,
    )
    .unwrap();
    assert!(ready, "product opened and attached the second Library");
    let (second, second_view) = {
        let observation = observation.lock().unwrap();
        let (&second, mounted) = observation
            .libraries
            .iter()
            .find(|(window, _)| **window != startup.library)
            .expect("actual second product-owned Library");
        (second, mounted.view)
    };
    assert_ne!(second_view, startup.view);
    assert_ne!(second, startup.main);
    let ids = gui.windows();
    assert_eq!(ids.len(), 3);
    assert!(ids.contains(&second) && ids.contains(&startup.library) && ids.contains(&startup.main));
    eprintln!(
        "ALIB-real multi actual window IDs {:?}; Library view identities {} and {}",
        ids, startup.view, second_view
    );
    Ok((second, second_view))
}

pub(super) fn first_selected_and_pinned(spec: &ViewSpec) -> bool {
    label(spec, "library.detail.selected") == Some("selected: selected.wav")
        && label(spec, "library.detail.pin")
            .is_some_and(|s| s.starts_with("pin: conditional-strong "))
}

pub(super) fn second_selected_only(spec: &ViewSpec) -> bool {
    label(spec, "library.detail.selected") == Some("selected: other.wav")
        && label(spec, "library.detail.pin") == Some("pin: idle")
        && label(spec, "library.import.state") == Some("import: idle")
}

pub(super) fn job_table(spec: &ViewSpec) -> Option<&TableSpec> {
    let ComponentSpec::Table(table) = component(&spec.root, "library.jobs.table")? else {
        return None;
    };
    Some(table)
}

fn text_at(row: &[Option<CellValue>], index: usize) -> Option<String> {
    row.get(index)?.as_ref().map(ToString::to_string)
}

pub(super) fn one_committed_row(spec: &ViewSpec, job: &LibraryJobWire) -> bool {
    let Some(table) = job_table(spec) else {
        return false;
    };
    if table.rows.len() != 1 {
        return false;
    }
    let row = &table.rows[0];
    text_at(row, 0).as_deref() == Some(job.job_key.as_str())
        && text_at(row, 3).as_deref() == Some("done")
        && text_at(row, 6).is_some_and(|terminal| terminal.starts_with("committed-live "))
}

pub(super) fn identical_job_rows(observation: &Mutex<Applied>, first: WindowId, second: WindowId) {
    let view = observation.lock().unwrap();
    let first = job_table(&view.libraries[&first].spec).unwrap();
    let second = job_table(&view.libraries[&second].spec).unwrap();
    assert_eq!(
        first.rows, second.rows,
        "same actual mounted current job rows"
    );
}

fn table_rect(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
) -> Result<CaptureRect, String> {
    gui.settle().unwrap();
    let key = ComponentKey::from("library.jobs.table");
    let target = gui
        .resolve_target(&TargetQuery::new(window, view).component(key.clone()))
        .unwrap();
    let painted = gui.painted_component(&target, &key).unwrap();
    if !painted.visible {
        return Err(format!(
            "native jobs table not painted in {window}: {painted:?}"
        ));
    }
    let bounds = painted
        .bounds
        .ok_or_else(|| format!("native jobs table lacks actual bounds in {window}"))?;
    eprintln!(
        "ALIB-real multi jobs {window} actual bounds {:?}",
        bounds.capture_physical
    );
    Ok(bounds.capture_physical)
}

fn changed_table_pixels(
    before: &RgbaImage,
    after: &RgbaImage,
    rect: CaptureRect,
    window: WindowId,
) -> Result<usize, String> {
    assert_eq!(
        (before.width(), before.height()),
        (after.width(), after.height())
    );
    let right = rect.x + rect.width;
    let bottom = rect.y + rect.height;
    if rect.x < 0.0
        || rect.y < 0.0
        || rect.width <= 0.0
        || rect.height <= 0.0
        || right > f64::from(after.width())
        || bottom > f64::from(after.height())
    {
        return Err(format!(
            "native jobs region in {window} clipped by actual client {}x{}: {rect:?}",
            after.width(),
            after.height(),
        ));
    }
    let mut observed = 0;
    let mut changed = 0;
    for y in 0..after.height() {
        let cy = f64::from(y) + 0.5;
        if cy < rect.y || cy >= bottom {
            continue;
        }
        for x in 0..after.width() {
            let cx = f64::from(x) + 0.5;
            if cx < rect.x || cx >= right {
                continue;
            }
            observed += 1;
            if before.pixel(x, y).unwrap()[..3] != after.pixel(x, y).unwrap()[..3] {
                changed += 1;
            }
        }
    }
    if observed == 0 {
        return Err(format!(
            "native jobs region in {window} has no actual observed pixels"
        ));
    }
    assert!(
        changed > 0,
        "actual visible jobs-table pixels did not change in {window}"
    );
    eprintln!("ALIB-real multi jobs {window}: {changed}/{observed} actual RGB pixels changed");
    Ok(changed)
}

pub(super) fn visual_job_delta(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
    before: &RgbaImage,
) -> Result<usize, String> {
    select_page(gui, window, view, Page::Jobs)?;
    let after = capture(gui, window, view)?;
    let rect = table_rect(gui, window, view)?;
    changed_table_pixels(before, &after, rect, window)
}

pub(super) fn before_jobs(
    gui: &mut RealOsGuiTest,
    window: WindowId,
    view: ViewInstanceId,
) -> Result<RgbaImage, String> {
    select_page(gui, window, view, Page::Jobs)?;
    let image = capture(gui, window, view)?;
    let rect = table_rect(gui, window, view)?;
    if rect.x < 0.0
        || rect.y < 0.0
        || rect.width <= 0.0
        || rect.height <= 0.0
        || rect.x + rect.width > f64::from(image.width())
        || rect.y + rect.height > f64::from(image.height())
    {
        return Err(format!("empty Jobs table is clipped in {window}: {rect:?}"));
    }
    Ok(image)
}

fn visual_summary(
    first: Result<usize, String>,
    second: Result<usize, String>,
) -> (usize, Option<String>) {
    let mut details = Vec::new();
    let mut changed = 0;
    for result in [first, second] {
        match result {
            Ok(count) => changed += count,
            Err(detail) => details.push(detail),
        }
    }
    let detail = (!details.is_empty()).then(|| details.join("; "));
    (changed, detail)
}

fn actual_multi_flow(
    gui: &mut RealOsGuiTest,
    startup: &Startup,
    observation: &Mutex<Applied>,
    fixture: &Fixture,
    digest: &str,
) -> Result<Completion, String> {
    let preflight = gui.os_input_preflight(PreflightScope::Pointer);
    if !preflight.effective {
        return Err(format!(
            "real OS pointer preflight ineffective: {preflight:?}"
        ));
    }
    wait_applied(gui, startup.library, observation, |_| true);
    require_client(gui, startup.library, (1000, 749))?;
    let initial_head = fs::read(fixture.project.join("HEAD")).unwrap();
    browse_select(
        gui,
        startup.library,
        startup.view,
        observation,
        "selected.wav",
        2,
    )?;
    pin_selected(gui, startup.library, startup.view, observation)?;
    let (second, second_view) = open_second(gui, startup, observation)?;
    require_client(gui, second, (1028, 720))?;
    browse_select(gui, second, second_view, observation, "other.wav", 2)?;
    wait_applied(gui, startup.library, observation, first_selected_and_pinned);
    wait_applied(gui, second, observation, second_selected_only);
    let second_before = before_jobs(gui, second, second_view)?;
    assert_eq!(selected(gui, startup.library, startup.view), 1);
    let first_before = before_jobs(gui, startup.library, startup.view)?;
    select_page(gui, startup.library, startup.view, Page::Details)?;
    assert_eq!(selected(gui, second, second_view), 2);
    click(
        gui,
        startup.library,
        startup.view,
        "library.import.submit",
        (0.5, 0.5),
    )?;
    let job = committed(gui, startup);
    wait_applied(gui, startup.library, observation, |spec| {
        first_selected_and_pinned(spec)
            && one_committed_row(spec, &job)
            && label(spec, "library.import.state")
                .is_some_and(|s| s.starts_with("import: committed-live "))
    });
    wait_applied(gui, second, observation, |spec| {
        second_selected_only(spec) && one_committed_row(spec, &job)
    });
    identical_job_rows(observation, startup.library, second);
    {
        let state = observation.lock().unwrap();
        let first = label(
            &state.libraries[&startup.library].spec,
            "library.jobs.summary",
        )
        .unwrap();
        let sibling = label(&state.libraries[&second].spec, "library.jobs.summary").unwrap();
        assert_eq!(first, sibling);
        assert!(first.contains("committed-live ") && first.contains("Save is separate"));
    }
    let first_delta = visual_job_delta(gui, startup.library, startup.view, &first_before);
    let second_delta = visual_job_delta(gui, second, second_view, &second_before);
    let (changed_pixels, visual_detail) = visual_summary(first_delta, second_delta);
    select_page(gui, second, second_view, Page::Details)?;
    assert_eq!(selected(gui, startup.library, startup.view), 2);
    wait_applied(gui, second, observation, second_selected_only);
    select_page(gui, second, second_view, Page::Jobs)?;
    save_actual(gui, startup, fixture, &initial_head, &job, digest)?;
    Ok(Completion {
        job,
        revision: startup.revision + 1,
        changed_pixels,
        visual_detail,
    })
}

#[test]
#[ignore = "requires explicit real Windows interactive desktop qualification"]
fn real_windows_two_library_widgets_keep_independent_selection_and_one_job() {
    run_case(Fixture::new(), actual_multi_flow, "ALIB_REAL_MULTI_LIBRARY");
}

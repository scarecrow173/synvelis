//! Real native tab/cancel/retry actions with a controlled test publication
//! gate. Local file bytes, service job ledger and Project store are real.

use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ruviform_ui::view::ComponentSpec;
use ruviform_ui_gpui::{RealOsGuiTest, os_input::PreflightScope};
use ruviform_ui_test::SemanticGuiTest;
use synvelis_workspace::{LibraryJobKind, LibraryJobState, LibraryJobTerminal, LibraryJobWire};

use crate::common::library::{Gate, GatePublisher};
use crate::local_widget_fixture::Fixture;

use super::multi_library::{
    before_jobs, first_selected_and_pinned, identical_job_rows, one_committed_row, open_second,
    second_selected_only, visual_job_delta,
};
use super::uia_tabs::{Page, select_page};
use super::{
    Applied, Completion, Startup, browse_select, click, component, label, pin_selected,
    require_client, run_case_with_publisher, save_actual, wait_applied,
};

struct ReleaseOnDrop(Arc<Gate>);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        self.0.open();
    }
}

fn wait_job(
    gui: &mut RealOsGuiTest,
    startup: &Startup,
    predicate: impl Fn(&LibraryJobWire) -> bool,
) -> LibraryJobWire {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        gui.settle().unwrap();
        let jobs = startup.jobs.lock().unwrap().snapshot();
        assert!(jobs.len() <= 1, "same identity must own one actual job");
        if let Some(job) = jobs.into_iter().next().filter(|job| predicate(job)) {
            return job;
        }
        assert!(Instant::now() < deadline, "actual job transition timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn cancel_from_sibling(
    gui: &mut RealOsGuiTest,
    startup: &Startup,
    observation: &Mutex<Applied>,
    second: ruviform_ui::WindowId,
    second_view: ruviform_ui::dock::ViewInstanceId,
) -> Result<LibraryJobWire, String> {
    let running = wait_job(gui, startup, |job| {
        job.state == LibraryJobState::Running && job.stage.as_deref() == Some("materializing")
    });
    assert_eq!(running.kind, LibraryJobKind::ImportSubmit);
    let cancel_key = format!("library.job.cancel.{}", running.job_key);
    for window in [startup.library, second] {
        wait_applied(gui, window, observation, |spec| {
            label(spec, "library.jobs.summary")
                .is_some_and(|s| s.contains("1 active / 1 total") && s.contains("materializing"))
                && matches!(
                    component(&spec.root, &cancel_key),
                    Some(ComponentSpec::Button(_))
                )
        });
    }
    identical_job_rows(observation, startup.library, second);
    select_page(gui, second, second_view, Page::Jobs)?;
    click(gui, second, second_view, &cancel_key, (0.5, 0.5))?;
    let cancelled = wait_job(gui, startup, |job| job.state == LibraryJobState::Done);
    assert_eq!(
        (cancelled.job_key.as_str(), cancelled.epoch),
        (running.job_key.as_str(), running.epoch)
    );
    assert!(matches!(
        cancelled.terminal.as_ref(),
        Some(LibraryJobTerminal::Cancelled {
            resumable: true,
            ..
        })
    ));
    wait_applied(gui, startup.library, observation, |spec| {
        label(spec, "library.import.state") == Some("import: cancelled")
    });
    wait_applied(gui, second, observation, |spec| {
        second_selected_only(spec) && component(&spec.root, &cancel_key).is_none()
    });
    eprintln!(
        "ALIB-real cross-window actual Cancel receipt: {:?}",
        cancelled.terminal
    );

    Ok(cancelled)
}

fn cancel_retry_flow(
    gui: &mut RealOsGuiTest,
    startup: &Startup,
    observation: &Mutex<Applied>,
    fixture: &Fixture,
    digest: &str,
    gate: Arc<Gate>,
) -> Result<Completion, String> {
    let release = ReleaseOnDrop(gate);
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
    let second_before = before_jobs(gui, second, second_view)?;
    let first_before = before_jobs(gui, startup.library, startup.view)?;
    select_page(gui, startup.library, startup.view, Page::Details)?;
    click(
        gui,
        startup.library,
        startup.view,
        "library.import.submit",
        (0.5, 0.5),
    )?;

    let cancelled = cancel_from_sibling(gui, startup, observation, second, second_view)?;
    assert_eq!(
        fs::read(fixture.project.join("HEAD")).unwrap(),
        initial_head
    );

    release.0.open();
    select_page(gui, startup.library, startup.view, Page::Details)?;
    click(
        gui,
        startup.library,
        startup.view,
        "library.import.retry",
        (0.5, 0.5),
    )?;
    let committed = wait_job(gui, startup, |job| {
        job.epoch > cancelled.epoch && job.state == LibraryJobState::Done
    });
    assert_eq!(committed.job_key, cancelled.job_key);
    assert_eq!(committed.kind, LibraryJobKind::ImportRetry);
    assert!(matches!(
        committed.terminal.as_ref(),
        Some(LibraryJobTerminal::CommittedLive { revision, reused: false, .. })
            if *revision == startup.revision + 1
    ));
    wait_applied(gui, startup.library, observation, |spec| {
        first_selected_and_pinned(spec) && one_committed_row(spec, &committed)
    });
    wait_applied(gui, second, observation, |spec| {
        second_selected_only(spec) && one_committed_row(spec, &committed)
    });
    identical_job_rows(observation, startup.library, second);
    let changed_pixels = visual_job_delta(gui, startup.library, startup.view, &first_before)?
        + visual_job_delta(gui, second, second_view, &second_before)?;
    save_actual(gui, startup, fixture, &initial_head, &committed, digest)?;
    Ok(Completion {
        job: committed,
        revision: startup.revision + 1,
        changed_pixels,
        visual_detail: None,
    })
}

#[test]
#[ignore = "requires explicit real Windows interactive desktop qualification"]
fn real_windows_jobs_tab_cancels_from_sibling_and_retries_in_owner() {
    let gate = Gate::new();
    let publisher = Arc::new(GatePublisher::new(Arc::clone(&gate)));
    run_case_with_publisher(
        Fixture::new(),
        Some(publisher),
        move |gui, startup, observation, fixture, digest| {
            cancel_retry_flow(gui, startup, observation, fixture, digest, gate)
        },
        "ALIB_REAL_JOB_CANCEL_RETRY",
    );
}

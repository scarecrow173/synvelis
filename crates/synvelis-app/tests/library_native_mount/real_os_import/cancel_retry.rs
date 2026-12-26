//! Actual controlled LocalFolder publish interruption through the
//! sibling Jobs page, followed by the owner's existing Retry widget.

use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ruviform_ui::WindowId;
use ruviform_ui_gpui::RealOsGuiTest;
use ruviform_ui_gpui::os_input::PreflightScope;
use ruviform_ui_test::SemanticGuiTest;
use synvelis_workspace::{LibraryJobKind, LibraryJobState, LibraryJobTerminal, LibraryJobWire};

use super::{
    Applied, Completion, Startup, browse_select, capture, click, component, focus, label,
    pin_selected, run_case_with_app, save_actual, uia_tabs, wait_applied,
};
use super::multi_library::{identical_job_rows, open_second, visual_job_delta};
use crate::common::library::{Gate, GatePublisher};
use crate::local_widget_fixture::Fixture;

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
        assert!(jobs.len() <= 1);
        if let Some(job) = jobs.into_iter().next().filter(&predicate) {
            return job;
        }
        assert!(Instant::now() < deadline, "bounded actual job stage not reached");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn assert_summary(observation: &Mutex<Applied>, first: WindowId, second: WindowId) {
    let current = observation.lock().unwrap();
    let first = label(&current.libraries[&first].spec, "library.jobs.summary").unwrap();
    let second = label(&current.libraries[&second].spec, "library.jobs.summary").unwrap();
    assert_eq!(first, second);
}

fn flow(gui: &mut RealOsGuiTest, startup: &Startup, observation: &Mutex<Applied>,
    fixture: &Fixture, digest: &str, gate: &Gate) -> Result<Completion, String> {
    let preflight = gui.os_input_preflight(PreflightScope::Pointer);
    if !preflight.effective {
        return Err(format!("actual pointer preflight unavailable: {preflight:?}"));
    }
    let initial_head = fs::read(fixture.project.join("HEAD")).unwrap();
    uia_tabs::require_client(gui, startup.library, (1000, 749))?;
    wait_applied(gui, startup.library, observation, |_| true);
    browse_select(gui, startup.library, startup.view, observation, "selected.wav", 2)?;
    pin_selected(gui, startup.library, startup.view, observation)?;
    let (second, second_view) = open_second(gui, startup, observation)?;
    uia_tabs::require_client(gui, second, (1028, 720))?;
    browse_select(gui, second, second_view, observation, "other.wav", 2)?;
    focus(gui, second)?;
    uia_tabs::select(gui, second, second_view, 2)?;
    let before = capture(gui, second, second_view)?;
    focus(gui, startup.library)?;
    click(gui, startup.library, startup.view, "library.import.submit", (0.5, 0.5))?;
    let parked = wait_job(gui, startup, |j| j.stage.as_deref() == Some("materializing"));
    assert_eq!(parked.view, startup.view.to_string());
    let cancel_key = format!("library.job.cancel.{}", parked.job_key);
    wait_applied(gui, startup.library, observation, |spec| component(&spec.root, &cancel_key).is_some());
    wait_applied(gui, second, observation, |spec| component(&spec.root, &cancel_key).is_some());
    assert_summary(observation, startup.library, second);
    focus(gui, second)?;
    click(gui, second, second_view, &cancel_key, (0.5, 0.5))?;
    let cancelled = wait_job(gui, startup, |j| matches!(j.terminal, Some(LibraryJobTerminal::Cancelled { resumable: true, .. })));
    assert_eq!(cancelled.epoch, parked.epoch);
    wait_applied(gui, startup.library, observation, |spec| component(&spec.root, &cancel_key).is_none()
        && label(spec, "library.import.state") == Some("import: cancelled"));
    assert_eq!(fs::read(fixture.project.join("HEAD")).unwrap(), initial_head);
    gate.open();
    focus(gui, startup.library)?;
    click(gui, startup.library, startup.view, "library.import.retry", (0.5, 0.5))?;
    let job = wait_job(gui, startup, |j| j.state == LibraryJobState::Done && j.epoch > parked.epoch);
    assert_eq!(job.kind, LibraryJobKind::ImportRetry);
    assert_eq!(job.job_key, parked.job_key);
    assert!(matches!(job.terminal, Some(LibraryJobTerminal::CommittedLive { revision, reused: false, .. }) if revision == startup.revision + 1));
    for window in [startup.library, second] {
        wait_applied(gui, window, observation, |spec| label(spec, "library.jobs.summary").is_some_and(|s| s.contains("committed-live") && s.contains("Save is separate")));
    }
    identical_job_rows(observation, startup.library, second);
    assert_summary(observation, startup.library, second);
    let changed_pixels = visual_job_delta(gui, second, second_view, &before)?;
    uia_tabs::select(gui, second, second_view, 1)?;
    wait_applied(gui, second, observation, |spec| label(spec, "library.detail.selected") == Some("selected: other.wav")
        && label(spec, "library.detail.pin") == Some("pin: idle"));
    save_actual(gui, startup, fixture, &initial_head, &job, digest)?;
    Ok(Completion { job, revision: startup.revision + 1, changed_pixels, visual_detail: None })
}

#[test]
#[ignore = "requires explicit real Windows interactive desktop qualification"]
fn real_windows_jobs_tab_cancels_from_sibling_and_retries_in_owner() {
    let gate = Gate::new();
    let release = ReleaseOnDrop(Arc::clone(&gate));
    let setup_gate = Arc::clone(&gate);
    run_case_with_app(Fixture::new(),
        move |fixture| fixture.app_with_publisher(Arc::new(GatePublisher::new(setup_gate))),
        |gui, startup, observation, fixture, digest| flow(gui, startup, observation, fixture, digest, &gate),
        "ALIB_REAL_JOB_CANCEL_RETRY");
    drop(release);
}

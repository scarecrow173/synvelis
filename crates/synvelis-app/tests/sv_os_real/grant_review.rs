//! Finite Windows case for SV-OS. The real driver injects OS button clicks.
//! UI Automation locates the explicit Confirm control in the native dialog.
#[path = "../common/gateway_review.rs"]
mod fixture;
#[path = "../common/local_note.rs"]
mod local_note;

use std::{
    os::windows::process::CommandExt,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use fixture::{Observed, expected_project, observe};
use ruviform_ui::{
    DriverEvent, LogicalSize, UiError, WindowDriver, WindowId, WindowLifecycle, WindowSpec,
    view::ComponentKey,
};
use ruviform_ui_gpui::{
    GpuiDriver, RealOsGuiTest, RealWindowOptions, ViewMount, ViewMountPin,
    os_input::{self, PreflightScope},
};
use ruviform_ui_test::{
    CaptureOutcome, CaseId, ScenarioCapability, ScenarioId, ScenarioReport, ScenarioTarget,
    ScenarioVerdict, SemanticGuiTest, TargetQuery, VisualGuiTest, settle_until,
};
use serde_json::json;
use synvelis_app::{
    NativeShell, main_view_id, main_view_instance, main_view_targets, mount_main_view,
};
use synvelis_gateway::{ApprovalStatus, CommitOutcome, CommitReceipt, RetryOutcome};
use synvelis_project::SourceId;

struct Trace {
    pin: Option<ViewMountPin>,
    source: SourceId,
    digest: String,
    before: Observed,
    approved: Option<Observed>,
    committed: Option<(Observed, CommitReceipt)>,
}

type Shared = Arc<Mutex<Option<Trace>>>;
type Handler = Box<dyn FnMut(DriverEvent, &mut dyn WindowDriver)>;

fn setup(driver: &mut GpuiDriver, trace: Shared) -> Result<Handler, UiError> {
    let (app, review, evidence) = local_note::provision();
    let host = mount_main_view(
        &app.attach_epoch_allocator(),
        &app.main_screen_cell().borrow(),
    )?;
    let stamp = (host.view_id(), host.attach_epoch(), host.generation());
    let main = driver.create_view_window(
        &WindowSpec {
            title: "Synvelis Grant Review Test".into(),
            logical_size: LogicalSize::new(1152, 768),
            ..WindowSpec::default()
        },
        ViewMount { host, theme: None },
    )?;
    let picture = app.picture_output();
    *trace.lock().unwrap() = Some(Trace {
        pin: None,
        digest: review.surface().digest().as_str().to_owned(),
        source: evidence.source,
        before: observe(app.workspace().session(), evidence.root.path()),
        approved: None,
        committed: None,
    });
    let mut shell = NativeShell::new(app, Duration::from_millis(16))?;
    shell.install_picture_mount(
        driver.clone(),
        ViewMountPin::new(main, stamp.0, stamp.1, stamp.2),
        picture,
    );
    shell.install_gateway_review_host(driver.clone());
    shell.set_gateway_review(Some(review));
    Ok(Box::new(move |event, driver| {
        let ready = matches!(&event, DriverEvent::Windowed { window, event: WindowLifecycle::Ready } if *window == main);
        shell.handle(event, driver);
        if ready {
            shell
                .attach_view(driver, main, &main_view_id(), &main_view_targets())
                .unwrap();
        }
        let Some(pin) = shell.gateway_review_pin() else {
            return;
        };
        let mut trace = trace.lock().unwrap();
        let state = trace.as_mut().unwrap();
        state.pin = Some(pin);
        if state.committed.is_some() {
            return;
        }
        let proposal = evidence.proposals.view(&evidence.proposal).unwrap();
        let read = || {
            shell
                .inspect_workspace(|workspace| observe(workspace.session(), evidence.root.path()))
                .unwrap()
        };
        if state.approved.is_none()
            && proposal
                .approval
                .is_some_and(|a| a.status == ApprovalStatus::Granted)
        {
            state.approved = Some(read());
        }
        if let Some(apply) = proposal.apply
            && let RetryOutcome::Settled(CommitOutcome::Committed(receipt)) =
                evidence.gate.reconcile(apply.operation)
        {
            state.committed = Some((read(), receipt));
        }
    }))
}

fn click(gui: &mut RealOsGuiTest, target: &ScenarioTarget, name: &str) {
    gui.request_focus(target.window, true).unwrap();
    let key = ComponentKey::from(name);
    assert!(
        settle_until(
            gui,
            |ui| {
                ui.window_os_foreground(target.window).unwrap()
                    && ui
                        .painted_component(target, &key)
                        .is_ok_and(|c| c.visible && c.enabled && c.bounds.is_some())
            },
            150
        )
        .unwrap(),
        "no focused, painted button {name}"
    );
    let focus = gui.os_foreground_state(target.window).unwrap();
    assert!(focus.is_target && focus.foreground_process_id == Some(std::process::id()));
    let steps = super::inject_button_pointer(gui, target, &key).unwrap();
    eprintln!(
        "SV1146 {name} {target:?} {focus:?} {}",
        super::ops_json(&steps)
    );
    assert!(super::first_non_injected(&steps).is_none() && steps.len() == 3);
    gui.settle().unwrap();
}

fn answer(gui: &RealOsGuiTest, window: WindowId, digest: &str) {
    let owner = gui
        .os_foreground_state(window)
        .unwrap()
        .target_os_handle
        .unwrap();
    let response = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("confirm_grant_review.ps1"),
        ])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .env("REVIEW_TEST_PID", std::process::id().to_string())
        .env("REVIEW_TEST_OWNER", owner.to_string())
        .env("REVIEW_TEST_DIGEST", digest)
        .output()
        .unwrap();
    assert!(
        response.status.success(),
        "native prompt: {}",
        String::from_utf8_lossy(&response.stderr)
    );
    let text = String::from_utf8(response.stdout).unwrap();
    let mut lines = text.lines();
    let dialog = lines.next().unwrap().parse::<u64>().unwrap();
    let x = lines.next().unwrap().parse::<i32>().unwrap();
    let y = lines.next().unwrap().parse::<i32>().unwrap();
    let foreground = || {
        let state = gui.os_foreground_state(window).unwrap();
        assert_eq!(state.foreground_os_handle, Some(dialog));
        assert_eq!(state.foreground_process_id, Some(std::process::id()));
    };
    foreground();
    os_input::move_to(x, y).unwrap();
    assert_eq!(os_input::cursor_position().unwrap(), (x, y));
    foreground();
    os_input::mouse_down().unwrap();
    os_input::mouse_up().unwrap();
    eprintln!("SV1146 native Confirm owner={owner} dialog={dialog} at ({x},{y}) for {digest}");
}

fn capture(gui: &mut RealOsGuiTest, target: &ScenarioTarget, stage: &str, marker: &str) {
    for key in [
        "review.digest",
        "review.state",
        "review.publication",
        marker,
    ] {
        assert!(
            gui.observe(target, &ComponentKey::from(key))
                .unwrap()
                .mounted,
            "{stage}: {key}"
        );
    }
    let CaptureOutcome::Captured(image) = gui.capture_frame(target).unwrap() else {
        panic!("real window pixels unavailable at {stage}")
    };
    let meta = gui.last_capture_meta().unwrap();
    eprintln!("SV1146 {stage} {meta:?}");
    if let Some(file) = super::evidence_path() {
        let path = file.with_file_name(format!("grant-review-{stage}.png"));
        std::fs::write(path, image.to_png().unwrap()).unwrap();
    }
}

struct RestoreCursor((i32, i32));

impl Drop for RestoreCursor {
    fn drop(&mut self) {
        let _ = os_input::move_to(self.0.0, self.0.1);
    }
}

fn exercise(gui: &mut RealOsGuiTest, main: WindowId, trace: &Shared) -> ScenarioReport {
    let _cursor = RestoreCursor(os_input::cursor_position().unwrap());
    let input = gui.os_input_preflight(PreflightScope::Pointer);
    assert!(input.effective, "OS input unavailable: {input:?}");
    let launcher = gui
        .resolve_target(&TargetQuery::new(main, main_view_instance()))
        .unwrap();
    click(gui, &launcher, "project.grant-review");
    assert!(
        settle_until(
            gui,
            |_| trace.lock().unwrap().as_ref().unwrap().pin.is_some(),
            150
        )
        .unwrap()
    );
    let (pin, digest) = {
        let state = trace.lock().unwrap();
        let state = state.as_ref().unwrap();
        (state.pin.unwrap(), state.digest.clone())
    };
    let target = ScenarioTarget {
        window: pin.window,
        view: pin.view,
        attach_epoch: pin.attach_epoch,
        generation: pin.generation,
        component: None,
    };
    assert!(
        settle_until(
            gui,
            |ui| ui
                .painted_component(&target, &ComponentKey::from("review.approve"))
                .is_ok_and(|c| c.visible),
            150
        )
        .unwrap()
    );
    capture(gui, &target, "proposal", "review.approve");
    click(gui, &target, "review.approve");
    assert!(trace.lock().unwrap().as_ref().unwrap().approved.is_none());
    answer(gui, target.window, &digest);
    assert!(
        settle_until(
            gui,
            |_| trace.lock().unwrap().as_ref().unwrap().approved.is_some(),
            150
        )
        .unwrap()
    );
    {
        let state = trace.lock().unwrap();
        let state = state.as_ref().unwrap();
        assert_eq!(state.approved.as_ref(), Some(&state.before));
        assert!(state.committed.is_none());
    }
    capture(gui, &target, "approved", "review.approval");
    click(gui, &target, "review.apply");
    assert!(
        settle_until(
            gui,
            |ui| {
                ui.painted_component(&target, &ComponentKey::from("review.undo"))
                    .is_ok_and(|c| c.visible)
                    && trace.lock().unwrap().as_ref().unwrap().committed.is_some()
            },
            150
        )
        .unwrap()
    );
    capture(gui, &target, "committed", "review.operation");
    let state = trace.lock().unwrap();
    let state = state.as_ref().unwrap();
    assert_eq!(state.pin, Some(pin));
    verify_receipt(state, &digest);
    report(gui, state, launcher, target)
}

fn verify_receipt(state: &Trace, digest: &str) {
    let (after, receipt) = state.committed.as_ref().unwrap();
    assert_eq!(
        after.project,
        expected_project(&state.before.project, state.source)
    );
    assert_eq!(after.saved, state.before.saved);
    assert_eq!(after.head, state.before.head);
    assert_eq!(
        after.history.as_slice(),
        std::slice::from_ref(&state.before.project)
    );
    let [(seq, record)] = after.commits.as_slice() else {
        panic!("expected one journal record")
    };
    assert_eq!(receipt.operation, record.operation);
    assert_eq!(receipt.proposal, record.proposal);
    assert_eq!(record.digest.as_deref(), Some(digest));
    assert_eq!(receipt.commit.raw(), u128::from(*seq));
    assert_eq!(receipt.base_revision, state.before.revision);
    assert_eq!(receipt.revision, after.revision);
    assert_eq!(receipt.journal_seq, *seq);
    eprintln!(
        "SV1146 compare window with actual receipt: operation {} commit {} revision {} -> {} sequence {}",
        receipt.operation.unwrap().to_tagged(),
        receipt.commit.to_tagged(),
        receipt.base_revision.0,
        receipt.revision.0,
        seq
    );
}

fn report(
    gui: &RealOsGuiTest,
    state: &Trace,
    launcher: ScenarioTarget,
    target: ScenarioTarget,
) -> ScenarioReport {
    let (after, receipt) = state.committed.as_ref().unwrap();
    let mut report = ScenarioReport::new(
        super::sv_os_run_id(),
        ScenarioId::new("sv-os.grant-review"),
        Some(CaseId::new("SV1146-confirm-apply")),
        gui.driver(),
    );
    report.required = [
        ScenarioCapability::RealOsPointerOrKeyboard,
        ScenarioCapability::VisualCapture,
    ]
    .into();
    report.capabilities = gui.capabilities();
    assert!(report.required.is_subset(&report.capabilities));
    report.environment = Some(json!({
        "environment_kind": "real-window", "os": std::env::consts::OS, "input": "SendInput"
    }));
    report.expected = Some(json!({
        "digest": state.digest, "base_revision": state.before.revision.0, "commits": 1,
    }));
    report.observed = Some(json!({
        "window": target.window.to_string(), "view": target.view.get(),
        "attach_epoch": target.attach_epoch.get(), "generation": target.generation,
        "digest": after.commits[0].1.digest, "commits": after.commits.len(),
        "operation": receipt.operation.unwrap().to_tagged(), "commit": receipt.commit.to_tagged(),
        "revision": receipt.revision.0, "journal_seq": receipt.journal_seq, "saved": after.saved.revision.0,
    }));
    report.targets = vec![launcher, target];
    report.evidence = ["proposal", "approved", "committed"]
        .map(|stage| format!("grant-review-{stage}.png"))
        .into();
    report.detail = Some("Real input, mounted receipt fields, gate and journal verified. Compare the captured text with the observed receipt separately.".into());
    report.verdict = ScenarioVerdict::Pass;
    report
}

#[test]
#[ignore = "interactive Windows desktop, SendInput and native UI Automation dialog"]
fn windows_confirms_then_applies_one_mounted_note() {
    let trace = Shared::default();
    let setup_trace = trace.clone();
    let report = RealOsGuiTest::run_with_app(
        RealWindowOptions::default(),
        move |driver| setup(driver, setup_trace),
        |gui, windows| {
            let [main] = windows else {
                panic!("expected one product window")
            };
            exercise(gui, *main, &trace)
        },
    )
    .expect("real OS Grant Review");
    super::write_evidence(
        &[report],
        &json!({"preflight":"ready","case":"SV1146-confirm-apply"}),
    );
}

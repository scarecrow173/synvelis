//! Exercise both sides of the real child ABI barrier. Process and state
//! gates are enabled only in the isolated libtest process below.
use super::*;
use ruviform_plugin_host::{QuiescedCaptureError, QuiescedReadAbort};
use std::{fs, path::Path, sync::atomic::AtomicBool};

fn verify_save_timeout(f: &mut ProjectFixture, dir: &Path) -> Vst3PresetPreview {
    let engine = f.app.routing_engine.clone().unwrap();
    // The real fixture gates only its first process call per instance.
    // Bypass that barrier for the original instance and hold its Save.
    fs::write(dir.join("process-armed"), b"").unwrap();
    f.play();
    let preview = f.select();
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    let handle = active_preset_endpoint(&f.app, f.processor).1.handle;
    let token = engine.control_endpoint_detach_token(f.processor).unwrap();
    f.app.transport_set(false);
    fs::remove_file(dir.join("go")).unwrap();
    if dir.join("armed").exists() {
        fs::remove_file(dir.join("armed")).unwrap();
    }
    f.expect_retained(PRESET_SPAN, |f| {
        let result = f.apply(&preview);
        assert!(
            matches!(
                result,
                Err(Vst3PresetApplyError::QuiescedCapture(
                    QuiescedCaptureError::ReadPending {
                        cause: QuiescedReadAbort::Timeout
                    }
                ))
            ),
            "{result:?}"
        );
        assert_eq!(fs::read(dir.join("armed")).unwrap(), b"save");
        let retry = f.apply(&preview);
        assert!(
            matches!(
                retry,
                Err(Vst3PresetApplyError::Candidate(
                    Vst3PresetCandidateError::Selection(Vst3PresetPreviewError::Host(
                        HostError::StateOperationInProgress
                    ))
                ))
            ),
            "{retry:?}"
        );
        let mut host = host.borrow_mut();
        assert!(matches!(
            host.prepare_quiesced_state_capture(handle, token),
            Err(QuiescedCaptureError::PreviousReadPending)
        ));
        // PCM is compared only after the correlated read has retired.
        fs::write(dir.join("go"), b"").unwrap();
        wait_for(
            || match host.prepare_quiesced_state_capture(handle, token) {
                Ok(_) => true,
                Err(QuiescedCaptureError::PreviousReadPending) => false,
                other => panic!("unexpected recovery: {other:?}"),
            },
        );
    });
    assert!(!dir.join("stop-called").exists());
    assert!(!dir.join("deactivate-called").exists());
    preview
}

fn run_with_gates(dir: &Path) {
    let mut f = ProjectFixture::manual("barrier", PresetLayout::Distributed);
    let preview = verify_save_timeout(&mut f, dir);
    let engine = f.app.routing_engine.clone().unwrap();
    let host = f.app.plugin_state_capture.as_ref().unwrap().preset_host();
    // Adopt once, then hold the *new* instance's first ABI process call.
    // Undo uses the committed reference and needs no fresh selection.
    f.app.transport_set(false);
    let receipt = f.apply(&preview).unwrap();
    fs::remove_file(dir.join("process-armed")).unwrap();
    f.app.transport_set(true);
    let pending = engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(pending.frames, PRESET_BLOCK as u64);
    wait_for(|| dir.join("process-armed").is_file());
    f.app.transport_set(false);
    let handle = active_preset_endpoint(&f.app, f.processor).1.handle;
    let token = engine.control_endpoint_detach_token(f.processor).unwrap();
    assert_eq!(
        saved_ref_digest(&f.app, f.processor),
        receipt.adopted_digest
    );
    for name in ["stop-called", "deactivate-called"] {
        if dir.join(name).exists() {
            fs::remove_file(dir.join(name)).unwrap();
        }
    }
    // The Project save and BestEffort plugin-state read have separate
    // receipts. A blocked process must prevent the latter from starting.
    let saved = f.app.project_save().unwrap();
    assert_eq!(saved["saved"], true);
    let state = &saved["plugin_state"];
    assert_eq!(state["status"], "not_captured", "{state}");
    assert_eq!(state["not_captured_reason"], "process_pending");
    assert!(state["manifest_name"].is_null());
    f.expect_retained_at(2 * PRESET_SPAN + PRESET_BLOCK, 2 * PRESET_SPAN, 0.5, |f| {
        let counters = host.borrow().audio_counters(handle).unwrap();
        assert_eq!(counters.submitted_blocks, counters.completed_blocks + 1);
        let result = f
            .app
            .adopt_preset_history(synvelis_project::controller::PresetHistoryDirection::Undo);
        fs::write(dir.join("process-go"), b"").unwrap();
        assert!(
            matches!(
                result,
                Err(Vst3PresetApplyError::Candidate(
                    Vst3PresetCandidateError::Selection(Vst3PresetPreviewError::ProcessPending)
                ))
            ),
            "{result:?}"
        );
        let mut host = host.borrow_mut();
        let ticket = host.prepare_quiesced_state_capture(handle, token).unwrap();
        let recovered = host
            .capture_quiesced_state(
                handle,
                ticket,
                Duration::from_secs(5),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(recovered.bytes(), preset_blob(f.layout, 0.5));
        assert_eq!(recovered.proof().watermark().settled, 1);
    });
    assert!(!dir.join("stop-called").exists());
    assert!(!dir.join("deactivate-called").exists());
}

#[test]
#[ignore = "requires current-lock real VST3 runner and gated stateful"]
fn real_product_stop_refuses_in_flight_process_and_timed_out_state_read() {
    with_state_gate("stopped", "save", run_with_gates);
}

pub(super) fn with_state_gate(label: &str, phase: &str, run: impl FnOnce(&Path)) {
    const CHILD: &str = "SYNVELIS_STOPPED_CAPTURE_GATE_DIR";
    if let Some(dir) = std::env::var_os(CHILD) {
        let dir = Path::new(&dir);
        run(dir);
        fs::write(dir.join("verified"), b"").unwrap();
        return;
    }
    let dir = PresetScratch(
        synvelis_test_support::test_tmp_dir()
            .join(format!("sv1461-gate-{label}-{}", std::process::id())),
    );
    fs::create_dir(&dir.0).unwrap();
    fs::write(dir.0.join("go"), b"").unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg(std::thread::current().name().unwrap())
        .args(["--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD, &dir.0)
        .env("RUVIFORM_FIXTURE_PROCESS_GATE_DIR", &dir.0)
        .env("RUVIFORM_FIXTURE_STATE_GATE_DIR", &dir.0)
        .env("RUVIFORM_FIXTURE_STATE_GATE_PHASE", phase)
        .status()
        .unwrap();
    assert!(status.success() && dir.0.join("verified").is_file());
}

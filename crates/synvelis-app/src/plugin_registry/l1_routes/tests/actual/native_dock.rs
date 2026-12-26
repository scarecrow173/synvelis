//! Own-fixture Windows PD-01/02. The selected generic runner is the
//! same active DSP instance; the only OS observation is its own dock.
use super::*;

use std::process::{Command as ProcessCommand, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::plugin_dock::{
    NativeSlotProjectionState, PluginDockStatus, mount_plugin_dock_view, plugin_dock_screen_spec,
};
use ruviform_plugin_core::wire;
use ruviform_plugin_host::{AttachMode, EditorSessionState};
use ruviform_ui::{
    UiError, WindowDriver, WindowId, WindowSpec,
    dock::ViewInstanceId,
    driver::{DriverEvent, WindowLifecycle},
    native_slot::SurfaceSlotId,
};
use ruviform_ui_gpui::{GpuiDriver, RealOsGuiTest, RealWindowOptions, WindowLifecycleEvent};
use ruviform_ui_test::{CaptureOutcome, SemanticGuiTest, TargetQuery, VisualGuiTest, settle_until};
use serde::Deserialize;
use synvelis_project::{Project, ProjectRevision};

const VIEW: u64 = 176;
const START: [u32; 2] = [160, 48];
const RESIZED: [u32; 2] = [200, 56];

fn view() -> ViewInstanceId {
    ViewInstanceId::new(VIEW).unwrap()
}

#[derive(Clone, Copy)]
enum Step {
    Open,
    Resize,
    Focus,
    Close,
}

#[derive(Debug)]
struct Readout {
    status: PluginDockStatus,
    lease: Option<u64>,
}

type Request = (Step, mpsc::Sender<Result<Readout, String>>);

struct Mounted {
    app: SynvelisApp,
    _scratch: Scratch,
    original: Project,
    revision: ProjectRevision,
    generation: u64,
    handle: PluginHandle,
    processor: ProcessorId,
    instance: u64,
    position: usize,
    window: WindowId,
    projections: NativeSlotProjectionState,
    driver: GpuiDriver,
}

impl Mounted {
    fn setup(driver: &mut GpuiDriver, format: PluginArtifactFormat) -> Result<Self, UiError> {
        let fixture = Fixture::new_named(format, "test_editor");
        let scratch = Scratch::new("native-dock");
        let bundle = scratch.0.join("bundle");
        let mut app = SynvelisApp::new(BackendReport::available("gpui", "sv1877".to_owned()));
        app.project_new(bundle.to_str().unwrap(), None).unwrap();
        let processor = add_audio_processor(&mut app, &scratch.0, &fixture.selected);
        let original = app.workspace().session().project().clone();
        let revision = app.workspace().session().revision();
        let instance = original.plugin_instances.instances[&processor].id.get();
        compose_product_routing_with_policy(
            &mut app,
            Some(bundle),
            fixture.policy(fixture.config()),
        )
        .unwrap();
        let (generation, handle) = drive_pcm(&app, processor, LOOKAHEAD);
        let host = app.plugin_state_capture.as_ref().unwrap().preset_host();
        {
            let mut host = host.borrow_mut();
            assert_provenance(
                &mut host,
                handle,
                &fixture.selected,
                &fixture.digest,
                PluginHostMode::OutOfProcess,
            );
            let mask = host.negotiated_gui_capabilities(handle).unwrap();
            assert_ne!(
                mask & wire::WIRE_CAPABILITY_GUI_DOCKED,
                0,
                "actual child Hello"
            );
        }
        let _authority = app.install_gpui_native_slot_authority(driver.surface());
        let empty = PluginDockStatus {
            view: view(),
            window: None,
            slot: None,
            slot_state: None,
            instance: None,
            session: None,
            session_state: None,
            placement: None,
            size: None,
        };
        let mounted = mount_plugin_dock_view(&app.attach_epoch_allocator(), &empty)?;
        let window = driver.create_mounted_window(&WindowSpec::default(), mounted)?;
        Ok(Self {
            app,
            _scratch: scratch,
            original,
            revision,
            generation,
            handle,
            processor,
            instance,
            position: (LOOKAHEAD + 4) * BLOCK,
            window,
            projections: NativeSlotProjectionState::new(),
            driver: driver.clone(),
        })
    }

    fn ready(&mut self) {
        self.app
            .op_window_lifecycle(&json!({
                "event": "ready",
                "window_id": self.window.to_string(),
                "title": "Synvelis native dock fixture",
            }))
            .unwrap();
    }

    fn apply(&mut self, step: Step) -> Result<Readout, String> {
        let params = json!({"view_id": format!("view-{VIEW}")});
        match step {
            Step::Open => {
                let started = Instant::now();
                let before = self
                    .app
                    .plugin_state_capture
                    .as_ref()
                    .unwrap()
                    .preset_host()
                    .borrow()
                    .lifecycle_state(self.handle);
                let response = self.app.op_plugin_dock_open(&json!({
                    "view_id": format!("view-{VIEW}"),
                    "window_id": self.window.to_string(),
                    "instance": self.instance,
                    "mode": "docked",
                    "scale_factor": 1.0,
                    "width": START[0],
                    "height": START[1],
                }));
                let response = match response {
                    Ok(response) => response,
                    Err(error) => {
                        let elapsed = started.elapsed();
                        let detail =
                            self.observe_open_failure(&format!("{error:?}"), before, elapsed);
                        // Return through the existing test channel instead
                        // of panicking inside the native event callback.
                        return Err(detail);
                    }
                };
                assert_eq!(response["opened"], true);
                assert_eq!(response["mode"], "docked");
                assert_eq!(response["instance"], self.instance);
                let duplicate = self.app.op_plugin_dock_open(&json!({
                    "view_id": "view-177",
                    "window_id": self.window.to_string(),
                    "instance": self.instance,
                    "mode": "docked",
                }));
                assert!(
                    duplicate.is_err(),
                    "one live editor owner per actual instance"
                );
            }
            Step::Resize => {
                self.app
                    .op_plugin_dock_resize(&json!({
                        "view_id": format!("view-{VIEW}"),
                        "width": RESIZED[0],
                        "height": RESIZED[1],
                    }))
                    .unwrap();
            }
            Step::Focus => {
                self.app
                    .op_plugin_dock_focus(&json!({
                        "view_id": format!("view-{VIEW}"),
                        "focused": true,
                    }))
                    .unwrap();
            }
            Step::Close => {
                assert_eq!(
                    self.app.op_plugin_dock_close(&params).unwrap()["closed"],
                    true
                );
            }
        }
        for projection in self.app.native_slot_projections().borrow_mut().drain(..) {
            self.projections
                .apply(&mut self.driver, projection)
                .unwrap();
        }
        let dock = &self.app.ui.plugin_docks[&view()];
        let status = dock.status(&self.app.ui.plugin_sessions);
        let lease = dock.binding().and_then(|binding| {
            assert_eq!(binding.handle, self.handle);
            assert_eq!(binding.instance.get(), self.instance);
            assert_eq!(Some(binding.slot), status.slot);
            binding.lease().map(ruviform_ui::SlotLease::raw)
        });
        // Only the open/close transitions change the mounted spec.
        // Focus/resize are native editor verbs, not a remount cycle.
        if matches!(step, Step::Open | Step::Close) {
            self.driver
                .update_mounted_window(self.window, plugin_dock_screen_spec(&status))
                .unwrap();
        }
        self.observe_pcm();
        Ok(Readout { status, lease })
    }

    fn observe_open_failure(
        &self,
        error: &str,
        before: Option<ruviform_plugin_core::LifecycleState>,
        elapsed: Duration,
    ) -> String {
        let host = self
            .app
            .plugin_state_capture
            .as_ref()
            .unwrap()
            .preset_host();
        let mut host = host.borrow_mut();
        let after = host.lifecycle_state(self.handle);
        // This is an isolated, one-instance test. Consume its already
        // queued diagnostic notification once; never execute another
        // host command or liveness probe on a failed/unknown instance.
        let notice = host.try_recv_notification();
        let diagnostic = host.diagnostics_for_handle(self.handle);
        let record = diagnostic.as_ref().map(|record| {
            (
                record.diagnostics_id,
                record.handle,
                record.phase,
                record.cause,
            )
        });
        let dock = self.app.ui.plugin_docks.get(&view()).map(|dock| {
            (
                dock.status(&self.app.ui.plugin_sessions).session_state,
                dock.binding()
                    .and_then(crate::plugin_dock::PluginDockBinding::lease),
            )
        });
        let engine = self.app.routing_engine.as_ref().unwrap();
        let receipt = engine.receipt();
        let project_unchanged = self.app.workspace().session().project() == &self.original
            && self.app.workspace().session().revision() == self.revision;
        let result = format!(
            "SV1877_NATIVE_DOCK: FAIL open elapsed_ms={} error={error} handle={:?} before={before:?} after={after:?} notification={notice:?} diagnostic={record:?} dock={dock:?} routing_receipt={receipt:?} project_unchanged={project_unchanged}",
            elapsed.as_millis(),
            self.handle,
        );
        println!("{result}");
        result
    }

    fn observe_pcm(&mut self) {
        assert_eq!(self.app.workspace().session().project(), &self.original);
        assert_eq!(self.app.workspace().session().revision(), self.revision);
        let engine = self.app.routing_engine.as_ref().unwrap();
        assert_eq!(engine.control_generation(), Some(self.generation));
        let endpoints = engine.plugin_state_handles(self.generation);
        assert_eq!(endpoints.len(), 1);
        assert_eq!(endpoints[0].processor, self.processor);
        assert_eq!(endpoints[0].handle, self.handle);
        std::thread::sleep(Duration::from_millis(20));
        let step = engine.run(1, PumpPolicy::Every(1)).unwrap();
        assert_eq!(step.frames, BLOCK as u64);
        assert_eq!(step.pcm.len(), 2);
        for (channel, plane) in step.pcm.iter().enumerate() {
            assert_eq!(plane.len(), BLOCK);
            for (sample, value) in plane.iter().enumerate() {
                let frame = self.position + sample - LOOKAHEAD * BLOCK;
                assert_eq!(
                    value.to_bits(),
                    fixture_sample_f32(channel, frame).to_bits()
                );
            }
        }
        self.position += BLOCK;
    }
}

fn setup(
    driver: &mut GpuiDriver,
    format: PluginArtifactFormat,
    requests: mpsc::Receiver<Request>,
) -> Result<impl FnMut(DriverEvent, &mut dyn WindowDriver) + 'static + use<>, UiError> {
    let mut mounted = Mounted::setup(driver, format)?;
    Ok(
        move |event: DriverEvent, _driver: &mut dyn WindowDriver| match event {
            DriverEvent::Windowed {
                window,
                event: WindowLifecycle::Ready,
            } if window == mounted.window => mounted.ready(),
            DriverEvent::Tick => {
                if let Ok((step, reply)) = requests.try_recv() {
                    let result = mounted.apply(step);
                    let _ = reply.send(result);
                }
            }
            _ => {}
        },
    )
}

fn request(requests: &mpsc::Sender<Request>, step: Step) -> Result<Readout, String> {
    let (tx, rx) = mpsc::channel();
    requests
        .send((step, tx))
        .map_err(|error| error.to_string())?;
    rx.recv_timeout(Duration::from_secs(20))
        .map_err(|error| error.to_string())?
}

#[derive(Debug, Deserialize)]
struct WindowObservation {
    child: u64,
    child_pid: u32,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    container_x: i32,
    container_y: i32,
    visible: bool,
    focused: bool,
    pixel: u32,
}

#[derive(Deserialize)]
struct Retired {
    child_gone: bool,
    container_gone: bool,
}

// The managed observer is read-only and constrained to the canonical
// token and our own fixture class/host identity. It does not enumerate
// desktop windows, send input or touch a third party HWND.
fn observation<T: serde::de::DeserializeOwned>(
    format: PluginArtifactFormat,
    host: u64,
    container: u64,
    retired: u64,
) -> T {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/plugin_registry/l1_routes/tests/actual/native_dock/observe.ps1");
    let class = match format {
        PluginArtifactFormat::Vst3 => "RuviformTestEditor",
        PluginArtifactFormat::Clap => "RuviformClapTestEditor",
    };
    let mut process = ProcessCommand::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(script)
        .arg("-HostWindow")
        .arg(host.to_string())
        .arg("-Container")
        .arg(container.to_string())
        .arg("-OwnerPid")
        .arg(std::process::id().to_string())
        .arg("-FixtureClass")
        .arg(class)
        .arg("-RetiredChild")
        .arg(retired.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while process.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            process.kill().unwrap();
            process.wait().unwrap();
            panic!("owned read-only observation timed out");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = process.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "owned native observation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("owned native observation JSON")
}

fn attached(readout: &Readout) -> (SurfaceSlotId, u64) {
    assert_eq!(
        readout.status.session_state,
        Some(EditorSessionState::Attached {
            mode: AttachMode::Docked
        })
    );
    assert!(readout.status.session.is_some());
    (readout.status.slot.unwrap(), readout.lease.unwrap())
}

fn assert_child(child: &WindowObservation, dimensions: [u32; 2], format: PluginArtifactFormat) {
    assert_ne!(child.child, 0);
    assert_ne!(child.child_pid, std::process::id());
    assert_eq!([child.width, child.height], dimensions, "{child:?}");
    assert_eq!((child.x, child.y), (child.container_x, child.container_y));
    assert!(child.visible);
    let expected = match format {
        PluginArtifactFormat::Vst3 => 0x0000_ff00,
        PluginArtifactFormat::Clap => 0x00ff_0000,
    };
    assert_eq!(
        child.pixel, expected,
        "actual owned child DC pixel {child:?}"
    );
}

fn capture_host(gui: &mut RealOsGuiTest, window: WindowId, child: &WindowObservation) {
    let target = gui
        .resolve_target(&TargetQuery::new(window, view()))
        .unwrap();
    let geometry = gui.window_geometry(window).unwrap();
    let CaptureOutcome::Captured(image) = gui.capture_frame(&target).unwrap() else {
        panic!("actual native host capture unavailable");
    };
    assert_eq!(image.width(), geometry.width);
    assert_eq!(image.height(), geometry.height);
    let x = u32::try_from(child.x - geometry.origin_x).unwrap() + child.width / 2;
    let y = u32::try_from(child.y - geometry.origin_y).unwrap() + child.height / 2;
    assert!(x < image.width() && y < image.height());
    let offset = usize::try_from((y * image.width() + x) * 4).unwrap();
    let pixel = &image.pixels()[offset..offset + 4];
    // PrintWindow may exclude cross-process child paint. Keep the
    // host capture result distinct from the verified own-child DC.
    println!(
        "actual host capture {:?}, child center RGBA {pixel:?}, own child COLORREF {:06x}",
        gui.last_capture_meta(),
        child.pixel
    );
}

fn exercise(
    gui: &mut RealOsGuiTest,
    ids: &[WindowId],
    requests: &mpsc::Sender<Request>,
    format: PluginArtifactFormat,
) -> Result<bool, String> {
    let [window] = ids else {
        panic!("one owned native window");
    };
    if !settle_until(
        gui,
        |g| {
            g.window_events(*window)
                .contains(&WindowLifecycleEvent::Ready)
        },
        30,
    )
    .unwrap()
        || gui.request_focus(*window, true).is_err()
    {
        return Ok(false);
    }
    let mut host = None;
    for _ in 0..30 {
        gui.settle().unwrap();
        let state = gui.os_foreground_state(*window).unwrap();
        if state.is_target && gui.window_focused(*window) {
            host = state.target_os_handle;
            break;
        }
    }
    let Some(host) = host else {
        return Ok(false);
    };
    if gui.window_geometry(*window).unwrap().scale_factor.to_bits() != 1.0_f64.to_bits() {
        return Ok(false);
    }

    let opened = request(requests, Step::Open)?;
    let (slot, lease) = attached(&opened);
    gui.settle().unwrap();
    let container = gui
        .native_container_token(slot)
        .unwrap()
        .expect("real canonical parent");
    assert_eq!(gui.redeem_native_lease(lease).unwrap(), container);
    let spec = gui.native_slot_spec(slot).unwrap().unwrap();
    assert_eq!(spec.window, *window);
    assert_eq!(spec.view, view());
    let child: WindowObservation = observation(format, host, container, 0);
    assert_child(&child, START, format);
    capture_host(gui, *window, &child);

    let resized = request(requests, Step::Resize)?;
    assert_eq!(attached(&resized), (slot, lease));
    assert_eq!(resized.status.session, opened.status.session);
    gui.settle().unwrap();
    let after: WindowObservation = observation(format, host, container, 0);
    assert_eq!(after.child, child.child);
    assert_child(&after, RESIZED, format);

    let focused = request(requests, Step::Focus)?;
    assert_eq!(attached(&focused), (slot, lease));
    gui.settle().unwrap();
    let after_focus: WindowObservation = observation(format, host, container, 0);
    assert_eq!(after_focus.child, child.child);
    assert_child(&after_focus, RESIZED, format);
    assert!(
        after_focus.focused,
        "actual child GUI-thread HWND focus: {after_focus:?}"
    );

    let closed = request(requests, Step::Close)?;
    assert!(closed.status.session.is_none() && closed.lease.is_none());
    gui.settle().unwrap();
    assert!(gui.native_container_token(slot).unwrap().is_none());
    assert!(gui.redeem_native_lease(lease).is_err());
    let retired: Retired = observation(format, host, container, child.child);
    assert!(retired.child_gone && retired.container_gone);
    println!(
        "same product instance/active generation + Project unchanged; exact HWND parent, own pixel, size, focus, and close, PCM before/after each op"
    );
    Ok(true)
}

fn verify(format: PluginArtifactFormat) {
    let (requests_tx, requests_rx) = mpsc::channel();
    let entered = std::cell::Cell::new(false);
    let outcome = RealOsGuiTest::run_with_app(
        RealWindowOptions::default(),
        move |driver| setup(driver, format, requests_rx),
        |gui, ids| {
            entered.set(true);
            exercise(gui, ids, &requests_tx, format)
        },
    );
    match outcome {
        Ok(Ok(true)) => println!("SV1877_NATIVE_DOCK: PASS {}", format.as_str()),
        Ok(Ok(false)) => println!(
            "SV1877_NATIVE_DOCK: NOT_RUN {} real foreground/scale unavailable",
            format.as_str()
        ),
        Ok(Err(error)) => {
            panic!("actual native product refusal (after clean GUI shutdown): {error}")
        }
        Err(error) if !entered.get() => println!(
            "SV1877_NATIVE_DOCK: NOT_RUN {} real startup failed: {error}",
            format.as_str()
        ),
        Err(error) => panic!("actual native session failed: {error}"),
    }
}

#[test]
#[ignore = "actual owned interactive Windows VST3 GUI and generic runner"]
fn real_vst3_selected_docked_editor() {
    verify(PluginArtifactFormat::Vst3);
}

#[test]
#[ignore = "actual owned interactive Windows CLAP GUI and generic runner"]
fn real_clap_selected_docked_editor() {
    verify(PluginArtifactFormat::Clap);
}

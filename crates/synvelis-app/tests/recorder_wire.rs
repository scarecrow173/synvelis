//! synvelis#114 SV-GUI-05 Option B — `syn.recorder.*` lifecycle wire
//! headless E2E.
//!
//! Every case drives the same `syn.*` string dispatch the product
//! host uses: `UiRuntime::dispatch_op` → `Service::call` →
//! `AppService` → `SynvelisApp` → `RecorderOwner` →
//! `synvelis-recording` (`preflight`/`InputSession`/`StagingArea`/
//! `StreamWriter`/`commit_session`). Input devices are test-local
//! fake `Device`/`InputStream` implementations injected through
//! `SynvelisApp::set_recorder_devices` — the same `&dyn Device` seam
//! a later slice will feed from real enumeration.
//!
//! Boundary: this is headless evidence only. It proves the app-layer
//! wire (ops registration, lifecycle ordering, live projections,
//! capabilities/close-veto consistency) — it does NOT prove real
//! device enumeration, real OS audio callbacks, real GUI windows,
//! or product acceptance. Those lanes stay `NotRun`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use ruviform_audio_core::device::{
    BufferSize, DEVICE_CLOCK_TIMEBASE, Device, DeviceError, DeviceId, DeviceResult,
    InputCallbackInfo, InputDataCallback, InputErrorCallback, InputStream, InputStreamConfig,
    InputTimestamp, OutputDataCallback, OutputErrorCallback, OutputStream, OutputStreamConfig,
    StreamLatency, SupportedInputFormat, SupportedOutputFormat,
};
use ruviform_audio_core::{
    AudioBufferView, AudioFormat, ChannelLayout, SampleFormat, SampleRate, SpeakerMask,
};
use ruviform_media_core::{ClockDomainId, MediaTime};
use ruviform_ui::ipc::{ErrorBody, Event};
use ruviform_ui::{
    BackendReport, CallOutcome, DataRegistry, OpInfo, Service, ServiceContext, UiRuntime,
};

use synvelis_app::{AppService, SynvelisApp};
use synvelis_player::{
    MonitorRoute, MonitorRtNodeConfig, MonitorRtSchedule, MonitorRtSegment,
    monitor_rt::output::MonitorOutputCallback,
};
use synvelis_project::{
    ProjectOp, SessionFrame, SessionRange, SourceFrame, SourceId, SourceRange, SourceState, TakeId,
};
use synvelis_recording::{MockPcm, RecordingOp, SynvelisOp};

#[path = "recorder_wire/finalized_backup.rs"]
mod finalized_backup;
#[path = "recorder_wire/grouped_comp_wire.rs"]
mod grouped_comp_wire;
#[path = "recorder_wire/ordinary_publication_wire.rs"]
mod ordinary_publication_wire;
#[path = "recorder_wire/reservation_retirement.rs"]
mod reservation_retirement;
#[path = "common/save_as.rs"]
mod save_as;

// ---------- test-local fake device port ----------

const RATE: u32 = 48_000;
/// fake slab の 1 channel あたり frame 上限。
const FRAMES_MAX: usize = 4096;

/// channel 数に対応する `ChannelLayout`（既知 layout 以外は custom mask）。
fn layout_for(channels: u32) -> ChannelLayout {
    match channels {
        1 => ChannelLayout::Mono,
        2 => ChannelLayout::Stereo,
        4 => ChannelLayout::Quad,
        6 => ChannelLayout::FivePointOne,
        8 => ChannelLayout::SevenPointOne,
        n if n < 32 => ChannelLayout::custom(SpeakerMask::from_bits((1_u32 << n) - 1))
            .unwrap_or(ChannelLayout::Mono),
        _ => ChannelLayout::custom(SpeakerMask::from_bits(u32::MAX)).unwrap_or(ChannelLayout::Mono),
    }
}

fn channels_of(format: AudioFormat) -> usize {
    usize::try_from(format.layout.channels()).unwrap_or(0)
}

/// scripted fake stream の共有状態（device handle と stream handle の双方から触る）。
struct FakeStreamShared {
    data_cb: Option<InputDataCallback>,
    err_cb: Option<InputErrorCallback>,
    domain: ClockDomainId,
    format: AudioFormat,
    /// 次に供給する device input frame 番号。
    position: u64,
    /// planar PCM slab（channel-major）。
    slab: Vec<f32>,
    pcm: MockPcm,
    started: bool,
    stop_calls: u32,
}

impl FakeStreamShared {
    /// `frames` 分の deterministic planar PCM を callback へ供給する
    /// （`frame_position` 追従・capture stamp 無し — position のみの
    /// placement 経路）。
    fn deliver(&mut self, frames: u32) {
        let frames_usize = usize::try_from(frames).expect("frames");
        assert!(frames_usize > 0 && frames_usize <= FRAMES_MAX);
        let ch = channels_of(self.format);
        let base = self.position;
        for c in 0..ch {
            for f in 0..frames_usize {
                self.slab[c * frames_usize + f] = self.pcm.sample(
                    base.wrapping_add(u64::try_from(f).unwrap_or(u64::MAX)),
                    u32::try_from(c).unwrap_or(u32::MAX),
                );
            }
        }
        let info = InputCallbackInfo {
            timestamp: InputTimestamp {
                callback: MediaTime::new(0, DEVICE_CLOCK_TIMEBASE),
                capture: None,
            },
            clock_domain: self.domain,
            frame_position: Some(self.position),
        };
        let view = AudioBufferView::try_new(&self.slab[..ch * frames_usize], ch, frames_usize)
            .expect("view");
        if let Some(cb) = &mut self.data_cb {
            cb(view, info);
        }
        self.position = self.position.wrapping_add(u64::from(frames));
    }

    /// error callback へ `DeviceError` を注入する。
    fn raise(&mut self, err: DeviceError) {
        if let Some(cb) = &mut self.err_cb {
            cb(err);
        }
    }

    fn is_started(&self) -> bool {
        self.started
    }

    fn stop_calls(&self) -> u32 {
        self.stop_calls
    }
}

/// scripted fake `InputStream`。
struct FakeInputStream {
    shared: Arc<Mutex<FakeStreamShared>>,
}

impl InputStream for FakeInputStream {
    fn start(&self) -> DeviceResult<()> {
        self.shared.lock().expect("lock").started = true;
        Ok(())
    }

    fn stop(&self) -> DeviceResult<()> {
        let mut g = self.shared.lock().expect("lock");
        g.started = false;
        g.stop_calls += 1;
        Ok(())
    }

    fn format(&self) -> AudioFormat {
        self.shared.lock().expect("lock").format
    }

    fn buffer_size(&self) -> DeviceResult<BufferSize> {
        Ok(BufferSize::Default)
    }

    fn now(&self) -> DeviceResult<MediaTime> {
        Ok(MediaTime::new(0, DEVICE_CLOCK_TIMEBASE))
    }

    fn clock_domain(&self) -> ClockDomainId {
        self.shared.lock().expect("lock").domain
    }

    fn input_latency(&self) -> DeviceResult<Option<StreamLatency>> {
        Ok(None)
    }
}

/// scripted fake device の共有状態。
struct FakeDeviceShared {
    format: AudioFormat,
    domain: ClockDomainId,
    streams: Vec<Arc<Mutex<FakeStreamShared>>>,
}

/// scripted fake `Device`（input のみ実装、output は `Unsupported`）。
/// `synvelis-recording` の test fixture と同じ port 契約の
/// test-local 実装 — 別 crate の test 資産は再利用できないため
/// 本 crate 側に最小限を持つ。
#[derive(Clone)]
struct FakeInputDevice {
    shared: Arc<Mutex<FakeDeviceShared>>,
}

impl FakeInputDevice {
    /// `channels` ch の fake input device を作る。
    fn new(channels: u32) -> Self {
        Self {
            shared: Arc::new(Mutex::new(FakeDeviceShared {
                format: AudioFormat {
                    sample_rate: SampleRate::new(RATE).expect("rate"),
                    layout: layout_for(channels),
                    sample_format: SampleFormat::F32,
                },
                domain: ClockDomainId::MONOTONIC,
                streams: Vec::new(),
            })),
        }
    }

    /// open 済み stream への scripted handle（test 駆動用）。
    /// `syn.recorder.start` が `open_input_stream` を呼んだ後にのみ
    /// 有効。
    fn stream(&self, index: usize) -> Arc<Mutex<FakeStreamShared>> {
        self.shared.lock().expect("lock").streams[index].clone()
    }

    fn stream_count(&self) -> usize {
        self.shared.lock().expect("lock").streams.len()
    }
}

impl Device for FakeInputDevice {
    fn name(&self) -> DeviceResult<String> {
        Ok("fake-input".to_owned())
    }

    fn id(&self) -> DeviceResult<Option<DeviceId>> {
        Ok(Some(DeviceId::new("fake:0".to_owned())))
    }

    fn default_output_format(&self) -> DeviceResult<AudioFormat> {
        Err(DeviceError::Unsupported)
    }

    fn supported_output_formats(&self) -> DeviceResult<Vec<SupportedOutputFormat>> {
        Ok(Vec::new())
    }

    fn open_output_stream(
        &self,
        _config: &OutputStreamConfig,
        _data_callback: OutputDataCallback,
        _error_callback: OutputErrorCallback,
    ) -> DeviceResult<Box<dyn OutputStream>> {
        Err(DeviceError::Unsupported)
    }

    fn default_input_format(&self) -> DeviceResult<AudioFormat> {
        Ok(self.shared.lock().expect("lock").format)
    }

    fn supported_input_formats(&self) -> DeviceResult<Vec<SupportedInputFormat>> {
        Ok(Vec::new())
    }

    fn open_input_stream(
        &self,
        config: &InputStreamConfig,
        data_callback: InputDataCallback,
        error_callback: InputErrorCallback,
    ) -> DeviceResult<Box<dyn InputStream>> {
        let channels = channels_of(config.format);
        let mut g = self.shared.lock().expect("lock");
        let shared = Arc::new(Mutex::new(FakeStreamShared {
            data_cb: Some(data_callback),
            err_cb: Some(error_callback),
            domain: g.domain,
            format: config.format,
            position: 0,
            slab: vec![0.0; channels.saturating_mul(FRAMES_MAX)],
            pcm: MockPcm { seed: 7 },
            started: false,
            stop_calls: 0,
        }));
        g.streams.push(Arc::clone(&shared));
        Ok(Box::new(FakeInputStream { shared }))
    }
}

// ---------- shared headless harness ----------

/// Shares one [`AppService`] between the headless [`UiRuntime`]
/// (real `syn.*` string dispatch) and the test (fixture mutation via
/// `app_mut`). `UiRuntime` never exposes a registered service back,
/// so the service is wrapped in `Rc<RefCell>` and re-registered
/// through a delegating [`Service`] impl.
struct SharedService(Rc<RefCell<AppService>>);

impl Service for SharedService {
    fn ops(&self) -> &'static [OpInfo] {
        self.0.borrow().ops()
    }

    fn call(
        &mut self,
        op: &str,
        params: &Value,
        ctx: &mut ServiceContext<'_>,
    ) -> Result<CallOutcome, ErrorBody> {
        self.0.borrow_mut().call(op, params, ctx)
    }
}

struct Fixture {
    rt: UiRuntime,
    svc: Rc<RefCell<AppService>>,
}

fn fixture() -> Fixture {
    fixture_with_app(SynvelisApp::new(BackendReport::available(
        "webview2",
        "test-1.0".into(),
    )))
}

fn bundle_fixture() -> Fixture {
    fixture_with_app(SynvelisApp::new_with_local_bundle_imports(
        BackendReport::available("webview2", "test-1.0".into()),
    ))
}

fn fixture_with_app(app: SynvelisApp) -> Fixture {
    let svc = Rc::new(RefCell::new(AppService::new(app)));
    let mut rt = UiRuntime::new(DataRegistry::new());
    rt.register_service(SharedService(svc.clone()))
        .expect("register AppService");
    Fixture { rt, svc }
}

fn call(rt: &mut UiRuntime, op: &str, params: Value) -> (bool, Option<Value>, Option<ErrorBody>) {
    let events = rt.dispatch_op("test-1", op, params);
    let result = events.iter().find_map(|e| match e {
        Event::Result {
            ok, data, error, ..
        } => Some((*ok, data.clone(), error.clone())),
        _ => None,
    });
    result.expect("every intent yields exactly one result event")
}

fn ok(rt: &mut UiRuntime, op: &str, params: Value) -> Value {
    let (ok, data, error) = call(rt, op, params);
    assert!(ok, "{op} failed: {error:?}");
    data.expect("successful result carries data")
}

fn err(rt: &mut UiRuntime, op: &str, params: Value) -> ErrorBody {
    let (ok, data, error) = call(rt, op, params);
    assert!(!ok, "{op} unexpectedly succeeded: {data:?}");
    assert!(data.is_none(), "{op} error must not carry data");
    error.expect("failed result carries an error")
}

// ---------- fixture mutation through the same app ----------

fn with_live<R>(f: &Fixture, g: impl FnOnce(&synvelis_project::Project) -> R) -> R {
    let svc = f.svc.borrow();
    g(svc.app().workspace().session().controller().live())
}

fn apply_synvelis(f: &Fixture, op: SynvelisOp) {
    let mut svc = f.svc.borrow_mut();
    let session = svc.app_mut().workspace_mut().session_mut();
    let rev = session.revision();
    session.apply(op, rev).expect("fixture op applies");
}

fn apply_project(f: &Fixture, op: ProjectOp) {
    apply_synvelis(f, SynvelisOp::Project(op));
}

fn apply_recording(f: &Fixture, op: RecordingOp) {
    apply_synvelis(f, SynvelisOp::Recording(op));
}

fn project_new(f: &mut Fixture, dir: &std::path::Path) -> Value {
    let bundle = dir.join("project");
    ok(
        &mut f.rt,
        "syn.project.new",
        json!({ "path": bundle.to_string_lossy(), "name": "recorder-wire" }),
    )
}

fn tmp_dir(name: &str) -> PathBuf {
    let parent = std::fs::canonicalize(synvelis_test_support::test_tmp_dir()).unwrap();
    let d = parent.join(format!("synvelis-recwire-{}-{name}", std::process::id()));
    if d.exists() {
        std::fs::remove_dir_all(&d).unwrap();
    }
    std::fs::create_dir_all(&d).unwrap();
    d
}

// ---------- domain builders ----------

fn session_frames(start: i64, end: i64) -> SessionRange {
    SessionRange::try_new(
        SessionFrame::new(start).unwrap(),
        SessionFrame::new(end).unwrap(),
    )
    .unwrap()
}

fn source_frames(start: i64, end: i64) -> SourceRange {
    SourceRange::try_new(
        SourceFrame::new(start).unwrap(),
        SourceFrame::new(end).unwrap(),
    )
    .unwrap()
}

/// track + lane + clock epoch + committed media source — the minimum
/// substrate `preflight` (lane/epoch resolution) and take seeding
/// (segment `source_id`) require.
fn seed_substrate(f: &Fixture) {
    apply_project(f, ProjectOp::AddTrack { name: "rec".into() });
    let track = with_live(f, |p| *p.tracks.keys().next().unwrap());
    apply_project(f, ProjectOp::AddLane { track_id: track });
    apply_project(
        f,
        ProjectOp::RegisterClockEpoch {
            description: "mock".into(),
        },
    );
    apply_project(
        f,
        ProjectOp::RegisterAsset {
            digest: "aa".into(),
        },
    );
    let asset = with_live(f, |p| *p.assets.keys().next().unwrap());
    apply_project(
        f,
        ProjectOp::RegisterSource {
            asset_id: asset,
            content_digest: "aa".into(),
        },
    );
    let source = with_live(f, |p| *p.sources.keys().next().unwrap());
    for state in [SourceState::Verified, SourceState::Committed] {
        apply_project(
            f,
            ProjectOp::SetSourceState {
                source_id: source,
                state,
            },
        );
    }
}

fn first_lane(f: &Fixture) -> synvelis_project::LaneId {
    with_live(f, |p| *p.lanes.keys().next().unwrap())
}

/// An `Open` recording session carrying one `Raw` take — the
/// `syn.recorder.mark_take_verified` positive substrate (committed
/// sessions are `Finalized`, where the domain rejects the op).
fn seed_open_take(f: &Fixture) -> TakeId {
    let lane = first_lane(f);
    let source: SourceId = with_live(f, |p| *p.sources.keys().next().unwrap());
    let epoch = with_live(f, |p| *p.clock_epochs.keys().next().unwrap());
    apply_recording(
        f,
        RecordingOp::CreateSession {
            name: "open-take".into(),
        },
    );
    let session_id = with_live(f, |p| *p.recording.sessions.keys().next().unwrap());
    apply_recording(f, RecordingOp::OpenSession { session_id });
    apply_recording(
        f,
        RecordingOp::RegisterPass {
            session_id,
            index: 0,
        },
    );
    let pass_id = with_live(f, |p| *p.recording.passes.keys().next().unwrap());
    apply_recording(
        f,
        RecordingOp::RegisterStream {
            session_id,
            lane_id: lane,
            clock_epoch_id: epoch,
        },
    );
    let stream_id = with_live(f, |p| *p.recording.streams.keys().next().unwrap());
    apply_recording(
        f,
        RecordingOp::RegisterSegment {
            stream_id,
            pass_id,
            session_range: session_frames(0, 30_000),
            source_range: source_frames(0, 30_000),
            source_id: source,
        },
    );
    let seg = with_live(f, |p| *p.recording.segments.keys().last().unwrap());
    apply_recording(
        f,
        RecordingOp::RegisterTake {
            session_id,
            pass_id,
            stream_id,
            lane_id: lane,
            source_id: source,
            segment_ids: vec![seg],
        },
    );
    with_live(f, |p| *p.recording.takes.keys().last().unwrap())
}

// ---------- syn.recorder.* params ----------

/// `syn.recorder.start` の標準 params — mono target on `lane`、
/// stereo fake device の channel 0 を mono で capture。
fn start_params(lane: synvelis_project::LaneId, staging_root: &std::path::Path) -> Value {
    json!({
        "name": "wire-session",
        "transport_start": 0,
        "stop": 3840,
        "sample_rate": RATE,
        "staging_root": staging_root.to_string_lossy(),
        "targets": [{ "lane": lane.to_tagged(), "channels": 1 }],
        "streams": [{
            "channels": 2,
            "taps": [{ "stream_index": 0, "channel_map": [0] }],
        }],
    })
}

fn inject_device(f: &Fixture, channels: u32) -> FakeInputDevice {
    let device = FakeInputDevice::new(channels);
    f.svc
        .borrow_mut()
        .app_mut()
        .set_recorder_devices(vec![Box::new(device.clone())]);
    device
}

fn recorder_status(f: &mut Fixture) -> Value {
    ok(&mut f.rt, "syn.recorder.status", json!({}))
}

fn recording_info(f: &mut Fixture) -> Value {
    ok(&mut f.rt, "syn.recording.info", json!({}))
}

fn close_guard_reasons(f: &mut Fixture) -> Vec<String> {
    let data = ok(&mut f.rt, "syn.window.close_guard", json!({}));
    data["reasons"]
        .as_array()
        .expect("reasons array")
        .iter()
        .map(|r| r.as_str().expect("reason string").to_owned())
        .collect()
}

fn capabilities_recorder(f: &mut Fixture) -> Value {
    let data = ok(&mut f.rt, "syn.app.capabilities", json!({}));
    data["recorder"].clone()
}

// ---------- cases ----------

/// OPS 登録・初期投影・device 未注入の honest unavailable。
#[test]
fn recorder_wire_ops_registered_and_idle_without_device() {
    let mut f = fixture();
    // OPS 一覧に syn.recorder.* が登録されている。
    let ops = f.svc.borrow().ops();
    for name in [
        "syn.recorder.start",
        "syn.recorder.pump",
        "syn.recorder.stop",
        "syn.recorder.commit",
        "syn.recorder.discard",
        "syn.recorder.status",
        "syn.recorder.mark_take_verified",
    ] {
        assert!(
            ops.iter().any(|o| o.name == name),
            "{name} missing from OPS"
        );
    }
    // 初期状態は idle・device 0。
    let status = recorder_status(&mut f);
    assert_eq!(status["state"], "idle");
    assert_eq!(status["active"], false);
    assert_eq!(status["devices"], 0);
    // device 未注入は unavailable + reason（unavailable/idle 固定の
    // stub ではなく実態投影）。
    let cap = capabilities_recorder(&mut f);
    assert_eq!(cap["state"], "unavailable");
    assert_eq!(cap["status"], "idle");
    assert_eq!(cap["active"], false);
    assert!(cap["reason"].as_str().is_some_and(|r| !r.is_empty()));
    // session 無しの lifecycle op は typed error。
    err(&mut f.rt, "syn.recorder.pump", json!({}));
    err(&mut f.rt, "syn.recorder.stop", json!({}));
    err(&mut f.rt, "syn.recorder.commit", json!({}));
    err(&mut f.rt, "syn.recorder.discard", json!({}));
    err(
        &mut f.rt,
        "syn.recorder.mark_take_verified",
        json!({ "take_id": "take-0" }),
    );
}

/// device 未注入での `syn.recorder.start` は `NoDevice` →
/// `invalid_params` エラー。project を汚さない。
#[test]
fn recorder_wire_start_without_device_is_typed_error() {
    let dir = tmp_dir("nodevice");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let lane = first_lane(&f);
    let staging = tmp_dir("staging-nodevice");
    let e = err(
        &mut f.rt,
        "syn.recorder.start",
        start_params(lane, &staging),
    );
    assert!(
        e.message.contains("no recorder input device"),
        "unexpected error: {e:?}"
    );
    // 失敗後も idle・project に session は残らない。
    assert_eq!(recorder_status(&mut f)["state"], "idle");
    let info = recording_info(&mut f);
    assert_eq!(info["counts"]["sessions"], 0);
}

/// preflight→open/add→writer/staging→start→pump→stop→commit の
/// 全 lifecycle を `UiRuntime` dispatch で駆動し、live 投影・
/// capabilities・close-veto が同じ owner を読むことを pin する。
#[test]
#[allow(clippy::too_many_lines)] // sequential e2e scenario
fn recorder_wire_full_lifecycle_headless() {
    let dir = tmp_dir("lifecycle");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let lane = first_lane(&f);
    let device = inject_device(&f, 2);
    let staging = tmp_dir("staging-lifecycle");

    // capabilities: device 注入後は available（session はまだ idle）。
    let cap = capabilities_recorder(&mut f);
    assert_eq!(cap["state"], "available");
    assert_eq!(cap["status"], "idle");
    assert_eq!(cap["devices"], 1);

    // --- start ---
    let started = ok(
        &mut f.rt,
        "syn.recorder.start",
        start_params(lane, &staging),
    );
    let session_tag = started["session_id"]
        .as_str()
        .expect("session_id tagged")
        .to_owned();
    assert_eq!(started["phase"], "recording");
    assert_eq!(device.stream_count(), 1, "one input stream opened");
    {
        let stream = device.stream(0);
        let g = stream.lock().expect("stream");
        assert!(g.is_started(), "recorder.start must start the stream");
    }

    // live 投影: recorder owner + persisted session/stream。
    let status = recorder_status(&mut f);
    assert_eq!(status["state"], "recording");
    assert_eq!(status["active"], true);
    assert_eq!(status["session_id"], session_tag.as_str());
    assert_eq!(status["devices"], 1);
    let info = recording_info(&mut f);
    assert_eq!(info["recorder"]["status"], "recording");
    assert_eq!(info["recorder"]["active"], true);
    assert_eq!(info["counts"]["sessions"], 1);
    assert_eq!(info["counts"]["streams"], 1);
    assert_eq!(info["sessions"][0]["state"], "open");
    assert_eq!(info["sessions"][0]["id"], session_tag.as_str());

    // capabilities + close veto が同じ owner を読む。
    let cap = capabilities_recorder(&mut f);
    assert_eq!(cap["state"], "available");
    assert_eq!(cap["status"], "recording");
    assert_eq!(cap["active"], true);
    assert!(
        close_guard_reasons(&mut f).contains(&"recorder_active".to_owned()),
        "active recorder session must veto close"
    );

    // Busy: 稼働中の二重 start は typed error。
    err(
        &mut f.rt,
        "syn.recorder.start",
        start_params(lane, &staging),
    );

    // --- capture: fake deliver → pump ---
    {
        let stream = device.stream(0);
        let mut g = stream.lock().expect("stream");
        g.deliver(512);
        g.deliver(512);
    }
    let pumped = ok(&mut f.rt, "syn.recorder.pump", json!({}));
    assert_eq!(pumped["faulted"], false);

    // --- stop: stream 停止 + finalize ---
    let stopped = ok(&mut f.rt, "syn.recorder.stop", json!({}));
    assert_eq!(stopped["phase"], "stopped");
    assert_eq!(stopped["finalized"], 1);
    {
        let stream = device.stream(0);
        let g = stream.lock().expect("stream");
        assert!(!g.is_started(), "stop must stop the stream");
        assert_eq!(g.stop_calls(), 1);
    }
    let status = recorder_status(&mut f);
    assert_eq!(status["state"], "stopped");
    assert_eq!(status["active"], true, "stopped session still owns media");
    // 位相違反: Recording 中のみ pump、Stopped のみ commit。
    err(&mut f.rt, "syn.recorder.pump", json!({}));
    err(&mut f.rt, "syn.recorder.stop", json!({}));

    // --- commit: CloseSession + commit_session → Finalized ---
    let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
    assert_eq!(committed["session_id"], session_tag.as_str());
    assert_eq!(committed["outcome"], "applied");
    assert!(
        committed["takes_committed"].as_u64().unwrap_or(0) >= 1,
        "commit must register takes: {committed:?}"
    );

    // commit 後は idle・session は Finalized。commit は finalized
    // media を検証済み take として登録する（`commit_session` の
    // payload は `TakeState::Verified` で構築される — 手動の
    // Raw→Verified は `syn.recorder.mark_take_verified` が担う）。
    let status = recorder_status(&mut f);
    assert_eq!(status["state"], "idle");
    assert_eq!(status["active"], false);
    assert_eq!(status["session_id"], Value::Null);
    let info = recording_info(&mut f);
    assert_eq!(info["recorder"]["status"], "idle");
    assert_eq!(info["recorder"]["active"], false);
    assert_eq!(info["sessions"][0]["state"], "finalized");
    assert!(
        info["takes"]
            .as_array()
            .is_some_and(|t| t.iter().any(|t| t["state"] == "verified")),
        "committed take must be verified: {info:?}"
    );
    // close veto は recorder 分が消える（unsaved_changes は残り得る）。
    assert!(
        !close_guard_reasons(&mut f).contains(&"recorder_active".to_owned()),
        "committed session must release recorder veto"
    );
    // capabilities は device 保持のまま available・idle。
    let cap = capabilities_recorder(&mut f);
    assert_eq!(cap["state"], "available");
    assert_eq!(cap["status"], "idle");
    assert_eq!(cap["active"], false);

    // Finalized session の take（既に Verified）は domain が拒否
    // する — `mark_take_verified` は Open|Closed session の
    // Raw→Verified のみ。
    let take_id = info["takes"][0]["id"].as_str().expect("take id");
    err(
        &mut f.rt,
        "syn.recorder.mark_take_verified",
        json!({ "take_id": take_id }),
    );
}

const CAPTURE_BLOCK: usize = 128;

fn install_capture_monitor(
    f: &Fixture,
    track: synvelis_project::TrackId,
    clock: synvelis_project::ClockEpochId,
    enabled: bool,
) -> MonitorOutputCallback {
    let mut service = f.svc.borrow_mut();
    let app = service.app_mut();
    app.op_monitoring_set(&json!({
        "track": track.to_tagged(),
        "monitor": "auto",
        "arm": "on",
        "input_output_ready": true,
    }))
    .unwrap();
    let output = app
        .install_monitor_output(
            clock,
            MonitorRtNodeConfig {
                format: AudioFormat {
                    sample_rate: SampleRate::new(RATE).unwrap(),
                    layout: ChannelLayout::Stereo,
                    sample_format: SampleFormat::F32,
                },
                max_block_frames: CAPTURE_BLOCK,
                ramp_frames: 0,
                control_capacity: 4,
            },
        )
        .unwrap();
    app.op_monitoring_session(&json!({
        "action": "start",
        "transport_start": 0,
        "stop": 3840,
        "sample_rate": RATE,
        "metronome": enabled,
    }))
    .unwrap();
    app.op_monitoring_transport(&json!({"action": "play"}))
        .unwrap();
    output
}

/// Run the actual monitor callback and raw recorder in the same App owner.
fn capture_with_monitor_clicks(enabled: bool) -> Vec<u8> {
    let label = if enabled { "click-on" } else { "click-off" };
    let dir = tmp_dir(label);
    let staging = dir.join("staging");
    std::fs::create_dir(&staging).unwrap();
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let (track, clock) = with_live(&f, |project| {
        (
            *project.tracks.keys().next().unwrap(),
            *project.clock_epochs.keys().next().unwrap(),
        )
    });
    apply_project(&f, ProjectOp::AddTrackStrip { track_id: track });
    let device = inject_device(&f, 2);
    let mut output = install_capture_monitor(&f, track, clock, enabled);

    let lane = first_lane(&f);
    ok(
        &mut f.rt,
        "syn.recorder.start",
        start_params(lane, &staging),
    );
    let route = MonitorRtSchedule::tile(
        0,
        u32::try_from(CAPTURE_BLOCK).unwrap(),
        &[MonitorRtSegment::new(
            0,
            u32::try_from(CAPTURE_BLOCK).unwrap(),
            MonitorRoute::Playback,
        )],
        CAPTURE_BLOCK,
    )
    .unwrap();
    let queued = f
        .svc
        .borrow_mut()
        .app_mut()
        .queue_monitor_output(clock, 0, route)
        .unwrap();
    assert_eq!(queued.cue_queued, enabled);

    let master = [[0.25_f32; CAPTURE_BLOCK], [-0.125; CAPTURE_BLOCK]];
    let pcm = MockPcm { seed: 7 };
    let capture: [[f32; CAPTURE_BLOCK]; 2] = std::array::from_fn(|channel| {
        std::array::from_fn(|sample| {
            pcm.sample(
                u64::try_from(sample).unwrap(),
                u32::try_from(channel).unwrap(),
            )
        })
    });
    let mut left = [0.0; CAPTURE_BLOCK];
    let mut right = [0.0; CAPTURE_BLOCK];
    output
        .process(
            &[&master[0], &master[1]],
            &[&capture[0], &capture[1]],
            &mut [&mut left, &mut right],
        )
        .unwrap();
    if enabled {
        assert_eq!((left[0], right[0]), (0.375, 0.0));
    } else {
        assert_eq!(left, master[0]);
        assert_eq!(right, master[1]);
    }
    device
        .stream(0)
        .lock()
        .unwrap()
        .deliver(u32::try_from(CAPTURE_BLOCK).unwrap());
    let pumped = ok(&mut f.rt, "syn.recorder.pump", json!({}));
    assert_eq!(pumped["faulted"], false);
    let stopped = ok(&mut f.rt, "syn.recorder.stop", json!({}));
    assert_eq!(stopped["finalized"], 1);

    let media = read_verified_capture(&staging, &capture[0]);
    drop(output);
    drop(f);
    std::fs::remove_dir_all(&dir).unwrap();
    media
}

fn read_verified_capture(staging: &std::path::Path, capture: &[f32; CAPTURE_BLOCK]) -> Vec<u8> {
    let session = std::fs::read_dir(staging)
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| entry.path().is_dir())
        .unwrap()
        .path();
    let media = std::fs::read(session.join("streams/stream-0000.pcm")).unwrap();
    let receipt: Value = serde_json::from_slice(
        &std::fs::read(session.join("streams/stream-0000.finalized.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["source_frames"], CAPTURE_BLOCK);
    assert_eq!(receipt["media_byte_len"], CAPTURE_BLOCK * size_of::<f32>());
    let expected: Vec<_> = capture
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    assert_eq!(
        media, expected,
        "raw capture is channel zero, not monitor PCM"
    );
    assert_eq!(
        receipt["verified_sha256"],
        format!("sha256:{:x}", Sha256::digest(&expected)),
    );
    media
}

#[test]
fn metronome_changes_monitor_but_not_finalized_raw_capture_bytes() {
    let disabled = capture_with_monitor_clicks(false);
    let enabled = capture_with_monitor_clicks(true);
    assert_eq!(disabled, enabled);
}

/// device error callback → `FaultLatch` → `syn.recorder.pump` の
/// `faulted` 投影 → `syn.recorder.stop` が capture-fault marker を
/// staging に記録する経路。fault は fail-stop ではなく latch で
/// 観測され、stop/commit の typed 経路は維持される。
#[test]
fn recorder_wire_device_fault_latches_and_marks() {
    let dir = tmp_dir("fault");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let lane = first_lane(&f);
    let device = inject_device(&f, 2);
    let staging = tmp_dir("staging-fault");

    ok(
        &mut f.rt,
        "syn.recorder.start",
        start_params(lane, &staging),
    );
    {
        let stream = device.stream(0);
        let mut g = stream.lock().expect("stream");
        g.deliver(256);
        g.raise(DeviceError::StreamInvalidated);
    }
    // faulted latch が pump 結果に投影される。
    let pumped = ok(&mut f.rt, "syn.recorder.pump", json!({}));
    assert_eq!(pumped["faulted"], true);
    let status = recorder_status(&mut f);
    assert_ne!(status["fault_bits"], "0x0000");

    // stop は fault marker を記録した上で finalize まで進む。
    let stopped = ok(&mut f.rt, "syn.recorder.stop", json!({}));
    assert_eq!(stopped["finalized"], 1);
    // staging session dir に capture-fault marker が残る。
    let session_dir = std::fs::read_dir(&staging)
        .expect("staging root")
        .filter_map(std::result::Result::ok)
        .find(|e| e.path().is_dir())
        .expect("session dir")
        .path();
    let markers: Vec<_> = std::fs::read_dir(&session_dir)
        .expect("session dir read")
        .filter_map(std::result::Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("fault"))
        .collect();
    assert!(
        !markers.is_empty(),
        "capture-fault marker must be recorded: {markers:?}"
    );

    // capture-fault marker は全 stream を recoverable に分類するため
    // commit outcome は `nothing-committed`。commit 確定でない
    // outcome では runtime session を保持し retry/discard を
    // 可能にする — drop すると project session が孤立する。
    let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
    assert_eq!(committed["outcome"], "nothing-committed");
    let status = recorder_status(&mut f);
    assert_eq!(status["state"], "stopped");
    assert_eq!(status["active"], true);
    assert!(
        close_guard_reasons(&mut f).contains(&"recorder_active".to_owned()),
        "uncommitted stopped session must keep recorder veto"
    );
    // discard が session を畳み、veto が解放される。
    let discarded = ok(&mut f.rt, "syn.recorder.discard", json!({}));
    assert_eq!(discarded["session_closed"], true);
    assert_eq!(recorder_status(&mut f)["state"], "idle");
}

/// `syn.recorder.discard` — commit せず session を破棄し、
/// project session は best-effort `CloseSession` で `closed` に
/// 留まる（Finalized にはならない）。
#[test]
fn recorder_wire_discard_closes_without_commit() {
    let dir = tmp_dir("discard");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let lane = first_lane(&f);
    let device = inject_device(&f, 2);
    let staging = tmp_dir("staging-discard");

    ok(
        &mut f.rt,
        "syn.recorder.start",
        start_params(lane, &staging),
    );
    {
        let stream = device.stream(0);
        stream.lock().expect("stream").deliver(256);
    }
    ok(&mut f.rt, "syn.recorder.pump", json!({}));

    let discarded = ok(&mut f.rt, "syn.recorder.discard", json!({}));
    assert_eq!(discarded["session_closed"], true);
    assert_eq!(discarded["active"], false);
    assert_eq!(recorder_status(&mut f)["state"], "idle");
    // Recording 中 discard は stream を停止する。
    let stream = device.stream(0);
    assert!(!stream.lock().expect("stream").is_started());
    // project session は CloseSession 済み（closed）で commit されない。
    let info = recording_info(&mut f);
    assert_eq!(info["counts"]["sessions"], 1);
    assert_eq!(info["sessions"][0]["state"], "closed");
    assert_eq!(info["counts"]["takes"], 0);
    assert!(
        !close_guard_reasons(&mut f).contains(&"recorder_active".to_owned()),
        "discarded session must release recorder veto"
    );
    // discard 後は session 無し — commit/stop は typed error。
    err(&mut f.rt, "syn.recorder.commit", json!({}));
}

/// `project.new` は稼働 recorder session を破棄する
/// （旧 project の session/stream ID は無効）。注入 device は
/// host resource として保持され、capabilities は available のまま。
#[test]
fn recorder_wire_project_new_resets_active_session() {
    let dir = tmp_dir("reset");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let lane = first_lane(&f);
    let device = inject_device(&f, 2);
    let staging = tmp_dir("staging-reset");

    ok(
        &mut f.rt,
        "syn.recorder.start",
        start_params(lane, &staging),
    );
    assert_eq!(recorder_status(&mut f)["state"], "recording");
    assert!(
        close_guard_reasons(&mut f).contains(&"recorder_active".to_owned()),
        "active session must veto before reset"
    );

    // project 再生成 → recorder session は破棄・stream 停止。
    let dir2 = tmp_dir("reset-2");
    project_new(&mut f, &dir2);
    assert_eq!(recorder_status(&mut f)["state"], "idle");
    assert_eq!(recorder_status(&mut f)["active"], false);
    assert_eq!(
        device.stream(0).lock().expect("stream").stop_calls(),
        1,
        "reset must stop the running stream"
    );
    let info = recording_info(&mut f);
    assert_eq!(info["counts"]["sessions"], 0, "new project has no sessions");
    assert!(
        !close_guard_reasons(&mut f).contains(&"recorder_active".to_owned()),
        "reset session must release recorder veto"
    );
    // device は保持 — capabilities は available のまま。
    let cap = capabilities_recorder(&mut f);
    assert_eq!(cap["state"], "available");
    assert_eq!(cap["devices"], 1);
}

/// `syn.recorder.mark_take_verified` — `Open` session の `Raw` take
/// を Verified に遷移させ、`syn.recording.info` に反映される。
/// `Finalized` session の take は domain が拒否する。
#[test]
fn recorder_wire_mark_take_verified() {
    let dir = tmp_dir("verify");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let take = seed_open_take(&f);

    let marked = ok(
        &mut f.rt,
        "syn.recorder.mark_take_verified",
        json!({ "take_id": take.to_tagged() }),
    );
    assert_eq!(marked["state"], "verified");
    let info = recording_info(&mut f);
    let row = info["takes"]
        .as_array()
        .and_then(|t| {
            t.iter()
                .find(|t| t["id"].as_str() == Some(take.to_tagged().as_str()))
        })
        .expect("take row");
    assert_eq!(row["state"], "verified");

    // 未知 take / Finalized session の take は typed error。
    err(
        &mut f.rt,
        "syn.recorder.mark_take_verified",
        json!({ "take_id": "take-999999" }),
    );
}

/// `syn.recorder.commit` の retry 契約 — `commit_session` が
/// staging IO 失敗で `Err` を返した場合、`CloseSession` は既に
/// 適用済みで project session は `Closed` に残る。`CloseSession`
/// の validate は `Open` のみを要求するため、retry は適用済み
/// `CloseSession` を skip して `commit_session` の冪等経路
/// （`commit_status` 照合）に入らなければならない — さもないと
/// commit が永久に wedge する。
#[test]
fn recorder_wire_commit_retries_after_staging_io_failure() {
    let dir = tmp_dir("commit-retry");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let lane = first_lane(&f);
    let device = inject_device(&f, 2);
    let staging = tmp_dir("staging-commit-retry");

    ok(
        &mut f.rt,
        "syn.recorder.start",
        start_params(lane, &staging),
    );
    {
        let stream = device.stream(0);
        stream.lock().expect("stream").deliver(512);
    }
    ok(&mut f.rt, "syn.recorder.pump", json!({}));
    ok(&mut f.rt, "syn.recorder.stop", json!({}));

    // `commit-manifest.json` を破損 seed → `commit_session` の
    // `read_commit_manifest` が decode error で `Err`（build_payload
    // 到達前）。`CloseSession` は適用済みで project session は
    // `Closed`。dir rename は open handle で Windows に拒否される
    // ため、commit が最初に読む file を直接壊す。
    let session_dir = std::fs::read_dir(&staging)
        .expect("staging root")
        .filter_map(std::result::Result::ok)
        .find(|e| e.path().is_dir())
        .expect("session dir")
        .path();
    let manifest_path = session_dir.join("commit-manifest.json");
    std::fs::write(&manifest_path, b"{corrupt").expect("seed corrupt commit manifest");

    let e = err(&mut f.rt, "syn.recorder.commit", json!({}));
    // staging/commit の infrastructure 失敗は `service_error`。
    assert_eq!(e.code, "service_error", "{e:?}");

    // session は `stopped` のまま保持され、project session は
    // `closed`（`CloseSession` 済み・commit 未適用）。
    let status = recorder_status(&mut f);
    assert_eq!(status["state"], "stopped");
    assert_eq!(status["active"], true);
    let info = recording_info(&mut f);
    assert_eq!(info["sessions"][0]["state"], "closed");

    // 破損 manifest を除去して retry — `CloseSession` 再適用
    // （`Closed` への validate 失敗）ではなく `commit_session` の
    // 冪等経路で commit が完了しなければならない。
    std::fs::remove_file(&manifest_path).expect("remove corrupt commit manifest");
    let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
    assert_eq!(committed["outcome"], "applied");
    assert_eq!(recorder_status(&mut f)["state"], "idle");
    let info = recording_info(&mut f);
    assert_eq!(info["sessions"][0]["state"], "finalized");
}

/// `syn.project.undo`/`redo` は recorder session 稼働中に拒否
/// される — undo は snapshot 復元で per-op validation を通らず、
/// recorder が登録した session/stream entity を巻き戻して
/// commit を永久に不能にし得るため。`stopped`（commit 待ち）でも
/// 同じく拒否し、commit 確定後に再び使えることを pin する。
#[test]
fn recorder_wire_undo_redo_rejected_while_active() {
    let dir = tmp_dir("undo-gate");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let lane = first_lane(&f);
    let device = inject_device(&f, 2);
    let staging = tmp_dir("staging-undo-gate");

    ok(
        &mut f.rt,
        "syn.recorder.start",
        start_params(lane, &staging),
    );
    // recording 中は undo/redo が typed error。
    let e = err(&mut f.rt, "syn.project.undo", json!({}));
    assert_eq!(e.code, "invalid_params", "{e:?}");
    let e = err(&mut f.rt, "syn.project.redo", json!({}));
    assert_eq!(e.code, "invalid_params", "{e:?}");
    // session は recording のまま — lifecycle を完走できる。
    {
        let stream = device.stream(0);
        stream.lock().expect("stream").deliver(256);
    }
    ok(&mut f.rt, "syn.recorder.pump", json!({}));
    ok(&mut f.rt, "syn.recorder.stop", json!({}));
    // stopped（未 commit）でも gate は残る。
    let e = err(&mut f.rt, "syn.project.undo", json!({}));
    assert_eq!(e.code, "invalid_params", "{e:?}");
    let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
    assert_eq!(committed["outcome"], "applied");
    // commit 確定で runtime session が畳まれ、undo が再び使える。
    let undone = ok(&mut f.rt, "syn.project.undo", json!({}));
    assert_eq!(undone["undone"], true);
}

/// `targets[].channels` は wire 上限を超えると `invalid_params`
/// — tap resource の callback queue（`max_block_frames ×
/// channel_map.len()`）と PCM pool が eager 確保されるため、
/// 上限なしでは巨大確保で process が abort し得る。
#[test]
fn recorder_wire_start_rejects_oversized_target_channels() {
    let dir = tmp_dir("channels-bound");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let lane = first_lane(&f);
    let _device = inject_device(&f, 2);
    let staging = tmp_dir("staging-channels");

    // channel_map 長 257 = target channels 257 > 上限 256。
    let channel_map = vec![0_u32; 257];
    let e = err(
        &mut f.rt,
        "syn.recorder.start",
        json!({
            "transport_start": 0,
            "stop": 3840,
            "sample_rate": RATE,
            "staging_root": staging.to_string_lossy(),
            "targets": [{ "lane": lane.to_tagged(), "channels": 257 }],
            "streams": [{
                "channels": 2,
                "taps": [{ "stream_index": 0, "channel_map": channel_map }],
            }],
        }),
    );
    assert_eq!(e.code, "invalid_params", "{e:?}");
    // project は汚れない — session 未作成・runtime session 無し。
    assert_eq!(recorder_status(&mut f)["state"], "idle");
    assert_eq!(recording_info(&mut f)["counts"]["sessions"], 0);
}

/// `loop_start < transport_start` は session frame が負になり
/// `GateScheduler` が構成できないため、runtime fault ではなく
/// start 時に `invalid_params` で拒否する。
#[test]
fn recorder_wire_start_rejects_loop_before_transport() {
    let dir = tmp_dir("loop-gate");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    let lane = first_lane(&f);
    let _device = inject_device(&f, 2);
    let staging = tmp_dir("staging-loop-gate");

    let mut params = start_params(lane, &staging);
    params["loop_start"] = json!(-100);
    params["loop_end"] = json!(100);
    let e = err(&mut f.rt, "syn.recorder.start", params);
    assert_eq!(e.code, "invalid_params", "{e:?}");
    assert_eq!(recorder_status(&mut f)["state"], "idle");
    assert_eq!(recording_info(&mut f)["counts"]["sessions"], 0);
}

/// `syn.recorder.stop` の retry 契約 — 複数 armed stream で一部の
/// finalize が失敗した場合、成功済み stream は `Finalized` のまま
/// 残る。`StreamWriter::finalize` は非冪等（`AlreadyFinalized`）
/// なので、retry は `AlreadyFinalized` を成功として扱い残りを
/// finalize して `Stopped` に到達しなければならない — さもないと
/// commit 不能の wedge になる。
#[test]
fn recorder_wire_stop_retries_after_partial_finalize_failure() {
    let dir = tmp_dir("stop-retry");
    let mut f = fixture();
    project_new(&mut f, &dir);
    seed_substrate(&f);
    // 2 本目の lane — 2 armed tap = 2 staging stream。
    let track = with_live(&f, |p| *p.tracks.keys().next().unwrap());
    apply_project(&f, ProjectOp::AddLane { track_id: track });
    let lane_ids: Vec<_> = with_live(&f, |p| p.lanes.keys().copied().collect());
    assert_eq!(lane_ids.len(), 2);
    let device = inject_device(&f, 2);
    let staging = tmp_dir("staging-stop-retry");

    let params = json!({
        "name": "wire-2stream",
        "transport_start": 0,
        "stop": 3840,
        "sample_rate": RATE,
        "staging_root": staging.to_string_lossy(),
        "targets": [
            { "lane": lane_ids[0].to_tagged(), "channels": 1 },
            { "lane": lane_ids[1].to_tagged(), "channels": 1 },
        ],
        "streams": [{
            "channels": 2,
            "taps": [
                { "stream_index": 0, "channel_map": [0] },
                { "stream_index": 1, "channel_map": [1] },
            ],
        }],
    });
    ok(&mut f.rt, "syn.recorder.start", params);
    {
        let stream = device.stream(0);
        stream.lock().expect("stream").deliver(512);
    }
    ok(&mut f.rt, "syn.recorder.pump", json!({}));

    // stream-0001 の journal を一時的に破損 — finalize の
    // `verify_stream` が失敗し、stream-0000 は finalize 済みの
    // まま残る（部分 finalize 失敗）。offset は file 先頭の
    // record 領域で、append される checkpoint record には触れない。
    let session_dir = std::fs::read_dir(&staging)
        .expect("staging root")
        .filter_map(std::result::Result::ok)
        .find(|e| e.path().is_dir())
        .expect("session dir")
        .path();
    let journal_path = session_dir.join("streams").join("stream-0001.journal");
    assert!(
        std::fs::metadata(&journal_path)
            .expect("journal meta")
            .len()
            > 24,
        "journal must hold chunk records"
    );
    let mut bytes = std::fs::read(&journal_path).expect("journal read");
    let saved: Vec<u8> = bytes[8..24].to_vec();
    for b in &mut bytes[8..24] {
        *b ^= 0xFF;
    }
    std::fs::write(&journal_path, &bytes).expect("corrupt journal");

    // 1 回目の stop — stream-0001 の finalize が失敗し位相は
    // recording のまま。
    err(&mut f.rt, "syn.recorder.stop", json!({}));
    let status = recorder_status(&mut f);
    assert_eq!(status["state"], "recording");
    assert_eq!(status["active"], true);

    // journal を復元（XOR で同じ offset を戻す — 破損中に append
    // された checkpoint record は保持される）。
    let mut bytes = std::fs::read(&journal_path).expect("journal read");
    bytes[8..24].copy_from_slice(&saved);
    std::fs::write(&journal_path, &bytes).expect("restore journal");

    // retry — stream-0000 は `AlreadyFinalized` を成功として扱い、
    // stream-0001 が finalize されて `stopped` に到達する。
    let stopped = ok(&mut f.rt, "syn.recorder.stop", json!({}));
    assert_eq!(stopped["finalized"], 2, "{stopped:?}");
    assert_eq!(recorder_status(&mut f)["state"], "stopped");

    // commit も完走する。
    let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
    assert_eq!(committed["outcome"], "applied");
    assert_eq!(recorder_status(&mut f)["state"], "idle");
}

// Independent RIFF chunk inspection; compare actual captured interleaved
// float bytes, not the encoder's receipt or a separately generated WAV.
fn recording_wav_pcm(bytes: &[u8]) -> &[u8] {
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let mut offset = 12;
    while offset + 8 <= bytes.len() {
        let len = usize::try_from(u32::from_le_bytes(
            bytes[offset + 4..offset + 8].try_into().unwrap(),
        ))
        .unwrap();
        let start = offset + 8;
        let end = start.checked_add(len).unwrap();
        assert!(end <= bytes.len());
        if &bytes[offset..offset + 4] == b"data" {
            return &bytes[start..end];
        }
        offset = end + len % 2;
    }
    panic!("canonical recording WAV has no data chunk");
}

#[test]
#[allow(clippy::too_many_lines)] // one recorded session, selected publication refusal and marker retry
fn recorder_selected_bundle_publishes_exact_pcm_and_retries_its_own_root() {
    for channels in [1_u32, 2] {
        let dir = tmp_dir(&format!("selected-recording-{channels}"));
        let bundle = dir.join("project");
        let media_a = bundle.join("media");
        let media_b = dir.join("other-media");
        let staging = dir.join("capture");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        seed_substrate(&f);
        let lane = first_lane(&f);
        let device = inject_device(&f, 2);
        let mut params = start_params(lane, &staging);
        params["targets"][0]["channels"] = json!(channels);
        params["streams"][0]["taps"][0]["channel_map"] = json!((0..channels).collect::<Vec<_>>());
        let start = ok(&mut f.rt, "syn.recorder.start", params);
        let session_id = synvelis_project::RecordingSessionId::from_tagged(
            start["session_id"].as_str().unwrap(),
        )
        .unwrap();
        device.stream(0).lock().unwrap().deliver(512);
        ok(&mut f.rt, "syn.recorder.pump", json!({}));
        ok(&mut f.rt, "syn.recorder.stop", json!({}));

        let area = synvelis_recording::StagingArea::open(&staging, session_id).unwrap();
        let pcm = MockPcm { seed: 7 };
        let expected: Vec<u8> = (0..512_u64)
            .flat_map(|frame| (0..channels).flat_map(move |ch| pcm.sample(frame, ch).to_le_bytes()))
            .collect();
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), expected);

        // Another ordinary publication of the SAME stopped capture is
        // valid in its own store. Its receipt is not proof of publication
        // in the currently selected Project's media root.
        let (other, report_b) =
            synvelis_player::publish::publish_recorded(&area, &media_b).unwrap();
        assert_eq!(report_b.published.len(), 1);
        let digest = report_b.published[0].digest.clone();
        assert!(other.covers_media_root(&media_b));
        assert!(!other.covers_media_root(&media_a));
        let blob_b = report_b.published[0].blob.clone();
        let bytes_b = std::fs::read(&blob_b).unwrap();
        assert_eq!(recording_wav_pcm(&bytes_b), expected);
        assert_eq!(digest, format!("sha256:{:x}", Sha256::digest(&bytes_b)));

        // An unavailable selected media directory is an ordinary I/O
        // failure, not permission to adopt the other store's receipt.
        let held_media = dir.join("held-media");
        let existed = media_a.exists();
        if existed {
            std::fs::rename(&media_a, &held_media).unwrap();
        }
        std::fs::write(&media_a, b"not a media directory").unwrap();
        let before = with_live(&f, Clone::clone);
        let error = err(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(error.code, "service_error");
        assert_eq!(with_live(&f, Clone::clone), before);
        assert_eq!(recorder_status(&mut f)["state"], "stopped");
        assert!(
            synvelis_recording::read_commit_manifest(&area)
                .unwrap()
                .is_none()
        );
        assert_eq!(std::fs::read(&blob_b).unwrap(), bytes_b);
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), expected);

        std::fs::remove_file(&media_a).unwrap();
        if existed {
            std::fs::rename(&held_media, &media_a).unwrap();
        }

        // Correct the selected store, then make the post-apply commit
        // marker unavailable. The canonical Project mutation succeeds
        // but the wire reports a retryable failure.
        let marker = synvelis_recording::commit::commit_marker_path(&area);
        std::fs::create_dir(&marker).unwrap();
        let error = err(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(error.code, "service_error");
        assert_eq!(recorder_status(&mut f)["state"], "stopped");
        let (source_id, asset_id) = with_live(&f, |project| {
            let take = project
                .recording
                .takes
                .values()
                .find(|take| take.session_id == session_id)
                .unwrap();
            let source = &project.sources[&take.source_id];
            assert_eq!(source.state, SourceState::Committed);
            assert_eq!(source.content_digest, digest);
            assert_eq!(project.assets[&source.asset_id].digest, digest);
            (source.id, source.asset_id)
        });
        let manifest = synvelis_recording::read_commit_manifest(&area)
            .unwrap()
            .unwrap();
        assert_eq!(manifest.payload.streams[0].digest, digest);
        assert_eq!(
            manifest.payload.streams[0].raw_digest.as_deref(),
            Some(report_b.published[0].raw_digest.as_str())
        );
        let verified_a = synvelis_player::open_blob_verified(&media_a, &digest).unwrap();
        let bytes_a = std::fs::read(verified_a.path).unwrap();
        assert_eq!(bytes_a, bytes_b);
        assert_eq!(recording_wav_pcm(&bytes_a), expected);

        // Once the registry has committed, retry with the original
        // selected publication even if the finalize sidecar is unavailable.
        // Do not republish/re-reserve or create a second take.
        std::fs::remove_dir(&marker).unwrap();
        let finalized = area.finalized_path(0);
        let held_finalized = area.session_dir.join("held-finalized.json");
        std::fs::rename(&finalized, &held_finalized).unwrap();
        let retry = ok(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(retry["outcome"], "already-applied");
        assert_eq!(retry["content_hash"], manifest.identity.content_hash);
        assert_eq!(recorder_status(&mut f)["state"], "idle");
        std::fs::rename(&held_finalized, &finalized).unwrap();
        assert_eq!(with_live(&f, |p| p.sources.len()), before.sources.len() + 1);
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), expected);

        ok(&mut f.rt, "syn.project.save", json!({}));
        ok(
            &mut f.rt,
            "syn.project.open",
            json!({"path": bundle.to_string_lossy()}),
        );
        with_live(&f, |project| {
            let source = &project.sources[&source_id];
            assert_eq!(source.asset_id, asset_id);
            assert_eq!(source.content_digest, digest);
            assert_eq!(project.assets[&asset_id].digest, digest);
            assert_eq!(project.sources.len(), before.sources.len() + 1);
        });
        let reopened = synvelis_player::open_blob_verified(&media_a, &digest).unwrap();
        let bytes = std::fs::read(reopened.path).unwrap();
        assert_eq!(format!("sha256:{:x}", Sha256::digest(&bytes)), digest);
        assert_eq!(recording_wav_pcm(&bytes), expected);
        assert_eq!(std::fs::read(&blob_b).unwrap(), bytes_b);
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), expected);
    }
}

#[test]
fn recorder_bundle_wider_capture_and_untitled_keep_existing_raw_commit() {
    // Selected Quad remains the existing raw path because canonical
    // recording WAV production currently covers mono/stereo only.
    // An untitled recording has no selected media authority either.
    for (selected, channels) in [(true, 4_u32), (false, 1)] {
        let dir = tmp_dir(&format!("raw-existing-{selected}"));
        let mut f = bundle_fixture();
        if selected {
            project_new(&mut f, &dir);
        }
        seed_substrate(&f);
        let lane = first_lane(&f);
        let device = inject_device(&f, channels.max(2));
        let staging = dir.join("capture");
        let mut params = start_params(lane, &staging);
        params["targets"][0]["channels"] = json!(channels);
        params["streams"][0]["channels"] = json!(channels.max(2));
        params["streams"][0]["taps"][0]["channel_map"] = json!((0..channels).collect::<Vec<_>>());
        let start = ok(&mut f.rt, "syn.recorder.start", params);
        let session_id = synvelis_project::RecordingSessionId::from_tagged(
            start["session_id"].as_str().unwrap(),
        )
        .unwrap();
        device.stream(0).lock().unwrap().deliver(512);
        ok(&mut f.rt, "syn.recorder.pump", json!({}));
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        let area = synvelis_recording::StagingArea::open(&staging, session_id).unwrap();
        let raw = std::fs::read(area.media_path(0)).unwrap();
        let finalized = synvelis_recording::load_finalized(&area);
        let raw_digest = &finalized[0].finalized.as_ref().unwrap().digest;
        let report = ok(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(report["outcome"], "applied");
        assert!(!area.canonical_path(0).exists());
        with_live(&f, |p| {
            let take = p
                .recording
                .takes
                .values()
                .find(|t| t.session_id == session_id)
                .unwrap();
            assert_eq!(&p.sources[&take.source_id].content_digest, raw_digest);
        });
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), raw);
    }
}

// Explicit NativeOnly wire calls drive the same RF scripted input devices
// as the lower-level batch acceptance. No GUI or physical endpoint claim.
mod native_wire {
    use super::*;
    use ruviform_audio_core::device::SupportedBufferSize;
    use ruviform_audio_test::{
        backend::{
            DeviceSpec, InputSpec, ScriptedBackend, ScriptedDeviceHandle, StreamFault, StreamScript,
        },
        clock::{JitterSpec, VirtualClock, VirtualClockConfig, VirtualClockDriver},
        oracle::pcm_reference_block,
        pcm::{PcmFixture, PcmPattern, PcmScenario, PcmSegment},
    };
    use synvelis_project::RecordingSessionId;
    use synvelis_recording::native_batch::NativeBatchManifest;

    fn clock(rate: u32, epoch: u64, drift_ppm: i32) -> Arc<VirtualClock> {
        Arc::new(
            VirtualClock::new(VirtualClockConfig {
                sample_rate: rate,
                epoch,
                offset_ticks: 10_000,
                drift_ppm,
                jitter: JitterSpec::DISABLED,
            })
            .unwrap(),
        )
    }

    fn input(
        backend: &mut ScriptedBackend,
        clock: Arc<VirtualClock>,
        rate: u32,
        channels: u32,
        seed: u64,
        first: u64,
    ) -> (ScriptedDeviceHandle, PcmFixture) {
        let format = AudioFormat {
            sample_rate: SampleRate::new(rate).unwrap(),
            sample_format: SampleFormat::F32,
            layout: layout_for(channels),
        };
        let fixture = PcmFixture::new(
            format.sample_rate,
            u16::try_from(channels).unwrap(),
            PcmPattern::Noise {
                seed,
                amplitude: 0.5,
            },
        )
        .unwrap();
        let mut stream = StreamScript::new(200);
        stream.faults = vec![StreamFault::FramePosition {
            at_callback: 0,
            position: first,
        }];
        let handle = backend
            .add_device(DeviceSpec {
                name: format!("native-wire-{seed}"),
                id: Some(format!("native-wire-{seed}")),
                clock: Some(clock),
                output: None,
                input: Some(InputSpec {
                    default_format: format,
                    supported_formats: vec![SupportedInputFormat {
                        channels,
                        min_sample_rate: rate,
                        max_sample_rate: rate,
                        buffer_size: SupportedBufferSize::Unknown,
                        sample_format: SampleFormat::F32,
                    }],
                    pcm: PcmScenario::new(vec![PcmSegment {
                        frame_start: 0,
                        frame_len: 16_384,
                        fixture,
                    }])
                    .unwrap(),
                    stream,
                    capture_reporting: true,
                }),
            })
            .unwrap();
        (handle, fixture)
    }

    fn pcm(fixture: &PcmFixture, first: u64, frames: u32, channels: u16) -> Vec<u8> {
        let planar = (0..channels)
            .map(|ch| pcm_reference_block(fixture, first, frames, ch))
            .collect::<Vec<_>>();
        let mut result = vec![];
        for i in 0..usize::try_from(frames).unwrap() {
            for ch in &planar {
                result.extend_from_slice(&ch[i].to_le_bytes());
            }
        }
        result
    }

    fn params(lane: synvelis_project::LaneId, staging: &std::path::Path) -> Value {
        json!({
            "staging_root": staging.to_string_lossy(), "max_pcm_bytes": 501*4 + 701*8,
            "inputs": [
                {"device":0, "lane":lane.to_tagged(), "sample_rate":44100, "channels":1,
                 "channel_map":[0], "max_frames":501, "max_block_frames":256},
                {"device":1, "lane":lane.to_tagged(), "sample_rate":48000, "channels":2,
                 "channel_map":[0,1], "max_frames":701, "max_block_frames":256},
            ],
        })
    }

    fn feed(
        f: &mut Fixture,
        a: &ScriptedDeviceHandle,
        b: &ScriptedDeviceHandle,
        ta: &mut VirtualClockDriver,
        tb: &mut VirtualClockDriver,
    ) {
        for _ in 0..2 {
            let receipt = a.pump_input_next().unwrap();
            ta.advance_frames(u64::from(receipt.frames));
            ok(&mut f.rt, "syn.recorder.pump", json!({}));
        }
        for _ in 0..4 {
            let receipt = b.pump_input_next().unwrap();
            tb.advance_frames(u64::from(receipt.frames));
            ok(&mut f.rt, "syn.recorder.pump", json!({}));
        }
        for _ in 0..2 {
            let receipt = a.pump_input_next().unwrap();
            ta.advance_frames(u64::from(receipt.frames));
            ok(&mut f.rt, "syn.recorder.pump", json!({}));
        }
    }

    fn assert_unplaced_sources(
        f: &Fixture,
        before: &synvelis_project::Project,
        session: RecordingSessionId,
        media: &std::path::Path,
        expected: &[Vec<u8>; 2],
    ) {
        use synvelis_project::native_recording_data::NativeRecordingStatus;
        with_live(f, |project| {
            assert_eq!(project.tracks, before.tracks);
            assert_eq!(project.lanes, before.lanes);
            assert_eq!(project.clips, before.clips);
            assert_eq!(project.recording.takes, before.recording.takes);
            assert_eq!(project.recording.segments, before.recording.segments);
            assert_eq!(project.sources.len(), before.sources.len() + 2);
            let recording = &project.recording.native_recordings[&session];
            assert_eq!(recording.streams.len(), 2);
            for (i, stream) in recording.streams.iter().enumerate() {
                let o = &stream.observation;
                assert_eq!(o.sample_rate, [44100, 48000][i]);
                assert_eq!(o.frames, [501, 701][i]);
                assert_eq!(o.status, NativeRecordingStatus::Complete);
                assert_eq!(o.first_input_frame, Some([17, 31][i]));
                assert_eq!(o.end_input_frame, Some([518, 732][i]));
                assert_eq!(
                    o.raw_sha256,
                    format!("sha256:{:x}", Sha256::digest(&expected[i]))
                );
                let source = &project.sources[&stream.source_id.unwrap()];
                assert_eq!(source.state, SourceState::Committed);
                let digest = &source.content_digest;
                assert_eq!(o.canonical_sha256.as_ref(), Some(digest));
                let blob = synvelis_player::open_blob_verified(media, digest).unwrap();
                let bytes = std::fs::read(blob.path).unwrap();
                assert_eq!(&format!("sha256:{:x}", Sha256::digest(&bytes)), digest);
                assert_eq!(recording_wav_pcm(&bytes), expected[i]);
            }
        });
    }

    #[test]
    #[allow(clippy::too_many_lines)] // One integrated device and project lifecycle.
    fn native_wire_records_distinct_rates_and_adopts_only_selected_unplaced_sources() {
        let dir = tmp_dir("native-wire-batch");
        let bundle = dir.join("project");
        let media = bundle.join("media");
        let staging = dir.join("native");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        seed_substrate(&f);
        let before = with_live(&f, Clone::clone);
        let lane = first_lane(&f);
        let ca = clock(44_100, 10, 120);
        let cb = clock(48_000, 11, -120);
        let mut backend = ScriptedBackend::new(Arc::clone(&ca));
        let (a, fa) = input(&mut backend, Arc::clone(&ca), 44_100, 1, 31, 17);
        let (b, fb) = input(&mut backend, Arc::clone(&cb), 48_000, 2, 32, 31);
        f.svc
            .borrow_mut()
            .app_mut()
            .set_recorder_devices(vec![Box::new(a.clone()), Box::new(b.clone())]);
        let mut invalid = params(lane, &staging);
        invalid["inputs"][1]["sample_rate"] = json!(44100);
        err(&mut f.rt, "syn.recorder.native.start", invalid);
        assert_eq!(recorder_status(&mut f)["state"], "idle");
        let start = ok(
            &mut f.rt,
            "syn.recorder.native.start",
            params(lane, &staging),
        );
        assert_eq!(start["mode"], "native_only");
        assert_eq!(start["state"], "recording");
        assert!(start["sample_rate"].is_null());
        assert_ne!(
            start["streams"][0]["clock_domain"],
            start["streams"][1]["clock_domain"]
        );
        assert_ne!(
            start["streams"][0]["capture_epoch"],
            start["streams"][1]["capture_epoch"]
        );
        let session =
            RecordingSessionId::from_tagged(start["session_id"].as_str().unwrap()).unwrap();
        assert!(close_guard_reasons(&mut f).contains(&"recorder_active".to_owned()));
        err(
            &mut f.rt,
            "syn.recorder.start",
            start_params(lane, &staging),
        );
        err(&mut f.rt, "syn.recorder.commit", json!({}));
        feed(
            &mut f,
            &a,
            &b,
            &mut VirtualClockDriver::new(ca),
            &mut VirtualClockDriver::new(cb),
        );
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        assert_eq!(recorder_status(&mut f)["state"], "stopped");
        let areas = NativeBatchManifest::load(&staging, session)
            .unwrap()
            .areas(&staging)
            .unwrap();
        let expected = [pcm(&fa, 17, 501, 1), pcm(&fb, 31, 701, 2)];
        for (index, raw) in expected.iter().enumerate() {
            assert_eq!(
                &std::fs::read(areas[index].media_path(u16::try_from(index).unwrap())).unwrap(),
                raw
            );
        }
        let held_media = dir.join("held-media");
        let existed = media.exists();
        if existed {
            std::fs::rename(&media, &held_media).unwrap();
        }
        std::fs::write(&media, b"not a media directory").unwrap();
        err(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(recorder_status(&mut f)["state"], "stopped");
        assert_eq!(with_live(&f, Clone::clone), before);
        std::fs::remove_file(&media).unwrap();
        if existed {
            std::fs::rename(&held_media, &media).unwrap();
        }
        let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(committed["mode"], "native_only");
        assert_eq!(committed["sources_committed"], 2);
        assert_eq!(committed["takes_committed"], 0);
        assert_eq!(committed["clips_committed"], 0);
        assert_eq!(recorder_status(&mut f)["state"], "idle");
        assert!(!close_guard_reasons(&mut f).contains(&"recorder_active".to_owned()));
        assert_unplaced_sources(&f, &before, session, &media, &expected);
        let info = recording_info(&mut f);
        assert_eq!(info["native_recordings"].as_array().unwrap().len(), 1);
        assert_eq!(
            info["native_recordings"][0]["session_id"],
            session.to_tagged()
        );
        let wire_receipt = info["native_recordings"][0].clone();
        ok(&mut f.rt, "syn.project.save", json!({}));
        ok(
            &mut f.rt,
            "syn.project.open",
            json!({"path":bundle.to_string_lossy()}),
        );
        assert_unplaced_sources(&f, &before, session, &media, &expected);
        assert_eq!(recording_info(&mut f)["native_recordings"][0], wire_receipt);
        for (index, raw) in expected.iter().enumerate() {
            assert_eq!(
                &std::fs::read(areas[index].media_path(u16::try_from(index).unwrap())).unwrap(),
                raw
            );
        }
    }

    #[test]
    fn directory_backup_rejects_a_native_batch_without_complete_canonical_media() {
        let dir = tmp_dir("backup-empty-native");
        let stage = dir.join("native");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        let lane = finalized_backup::seed(&f);
        let clock = clock(44_100, 10, 120);
        let mut backend = ScriptedBackend::new(Arc::clone(&clock));
        let (device, _) = input(&mut backend, clock, 44_100, 1, 31, 17);
        f.svc
            .borrow_mut()
            .app_mut()
            .set_recorder_devices(vec![Box::new(device)]);
        let mut request = params(lane, &stage);
        request["inputs"].as_array_mut().unwrap().truncate(1);
        ok(&mut f.rt, "syn.recorder.native.start", request);
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(committed["sources_committed"], 0);
        ok(&mut f.rt, "syn.project.save", json!({}));
        finalized_backup::assert_refusal(
            &mut f,
            &dir.join("project"),
            &stage,
            &dir.join("rejected"),
            "unsupported-project-profile",
        );
    }

    #[test]
    fn directory_backup_native_only_verifies_each_unplaced_stream_and_its_saved_clock() {
        let dir = tmp_dir("backup-native-only");
        let stage = dir.join("native");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        let lane = finalized_backup::seed(&f);
        let before = with_live(&f, Clone::clone);
        let ca = clock(44_100, 10, 120);
        let cb = clock(48_000, 11, -120);
        let mut backend = ScriptedBackend::new(Arc::clone(&ca));
        let (a, fa) = input(&mut backend, Arc::clone(&ca), 44_100, 1, 31, 17);
        let (b, fb) = input(&mut backend, Arc::clone(&cb), 48_000, 2, 32, 31);
        f.svc
            .borrow_mut()
            .app_mut()
            .set_recorder_devices(vec![Box::new(a.clone()), Box::new(b.clone())]);
        let start = ok(&mut f.rt, "syn.recorder.native.start", params(lane, &stage));
        let session =
            RecordingSessionId::from_tagged(start["session_id"].as_str().unwrap()).unwrap();
        feed(
            &mut f,
            &a,
            &b,
            &mut VirtualClockDriver::new(ca),
            &mut VirtualClockDriver::new(cb),
        );
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        ok(&mut f.rt, "syn.recorder.commit", json!({}));
        ok(&mut f.rt, "syn.project.save", json!({}));
        let expected = [pcm(&fa, 17, 501, 1), pcm(&fb, 31, 701, 2)];
        assert_unplaced_sources(&f, &before, session, &dir.join("project/media"), &expected);
        finalized_backup::reject_history(
            &mut f,
            &dir,
            &stage,
            "invalid-finalized-recording-profile",
            |p| {
                let recording = p.recording.native_recordings.get_mut(&session).unwrap();
                recording.streams[0].observation.sample_rate = 48_000;
                let observations: Vec<_> =
                    recording.streams.iter().map(|s| &s.observation).collect();
                let bytes = serde_json::to_vec(&(session, observations)).unwrap();
                p.recording
                    .applied_commits
                    .get_mut(&session)
                    .unwrap()
                    .content_hash = format!("{:x}", Sha256::digest(bytes));
            },
        );
        let fresh =
            finalized_backup::reopen_copy(f, &dir, &stage, "finalized-recording-directory/1");
        assert_unplaced_sources(
            &fresh,
            &before,
            session,
            &dir.join("backup/media"),
            &expected,
        );
    }

    fn measured_derive_request(
        f: &Fixture,
        session: RecordingSessionId,
        lane: synvelis_project::LaneId,
        staging: &std::path::Path,
        source_clock: &VirtualClock,
        reference_clock: &VirtualClock,
    ) -> Value {
        let (source, reference) = with_live(f, |p| {
            let streams = &p.recording.native_recordings[&session].streams;
            let selected = |i: usize, epoch| {
                json!({
                    "session_id": session, "stream_id": streams[i].observation.stream_id,
                    "source_id": streams[i].source_id.unwrap(),
                    "expected_raw_sha256": streams[i].observation.raw_sha256,
                    "backend_epoch": epoch,
                })
            };
            (
                selected(1, source_clock.epoch()),
                selected(0, reference_clock.epoch()),
            )
        });
        let pairs = (0..=3)
            .map(|i| {
                let b = 160 * i;
                let a = 147 * i;
                assert_eq!(
                    source_clock.config().monotonic_nanos_at(b),
                    reference_clock.config().monotonic_nanos_at(a)
                );
                json!({
                    "source_frame": source_clock.config().tick_at(b),
                    "target_frame": reference_clock.config().tick_at(a),
                    "source_backend_epoch": source_clock.epoch(),
                    "target_backend_epoch": reference_clock.epoch(),
                })
            })
            .collect::<Vec<_>>();
        json!({
            "staging_root":staging.to_string_lossy(),
            "source":source,"reference":reference,
            "source_start":10000,"source_end":10480,"pairs":pairs,
            "gap_observed":false,"reported_latency_frames":7,"consent":true,
            "budget":{"max_drift_ppm":200,"max_latency_frames":100,"max_buffer_frames":1024,
                "max_relation_error_frames":2,"required_error_frames":2,"max_fit_error_frames":2,
                "max_grid_error_frames":2,"max_source_frames":1024,"max_output_frames":1024,
                "chunk_frames":73},
            "destination_lane":lane,"project_anchor_frame":128
        })
    }

    fn assert_derivative_master(f: &Fixture, media: &std::path::Path, wav_pcm: &[u8]) {
        use synvelis_app::{SessionEngineConfig, SessionRoutingEngine};
        use synvelis_player::{EngineConfig, PumpPolicy};
        use synvelis_project::{BuildBudget, BuildMode};
        use synvelis_workspace::EnginePort;
        let mut engine = SessionRoutingEngine::new(SessionEngineConfig {
            media_root: media.to_owned(),
            engine: EngineConfig {
                sample_rate: 44100,
                channels: 2,
                block_frames: 64,
            },
            prefetch: ruviform_media_reader::PrefetchConfig {
                channels: 2,
                sample_rate: 44100,
                block_frames: 64,
                block_count: 8,
            },
            budget: BuildBudget {
                max_nodes: 4096,
                max_connections: 16384,
                max_frames: 64,
            },
            mode: BuildMode::Realtime,
            runtime_instance: synvelis_project::RuntimeInstanceId(1),
            device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
            engine_config_generation: 1,
        });
        {
            let s = f.svc.borrow();
            let session = s.app().workspace().session();
            engine.on_project_revision_for_owner(
                session.project(),
                session.revision(),
                &session.controller().baseline_identity(),
            );
        }
        let actual = engine.run(10, PumpPolicy::Every(1)).unwrap().pcm;
        assert_eq!(actual.len(), 2);
        for (ch, plane) in actual.iter().enumerate() {
            assert_eq!(plane.len(), 640);
            for (frame, v) in plane.iter().enumerate() {
                let expected = frame
                    .checked_sub(128)
                    .filter(|i| *i < 441)
                    .map_or(0.0, |i| {
                        let at = (i * 2 + ch) * 4;
                        f32::from_le_bytes(wav_pcm[at..at + 4].try_into().unwrap())
                    });
                assert_eq!(
                    v.to_bits(),
                    expected.to_bits(),
                    "master frame {frame}, channel {ch}"
                );
            }
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)] // Full actual App recording, separately measured derivation and reload.
    fn native_wire_explicit_measured_derive_preserves_originals_and_plays_absolute_source() {
        use synvelis_project::{ClipExtent, MediaDuration, MediaTimeValue, TimeAnchor};
        // Nested manifest paths include two recording session names. This
        // fixture tests measured derivation, not long-path admission.
        let dir = tmp_dir("native-derive");
        let bundle = dir.join("project");
        let media = bundle.join("media");
        let staging = dir.join("native");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        apply_project(
            &f,
            ProjectOp::AddTrack {
                name: "measured derivative".into(),
            },
        );
        let track = with_live(&f, |p| *p.tracks.keys().next_back().unwrap());
        apply_project(&f, ProjectOp::AddLane { track_id: track });
        if with_live(&f, |p| p.routing.strip_of_track(track).is_none()) {
            apply_project(&f, ProjectOp::AddTrackStrip { track_id: track });
        }
        let lane = with_live(&f, |p| p.tracks[&track].lane_ids[0]);
        let ca = clock(44_100, 503, 0);
        let cb = clock(48_000, 604, 0);
        let mut backend = ScriptedBackend::new(Arc::clone(&ca));
        let (a, fa) = input(&mut backend, Arc::clone(&ca), 44_100, 1, 71, 10000);
        let (b, fb) = input(&mut backend, Arc::clone(&cb), 48_000, 2, 81, 10000);
        f.svc
            .borrow_mut()
            .app_mut()
            .set_recorder_devices(vec![Box::new(a.clone()), Box::new(b.clone())]);
        let began = ok(
            &mut f.rt,
            "syn.recorder.native.start",
            params(lane, &staging),
        );
        let session =
            RecordingSessionId::from_tagged(began["session_id"].as_str().unwrap()).unwrap();
        feed(
            &mut f,
            &a,
            &b,
            &mut VirtualClockDriver::new(Arc::clone(&ca)),
            &mut VirtualClockDriver::new(Arc::clone(&cb)),
        );
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        ok(&mut f.rt, "syn.recorder.commit", json!({}));
        let before = with_live(&f, Clone::clone);
        let request = measured_derive_request(&f, session, lane, &staging, &cb, &ca);
        let count = std::fs::read_dir(media.join("blobs/sha256"))
            .unwrap()
            .count();
        for (field, value) in [("consent", json!(false)), ("gap_observed", json!(true))] {
            let mut bad = request.clone();
            bad[field] = value;
            assert_eq!(
                err(&mut f.rt, "syn.recorder.native.derive", bad).code,
                ruviform_ui::ipc::codes::INVALID_PARAMS,
            );
        }
        let mut bad = request.clone();
        bad["source"]["backend_epoch"] = Value::Null;
        assert_eq!(
            err(&mut f.rt, "syn.recorder.native.derive", bad).code,
            ruviform_ui::ipc::codes::INVALID_PARAMS,
        );
        let mut bad = request.clone();
        bad["pairs"][1]["target_backend_epoch"] = json!(999);
        assert_eq!(
            err(&mut f.rt, "syn.recorder.native.derive", bad).code,
            ruviform_ui::ipc::codes::INVALID_PARAMS,
        );
        let mut bad = request.clone();
        bad["reference"]["expected_raw_sha256"] = json!("sha256:wrong");
        assert_eq!(
            err(&mut f.rt, "syn.recorder.native.derive", bad).code,
            ruviform_ui::ipc::codes::INVALID_PARAMS,
        );
        assert_eq!(with_live(&f, Clone::clone), before);
        assert_eq!(
            std::fs::read_dir(media.join("blobs/sha256"))
                .unwrap()
                .count(),
            count
        );
        let held_staging = dir.join("held-staging");
        std::fs::rename(&staging, &held_staging).unwrap();
        assert_eq!(
            err(&mut f.rt, "syn.recorder.native.derive", request.clone()).code,
            ruviform_ui::ipc::codes::SERVICE_ERROR,
        );
        std::fs::rename(&held_staging, &staging).unwrap();
        let held = dir.join("held-media");
        std::fs::rename(&media, &held).unwrap();
        std::fs::write(&media, b"not selected media").unwrap();
        assert_eq!(
            err(&mut f.rt, "syn.recorder.native.derive", request.clone()).code,
            ruviform_ui::ipc::codes::SERVICE_ERROR,
        );
        std::fs::remove_file(&media).unwrap();
        std::fs::rename(&held, &media).unwrap();
        assert_eq!(with_live(&f, Clone::clone), before);
        let response = ok(&mut f.rt, "syn.recorder.native.derive", request.clone());
        assert_eq!(response["outcome"], "applied");
        let row: synvelis_project::native_derivation_data::NativeDerivedRecording =
            serde_json::from_value(response["recording"].clone()).unwrap();
        assert_eq!(row.derivation.source.backend_epoch, 604);
        assert_eq!(row.derivation.reference.backend_epoch, 503);
        assert_eq!(row.derivation.output.start, 10000);
        assert_eq!(row.derivation.output.end, 10441);
        assert_eq!(row.derivation.input_step, (160, 147));
        assert_eq!(row.derivation.grid_error_frames, 0);
        let verified =
            synvelis_player::open_blob_verified(&media, &row.derivation.derived_canonical_sha256)
                .unwrap();
        let wav = std::fs::read(verified.path).unwrap();
        let samples = recording_wav_pcm(&wav);
        assert_eq!(samples.len(), 441 * 8);
        assert_eq!(
            row.derivation.derived_pcm_sha256,
            format!("sha256:{:x}", Sha256::digest(samples))
        );
        with_live(&f, |p| {
            assert_eq!(
                p.recording.native_recordings,
                before.recording.native_recordings
            );
            assert_eq!(p.sources.len(), before.sources.len() + 1);
            let clip = &p.clips[&row.initial_clip_id];
            assert_eq!(clip.source_id, row.source_id);
            assert_eq!(
                clip.placement.anchor,
                TimeAnchor::Absolute(MediaTimeValue::new(128, 1, 44100).unwrap())
            );
            assert_eq!(
                clip.placement.extent,
                ClipExtent::Absolute(MediaDuration::new(441, 1, 44100).unwrap())
            );
        });
        assert_derivative_master(&f, &media, samples);
        let again = ok(&mut f.rt, "syn.recorder.native.derive", request.clone());
        assert_eq!(again["outcome"], "already_applied");
        assert_eq!(again["revision"], response["revision"]);
        assert_eq!(again["recording"], response["recording"]);
        ok(&mut f.rt, "syn.project.undo", json!({}));
        assert_eq!(with_live(&f, Clone::clone), before);
        ok(&mut f.rt, "syn.project.redo", json!({}));
        assert_derivative_master(&f, &media, samples);
        ok(&mut f.rt, "syn.project.save", json!({}));
        ok(
            &mut f.rt,
            "syn.project.open",
            json!({"path":bundle.to_string_lossy()}),
        );
        assert_eq!(
            recording_info(&mut f)["native_derivations"][0],
            response["recording"]
        );
        assert_derivative_master(&f, &media, samples);
        assert_eq!(
            ok(&mut f.rt, "syn.recorder.native.derive", request)["outcome"],
            "already_applied"
        );
        let expected = [pcm(&fa, 10000, 501, 1), pcm(&fb, 10000, 701, 2)];
        let areas = NativeBatchManifest::load(&staging, session)
            .unwrap()
            .areas(&staging)
            .unwrap();
        for (i, stream) in before.recording.native_recordings[&session]
            .streams
            .iter()
            .enumerate()
        {
            assert_eq!(
                std::fs::read(areas[i].media_path(stream.observation.stream_index)).unwrap(),
                expected[i]
            );
            let blob = synvelis_player::open_blob_verified(
                &media,
                stream.observation.canonical_sha256.as_deref().unwrap(),
            )
            .unwrap();
            assert_eq!(
                recording_wav_pcm(&std::fs::read(blob.path).unwrap()),
                expected[i]
            );
        }
    }
}

// The new layer uses the existing track/lane/source/clip graph. This is
// a product App wire and real Player graph regression, not a comp renderer
// or independent overlay implementation.
mod layered_wire {
    use super::*;
    use synvelis_app::{SessionEngineConfig, SessionRoutingEngine};
    use synvelis_player::{EngineConfig, PumpPolicy};
    use synvelis_project::{BuildBudget, BuildMode, ClipId, RecordingSessionId};
    use synvelis_workspace::EnginePort;

    fn seed_layer_project(f: &Fixture) -> synvelis_project::LaneId {
        apply_project(
            f,
            ProjectOp::AddTrack {
                name: "record layers".into(),
            },
        );
        let track = with_live(f, |p| *p.tracks.keys().next_back().unwrap());
        apply_project(f, ProjectOp::AddLane { track_id: track });
        apply_project(
            f,
            ProjectOp::RegisterClockEpoch {
                description: "fixture".into(),
            },
        );
        with_live(f, |p| *p.tracks[&track].lane_ids.last().unwrap())
    }

    fn capture(
        f: &mut Fixture,
        lane: synvelis_project::LaneId,
        staging: &std::path::Path,
        entry: &str,
        seed: u32,
    ) -> RecordingSessionId {
        let device = inject_device(f, 2);
        let mut request = start_params(lane, staging);
        request["targets"][0]["channels"] = json!(2);
        request["streams"][0]["taps"][0]["channel_map"] = json!([0, 1]);
        let started = ok(&mut f.rt, entry, request);
        if entry == "syn.recorder.layer.start" {
            assert_eq!(started["mode"], "layered");
            assert_eq!(recorder_status(f)["mode"], "layered");
        }
        let session =
            RecordingSessionId::from_tagged(started["session_id"].as_str().unwrap()).unwrap();
        let stream = device.stream(0);
        let mut stream = stream.lock().unwrap();
        stream.pcm = MockPcm { seed };
        stream.deliver(512);
        drop(stream);
        ok(&mut f.rt, "syn.recorder.pump", json!({}));
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        session
    }

    fn expected_raw(seed: u32) -> Vec<u8> {
        MockPcm { seed }
            .block_pcm(0, 512, 2)
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect()
    }

    fn assert_actual_mix(f: &Fixture, media: &std::path::Path, layers: &[u32]) {
        let mut engine = SessionRoutingEngine::new(SessionEngineConfig {
            media_root: media.to_owned(),
            engine: EngineConfig {
                sample_rate: 48000,
                channels: 2,
                block_frames: 64,
            },
            prefetch: ruviform_media_reader::PrefetchConfig {
                channels: 2,
                sample_rate: 48000,
                block_frames: 64,
                block_count: 8,
            },
            budget: BuildBudget {
                max_nodes: 4096,
                max_connections: 16384,
                max_frames: 64,
            },
            mode: BuildMode::Realtime,
            runtime_instance: synvelis_project::RuntimeInstanceId(1),
            device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
            engine_config_generation: 1,
        });
        {
            let service = f.svc.borrow();
            let session = service.app().workspace().session();
            // Prepare a fresh actual production routing graph from this
            // authoritative snapshot, without editing its Undo history.
            engine.on_project_revision_for_owner(
                session.project(),
                session.revision(),
                &session.controller().baseline_identity(),
            );
        }
        let actual = engine.run(1, PumpPolicy::Every(1)).unwrap().pcm;
        assert_eq!(actual.len(), 2);
        for (ch, plane) in actual.iter().enumerate() {
            assert_eq!(plane.len(), 64);
            for (frame, sample) in plane.iter().enumerate() {
                let want = layers
                    .iter()
                    .map(|seed| {
                        MockPcm { seed: *seed }
                            .sample(u64::try_from(frame).unwrap(), u32::try_from(ch).unwrap())
                    })
                    .sum::<f32>();
                assert_eq!(
                    sample.to_bits(),
                    want.to_bits(),
                    "master frame {frame} channel {ch}"
                );
            }
        }
    }

    fn assert_layer(
        f: &Fixture,
        old: ClipId,
        session: RecordingSessionId,
        media: &std::path::Path,
        staging: &std::path::Path,
        seed: u32,
    ) -> ClipId {
        let area = synvelis_recording::StagingArea::open(staging, session).unwrap();
        let raw = expected_raw(seed);
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), raw);
        let manifest = synvelis_recording::read_commit_manifest(&area)
            .unwrap()
            .unwrap();
        let stream = &manifest.payload.streams[0];
        let placement = stream.layer.as_ref().unwrap();
        assert_eq!(area.manifest.layered_track, Some(placement.track_id));
        with_live(f, |project| {
            assert_eq!(project.clips.len(), 2);
            let clip = *project.clips.keys().find(|id| **id != old).unwrap();
            let layer = &project.clips[&clip];
            let original = &project.clips[&old];
            let take = project
                .recording
                .takes
                .values()
                .find(|take| take.session_id == session)
                .unwrap();
            assert_eq!(take.lane_id, original.lane_id);
            assert_eq!(take.source_id, layer.source_id);
            assert_eq!(placement.lane_id, layer.lane_id);
            assert_ne!(layer.lane_id, original.lane_id);
            assert_eq!(
                project.lanes[&layer.lane_id].track_id,
                project.lanes[&original.lane_id].track_id
            );
            assert_eq!(
                project.tracks[&placement.track_id].lane_ids,
                [original.lane_id, layer.lane_id]
            );
            let source = &project.sources[&layer.source_id];
            let blob = synvelis_player::open_blob_verified(media, &source.content_digest).unwrap();
            let bytes = std::fs::read(blob.path).unwrap();
            assert_eq!(recording_wav_pcm(&bytes), raw);
            assert_eq!(
                format!("sha256:{:x}", Sha256::digest(&bytes)),
                source.content_digest
            );
            clip
        })
    }

    #[test]
    fn explicit_layer_preserves_original_and_adds_real_player_pcm_with_one_commit_undo() {
        let dir = tmp_dir("layered-recording");
        let bundle = dir.join("project");
        let media = bundle.join("media");
        let staging = dir.join("captures");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        let lane = seed_layer_project(&f);
        let track = with_live(&f, |p| p.lanes[&lane].track_id);
        if with_live(&f, |p| p.routing.strip_of_track(track).is_none()) {
            apply_project(&f, ProjectOp::AddTrackStrip { track_id: track });
        }
        let first = capture(&mut f, lane, &staging, "syn.recorder.start", 7);
        ok(&mut f.rt, "syn.recorder.commit", json!({}));
        let old = with_live(&f, |p| *p.clips.keys().next().unwrap());
        let original = with_live(&f, |p| p.clips[&old].clone());
        assert_actual_mix(&f, &media, &[7]);

        // An ordinary second recording into an occupied lane still creates
        // a separate take/source but never an implicit layer or replacement.
        capture(&mut f, lane, &staging, "syn.recorder.start", 8);
        let ordinary = ok(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(ordinary["clips_committed"], 0);
        assert_eq!(with_live(&f, |p| p.clips.len()), 1);
        assert_actual_mix(&f, &media, &[7]);

        let mut looped = start_params(lane, &staging);
        looped["loop_start"] = json!(0);
        looped["loop_end"] = json!(960);
        err(&mut f.rt, "syn.recorder.layer.start", looped);
        let selected = capture(&mut f, lane, &staging, "syn.recorder.layer.start", 9);
        assert_eq!(with_live(&f, |p| p.clips.len()), 1);
        let report = ok(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(report["clips_committed"], 1);
        let layer = assert_layer(&f, old, selected, &media, &staging, 9);
        assert_eq!(with_live(&f, |p| p.clips[&old].clone()), original);
        assert_actual_mix(&f, &media, &[7, 9]);

        ok(&mut f.rt, "syn.project.undo", json!({}));
        assert_eq!(with_live(&f, |p| p.clips.len()), 1);
        assert_eq!(with_live(&f, |p| p.tracks[&track].lane_ids.clone()), [lane]);
        assert_actual_mix(&f, &media, &[7]);
        // The original Track's raw ID cannot be reused as a distinct Layer
        // lane, even though no Lane has this typed identity.
        let area = synvelis_recording::StagingArea::open(&staging, selected).unwrap();
        let mut conflicting = synvelis_recording::read_commit_manifest(&area)
            .unwrap()
            .unwrap();
        conflicting.payload.streams[0]
            .layer
            .as_mut()
            .unwrap()
            .lane_id = synvelis_project::LaneId::new(track.raw());
        conflicting.identity.content_hash =
            synvelis_recording::commit::payload_hash(&conflicting.payload).unwrap();
        let refused = with_live(&f, |project| {
            synvelis_recording::commit::validate_commit(project, &conflicting).unwrap_err()
        });
        assert!(refused.to_string().contains("layer lane ID already used"));
        ok(&mut f.rt, "syn.project.redo", json!({}));
        assert_eq!(assert_layer(&f, old, selected, &media, &staging, 9), layer);
        assert_actual_mix(&f, &media, &[7, 9]);

        apply_project(
            &f,
            ProjectOp::SetClipMuted {
                clip_id: layer,
                muted: true,
            },
        );
        assert_actual_mix(&f, &media, &[7]);
        ok(&mut f.rt, "syn.project.undo", json!({}));
        ok(&mut f.rt, "syn.project.save", json!({}));
        ok(
            &mut f.rt,
            "syn.project.open",
            json!({"path":bundle.to_string_lossy()}),
        );
        assert_eq!(assert_layer(&f, old, selected, &media, &staging, 9), layer);
        assert_actual_mix(&f, &media, &[7, 9]);
        let first_area = synvelis_recording::StagingArea::open(&staging, first).unwrap();
        assert_eq!(
            std::fs::read(first_area.media_path(0)).unwrap(),
            expected_raw(7)
        );
    }
    #[test]
    fn faulted_explicit_layer_preserves_original_and_recoverable_raw_without_layer_adoption() {
        let dir = tmp_dir("layered-recording-fault");
        let media = dir.join("project/media");
        let staging = dir.join("captures");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        let lane = seed_layer_project(&f);
        let track = with_live(&f, |p| p.lanes[&lane].track_id);
        if with_live(&f, |p| p.routing.strip_of_track(track).is_none()) {
            apply_project(&f, ProjectOp::AddTrackStrip { track_id: track });
        }
        capture(&mut f, lane, &staging, "syn.recorder.start", 7);
        ok(&mut f.rt, "syn.recorder.commit", json!({}));
        let old = with_live(&f, |p| p.clips.clone());
        let sources = with_live(&f, |p| p.sources.clone());
        let device = inject_device(&f, 2);
        let mut request = start_params(lane, &staging);
        request["targets"][0]["channels"] = json!(2);
        request["streams"][0]["taps"][0]["channel_map"] = json!([0, 1]);
        let started = ok(&mut f.rt, "syn.recorder.layer.start", request);
        let session =
            RecordingSessionId::from_tagged(started["session_id"].as_str().unwrap()).unwrap();
        let stream = device.stream(0);
        {
            let mut stream = stream.lock().unwrap();
            stream.pcm = MockPcm { seed: 9 };
            stream.deliver(256);
        }
        assert_eq!(
            ok(&mut f.rt, "syn.recorder.pump", json!({}))["faulted"],
            false
        );
        stream.lock().unwrap().raise(DeviceError::StreamInvalidated);
        assert_eq!(
            ok(&mut f.rt, "syn.recorder.pump", json!({}))["faulted"],
            true
        );
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        let area = synvelis_recording::StagingArea::open(&staging, session).unwrap();
        let raw = MockPcm { seed: 9 }
            .block_pcm(0, 256, 2)
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), raw);
        let report = ok(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(report["outcome"], "nothing-committed");
        assert_eq!(recorder_status(&mut f)["state"], "stopped");
        assert_eq!(with_live(&f, |p| p.clips.clone()), old);
        assert_eq!(with_live(&f, |p| p.sources.clone()), sources);
        assert_eq!(with_live(&f, |p| p.tracks[&track].lane_ids.clone()), [lane]);
        assert_actual_mix(&f, &media, &[7]);
        ok(&mut f.rt, "syn.recorder.discard", json!({}));
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), raw);
        assert_eq!(recorder_status(&mut f)["state"], "idle");
    }
}

// Actual explicitly authorized App input → writer → canonical retained PCM
// → Body-only Play → one explicit range edit. Synthetic input only.
mod punch_handle_wire {
    use super::*;
    use synvelis_app::{SessionEngineConfig, SessionRoutingEngine};
    use synvelis_player::{EngineConfig, PumpPolicy};
    use synvelis_project::{
        BuildBudget, BuildMode, ClipExtent, ClipId, ClipPlacement, CounterIdGenerator,
        InMemoryStore, MusicalDuration, MusicalTick, Project, ProjectController, ProjectRevision,
        ProjectStore, RecordingSessionId, SCHEMA_VERSION, SnapshotEnvelope, TimeAnchor,
    };
    use synvelis_recording::{StagingArea, punch_capture::inspect_punch_capture};
    use synvelis_workspace::EnginePort;

    fn seed(f: &Fixture) -> synvelis_project::LaneId {
        apply_project(
            f,
            ProjectOp::AddTrack {
                name: "punch".into(),
            },
        );
        let track = with_live(f, |p| *p.tracks.keys().next_back().unwrap());
        apply_project(f, ProjectOp::AddLane { track_id: track });
        if with_live(f, |p| p.routing.strip_of_track(track).is_none()) {
            apply_project(f, ProjectOp::AddTrackStrip { track_id: track });
        }
        apply_project(
            f,
            ProjectOp::RegisterClockEpoch {
                description: "handle fixture".into(),
            },
        );
        // At 120 BPM, PPQN 960 and 48 KHz exactly 25 frames/tick.
        apply_project(
            f,
            ProjectOp::SetPunchMarks {
                punch_in: Some(MusicalTick::new(12)),
                punch_out: Some(MusicalTick::new(28)),
            },
        );
        with_live(f, |p| p.tracks[&track].lane_ids[0])
    }

    fn request(lane: synvelis_project::LaneId, staging: &std::path::Path) -> Value {
        let mut params = start_params(lane, staging);
        params["stop"] = json!(40); // session frame 1000
        params["targets"][0]["channels"] = json!(2);
        params["streams"][0]["taps"][0]["channel_map"] = json!([0, 1]);
        params["handles"] = json!({
            "pre_frames":100,"post_frames":200,"max_pcm_bytes":5600,"retention":"keep-for-review"
        });
        params
    }

    fn start(
        f: &mut Fixture,
        lane: synvelis_project::LaneId,
        stage: &std::path::Path,
    ) -> (RecordingSessionId, FakeInputDevice) {
        let device = inject_device(f, 2);
        let started = ok(
            &mut f.rt,
            "syn.recorder.handles.start",
            request(lane, stage),
        );
        assert_eq!(started["mode"], "punch_handles");
        let session =
            RecordingSessionId::from_tagged(started["session_id"].as_str().unwrap()).unwrap();
        (session, device)
    }

    fn feed(f: &mut Fixture, device: &FakeInputDevice, chunks: &[u32]) {
        let stream = device.stream(0);
        for &frames in chunks {
            {
                let mut state = stream.lock().unwrap();
                state.pcm = MockPcm { seed: 17 };
                state.deliver(frames);
            }
            assert_eq!(
                ok(&mut f.rt, "syn.recorder.pump", json!({}))["faulted"],
                false
            );
        }
    }

    fn raw(begin: u64, frames: u32) -> Vec<u8> {
        MockPcm { seed: 17 }
            .block_pcm(begin, frames, 2)
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect()
    }

    fn expect_raw(
        stage: &std::path::Path,
        session: RecordingSessionId,
        begin: u64,
        frames: u32,
    ) -> StagingArea {
        let area = StagingArea::open(stage, session).unwrap();
        assert_eq!(
            std::fs::read(area.media_path(0)).unwrap(),
            raw(begin, frames)
        );
        area
    }

    fn assert_player_pcm(f: &Fixture, media: &std::path::Path, audible: std::ops::Range<usize>) {
        let mut engine = SessionRoutingEngine::new(SessionEngineConfig {
            media_root: media.to_owned(),
            engine: EngineConfig {
                sample_rate: 48000,
                channels: 2,
                block_frames: 64,
            },
            prefetch: ruviform_media_reader::PrefetchConfig {
                channels: 2,
                sample_rate: 48000,
                block_frames: 64,
                block_count: 32,
            },
            budget: BuildBudget {
                max_nodes: 4096,
                max_connections: 16384,
                max_frames: 64,
            },
            mode: BuildMode::Realtime,
            runtime_instance: synvelis_project::RuntimeInstanceId(1),
            device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
            engine_config_generation: 1,
        });
        {
            let service = f.svc.borrow();
            let session = service.app().workspace().session();
            engine.on_project_revision_for_owner(
                session.project(),
                session.revision(),
                &session.controller().baseline_identity(),
            );
        }
        let pcm = engine.run(16, PumpPolicy::Every(1)).unwrap().pcm;
        assert_eq!(pcm.len(), 2);
        for (ch, plane) in pcm.iter().enumerate() {
            assert_eq!(plane.len(), 1024);
            for (frame, sample) in plane.iter().enumerate() {
                let expected = if audible.contains(&frame) {
                    MockPcm { seed: 17 }
                        .sample(u64::try_from(frame).unwrap(), u32::try_from(ch).unwrap())
                } else {
                    0.0
                };
                assert_eq!(
                    sample.to_bits(),
                    expected.to_bits(),
                    "Master frame {frame}, channel {ch}"
                );
            }
        }
    }

    fn verify_ordinary_default(
        f: &mut Fixture,
        lane: synvelis_project::LaneId,
        staging: &std::path::Path,
    ) {
        let device = inject_device(f, 2);
        let before = with_live(f, Clone::clone);
        let mut denied = request(lane, staging);
        denied["handles"]["retention"] = Value::Null;
        err(&mut f.rt, "syn.recorder.handles.start", denied);
        let mut denied = request(lane, staging);
        denied["handles"]["max_pcm_bytes"] = json!(5599);
        err(&mut f.rt, "syn.recorder.handles.start", denied);
        assert_eq!(with_live(f, Clone::clone), before);
        let mut zero = request(lane, staging);
        zero.as_object_mut().unwrap().remove("handles");
        let started = ok(&mut f.rt, "syn.recorder.handles.start", zero);
        assert!(started.get("mode").is_none());
        let session =
            RecordingSessionId::from_tagged(started["session_id"].as_str().unwrap()).unwrap();
        feed(f, &device, &[197, 303, 500]);
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        let area = expect_raw(staging, session, 300, 400);
        assert!(area.manifest.punch_handles.is_none());
        ok(&mut f.rt, "syn.recorder.discard", json!({}));
        assert!(with_live(f, |p| p.clips.is_empty()
            && p.recording.punch_handle_recordings.is_empty()));
    }

    fn assert_source(
        f: &Fixture,
        session: RecordingSessionId,
        media: &std::path::Path,
        frames: u32,
    ) -> ClipId {
        with_live(f, |p| {
            let record = &p.recording.punch_handle_recordings[&session];
            assert_eq!(record.capture.requested_pre, 100);
            assert_eq!(record.capture.requested_post, 200);
            let row = &record.streams[0];
            let origin = &row.origin;
            assert_eq!(origin.source_frames, u64::from(frames));
            assert_eq!(
                origin.raw_sha256,
                format!("sha256:{:x}", Sha256::digest(raw(200, frames)))
            );
            let digest = &p.sources[&row.source_id].content_digest;
            assert_eq!(origin.canonical_sha256, *digest);
            let blob = synvelis_player::open_blob_verified(media, digest).unwrap();
            let bytes = std::fs::read(blob.path).unwrap();
            assert_eq!(format!("sha256:{:x}", Sha256::digest(&bytes)), *digest);
            assert_eq!(recording_wav_pcm(&bytes), raw(200, frames));
            let selection_bytes =
                serde_json::to_vec(&(record.session_id, record.capture, &record.streams)).unwrap();
            assert_eq!(
                record.provenance_sha256,
                format!("sha256:{:x}", Sha256::digest(selection_bytes))
            );
            let applied = &p.recording.applied_commits[&session];
            assert_eq!(applied.source_ids, [row.source_id]);
            assert_eq!(applied.take_ids.len(), 1);
            let take = &p.recording.takes[&applied.take_ids[0]];
            assert_eq!(take.segment_ids.len(), 1);
            let body = &p.recording.segments[&take.segment_ids[0]];
            assert_eq!(
                (
                    body.session_range.start().value(),
                    body.session_range.end().value()
                ),
                (300, 700)
            );
            assert_eq!(
                (
                    body.source_range.start().value(),
                    body.source_range.end().value()
                ),
                (100, 500)
            );
            assert_eq!(applied.clip_ids.len(), 1);
            applied.clip_ids[0]
        })
    }

    fn edit_params(clip: ClipId, start: i64, end: i64, tick: i64, duration: i64) -> Value {
        json!({"clip_id":clip.to_tagged(),
            "source_range":SourceRange::try_new(SourceFrame::new(start).unwrap(),SourceFrame::new(end).unwrap()).unwrap(),
            "placement":ClipPlacement {
                anchor:TimeAnchor::Musical(MusicalTick::new(tick)),
                extent:ClipExtent::Musical(MusicalDuration::new(duration).unwrap()),
            }
        })
    }

    fn assert_version_and_provenance(
        before: &Project,
        adopted: &Project,
        session: RecordingSessionId,
    ) {
        assert_eq!(SCHEMA_VERSION, 34);
        let snapshot = |project: &Project, version: u32| {
            let mut store = InMemoryStore::new();
            let envelope = SnapshotEnvelope {
                schema_version: version,
                project_id: project.project_id,
                revision: ProjectRevision(0),
                project: project.clone(),
            };
            store
                .save(
                    &project.project_id.to_tagged(),
                    envelope.revision,
                    &serde_json::to_vec(&envelope).unwrap(),
                )
                .unwrap();
            store
        };
        let mut reopened = ProjectController::new(
            before.clone(),
            Box::new(CounterIdGenerator::new(before.id_watermark)),
        );
        reopened.load(&snapshot(before, 31)).unwrap();
        assert_eq!(reopened.live(), before);
        assert!(matches!(reopened.load(&snapshot(adopted,31)),
            Err(synvelis_project::Error::Validation(reason)) if reason.contains("explicit retained Punch handles require schema")));
        assert_eq!(reopened.live(), before);
        let mut drifted = adopted.clone();
        drifted
            .recording
            .punch_handle_recordings
            .get_mut(&session)
            .unwrap()
            .capture
            .requested_pre += 1;
        assert!(matches!(reopened.load(&snapshot(&drifted,SCHEMA_VERSION)),
            Err(synvelis_project::Error::Validation(reason)) if reason.contains("provenance differs from digest")));
        assert_eq!(reopened.live(), before);
    }

    #[test]
    #[allow(clippy::too_many_lines)] // Complete actual Record and explicit edit lifecycle.
    fn explicit_punch_handles_keep_full_pcm_but_play_only_body_until_one_undoable_edit() {
        let dir = tmp_dir("explicit-punch-handles");
        let bundle = dir.join("project");
        let media = bundle.join("media");
        let staging = dir.join("captures");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        let lane = seed(&f);
        let before = with_live(&f, Clone::clone);
        verify_ordinary_default(&mut f, lane, &staging);
        let (session, device) = start(&mut f, lane, &staging);
        feed(&mut f, &device, &[197, 303, 500]);
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        let area = expect_raw(&staging, session, 200, 700);
        // A late callback through the actual prior input handle adds nothing.
        device.stream(0).lock().unwrap().deliver(100);
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), raw(200, 700));
        let stopped = recorder_status(&mut f);
        assert_eq!(stopped["mode"], "punch_handles");
        assert_eq!(stopped["streams"][0]["completion"], "body_complete");
        let held = dir.join("held-media");
        let existed = media.exists();
        if existed {
            std::fs::rename(&media, &held).unwrap();
        }
        std::fs::write(&media, b"not a media root").unwrap();
        let stopped_project = with_live(&f, Clone::clone);
        err(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(with_live(&f, Clone::clone), stopped_project);
        assert_eq!(recorder_status(&mut f)["state"], "stopped");
        std::fs::remove_file(&media).unwrap();
        if existed {
            std::fs::rename(&held, &media).unwrap();
        }
        let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(committed["mode"], "punch_handles");
        assert_eq!(committed["sources_committed"], 1);
        assert_eq!(committed["clips_committed"], 1);
        let clip = assert_source(&f, session, &media, 700);
        assert_eq!(
            with_live(&f, |p| p.clips[&clip]
                .playback
                .source_region
                .start()
                .value()),
            100
        );
        assert_eq!(
            with_live(&f, |p| p.clips[&clip].playback.source_region.end().value()),
            500
        );
        assert_player_pcm(&f, &media, 300..700);
        ok(&mut f.rt, "syn.project.undo", json!({}));
        assert!(with_live(&f, |p| p.clips.is_empty()
            && p.recording.punch_handle_recordings.is_empty()));
        ok(&mut f.rt, "syn.project.redo", json!({}));
        assert_eq!(assert_source(&f, session, &media, 700), clip);
        assert_player_pcm(&f, &media, 300..700);
        let adopted = with_live(&f, Clone::clone);
        err(
            &mut f.rt,
            "syn.recorder.handles.select",
            edit_params(clip, 0, 725, 8, 29),
        );
        assert_eq!(with_live(&f, Clone::clone), adopted);
        ok(
            &mut f.rt,
            "syn.recorder.handles.select",
            edit_params(clip, 0, 700, 8, 28),
        );
        assert_player_pcm(&f, &media, 200..900);
        ok(&mut f.rt, "syn.project.undo", json!({}));
        assert_eq!(with_live(&f, Clone::clone), adopted);
        assert_player_pcm(&f, &media, 300..700);
        ok(&mut f.rt, "syn.project.redo", json!({}));
        assert_player_pcm(&f, &media, 200..900);
        assert_version_and_provenance(&before, &adopted, session);
        ok(&mut f.rt, "syn.project.save", json!({}));
        ok(
            &mut f.rt,
            "syn.project.open",
            json!({"path":bundle.to_string_lossy()}),
        );
        assert_eq!(assert_source(&f, session, &media, 700), clip);
        assert_player_pcm(&f, &media, 200..900);
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), raw(200, 700));
    }

    #[test]
    fn incomplete_body_and_cancel_are_review_only_short_actual_post_is_adoptable() {
        let dir = tmp_dir("partial-punch-handles");
        let media = dir.join("project/media");
        let staging = dir.join("captures");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        let lane = seed(&f);
        let (partial, device) = start(&mut f, lane, &staging);
        feed(&mut f, &device, &[500]);
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        let area = expect_raw(&staging, partial, 200, 300);
        assert_eq!(
            recorder_status(&mut f)["streams"][0]["completion"],
            "recoverable_prefix"
        );
        err(&mut f.rt, "syn.recorder.commit", json!({}));
        assert!(with_live(&f, |p| p.sources.is_empty() && p.clips.is_empty()));
        ok(&mut f.rt, "syn.recorder.discard", json!({}));
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), raw(200, 300));

        let (cancelled, device) = start(&mut f, lane, &staging);
        feed(&mut f, &device, &[450]);
        ok(&mut f.rt, "syn.recorder.discard", json!({}));
        let cancelled_area = expect_raw(&staging, cancelled, 200, 250);
        assert_eq!(
            inspect_punch_capture(&cancelled_area).unwrap()[0].status,
            synvelis_recording::punch_capture::HandleCaptureStatus::RecoverablePrefix
        );
        assert!(with_live(&f, |p| p.sources.is_empty() && p.clips.is_empty()));

        let (short, device) = start(&mut f, lane, &staging);
        feed(&mut f, &device, &[750]);
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        let short_area = expect_raw(&staging, short, 200, 550);
        assert_eq!(
            recorder_status(&mut f)["streams"][0]["completion"],
            "body_complete"
        );
        ok(&mut f.rt, "syn.recorder.commit", json!({}));
        let clip = assert_source(&f, short, &media, 550);
        assert_player_pcm(&f, &media, 300..700);
        err(
            &mut f.rt,
            "syn.recorder.handles.select",
            edit_params(clip, 100, 700, 12, 24),
        );
        ok(
            &mut f.rt,
            "syn.recorder.handles.select",
            edit_params(clip, 100, 550, 12, 18),
        );
        assert_player_pcm(&f, &media, 300..750);
        assert_eq!(
            std::fs::read(short_area.media_path(0)).unwrap(),
            raw(200, 550)
        );
    }

    #[test]
    fn directory_backup_punch_verifies_raw_handles_and_reopens_the_actual_body() {
        let dir = tmp_dir("backup-punch");
        let stage = dir.join("captures");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        let lane = seed(&f);
        let (session, device) = start(&mut f, lane, &stage);
        feed(&mut f, &device, &[750]);
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        ok(&mut f.rt, "syn.recorder.commit", json!({}));
        ok(&mut f.rt, "syn.project.save", json!({}));
        let clip = assert_source(&f, session, &dir.join("project/media"), 550);
        finalized_backup::reject_history(
            &mut f,
            &dir,
            &stage,
            "invalid-finalized-recording-profile",
            |p| {
                let record = p
                    .recording
                    .punch_handle_recordings
                    .get_mut(&session)
                    .unwrap();
                // An internally consistent receipt for Body alone omits the handles.
                record.streams[0].origin.raw_sha256 =
                    format!("sha256:{:x}", Sha256::digest(raw(300, 400)));
                let bytes =
                    serde_json::to_vec(&(session, record.capture, &record.streams)).unwrap();
                record.provenance_sha256 = format!("sha256:{:x}", Sha256::digest(bytes));
            },
        );
        let mut fresh =
            finalized_backup::reopen_copy(f, &dir, &stage, "finalized-recording-directory/1");
        let media = dir.join("backup/media");
        assert_eq!(assert_source(&fresh, session, &media, 550), clip);
        assert_player_pcm(&fresh, &media, 300..700);
        ok(
            &mut fresh.rt,
            "syn.recorder.handles.select",
            edit_params(clip, 0, 550, 8, 22),
        );
        assert_player_pcm(&fresh, &media, 200..750);
    }

    fn retained_comp_group(
        f: &Fixture,
        lane: synvelis_project::LaneId,
        take: synvelis_project::TakeId,
        rate: u32,
    ) -> (synvelis_project::TakeGroupId, synvelis_project::CompId) {
        use synvelis_project::{CompOp, MusicalRange, ProjectRange};
        apply_synvelis(
            f,
            SynvelisOp::Comp(CompOp::RegisterTakeGroup {
                lane_id: lane,
                target_range: ProjectRange::Musical(
                    MusicalRange::try_new(MusicalTick::new(8), MusicalTick::new(36)).unwrap(),
                ),
                take_ids: vec![take],
                source_rate: rate,
            }),
        );
        let group = with_live(f, |p| *p.comp.take_groups.keys().next_back().unwrap());
        apply_synvelis(
            f,
            SynvelisOp::Comp(CompOp::CreateComp {
                take_group_id: group,
            }),
        );
        (
            group,
            with_live(f, |p| *p.comp.comps.keys().next_back().unwrap()),
        )
    }

    fn reject_comp_candidate(f: &Fixture, op: synvelis_project::CompOp) {
        let before = with_live(f, Clone::clone);
        {
            let mut svc = f.svc.borrow_mut();
            let session = svc.app_mut().workspace_mut().session_mut();
            let revision = session.revision();
            assert!(session.apply(SynvelisOp::Comp(op), revision).is_err());
            assert_eq!(session.revision(), revision);
        }
        assert_eq!(with_live(f, Clone::clone), before);
    }

    #[test]
    #[allow(clippy::too_many_lines)] // Actual recorded receipt, Comp activation and one Undo/Save/reopen.
    fn explicit_punch_existing_source_comp_respects_actual_handles_and_rate() {
        use synvelis_project::{
            CompCandidateRef, CompOp, MusicalRange, PlaybackMapping, ProjectRange,
        };
        let dir = tmp_dir("explicit-punch-comp");
        let bundle = dir.join("project");
        let media = bundle.join("media");
        let staging = dir.join("captures");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        let lane = seed(&f);
        let (session, device) = start(&mut f, lane, &staging);
        feed(&mut f, &device, &[197, 303, 500]);
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        let raw_area = expect_raw(&staging, session, 200, 700);
        ok(&mut f.rt, "syn.recorder.commit", json!({}));
        let clip = assert_source(&f, session, &media, 700);
        let original = with_live(&f, Clone::clone);
        let source = original.clips[&clip].source_id;
        let take = *original.recording.takes.keys().next().unwrap();
        assert_player_pcm(&f, &media, 300..700);
        let mr = |a, b| {
            ProjectRange::Musical(
                MusicalRange::try_new(MusicalTick::new(a), MusicalTick::new(b)).unwrap(),
            )
        };
        let handle =
            |end| SourceRange::try_new(SourceFrame::ZERO, SourceFrame::new(end).unwrap()).unwrap();
        let candidate = |end| CompCandidateRef::ExistingSource {
            source_id: source,
            handle: handle(end),
            play_from: SourceFrame::ZERO,
        };
        let region = |comp_id, range, source| CompOp::AddCompRegion {
            comp_id,
            project_range: range,
            candidate: source,
            mapping: PlaybackMapping::Natural,
        };
        let (wrong_group, wrong_comp) = retained_comp_group(&f, lane, take, 44100);
        reject_comp_candidate(&f, region(wrong_comp, mr(8, 36), candidate(700)));
        reject_comp_candidate(
            &f,
            region(
                wrong_comp,
                mr(12, 28),
                CompCandidateRef::Take {
                    take_id: take,
                    source_offset: SourceFrame::new(100).unwrap(),
                },
            ),
        );
        apply_synvelis(
            &f,
            SynvelisOp::Comp(CompOp::RemoveComp {
                comp_id: wrong_comp,
            }),
        );
        apply_synvelis(
            &f,
            SynvelisOp::Comp(CompOp::UnregisterTakeGroup {
                take_group_id: wrong_group,
            }),
        );
        let (group, body_comp) = retained_comp_group(&f, lane, take, 48000);
        // The ordinary Take retains Body-only coverage; it cannot claim
        // earlier or later captured handles by enlarging its region.
        reject_comp_candidate(
            &f,
            region(
                body_comp,
                mr(8, 36),
                CompCandidateRef::Take {
                    take_id: take,
                    source_offset: SourceFrame::ZERO,
                },
            ),
        );
        apply_synvelis(
            &f,
            SynvelisOp::Comp(region(
                body_comp,
                mr(12, 28),
                CompCandidateRef::Take {
                    take_id: take,
                    source_offset: SourceFrame::new(100).unwrap(),
                },
            )),
        );
        apply_synvelis(
            &f,
            SynvelisOp::Comp(CompOp::SetActiveComp {
                take_group_id: group,
                comp_id: Some(body_comp),
            }),
        );
        assert_player_pcm(&f, &media, 300..700);
        apply_synvelis(
            &f,
            SynvelisOp::Comp(CompOp::CreateComp {
                take_group_id: group,
            }),
        );
        let full = with_live(&f, |p| *p.comp.comps.keys().next_back().unwrap());
        // The invalid overclaim is refused even when the requested region
        // only plays a shorter subset and would not immediately read the tail.
        reject_comp_candidate(&f, region(full, mr(8, 12), candidate(701)));
        apply_synvelis(
            &f,
            SynvelisOp::Comp(region(full, mr(8, 36), candidate(700))),
        );
        let before_activation = with_live(&f, Clone::clone);
        apply_synvelis(
            &f,
            SynvelisOp::Comp(CompOp::SetActiveComp {
                take_group_id: group,
                comp_id: Some(full),
            }),
        );
        assert_player_pcm(&f, &media, 200..900);
        with_live(&f, |p| {
            assert_eq!(p.clips, original.clips);
            assert_eq!(p.sources, original.sources);
            assert_eq!(p.recording, original.recording);
        });
        ok(&mut f.rt, "syn.project.undo", json!({}));
        assert_eq!(with_live(&f, Clone::clone), before_activation);
        assert_player_pcm(&f, &media, 300..700);
        ok(&mut f.rt, "syn.project.redo", json!({}));
        assert_player_pcm(&f, &media, 200..900);
        ok(&mut f.rt, "syn.project.save", json!({}));
        ok(
            &mut f.rt,
            "syn.project.open",
            json!({"path":bundle.to_string_lossy()}),
        );
        assert_eq!(assert_source(&f, session, &media, 700), clip);
        assert_player_pcm(&f, &media, 200..900);
        assert_eq!(
            std::fs::read(raw_area.media_path(0)).unwrap(),
            raw(200, 700)
        );
    }
}

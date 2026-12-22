//! OBS PCM/RT/Project non-interference canonical headless oracle (synvelis#28).
//!
//! deterministic scripted backend だけを使い、logging OFF/scoped ON/degraded
//! file sink で record→commit→save→reload の観測結果が変わらないこと、RT
//! callback path の allocation/drop が増えないこと、sentinel が sink に出ない
//! ことを検証する。GUI・physical device・real plugin の証拠ではない。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ruviform_audio_core::device::{
    BufferSize, InputStreamConfig, SupportedBufferSize, SupportedInputFormat,
};
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate, SpeakerMask};
use ruviform_audio_test::backend::{
    DeviceSpec, InputSpec, ScriptedBackend, ScriptedDeviceHandle, StreamFault, StreamScript,
};
use ruviform_audio_test::clock::{
    JitterSpec, VirtualClock, VirtualClockConfig, VirtualClockDriver,
};
use ruviform_audio_test::pcm::{PcmFixture, PcmPattern, PcmScenario, PcmSegment};
use ruviform_observability::logging::{LogFormat, SinkKind, build_logging};
use synvelis_app::logging::{LogSettings, to_logging_config};
use synvelis_project::{
    CaptureStreamId, ClockEpochId, Command, CounterIdGenerator, DirectoryBundleStore, LaneId,
    MusicalTick, Project, ProjectController, ProjectId, ProjectOp, RecordingSessionId, TempoMapRef,
};
use synvelis_recording::{
    ArmState, BufferBudget, CaptureTarget, ChannelMap, ChunkSink, CommitOutcome, GateSpec,
    InputBinding, InputSession, InputStreamSpec, InputTapSpec, MonitorState, RecordingOp,
    RecordingRequest, StagingArea, StagingSessionConfig, StreamWriter, SynvelisOp, commit_session,
    finish_all, preflight, stream_config,
};

#[path = "common/obs_cases.rs"]
mod obs_cases;

const RATE: u32 = 48_000;
const STOP_TICK: i64 = 200;
const BLOCK: u32 = 500;
const CALLBACK_QUEUE: usize = 16;
const SCENARIO_END: u64 = 16_384;
const SENTINEL_PCM: f32 = 0.123_456_79;
const SENTINEL_SECRET: &str = "sv28-secret-7f2d9c4b-do-not-log";
const SENTINEL_PATH_COMPONENT: &str = "sv28-sentinel-path-6b31df9a";
const CHILD_ENV: &str = "SV28_OBS_NONINTERFERENCE_CHILD";
const TEST_NAME: &str = "obs_noninterference_headless_oracle";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum LoggingMode {
    Off,
    ScopedOn,
    DegradedFileSink,
}

impl LoggingMode {
    const ALL: [Self; 3] = [Self::Off, Self::ScopedOn, Self::DegradedFileSink];

    fn label(self) -> &'static str {
        match self {
            Self::Off => "logging-off",
            Self::ScopedOn => "scoped-on",
            Self::DegradedFileSink => "degraded-file-sink",
        }
    }

    fn witness(self) -> &'static str {
        match self {
            Self::Off => "sv28-obs-witness-off",
            Self::ScopedOn => "sv28-obs-witness-scoped",
            Self::DegradedFileSink => "sv28-obs-witness-degraded",
        }
    }
}

#[derive(Debug, Clone)]
struct LoggingObservation {
    degraded_count: usize,
    file_contents: String,
    file_events_written: u64,
    stderr_events_written: u64,
}

fn layout_for(channels: u32) -> ChannelLayout {
    match channels {
        1 => ChannelLayout::Mono,
        2 => ChannelLayout::Stereo,
        n if n < 32 => {
            ChannelLayout::custom(SpeakerMask::from_bits((1_u32 << n) - 1)).expect("speaker mask")
        }
        _ => ChannelLayout::custom(SpeakerMask::FRONT_CENTER).expect("speaker mask"),
    }
}

fn input_config(channels: u32) -> InputStreamConfig {
    InputStreamConfig {
        format: AudioFormat {
            sample_rate: SampleRate::new(RATE).expect("rate"),
            layout: layout_for(channels),
            sample_format: SampleFormat::F32,
        },
        buffer_size: BufferSize::Default,
    }
}

fn budget() -> BufferBudget {
    BufferBudget {
        chunks: 16,
        chunk_frames: 1024,
        spans_per_chunk: 8,
        filled_capacity: 16,
        lookahead_spans: 16,
    }
}

fn tmp_dir(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-obs-noninterference-{}-{SENTINEL_PATH_COMPONENT}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn clock() -> Arc<VirtualClock> {
    Arc::new(
        VirtualClock::new(VirtualClockConfig {
            sample_rate: RATE,
            epoch: 7,
            offset_ticks: 0,
            drift_ppm: 0,
            jitter: JitterSpec::DISABLED,
        })
        .expect("virtual clock"),
    )
}

fn scenario() -> PcmScenario {
    PcmScenario::new(vec![PcmSegment {
        frame_start: 0,
        frame_len: SCENARIO_END,
        fixture: PcmFixture::new(
            SampleRate::new(RATE).expect("rate"),
            2,
            PcmPattern::Constant {
                value: SENTINEL_PCM,
            },
        )
        .expect("fixture"),
    }])
    .expect("scenario")
}

fn scripted_device(backend: &mut ScriptedBackend) -> ScriptedDeviceHandle {
    backend
        .add_device(DeviceSpec {
            name: "sv28-obs".to_owned(),
            id: Some("sv28-obs-id".to_owned()),
            clock: None,
            output: None,
            input: Some(InputSpec {
                default_format: input_config(2).format,
                supported_formats: vec![SupportedInputFormat {
                    channels: 2,
                    min_sample_rate: 44_100,
                    max_sample_rate: 96_000,
                    buffer_size: SupportedBufferSize::Unknown,
                    sample_format: SampleFormat::F32,
                }],
                pcm: scenario(),
                stream: StreamScript::new(BLOCK),
                capture_reporting: true,
            }),
        })
        .expect("add scripted device")
}

fn apply_project_op(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .expect("project op");
}

fn apply_recording_op(controller: &mut ProjectController, op: RecordingOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op: SynvelisOp::Recording(op),
        })
        .expect("recording op");
}

fn controller_with_lane(secret: &str) -> (ProjectController, LaneId, ClockEpochId) {
    let mut controller = ProjectController::new(
        Project::new(ProjectId::new(0), secret),
        Box::new(CounterIdGenerator::new(1)),
    );
    apply_project_op(
        &mut controller,
        ProjectOp::AddTrack {
            name: format!("{secret}-track"),
        },
    );
    let track = *controller.live().tracks.keys().next().expect("track");
    apply_project_op(&mut controller, ProjectOp::AddLane { track_id: track });
    let lane = *controller.live().lanes.keys().next().expect("lane");
    apply_project_op(
        &mut controller,
        ProjectOp::RegisterClockEpoch {
            description: format!("{secret}-epoch"),
        },
    );
    let epoch = *controller.live().clock_epochs.keys().next().expect("epoch");
    (controller, lane, epoch)
}

fn open_registered_session(
    controller: &mut ProjectController,
    lane: LaneId,
    epoch: ClockEpochId,
    secret: &str,
) -> (RecordingSessionId, CaptureStreamId) {
    apply_recording_op(
        controller,
        RecordingOp::CreateSession {
            name: format!("{secret}-session"),
        },
    );
    let session = *controller
        .live()
        .recording
        .sessions
        .keys()
        .next()
        .expect("session");
    apply_recording_op(
        controller,
        RecordingOp::OpenSession {
            session_id: session,
        },
    );
    apply_recording_op(
        controller,
        RecordingOp::RegisterStream {
            session_id: session,
            lane_id: lane,
            clock_epoch_id: epoch,
        },
    );
    let stream = *controller
        .live()
        .recording
        .streams
        .keys()
        .next()
        .expect("stream");
    (session, stream)
}

fn tap(plan: &synvelis_recording::PreparedRecordingPlan) -> InputTapSpec {
    InputTapSpec {
        binding: InputBinding {
            channel_map: ChannelMap::stereo(0, 1),
            arm: ArmState::On,
            monitor: MonitorState::Off,
        },
        stream_index: 0,
        session_end: plan.session_end,
        budget: plan.budget,
    }
}

#[derive(Debug)]
struct ScenarioOutcome {
    media: Vec<u8>,
    journal: Vec<u8>,
    project_snapshot: Vec<u8>,
    commit_outcome: CommitOutcome,
    sources_committed: usize,
    takes_committed: usize,
    clips_committed: usize,
    recoverable_count: usize,
    reload_project_matches: bool,
    reload_revision_matches: bool,
    fault_bits: u32,
}

fn recording_plan(
    project: &Project,
    lane: LaneId,
    epoch: ClockEpochId,
) -> synvelis_recording::PreparedRecordingPlan {
    preflight(
        project,
        RecordingRequest {
            targets: vec![CaptureTarget {
                lane_id: lane,
                channels: 2,
            }],
            clock_epoch: epoch,
            tempo_map: TempoMapRef { revision: 0 },
            transport_start: MusicalTick::ZERO,
            stop: MusicalTick::new(STOP_TICK),
            gate: GateSpec::Normal {
                open: MusicalTick::ZERO,
            },
            budget: budget(),
            max_block_frames: 1024,
        },
        RATE,
    )
    .expect("preflight")
}

fn drive_input(
    device: &ruviform_audio_test::backend::ScriptedDeviceHandle,
    session: &mut InputSession,
    writer: &mut StreamWriter,
    plan: &synvelis_recording::PreparedRecordingPlan,
    driver: &mut VirtualClockDriver,
) {
    let total = u64::try_from(plan.session_end.value()).expect("session frames");
    let mut delivered = 0_u64;
    let mut callback_index = 0_u64;
    while delivered < total {
        let remaining = total - delivered;
        let n = u64::from(BLOCK).min(remaining);
        if n < u64::from(BLOCK) {
            device.inject_input_fault(StreamFault::Frames {
                at_callback: callback_index,
                frames: u32::try_from(n).expect("tail frames"),
            });
        }
        let report = device.pump_input_next().expect("pump input");
        driver.advance_frames(u64::from(report.frames));
        session.pump_all(&plan.scheduler);
        writer.pump();
        delivered += n;
        callback_index += 1;
    }
}

fn record_staged(
    root: &Path,
    plan: &synvelis_recording::PreparedRecordingPlan,
    session_id: RecordingSessionId,
    stream_id: CaptureStreamId,
    lane: LaneId,
    epoch: ClockEpochId,
    mode: LoggingMode,
) -> (StagingArea, u32) {
    let clock = clock();
    let mut backend = ScriptedBackend::new(Arc::clone(&clock));
    let device = scripted_device(&mut backend);
    let spec = InputStreamSpec {
        config: input_config(2),
        clock_epoch: epoch,
        max_block_frames: plan.max_block_frames,
        callback_queue: CALLBACK_QUEUE,
        taps: vec![tap(plan)],
    };
    let stream_cfg = stream_config(0, stream_id, lane, 2);
    let area = StagingArea::create(
        root,
        &StagingSessionConfig {
            session_id,
            sample_rate: RATE,
            streams: vec![stream_cfg.clone()],
        },
    )
    .expect("staging create");
    let (mut session, writer_ends) =
        InputSession::open(&device as &dyn ruviform_audio_core::device::Device, &spec)
            .expect("input session open");
    let end = writer_ends.into_iter().next().expect("writer end");
    let fault = session.fault().clone();
    let mut writer =
        StreamWriter::create(&area, stream_cfg, end.ends, fault).expect("stream writer create");
    for adapter in session.adapters() {
        adapter.stream().start().expect("stream start");
    }
    tracing::info!(marker = mode.witness(), "obs noninterference witness");
    let mut driver = VirtualClockDriver::new(Arc::clone(&clock));
    drive_input(&device, &mut session, &mut writer, plan, &mut driver);
    for adapter in session.adapters() {
        adapter.stream().stop().expect("stream stop");
    }
    assert!(!session.fault().is_faulted());
    let fault_bits = session.fault().bits();
    writer.checkpoint().expect("checkpoint");
    let finish = finish_all(&area.manifest.session_id.clone(), RATE, [&mut writer]);
    assert_eq!(finish.refs.len(), 1);
    finish.refs[0].1.as_ref().expect("finalized source ref");
    (area, fault_bits)
}

fn run_scenario(root: &Path, mode: LoggingMode) -> ScenarioOutcome {
    fs::create_dir_all(root).expect("scenario root");
    let (mut controller, lane, epoch) = controller_with_lane(SENTINEL_SECRET);
    let (session_id, stream_id) =
        open_registered_session(&mut controller, lane, epoch, SENTINEL_SECRET);
    let plan = recording_plan(controller.live(), lane, epoch);
    let (area, fault_bits) = record_staged(root, &plan, session_id, stream_id, lane, epoch, mode);
    apply_recording_op(&mut controller, RecordingOp::CloseSession { session_id });
    let commit = commit_session(&mut controller, &area).expect("commit session");
    let bundle = root.join("bundle");
    let mut store = DirectoryBundleStore::create(&bundle).expect("bundle store");
    let saved = controller.save(&mut store).expect("save");
    let project_snapshot =
        fs::read(bundle.join("snapshots").join(&saved.head)).expect("project snapshot");
    let mut reloaded = ProjectController::new(
        Project::new(ProjectId::new(0), "sv28-obs-reload"),
        Box::new(CounterIdGenerator::new(1)),
    );
    reloaded.load(&store).expect("reload");
    ScenarioOutcome {
        media: fs::read(area.media_path(0)).expect("media bytes"),
        journal: fs::read(area.journal_path(0)).expect("journal bytes"),
        project_snapshot,
        commit_outcome: commit.outcome,
        sources_committed: commit.sources_committed,
        takes_committed: commit.takes_committed,
        clips_committed: commit.clips_committed,
        recoverable_count: commit.recoverable.len(),
        reload_project_matches: reloaded.live() == controller.live(),
        reload_revision_matches: reloaded.live_revision() == controller.live_revision(),
        fault_bits,
    }
}

fn logging_settings(file_dir: PathBuf) -> LogSettings {
    LogSettings {
        enabled: true,
        filter: "info".to_owned(),
        stderr_format: LogFormat::JsonLines,
        file_dir: Some(file_dir),
        ..LogSettings::default()
    }
}

fn with_logging<T>(
    mode: LoggingMode,
    root: &Path,
    f: impl FnOnce() -> T,
) -> (T, LoggingObservation) {
    if mode == LoggingMode::Off {
        return (
            f(),
            LoggingObservation {
                degraded_count: 0,
                file_contents: String::new(),
                file_events_written: 0,
                stderr_events_written: 0,
            },
        );
    }
    fs::create_dir_all(root).expect("logging root");
    let file_dir = if mode == LoggingMode::DegradedFileSink {
        let blocker = root.join("blocked-file-sink");
        fs::create_dir_all(&blocker).expect("blocker parent");
        let file = blocker.join("not-a-directory");
        fs::write(&file, b"blocker").expect("write blocker");
        file.join("logs")
    } else {
        root.join("file-sink")
    };
    let settings = logging_settings(file_dir.clone());
    let config = to_logging_config(&settings).expect("logging config");
    let built = build_logging(&config).expect("build logging");
    let degraded_count = built.degraded.len();
    let health = built.health.clone();
    let result = tracing::dispatcher::with_default(&built.dispatch, f);
    drop(built.guards);
    let snapshot = health.snapshot();
    let file_events_written = snapshot
        .sinks
        .iter()
        .filter(|s| s.kind == SinkKind::RollingFile)
        .map(|s| s.events_written)
        .sum();
    let stderr_events_written = snapshot
        .sinks
        .iter()
        .filter(|s| s.kind == SinkKind::Stderr)
        .map(|s| s.events_written)
        .sum();
    let file_contents = if mode == LoggingMode::ScopedOn {
        fs::read_dir(&file_dir)
            .expect("file sink directory")
            .filter_map(Result::ok)
            .filter_map(|entry| fs::read_to_string(entry.path()).ok())
            .collect()
    } else {
        String::new()
    };
    (
        result,
        LoggingObservation {
            degraded_count,
            file_contents,
            file_events_written,
            stderr_events_written,
        },
    )
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
struct AllocCounts {
    allocations: usize,
    deallocations: usize,
}

// A sink can allocate concurrently. Only the thread synchronously pumping
// the scripted callback belongs to the RT observation. Preserve independent
// allocation and release counts, including an object allocated before entry.
fn measure_callback<T>(f: impl FnOnce() -> T) -> (T, AllocCounts) {
    let mut value = None;
    let info = allocation_counter::measure(|| value = Some(f()));
    let released = i128::from(info.count_total) - i128::from(info.count_current);
    let counts = AllocCounts {
        allocations: usize::try_from(info.count_total).expect("allocation count fits usize"),
        deallocations: usize::try_from(released).expect("deallocation count fits usize"),
    };
    (value.expect("measured callback ran"), counts)
}

#[test]
fn callback_allocator_excludes_other_threads_but_counts_own_alloc_and_free() {
    use std::hint::black_box;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;

    // No channels, parking or I/O on the measured thread. A handshake
    // forces a writer-like allocation/drop wholly inside the measured window.
    let start = AtomicBool::new(false);
    let finished = AtomicBool::new(false);
    let ((), only_background) = thread::scope(|scope| {
        scope.spawn(|| {
            while !start.load(Ordering::Acquire) {
                thread::yield_now();
            }
            drop(black_box(Box::new(731_u64)));
            finished.store(true, Ordering::Release);
        });
        measure_callback(|| {
            start.store(true, Ordering::Release);
            while !finished.load(Ordering::Acquire) {
                thread::yield_now();
            }
        })
    });
    assert_eq!(
        only_background,
        AllocCounts::default(),
        "background allocation/deallocation must not be attributed to the callback"
    );

    let (held, created) = measure_callback(|| black_box(Box::new(197_u64)));
    assert_eq!(
        created,
        AllocCounts {
            allocations: 1,
            deallocations: 0
        }
    );
    let ((), released) = measure_callback(|| drop(black_box(held)));
    assert_eq!(
        released,
        AllocCounts {
            allocations: 0,
            deallocations: 1
        }
    );
}

fn measure_rt_once() -> AllocCounts {
    let clock = clock();
    let mut backend = ScriptedBackend::new(Arc::clone(&clock));
    let device = scripted_device(&mut backend);
    let (controller, lane, epoch) = controller_with_lane("sv28-rt-measurement");
    let plan = recording_plan(controller.live(), lane, epoch);
    let spec = InputStreamSpec {
        config: input_config(2),
        clock_epoch: epoch,
        max_block_frames: plan.max_block_frames,
        callback_queue: CALLBACK_QUEUE,
        taps: vec![tap(&plan)],
    };
    let opened = synvelis_recording::InputAdapter::open(
        &device as &dyn ruviform_audio_core::device::Device,
        &spec,
        synvelis_recording::FaultLatch::new(),
    )
    .expect("input adapter open");
    let mut adapter = opened.adapter;
    adapter.stream().start().expect("stream start");
    let mut driver = VirtualClockDriver::new(Arc::clone(&clock));
    for _ in 0..8 {
        let report = device.pump_input_next().expect("warm-up pump");
        driver.advance_frames(u64::from(report.frames));
        adapter.pump(&plan.scheduler);
    }
    let (report, counts) = measure_callback(|| device.pump_input_next().expect("measured pump"));
    driver.advance_frames(u64::from(report.frames));
    adapter.pump(&plan.scheduler);
    counts
}

fn measure_rt(mode: LoggingMode, root: &Path) -> AllocCounts {
    let (counts, _) = with_logging(mode, root, measure_rt_once);
    counts
}

fn emit_case(case: &str, expected: &serde_json::Value, observed: &serde_json::Value, pass: bool) {
    let line = serde_json::json!({
        "lane": "sv-obs-noninterference",
        "case": case,
        "expected": expected,
        "observed": observed,
        "result": if pass { "pass" } else { "fail" },
    })
    .to_string();
    serde_json::from_str::<serde_json::Value>(&line).expect("summary line is valid JSON");
    obs_cases::emit_case(case, expected, observed, pass);
    println!("{line}");
}

fn sentinel_pcm_hex() -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in SENTINEL_PCM.to_le_bytes() {
        write!(out, "{byte:02x}").expect("write hex");
    }
    out
}

fn sentinel_needles() -> Vec<String> {
    vec![
        SENTINEL_SECRET.to_owned(),
        SENTINEL_PATH_COMPONENT.to_owned(),
        format!("{SENTINEL_PCM}"),
        format!("{SENTINEL_PCM:?}"),
        sentinel_pcm_hex(),
    ]
}

fn assert_no_sentinel(contents: &str, surface: &str) {
    for needle in sentinel_needles() {
        assert!(
            !contents.contains(&needle),
            "{surface} leaked sentinel needle {needle:?}"
        );
    }
}

fn privacy_child(root: &Path) {
    for mode in [LoggingMode::ScopedOn, LoggingMode::DegradedFileSink] {
        let mode_root = root.join(mode.label());
        fs::create_dir_all(&mode_root).expect("child mode root");
        let _ = with_logging(mode, &mode_root, || {
            run_scenario(&mode_root.join("scenario"), mode)
        });
    }
}

fn commit_value(o: &ScenarioOutcome) -> serde_json::Value {
    serde_json::json!({
        "outcome": format!("{:?}", o.commit_outcome),
        "sources": o.sources_committed,
        "takes": o.takes_committed,
        "clips": o.clips_committed,
        "recoverable": o.recoverable_count,
    })
}

fn reload_value(o: &ScenarioOutcome) -> serde_json::Value {
    serde_json::json!({
        "project_matches": o.reload_project_matches,
        "revision_matches": o.reload_revision_matches,
    })
}

fn compare_outcomes(
    off: &ScenarioOutcome,
    scoped: &ScenarioOutcome,
    degraded: &ScenarioOutcome,
) -> Vec<(&'static str, bool, serde_json::Value, serde_json::Value)> {
    vec![
        (
            "pcm-media-bytes-equal",
            scoped.media == off.media && degraded.media == off.media,
            serde_json::json!({"equal_to_logging_off": true, "bytes": off.media.len()}),
            serde_json::json!({"scoped-on": scoped.media == off.media, "degraded-file-sink": degraded.media == off.media}),
        ),
        (
            "journal-bytes-equal",
            scoped.journal == off.journal && degraded.journal == off.journal,
            serde_json::json!({"equal_to_logging_off": true, "bytes": off.journal.len()}),
            serde_json::json!({"scoped-on": scoped.journal == off.journal, "degraded-file-sink": degraded.journal == off.journal}),
        ),
        (
            "project-snapshot-bytes-equal",
            scoped.project_snapshot == off.project_snapshot
                && degraded.project_snapshot == off.project_snapshot,
            serde_json::json!({"equal_to_logging_off": true, "bytes": off.project_snapshot.len()}),
            serde_json::json!({
                "scoped-on": scoped.project_snapshot == off.project_snapshot,
                "degraded-file-sink": degraded.project_snapshot == off.project_snapshot,
            }),
        ),
        (
            "commit-result-equal",
            commit_value(scoped) == commit_value(off)
                && commit_value(degraded) == commit_value(off),
            commit_value(off),
            serde_json::json!({"scoped-on": commit_value(scoped), "degraded-file-sink": commit_value(degraded)}),
        ),
        (
            "reload-result-equal",
            reload_value(scoped) == reload_value(off)
                && reload_value(degraded) == reload_value(off),
            reload_value(off),
            serde_json::json!({"scoped-on": reload_value(scoped), "degraded-file-sink": reload_value(degraded)}),
        ),
    ]
}

fn assert_logging_observations(observations: &[LoggingObservation], degraded: &ScenarioOutcome) {
    assert_eq!(observations[1].degraded_count, 0);
    assert_eq!(observations[2].degraded_count, 1);
    assert!(observations[1].file_events_written >= 1);
    assert!(observations[1].stderr_events_written >= 1);
    assert!(observations[2].stderr_events_written >= 1);
    assert!(
        observations[1]
            .file_contents
            .contains(LoggingMode::ScopedOn.witness())
    );
    assert_no_sentinel(&observations[1].file_contents, "scoped file sink");
    let degraded_pass = observations[2].degraded_count == 1
        && matches!(degraded.commit_outcome, CommitOutcome::Applied { .. });
    let expected = serde_json::json!({"degraded": 1, "commit": "Applied"});
    let observed = serde_json::json!({
        "degraded": observations[2].degraded_count,
        "commit": format!("{:?}", degraded.commit_outcome),
    });
    emit_case(
        "degraded-file-sink-continues",
        &expected,
        &observed,
        degraded_pass,
    );
    assert!(degraded_pass);
}

fn verify_rt_states(base: &Path) {
    let rt_root = base.join("rt-states");
    let rt_off = measure_rt(LoggingMode::Off, &rt_root.join("off"));
    let rt_scoped = measure_rt(LoggingMode::ScopedOn, &rt_root.join("scoped"));
    let rt_degraded = measure_rt(LoggingMode::DegradedFileSink, &rt_root.join("degraded"));
    let pass = rt_scoped.allocations <= rt_off.allocations
        && rt_scoped.deallocations <= rt_off.deallocations
        && rt_degraded.allocations <= rt_off.allocations
        && rt_degraded.deallocations <= rt_off.deallocations;
    let expected = serde_json::json!({"baseline": {
        "allocations": rt_off.allocations,
        "deallocations": rt_off.deallocations,
    }});
    let observed = serde_json::json!({
        "scoped-on": {"allocations": rt_scoped.allocations, "deallocations": rt_scoped.deallocations},
        "degraded-file-sink": {"allocations": rt_degraded.allocations, "deallocations": rt_degraded.deallocations},
    });
    emit_case(
        "rt-callback-allocation-drop-nonincrease",
        &expected,
        &observed,
        pass,
    );
    assert!(
        pass,
        "RT allocation/drop increased: off={rt_off:?} scoped={rt_scoped:?} degraded={rt_degraded:?}"
    );
}

fn verify_privacy_capture(base: &Path) {
    let child_root = base.join("child-privacy");
    fs::create_dir_all(&child_root).expect("child privacy root");
    let output = std::process::Command::new(std::env::current_exe().expect("current exe"))
        .arg(TEST_NAME)
        .arg("--exact")
        .arg("--test-threads=1")
        .env(CHILD_ENV, &child_root)
        .output()
        .expect("spawn privacy child");
    assert!(
        output.status.success(),
        "privacy child failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(combined.contains(LoggingMode::ScopedOn.witness()));
    assert!(combined.contains(LoggingMode::DegradedFileSink.witness()));
    assert_no_sentinel(&combined, "child stdout/stderr");
    let expected = serde_json::json!({"secret": "absent", "path": "absent", "pcm": "absent"});
    let observed = serde_json::json!({"stdout_stderr": "absent", "scoped_file_sink": "absent"});
    emit_case("sentinel-privacy-sink-capture", &expected, &observed, true);
}

#[test]
fn obs_noninterference_headless_oracle() {
    if let Ok(child_root) = std::env::var(CHILD_ENV) {
        privacy_child(Path::new(&child_root));
        return;
    }
    let base = tmp_dir("parent");
    let mut outcomes = Vec::new();
    let mut observations = Vec::new();
    for mode in LoggingMode::ALL {
        let mode_root = base.join(mode.label());
        fs::create_dir_all(&mode_root).expect("mode root");
        let (outcome, observation) = with_logging(mode, &mode_root, || {
            run_scenario(&mode_root.join("scenario"), mode)
        });
        outcomes.push(outcome);
        observations.push(observation);
    }
    let off = &outcomes[0];
    let scoped = &outcomes[1];
    let degraded = &outcomes[2];
    for outcome in [off, scoped, degraded] {
        assert!(matches!(
            outcome.commit_outcome,
            CommitOutcome::Applied { .. }
        ));
        assert_eq!(outcome.fault_bits, 0);
    }
    for (case, pass, expected, observed) in compare_outcomes(off, scoped, degraded) {
        emit_case(case, &expected, &observed, pass);
        assert!(pass, "{case} diverged across logging states");
    }
    assert_logging_observations(&observations, degraded);
    verify_rt_states(&base);
    verify_privacy_capture(&base);
    let _ = fs::remove_dir_all(&base);
}

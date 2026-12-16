//! TIM-04 L1 out-of-process real-ABI state/fault consumer run.
//!
//! These tests register the real ruviform `test_stateful`/`test_fault`
//! VST3/CLAP binaries with `PluginHost::register_out_of_process` and
//! drive lifecycle, audio ordering, state capture/restore, and fault
//! projection through production host/state-session contracts.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use ruviform_audio::render::{
    FeedContext, InputFeeder, OutputFacts, PreparedRender, RenderOutput, RenderReceipt, RenderSpec,
    RenderTransport, StagedCommand, TailEvidence, TailSpec, render,
};
use ruviform_audio::typed::{
    CompilerConfig, FactoryError, InstalledInfo, NodeEvent, OfflineRenderSupport, PrepareOutcome,
    Slot,
};
use ruviform_audio_core::{
    AudioFormat, ChannelLayout, PlanarBufferView, PlanarBufferViewMut, SampleFormat, SampleRate,
};
use ruviform_audio_plugin_bridge::{
    AttachConfig, OfflineCaptureMode, OfflineCaptureProvenance, OfflineCaptureTokenOutcome,
    OfflineHostMode, OfflineInitialStateSource, OfflinePluginAbi, OfflinePluginArtifact,
    OfflineRenderAttestation, OfflineRenderCaptureEvidence, OfflineRenderCaptureScope,
    OfflineRenderEvidenceRef, OfflineRenderScope,
};
use ruviform_exec::{CancellationToken, Progress};
use ruviform_graph::{
    Activation, Availability, ConnDef, Direction, EdgeDelay, GraphBuilder, Multiplicity, NodeDef,
    NodeKind, NodeSpec, PortDef, PortFormat, PortId, PortRef, Validator,
};
use ruviform_io_file::{Durability, PublishMode, PublishOptions, SealedFile, StagedFile};
use ruviform_io_wav::WavOutputSpec;
use ruviform_media_core::{
    BlockContract, DeliveryPolicy, EngineFrame, InBlockTransportSupport, MediaTime, PlanGeneration,
    ScheduleBudget, ScheduledEvent, TimeBase, TransportCommand, TransportPlan,
    TransportPlanBuilder, TransportScheduler,
};
use ruviform_media_io::{Error as MediaError, Muxer};
use ruviform_plugin_core::{
    Event, EventKind, EventList, HostInput, HostOutput, LifecycleState, ParamEvent, ParamId,
    ParamValue, PluginDescriptor, ProcessConfig, ProcessResult, ProvenanceAuthority,
    ProvenanceField, StateCaptureAgreementCapability, StateCaptureMode, StateCaptureProvenance,
};
use ruviform_plugin_host::{
    DiagnosticQuery, FailureCause, HostCommand, HostError, HostNotification, HostReply,
    OutOfProcessIsolation, OutOfProcessSpec, PluginHandle, PluginHost, SpawnPhase,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use synvelis_player::EngineConfig;
use synvelis_player::host::{PluginHostProcessors, ProcessorConnectRequest, ProcessorHost};
use synvelis_player::plugin_state::PluginStateHost;
use synvelis_player::routing_engine::{RoutingDeps, RoutingEngine};
use synvelis_project::plugin_state::{
    PluginStateStoreOperation, PluginStateStorePublishEffect, plugin_state_manifest_name,
};
use synvelis_project::{
    BuildBudget, BuildMode, CaptureMode, Command, CounterIdGenerator, DirectoryPluginStateStore,
    PluginRef, PluginStateError, PluginStateFailureKind, PluginStateOutcome, PluginStatePort,
    PluginStateRestoreOutcome, PluginStateRestoreRequest, PluginStateSaveRequest,
    PluginStateSession, PluginStateStore, PluginStateStoreError, ProcessorBinding, ProcessorId,
    Project, ProjectController, ProjectId, ProjectOp, RoutingBuildRequestId, RoutingCompileRequest,
    RoutingFault, RuntimeClockEpochRef, RuntimeInstanceId, StateCaptureQuality, StateQualityPolicy,
    StripId, digest_hex,
};

const EVIDENCE_ENV: &str = "SYNVELIS_TIM04_L1_EVIDENCE_DIR";
const FRAMES: usize = 512;
const FRAMES_U32: u32 = 512;
const MUTATION_RESEND_CALLS: u32 = 8;
const MAX_FOLLOW_UPS: u32 = 96;
const SPAWN_TIMEOUT_RETRIES: u32 = 3;

const OFFLINE_RATE: u32 = 48_000;
const OFFLINE_BLOCK: u32 = 8_192;
const OFFLINE_LOOKAHEAD: u32 = 64;
const OFFLINE_LATENCY: u32 = OFFLINE_BLOCK * OFFLINE_LOOKAHEAD;
const OFFLINE_RANGE_END: u64 = 4_096;
const OFFLINE_TAIL: u64 = 4_096;
const OFFLINE_FRAMES: u64 = OFFLINE_RANGE_END + OFFLINE_TAIL;
const OFFLINE_ORACLE: &str = "sv128-stateful-gain-pcm-v1";
const OFFLINE_EVIDENCE: &str = "tim04-offline-attestation.jsonl";
const OFFLINE_EVENTS: [(i64, f64); 3] = [(137, 0.375), (2_048, 0.875), (5_000, 0.5)];
const OFFLINE_INPUT: (u64, u64, u8, f32, f32) = (7, 31, 97, 1.5, -0.75);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Vst3,
    Clap,
}

impl Format {
    fn label(self) -> &'static str {
        match self {
            Self::Vst3 => "vst3",
            Self::Clap => "clap",
        }
    }

    fn artifact_env(self) -> &'static str {
        match self {
            Self::Vst3 => "SYNVELIS_TIM04_TEST_VST3_PATH",
            Self::Clap => "SYNVELIS_TIM04_TEST_CLAP_PATH",
        }
    }

    fn artifact_file(self) -> &'static str {
        match self {
            Self::Vst3 => "ruviform_plugin_test_vst3",
            Self::Clap => "ruviform_plugin_test_clap",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FixtureKind {
    Stateful,
    StatefulSingle,
    Fault,
    Gain,
}

fn hex_nibble(byte: u8) -> char {
    match byte {
        0..=9 => (b'0' + byte) as char,
        _ => (b'a' + byte - 10) as char,
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(hex_nibble(byte >> 4));
        out.push(hex_nibble(byte & 0x0f));
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_encode(&Sha256::digest(bytes))
}

fn file_sha256(path: &Path) -> String {
    sha256_hex(&fs::read(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display())))
}

#[cfg(target_os = "windows")]
fn vst3_uid_bytes(a: u32, b: u32, c: u32, d: u32) -> [u8; 16] {
    [
        (a & 0xff) as u8,
        ((a >> 8) & 0xff) as u8,
        ((a >> 16) & 0xff) as u8,
        ((a >> 24) & 0xff) as u8,
        ((b >> 16) & 0xff) as u8,
        ((b >> 24) & 0xff) as u8,
        (b & 0xff) as u8,
        ((b >> 8) & 0xff) as u8,
        ((c >> 24) & 0xff) as u8,
        ((c >> 16) & 0xff) as u8,
        ((c >> 8) & 0xff) as u8,
        (c & 0xff) as u8,
        ((d >> 24) & 0xff) as u8,
        ((d >> 16) & 0xff) as u8,
        ((d >> 8) & 0xff) as u8,
        (d & 0xff) as u8,
    ]
}

#[cfg(not(target_os = "windows"))]
fn vst3_uid_bytes(a: u32, b: u32, c: u32, d: u32) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[0..4].copy_from_slice(&a.to_be_bytes());
    bytes[4..8].copy_from_slice(&b.to_be_bytes());
    bytes[8..12].copy_from_slice(&c.to_be_bytes());
    bytes[12..16].copy_from_slice(&d.to_be_bytes());
    bytes
}

fn vst3_id(a: u32, b: u32, c: u32, d: u32) -> String {
    hex_encode(&vst3_uid_bytes(a, b, c, d))
}

fn descriptor(format: Format, kind: FixtureKind) -> PluginDescriptor {
    match (format, kind) {
        (Format::Vst3, FixtureKind::Stateful) => PluginDescriptor {
            id: Box::leak(
                vst3_id(0x8D2F_6B94, 0xA1C5_3E07, 0xF4B8_9D26, 0xC7E3_5A81).into_boxed_str(),
            ),
            name: "test_stateful",
            vendor: "Ruviform Test",
            version: "0.0.0",
            features: &["Fx"],
        },
        (Format::Vst3, FixtureKind::Fault) => PluginDescriptor {
            id: Box::leak(
                vst3_id(0x7C3A_91E4, 0x5F2B_8D61, 0xA4E7_0C93, 0xD8B5_6F2A).into_boxed_str(),
            ),
            name: "test_fault",
            vendor: "Ruviform Test",
            version: "0.0.0",
            features: &["Fx"],
        },
        (Format::Vst3, FixtureKind::StatefulSingle) => PluginDescriptor {
            id: Box::leak(
                vst3_id(0x7A3E_5C91, 0x2D4F_8B36, 0xE9A1_6C42, 0xB5D8_3F07).into_boxed_str(),
            ),
            name: "test_stateful_single",
            vendor: "Ruviform Test",
            version: "0.0.0",
            features: &["Fx"],
        },
        (Format::Vst3, FixtureKind::Gain) => PluginDescriptor {
            id: Box::leak(
                vst3_id(0x6D4F_8A21, 0x3B7C_9E05, 0xF1A2_4C68, 0xB9D3_7E51).into_boxed_str(),
            ),
            name: "test_gain",
            vendor: "Ruviform Test",
            version: "0.0.0",
            features: &["Fx"],
        },
        (Format::Clap, FixtureKind::Stateful) => PluginDescriptor {
            id: "org.ruviform-test.clap-test-stateful",
            name: "test_stateful",
            vendor: "Ruviform Test",
            version: "0.0.0",
            features: &["audio-effect", "stereo"],
        },
        (Format::Clap, FixtureKind::Fault) => PluginDescriptor {
            id: "org.ruviform-test.clap-test-fault",
            name: "test_fault",
            vendor: "Ruviform Test",
            version: "0.0.0",
            features: &["audio-effect", "stereo"],
        },
        (Format::Clap, FixtureKind::Gain) => PluginDescriptor {
            id: "org.ruviform-test.clap-test-gain",
            name: "test_gain",
            vendor: "Ruviform Test",
            version: "0.0.0",
            features: &["audio-effect", "stereo"],
        },
        (Format::Clap, FixtureKind::StatefulSingle) => unreachable!("VST3-only fixture"),
    }
}

fn ruviform_revision() -> String {
    let lock = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("Cargo.lock");
    let text = fs::read_to_string(lock).expect("read Cargo.lock");
    text.lines()
        .find_map(|line| {
            let line = line.trim();
            if line.starts_with("source = \"git+https://github.com/scarecrow173/ruviform") {
                line.rsplit_once('#')
                    .map(|(_, revision)| revision.trim_end_matches('"').to_owned())
            } else {
                None
            }
        })
        .expect("resolve ruviform revision from Cargo.lock")
}

fn depinfo_path(path: &Path) -> PathBuf {
    let depinfo = path.with_extension("d");
    let Some(file_name) = depinfo.file_name().and_then(|name| name.to_str()) else {
        return depinfo;
    };
    let Some(unprefixed) = file_name.strip_prefix("lib") else {
        return depinfo;
    };
    depinfo.with_file_name(unprefixed)
}

fn depinfo_proves_locked_ruviform(path: &Path, format: Format, revision: &str) -> bool {
    let Ok(depinfo) = fs::read_to_string(depinfo_path(path)) else {
        return false;
    };
    let normalized = depinfo.replace('\\', "/");
    let crate_dir = match format {
        Format::Vst3 => "ruviform-plugin-test-vst3",
        Format::Clap => "ruviform-plugin-test-clap",
    };
    let source = format!("/crates/{crate_dir}/src/lib.rs");
    let segments: Vec<_> = normalized.split('/').collect();
    let locked_checkout = segments.windows(4).any(|window| {
        window[0] == "checkouts"
            && window[1].starts_with("ruviform-")
            && window[2].len() >= 7
            && revision.starts_with(window[2])
            && window[3] == "crates"
    });
    locked_checkout && normalized.contains(&source)
}

fn resolve_artifact(format: Format) -> PathBuf {
    if let Some(path) = env::var_os(format.artifact_env()) {
        let path = PathBuf::from(path);
        assert!(
            path.is_file(),
            "{} artifact from {} is missing: {}",
            format.label(),
            format.artifact_env(),
            path.display()
        );
        return path;
    }
    let exe = env::current_exe().expect("current_exe");
    let deps = exe
        .parent()
        .expect("test executable lives in target deps")
        .to_path_buf();
    let revision = ruviform_revision();
    let stem = format!("{}{}-", env::consts::DLL_PREFIX, format.artifact_file());
    let suffix = env::consts::DLL_SUFFIX;
    let mut matches: Vec<PathBuf> = fs::read_dir(&deps)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&stem) && name.ends_with(suffix))
        })
        .collect();
    matches.sort();
    for candidate in &matches {
        if depinfo_proves_locked_ruviform(candidate, format, &revision) {
            return candidate.clone();
        }
    }
    panic!(
        "no {} cdylib proven by dep-info to come from locked ruviform rev {}; checked {matches:?}",
        format.label(),
        revision
    );
}

fn runner_program() -> PathBuf {
    let path = env::var_os("SYNVELIS_TIM04_RUNNER")
        .map(PathBuf::from)
        .or_else(|| option_env!("CARGO_BIN_EXE_tim04-l1-plugin-runner").map(PathBuf::from))
        .unwrap_or_else(|| {
            env::current_exe()
                .expect("current_exe")
                .parent()
                .and_then(Path::parent)
                .expect("test executable lives under target/<profile>/deps")
                .join(if cfg!(windows) {
                    "tim04-l1-plugin-runner.exe"
                } else {
                    "tim04-l1-plugin-runner"
                })
        });
    assert!(
        path.is_file(),
        "TIM-04 L1 runner missing at {}; cargo must build the explicit bin target",
        path.display()
    );
    path
}

fn config() -> ProcessConfig {
    ProcessConfig::new(
        ruviform_audio_core::SampleRate::new(48_000).unwrap(),
        1,
        FRAMES_U32,
    )
    .unwrap()
}

#[derive(Clone, Copy, Default)]
struct LegDeltas {
    passthrough: u64,
    dropped: u64,
}
fn host_block(
    host: &Rc<RefCell<PluginHost>>,
    handle: PluginHandle,
    input: &[&[f32]; 2],
    out_left: &mut [f32],
    out_right: &mut [f32],
    events: EventList<'_>,
) -> (Result<ProcessResult, HostError>, LegDeltas) {
    let mut host = host.borrow_mut();
    let counters = |h: &PluginHost| {
        h.audio_counters(handle)
            .map_or((0, 0), |c| (c.passthrough_submits, c.dropped_submits))
    };
    let before = counters(&host);
    let iv = PlanarBufferView::new(&input[..]).unwrap();
    let inputs = [HostInput(&iv)];
    let mut ol = [&mut *out_left, &mut *out_right];
    let mut ov = PlanarBufferViewMut::new(&mut ol).unwrap();
    let mut outputs = [HostOutput(&mut ov)];
    let result = host.process(handle, &inputs, &mut outputs, events, None);
    let after = counters(&host);
    (
        result,
        LegDeltas {
            passthrough: after.0 - before.0,
            dropped: after.1 - before.1,
        },
    )
}

fn submit_block(
    host: &Rc<RefCell<PluginHost>>,
    handle: PluginHandle,
    events: EventList<'_>,
) -> ([f32; FRAMES], [f32; FRAMES], LegDeltas) {
    let l = [0.5f32; FRAMES];
    let r = [-0.25f32; FRAMES];
    let input = [&l[..], &r[..]];
    let mut ol = [0.0f32; FRAMES];
    let mut or = [0.0f32; FRAMES];
    thread::sleep(Duration::from_millis(5));
    let (result, d) = host_block(host, handle, &input, &mut ol, &mut or, events);
    assert_eq!(result, Ok(ProcessResult::CONTINUE));
    (ol, or, d)
}
fn param_event(normalized: f64) -> Event {
    Event::new(
        0,
        EventKind::ParamValue(ParamEvent {
            param_id: ParamId(0),
            value: ParamValue::new(normalized).unwrap(),
        }),
    )
}
fn submit_event_until_landed(
    host: &Rc<RefCell<PluginHost>>,
    handle: PluginHandle,
    normalized: f64,
) -> u32 {
    let events = [param_event(normalized)];
    for attempt in 1..=MUTATION_RESEND_CALLS {
        let (_l, _r, d) = submit_block(host, handle, EventList::new(&events, FRAMES_U32).unwrap());
        if d.dropped == 0 {
            return attempt;
        }
    }
    panic!("parameter event normalized={normalized} never landed")
}
fn sample_eq(a: f32, e: f32) -> bool {
    (a - e).abs() <= f32::EPSILON
}
fn wait_for_gain_output(
    host: &Rc<RefCell<PluginHost>>,
    handle: PluginHandle,
    el: f32,
    er: f32,
) -> (bool, u32, u32) {
    let mut substituted = 0;
    for call in 1..=MAX_FOLLOW_UPS {
        let (l, r, d) = submit_block(host, handle, EventList::empty(FRAMES_U32));
        if d.passthrough > 0 {
            substituted += 1;
            continue;
        }
        if l.iter().all(|&s| sample_eq(s, el)) && r.iter().all(|&s| sample_eq(s, er)) {
            return (true, call, substituted);
        }
    }
    (false, MAX_FOLLOW_UPS, substituted)
}
fn arm_fault(host: &Rc<RefCell<PluginHost>>, handle: PluginHandle, normalized: f64) -> u32 {
    let events = [param_event(normalized)];
    for attempt in 1..=MUTATION_RESEND_CALLS {
        let li = [0.5f32; FRAMES];
        let ri = [-0.25f32; FRAMES];
        let input = [&li[..], &ri[..]];
        let mut ol = [0.0f32; FRAMES];
        let mut or = [0.0f32; FRAMES];
        let (_r, d) = host_block(
            host,
            handle,
            &input,
            &mut ol,
            &mut or,
            EventList::new(&events, FRAMES_U32).unwrap(),
        );
        if d.dropped == 0 {
            return attempt;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("fault event normalized={normalized} never landed")
}
fn wait_failed(host: &Rc<RefCell<PluginHost>>, handle: PluginHandle) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if host.borrow().lifecycle_state(handle) == Some(LifecycleState::Failed) {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
}
fn instantiate(host: &Rc<RefCell<PluginHost>>, plugin_id: &str) -> PluginHandle {
    for attempt in 0..=SPAWN_TIMEOUT_RETRIES {
        let result = {
            host.borrow_mut().execute(HostCommand::Instantiate {
                plugin_id: plugin_id.to_owned(),
            })
        };
        match result {
            Ok(HostReply::Instantiated { handle }) => return handle,
            Ok(other) => panic!("unexpected instantiate reply: {other:?}"),
            Err(HostError::SpawnFailed {
                cause,
                diagnostics_id,
            }) => {
                let query = host.borrow().diagnostics_query(diagnostics_id);
                let sig = cause == FailureCause::Timeout
                    && matches!(&query,DiagnosticQuery::Found(record) if matches!(record.phase,SpawnPhase::PreSpawn|SpawnPhase::Spawn|SpawnPhase::DrainInit|SpawnPhase::Handshake|SpawnPhase::Live)&&record.cause==Some(FailureCause::Timeout));
                assert!(
                    sig,
                    "instantiate failed outside bounded pre-mint timeout signature"
                );
                assert!(
                    attempt < SPAWN_TIMEOUT_RETRIES,
                    "pre-mint spawn timeout persisted through retry bound"
                );
            }
            Err(error) => panic!("instantiate failed: {error:?}"),
        }
    }
    unreachable!()
}
struct L1Instance {
    host: Rc<RefCell<PluginHost>>,
    handle: PluginHandle,
}
impl Drop for L1Instance {
    fn drop(&mut self) {
        let mut h = self.host.borrow_mut();
        let _ = h.execute(HostCommand::StopProcessing {
            handle: self.handle,
        });
        let _ = h.execute(HostCommand::Deactivate {
            handle: self.handle,
        });
        let _ = h.execute(HostCommand::Destroy {
            handle: self.handle,
        });
    }
}
fn drive_to_processing(host: &Rc<RefCell<PluginHost>>, handle: PluginHandle) {
    let mut h = host.borrow_mut();
    h.execute(HostCommand::Initialize { handle }).unwrap();
    h.execute(HostCommand::Activate {
        handle,
        config: config(),
    })
    .unwrap();
    h.execute(HostCommand::StartProcessing { handle }).unwrap();
}
fn stage_runner_fixtures(runner: &Path) {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = LOCK.get_or_init(|| Mutex::new(())).lock().unwrap();
    let dir = runner.parent().expect("runner has a parent directory");
    for format in [Format::Vst3, Format::Clap] {
        let source = resolve_artifact(format);
        let file_name = format!(
            "{}{}{}",
            env::consts::DLL_PREFIX,
            format.artifact_file(),
            env::consts::DLL_SUFFIX
        );
        let target = dir.join(file_name);
        let bytes = fs::read(&source).expect("read staged fixture source");
        if fs::read(&target).ok().as_deref() != Some(bytes.as_slice()) {
            fs::write(&target, bytes).unwrap_or_else(|error| {
                panic!(
                    "stage fixture {} to {}: {error}",
                    source.display(),
                    target.display()
                )
            });
        }
    }
}

fn prepare_host(
    routes: &[(Format, FixtureKind)],
    command_timeout: Duration,
) -> (Rc<RefCell<PluginHost>>, Vec<PluginDescriptor>) {
    let (host, expected) = registered_host(routes, command_timeout, None);
    (Rc::new(RefCell::new(host)), expected)
}

fn registered_host(
    routes: &[(Format, FixtureKind)],
    command_timeout: Duration,
    lookahead: Option<u32>,
) -> (PluginHost, Vec<PluginDescriptor>) {
    let runner = runner_program();
    stage_runner_fixtures(&runner);
    assert!(resolve_artifact(Format::Vst3).is_file());
    assert!(resolve_artifact(Format::Clap).is_file());
    let mut host = PluginHost::new();
    let mut expected = Vec::new();
    for &(format, kind) in routes {
        let d = descriptor(format, kind);
        let mut spec = OutOfProcessSpec::new(d, runner.clone().into_os_string());
        spec.isolation = OutOfProcessIsolation::Dedicated;
        spec.command_timeout = command_timeout;
        if let Some(lookahead) = lookahead {
            spec.lookahead_blocks = lookahead;
        }
        host.register_out_of_process(spec).unwrap();
        expected.push(d);
    }
    let scanned = match host.execute(HostCommand::Scan).unwrap() {
        HostReply::Scanned(d) => d,
        other => panic!("unexpected scan reply: {other:?}"),
    };
    for d in &expected {
        assert!(scanned.contains(d), "scan did not contain {}", d.id);
    }
    (host, expected)
}
fn spawn_instance(host: &Rc<RefCell<PluginHost>>, descriptor: PluginDescriptor) -> L1Instance {
    let handle = instantiate(host, descriptor.id);
    drive_to_processing(host, handle);
    assert_eq!(
        host.borrow().lifecycle_state(handle),
        Some(LifecycleState::Processing)
    );
    L1Instance {
        host: host.clone(),
        handle,
    }
}
fn plugin_ref(d: PluginDescriptor) -> PluginRef {
    PluginRef {
        descriptor: d.id.to_owned(),
        version: d.version.to_owned(),
        capability_revision: 0,
    }
}
fn evidence_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}
fn environment(format: Format, d: PluginDescriptor, timeout_ms: u64) -> Value {
    let artifact = resolve_artifact(format);
    let runner = runner_program();
    let staged = runner.parent().expect("runner parent").join(format!(
        "{}{}{}",
        env::consts::DLL_PREFIX,
        format.artifact_file(),
        env::consts::DLL_SUFFIX
    ));
    json!({"os":env::consts::OS,"arch":env::consts::ARCH,"environment_kind":"test-plugin","isolation":"out-of-process/l1","format":format.label(),"fixture_artifact_path":artifact.display().to_string(),"fixture_artifact_sha256":file_sha256(&artifact),"staged_fixture_path":staged.display().to_string(),"runner_path":runner.display().to_string(),"runner_sha256":file_sha256(&runner),"ruviform_resolved_rev":ruviform_revision(),"descriptor":{"id":d.id,"name":d.name,"vendor":d.vendor,"version":d.version,"features":d.features},"command_timeout_ms":timeout_ms,"spawn_timeout_ms":timeout_ms,"isolation_mode":"Dedicated"})
}
fn write_evidence(case: &str, verdict: &str, detail: &str, environment: &Value, observed: &Value) {
    let Some(dir) = env::var_os(EVIDENCE_ENV) else {
        return;
    };
    let dir = PathBuf::from(dir);
    fs::create_dir_all(&dir).unwrap();
    let row = json!({"case":case,"driver":"tim04_l1_abi_state/PluginHost+PluginStateSession","verdict":verdict,"detail":detail,"observed":observed,"environment":environment});
    let _guard = evidence_lock().lock().unwrap();
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("tim04_l1_abi_state.jsonl"))
        .unwrap();
    writeln!(f, "{}", serde_json::to_string(&row).unwrap()).unwrap();
}
struct RfstBlob {
    gain: f64,
    checksum: u32,
}
fn parse_rfst(blob: &[u8]) -> RfstBlob {
    let framed = u32::from_le_bytes(blob[0..4].try_into().unwrap()) as usize;
    let stream =
        if (framed == 16 || framed == 20) && blob.len() >= 4 + framed && &blob[4..8] == b"RFST" {
            &blob[4..4 + framed]
        } else {
            blob
        };
    assert!(
        stream.len() == 16 || stream.len() == 20,
        "unexpected RFST length"
    );
    assert_eq!(&stream[0..4], b"RFST");
    assert_eq!(u32::from_le_bytes(stream[4..8].try_into().unwrap()), 2);
    let gain = f64::from_le_bytes(stream[8..16].try_into().unwrap());
    let checksum = if stream.len() == 20 {
        u32::from_le_bytes(stream[16..20].try_into().unwrap())
    } else {
        stream[8..16].iter().fold(0u32, |a, b| a + u32::from(*b))
    };
    RfstBlob { gain, checksum }
}
fn fnv1a32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

fn parse_rffd(blob: &[u8]) -> f64 {
    let framed = u32::from_le_bytes(blob[0..4].try_into().unwrap()) as usize;
    let stream = if framed == 20 && blob.len() >= 4 + framed && &blob[4..8] == b"RFFD" {
        &blob[4..4 + framed]
    } else {
        blob
    };
    assert_eq!(stream.len(), 20, "unexpected RFFD length");
    assert_eq!(&stream[0..4], b"RFFD");
    assert_eq!(u32::from_le_bytes(stream[4..8].try_into().unwrap()), 1);
    let checksum = u32::from_le_bytes(stream[16..20].try_into().unwrap());
    assert_eq!(checksum, fnv1a32(&stream[0..16]), "bad RFFD checksum");
    let value = f64::from_le_bytes(stream[8..16].try_into().unwrap());
    assert!(value.is_finite(), "non-finite RFFD value");
    value
}

fn wait_rffd_plain(port: &mut PluginStateHost, processor: ProcessorId, wanted: f64) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match port.capture(processor, CaptureMode::Coordinated) {
            Ok(capture) if (parse_rffd(&capture.blob) - wanted).abs() <= 1.0e-12 => {
                return capture.blob;
            }
            Ok(_) => {
                assert!(
                    Instant::now() < deadline,
                    "RFFD plain {wanted} never arrived"
                );
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("unexpected capture while waiting for RFFD {wanted}: {error:?}"),
        }
    }
}

fn wait_permission_denied(port: &mut PluginStateHost, processor: ProcessorId) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match port.capture(processor, CaptureMode::Coordinated) {
            Err(synvelis_project::PluginStateCaptureError::Failed(
                PluginStateFailureKind::PermissionDenied,
            )) => return,
            Ok(_) => {
                assert!(
                    Instant::now() < deadline,
                    "typed permission denial never arrived"
                );
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => {
                panic!("unexpected capture while waiting for permission denial: {error:?}")
            }
        }
    }
}

fn wait_permission_recovery(port: &mut PluginStateHost, processor: ProcessorId) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match port.capture(processor, CaptureMode::Coordinated) {
            Ok(capture) => return capture.blob,
            Err(synvelis_project::PluginStateCaptureError::Failed(
                PluginStateFailureKind::PermissionDenied,
            )) => {
                assert!(Instant::now() < deadline, "state surface never disarmed");
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("unexpected capture while waiting for disarm: {error:?}"),
        }
    }
}

type RealSession = PluginStateSession<PluginStateHost, DirectoryPluginStateStore>;
fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}
fn add_track_and_strip(c: &mut ProjectController) -> (synvelis_project::TrackId, StripId) {
    apply(
        c,
        ProjectOp::AddTrack {
            name: "tim04-l1".into(),
        },
    );
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    (track, strip)
}
fn insert_processor(
    c: &mut ProjectController,
    strip: StripId,
    index: usize,
    plugin: PluginRef,
    name: &str,
) -> ProcessorId {
    apply(
        c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index,
            name: name.into(),
            binding: ProcessorBinding::Resolved(plugin),
            sidechain_input: false,
        },
    );
    *c.live().routing.processors.keys().next_back().unwrap()
}
fn project_with_processor(
    d: PluginDescriptor,
) -> (
    ProjectController,
    synvelis_project::TrackId,
    StripId,
    ProcessorId,
) {
    let mut c = ProjectController::new(
        Project::new(ProjectId::new(0), "tim04-l1"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let (track, strip) = add_track_and_strip(&mut c);
    let p = insert_processor(&mut c, strip, 0, plugin_ref(d), "stateful");
    (c, track, strip, p)
}
fn offline_format() -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(OFFLINE_RATE).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::F32,
    }
}

fn offline_spec(output_port: PortId) -> RenderSpec {
    RenderSpec {
        sample_rate: offline_format().sample_rate,
        layout: ChannelLayout::Stereo,
        output_port,
        range_start: 0,
        range_end: OFFLINE_RANGE_END,
        tail: TailSpec::Known(OFFLINE_TAIL),
        job_start: 0,
        job_end: OFFLINE_FRAMES + u64::from(OFFLINE_LATENCY),
        callback_chunk: OFFLINE_BLOCK,
    }
}

fn offline_program() -> (RenderTransport<u32>, Arc<TransportPlan<EventKind>>) {
    let base = TimeBase::sample_rate(OFFLINE_RATE).unwrap();
    let scheduler = TransportScheduler::new(
        base,
        BlockContract::new(1, OFFLINE_BLOCK, InBlockTransportSupport::Unknown),
        DeliveryPolicy::Exact,
        ScheduleBudget::default(),
    );
    let commands = vec![StagedCommand {
        command: TransportCommand::Play,
        due: EngineFrame::new(scheduler.epoch(), 0),
    }];
    let mut plan = TransportPlanBuilder::new(base, PlanGeneration::new(1));
    for (sequence, (frame, normalized)) in OFFLINE_EVENTS.into_iter().enumerate() {
        plan.event(
            MediaTime::new(frame, base),
            u64::try_from(sequence).unwrap(),
            param_event(normalized).kind(),
        )
        .unwrap();
    }
    (
        RenderTransport {
            scheduler,
            commands,
            plans: Vec::new(),
        },
        Arc::new(plan.build()),
    )
}

fn offline_program_digest(
    spec: &RenderSpec,
    transport: &RenderTransport<u32>,
    plan: &TransportPlan<EventKind>,
    node_play_at: u64,
    input: (u64, u64, u8, f32, f32),
) -> String {
    assert!(transport.plans.is_empty() && plan.tempo_map.is_none() && plan.musical_ppqn.is_none());
    assert_eq!(plan.frame_base, transport.scheduler.frame_base());
    assert_eq!(
        plan.frame_base,
        TimeBase::sample_rate(spec.sample_rate.get()).unwrap()
    );
    let commands: Vec<_> = transport
        .commands
        .iter()
        .map(|command| {
            assert_eq!(command.command, TransportCommand::Play);
            assert_eq!(command.due.epoch(), transport.scheduler.epoch());
            ("play", command.due.frame())
        })
        .collect();
    let events: Vec<_> = plan
        .events
        .iter()
        .map(|event| {
            let EventKind::ParamValue(param) = event.payload else {
                panic!("unexpected offline event kind");
            };
            assert!(event.transport_generation.is_none());
            (
                event.position_ticks(),
                event.source_sequence,
                param.param_id.0,
                param.value.get().to_bits(),
            )
        })
        .collect();
    let TailSpec::Known(tail) = spec.tail else {
        panic!("unexpected tail")
    };
    assert_eq!(spec.layout, ChannelLayout::Stereo);
    sha256_hex(
        &serde_json::to_vec(&json!([
            "sv128-render-program/1",
            spec.sample_rate.get(),
            "stereo",
            [spec.range_start, spec.range_end],
            ["known", tail],
            [spec.job_start, spec.job_end],
            spec.callback_chunk,
            [
                input.0,
                input.1,
                input.2,
                input.3.to_bits(),
                input.4.to_bits()
            ],
            commands,
            node_play_at,
            events,
        ]))
        .unwrap(),
    )
}

fn coordinated_initial_state(host: &mut PluginHost, handle: PluginHandle) -> Vec<u8> {
    let HostReply::StateCaptureAgreement { context } = host
        .execute(HostCommand::BeginStateCapture { handle })
        .unwrap()
    else {
        panic!("expected capture agreement");
    };
    assert_eq!(context.boundary(), LifecycleState::Activated);
    let token = context.token();
    let HostReply::CapturedState { outcome } = host
        .execute(HostCommand::CaptureState {
            handle,
            mode: StateCaptureMode::Agreed { token },
        })
        .unwrap()
    else {
        panic!("expected agreed capture");
    };
    assert!(matches!(
        outcome.provenance,
        StateCaptureProvenance::VerifiedAgreement {
            token: echoed, lifecycle: LifecycleState::Activated,
        } if echoed == token
    ));
    let HostReply::State { bytes } = host.execute(HostCommand::SaveState { handle }).unwrap()
    else {
        panic!("expected SaveState byte oracle");
    };
    assert_eq!(bytes, outcome.bytes);
    assert_eq!(parse_rfst(&bytes).gain, 1.0);
    outcome.bytes
}

struct OfflineMeasurement {
    attestation: OfflineRenderAttestation,
    initial_state: Vec<u8>,
}

fn provisional_attestation(
    host: &mut PluginHost,
    handle: PluginHandle,
    cfg: &AttachConfig,
    format: Format,
    d: PluginDescriptor,
    artifact_sha256: &str,
    output_port: PortId,
) -> OfflineMeasurement {
    let initial_state = coordinated_initial_state(host, handle);
    let HostReply::Provenance { provenance } = host
        .execute(HostCommand::QueryProvenance { handle })
        .unwrap()
    else {
        panic!("expected host provenance");
    };
    let ProvenanceField::Value {
        authority: ProvenanceAuthority::HostObserved,
        value: instance,
    } = provenance.instance
    else {
        panic!("expected host-observed instance binding");
    };
    let (abi, adapter_revision) = match format {
        Format::Vst3 => (
            OfflinePluginAbi::Vst3,
            ruviform_plugin_vst3::host::ADAPTER_REVISION,
        ),
        Format::Clap => (
            OfflinePluginAbi::Clap,
            ruviform_plugin_clap::host::ADAPTER_REVISION,
        ),
    };
    let (transport, plan) = offline_program();
    let scope = OfflineRenderScope {
        plugin_id: d.id.into(),
        plugin_version: d.version.into(),
        artifact: OfflinePluginArtifact::BinarySha256(artifact_sha256.into()),
        abi,
        host_mode: OfflineHostMode::L1,
        adapter_revision: adapter_revision.into(),
        buses: cfg.buses.clone(),
        port_format: cfg.port_format,
        bounds: cfg.bounds,
        process_config: cfg.process_config,
        frame_base: cfg.frame_base,
        policy: cfg.policy,
        budget: cfg.budget,
        live_input: false,
        latency_frames: OFFLINE_LATENCY,
        capture: OfflineRenderCaptureScope {
            capability: StateCaptureAgreementCapability::Declared,
            mode: OfflineCaptureMode::Agreed,
            provenance: OfflineCaptureProvenance::VerifiedAgreement,
            lifecycle_boundary: LifecycleState::Activated,
            initial_state_source: OfflineInitialStateSource::CoordinatedCapture,
        },
        initial_state_sha256: sha256_hex(&initial_state),
        transport_program_sha256: offline_program_digest(
            &offline_spec(output_port),
            &transport,
            &plan,
            0,
            OFFLINE_INPUT,
        ),
        tail: TailSpec::Known(OFFLINE_TAIL),
    };
    let evidence = OfflineRenderEvidenceRef {
        artifact: format!(
            "evidence/sv128/{OFFLINE_EVIDENCE}#{}-baseline",
            format.label()
        ),
        oracle: OFFLINE_ORACLE.into(),
        capture: OfflineRenderCaptureEvidence {
            token_outcome: OfflineCaptureTokenOutcome::ExactEchoConsumed,
            save_state_oracle_byte_identical: Some(true),
        },
    };
    // The bridge needs this as input before the measurement can run.
    let attestation = OfflineRenderAttestation::verified(scope, evidence)
        .unwrap()
        .bind_instance(instance.token);
    OfflineMeasurement {
        attestation,
        initial_state,
    }
}

fn offline_graph() -> (
    ruviform_graph::ValidatedGraph,
    ruviform_graph::NodeId,
    PortId,
) {
    let port = |direction| PortDef {
        direction,
        role: ruviform_graph::PortRole::Main,
        format: PortFormat::Audio(offline_format()),
        multiplicity: Multiplicity::unbounded(0),
        capabilities: Vec::new(),
        availability: Availability::Always,
        activation: Activation::Enabled,
    };
    let mut graph = GraphBuilder::new();
    let (source, out) = graph.add_node(&NodeDef {
        kind: NodeKind::Source,
        ports: vec![port(Direction::Output)],
    });
    let (plugin, io) = graph.add_node(&NodeDef {
        kind: NodeKind::Processor,
        ports: vec![port(Direction::Input), port(Direction::Output)],
    });
    let (sink, input) = graph.add_node(&NodeDef {
        kind: NodeKind::Sink,
        ports: vec![port(Direction::Input)],
    });
    for (from, to) in [
        (
            PortRef {
                node: source,
                port: out[0],
            },
            PortRef {
                node: plugin,
                port: io[0],
            },
        ),
        (
            PortRef {
                node: plugin,
                port: io[1],
            },
            PortRef {
                node: sink,
                port: input[0],
            },
        ),
    ] {
        graph.connect(&ConnDef {
            from,
            to,
            delay: EdgeDelay::Zero,
            channel_map: None,
        });
    }
    (
        Validator::validate(&graph.build()).unwrap(),
        plugin,
        input[0],
    )
}

struct OfflineFeeder((u64, u64, u8, f32, f32));

impl InputFeeder for OfflineFeeder {
    fn feed(&mut self, _port: PortId, ctx: &FeedContext, slot: &mut Slot) {
        let (frame_factor, channel_factor, modulus, scale, offset) = self.0;
        let position = u64::try_from(ctx.position_ticks).unwrap();
        for channel in 0..slot.channels {
            let bias = u64::from(channel) * channel_factor;
            let plane = slot.data.channel_mut(usize::from(channel)).unwrap();
            for (frame, sample) in plane[..ctx.frames].iter_mut().enumerate() {
                let phase = ((position + frame as u64) * frame_factor + bias) % u64::from(modulus);
                *sample =
                    (f32::from(u8::try_from(phase).unwrap()) / f32::from(modulus)) * scale + offset;
            }
        }
    }
}

type OfflineMuxerCtor =
    Box<dyn for<'a> FnOnce(&'a mut StagedFile) -> Result<Box<dyn Muxer + 'a>, MediaError>>;

fn render_offline_wav(
    prepared: &mut PreparedRender,
    spec: &RenderSpec,
    transport: &mut RenderTransport<u32>,
    feeder: &mut OfflineFeeder,
    destination: &Path,
) -> RenderReceipt {
    let info = WavOutputSpec {
        sample_rate: spec.sample_rate,
        layout: spec.layout,
        sample_format: SampleFormat::F32,
    }
    .stream_info();
    let encoder = ruviform_io_wav::make_encoder(&info).unwrap();
    let make_muxer: OfflineMuxerCtor = Box::new(move |staged| {
        ruviform_io_wav::open_muxer(staged, std::slice::from_ref(&info))
            .map(|muxer| Box::new(muxer) as Box<dyn Muxer>)
    });
    render(
        prepared,
        transport,
        spec,
        feeder,
        RenderOutput {
            staged: StagedFile::create(destination).unwrap(),
            make_muxer,
            encoder: Box::new(encoder),
            publish_options: PublishOptions::new(PublishMode::CreateNew, Durability::FileSync),
            verify: None::<fn(&mut SealedFile, &OutputFacts) -> Result<(), MediaError>>,
            publish: SealedFile::publish,
        },
        &Progress::new(),
        &CancellationToken::new(),
        &mut |_: &ScheduledEvent<u32>, _| -> Option<NodeEvent> { None },
    )
    .unwrap()
}

fn compare_offline_pcm(wav: &[u8]) -> String {
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    let mut chunks = &wav[12..];
    let pcm = loop {
        let len = u32::from_le_bytes(chunks[4..8].try_into().unwrap()) as usize;
        if &chunks[..4] == b"data" {
            break &chunks[8..8 + len];
        }
        chunks = &chunks[8 + len + len % 2..];
    };
    assert_eq!(pcm.len() as u64, OFFLINE_FRAMES * 8);
    for (frame, stereo) in pcm.as_chunks::<8>().0.iter().enumerate() {
        let gain = match frame {
            0..137 | 5_000.. => 1.0,
            137..2_048 => 0.75,
            _ => 1.75,
        };
        for (channel, float) in stereo.as_chunks::<4>().0.iter().enumerate() {
            let phase = u8::try_from((7 * frame + 31 * channel) % 97).unwrap();
            let expected = ((f32::from(phase) / 97.0) * 1.5 - 0.75) * gain;
            assert_eq!(
                u32::from_le_bytes(*float),
                expected.to_bits(),
                "independent gain oracle at frame {frame}, channel {channel}"
            );
        }
    }
    sha256_hex(pcm)
}

fn offline_host(format: Format) -> PluginHostProcessors {
    let (host, _) = registered_host(
        &[(format, FixtureKind::Stateful)],
        Duration::from_secs(10),
        Some(OFFLINE_LOOKAHEAD),
    );
    PluginHostProcessors::new(host)
}

fn offline_routing_preflight(
    host: PluginHostProcessors,
    project: &ProjectController,
) -> Result<(), RoutingFault> {
    let instance = RuntimeInstanceId(1);
    let epoch = RuntimeClockEpochRef(1);
    let mut engine = RoutingEngine::new(
        EngineConfig {
            sample_rate: OFFLINE_RATE,
            channels: 2,
            block_frames: OFFLINE_BLOCK as usize,
        },
        instance,
        epoch,
    );
    engine.set_processor_host(Box::new(host));
    let revision = project.live_revision();
    engine
        .prepare(
            &RoutingCompileRequest {
                request_id: RoutingBuildRequestId(1),
                expected_project_revision: revision,
                mode: BuildMode::Offline,
                resource_budget: BuildBudget {
                    max_nodes: 64,
                    max_connections: 128,
                    max_frames: OFFLINE_BLOCK as usize,
                },
                runtime_instance: instance,
                device_clock_epoch: epoch,
            },
            project.live(),
            revision,
            RoutingDeps {
                canonical_of: &|_| None,
                clips: Vec::new(),
                inputs: Vec::new(),
                engine_config_generation: 1,
                source_format_generation: 1,
            },
        )
        .map(|_| ())
}

fn measure_offline_format(format: Format, observed: &mut Value) {
    let d = descriptor(format, FixtureKind::Stateful);
    let artifact = resolve_artifact(format);
    let hash = file_sha256(&artifact);
    let (project, _, _, id) = project_with_processor(d);
    let mut host = offline_host(format);
    let host_cell = host.host();
    let measurement = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&measurement);
    let source_hash = hash.clone();
    let graph = offline_graph();
    let (_, node, output_port) = graph;
    host = host.with_offline_attestation_source(move |host, handle, _, cfg| {
        let measured =
            provisional_attestation(host, handle, cfg, format, d, &source_hash, output_port);
        let provisional = measured.attestation.clone();
        *slot.borrow_mut() = Some(measured);
        Some(provisional)
    });
    let routing = &project.live().routing;
    let processor = routing.processors[&id].clone();
    let ports = processor
        .port_ids
        .iter()
        .map(|id| routing.ports[id].clone())
        .collect();
    let connection = host
        .connect(ProcessorConnectRequest {
            processor,
            ports,
            mode: BuildMode::Offline,
            generation: 1,
            node,
            port_format: offline_format(),
            max_frames: OFFLINE_BLOCK,
        })
        .expect("production offline host connect");
    let measured = measurement.borrow_mut().take().unwrap();
    let state_handle = connection.state_handle.unwrap();
    let HostReply::State { bytes } = host_cell
        .borrow_mut()
        .execute(HostCommand::SaveState {
            handle: state_handle,
        })
        .unwrap()
    else {
        panic!("expected SaveState after StartProcessing");
    };
    assert_eq!(measured.initial_state, bytes);
    observed["post_start_state_matches_capture"] = json!(true);
    render_offline_measurement(format, observed, &graph, connection, &host_cell, &measured);

    assert!(matches!(
        offline_routing_preflight(offline_host(format), &project),
        Err(RoutingFault::OfflineCapabilityMismatch)
    ));
    // A different instance must be rejected even for an identical binary and geometry.
    let previous = measured.attestation;
    let reuse = offline_host(format)
        .with_offline_attestation_source(move |_, _, _, _| Some(previous.clone()));
    assert!(matches!(
        offline_routing_preflight(reuse, &project),
        Err(RoutingFault::OfflineCapabilityMismatch)
    ));
    observed["negative_cross_instance"] = json!({
        "projected_support": "not-verified", "routing_fault": "OfflineCapabilityMismatch",
        "verified_issued": false, "render_executed": false,
    });
    let scoped_host =
        offline_host(format).with_offline_attestation_source(move |host, handle, _, cfg| {
            Some(
                provisional_attestation(host, handle, cfg, format, d, &hash, output_port)
                    .attestation,
            )
        });
    offline_routing_preflight(scoped_host, &project).expect("scoped offline routing preflight");
    observed["routing_preflight"] = json!({
        "same_instance_bound_provisional": "prepared",
        "absent_attestation": "OfflineCapabilityMismatch",
        "reused_attestation": "OfflineCapabilityMismatch",
    });
    observed["verified_issued"] = json!(true);
}

fn observe_offline_attach(
    observed: &mut Value,
    measured: &OfflineMeasurement,
    support: OfflineRenderSupport,
) {
    let scope = measured.attestation.scope();
    observed["attach_projected_support"] = json!(format!("{support:?}"));
    assert_eq!(support, OfflineRenderSupport::Verified);
    observed["provenance_match"] = json!(true);
    observed["capture"] = json!({
        "token_outcome": "ExactEchoConsumed", "save_state_oracle_byte_identical": true,
        "quality": "Coordinated", "boundary": "Activated", "provenance": "VerifiedAgreement",
        "initial_state_sha256": scope.initial_state_sha256,
        "state_hex": hex_encode(&measured.initial_state),
    });
    observed["scope"] = json!({
        "sample_rate_hz": OFFLINE_RATE, "channels": 2, "sample_format": "F32",
        "min_frames": scope.process_config.min_frames(), "max_frames": scope.process_config.max_frames(),
        "callback_chunk": OFFLINE_BLOCK, "lookahead_blocks": OFFLINE_LOOKAHEAD,
        "latency_frames": scope.latency_frames, "range": [0, OFFLINE_RANGE_END],
        "tail": ["Known", OFFLINE_TAIL], "live_input": scope.live_input,
        "transport_program_sha256": scope.transport_program_sha256,
        "buses": ["main-stereo-in", "main-stereo-out"],
        "bounds": [scope.bounds.max_frames, scope.bounds.channels],
        "delivery_policy": format!("{:?}", scope.policy),
        "schedule_budget": [
            scope.budget.max_spans_per_callback, scope.budget.max_events_per_span,
            scope.budget.max_pending_applies, scope.budget.max_deferral,
        ],
    });
}

fn render_offline_measurement(
    format: Format,
    observed: &mut Value,
    graph: &(
        ruviform_graph::ValidatedGraph,
        ruviform_graph::NodeId,
        PortId,
    ),
    mut connection: synvelis_player::ProcessorConnection,
    host: &RefCell<PluginHost>,
    measured: &OfflineMeasurement,
) {
    let (graph, node, output_port) = graph;
    observe_offline_attach(observed, measured, connection.processor.offline_support());
    let mut processor = Some(connection.processor);
    let mut factory = |spec: &NodeSpec, _: Option<&InstalledInfo>| -> Result<_, FactoryError> {
        Ok(if spec.id() == *node {
            PrepareOutcome::New(processor.take().unwrap())
        } else {
            PrepareOutcome::Boundary
        })
    };
    let mut prepared = PreparedRender::compile(
        graph,
        &mut factory,
        CompilerConfig {
            max_frames: OFFLINE_BLOCK as usize,
            ..Default::default()
        },
        8,
        OFFLINE_LOOKAHEAD as usize,
    )
    .unwrap();
    prepared.validate_offline_capabilities().unwrap();
    assert_eq!(prepared.total_latency(), u64::from(OFFLINE_LATENCY));
    let (mut transport, plan) = offline_program();
    let spec = offline_spec(*output_port);
    let mut feeder = OfflineFeeder(OFFLINE_INPUT);
    let node_play_at = 0;
    let digest = offline_program_digest(&spec, &transport, &plan, node_play_at, feeder.0);
    let digest_match = measured
        .attestation
        .runtime_transport_program_matches(&digest);
    observed["runtime_transport_program_sha256"] = json!(digest);
    observed["runtime_transport_digest_match"] = json!(digest_match);
    assert!(
        digest_match,
        "stop before render on a runtime program digest mismatch"
    );
    let control = connection.control.as_mut().unwrap();
    control.install_plan(plan, 0).unwrap();
    control
        .request(TransportCommand::Play, node_play_at)
        .unwrap();
    let run = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let destination = env::temp_dir().join(format!("synvelis-tim04-{}-{run}.wav", format.label()));
    let receipt = render_offline_wav(
        &mut prepared,
        &spec,
        &mut transport,
        &mut feeder,
        &destination,
    );
    observed["render_receipt"] = json!({
        "frames_emitted": receipt.frames_emitted, "blocks_processed": receipt.blocks_processed,
        "range_start": receipt.range_start, "range_end_with_tail": receipt.range_end_with_tail,
        "tail_evidence": format!("{:?}", receipt.tail_evidence),
        "latency_frames": prepared.total_latency(), "stale_events_skipped": receipt.stale_events_skipped,
    });
    assert_eq!(receipt.frames_emitted, OFFLINE_FRAMES);
    assert_eq!(receipt.tail_evidence, TailEvidence::Known);
    assert_eq!(receipt.stale_events_skipped, 0);
    drop(prepared);
    let counters = host
        .borrow()
        .audio_counters(connection.state_handle.unwrap())
        .unwrap();
    observed["l1_counters"] = json!({
        "passthrough_submits": counters.passthrough_submits, "dropped_submits": counters.dropped_submits,
        "results_failed_observed": counters.results_failed_observed, "results_dropped": counters.results_dropped,
    });
    assert_eq!(counters.passthrough_submits, u64::from(OFFLINE_LOOKAHEAD));
    assert_eq!(counters.dropped_submits, 0);
    assert_eq!(counters.results_failed_observed, 0);
    assert_eq!(counters.results_dropped, 0);
    let wav = fs::read(&receipt.path).unwrap();
    let pcm_hash = compare_offline_pcm(&wav);
    observed["independent_oracle"] = json!("bit-exact");
    observed["output"] = json!({
        "path": receipt.path, "sha256": sha256_hex(&wav), "pcm_sha256": pcm_hash,
    });
}

#[test]
#[ignore = "artifact-dependent L1 offline measurement (run `mise run test-tim04-l1`)"]
fn l1_stateful_offline_attestation() {
    let mut file = env::var_os(EVIDENCE_ENV).map(|dir| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(dir);
        fs::create_dir_all(&dir).unwrap();
        fs::File::create(dir.join(OFFLINE_EVIDENCE)).unwrap()
    });
    let mut failed = Vec::new();
    for format in [Format::Vst3, Format::Clap] {
        let d = descriptor(format, FixtureKind::Stateful);
        let mut environment = json!({
            "os": env::consts::OS, "arch": env::consts::ARCH,
            "ruviform_resolved_rev": ruviform_revision(), "abi": format.label(),
            "host_mode": "L1", "isolation": "Dedicated",
        });
        let mut observed = json!({
            "verified_issued": false,
            "artifact_eligibility": "tim04_rcp01_state_projection.jsonl#real-plugin-offline-render",
            "non_claims": ["full Synvelis export", "L0", "sub-max split", "commercial plugins", "ABI-wide", "external asset determinism", "product acceptance"],
        });
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            environment = self::environment(format, d, 10_000);
            environment["abi"] = json!(format.label());
            environment["host_mode"] = json!("L1");
            environment["adapter_revision"] = json!(match format {
                Format::Vst3 => ruviform_plugin_vst3::host::ADAPTER_REVISION,
                Format::Clap => ruviform_plugin_clap::host::ADAPTER_REVISION,
            });
            environment["evidence_artifact"] = json!(OFFLINE_EVIDENCE);
            environment["oracle"] = json!(OFFLINE_ORACLE);
            measure_offline_format(format, &mut observed);
            environment["scope_digest"] = json!(sha256_hex(
                &serde_json::to_vec(&json!([
                    environment["descriptor"],
                    environment["fixture_artifact_sha256"],
                    environment["abi"],
                    environment["host_mode"],
                    environment["adapter_revision"],
                    observed["scope"],
                    observed["capture"]["initial_state_sha256"],
                ]))
                .unwrap()
            ));
        }));
        let (verdict, detail) = match outcome {
            Ok(()) => (
                "Pass",
                "L1 scoped baseline matched the bit-exact PCM oracle".to_owned(),
            ),
            Err(error) => {
                failed.push(format.label());
                let message = error
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| error.downcast_ref::<&str>().copied())
                    .unwrap_or("offline harness panic");
                observed["verified_issued"] = json!(false);
                ("Fail", message.to_owned())
            }
        };
        let row = json!({
            "case": format!("{}-baseline", format.label()), "verdict": verdict, "detail": detail,
            "driver": "tim04_l1_abi_state/PluginHostProcessors+PreparedRender",
            "observed": observed, "environment": environment,
        });
        if let Some(file) = &mut file {
            writeln!(file, "{row}").unwrap();
        }
    }
    assert!(failed.is_empty(), "offline measurement failed: {failed:?}");
}

fn temp_store_root(case: &str) -> PathBuf {
    env::temp_dir().join(format!("synvelis-tim04-l1-{case}-{}", std::process::id()))
}
fn session_for(
    root: &Path,
    host: Rc<RefCell<PluginHost>>,
    bindings: &[(ProcessorId, PluginHandle, PluginDescriptor)],
) -> RealSession {
    let mut port = PluginStateHost::new(host);
    for &(p, h, d) in bindings {
        port.bind(p, h, &plugin_ref(d), 1);
    }
    if root.exists() {
        fs::remove_dir_all(root).unwrap();
    }
    let store = DirectoryPluginStateStore::create(root).unwrap();
    PluginStateSession::new(port, store)
}
fn save_request(c: &ProjectController) -> PluginStateSaveRequest<'_> {
    PluginStateSaveRequest {
        project: c.live(),
        project_revision: c.live_revision().0,
        project_head: None,
        mode: CaptureMode::Coordinated,
        policy: StateQualityPolicy::Strict,
        stored_at: "tim04-l1".into(),
    }
}
fn save_strict(
    session: &mut RealSession,
    c: &ProjectController,
) -> synvelis_project::PluginStateReceipt {
    session.save(&save_request(c)).unwrap()
}
fn captured_digest(
    receipt: &synvelis_project::PluginStateReceipt,
    p: ProcessorId,
) -> (synvelis_project::ContentDigest, u64, StateCaptureQuality) {
    let record = receipt
        .records
        .iter()
        .find(|r| r.processor_id == p)
        .expect("processor record");
    match record.outcome {
        PluginStateOutcome::Captured {
            quality,
            blob_digest,
            blob_len,
        } => (blob_digest, blob_len, quality),
        ref other => panic!("save did not capture state: {other:?}"),
    }
}
fn blob_bytes(root: &Path, digest: &synvelis_project::ContentDigest) -> Vec<u8> {
    fs::read(root.join("blobs").join(digest_hex(digest))).expect("read captured RFST blob")
}

// ── Real-RFST permission matrix store seam ───────────────────────

#[derive(Default)]
struct L1MatrixState {
    manifests: BTreeMap<String, Vec<u8>>,
    blobs: BTreeMap<String, Vec<u8>>,
    head_name: Option<String>,
    denied: BTreeSet<PluginStateStoreOperation>,
    calls: Vec<PluginStateStoreOperation>,
    blob_indeterminate: Option<bool>,
    head_indeterminate: Option<bool>,
}

/// Shared test-only store seam. The handle cloned outside the
/// session controls deterministic faults while the session owns
/// another handle to the same state. Denials are typed at the
/// `PluginStateStore` boundary; no filesystem ACL or OS-account
/// behavior is part of the oracle.
#[derive(Clone, Default)]
struct L1MatrixStore {
    state: Rc<RefCell<L1MatrixState>>,
}

impl L1MatrixStore {
    fn reset(&self) {
        let mut state = self.state.borrow_mut();
        state.denied.clear();
        state.calls.clear();
        state.blob_indeterminate = None;
        state.head_indeterminate = None;
    }

    fn deny(&self, operation: PluginStateStoreOperation) {
        self.state.borrow_mut().denied.insert(operation);
    }

    fn denied_error(operation: PluginStateStoreOperation) -> PluginStateStoreError {
        let effect = match operation {
            PluginStateStoreOperation::BlobPublish
            | PluginStateStoreOperation::ManifestPublish
            | PluginStateStoreOperation::HeadUpdate => PluginStateStorePublishEffect::NotPublished,
            PluginStateStoreOperation::HeadRead
            | PluginStateStoreOperation::ManifestRead
            | PluginStateStoreOperation::BlobRead => PluginStateStorePublishEffect::NotApplicable,
        };
        PluginStateStoreError::PermissionDenied {
            operation,
            effect,
            detail: format!("deterministic L1 matrix injection at {operation}"),
        }
    }

    fn check(&self, operation: PluginStateStoreOperation) -> Result<(), PluginStateStoreError> {
        let mut state = self.state.borrow_mut();
        state.calls.push(operation);
        if state.denied.contains(&operation) {
            return Err(Self::denied_error(operation));
        }
        Ok(())
    }
}

impl PluginStateStore for L1MatrixStore {
    fn publish_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError> {
        self.check(PluginStateStoreOperation::ManifestPublish)?;
        let name = plugin_state_manifest_name(bytes);
        self.state
            .borrow_mut()
            .manifests
            .insert(name.clone(), bytes.to_vec());
        Ok(name)
    }

    fn update_head(&mut self, name: &str) -> Result<(), PluginStateStoreError> {
        self.check(PluginStateStoreOperation::HeadUpdate)?;
        self.state.borrow_mut().head_name = Some(name.to_owned());
        Ok(())
    }

    fn save_manifest(&mut self, bytes: &[u8]) -> Result<String, PluginStateStoreError> {
        if self
            .state
            .borrow()
            .denied
            .contains(&PluginStateStoreOperation::ManifestPublish)
        {
            self.state
                .borrow_mut()
                .calls
                .push(PluginStateStoreOperation::ManifestPublish);
            return Err(Self::denied_error(
                PluginStateStoreOperation::ManifestPublish,
            ));
        }
        if self
            .state
            .borrow()
            .denied
            .contains(&PluginStateStoreOperation::HeadUpdate)
        {
            self.state
                .borrow_mut()
                .calls
                .push(PluginStateStoreOperation::HeadUpdate);
            return Err(Self::denied_error(PluginStateStoreOperation::HeadUpdate));
        }
        self.state
            .borrow_mut()
            .calls
            .push(PluginStateStoreOperation::ManifestPublish);
        let name = plugin_state_manifest_name(bytes);
        self.state
            .borrow_mut()
            .manifests
            .insert(name.clone(), bytes.to_vec());
        self.state
            .borrow_mut()
            .calls
            .push(PluginStateStoreOperation::HeadUpdate);
        let head_indeterminate = self.state.borrow().head_indeterminate;
        if let Some(applied) = head_indeterminate {
            if applied {
                self.state.borrow_mut().head_name = Some(name.clone());
            }
            return Err(PluginStateStoreError::Indeterminate {
                operation: PluginStateStoreOperation::HeadUpdate,
            });
        }
        self.state.borrow_mut().head_name = Some(name.clone());
        Ok(name)
    }

    fn head(&self) -> Result<Option<String>, PluginStateStoreError> {
        let mut state = self.state.borrow_mut();
        state.calls.push(PluginStateStoreOperation::HeadRead);
        if state.denied.contains(&PluginStateStoreOperation::HeadRead) {
            return Err(Self::denied_error(PluginStateStoreOperation::HeadRead));
        }
        Ok(state.head_name.clone())
    }

    fn manifest_names(&self) -> Result<Vec<String>, PluginStateStoreError> {
        // `DirectoryPluginStateStore` enumerates the manifests
        // directory without reading HEAD; mirror that so ordering-key
        // allocation does not depend on `HeadRead`.
        Ok(self.state.borrow().manifests.keys().cloned().collect())
    }

    fn read_manifest(&self, name: &str) -> Result<Vec<u8>, PluginStateStoreError> {
        let mut state = self.state.borrow_mut();
        state.calls.push(PluginStateStoreOperation::ManifestRead);
        if state
            .denied
            .contains(&PluginStateStoreOperation::ManifestRead)
        {
            return Err(Self::denied_error(PluginStateStoreOperation::ManifestRead));
        }
        state
            .manifests
            .get(name)
            .cloned()
            .ok_or(PluginStateStoreError::NotFound)
    }

    fn put_blob(
        &mut self,
        digest: &synvelis_project::ContentDigest,
        bytes: &[u8],
    ) -> Result<(), PluginStateStoreError> {
        self.check(PluginStateStoreOperation::BlobPublish)?;
        let blob_indeterminate = self.state.borrow().blob_indeterminate;
        if let Some(applied) = blob_indeterminate {
            if applied {
                self.state
                    .borrow_mut()
                    .blobs
                    .insert(digest_hex(digest), bytes.to_vec());
            }
            return Err(PluginStateStoreError::Indeterminate {
                operation: PluginStateStoreOperation::BlobPublish,
            });
        }
        self.state
            .borrow_mut()
            .blobs
            .insert(digest_hex(digest), bytes.to_vec());
        Ok(())
    }

    fn read_blob(
        &self,
        digest: &synvelis_project::ContentDigest,
    ) -> Result<Vec<u8>, PluginStateStoreError> {
        let mut state = self.state.borrow_mut();
        state.calls.push(PluginStateStoreOperation::BlobRead);
        if state.denied.contains(&PluginStateStoreOperation::BlobRead) {
            return Err(Self::denied_error(PluginStateStoreOperation::BlobRead));
        }
        state
            .blobs
            .get(&digest_hex(digest))
            .cloned()
            .ok_or(PluginStateStoreError::NotFound)
    }
}

fn operation_key(operation: PluginStateStoreOperation) -> &'static str {
    match operation {
        PluginStateStoreOperation::BlobPublish => "blob_publish",
        PluginStateStoreOperation::ManifestPublish => "manifest_publish",
        PluginStateStoreOperation::HeadUpdate => "head_update",
        PluginStateStoreOperation::HeadRead => "head_read",
        PluginStateStoreOperation::ManifestRead => "manifest_read",
        PluginStateStoreOperation::BlobRead => "blob_read",
    }
}

fn matrix_environment(
    format: Format,
    d: PluginDescriptor,
    fault_point: &str,
    policy: StateQualityPolicy,
    capture_quality: StateCaptureQuality,
) -> Value {
    let mut environment = environment(format, d, 5000);
    let object = environment.as_object_mut().unwrap();
    object.insert(
        "store_backend".into(),
        json!("in-memory fault-injecting PluginStateStore"),
    );
    object.insert("fault_point".into(), json!(fault_point));
    object.insert("policy".into(), json!(format!("{policy:?}")));
    object.insert(
        "capture_quality".into(),
        json!(format!("{capture_quality:?}")),
    );
    environment
}

fn state_snapshot(store: &L1MatrixStore) -> Value {
    let state = store.state.borrow();
    json!({
        "head": state.head_name,
        "manifests": state.manifests.keys().collect::<Vec<_>>(),
        "manifest_sha256": state.manifests.iter().map(|(name,bytes)| json!({"name":name,"sha256":sha256_hex(bytes)})).collect::<Vec<_>>(),
        "blob_digests": state.blobs.keys().collect::<Vec<_>>(),
        "blob_sha256": state.blobs.iter().map(|(digest,bytes)| json!({"digest":digest,"sha256":sha256_hex(bytes),"len":bytes.len()})).collect::<Vec<_>>(),
    })
}
#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner and fixture artifacts (run `mise run test-tim04-l1`)"]
fn l1_scan_lifecycle_and_capture_quality_matrix() {
    for format in [Format::Vst3, Format::Clap] {
        let mut routes = vec![
            (format, FixtureKind::Stateful),
            (format, FixtureKind::Fault),
            (format, FixtureKind::Gain),
        ];
        if format == Format::Vst3 {
            routes.push((format, FixtureKind::StatefulSingle));
        }
        let (host, descriptors) = prepare_host(&routes, Duration::from_secs(5));
        for ((_, kind), descriptor) in routes.into_iter().zip(descriptors) {
            let instance = spawn_instance(&host, descriptor);
            let processor = ProcessorId::new(1);
            let mut port = PluginStateHost::new(host.clone());
            port.bind(processor, instance.handle, &plugin_ref(descriptor), 1);
            let mut environment = environment(format, descriptor, 5000);
            environment["runner_wire_capability"] = json!("WIRE_CAPABILITY_STATE_CAPTURE");
            for lifecycle in [LifecycleState::Processing, LifecycleState::Activated] {
                if lifecycle == LifecycleState::Activated {
                    host.borrow_mut()
                        .execute(HostCommand::StopProcessing {
                            handle: instance.handle,
                        })
                        .unwrap();
                }
                assert_eq!(
                    host.borrow().lifecycle_state(instance.handle),
                    Some(lifecycle)
                );
                for mode in [
                    CaptureMode::Coordinated,
                    CaptureMode::Quiescent,
                    CaptureMode::BestEffort,
                ] {
                    let result = port.capture(processor, mode);
                    let mut observed = l1_capture_case(format, kind, lifecycle, mode, &result);
                    observed["fixture"] = json!(descriptor.name);
                    if kind == FixtureKind::Gain && mode == CaptureMode::Coordinated {
                        // The L1 command-side issuer checks the boundary before
                        // dispatch to the control face's capability query. This
                        // does not grant a private agreement to the gain fixture.
                        let (expected, detail) = if lifecycle == LifecycleState::Processing {
                            (
                                HostError::InvalidValue,
                                "processing-boundary (separate host probe)",
                            )
                        } else {
                            (HostError::Unsupported, "unsupported (separate host probe)")
                        };
                        assert_eq!(
                            host.borrow_mut()
                                .execute(HostCommand::BeginStateCapture {
                                    handle: instance.handle,
                                })
                                .unwrap_err(),
                            expected
                        );
                        observed["agreement_result"] = json!(detail);
                    }
                    write_evidence(
                        &format!(
                            "{}-matrix-{}-{lifecycle:?}-{mode:?}",
                            format.label(),
                            descriptor.name
                        ),
                        if result.is_ok() {
                            "Pass"
                        } else {
                            "Unsupported"
                        },
                        "L1 fixture state capture quality and blob oracle",
                        &environment,
                        &observed,
                    );
                }
            }
        }
    }
}

fn l1_capture_case(
    format: Format,
    kind: FixtureKind,
    lifecycle: LifecycleState,
    mode: CaptureMode,
    result: &Result<
        synvelis_project::PluginStateCapture,
        synvelis_project::PluginStateCaptureError,
    >,
) -> Value {
    let attempt = mode == CaptureMode::Coordinated;
    let processing = lifecycle == LifecycleState::Processing;
    let agreement_capable = kind == FixtureKind::Stateful;
    let mut row = json!({
        "mode": format!("{mode:?}"),
        "lifecycle": format!("{lifecycle:?}"),
        "agreement_attempted": attempt,
        "fixture_private_agreement": agreement_capable,
        "non_claims": ["general production agreement", "offline attestation", "product acceptance"],
    });
    if kind == FixtureKind::Gain {
        assert_eq!(
            result.as_ref().unwrap_err(),
            &synvelis_project::PluginStateCaptureError::Unsupported
        );
        row["agreement_result"] = json!(if attempt {
            "no-capture-detail"
        } else {
            "not-requested"
        });
        row["provenance"] = Value::Null;
        row["achieved_quality"] = Value::Null;
        row["blob_len"] = Value::Null;
        row["blob_sha256"] = Value::Null;
        return row;
    }

    let capture = result.as_ref().unwrap();
    let (expected_agreement, expected_quality) = match (attempt, agreement_capable, processing) {
        (false, _, true) => ("not-requested", StateCaptureQuality::BestEffort),
        (false, _, false) => ("not-requested", StateCaptureQuality::Quiescent),
        // L1 prep_begin_capture refuses Processing before the capability gate.
        // The in-process host has a separate, capability-first oracle.
        (true, _, true) => ("processing-boundary", StateCaptureQuality::BestEffort),
        (true, true, false) => ("acknowledged", StateCaptureQuality::Coordinated),
        (true, false, false) => ("unsupported", StateCaptureQuality::Quiescent),
    };
    let (agreement, provenance) = capture
        .detail
        .as_deref()
        .and_then(|text| text.strip_prefix("agreement="))
        .and_then(|text| text.split_once("; provenance="))
        .expect("capture detail includes agreement result and host provenance");
    assert_eq!(agreement, expected_agreement);
    assert_eq!(capture.achieved, expected_quality);
    assert_eq!(capture.observation.processing, processing);
    assert_eq!(capture.observation.stable_boundary, !processing);
    let expected_len = match (format, kind) {
        (Format::Clap, _) => 20,
        (Format::Vst3, FixtureKind::StatefulSingle) => 28,
        (Format::Vst3, _) => 48,
    };
    assert_eq!(capture.blob.len(), expected_len);
    if kind == FixtureKind::Fault {
        assert_eq!(parse_rffd(&capture.blob), 0.0);
    } else {
        assert_eq!(parse_rfst(&capture.blob).gain, 1.0);
    }
    row["agreement_result"] = json!(agreement);
    row["provenance"] = json!(provenance);
    row["achieved_quality"] = json!(format!("{:?}", capture.achieved));
    row["blob_len"] = json!(capture.blob.len());
    row["blob_sha256"] = json!(sha256_hex(&capture.blob));
    row
}

#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner and fixture artifacts (run `mise run test-tim04-l1`)"]
fn l1_stateful_save_mutate_restore_save_roundtrip() {
    for format in [Format::Vst3, Format::Clap] {
        let (host, ds) = prepare_host(&[(format, FixtureKind::Stateful)], Duration::from_secs(5));
        let sd = ds[0];
        let instance = spawn_instance(&host, sd);
        let (c, _track, _strip, processor) = project_with_processor(sd);
        let root = temp_store_root("roundtrip");
        let mut session = session_for(&root, host.clone(), &[(processor, instance.handle, sd)]);
        host.borrow_mut()
            .execute(HostCommand::StopProcessing {
                handle: instance.handle,
            })
            .unwrap();
        let initial = save_strict(&mut session, &c);
        let (initial_digest, initial_len, initial_quality) = captured_digest(&initial, processor);
        let initial_bytes = blob_bytes(&root, &initial_digest);
        let parsed = parse_rfst(&initial_bytes);
        assert_eq!(parsed.gain, 1.0);
        assert_eq!(initial_len, initial_bytes.len() as u64);
        assert_eq!(initial_quality, StateCaptureQuality::Coordinated);
        assert!(initial.summary.exact_eligible_for_processors(1));
        host.borrow_mut()
            .execute(HostCommand::StartProcessing {
                handle: instance.handle,
            })
            .unwrap();
        let strict_error = session.save(&save_request(&c)).unwrap_err();
        let PluginStateError::QualityRejected { summary } = strict_error else {
            panic!("processing Strict save must be quality-rejected: {strict_error:?}");
        };
        assert_eq!(summary.degraded, 1);
        assert!(!summary.exact_eligible());
        write_evidence(
            &format!("{}-stateful-strict-quality", format.label()),
            "Pass",
            "Strict accepts Coordinated at a stopped boundary and rejects processing BestEffort",
            &environment(format, sd, 5000),
            &json!({
                "mode": "Coordinated",
                "stopped_quality": format!("{initial_quality:?}"),
                "stopped_summary": initial.summary,
                "stopped_blob_len": initial_len,
                "stopped_blob_sha256": digest_hex(&initial_digest),
                "processing_rejected_summary": summary,
                "non_claims": ["offline attestation", "product acceptance"],
            }),
        );
        let resend = submit_event_until_landed(&host, instance.handle, 0.375);
        let (seen, calls, substituted) =
            wait_for_gain_output(&host, instance.handle, 0.375, -0.1875);
        assert!(seen, "delivered audio never showed the x0.75 mutation");
        host.borrow_mut()
            .execute(HostCommand::StopProcessing {
                handle: instance.handle,
            })
            .unwrap();
        let mutated = save_strict(&mut session, &c);
        let (mutated_digest, _, _) = captured_digest(&mutated, processor);
        let mutated_bytes = blob_bytes(&root, &mutated_digest);
        assert_ne!(mutated_bytes, initial_bytes);
        assert_eq!(parse_rfst(&mutated_bytes).gain, 0.75);
        session
            .restore(&PluginStateRestoreRequest {
                project: c.live(),
                manifest: initial.manifest_name.clone(),
            })
            .unwrap();
        host.borrow_mut()
            .execute(HostCommand::StartProcessing {
                handle: instance.handle,
            })
            .unwrap();
        let (restored_seen, restore_calls, restore_substituted) =
            wait_for_gain_output(&host, instance.handle, 0.5, -0.25);
        assert!(
            restored_seen,
            "delivered audio never showed the restored unity gain"
        );
        host.borrow_mut()
            .execute(HostCommand::StopProcessing {
                handle: instance.handle,
            })
            .unwrap();
        let resaved = save_strict(&mut session, &c);
        let (resaved_digest, _, _) = captured_digest(&resaved, processor);
        let resaved_bytes = blob_bytes(&root, &resaved_digest);
        assert_eq!(resaved_bytes, initial_bytes);
        assert_eq!(resaved_digest, initial_digest);
        write_evidence(
            &format!("{}_stateful_save_restore_roundtrip", format.label()),
            "Pass",
            "save mutate restore save returns to initial blob bytes and digest",
            &environment(format, sd, 5000),
            &json!({"initial":{"len":initial_bytes.len(),"sha256":sha256_hex(&initial_bytes),"gain":parse_rfst(&initial_bytes).gain,"checksum":parse_rfst(&initial_bytes).checksum,"receipt_digest":digest_hex(&initial_digest),"receipt_len":initial_len},"mutated":{"len":mutated_bytes.len(),"sha256":sha256_hex(&mutated_bytes),"gain":parse_rfst(&mutated_bytes).gain,"receipt_digest":digest_hex(&mutated_digest)},"resaved":{"sha256":sha256_hex(&resaved_bytes),"receipt_digest":digest_hex(&resaved_digest)},"ordering":{"mutation_resend_attempt":resend,"matched_call":calls,"substituted_calls":substituted,"restore_matched_call":restore_calls,"restore_substituted_calls":restore_substituted},"manifest_receipt":{"manifest_name":initial.manifest_name,"manifest_digest":format!("{:?}",initial.manifest_digest)}}),
        );
    }
}
#[expect(
    clippy::too_many_lines,
    reason = "the fault matrix keeps each mode's setup, oracle, and evidence in one consumer-run sequence"
)]
#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner and fixture artifacts (run `mise run test-tim04-l1`)"]
fn l1_fault_projection_and_old_blob_protection() {
    for format in [Format::Vst3, Format::Clap] {
        for (mode, normalized, expected) in [
            ("abort", 0.125, PluginStateFailureKind::Crashed),
            ("exit42", 0.3025, PluginStateFailureKind::Crashed),
            ("hang", 0.375, PluginStateFailureKind::Timeout),
        ] {
            let timeout = Duration::from_millis(500);
            let (host, ds) = prepare_host(
                &[
                    (format, FixtureKind::Stateful),
                    (format, FixtureKind::Fault),
                ],
                timeout,
            );
            let sd = ds[0];
            let fd = ds[1];
            let stateful = spawn_instance(&host, sd);
            let fault = spawn_instance(&host, fd);
            let (mut c, _track, strip, sp) = project_with_processor(sd);
            let root = temp_store_root("fault");
            let mut session = session_for(&root, host.clone(), &[(sp, stateful.handle, sd)]);
            host.borrow_mut()
                .execute(HostCommand::StopProcessing {
                    handle: stateful.handle,
                })
                .unwrap();
            let initial = save_strict(&mut session, &c);
            let (initial_digest, _, _) = captured_digest(&initial, sp);
            let blob_path = root.join("blobs").join(digest_hex(&initial_digest));
            let before_blob = fs::read(&blob_path).unwrap();
            let before_head = fs::read_to_string(root.join("HEAD")).unwrap();
            let before_manifests: BTreeSet<_> = fs::read_dir(root.join("manifests"))
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(initial.records.len(), 1);
            assert_eq!(digest_hex(&initial_digest), sha256_hex(&before_blob));
            let fp = insert_processor(&mut c, strip, 1, plugin_ref(fd), "fault");
            session
                .port_mut()
                .bind(fp, fault.handle, &plugin_ref(fd), 1);
            let arm_attempt = arm_fault(&host, fault.handle, normalized);
            if mode == "hang" {
                for _ in 0..6 {
                    submit_block(&host, fault.handle, EventList::empty(FRAMES_U32));
                }
            } else {
                assert!(
                    wait_failed(&host, fault.handle),
                    "fault child did not converge to Failed for {mode}"
                );
            }
            let capture_err = session
                .port_mut()
                .capture(fp, CaptureMode::Coordinated)
                .unwrap_err();
            let capture_kind = match capture_err {
                synvelis_project::PluginStateCaptureError::Failed(kind) => kind,
                other @ synvelis_project::PluginStateCaptureError::Unsupported => {
                    panic!("unexpected capture error {other:?}")
                }
            };
            assert_eq!(
                capture_kind, expected,
                "{mode} must project to {expected:?}"
            );
            assert!(
                wait_failed(&host, fault.handle),
                "fault child did not converge to Failed after the state command for {mode}"
            );
            let restore_err = session.port_mut().restore(fp, &before_blob).unwrap_err();
            let restore_kind = match restore_err {
                synvelis_project::PluginStateCaptureError::Failed(kind) => kind,
                other @ synvelis_project::PluginStateCaptureError::Unsupported => {
                    panic!("unexpected restore error {other:?}")
                }
            };
            assert_eq!(
                restore_kind, expected,
                "faulted instance restore must fail closed"
            );
            let notification = session.port().failure_notification(fault.handle);
            let diagnostic = host.borrow().diagnostics_for_handle(fault.handle);
            let save_err = session.save(&save_request(&c)).unwrap_err();
            let summary = match save_err {
                PluginStateError::QualityRejected { summary } => summary,
                other => panic!("strict save must be quality-rejected, got {other:?}"),
            };
            let after_blob = fs::read(&blob_path).unwrap();
            let after_head = fs::read_to_string(root.join("HEAD")).unwrap();
            let after_manifests: BTreeSet<_> = fs::read_dir(root.join("manifests"))
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(after_blob, before_blob, "old blob bytes changed");
            assert_eq!(sha256_hex(&after_blob), digest_hex(&initial_digest));
            assert_eq!(after_head, before_head, "HEAD changed");
            assert_eq!(
                after_manifests, before_manifests,
                "a new manifest published"
            );
            let (exit_text, cause_text) = match notification {
                Some(HostNotification::InstanceFailed { exit, cause, .. }) => {
                    (format!("{exit:?}"), format!("{cause:?}"))
                }
                other => (format!("{other:?}"), "missing".into()),
            };
            write_evidence(
                &format!("{}_fault_{mode}_projection_old_blob", format.label()),
                "Pass",
                "fault projects typed failure and strict save protects the old blob",
                &environment(format, fd, 500),
                &json!({"fault_mode":mode,"normalized":normalized,"arm_attempt":arm_attempt,"capture_failure_kind":format!("{capture_kind:?}"),"restore_failure_kind":format!("{restore_kind:?}"),"notification_exit":exit_text,"failure_cause":cause_text,"diagnostics":diagnostic.map(|r|json!({"diagnostics_id":r.diagnostics_id,"phase":format!("{:?}",r.phase),"cause":format!("{:?}",r.cause)})),"strict_rejection_summary":format!("{summary:?}"),"old_blob":{"sha256":digest_hex(&initial_digest),"len":before_blob.len(),"bytes_hex":hex_encode(&before_blob)},"head_unchanged":after_head==before_head,"manifest_set_unchanged":after_manifests==before_manifests}),
            );
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the permission matrix keeps real-byte capture, independent fault rows, and evidence in one consumer run"
)]
#[test]
#[ignore = "artifact-dependent L1 lane: requires prebuilt test-only runner and fixture artifacts (run `mise run test-tim04-l1`)"]
fn l1_permission_fault_matrix_real_rfst() {
    for format in [Format::Vst3, Format::Clap] {
        let (host, ds) = prepare_host(
            &[
                (format, FixtureKind::Stateful),
                (format, FixtureKind::Fault),
            ],
            Duration::from_secs(5),
        );
        let sd = ds[0];
        let fd = ds[1];
        let stateful = spawn_instance(&host, sd);
        let fault = spawn_instance(&host, fd);
        let (mut c, _track, strip, sp) = project_with_processor(sd);
        host.borrow_mut()
            .execute(HostCommand::StopProcessing {
                handle: stateful.handle,
            })
            .unwrap();

        let mut port = PluginStateHost::new(host.clone());
        port.bind(sp, stateful.handle, &plugin_ref(sd), 1);
        let store = L1MatrixStore::default();
        let control = store.clone();
        let mut session = PluginStateSession::new(port, store);
        let mut initial_request = save_request(&c);
        initial_request.stored_at = "permission-matrix-initial".into();
        let initial = session.save(&initial_request).unwrap();
        let (input_digest, input_len, input_quality) = captured_digest(&initial, sp);
        let input_bytes = control
            .state
            .borrow()
            .blobs
            .get(&digest_hex(&input_digest))
            .expect("captured real RFST blob")
            .clone();
        let parsed = parse_rfst(&input_bytes);
        assert_eq!(input_quality, StateCaptureQuality::Coordinated);
        let input_evidence = json!({
            "len": input_bytes.len(),
            "sha256": sha256_hex(&input_bytes),
            "receipt_digest": digest_hex(&input_digest),
            "receipt_len": input_len,
            "rfst": {"gain": parsed.gain, "checksum": parsed.checksum},
        });
        write_evidence(
            &format!("{}_permission_matrix_input_rfst", format.label()),
            "Pass",
            "actual RFST bytes captured from test_stateful are the matrix input",
            &matrix_environment(
                format,
                sd,
                "none",
                StateQualityPolicy::Strict,
                input_quality,
            ),
            &input_evidence,
        );

        for operation in [
            PluginStateStoreOperation::BlobPublish,
            PluginStateStoreOperation::ManifestPublish,
            PluginStateStoreOperation::HeadUpdate,
        ] {
            for policy in [StateQualityPolicy::Strict, StateQualityPolicy::Standard] {
                control.reset();
                let before = state_snapshot(&control);
                control.deny(operation);
                let mut request = save_request(&c);
                request.policy = policy;
                request.stored_at = format!("permission-{}-{policy:?}", operation_key(operation));
                let error = session.save(&request).unwrap_err();
                let PluginStateError::Store(PluginStateStoreError::PermissionDenied {
                    operation: actual,
                    effect,
                    detail,
                }) = error
                else {
                    panic!("expected typed store permission denial, got {error:?}");
                };
                assert_eq!(actual, operation);
                assert_eq!(effect, PluginStateStorePublishEffect::NotPublished);
                let after = state_snapshot(&control);
                assert_eq!(after, before, "denial changed reachable store state");
                write_evidence(
                    &format!(
                        "{}_permission_save_{}_{}",
                        format.label(),
                        operation_key(operation),
                        format!("{policy:?}").to_ascii_lowercase()
                    ),
                    "Pass",
                    "typed publish denial leaves previous HEAD/manifest/blob state unchanged",
                    &matrix_environment(
                        format,
                        sd,
                        operation_key(operation),
                        policy,
                        input_quality,
                    ),
                    &json!({
                        "input_rfst": input_evidence,
                        "typed_error": {"operation": format!("{actual:?}"), "effect": format!("{effect:?}"), "detail": detail},
                        "before": before,
                        "after": after,
                        "old_state_protected": true,
                    }),
                );
            }
        }

        for operation in [
            PluginStateStoreOperation::HeadRead,
            PluginStateStoreOperation::ManifestRead,
            PluginStateStoreOperation::BlobRead,
        ] {
            control.reset();
            control.deny(operation);
            let head_name = control.state.borrow().head_name.clone();
            let request = PluginStateRestoreRequest {
                project: c.live(),
                manifest: if operation == PluginStateStoreOperation::ManifestRead {
                    head_name
                } else {
                    None
                },
            };
            let observed = match session.restore(&request) {
                Err(PluginStateError::Store(PluginStateStoreError::PermissionDenied {
                    operation: actual,
                    effect,
                    detail,
                })) => {
                    assert_eq!(actual, operation);
                    assert_eq!(effect, PluginStateStorePublishEffect::NotApplicable);
                    json!({"result":"session_error","operation":format!("{actual:?}"),"effect":format!("{effect:?}"),"detail":detail})
                }
                Ok(receipt) => {
                    assert_eq!(operation, PluginStateStoreOperation::BlobRead);
                    assert!(matches!(
                        receipt.records[0].outcome,
                        PluginStateRestoreOutcome::StoreFailed {
                            operation: PluginStateStoreOperation::BlobRead,
                            kind: PluginStateFailureKind::PermissionDenied,
                        }
                    ));
                    json!({"result":"record_store_failed","operation":"BlobRead","failure_kind":"PermissionDenied","silent_success":false})
                }
                other => panic!("unexpected restore denial result: {other:?}"),
            };
            write_evidence(
                &format!(
                    "{}_permission_restore_{}",
                    format.label(),
                    operation_key(operation)
                ),
                "Pass",
                "restore-path denial is typed and never becomes silent success or empty state",
                &matrix_environment(
                    format,
                    sd,
                    operation_key(operation),
                    StateQualityPolicy::Strict,
                    input_quality,
                ),
                &json!({"input_rfst": input_evidence, "observed_result": observed}),
            );
        }

        // Best-effort real capture: Strict closes at the quality gate
        // before the store, Standard records quality and reaches the
        // injected store denial.
        host.borrow_mut()
            .execute(HostCommand::StartProcessing {
                handle: stateful.handle,
            })
            .unwrap();
        control.reset();
        control.deny(PluginStateStoreOperation::ManifestPublish);
        let mut strict_request = save_request(&c);
        strict_request.stored_at = "permission-degraded-strict".into();
        let strict_error = session.save(&strict_request).unwrap_err();
        assert!(matches!(
            strict_error,
            PluginStateError::QualityRejected { .. }
        ));
        let strict_store_calls = control.state.borrow().calls.len();
        assert_eq!(strict_store_calls, 0);
        control.reset();
        control.deny(PluginStateStoreOperation::ManifestPublish);
        let mut standard_request = save_request(&c);
        standard_request.policy = StateQualityPolicy::Standard;
        standard_request.stored_at = "permission-degraded-standard".into();
        let standard_error = session.save(&standard_request).unwrap_err();
        assert!(matches!(
            standard_error,
            PluginStateError::Store(PluginStateStoreError::PermissionDenied {
                operation: PluginStateStoreOperation::ManifestPublish,
                ..
            })
        ));
        let standard_calls = control.state.borrow().calls.clone();
        assert!(standard_calls.contains(&PluginStateStoreOperation::ManifestPublish));
        write_evidence(
            &format!("{}_permission_policy_best_effort", format.label()),
            "Pass",
            "Strict quality-gates degraded real capture before store; Standard reaches typed denial",
            &matrix_environment(
                format,
                sd,
                "manifest_publish",
                StateQualityPolicy::Standard,
                StateCaptureQuality::BestEffort,
            ),
            &json!({"strict":{"error":"QualityRejected","store_calls":strict_store_calls},"standard":{"error":"PermissionDenied","store_calls":format!("{standard_calls:?}")}}),
        );
        host.borrow_mut()
            .execute(HostCommand::StopProcessing {
                handle: stateful.handle,
            })
            .unwrap();

        control.reset();
        control.state.borrow_mut().blob_indeterminate = Some(true);
        control.deny(PluginStateStoreOperation::BlobRead);
        let mut request = save_request(&c);
        request.policy = StateQualityPolicy::Standard;
        request.stored_at = "permission-indeterminate-blob".into();
        let error = session.save(&request).unwrap_err();
        assert!(matches!(
            error,
            PluginStateError::ReadbackFailed {
                publish_error: PluginStateStoreError::Indeterminate {
                    operation: PluginStateStoreOperation::BlobPublish,
                },
                readback_error: PluginStateStoreError::PermissionDenied {
                    operation: PluginStateStoreOperation::BlobRead,
                    ..
                },
            }
        ));
        write_evidence(
            &format!(
                "{}_permission_indeterminate_blob_readback_denied",
                format.label()
            ),
            "Pass",
            "indeterminate blob publish plus denied blob readback remains unreconciled and fail-closed",
            &matrix_environment(
                format,
                sd,
                "blob_publish+blob_read",
                StateQualityPolicy::Standard,
                input_quality,
            ),
            &json!({"publish_operation":"BlobPublish","readback_operation":"BlobRead","verdict_basis":"ReadbackFailed","head":control.state.borrow().head_name}),
        );

        // Ordering-key allocation enumerates manifests and reads each
        // one before publish, so a denied `ManifestRead` fails closed
        // at allocation while a denied `HeadRead` still reaches the
        // indeterminate-HEAD reconcile.
        for (readback_operation, reconciled) in [
            (PluginStateStoreOperation::HeadRead, true),
            (PluginStateStoreOperation::ManifestRead, false),
        ] {
            control.reset();
            control.state.borrow_mut().head_indeterminate = Some(true);
            control.deny(readback_operation);
            let mut request = save_request(&c);
            request.policy = StateQualityPolicy::Standard;
            request.stored_at = format!(
                "permission-indeterminate-head-{}",
                operation_key(readback_operation)
            );
            let error = session.save(&request).unwrap_err();
            if reconciled {
                assert!(matches!(
                    error,
                    PluginStateError::ReadbackFailed {
                        publish_error: PluginStateStoreError::Indeterminate {
                            operation: PluginStateStoreOperation::HeadUpdate,
                        },
                        readback_error: PluginStateStoreError::PermissionDenied { operation: actual, .. },
                    } if actual == readback_operation
                ));
            } else {
                assert!(matches!(
                    error,
                    PluginStateError::Store(PluginStateStoreError::PermissionDenied {
                        operation: actual, ..
                    }) if actual == readback_operation
                ));
            }
            let (fault_point, observed) = if reconciled {
                (
                    format!("head_update+{}", operation_key(readback_operation)),
                    json!({"publish_operation":"HeadUpdate","readback_operation":format!("{readback_operation:?}"),"verdict_basis":"ReadbackFailed","head":control.state.borrow().head_name}),
                )
            } else {
                (
                    format!(
                        "ordering_key_allocation+{}",
                        operation_key(readback_operation)
                    ),
                    json!({"denied_operation":format!("{readback_operation:?}"),"denied_phase":"ordering_key_allocation","publish_attempted":false,"verdict_basis":"Store","head":control.state.borrow().head_name}),
                )
            };
            write_evidence(
                &format!(
                    "{}_permission_indeterminate_head_{}_denied",
                    format.label(),
                    operation_key(readback_operation)
                ),
                "Pass",
                if reconciled {
                    "indeterminate HEAD update plus denied HEAD readback never becomes success"
                } else {
                    "denied manifest read fails closed during ordering-key allocation before any publish"
                },
                &matrix_environment(
                    format,
                    sd,
                    &fault_point,
                    StateQualityPolicy::Standard,
                    input_quality,
                ),
                &observed,
            );
        }

        let fp = insert_processor(&mut c, strip, 1, plugin_ref(fd), "fault");
        session
            .port_mut()
            .bind(fp, fault.handle, &plugin_ref(fd), 1);
        let initial = session
            .port_mut()
            .capture(fp, CaptureMode::Coordinated)
            .unwrap();
        assert_eq!(parse_rffd(&initial.blob), 0.0);
        let mut capability_environment = environment(format, fd, 5000);
        let object = capability_environment.as_object_mut().unwrap();
        object.insert(
            "store_backend".into(),
            json!("not_applicable_state_contract_probe"),
        );
        object.insert("fault_point".into(), json!("plugin_originated_state_hook"));
        object.insert("policy".into(), json!("not_applicable"));
        object.insert(
            "capture_quality".into(),
            json!(format!("{:?}", initial.achieved)),
        );
        write_evidence(
            &format!(
                "{}_plugin_originated_unarmed_state_capability",
                format.label()
            ),
            "Pass",
            "unarmed test_fault exposes RFFD v1 through the L1 wire",
            &capability_environment,
            &json!({
                "blob_len": initial.blob.len(),
                "blob_sha256": sha256_hex(&initial.blob),
                "permission_fault_mode_present": true,
                "host_error_permission_denied_variant_present": true,
            }),
        );

        arm_fault(&host, fault.handle, 4.0 / 9.0);
        let mutated = wait_rffd_plain(session.port_mut(), fp, 4.0);
        assert_ne!(mutated, initial.blob);
        session
            .port_mut()
            .restore(fp, &initial.blob)
            .expect("unarmed fault restore");
        let restored = wait_rffd_plain(session.port_mut(), fp, 0.0);
        assert_eq!(restored, initial.blob);
        write_evidence(
            &format!(
                "{}_fault_roundtrip_without_permission_trigger",
                format.label()
            ),
            "Pass",
            "non-permission mutation then restore then save remains byte-exact through L1",
            &capability_environment,
            &json!({"initial_sha256":sha256_hex(&initial.blob),"mutated_sha256":sha256_hex(&mutated),"restored_sha256":sha256_hex(&restored),"uses_permission_trigger":false}),
        );

        let malformed_error = session.port_mut().restore(fp, &[0xAA, 0xBB]).unwrap_err();
        assert_eq!(
            malformed_error,
            synvelis_project::PluginStateCaptureError::Failed(
                PluginStateFailureKind::CaptureFailed
            )
        );
        write_evidence(
            &format!("{}_fault_malformed_not_permission", format.label()),
            "Pass",
            "malformed RFFD input remains ordinary CaptureFailed",
            &capability_environment,
            &json!({"restore_error":format!("{malformed_error:?}")}),
        );

        arm_fault(&host, fault.handle, 8.5 / 9.0);
        wait_permission_denied(session.port_mut(), fp);
        let restore_error = session.port_mut().restore(fp, &initial.blob).unwrap_err();
        assert_eq!(
            restore_error,
            synvelis_project::PluginStateCaptureError::Failed(
                PluginStateFailureKind::PermissionDenied
            )
        );
        assert_eq!(
            host.borrow().lifecycle_state(fault.handle),
            Some(LifecycleState::Processing)
        );
        write_evidence(
            &format!("{}_plugin_originated_permission_denial", format.label()),
            "Pass",
            "normalized 8.5/9.0 produces typed plugin-originated PermissionDenied without terminal failure",
            &capability_environment,
            &json!({"trigger_normalized":8.5/9.0,"trigger_plain":8.5,"restore_error":format!("{restore_error:?}"),"lifecycle":format!("{:?}",host.borrow().lifecycle_state(fault.handle))}),
        );

        arm_fault(&host, fault.handle, 0.0);
        let recovered = wait_permission_recovery(session.port_mut(), fp);
        assert_eq!(parse_rffd(&recovered), 0.0);
        assert_eq!(recovered, initial.blob);
        write_evidence(
            &format!(
                "{}_plugin_originated_permission_disarm_recovery",
                format.label()
            ),
            "Pass",
            "disarming restores the unarmed state surface on the same instance",
            &capability_environment,
            &json!({"recovered_sha256":sha256_hex(&recovered),"initial_sha256":sha256_hex(&initial.blob),"rffd_plain":parse_rffd(&recovered),"lifecycle":format!("{:?}",host.borrow().lifecycle_state(fault.handle))}),
        );
    }
}

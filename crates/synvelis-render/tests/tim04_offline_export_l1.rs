//! TIM-04 AC4: full offline export through real out-of-process VST3/CLAP
//! `test_stateful` fixtures. This is an artifact-dependent L1 lane; the
//! tests are ignored outside `mise run test-tim04-offline-export-l1`.

use std::cell::RefCell;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use ruviform_audio::render::TailSpec;
use ruviform_audio::typed::OfflineRenderSupport;
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_audio_plugin_bridge::{
    AttachConfig, OfflineCaptureMode, OfflineCaptureProvenance, OfflineCaptureTokenOutcome,
    OfflineHostMode, OfflineInitialStateSource, OfflinePluginAbi, OfflinePluginArtifact,
    OfflineRenderAttestation, OfflineRenderCaptureEvidence, OfflineRenderCaptureScope,
    OfflineRenderEvidenceRef, OfflineRenderScope,
};
use ruviform_media_core::{
    MediaTime, PlanGeneration, TimeBase, TransportPlan, TransportPlanBuilder,
};
use ruviform_plugin_core::{
    EventKind, LifecycleState, ParamEvent, ParamId, ParamValue, PluginDescriptor,
    ProvenanceAuthority, ProvenanceField, StateCaptureAgreementCapability, StateCaptureMode,
    StateCaptureProvenance,
};
use ruviform_plugin_host::{
    HostCommand, HostReply, OutOfProcessIsolation, OutOfProcessSpec, PluginHandle, PluginHost,
};
use serde_json::{Value, json};
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_player::lowering::{ClipWindow, EngineConfig};
use synvelis_player::{PluginHostProcessors, ProcessorConnectRequest};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, PluginRef, ProcessorBinding, ProcessorId, Project,
    ProjectController, ProjectId, ProjectOp, SourceFrame, SourceId, SourceRange, TimeAnchor,
};
use synvelis_render::export::export_with_host_and_event_programs;
use synvelis_render::job::{ExportJob, ExportOutcome};
use synvelis_render::offline_attestation::{
    RuntimeDigestGeometry, RuntimeDigestNode, RuntimeDigestSource, offline_node_transport_commands,
    runtime_transport_program_digest, sha256_hex,
};
use synvelis_render::snapshot::RenderSnapshot;
use synvelis_render::spec::{ExportRequest, OfflineTransportEventProgram, OutputHooks, TailPolicy};

const EVIDENCE_ENV: &str = "SYNVELIS_TIM04_OFFLINE_EXPORT_L1_EVIDENCE_DIR";
const RATE: u32 = 48_000;
const MAX_BLOCK: u32 = 8_192;
const LOOKAHEAD_BLOCKS: u32 = 64;
const PLUGIN_LATENCY: u32 = MAX_BLOCK * LOOKAHEAD_BLOCKS;
const RANGE_END: u64 = 4_096;
const TAIL: u64 = 4_096;
const OUTPUT_FRAMES: usize = 8_192;
const SOURCE_FRAMES: usize = 532_480;
const _: () = assert!(RANGE_END + TAIL + PLUGIN_LATENCY as u64 == SOURCE_FRAMES as u64);
const EVENTS: [(i64, f64); 3] = [(137, 0.375), (2_048, 0.875), (5_000, 0.5)];

#[derive(Clone, Copy)]
struct ExportSpan {
    range_end: u64,
    tail_frames: u64,
}

const TIM04_SPAN: ExportSpan = ExportSpan {
    range_end: RANGE_END,
    tail_frames: TAIL,
};

struct Scratch(PathBuf);

impl Scratch {
    fn new(case: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "synvelis-tim04-full-export-{}-{case}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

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

    fn abi(self) -> OfflinePluginAbi {
        match self {
            Self::Vst3 => OfflinePluginAbi::Vst3,
            Self::Clap => OfflinePluginAbi::Clap,
        }
    }

    fn adapter_revision(self) -> &'static str {
        match self {
            Self::Vst3 => ruviform_plugin_vst3::host::ADAPTER_REVISION,
            Self::Clap => ruviform_plugin_clap::host::ADAPTER_REVISION,
        }
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap());
        out.push(char::from_digit(u32::from(byte & 0x0f), 16).unwrap());
    }
    out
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

fn descriptor(format: Format) -> PluginDescriptor {
    match format {
        Format::Vst3 => PluginDescriptor {
            id: Box::leak(
                vst3_id(0x8D2F_6B94, 0xA1C5_3E07, 0xF4B8_9D26, 0xC7E3_5A81).into_boxed_str(),
            ),
            name: "test_stateful",
            vendor: "Ruviform Test",
            version: "0.0.0",
            features: &["Fx"],
        },
        Format::Clap => PluginDescriptor {
            id: "org.ruviform-test.clap-test-stateful",
            name: "test_stateful",
            vendor: "Ruviform Test",
            version: "0.0.0",
            features: &["audio-effect", "stereo"],
        },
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

fn registered_host(format: Format) -> (PluginHost, PluginDescriptor) {
    let runner = runner_program();
    stage_runner_fixtures(&runner);
    assert!(resolve_artifact(Format::Vst3).is_file());
    assert!(resolve_artifact(Format::Clap).is_file());
    let d = descriptor(format);
    let mut host = PluginHost::new();
    let mut spec = OutOfProcessSpec::new(d, runner.into_os_string());
    spec.isolation = OutOfProcessIsolation::Dedicated;
    spec.command_timeout = Duration::from_secs(10);
    spec.lookahead_blocks = LOOKAHEAD_BLOCKS;
    host.register_out_of_process(spec).unwrap();
    let scanned = match host.execute(HostCommand::Scan).unwrap() {
        HostReply::Scanned(d) => d,
        other => panic!("unexpected scan reply: {other:?}"),
    };
    assert!(scanned.contains(&d), "scan did not contain {}", d.id);
    (host, d)
}

fn event_plan(frame_base: TimeBase) -> Arc<TransportPlan<EventKind>> {
    let mut builder = TransportPlanBuilder::new(frame_base, PlanGeneration::new(1));
    for (sequence, (frame, value)) in EVENTS.into_iter().enumerate() {
        builder
            .event(
                MediaTime::new(frame, frame_base),
                u64::try_from(sequence).unwrap(),
                EventKind::ParamValue(ParamEvent {
                    param_id: ParamId(0),
                    value: ParamValue::new(value).unwrap(),
                }),
            )
            .unwrap();
    }
    Arc::new(builder.build())
}

fn offline_format() -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(RATE).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::F32,
    }
}

fn full_export_digest(
    processor: ProcessorId,
    source_id: SourceId,
    content_digest: &str,
    frame_base: TimeBase,
    plan: &TransportPlan<EventKind>,
    span: ExportSpan,
) -> String {
    let drive_end = span.range_end + span.tail_frames + u64::from(PLUGIN_LATENCY);
    let geometry = RuntimeDigestGeometry {
        sample_rate: RATE,
        graph_channels: 2,
        output_layout: ChannelLayout::Stereo,
        range_start: 0,
        range_end: span.range_end,
        tail: TailPolicy::Known(span.tail_frames),
        preroll: 0,
        max_block: MAX_BLOCK,
        play_pos: 0,
        job_start: 0,
        job_end: drive_end,
        total_latency: u64::from(PLUGIN_LATENCY),
        wire_format: "F32".into(),
    };
    let commands = offline_node_transport_commands(0, frame_base);
    let node = RuntimeDigestNode {
        processor,
        frame_base,
        commands: &commands,
        plan: Some(plan),
    };
    let sources = [RuntimeDigestSource {
        source_id,
        content_digest: content_digest.into(),
        canonical: offline_format(),
        window: ClipWindow {
            engine_start: 0,
            engine_len: SOURCE_FRAMES as u64,
            source_start: 0,
            source_len: SOURCE_FRAMES as u64,
        },
        decode_range: 0..drive_end,
    }];
    runtime_transport_program_digest(&geometry, &node, &sources)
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
            token: echoed,
            lifecycle: LifecycleState::Activated,
        } if echoed == token
    ));
    let HostReply::State { bytes } = host.execute(HostCommand::SaveState { handle }).unwrap()
    else {
        panic!("expected SaveState byte oracle");
    };
    assert_eq!(bytes, outcome.bytes);
    outcome.bytes
}

fn apply(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .unwrap();
}

fn project_with_clip_and_processor(
    root: &Path,
    d: PluginDescriptor,
) -> (RenderSnapshot, ProcessorId, SourceId, String) {
    let mut controller = ProjectController::new(
        Project::new(ProjectId::new(764), "tim04-full-export-l1"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let wav = root.join("source.wav");
    write_fixture(&wav, 2, RATE, SOURCE_FRAMES).unwrap();
    let media_root = root.join("media");
    let source_id = import_local(
        &mut controller,
        &ImportRequest {
            path: wav,
            staging_root: root.join("staging"),
            media_root: media_root.clone(),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    apply(
        &mut controller,
        ProjectOp::AddTrack {
            name: "full-export".into(),
        },
    );
    let track_id = *controller.live().tracks.keys().next_back().unwrap();
    apply(&mut controller, ProjectOp::AddTrackStrip { track_id });
    apply(&mut controller, ProjectOp::AddLane { track_id });
    let lane_id = controller.live().tracks[&track_id].lane_ids[0];
    let frames = i64::try_from(SOURCE_FRAMES).unwrap();
    apply(
        &mut controller,
        ProjectOp::AddClip {
            lane_id,
            source_id,
            placement: ClipPlacement {
                anchor: TimeAnchor::Absolute(MediaTimeValue::new(0, 1, RATE).unwrap()),
                extent: ClipExtent::Absolute(MediaDuration::new(frames, 1, RATE).unwrap()),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::new(0).unwrap(),
                    SourceFrame::new(frames).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    let strip_id = controller
        .live()
        .routing
        .strip_of_track(track_id)
        .unwrap()
        .id;
    apply(
        &mut controller,
        ProjectOp::InsertProcessor {
            strip_id,
            index: 0,
            name: "test_stateful".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: d.id.into(),
                version: d.version.into(),
                capability_revision: 0,
            }),
            sidechain_input: false,
        },
    );
    let processor = *controller
        .live()
        .routing
        .processors
        .keys()
        .next_back()
        .unwrap();
    let digest = controller.live().sources[&source_id].content_digest.clone();
    (
        RenderSnapshot::freeze(&controller, media_root),
        processor,
        source_id,
        digest,
    )
}

fn export_request(root: &Path) -> ExportRequest {
    ExportRequest {
        engine: EngineConfig {
            sample_rate: RATE,
            channels: 2,
            block_frames: MAX_BLOCK as usize,
        },
        range_start: 0,
        range_end: RANGE_END,
        tail: Some(TailPolicy::Known(TAIL)),
        preroll: 0,
        destination: root.join("export.wav"),
        replace_existing: false,
        wire_format: SampleFormat::F32,
        inserts: vec![],
        max_block: MAX_BLOCK,
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    }
}

fn evidence_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn environment(format: Format, d: PluginDescriptor) -> Value {
    let artifact = resolve_artifact(format);
    let runner = runner_program();
    let staged = runner.parent().expect("runner parent").join(format!(
        "{}{}{}",
        env::consts::DLL_PREFIX,
        format.artifact_file(),
        env::consts::DLL_SUFFIX
    ));
    json!({
        "os": env::consts::OS,
        "arch": env::consts::ARCH,
        "environment_kind": "test-plugin",
        "isolation": "out-of-process/l1",
        "format": format.label(),
        "fixture_artifact_path": artifact.display().to_string(),
        "fixture_artifact_sha256": file_sha256(&artifact),
        "staged_fixture_path": staged.display().to_string(),
        "runner_path": runner.display().to_string(),
        "runner_sha256": file_sha256(&runner),
        "ruviform_resolved_rev": ruviform_revision(),
        "descriptor": {
            "id": d.id,
            "name": d.name,
            "vendor": d.vendor,
            "version": d.version,
            "features": d.features,
        },
        "command_timeout_ms": 10_000,
        "isolation_mode": "Dedicated",
    })
}

fn write_evidence(case: &str, verdict: &str, detail: &str, environment: &Value, observed: &Value) {
    let Some(dir) = env::var_os(EVIDENCE_ENV) else {
        return;
    };
    let dir = PathBuf::from(dir);
    fs::create_dir_all(&dir).unwrap();
    let row = json!({
        "case": case,
        "driver": "tim04_offline_export_l1/full-export",
        "verdict": verdict,
        "detail": detail,
        "observed": observed,
        "environment": environment,
    });
    let _guard = evidence_lock().lock().unwrap();
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("tim04_offline_export_l1.jsonl"))
        .unwrap();
    writeln!(f, "{}", serde_json::to_string(&row).unwrap()).unwrap();
}

fn expected_gain(frame: usize) -> f32 {
    if (137..2_048).contains(&frame) {
        0.75
    } else if (2_048..5_000).contains(&frame) {
        1.75
    } else {
        1.0
    }
}

fn independent_pcm_oracle(planes: &[Vec<f32>]) -> bool {
    planes.len() == 2
        && planes.iter().enumerate().all(|(channel, plane)| {
            plane.len() == OUTPUT_FRAMES
                && plane.iter().enumerate().all(|(frame, actual)| {
                    let expected = fixture_sample_f32(channel, frame) * expected_gain(frame);
                    actual.to_bits() == expected.to_bits()
                })
        })
}

fn record_full_export_outcome(
    format: Format,
    outcome: ExportOutcome,
    measurement: &Rc<RefCell<Option<Value>>>,
    env: &Value,
    destination: &Path,
) {
    match outcome {
        ExportOutcome::Completed { receipt } => {
            let measurement = measurement.borrow().clone().unwrap_or_else(|| {
                json!({
                    "attestation_issued": false
                })
            });
            let observed = json!({
                "fixture_scope": {
                    "sample_rate": RATE,
                    "channels": 2,
                    "block_frames": MAX_BLOCK,
                    "lookahead_blocks": LOOKAHEAD_BLOCKS,
                    "latency_frames": PLUGIN_LATENCY,
                    "range_end": RANGE_END,
                    "tail": TAIL,
                    "events": EVENTS,
                },
                "attestation": measurement,
                "export": {
                    "frames_emitted": receipt.render.frames_emitted,
                    "total_latency": receipt.capability.total_latency,
                    "pcm_checked": receipt.verified.pcm_checked,
                    "reopened": receipt.verified.reopened,
                    "output_sha256": sha256_hex(&fs::read(destination).unwrap()),
                },
                "oracle": {
                    "kind": "independent-fixture-pcm-times-gain-law-v1",
                    "bit_exact": true,
                },
                "non_claims": [
                    "fixture scope only; not a commercial-plugin claim",
                    "48 kHz stereo/8192-frame block/lookahead 64 only",
                    "no automation compiler or UI wiring claim",
                ],
            });
            write_evidence(
                &format!("{}-full-export", format.label()),
                "pass",
                "production scan/load/instantiate/activate/start/attach plus full export PCM matched the independent oracle bit-exactly",
                env,
                &observed,
            );
            assert_eq!(receipt.render.frames_emitted, OUTPUT_FRAMES as u64);
            assert_eq!(receipt.capability.total_latency, u64::from(PLUGIN_LATENCY));
            assert!(receipt.verified.pcm_checked);
        }
        other => {
            let observed = json!({"outcome": format!("{other:?}")});
            write_evidence(
                &format!("{}-full-export", format.label()),
                "fail",
                "full export did not complete",
                env,
                &observed,
            );
            panic!("full export failed for {}: {other:?}", format.label());
        }
    }
}

fn execute_full_export(
    snapshot: &RenderSnapshot,
    request: &ExportRequest,
    programs: &[OfflineTransportEventProgram],
    host: &mut PluginHostProcessors,
) -> ExportOutcome {
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(independent_pcm_oracle)),
        ..OutputHooks::default()
    };
    export_with_host_and_event_programs(snapshot, request, programs, hooks, &ExportJob::new(), host)
}

#[derive(Clone, Copy)]
struct AttestedFixture {
    format: Format,
    descriptor: PluginDescriptor,
    span: ExportSpan,
    // Proof reference for the test-owned fixture, never a product grant.
    proof: Option<(&'static str, &'static str)>,
}

impl AttestedFixture {
    fn tim04(format: Format) -> Self {
        Self {
            format,
            descriptor: descriptor(format),
            span: TIM04_SPAN,
            proof: None,
        }
    }
}

fn fixture_attestation(
    fixture: AttestedFixture,
    cfg: &AttachConfig,
    artifact_sha: &str,
    initial_state: &[u8],
    runtime_digest: &str,
    instance_token: String,
) -> OfflineRenderAttestation {
    let format = fixture.format;
    let scope = OfflineRenderScope {
        plugin_id: fixture.descriptor.id.into(),
        plugin_version: fixture.descriptor.version.into(),
        artifact: OfflinePluginArtifact::BinarySha256(artifact_sha.to_owned()),
        abi: format.abi(),
        host_mode: OfflineHostMode::L1,
        adapter_revision: format.adapter_revision().into(),
        buses: cfg.buses.clone(),
        port_format: cfg.port_format,
        bounds: cfg.bounds,
        process_config: cfg.process_config,
        frame_base: cfg.frame_base,
        policy: cfg.policy,
        budget: cfg.budget,
        live_input: false,
        latency_frames: PLUGIN_LATENCY,
        capture: OfflineRenderCaptureScope {
            capability: StateCaptureAgreementCapability::Declared,
            mode: OfflineCaptureMode::Agreed,
            provenance: OfflineCaptureProvenance::VerifiedAgreement,
            lifecycle_boundary: LifecycleState::Activated,
            initial_state_source: OfflineInitialStateSource::CoordinatedCapture,
        },
        initial_state_sha256: sha256_hex(initial_state),
        transport_program_sha256: runtime_digest.to_owned(),
        tail: TailSpec::Known(fixture.span.tail_frames),
    };
    let (artifact, oracle) = fixture.proof.map_or_else(
        || {
            (
                format!(
                    "evidence/sv764/tim04-offline-export-l1.jsonl#{}-full-export",
                    format.label()
                ),
                "sv764-stateful-full-export-pcm-v1",
            )
        },
        |(artifact, oracle)| (artifact.to_owned(), oracle),
    );
    let evidence = OfflineRenderEvidenceRef {
        artifact,
        oracle: oracle.into(),
        capture: OfflineRenderCaptureEvidence {
            token_outcome: OfflineCaptureTokenOutcome::ExactEchoConsumed,
            save_state_oracle_byte_identical: Some(true),
        },
    };
    OfflineRenderAttestation::verified(scope, evidence)
        .unwrap()
        .bind_instance(instance_token)
}

fn measure_full_export(format: Format) {
    let root = Scratch::new(format.label());
    let d = descriptor(format);
    let artifact = resolve_artifact(format);
    let artifact_sha256 = file_sha256(&artifact);
    let (snapshot, processor, source_id, source_digest) =
        project_with_clip_and_processor(&root.0, d);
    let frame_base = TimeBase::sample_rate(RATE).unwrap();
    let plan = event_plan(frame_base);
    let (host, _) = registered_host(format);
    let measurement = Rc::new(RefCell::new(None::<Value>));
    let measurement_slot = Rc::clone(&measurement);
    let digest_plan = Arc::clone(&plan);
    let digest_source = source_digest.clone();
    let artifact_for_scope = artifact_sha256.clone();
    let host = PluginHostProcessors::new(host).with_offline_attestation_source(
        move |host, handle, request: &ProcessorConnectRequest, cfg: &AttachConfig| {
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
            let runtime_digest = full_export_digest(
                request.processor.id,
                source_id,
                &digest_source,
                cfg.frame_base,
                digest_plan.as_ref(),
                TIM04_SPAN,
            );
            let attestation = fixture_attestation(
                AttestedFixture::tim04(format),
                cfg,
                &artifact_for_scope,
                &initial_state,
                &runtime_digest,
                instance.token,
            );
            *measurement_slot.borrow_mut() = Some(json!({
                "attestation_issued": true,
                "runtime_transport_program_sha256": runtime_digest,
                "initial_state_sha256": attestation.scope().initial_state_sha256,
                "capture_provenance": attestation.scope().capture.provenance.as_str(),
                "capture_token_outcome": attestation.evidence().unwrap().capture.token_outcome.as_str(),
                "instance_bound": attestation.instance_identity().is_some(),
            }));
            Some(attestation)
        },
    );
    let mut host = host;
    let request = export_request(&root.0);
    let programs = [OfflineTransportEventProgram { processor, plan }];
    let outcome = execute_full_export(&snapshot, &request, &programs, &mut host);
    let env = environment(format, d);
    record_full_export_outcome(format, outcome, &measurement, &env, &request.destination);
}

#[test]
#[ignore = "artifact-dependent L1 lane: run `mise run test-tim04-offline-export-l1`"]
fn vst3_stateful_full_export_matches_independent_pcm_oracle() {
    measure_full_export(Format::Vst3);
}

#[test]
#[ignore = "artifact-dependent L1 lane: run `mise run test-tim04-offline-export-l1`"]
fn clap_stateful_full_export_matches_independent_pcm_oracle() {
    measure_full_export(Format::Clap);
}

#[cfg(target_os = "linux")]
#[path = "tim04_offline_export_l1/tail_gate.rs"]
mod tail_gate;

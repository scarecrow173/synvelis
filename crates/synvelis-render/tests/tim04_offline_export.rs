//! TIM-04 decode budget: headless processor instances, not a plugin ABI lane.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ruviform_audio::render::TailSpec;
use ruviform_audio::typed::{GraphProcessor, NodeIo, OfflineRenderSupport};
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_audio_plugin_bridge::{
    OfflineCaptureMode, OfflineCaptureProvenance, OfflineCaptureTokenOutcome, OfflineHostMode,
    OfflineInitialStateSource, OfflinePluginAbi, OfflinePluginArtifact, OfflineRenderAttestation,
    OfflineRenderCaptureEvidence, OfflineRenderCaptureScope, OfflineRenderEvidenceRef,
    OfflineRenderScope,
};
use ruviform_media_core::{
    DeliveryPolicy, MediaTime, PlanGeneration, ScheduleBudget, TimeBase, TransportCommand,
    TransportPlan, TransportPlanBuilder, TransportStatus,
};
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventKind,
    EventList, LifecycleState, ParamEvent, ParamFlags, ParamId, ParamInfo, ParamValue, Plugin,
    PluginDescriptor, PluginFactory, PluginProcessor, PrepareError, ProcessConfig, ProcessContext,
    ProcessResult, StateCaptureAgreementCapability, TransportInfo, erase_sendable,
};
use ruviform_plugin_host::{EndpointBounds, PluginHandle};
use ruviform_rt::RtContext;
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::host::AttestedProcessorConnection;
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_player::lowering::{ClipWindow, EngineConfig};
use synvelis_player::{
    PluginHostProcessors, ProcessorConnectError, ProcessorConnectRequest, ProcessorConnection,
    ProcessorHost, StaticProcessorHost,
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, MediaDuration,
    MediaTimeValue, PlaybackMapping, PluginRef, ProcessorBinding, ProcessorId, Project,
    ProjectController, ProjectId, ProjectOp, SourceFrame, SourceId, SourceRange, TimeAnchor,
};
use synvelis_render::export::export_with_host_and_event_programs;
use synvelis_render::job::{ExportJob, ExportOutcome, ExportStage};
use synvelis_render::offline_attestation::{
    RuntimeDigestGeometry, RuntimeDigestNode, RuntimeDigestSource, offline_node_transport_commands,
    runtime_transport_program_digest, sha256_hex,
};
use synvelis_render::snapshot::RenderSnapshot;
use synvelis_render::spec::{
    ExportRequest, Insert, OfflineTransportEventProgram, OutputHooks, TailPolicy,
};
use synvelis_render::{ExportError, PreflightError, export_with_host};

const RATE: u32 = 48_000;
const RANGE_END: u64 = 4096;
const TAIL: u64 = 4096;
const OUTPUT_FRAMES: usize = 8192;
const MAX_BLOCK: usize = 8192;
const FIXTURE_LATENCY: u32 = 524_288;
const SHORT_LATENCY: u32 = 2048;
const INSERT_LATENCY: u32 = 23;
const SOURCE_FRAMES: usize = OUTPUT_FRAMES + FIXTURE_LATENCY as usize;

struct Scratch(PathBuf);

impl Scratch {
    fn new(case: &str) -> Self {
        let root = synvelis_test_support::test_tmp_dir()
            .join(format!("synvelis-tim04-{}-{case}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn apply(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .unwrap();
}

fn add_branch_with_binding(
    controller: &mut ProjectController,
    source_id: SourceId,
    binding: ProcessorBinding,
) -> ProcessorId {
    apply(
        controller,
        ProjectOp::AddTrack {
            name: "branch".into(),
        },
    );
    let track_id = *controller.live().tracks.keys().next_back().unwrap();
    apply(controller, ProjectOp::AddTrackStrip { track_id });
    apply(controller, ProjectOp::AddLane { track_id });
    let lane_id = controller.live().tracks[&track_id].lane_ids[0];
    let frames = i64::try_from(SOURCE_FRAMES).unwrap();
    apply(
        controller,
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
        controller,
        ProjectOp::InsertProcessor {
            strip_id,
            index: 0,
            name: "lookahead".into(),
            binding,
            sidechain_input: false,
        },
    );
    *controller
        .live()
        .routing
        .processors
        .keys()
        .next_back()
        .unwrap()
}

fn add_branch(controller: &mut ProjectController, source_id: SourceId) -> ProcessorId {
    add_branch_with_binding(
        controller,
        source_id,
        ProcessorBinding::Unresolved {
            descriptor: "test.lookahead".into(),
        },
    )
}

fn setup(
    root: &Path,
    processors: Vec<Box<dyn GraphProcessor>>,
) -> (RenderSnapshot, StaticProcessorHost) {
    let mut controller = ProjectController::new(
        Project::new(ProjectId::new(764), "tim04-offline-export"),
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
    let mut host = StaticProcessorHost::new();
    for processor in processors {
        host.insert(add_branch(&mut controller, source_id), processor);
    }
    (RenderSnapshot::freeze(&controller, media_root), host)
}

fn request(root: &Path, inserts: Vec<Insert>) -> ExportRequest {
    ExportRequest {
        engine: EngineConfig {
            sample_rate: RATE,
            channels: 2,
            block_frames: MAX_BLOCK,
        },
        range_start: 0,
        range_end: RANGE_END,
        tail: Some(TailPolicy::Known(TAIL)),
        preroll: 0,
        destination: root.join("export.wav"),
        replace_existing: false,
        wire_format: SampleFormat::F32,
        inserts,
        max_block: u32::try_from(MAX_BLOCK).unwrap(),
        clip_support: OfflineRenderSupport::Verified,
        plugin_state: None,
    }
}

const EVENT_DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim04-event-recorder",
    name: "TIM-04 Event Recorder",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};
const EVENT_BUSES: [BusDescriptor; 2] = [
    BusDescriptor {
        direction: BusDirection::Input,
        layout: ruviform_audio_core::ChannelLayout::Stereo,
        name: "Main In",
        role: BusRole::Main,
        enabled: true,
    },
    BusDescriptor {
        direction: BusDirection::Output,
        layout: ruviform_audio_core::ChannelLayout::Stereo,
        name: "Main Out",
        role: BusRole::Main,
        enabled: true,
    },
];
const EVENT_PARAMS: [ParamInfo; 1] = [ParamInfo {
    id: ParamId(7),
    name: "Gain",
    unit: "",
    min_value: 0.0,
    max_value: 1.0,
    default_value: 1.0,
    flags: ParamFlags::AUTOMATABLE,
}];

#[derive(Debug, Clone, PartialEq)]
struct Delivered {
    abs_frame: u64,
    param_id: u32,
    value: f64,
}

#[derive(Default)]
struct EventProbe {
    delivered: Vec<Delivered>,
    first_transport: Option<(u64, TransportStatus)>,
}

struct EventRecorder {
    probe: Arc<Mutex<EventProbe>>,
    // Some is the explicit gain-processing/PCM oracle fixture. None
    // preserves the original observation-only processor.
    gain: Option<f32>,
}

impl PluginProcessor for EventRecorder {
    fn prepare(
        &mut self,
        _config: &ProcessConfig,
        _context: &mut ProcessContext,
    ) -> Result<(), PrepareError> {
        Ok(())
    }

    fn process<I, O>(
        &mut self,
        inputs: &[I],
        outputs: &mut [O],
        events: EventList<'_>,
        transport: Option<TransportInfo>,
        _context: &mut ProcessContext,
    ) -> ProcessResult
    where
        I: BufferView,
        O: BufferViewMut,
    {
        let position = transport.map_or(0, |info| info.position().value());
        let mut probe = self.probe.lock().unwrap();
        if probe.first_transport.is_none()
            && let Some(info) = transport
        {
            probe.first_transport = Some((u64::try_from(position).unwrap(), info.status()));
        }
        for event in events.iter() {
            if let EventKind::ParamValue(param) = event.kind() {
                probe.delivered.push(Delivered {
                    abs_frame: u64::try_from(position + i64::from(event.frame_offset())).unwrap(),
                    param_id: param.param_id.0,
                    value: param.value.get(),
                });
            }
        }
        drop(probe);
        if let Some(initial) = self.gain {
            let src = &inputs[0];
            let dst = &mut outputs[0];
            for ch in 0..src.channels() {
                let mut gain = initial;
                let mut changes = events
                    .iter()
                    .filter_map(|event| match event.kind() {
                        EventKind::ParamValue(param) if param.param_id == EVENT_PARAMS[0].id => {
                            // The product retains f64 up to this fixture's PCM multiplication.
                            #[allow(clippy::cast_possible_truncation)]
                            let value = param.value.get() as f32;
                            Some((event.frame_offset() as usize, value))
                        }
                        _ => None,
                    })
                    .peekable();
                for (index, (input, output)) in src
                    .channel(ch)
                    .unwrap()
                    .iter()
                    .zip(dst.channel_mut(ch).unwrap())
                    .enumerate()
                {
                    while changes.peek().is_some_and(|&(offset, _)| offset == index) {
                        gain = changes.next().unwrap().1;
                    }
                    *output = input * gain;
                }
                self.gain = Some(gain);
            }
        }
        ProcessResult::CONTINUE
    }
}

impl Plugin for EventRecorder {
    fn descriptor(&self) -> PluginDescriptor {
        EVENT_DESCRIPTOR
    }

    fn params(&self) -> &[ParamInfo] {
        &EVENT_PARAMS
    }

    fn buses(&self) -> Option<&[BusDescriptor]> {
        Some(&EVENT_BUSES)
    }
}

struct EventRecorderFactory {
    probe: Arc<Mutex<EventProbe>>,
    gain: Option<f32>,
}

impl PluginFactory for EventRecorderFactory {
    fn descriptor(&self) -> PluginDescriptor {
        EVENT_DESCRIPTOR
    }

    fn create(&self) -> Box<dyn ErasedPlugin> {
        ruviform_plugin_core::erase(EventRecorder {
            probe: Arc::clone(&self.probe),
            gain: self.gain,
        })
    }

    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        Some(erase_sendable(EventRecorder {
            probe: Arc::clone(&self.probe),
            gain: self.gain,
        }))
    }
}

struct VerifiedNode(Box<dyn GraphProcessor>);

impl GraphProcessor for VerifiedNode {
    fn latency(&self) -> u32 {
        self.0.latency()
    }

    fn process(&mut self, io: &mut NodeIo<'_>, ctx: &RtContext) {
        self.0.process(io, ctx);
    }

    fn offline_support(&self) -> OfflineRenderSupport {
        OfflineRenderSupport::Verified
    }
}

fn event_audio_format() -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(RATE).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::F32,
    }
}

fn headless_runtime_digest(
    processor: ProcessorId,
    range_start: u64,
    include_plan: bool,
    source_id: SourceId,
    content_digest: &str,
    frame_base: TimeBase,
) -> String {
    let drive_end = RANGE_END + TAIL;
    let geometry = RuntimeDigestGeometry {
        sample_rate: RATE,
        graph_channels: 2,
        output_layout: ChannelLayout::Stereo,
        range_start,
        range_end: RANGE_END,
        tail: TailPolicy::Known(TAIL),
        preroll: 0,
        max_block: u32::try_from(MAX_BLOCK).unwrap(),
        play_pos: range_start,
        job_start: 0,
        job_end: drive_end - range_start,
        total_latency: 0,
        wire_format: "F32".into(),
    };
    let commands = offline_node_transport_commands(range_start, frame_base);
    let plan = include_plan.then(|| event_plan(frame_base));
    let node = RuntimeDigestNode {
        processor,
        frame_base,
        commands: &commands,
        plan: plan.as_ref().map(AsRef::as_ref),
    };
    let sources = [RuntimeDigestSource {
        source_id,
        content_digest: content_digest.into(),
        canonical: event_audio_format(),
        window: ClipWindow {
            engine_start: 0,
            engine_len: SOURCE_FRAMES as u64,
            source_start: 0,
            source_len: SOURCE_FRAMES as u64,
        },
        decode_range: range_start..drive_end,
    }];
    runtime_transport_program_digest(&geometry, &node, &sources)
}

fn headless_attestation(
    request: &ProcessorConnectRequest,
    range_start: u64,
    include_plan: bool,
    source_id: SourceId,
    content_digest: &str,
    wrong_plugin_scope: bool,
    authored: Option<(String, TailSpec)>,
) -> OfflineRenderAttestation {
    let process_config =
        ProcessConfig::new(request.port_format.sample_rate, 1, request.max_frames).unwrap();
    let frame_base = TimeBase::sample_rate(RATE).unwrap();
    let (transport_digest, tail) = authored.unwrap_or_else(|| {
        (
            headless_runtime_digest(
                request.processor.id,
                range_start,
                include_plan,
                source_id,
                content_digest,
                frame_base,
            ),
            TailSpec::Known(TAIL),
        )
    });
    let scope = OfflineRenderScope {
        plugin_id: EVENT_DESCRIPTOR.id.into(),
        plugin_version: if wrong_plugin_scope {
            "9.9.9-wrong".into()
        } else {
            EVENT_DESCRIPTOR.version.into()
        },
        artifact: OfflinePluginArtifact::FixtureVersion("headless-ac3-double".into()),
        abi: OfflinePluginAbi::Vst3,
        host_mode: OfflineHostMode::L1,
        adapter_revision: "headless-ac3-double".into(),
        buses: EVENT_BUSES.to_vec(),
        port_format: request.port_format,
        bounds: EndpointBounds {
            max_frames: request.max_frames,
            channels: request.port_format.layout.channels(),
        },
        process_config,
        frame_base,
        policy: DeliveryPolicy::Exact,
        budget: ScheduleBudget::default(),
        live_input: false,
        latency_frames: 0,
        capture: OfflineRenderCaptureScope {
            capability: StateCaptureAgreementCapability::Declared,
            mode: OfflineCaptureMode::Agreed,
            provenance: OfflineCaptureProvenance::VerifiedAgreement,
            lifecycle_boundary: LifecycleState::Activated,
            initial_state_source: OfflineInitialStateSource::CoordinatedCapture,
        },
        initial_state_sha256: sha256_hex(&[]),
        transport_program_sha256: transport_digest,
        tail,
    };
    let evidence = OfflineRenderEvidenceRef {
        artifact: "headless-ac3-double://transport-digest".into(),
        oracle: "headless-ac3-double-oracle".into(),
        capture: OfflineRenderCaptureEvidence {
            token_outcome: OfflineCaptureTokenOutcome::ExactEchoConsumed,
            save_state_oracle_byte_identical: Some(true),
        },
    };
    OfflineRenderAttestation::verified(scope, evidence)
        .unwrap()
        .bind_instance("headless-ac3-double")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EventAttestationMode {
    Valid,
    Missing,
    WrongPluginScope,
}

struct EventProgramHost {
    inner: PluginHostProcessors,
    poison_seek_play: bool,
    source_id: SourceId,
    content_digest: String,
    digest_range_start: u64,
    digest_include_plan: bool,
    authored_digest: Option<(String, TailSpec)>,
    snapshot_available: bool,
    attestation_mode: EventAttestationMode,
}

impl EventProgramHost {
    fn new(
        probe: Arc<Mutex<EventProbe>>,
        poison_seek_play: bool,
        source_id: SourceId,
        content_digest: String,
        gain: Option<f32>,
    ) -> Self {
        Self {
            inner: PluginHostProcessors::product([
                Box::new(EventRecorderFactory { probe, gain }) as Box<dyn PluginFactory>
            ]),
            poison_seek_play,
            source_id,
            content_digest,
            digest_range_start: 0,
            digest_include_plan: true,
            authored_digest: None,
            snapshot_available: true,
            attestation_mode: EventAttestationMode::Valid,
        }
    }

    fn control_capacity(&mut self, request: ProcessorConnectRequest) -> usize {
        let mut probe = self.inner.connect(request).expect("probe connect");
        let Some(control) = probe.control.as_mut() else {
            panic!("plugin probe has no control");
        };
        let mut count = 0;
        while control.request(TransportCommand::Play, 0).is_ok() {
            count += 1;
            assert!(count < 1024, "unbounded plugin control queue");
        }
        count
    }
}

impl ProcessorHost for EventProgramHost {
    fn parameter_snapshot_endpoint(
        &self,
        handle: PluginHandle,
    ) -> Option<synvelis_player::host::PluginParameterSnapshotEndpoint> {
        if !self.snapshot_available {
            return None;
        }
        self.inner.parameter_snapshot_endpoint(handle)
    }

    fn connect(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        self.connect_with_offline_attestation(request)
            .map(|attested| attested.connection)
    }

    fn connect_with_offline_attestation(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<AttestedProcessorConnection, ProcessorConnectError> {
        let poison_capacity = self
            .poison_seek_play
            .then(|| self.control_capacity(request.clone()));
        let scope_request = request.clone();
        let connection = self.inner.connect(request)?;
        let ProcessorConnection {
            processor,
            lease,
            mut control,
            state_handle,
        } = connection;
        if let Some(capacity) = poison_capacity {
            let control = control.as_mut().expect("event plugin control");
            for _ in 0..capacity.saturating_sub(2) {
                control
                    .request(TransportCommand::Play, 0)
                    .expect("seek/play poison prefill must fit");
            }
        }
        let offline_attestation =
            (self.attestation_mode != EventAttestationMode::Missing).then(|| {
                headless_attestation(
                    &scope_request,
                    self.digest_range_start,
                    self.digest_include_plan,
                    self.source_id,
                    &self.content_digest,
                    self.attestation_mode == EventAttestationMode::WrongPluginScope,
                    self.authored_digest.clone(),
                )
            });
        Ok(AttestedProcessorConnection {
            connection: ProcessorConnection {
                processor: Box::new(VerifiedNode(processor)),
                lease,
                control,
                state_handle,
            },
            offline_attestation,
        })
    }
}

fn event_frame_base() -> TimeBase {
    TimeBase::sample_rate(RATE).unwrap()
}

fn event_plan(frame_base: TimeBase) -> Arc<TransportPlan<EventKind>> {
    let mut builder = TransportPlanBuilder::new(frame_base, PlanGeneration::new(1));
    for (sequence, (frame, value)) in [(137, 0.375), (2048, 0.875), (5000, 0.5)]
        .into_iter()
        .enumerate()
    {
        builder
            .event(
                MediaTime::new(frame, frame_base),
                u64::try_from(sequence + 1).unwrap(),
                EventKind::ParamValue(ParamEvent {
                    param_id: ParamId(7),
                    value: ParamValue::new(value).unwrap(),
                }),
            )
            .unwrap();
    }
    Arc::new(builder.build())
}

fn setup_event_program(
    root: &Path,
    poison_seek_play: bool,
) -> (
    RenderSnapshot,
    ProcessorId,
    Arc<Mutex<EventProbe>>,
    EventProgramHost,
) {
    let mut controller = ProjectController::new(
        Project::new(ProjectId::new(764), "tim04-event-program"),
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
    let processor = add_branch_with_binding(
        &mut controller,
        source_id,
        ProcessorBinding::Resolved(PluginRef {
            descriptor: EVENT_DESCRIPTOR.id.into(),
            version: EVENT_DESCRIPTOR.version.into(),
            capability_revision: 1,
        }),
    );
    let content_digest = controller.live().sources[&source_id].content_digest.clone();
    let probe = Arc::new(Mutex::new(EventProbe::default()));
    let host = EventProgramHost::new(
        Arc::clone(&probe),
        poison_seek_play,
        source_id,
        content_digest,
        None,
    );
    (
        RenderSnapshot::freeze(&controller, media_root),
        processor,
        probe,
        host,
    )
}

// A delayed signal modulated by the current input: the last emitted sample
// depends on source PCM at the end of the latency-extended decode window.
struct Lookahead {
    latency: u32,
    delay: [Vec<f32>; 2],
    cursor: [usize; 2],
}

impl Lookahead {
    fn new(latency: u32) -> Self {
        Self {
            latency,
            delay: std::array::from_fn(|_| vec![0.0; latency as usize]),
            cursor: [0; 2],
        }
    }
}

impl GraphProcessor for Lookahead {
    fn latency(&self) -> u32 {
        self.latency
    }

    fn offline_support(&self) -> OfflineRenderSupport {
        OfflineRenderSupport::Verified
    }

    fn process(&mut self, io: &mut NodeIo<'_>, _: &RtContext) {
        let input = io.input(0).unwrap();
        let mut output = io.output(0).unwrap();
        for (channel, (line, cursor)) in self.delay.iter_mut().zip(&mut self.cursor).enumerate() {
            let src = input.channel(channel).unwrap();
            let dst = output.channel_mut(channel).unwrap();
            for (&now, out) in src.iter().zip(dst) {
                let delayed = std::mem::replace(&mut line[*cursor], now);
                *cursor = (*cursor + 1) % line.len();
                *out = delayed * if now > 0.0 { 0.125 } else { 0.25 };
            }
        }
    }
}

fn verify_export(case: &str, branch_latencies: Vec<u32>, insert_latency: u32) {
    let root = Scratch::new(case);
    let (snapshot, mut host) = setup(
        &root.0,
        branch_latencies
            .iter()
            .map(|&latency| -> Box<dyn GraphProcessor> { Box::new(Lookahead::new(latency)) })
            .collect(),
    );
    let inserts = if insert_latency == 0 {
        vec![]
    } else {
        vec![Insert::OnePole {
            a: 0.0,
            latency: insert_latency,
        }]
    };
    let request = request(&root.0, inserts);
    let longest = branch_latencies.iter().copied().max().unwrap();
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(move |planes| {
            planes.len() == 2
                && planes.iter().enumerate().all(|(channel, plane)| {
                    plane.len() == OUTPUT_FRAMES
                        && plane.iter().enumerate().all(|(frame, actual)| {
                            let dry = fixture_sample_f32(channel, frame);
                            let expected: f32 = branch_latencies
                                .iter()
                                .map(|&latency| {
                                    if fixture_sample_f32(channel, frame + latency as usize) > 0.0 {
                                        dry / 8.0
                                    } else {
                                        dry / 4.0
                                    }
                                })
                                .sum();
                            actual.to_bits() == expected.to_bits()
                        })
                })
        })),
        ..OutputHooks::default()
    };
    let outcome = export_with_host(&snapshot, &request, hooks, &ExportJob::new(), &mut host);
    let ExportOutcome::Completed { receipt } = outcome else {
        panic!("expected completed export with PCM oracle, got {outcome:?}");
    };
    assert_eq!(
        receipt.capability.total_latency,
        u64::from(longest + insert_latency)
    );
    assert_eq!(receipt.render.frames_emitted, OUTPUT_FRAMES as u64);
    assert_eq!(receipt.render.range_start, 0);
    assert_eq!(receipt.render.range_end_with_tail, OUTPUT_FRAMES as u64);
    assert_eq!(receipt.verified.frames, OUTPUT_FRAMES as u64);
    assert_eq!(receipt.verified.channels, 2);
    assert_eq!(receipt.verified.sample_rate, RATE);
    assert!(receipt.verified.reopened);
    assert!(receipt.verified.pcm_checked);
    assert_eq!(receipt.render.path, request.destination);
    assert!(request.destination.is_file());
}

#[test]
fn fixture_latency_decodes_lookahead_through_the_last_emitted_frame() {
    verify_export("fixture", vec![FIXTURE_LATENCY], 0);
}

#[test]
fn parallel_branches_use_longest_path_plus_serial_insert() {
    verify_export(
        "parallel",
        vec![FIXTURE_LATENCY, SHORT_LATENCY],
        INSERT_LATENCY,
    );
}

struct ChangingLatency(Cell<u32>);

impl GraphProcessor for ChangingLatency {
    fn latency(&self) -> u32 {
        self.0.replace(2)
    }

    fn offline_support(&self) -> OfflineRenderSupport {
        OfflineRenderSupport::Verified
    }

    fn process(&mut self, _: &mut NodeIo<'_>, _: &RtContext) {
        panic!("a mismatched latency must not reach process");
    }
}

#[test]
fn compiled_latency_above_decode_budget_refuses_publish() {
    let root = Scratch::new("mismatch");
    let (snapshot, mut host) = setup(&root.0, vec![Box::new(ChangingLatency(Cell::new(1)))]);
    let request = request(&root.0, vec![]);
    let outcome = export_with_host(
        &snapshot,
        &request,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Failed {
        stage: ExportStage::Compile,
        error: ExportError::Graph { detail },
    } = outcome
    else {
        panic!("expected graph latency failure at compile, got {outcome:?}");
    };
    assert!(detail.contains("compiled graph latency 2 differs from decode budget latency 1"));
    assert!(!request.destination.exists());
}

#[test]
fn offline_event_program_installs_and_delivers_fixture_positions() {
    let root = Scratch::new("event-positive");
    let (snapshot, processor, probe, mut host) = setup_event_program(&root.0, false);
    let mut request = request(&root.0, vec![]);
    request.range_start = 64;
    host.digest_range_start = 64;
    let programs = [OfflineTransportEventProgram {
        processor,
        plan: event_plan(event_frame_base()),
    }];

    let outcome = export_with_host_and_event_programs(
        &snapshot,
        &request,
        &programs,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Completed { receipt } = outcome else {
        panic!("expected completed event-program export, got {outcome:?}");
    };
    assert_eq!(receipt.render.frames_emitted, (OUTPUT_FRAMES - 64) as u64);
    assert!(request.destination.is_file());
    let probe = probe.lock().unwrap();
    assert_eq!(probe.first_transport, Some((64, TransportStatus::Playing)));
    assert_eq!(
        probe.delivered.as_slice(),
        &[
            Delivered {
                abs_frame: 137,
                param_id: 7,
                value: 0.375,
            },
            Delivered {
                abs_frame: 2048,
                param_id: 7,
                value: 0.875,
            },
            Delivered {
                abs_frame: 5000,
                param_id: 7,
                value: 0.5,
            },
        ]
    );
}

#[test]
fn empty_event_program_input_preserves_existing_export_behavior() {
    let root = Scratch::new("event-empty");
    let (snapshot, _, probe, mut host) = setup_event_program(&root.0, false);
    host.digest_include_plan = false;
    let request = request(&root.0, vec![]);

    let outcome = export_with_host_and_event_programs(
        &snapshot,
        &request,
        &[],
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    assert!(
        matches!(outcome, ExportOutcome::Completed { .. }),
        "empty program input changed export behavior: {outcome:?}"
    );
    assert_eq!(probe.lock().unwrap().delivered.as_slice(), &[]);
    assert!(request.destination.is_file());
}

#[test]
fn event_program_frame_base_mismatch_is_invalid_before_render() {
    let root = Scratch::new("event-invalid");
    let (snapshot, processor, probe, mut host) = setup_event_program(&root.0, false);
    let request = request(&root.0, vec![]);
    let wrong_base = TimeBase::sample_rate(96_000).unwrap();
    let programs = [OfflineTransportEventProgram {
        processor,
        plan: event_plan(wrong_base),
    }];

    let outcome = export_with_host_and_event_programs(
        &snapshot,
        &request,
        &programs,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Failed {
        stage: ExportStage::Preflight,
        error:
            ExportError::Preflight(PreflightError::InvalidTransportProgram {
                processor: Some(offending),
                detail,
            }),
    } = outcome
    else {
        panic!("expected invalid transport program refusal, got {outcome:?}");
    };
    assert_eq!(offending, processor);
    assert!(detail.contains("does not match control frame base"));
    assert_eq!(probe.lock().unwrap().delivered.as_slice(), &[]);
    assert!(!request.destination.exists());
}

#[test]
fn event_program_without_control_seam_fails_install_closed() {
    let root = Scratch::new("event-no-control");
    let (snapshot, mut host) = setup(&root.0, vec![Box::new(Lookahead::new(0))]);
    let processor = *snapshot.project.routing.processors.keys().next().unwrap();
    let request = request(&root.0, vec![]);
    let programs = [OfflineTransportEventProgram {
        processor,
        plan: event_plan(event_frame_base()),
    }];

    let outcome = export_with_host_and_event_programs(
        &snapshot,
        &request,
        &programs,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Failed {
        stage: ExportStage::Preflight,
        error:
            ExportError::Preflight(PreflightError::TransportProgramInstall {
                processor: offending,
                detail,
            }),
    } = outcome
    else {
        panic!("expected transport install refusal, got {outcome:?}");
    };
    assert_eq!(offending, processor);
    assert!(detail.contains("no plugin control seam"));
    assert!(!request.destination.exists());
}

#[test]
fn event_program_seek_play_inconsistency_fails_before_render() {
    let root = Scratch::new("event-seek-play");
    let (snapshot, processor, probe, mut host) = setup_event_program(&root.0, true);
    let mut request = request(&root.0, vec![]);
    request.range_start = 1;
    let programs = [OfflineTransportEventProgram {
        processor,
        plan: event_plan(event_frame_base()),
    }];

    let outcome = export_with_host_and_event_programs(
        &snapshot,
        &request,
        &programs,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Failed {
        stage: ExportStage::Preflight,
        error:
            ExportError::Preflight(PreflightError::TransportProgramSeekPlay {
                processor: offending,
                detail,
            }),
    } = outcome
    else {
        panic!("expected seek/play staging refusal, got {outcome:?}");
    };
    assert_eq!(offending, processor);
    assert!(detail.contains("play request rejected"));
    assert_eq!(probe.lock().unwrap().delivered.as_slice(), &[]);
    assert!(!request.destination.exists());
}

#[test]
fn runtime_transport_digest_mismatch_fails_before_render_and_publish() {
    let root = Scratch::new("event-digest-mismatch");
    let (snapshot, processor, probe, mut host) = setup_event_program(&root.0, false);
    let mut request = request(&root.0, vec![]);
    request.range_start = 64;
    let programs = [OfflineTransportEventProgram {
        processor,
        plan: event_plan(event_frame_base()),
    }];

    let outcome = export_with_host_and_event_programs(
        &snapshot,
        &request,
        &programs,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Failed {
        stage: ExportStage::Preflight,
        error:
            ExportError::Preflight(PreflightError::OfflineTransportDigestMismatch {
                processor: offending,
                expected,
                actual,
            }),
    } = outcome
    else {
        panic!("expected runtime digest mismatch refusal, got {outcome:?}");
    };
    assert_eq!(offending, processor);
    assert_ne!(expected, actual);
    assert_eq!(probe.lock().unwrap().delivered.as_slice(), &[]);
    assert!(!request.destination.exists());
}

#[test]
fn missing_required_attestation_fails_closed_before_render() {
    let root = Scratch::new("event-attestation-missing");
    let (snapshot, processor, probe, mut host) = setup_event_program(&root.0, false);
    host.attestation_mode = EventAttestationMode::Missing;
    let request = request(&root.0, vec![]);
    let programs = [OfflineTransportEventProgram {
        processor,
        plan: event_plan(event_frame_base()),
    }];

    let outcome = export_with_host_and_event_programs(
        &snapshot,
        &request,
        &programs,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Failed {
        stage: ExportStage::Preflight,
        error:
            ExportError::Preflight(PreflightError::OfflineAttestationMissing {
                processor: offending,
                detail,
            }),
    } = outcome
    else {
        panic!("expected missing attestation refusal, got {outcome:?}");
    };
    assert_eq!(offending, processor);
    assert!(detail.contains("no scoped attestation"));
    assert_eq!(probe.lock().unwrap().delivered.as_slice(), &[]);
    assert!(!request.destination.exists());
}

#[test]
fn attestation_plugin_scope_mismatch_fails_closed_before_render() {
    let root = Scratch::new("event-attestation-scope");
    let (snapshot, processor, probe, mut host) = setup_event_program(&root.0, false);
    host.attestation_mode = EventAttestationMode::WrongPluginScope;
    let request = request(&root.0, vec![]);
    let programs = [OfflineTransportEventProgram {
        processor,
        plan: event_plan(event_frame_base()),
    }];

    let outcome = export_with_host_and_event_programs(
        &snapshot,
        &request,
        &programs,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Failed {
        stage: ExportStage::Preflight,
        error:
            ExportError::Preflight(PreflightError::OfflineAttestationScope {
                processor: offending,
                detail,
            }),
    } = outcome
    else {
        panic!("expected attestation scope refusal, got {outcome:?}");
    };
    assert_eq!(offending, processor);
    assert!(detail.contains("does not match binding"));
    assert_eq!(probe.lock().unwrap().delivered.as_slice(), &[]);
    assert!(!request.destination.exists());
}

#[test]
fn independent_zero_and_seven_frame_latency_stems_share_the_master_impulse() {
    use synvelis_player::fixture::wav_pcm16;
    use synvelis_render::{
        OnePoleProc,
        export::stems::{Stem, StemSet, export_stems},
    };
    let root = Scratch::new("stem-pdc");
    let mut controller = ProjectController::new(
        Project::new(ProjectId::new(1045), "stem-pdc"),
        Box::new(CounterIdGenerator::new(1)),
    );
    let mut wav = wav_pcm16(2, RATE, SOURCE_FRAMES);
    wav[44..].fill(0);
    for channel in 0..2 {
        let sample = 44 + 4 * 63 + 2 * channel;
        wav[sample..sample + 2].copy_from_slice(&8192_i16.to_le_bytes());
    }
    let path = root.0.join("impulse.wav");
    fs::write(&path, wav).unwrap();
    let media_root = root.0.join("media");
    let source = import_local(
        &mut controller,
        &ImportRequest {
            path,
            staging_root: root.0.join("staging"),
            media_root: media_root.clone(),
            resume: None,
        },
    )
    .unwrap()
    .commit
    .source_id;
    let mut host = StaticProcessorHost::new();
    let mut reference = StaticProcessorHost::new();
    let mut items = Vec::new();
    for delay in [0, 7] {
        let processor = add_branch(&mut controller, source);
        let track = *controller.live().tracks.keys().next_back().unwrap();
        let strip = controller.live().routing.strip_of_track(track).unwrap().id;
        host.insert(processor, Box::new(OnePoleProc::new(0.0, delay, 2)));
        reference.insert(processor, Box::new(OnePoleProc::new(0.0, delay, 2)));
        items.push(Stem {
            strip,
            path: root.0.join(format!("stem_{delay}.wav")),
            tail: TailPolicy::None,
            expect_pcm: Some(Box::new(|pcm| {
                pcm.len() == 2
                    && pcm.iter().all(|ch| {
                        ch.len() == 128
                            && ch.iter().enumerate().all(|(i, v)| {
                                v.to_bits() == if i == 63 { 0.25_f32.to_bits() } else { 0 }
                            })
                    })
            })),
        });
    }
    let snapshot = RenderSnapshot::freeze(&controller, media_root);
    let mut req = request(&root.0, vec![]);
    req.max_block = 64;
    req.range_end = 128;
    req.tail = Some(TailPolicy::None);
    let master = export_with_host(
        &snapshot,
        &req,
        OutputHooks {
            expect_pcm: Some(Box::new(|pcm| {
                pcm.len() == 2
                    && pcm.iter().all(|ch| {
                        ch.len() == 128
                            && ch.iter().enumerate().all(|(i, v)| {
                                v.to_bits() == if i == 63 { 0.5_f32.to_bits() } else { 0 }
                            })
                    })
            })),
            ..OutputHooks::default()
        },
        &ExportJob::new(),
        &mut reference,
    );
    assert!(
        matches!(master, ExportOutcome::Completed { .. }),
        "{master:?}"
    );
    let delivery = export_stems(
        &snapshot,
        StemSet::freeze(&snapshot, req, items),
        &ExportJob::new(),
        Some(&mut host),
    )
    .unwrap();
    assert!(delivery.complete());
    assert_eq!(delivery.frames, 128);
    assert_eq!(*controller.live(), snapshot.project);
}

const HOLD_PLAY: u64 = 124;
const HOLD_START: u64 = 126;
const HOLD_END: u64 = 150;
const HOLD_TAIL: u64 = 3;
const HOLD_BLOCK: u32 = 13;
const HOLD_CELL_0: u64 = 0x3fd4_50b3_9b93_839e;
const HOLD_CELL_1: u64 = 0x3fd3_56f9_4c0a_ce30;

#[derive(Clone, Copy)]
enum HoldDepth {
    Direct,
    Frozen,
    FrozenMacro,
    Modulated,
    Mixed,
    NestedFrozen,
    NestedMoving,
    NestedAutomated,
}

impl HoldDepth {
    fn expected_cells(self) -> [u64; 2] {
        match self {
            Self::Direct => [HOLD_CELL_0, HOLD_CELL_1],
            // Base 0.5 plus the frozen bipolar macro -0.25: exact quarter gain.
            Self::FrozenMacro | Self::NestedFrozen | Self::NestedMoving | Self::NestedAutomated => {
                [0x3fb4_50b3_9b93_839e, 0x3fb3_56f9_4c0a_ce30]
            }
            // The base-only driver's normalized value is exactly one half.
            Self::Frozen | Self::Modulated | Self::Mixed => {
                [0x3fc4_50b3_9b93_839e, 0x3fc3_56f9_4c0a_ce30]
            }
        }
    }

    fn add_driver(
        self,
        controller: &mut ProjectController,
    ) -> Option<synvelis_project::ParameterTargetId> {
        use synvelis_project::{
            AutomationTimeScope, BeatPoint, ControlOwner, ParamMapping, ParameterRole, Polarity,
            SourceKind, Transform, ValueKind,
        };
        if matches!(self, Self::Direct) {
            return None;
        }
        apply(
            controller,
            ProjectOp::AddParameterTarget {
                name: "Hold depth".into(),
                owner: ControlOwner::Project,
                role: ParameterRole::Generic,
                time_scope: AutomationTimeScope::ProjectMusical,
                kind: ValueKind::Continuous,
                mapping: ParamMapping::Linear,
                capability: None,
                base: 0.5,
            },
        );
        let driver = controller
            .live()
            .control
            .targets
            .values()
            .find(|target| target.owner == ControlOwner::Project && target.name == "Hold depth")
            .unwrap()
            .id;
        let nested = matches!(
            self,
            Self::NestedFrozen | Self::NestedMoving | Self::NestedAutomated
        );
        let depth_source = nested.then(|| self.add_nested_driver(controller));
        let mut kinds = Vec::new();
        if matches!(self, Self::Modulated | Self::Mixed) {
            kinds.push(SourceKind::StepSeq {
                values: vec![0.0, 0.25],
                step: BeatPoint::new(1, 48_000).unwrap(),
            });
        }
        if matches!(self, Self::FrozenMacro | Self::Mixed) {
            kinds.push(SourceKind::Macro { value: -0.25 });
        }
        if nested {
            kinds.push(SourceKind::Macro { value: -1.0 });
        }
        for kind in kinds {
            apply(
                controller,
                ProjectOp::AddModulationSource {
                    owner: ControlOwner::Project,
                    kind,
                },
            );
            let source = *controller
                .live()
                .control
                .sources
                .keys()
                .next_back()
                .unwrap();
            apply(
                controller,
                ProjectOp::AddModulationAssignment {
                    source,
                    target: driver,
                    depth: 1.0,
                    depth_source,
                    polarity: Polarity::Bipolar,
                    transform: Transform::Identity,
                    enabled: true,
                },
            );
        }
        Some(driver)
    }

    fn add_nested_driver(
        self,
        controller: &mut ProjectController,
    ) -> synvelis_project::ParameterTargetId {
        use synvelis_project::{
            AutomationPoint, AutomationRegion, AutomationTimeScope, BeatPoint, ConflictPolicy,
            ControlOwner, Interpolation, ParamMapping, ParameterRole, Polarity, Range, SourceKind,
            Transform, ValueKind,
        };
        let add = |controller: &mut ProjectController, name: &str, kind: ValueKind, base: f64| {
            apply(
                controller,
                ProjectOp::AddParameterTarget {
                    name: name.into(),
                    owner: ControlOwner::Project,
                    role: ParameterRole::Generic,
                    time_scope: AutomationTimeScope::ProjectMusical,
                    kind,
                    mapping: ParamMapping::Linear,
                    capability: None,
                    base,
                },
            );
            controller
                .live()
                .control
                .targets
                .values()
                .find(|t| t.name == name)
                .unwrap()
                .id
        };
        let assign = |controller: &mut ProjectController, target, kind, depth_source, enabled| {
            apply(
                controller,
                ProjectOp::AddModulationSource {
                    owner: ControlOwner::Project,
                    kind,
                },
            );
            let source = *controller
                .live()
                .control
                .sources
                .keys()
                .next_back()
                .unwrap();
            apply(
                controller,
                ProjectOp::AddModulationAssignment {
                    source,
                    target,
                    depth: 1.0,
                    depth_source,
                    polarity: Polarity::Bipolar,
                    transform: Transform::Identity,
                    enabled,
                },
            );
        };
        // Leaf base 3/8 quantizes to 1/2. First and second layers
        // are 1/8 + 1/4 * 1/2 = 1/4 and 1/8 + 1/2 * 1/4 = 1/4.
        // The outer driver receives -1 * 1/4, leaving exact depth 1/4.
        let leaf = add(
            controller,
            "Nested leaf",
            ValueKind::Stepped { steps: 3 },
            0.375,
        );
        let inner = add(controller, "Nested inner", ValueKind::Continuous, 0.125);
        let middle = add(controller, "Nested middle", ValueKind::Continuous, 0.125);
        assign(
            controller,
            inner,
            SourceKind::Macro { value: 0.25 },
            Some(leaf),
            true,
        );
        assign(
            controller,
            middle,
            SourceKind::Macro { value: 0.5 },
            Some(inner),
            true,
        );
        // A disabled dynamic source must not poison a proven static chain.
        // The enabled version must propagate lack of proof through both hops.
        assign(
            controller,
            inner,
            SourceKind::StepSeq {
                values: vec![0.0, 0.25],
                step: BeatPoint::new(1, 48_000).unwrap(),
            },
            None,
            matches!(self, Self::NestedMoving),
        );
        if matches!(self, Self::NestedAutomated) {
            apply(controller, ProjectOp::AddAutomationLane { target: inner });
            let lane = *controller
                .live()
                .control
                .lanes
                .keys()
                .next_back()
                .unwrap();
            apply(
                controller,
                ProjectOp::WriteAutomationRegion {
                    lane,
                    region: AutomationRegion {
                        range: Range::try_new(BeatPoint::ZERO, BeatPoint::new(1, 1).unwrap())
                            .unwrap(),
                        interpolation: Interpolation::Step,
                        points: vec![AutomationPoint {
                            pos: BeatPoint::ZERO,
                            value: 0.75,
                        }],
                    },
                    policy: ConflictPolicy::Reject,
                },
            );
        }
        middle
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "fixture independently seals the authored recipe and attestation"
)]
fn setup_authored_hold(
    root: &Path,
    stale_attestation: bool,
    depth: HoldDepth,
) -> (
    RenderSnapshot,
    ExportRequest,
    Arc<Mutex<EventProbe>>,
    EventProgramHost,
) {
    use synvelis_project::{
        AutomationTimeScope, ControlOwner, ParamMapping, ParameterRole, Polarity, SourceKind,
        TargetCapability, Transform, ValueKind,
    };
    let (snapshot, processor, _, base_host) = setup_event_program(root, false);
    let mut controller =
        ProjectController::new(snapshot.project, Box::new(CounterIdGenerator::new(4_000)));
    apply(
        &mut controller,
        ProjectOp::AddParameterTarget {
            name: "Gain".into(),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id: EVENT_PARAMS[0].id.0,
                flags_bits: EVENT_PARAMS[0].flags.bits(),
                min_value: 0.0,
                max_value: 1.0,
                default_value: 1.0,
            }),
            base: 0.0,
        },
    );
    let target = controller
        .live()
        .control
        .targets
        .values()
        .find(|target| target.owner == ControlOwner::Processor(processor))
        .unwrap()
        .id;
    apply(
        &mut controller,
        ProjectOp::AddModulationSource {
            owner: ControlOwner::Project,
            kind: SourceKind::RandomHoldV1 {
                seed: 0,
                hold_frames: 64_u64.try_into().unwrap(),
                frames_per_second: 24_000_u32.try_into().unwrap(),
            },
        },
    );
    let source = *controller
        .live()
        .control
        .sources
        .keys()
        .next_back()
        .unwrap();
    let depth_source = depth.add_driver(&mut controller);
    apply(
        &mut controller,
        ProjectOp::AddModulationAssignment {
            source,
            target,
            depth: 1.0,
            depth_source,
            polarity: Polarity::Bipolar,
            transform: Transform::Identity,
            enabled: true,
        },
    );
    let mut request = request(root, vec![]);
    request.max_block = HOLD_BLOCK;
    request.range_start = HOLD_START;
    request.range_end = HOLD_END;
    request.tail = Some(TailPolicy::Known(HOLD_TAIL));
    request.preroll = HOLD_START - HOLD_PLAY;

    // The attestation independently describes the expected program;
    // it is not used to produce the observed fixture gain or output.
    // A different plan on the same processor must not be authorized.
    let frame_base = event_frame_base();
    let drive_end = HOLD_END + HOLD_TAIL;
    let geometry = RuntimeDigestGeometry {
        sample_rate: RATE,
        graph_channels: 2,
        output_layout: ChannelLayout::Stereo,
        range_start: HOLD_START,
        range_end: HOLD_END,
        tail: TailPolicy::Known(HOLD_TAIL),
        preroll: request.preroll,
        max_block: HOLD_BLOCK,
        play_pos: HOLD_PLAY,
        job_start: 0,
        job_end: drive_end - HOLD_PLAY,
        total_latency: 0,
        wire_format: "F32".into(),
    };
    let commands = offline_node_transport_commands(HOLD_PLAY, frame_base);
    let mut builder = TransportPlanBuilder::new(frame_base, PlanGeneration::new(1));
    for (sequence, (frame, bits)) in [124, 128]
        .into_iter()
        .zip(depth.expected_cells())
        .enumerate()
    {
        builder
            .event(
                MediaTime::new(frame, frame_base),
                u64::try_from(sequence).unwrap(),
                EventKind::ParamValue(ParamEvent {
                    param_id: EVENT_PARAMS[0].id,
                    value: ParamValue::new(f64::from_bits(bits)).unwrap(),
                }),
            )
            .unwrap();
    }
    let plan = builder.build();
    let node = RuntimeDigestNode {
        processor,
        frame_base,
        commands: &commands,
        plan: (!stale_attestation).then_some(&plan),
    };
    let source = RuntimeDigestSource {
        source_id: base_host.source_id,
        content_digest: base_host.content_digest.clone(),
        canonical: event_audio_format(),
        window: ClipWindow {
            engine_start: 0,
            engine_len: SOURCE_FRAMES as u64,
            source_start: 0,
            source_len: SOURCE_FRAMES as u64,
        },
        decode_range: HOLD_PLAY..drive_end,
    };
    let digest = runtime_transport_program_digest(&geometry, &node, &[source]);
    let probe = Arc::new(Mutex::new(EventProbe::default()));
    let mut host = EventProgramHost::new(
        Arc::clone(&probe),
        false,
        base_host.source_id,
        base_host.content_digest,
        Some(1.0),
    );
    host.authored_digest = Some((digest, TailSpec::Known(HOLD_TAIL)));
    (
        RenderSnapshot::freeze(&controller, snapshot.media_root),
        request,
        probe,
        host,
    )
}

#[test]
fn standard_export_applies_authored_hold_at_absolute_frames_and_verifies_wav_pcm() {
    verify_authored_hold("authored-hold", HoldDepth::Direct);
}

#[test]
fn standard_export_uses_frozen_project_depth_without_changing_hold_boundaries() {
    verify_authored_hold("authored-hold-frozen-depth", HoldDepth::Frozen);
}

#[test]
fn standard_export_renders_frozen_macro_depth_at_the_unchanged_hold_boundaries() {
    verify_authored_hold("authored-hold-macro-depth", HoldDepth::FrozenMacro);
}

#[test]
fn standard_export_renders_nested_frozen_macro_depth_without_changing_hold_boundaries() {
    verify_authored_hold("authored-hold-nested-frozen", HoldDepth::NestedFrozen);
}

fn verify_authored_hold(case: &str, depth: HoldDepth) {
    let root = Scratch::new(case);
    let (snapshot, request, probe, mut host) = setup_authored_hold(&root.0, false, depth);
    let [first, second] = depth.expected_cells();
    let hooks = OutputHooks {
        expect_pcm: Some(Box::new(move |planes| {
            planes.len() == 2
                && planes.iter().enumerate().all(|(channel, plane)| {
                    plane.len() as u64 == HOLD_END + HOLD_TAIL - HOLD_START
                        && plane.iter().enumerate().all(|(index, actual)| {
                            let absolute = usize::try_from(HOLD_START).unwrap() + index;
                            // Independent literal f64-bit oracle from the SDK law.
                            // The boundary at 128 occurs inside the first callback.
                            let bits = if absolute < 128 { first } else { second };
                            #[allow(clippy::cast_possible_truncation)]
                            let gain = f64::from_bits(bits) as f32;
                            actual.to_bits()
                                == (fixture_sample_f32(channel, absolute) * gain).to_bits()
                        })
                })
        })),
        ..OutputHooks::default()
    };
    let outcome = export_with_host(&snapshot, &request, hooks, &ExportJob::new(), &mut host);
    let ExportOutcome::Completed { receipt } = outcome else {
        panic!("normal export failed: {outcome:?}");
    };
    assert!(receipt.verified.pcm_checked && receipt.verified.reopened);
    assert_eq!(
        receipt.render.frames_emitted,
        HOLD_END + HOLD_TAIL - HOLD_START
    );
    assert!(request.destination.exists());
    let probe = probe.lock().unwrap();
    assert_eq!(
        probe.first_transport,
        Some((HOLD_PLAY, TransportStatus::Playing))
    );
    assert_eq!(
        probe
            .delivered
            .iter()
            .map(|event| (event.abs_frame, event.param_id, event.value.to_bits()))
            .collect::<Vec<_>>(),
        [(124, 7, first), (128, 7, second)],
    );
}

#[test]
fn standard_export_refuses_stale_attestation_and_missing_parameter_snapshot_without_publish() {
    for stale in [true, false] {
        let root = Scratch::new(if stale {
            "hold-stale"
        } else {
            "hold-no-registry"
        });
        let (snapshot, mut request, probe, mut host) =
            setup_authored_hold(&root.0, stale, HoldDepth::Direct);
        host.snapshot_available = stale;
        request.replace_existing = true;
        fs::write(&request.destination, b"previous destination").unwrap();
        let outcome = export_with_host(
            &snapshot,
            &request,
            OutputHooks::default(),
            &ExportJob::new(),
            &mut host,
        );
        let ExportOutcome::Failed {
            stage: ExportStage::Preflight,
            error,
        } = outcome
        else {
            panic!("invalid authored hold export was not refused in preflight: {outcome:?}");
        };
        if stale {
            assert!(matches!(
                error,
                ExportError::Preflight(PreflightError::OfflineTransportDigestMismatch { .. })
            ));
        } else {
            assert!(matches!(
                error,
                ExportError::Preflight(PreflightError::TransportProgramInstall { .. })
            ));
        }
        assert!(probe.lock().unwrap().first_transport.is_none());
        assert_eq!(
            fs::read(&request.destination).unwrap(),
            b"previous destination"
        );
    }
}

#[test]
fn standard_export_rejects_moving_hold_depth_before_processing_or_publication() {
    reject_changing_hold_depth("authored-hold-moving-depth", HoldDepth::Modulated);
    // A later constant mapping cannot mask another moving input to the same depth.
    reject_changing_hold_depth("authored-hold-mixed-depth", HoldDepth::Mixed);
    reject_changing_hold_depth("authored-hold-nested-moving", HoldDepth::NestedMoving);
    reject_changing_hold_depth("authored-hold-nested-automated", HoldDepth::NestedAutomated);
}

fn reject_changing_hold_depth(case: &str, depth: HoldDepth) {
    let root = Scratch::new(case);
    let (snapshot, mut request, probe, mut host) = setup_authored_hold(&root.0, false, depth);
    request.replace_existing = true;
    fs::write(&request.destination, b"previous destination").unwrap();
    let outcome = export_with_host(
        &snapshot,
        &request,
        OutputHooks::default(),
        &ExportJob::new(),
        &mut host,
    );
    let ExportOutcome::Failed {
        stage: ExportStage::Preflight,
        error: ExportError::Preflight(PreflightError::InvalidTransportProgram { detail, .. }),
    } = outcome
    else {
        panic!("changing depth must fail in preflight: {outcome:?}");
    };
    assert!(detail.contains("dynamic-depth"), "{detail}");
    assert!(probe.lock().unwrap().first_transport.is_none());
    assert_eq!(
        fs::read(&request.destination).unwrap(),
        b"previous destination"
    );
}

//! TIM-04 decode budget: headless processor instances, not a plugin ABI lane.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ruviform_audio::typed::{GraphProcessor, NodeIo, OfflineRenderSupport};
use ruviform_audio_core::SampleFormat;
use ruviform_media_core::{
    MediaTime, PlanGeneration, TimeBase, TransportCommand, TransportPlan, TransportPlanBuilder,
    TransportStatus,
};
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventKind,
    EventList, ParamEvent, ParamFlags, ParamId, ParamInfo, ParamValue, Plugin, PluginDescriptor,
    PluginFactory, PluginProcessor, PrepareError, ProcessConfig, ProcessContext, ProcessResult,
    TransportInfo, erase_sendable,
};
use ruviform_rt::RtContext;
use synvelis_player::fixture::{fixture_sample_f32, write_fixture};
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_player::lowering::EngineConfig;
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
        let root =
            std::env::temp_dir().join(format!("synvelis-tim04-{}-{case}", std::process::id()));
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
        _inputs: &[I],
        _outputs: &mut [O],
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
}

impl PluginFactory for EventRecorderFactory {
    fn descriptor(&self) -> PluginDescriptor {
        EVENT_DESCRIPTOR
    }

    fn create(&self) -> Box<dyn ErasedPlugin> {
        ruviform_plugin_core::erase(EventRecorder {
            probe: Arc::clone(&self.probe),
        })
    }

    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        Some(erase_sendable(EventRecorder {
            probe: Arc::clone(&self.probe),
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

struct EventProgramHost {
    inner: PluginHostProcessors,
    poison_seek_play: bool,
}

impl EventProgramHost {
    fn new(probe: Arc<Mutex<EventProbe>>, poison_seek_play: bool) -> Self {
        Self {
            inner: PluginHostProcessors::product([
                Box::new(EventRecorderFactory { probe }) as Box<dyn PluginFactory>
            ]),
            poison_seek_play,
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
    fn connect(
        &mut self,
        request: ProcessorConnectRequest,
    ) -> Result<ProcessorConnection, ProcessorConnectError> {
        let poison_capacity = self
            .poison_seek_play
            .then(|| self.control_capacity(request.clone()));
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
        Ok(ProcessorConnection {
            processor: Box::new(VerifiedNode(processor)),
            lease,
            control,
            state_handle,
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
    let probe = Arc::new(Mutex::new(EventProbe::default()));
    let host = EventProgramHost::new(Arc::clone(&probe), poison_seek_play);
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

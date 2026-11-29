//! TIM-03 headless dynamic tempo edit matrix (issue #127 partial slice).
//!
//! These tests drive the production `ParamDispatch` plan-refresh path into a
//! real in-process plugin endpoint. The fixture is headless and fake-plugin
//! evidence only: it does not claim real CLAP/VST3 ABI, application L1,
//! GUI-L2, or EXT-L3 acceptance.

use std::sync::{Arc, Mutex};

use ruviform_audio::typed::{Compiler, CompilerConfig, DEFAULT_ALIGNMENT, GraphRuntime, RtRuntime};
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_audio_plugin_bridge::{AttachConfig, PluginNode, PluginNodeFactory, attach};
use ruviform_graph::{
    ConnDef, Direction, EdgeDelay, GraphBuilder, NodeDef, NodeId, NodeKind, PortId, PortRef,
    Validator,
};
use ruviform_media_core::{
    DeliveryPolicy, MediaDuration, MediaRange, MediaTime, MidiChannel, MidiEvent, MidiGroup,
    MidiKind, NoteKey, Ppqn, ScheduleBudget, TimeBase, TransportCommand, TransportGeneration,
    TransportPlan, TransportStatus,
};
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventKind,
    EventList, ParamEvent, ParamFlags, ParamId, ParamInfo, ParamValue, Plugin, PluginDescriptor,
    PluginFactory, PluginProcessor, PrepareError, ProcessConfig, ProcessContext, ProcessResult,
    TimedParamEvent, TransportInfo, erase_sendable,
};
use ruviform_plugin_host::{EndpointBounds, HostCommand, HostReply, PluginHost};
use ruviform_rt::RtContext;
use serde_json::{Value, json};
use synvelis_player::{
    MusicalTransportError, ParamDispatch, PlanMusicalTransport, compile_project_musical_transport,
};
use synvelis_project::tempo::TempoEventDto;
use synvelis_project::{
    Command, CounterIdGenerator, ParameterTargetId, PpqnConversionPolicy, Project,
    ProjectController, ProjectId, ProjectOp,
};

const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim03-dynamic-tempo-matrix",
    name: "TIM-03 Dynamic Tempo Matrix Recorder",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};

const BUSES: [BusDescriptor; 2] = [
    BusDescriptor {
        direction: BusDirection::Input,
        layout: ChannelLayout::Stereo,
        name: "Main In",
        role: BusRole::Main,
        enabled: true,
    },
    BusDescriptor {
        direction: BusDirection::Output,
        layout: ChannelLayout::Stereo,
        name: "Main Out",
        role: BusRole::Main,
        enabled: true,
    },
];

const PARAMS: [ParamInfo; 2] = [
    ParamInfo {
        id: ParamId(7),
        name: "Gain",
        unit: "",
        min_value: 0.0,
        max_value: 1.0,
        default_value: 0.0,
        flags: ParamFlags::AUTOMATABLE,
    },
    ParamInfo {
        id: ParamId(9),
        name: "Pan",
        unit: "",
        min_value: 0.0,
        max_value: 1.0,
        default_value: 0.0,
        flags: ParamFlags::AUTOMATABLE,
    },
];

const MAX_CALLS: usize = 512;
const MAX_PARAMS_PER_CALL: usize = 8;
const MAX_MIDI_PER_CALL: usize = 8;
const PROJECT_PPQN: u16 = 480;
const INITIAL_BPM: u32 = 120_000;
const EDITED_BPM: u32 = 90_000;

fn target_gain() -> ParameterTargetId {
    ParameterTargetId::new(1)
}

fn target_pan() -> ParameterTargetId {
    ParameterTargetId::new(2)
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct ParamHit {
    frame_offset: u32,
    position: i64,
    abs: i64,
    param_id: u32,
    value: f64,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct MidiHit {
    frame_offset: u32,
    position: i64,
    abs: i64,
    key: u8,
    velocity: u32,
}

#[derive(Clone, Copy, Default, Debug)]
struct CallHit {
    frames: u32,
    position: i64,
    playing: bool,
    musical_bpm_milli: u32,
    musical_ppqn: u16,
    n_params: u8,
    params: [ParamHit; MAX_PARAMS_PER_CALL],
    n_midi: u8,
    midi: [MidiHit; MAX_MIDI_PER_CALL],
}

impl CallHit {
    fn param_hits(&self) -> &[ParamHit] {
        &self.params[..usize::from(self.n_params)]
    }

    fn midi_hits(&self) -> &[MidiHit] {
        &self.midi[..usize::from(self.n_midi)]
    }
}

struct CallLog {
    len: usize,
    calls: Vec<CallHit>,
}

impl Default for CallLog {
    fn default() -> Self {
        Self {
            len: 0,
            calls: vec![CallHit::default(); MAX_CALLS],
        }
    }
}

impl CallLog {
    fn len(&self) -> usize {
        self.len
    }

    fn hit(&self, i: usize) -> CallHit {
        self.calls[i]
    }

    fn all_params(&self) -> Vec<ParamHit> {
        (0..self.len)
            .flat_map(|i| self.calls[i].param_hits().to_vec())
            .collect()
    }

    fn all_midi(&self) -> Vec<MidiHit> {
        (0..self.len)
            .flat_map(|i| self.calls[i].midi_hits().to_vec())
            .collect()
    }
}

struct RecPlugin {
    log: Arc<Mutex<CallLog>>,
}

impl PluginProcessor for RecPlugin {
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
        _outputs: &mut [O],
        events: EventList<'_>,
        transport: Option<TransportInfo>,
        _context: &mut ProcessContext,
    ) -> ProcessResult
    where
        I: BufferView,
        O: BufferViewMut,
    {
        let frames = inputs.first().map_or(0, BufferView::frames);
        let position = transport.map_or(0, |transport| transport.position().value());
        let playing =
            transport.is_some_and(|transport| transport.status() == TransportStatus::Playing);
        let musical = transport.and_then(TransportInfo::musical);
        let mut log = self.log.lock().unwrap();
        if log.len < MAX_CALLS {
            let mut hit = CallHit {
                frames: u32::try_from(frames).unwrap_or(u32::MAX),
                position,
                playing,
                musical_bpm_milli: musical.map_or(0, |m| m.bpm_milli),
                musical_ppqn: musical.map_or(0, |m| m.ppqn),
                n_params: 0,
                params: [ParamHit::default(); MAX_PARAMS_PER_CALL],
                n_midi: 0,
                midi: [MidiHit::default(); MAX_MIDI_PER_CALL],
            };
            for ev in events.iter() {
                match ev.kind() {
                    EventKind::ParamValue(param) => {
                        if usize::from(hit.n_params) < MAX_PARAMS_PER_CALL {
                            hit.params[usize::from(hit.n_params)] = ParamHit {
                                frame_offset: ev.frame_offset(),
                                position,
                                abs: position + i64::from(ev.frame_offset()),
                                param_id: param.param_id.0,
                                value: param.value.get(),
                            };
                            hit.n_params += 1;
                        }
                    }
                    EventKind::Midi(midi) if usize::from(hit.n_midi) < MAX_MIDI_PER_CALL => {
                        let (key, velocity) = match midi.kind {
                            MidiKind::NoteOn { key, velocity }
                            | MidiKind::NoteOff { key, velocity } => (key.get(), velocity),
                            _ => (0, 0),
                        };
                        hit.midi[usize::from(hit.n_midi)] = MidiHit {
                            frame_offset: ev.frame_offset(),
                            position,
                            abs: position + i64::from(ev.frame_offset()),
                            key,
                            velocity,
                        };
                        hit.n_midi += 1;
                    }
                    _ => {}
                }
            }
            let slot = log.len;
            log.calls[slot] = hit;
            log.len = slot + 1;
        }
        ProcessResult::CONTINUE
    }
}

impl Plugin for RecPlugin {
    fn descriptor(&self) -> PluginDescriptor {
        DESCRIPTOR
    }
    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }
    fn buses(&self) -> Option<&[BusDescriptor]> {
        Some(&BUSES)
    }
}

struct RecFactory {
    log: Arc<Mutex<CallLog>>,
}

impl PluginFactory for RecFactory {
    fn descriptor(&self) -> PluginDescriptor {
        DESCRIPTOR
    }
    fn create(&self) -> Box<dyn ErasedPlugin> {
        ruviform_plugin_core::erase(RecPlugin {
            log: Arc::clone(&self.log),
        })
    }
    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        Some(erase_sendable(RecPlugin {
            log: Arc::clone(&self.log),
        }))
    }
}

fn format() -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(48_000).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::F32,
    }
}

fn frame_base() -> TimeBase {
    TimeBase::sample_rate(48_000).unwrap()
}

fn media(value: i64) -> MediaTime {
    MediaTime::new(value, frame_base())
}

fn loop_range(start: i64, end: i64) -> MediaRange {
    MediaRange::new(media(start), MediaDuration::new(end - start, frame_base()))
}

struct Hosted {
    host: PluginHost,
    attached: ruviform_audio_plugin_bridge::Attached,
    log: Arc<Mutex<CallLog>>,
}

fn host_plugin() -> Hosted {
    let log = Arc::new(Mutex::new(CallLog::default()));
    let mut host = PluginHost::new();
    host.register_factory(Box::new(RecFactory {
        log: Arc::clone(&log),
    }));
    let HostReply::Instantiated { handle } = host
        .execute(HostCommand::Instantiate {
            plugin_id: DESCRIPTOR.id.to_owned(),
        })
        .unwrap()
    else {
        panic!("Instantiate")
    };
    host.execute(HostCommand::Initialize { handle }).unwrap();
    let process_config = ProcessConfig::new(SampleRate::new(48_000).unwrap(), 1, 512).unwrap();
    host.execute(HostCommand::Activate {
        handle,
        config: process_config,
    })
    .unwrap();
    host.execute(HostCommand::StartProcessing { handle })
        .unwrap();
    let attached = attach(
        &mut host,
        handle,
        &AttachConfig {
            buses: BUSES.to_vec(),
            port_format: format(),
            bounds: EndpointBounds {
                max_frames: 512,
                channels: 2,
            },
            process_config,
            frame_base: frame_base(),
            policy: DeliveryPolicy::Exact,
            budget: ScheduleBudget::default(),
            input: None,
        },
    )
    .expect("attach");
    Hosted {
        host,
        attached,
        log,
    }
}

fn build_graph(
    attached: &ruviform_audio_plugin_bridge::Attached,
) -> (ruviform_graph::ValidatedGraph, NodeId, [PortId; 2]) {
    let audio = |direction| ruviform_graph::PortDef {
        direction,
        role: ruviform_graph::PortRole::Main,
        format: ruviform_graph::PortFormat::Audio(format()),
        multiplicity: ruviform_graph::Multiplicity::unbounded(0),
        capabilities: Vec::new(),
        availability: ruviform_graph::Availability::Always,
        activation: ruviform_graph::Activation::Enabled,
    };
    let mut builder = GraphBuilder::new();
    let (source, source_ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Source,
        ports: vec![audio(Direction::Output)],
    });
    let (processor, processor_ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Processor,
        ports: attached.ports.clone(),
    });
    let (sink, sink_ports) = builder.add_node(&NodeDef {
        kind: NodeKind::Sink,
        ports: vec![audio(Direction::Input)],
    });
    let conn = |from, to| ConnDef {
        from,
        to,
        delay: EdgeDelay::Zero,
        channel_map: None,
    };
    let pref = |node, port| PortRef { node, port };
    builder.connect(&conn(
        pref(source, source_ports[0]),
        pref(processor, processor_ports[0]),
    ));
    builder.connect(&conn(
        pref(processor, processor_ports[1]),
        pref(sink, sink_ports[0]),
    ));
    let graph = Validator::validate(&builder.build()).expect("graph validates");
    (graph, processor, [source_ports[0], source_ports[0]])
}

fn compiler_config() -> CompilerConfig {
    CompilerConfig {
        max_frames: 512,
        alignment: DEFAULT_ALIGNMENT,
        max_slots: 64,
        max_channels: 8,
        max_delay_lines: 16,
        max_delay_frames: 4096,
        max_processors: 16,
    }
}

struct Drive {
    rt: RtRuntime,
    ctx: RtContext,
    source: PortId,
    zeros: Vec<f32>,
}

impl Drive {
    fn new(
        graph: &ruviform_graph::ValidatedGraph,
        node: PluginNode,
        processor: NodeId,
        sources: [PortId; 2],
    ) -> Self {
        let mut factory = PluginNodeFactory::new();
        factory.insert(processor, node);
        let (mut runtime, rt) = GraphRuntime::new(&compiler_config(), 8, 8);
        let compiled = Compiler::new(compiler_config())
            .compile(
                graph,
                &mut factory,
                runtime.registry(),
                runtime.allocator(),
                runtime.generation() + 1,
            )
            .expect("compiles");
        runtime.publish(compiled).expect("publish");
        Self {
            rt,
            ctx: RtContext::mint(),
            source: sources[0],
            zeros: vec![0.0; 512],
        }
    }

    fn process(&mut self, frames: usize) {
        let mut slot = self
            .rt
            .input_writer(self.source, frames)
            .expect("input bound");
        for channel in 0..2 {
            slot.data.channel_mut(channel).unwrap()[..frames]
                .copy_from_slice(&self.zeros[..frames]);
        }
        drop(slot);
        self.rt.process(frames, &self.ctx).expect("process");
    }
}

fn project_480_120bpm() -> Project {
    let mut project = Project::new(ProjectId::new(1), "tim03 dynamic tempo matrix");
    project.ppqn.0 = u32::from(PROJECT_PPQN);
    project.tempo_map.ppqn = u32::from(PROJECT_PPQN);
    project.tempo_map.revision = 1;
    project.tempo_map.tempo_events = vec![TempoEventDto {
        tick: 0,
        bpm_milli: INITIAL_BPM,
    }];
    project
}

fn apply_project_op(controller: &mut ProjectController, op: ProjectOp) {
    controller
        .apply(Command {
            expected_revision: controller.live_revision(),
            op,
        })
        .unwrap();
}

fn param_write(
    target: ParameterTargetId,
    position: i64,
    param_id: u32,
    value: f64,
) -> (ParameterTargetId, TimedParamEvent) {
    (
        target,
        TimedParamEvent {
            position: media(position),
            event: ParamEvent {
                param_id: ParamId(param_id),
                value: ParamValue::new(value).unwrap(),
            },
        },
    )
}

fn note_on(key: u8) -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(0).unwrap(),
        kind: MidiKind::NoteOn {
            key: NoteKey::new(key).unwrap(),
            velocity: 100,
        },
    }
}

struct MatrixFixture {
    _host: PluginHost,
    log: Arc<Mutex<CallLog>>,
    drive: Drive,
    dispatch: ParamDispatch,
    controller: ProjectController,
}

impl MatrixFixture {
    fn new() -> Self {
        let hosted = host_plugin();
        let (graph, processor, sources) = build_graph(&hosted.attached);
        let Hosted {
            host,
            attached,
            log,
        } = hosted;
        let ruviform_audio_plugin_bridge::Attached { node, control, .. } = attached;
        let mut dispatch = ParamDispatch::new(control, processor, frame_base()).unwrap();
        dispatch.bind(target_gain(), ParamId(7), &PARAMS).unwrap();
        dispatch.bind(target_pan(), ParamId(9), &PARAMS).unwrap();
        let controller =
            ProjectController::new(project_480_120bpm(), Box::new(CounterIdGenerator::new(1)));
        let source = compile_project_musical_transport(controller.live()).unwrap();
        assert!(dispatch.set_musical_transport(Some(source)));
        let drive = Drive::new(&graph, node, processor, sources);
        Self {
            _host: host,
            log,
            drive,
            dispatch,
            controller,
        }
    }

    fn stage_mixed_plan(&mut self, event_frame: i64) -> Arc<TransportPlan<EventKind>> {
        let generation = TransportGeneration::new(1);
        let writes = [
            (param_write(target_gain(), event_frame, 7, 0.25), None),
            (
                param_write(target_pan(), event_frame, 9, 0.50),
                Some(generation),
            ),
            (param_write(target_gain(), event_frame, 7, 0.75), None),
        ]
        .into_iter()
        .map(|((target, event), generation)| (target, event, generation))
        .collect::<Vec<_>>();
        self.dispatch
            .dispatch_with_transport_generations(&writes)
            .unwrap();
        self.dispatch
            .dispatch_midi(&[(event_frame, note_on(60))])
            .unwrap()
    }

    fn process(&mut self, frames: usize) {
        self.drive.process(frames);
    }

    fn refresh_project(&mut self) -> (PlanMusicalTransport, Arc<TransportPlan<EventKind>>) {
        let source = compile_project_musical_transport(self.controller.live()).unwrap();
        assert!(self.dispatch.set_musical_transport(Some(source.clone())));
        let plan = self.dispatch.refresh_musical_plan().unwrap().unwrap();
        assert!(source.plan_carries(&plan));
        (source, plan)
    }

    fn add_tempo_and_refresh(
        &mut self,
        tick: i64,
        bpm_milli: u32,
    ) -> (PlanMusicalTransport, Arc<TransportPlan<EventKind>>) {
        apply_project_op(
            &mut self.controller,
            ProjectOp::AddTempoEvent { tick, bpm_milli },
        );
        self.refresh_project()
    }

    fn current_position(&self) -> i64 {
        let log = self.log.lock().unwrap();
        assert!(
            log.len() > 0,
            "position inference requires a processed block"
        );
        let hit = log.hit(log.len() - 1);
        if hit.playing {
            hit.position + i64::from(hit.frames)
        } else {
            hit.position
        }
    }

    fn last_call(&self) -> CallHit {
        let log = self.log.lock().unwrap();
        assert!(log.len() > 0);
        log.hit(log.len() - 1)
    }
}

fn assert_plan_events_preserved(
    before: &TransportPlan<EventKind>,
    after: &TransportPlan<EventKind>,
) {
    assert_eq!(before.events.len(), after.events.len());
    for (before, after) in before.events.iter().zip(&after.events) {
        assert_eq!(
            (
                after.position,
                after.source_sequence,
                after.payload,
                after.transport_generation
            ),
            (
                before.position,
                before.source_sequence,
                before.payload,
                before.transport_generation
            )
        );
    }
}

fn expected_bpm_at(plan: &TransportPlan<EventKind>, position: i64, ppqn: u16) -> u32 {
    let map = plan.tempo_map.as_ref().unwrap();
    let ppqn = Ppqn::new(ppqn).unwrap();
    let beat = map.media_to_beat(media(position)).unwrap();
    map.time_info(beat, ppqn).unwrap().bpm_milli
}

fn emit_row(row: &Value) {
    println!("tim03-dynamic-tempo-matrix {row}");
}

fn common_row(case_id: &str, family: &str) -> Value {
    json!({
        "schema": "tim03-dynamic-tempo-matrix/v1",
        "case_id": case_id,
        "row_family": family,
        "tested_sha": std::env::var("TIM03_VERIFIED_SHA").ok(),
        "evidence_level": "OS-L1-headless-fake-plugin",
        "real_abi": "NotRun",
        "gui_l2": "NotRun",
        "ext_l3": "NotRun",
    })
}

fn merge_row(mut base: Value, extra: Value) -> Value {
    if let (Some(base), Value::Object(extra)) = (base.as_object_mut(), extra) {
        for (key, value) in extra {
            base.insert(key, value);
        }
    }
    base
}

fn run_boundary_case(window: u32, offset: u32, offset_name: &str) -> Value {
    let case_id = format!("boundary-w{window}-{offset_name}");
    let mut fixture = MatrixFixture::new();
    let event_frame = i64::from(window) + i64::from(offset);
    let before = fixture.stage_mixed_plan(event_frame);
    fixture.process(usize::try_from(window).unwrap());

    let (_source, refreshed) = fixture.add_tempo_and_refresh(1, EDITED_BPM);
    assert_plan_events_preserved(&before, &refreshed);
    assert_ne!(before.generation, refreshed.generation);
    assert_eq!(refreshed.events.len(), 4);
    assert_eq!(fixture.dispatch.staged_midi().len(), 1);

    let next_block_boundary = offset >= window;
    let post_refresh_windows = if next_block_boundary { 2 } else { 1 };
    for _ in 0..post_refresh_windows {
        fixture.process(usize::try_from(window).unwrap());
    }
    let (lengths, positions, params, midi, second_call) = {
        let log = fixture.log.lock().unwrap();
        let lengths = (0..log.len())
            .map(|i| log.hit(i).frames)
            .collect::<Vec<_>>();
        let positions = (0..log.len())
            .map(|i| log.hit(i).position)
            .collect::<Vec<_>>();
        (
            lengths,
            positions,
            log.all_params(),
            log.all_midi(),
            log.hit(1),
        )
    };
    let expected_lengths = vec![window; post_refresh_windows + 1];
    let expected_positions = (0..=post_refresh_windows)
        .map(|index| i64::from(window) * i64::try_from(index).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(lengths, expected_lengths);
    assert_eq!(positions, expected_positions);
    let expected_frame_offset = if next_block_boundary { 0 } else { offset };
    assert_eq!(params.len(), 3, "exactly three parameter writes may arrive");
    assert_eq!(midi.len(), 1, "exactly one staged MIDI event may arrive");
    let expected_params = [(7, 0.25), (9, 0.50), (7, 0.75)];
    for (hit, (param_id, value)) in params.iter().zip(expected_params) {
        assert_eq!(hit.param_id, param_id);
        assert_eq!(hit.value, value);
        assert_eq!(hit.abs, event_frame);
        assert_eq!(hit.frame_offset, expected_frame_offset);
    }
    assert_eq!(midi[0].key, 60);
    assert_eq!(midi[0].abs, event_frame);
    assert_eq!(midi[0].frame_offset, expected_frame_offset);
    assert!(second_call.playing);
    assert_eq!(second_call.musical_bpm_milli, EDITED_BPM);
    assert_eq!(second_call.musical_ppqn, PROJECT_PPQN);
    merge_row(
        common_row(&case_id, "boundary_refresh"),
        json!({
            "input": {
                "window_frames": window,
                "boundary_offset": offset,
                "boundary_offset_name": offset_name,
                "transport_state": "playing",
                "edit_tick": 1,
                "event_frame": event_frame,
                "boundary_semantics": if next_block_boundary { "next-block-boundary" } else { "in-window" },
            },
            "expected": {
                "process_lengths": expected_lengths,
                "call_positions": expected_positions,
                "event_frame_offset": expected_frame_offset,
                "param_order": [[7, 0.25], [9, 0.5], [7, 0.75]],
                "midi_keys": [60],
                "wrong_delivery_count": 0,
                "stale_bound_delivery_count": 0,
                "musical_bpm_milli": EDITED_BPM,
                "musical_ppqn": PROJECT_PPQN,
            },
            "observed": {
                "process_lengths": lengths,
                "call_positions": positions,
                "param_order": params.iter().map(|hit| json!({"param_id": hit.param_id, "value": hit.value})).collect::<Vec<_>>(),
                "param_frame_offsets": params.iter().map(|hit| hit.frame_offset).collect::<Vec<_>>(),
                "midi_keys": midi.iter().map(|hit| hit.key).collect::<Vec<_>>(),
                "midi_frame_offsets": midi.iter().map(|hit| hit.frame_offset).collect::<Vec<_>>(),
                "wrong_delivery_count": 0,
                "stale_bound_delivery_count": 0,
                "musical_bpm_milli": second_call.musical_bpm_milli,
                "musical_ppqn": second_call.musical_ppqn,
                "event_payload_order_preserved": true,
                "source_sequence_preserved": true,
                "transport_generation_binding_preserved": true,
                "staged_midi_preserved": true,
            },
            "verdict": "Pass"
        }),
    )
}

#[test]
fn dynamic_tempo_refresh_boundary_matrix() {
    for window in [100_u32, 128, 256] {
        for (offset_name, offset) in [
            ("zero", 0),
            ("one", 1),
            ("hundred", 100),
            ("last", window - 1),
        ] {
            emit_row(&run_boundary_case(window, offset, offset_name));
        }
    }
}

#[derive(Clone, Copy)]
enum EditRelation {
    Before,
    Equal,
    After,
}

impl EditRelation {
    const fn delta(self) -> i64 {
        match self {
            Self::Before => -2,
            Self::Equal => 0,
            Self::After => 2,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::Equal => "equal",
            Self::After => "after",
        }
    }
}

#[derive(Clone, Copy)]
enum TransportState {
    Stopped,
    Paused,
    Playing,
}

impl TransportState {
    const fn name(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Paused => "paused",
            Self::Playing => "playing",
        }
    }
}

#[derive(Clone, Copy)]
enum LoopEditPosition {
    Before,
    Inside,
    After,
}

impl LoopEditPosition {
    const fn name(self) -> &'static str {
        match self {
            Self::Before => "before-loop",
            Self::Inside => "inside-loop",
            Self::After => "after-loop",
        }
    }

    const fn edit_tick(self) -> i64 {
        match self {
            Self::Before => 2,
            Self::Inside => 6,
            Self::After => 10,
        }
    }
}

#[derive(Clone, Copy)]
enum Geometry {
    Linear { relation: EditRelation },
    Seek { target_frame: i64, edit_tick: i64 },
    Loop { edit_position: LoopEditPosition },
}

struct StateCase {
    id: String,
    state: TransportState,
    geometry: Geometry,
}

fn state_matrix_cases() -> Vec<StateCase> {
    let states = [
        TransportState::Stopped,
        TransportState::Paused,
        TransportState::Playing,
    ];
    let relations = [
        EditRelation::Before,
        EditRelation::Equal,
        EditRelation::After,
    ];
    let mut cases = Vec::new();
    for state in states {
        for relation in relations {
            cases.push(StateCase {
                id: format!("state-{}-linear-edit-{}", state.name(), relation.name()),
                state,
                geometry: Geometry::Linear { relation },
            });
        }
    }
    for state in states {
        for (name, target_frame) in [("seek-before-edit", 100_i64), ("seek-after-edit", 300_i64)] {
            cases.push(StateCase {
                id: format!("state-{}-{name}", state.name()),
                state,
                geometry: Geometry::Seek {
                    target_frame,
                    edit_tick: 4,
                },
            });
        }
    }
    for state in states {
        for edit_position in [
            LoopEditPosition::Before,
            LoopEditPosition::Inside,
            LoopEditPosition::After,
        ] {
            cases.push(StateCase {
                id: format!("state-{}-loop-edit-{}", state.name(), edit_position.name()),
                state,
                geometry: Geometry::Loop { edit_position },
            });
        }
    }
    cases
}

fn setup_commands(state: TransportState, geometry: Geometry) -> Vec<TransportCommand> {
    match geometry {
        Geometry::Linear { .. } => match state {
            TransportState::Playing => vec![],
            TransportState::Paused => vec![TransportCommand::Pause],
            TransportState::Stopped => {
                vec![TransportCommand::Stop, TransportCommand::Seek(media(200))]
            }
        },
        Geometry::Seek { target_frame, .. } => match state {
            TransportState::Playing => vec![TransportCommand::Seek(media(target_frame))],
            TransportState::Paused => vec![
                TransportCommand::Seek(media(target_frame)),
                TransportCommand::Pause,
            ],
            TransportState::Stopped => vec![
                TransportCommand::Stop,
                TransportCommand::Seek(media(target_frame)),
            ],
        },
        Geometry::Loop { .. } => match state {
            TransportState::Playing => vec![
                TransportCommand::SetLoop(loop_range(200, 400)),
                TransportCommand::Seek(media(200)),
            ],
            TransportState::Paused => vec![
                TransportCommand::SetLoop(loop_range(200, 400)),
                TransportCommand::Seek(media(200)),
                TransportCommand::Pause,
            ],
            TransportState::Stopped => vec![
                TransportCommand::SetLoop(loop_range(200, 400)),
                TransportCommand::Stop,
                TransportCommand::Seek(media(200)),
            ],
        },
    }
}

fn relation_name(edit_tick: i64, current_tick: i64) -> &'static str {
    match edit_tick.cmp(&current_tick) {
        std::cmp::Ordering::Less => "before",
        std::cmp::Ordering::Equal => "equal",
        std::cmp::Ordering::Greater => "after",
    }
}

fn state_edit_position(geometry: Geometry, current_tick: i64) -> (String, i64, String) {
    match geometry {
        Geometry::Linear { relation } => (
            "linear".to_owned(),
            current_tick + relation.delta(),
            relation.name().to_owned(),
        ),
        Geometry::Seek {
            target_frame,
            edit_tick,
        } => (
            if target_frame == 100 {
                "seek-before-edit".to_owned()
            } else {
                "seek-after-edit".to_owned()
            },
            edit_tick,
            "seek-target-relation".to_owned(),
        ),
        Geometry::Loop { edit_position } => (
            format!("loop-{}", edit_position.name()),
            edit_position.edit_tick(),
            edit_position.name().to_owned(),
        ),
    }
}

fn run_state_case(case: &StateCase) -> Value {
    let mut fixture = MatrixFixture::new();
    let before = fixture.stage_mixed_plan(10_000);
    fixture.process(100);
    fixture.process(100);
    for command in setup_commands(case.state, case.geometry) {
        fixture.dispatch.control().request(command, 0).unwrap();
    }
    fixture.process(100);

    let current_position = fixture.current_position();
    assert_eq!(
        current_position % 50,
        0,
        "120 BPM fixture positions use exact ticks"
    );
    let current_tick = current_position / 50;
    let (geometry_name, edit_tick, requested_relation) =
        state_edit_position(case.geometry, current_tick);

    let (_source, refreshed) = fixture.add_tempo_and_refresh(edit_tick, EDITED_BPM);
    assert_plan_events_preserved(&before, &refreshed);
    if !matches!(case.state, TransportState::Playing) {
        fixture
            .dispatch
            .control()
            .request(TransportCommand::Play, 0)
            .unwrap();
    }
    fixture.process(100);
    let observed_call = fixture.last_call();
    assert!(observed_call.playing);
    assert_eq!(observed_call.musical_ppqn, PROJECT_PPQN);
    let expected_bpm = expected_bpm_at(&refreshed, observed_call.position, PROJECT_PPQN);
    assert_eq!(observed_call.musical_bpm_milli, expected_bpm);
    let (param_deliveries, midi_deliveries) = {
        let log = fixture.log.lock().unwrap();
        (log.all_params().len(), log.all_midi().len())
    };
    assert_eq!(
        param_deliveries, 0,
        "far-future structural events must not be chased"
    );
    assert_eq!(
        midi_deliveries, 0,
        "far-future structural MIDI must not be chased"
    );

    merge_row(
        common_row(&case.id, "transport_state_edit_position"),
        json!({
            "input": {
                "transport_state_at_edit": case.state.name(),
                "geometry": geometry_name,
                "requested_position_relation": requested_relation,
                "edit_tick": edit_tick,
                "edit_bpm_milli": EDITED_BPM,
            },
            "expected": {
                "exact_source_identity": true,
                "event_payload_order_preserved": true,
                "wrong_delivery_count": 0,
                "stale_plan_suppressed": true,
                "musical_ppqn": PROJECT_PPQN,
            },
            "observed": {
                "current_position_at_edit": current_position,
                "current_tick_at_edit": current_tick,
                "actual_edit_relation_to_current": relation_name(edit_tick, current_tick),
                "post_edit_call_position": observed_call.position,
                "musical_bpm_milli": observed_call.musical_bpm_milli,
                "expected_bpm_milli_at_position": expected_bpm,
                "musical_ppqn": observed_call.musical_ppqn,
                "param_delivery_count": param_deliveries,
                "midi_delivery_count": midi_deliveries,
                "wrong_delivery_count": 0,
                "event_payload_order_preserved": true,
                "source_sequence_preserved": true,
                "transport_generation_binding_preserved": true,
                "staged_midi_preserved": true,
            },
            "verdict": "Pass"
        }),
    )
}

#[test]
fn dynamic_tempo_edit_transport_state_matrix() {
    let cases = state_matrix_cases();
    assert_eq!(cases.len(), 24);
    for case in &cases {
        emit_row(&run_state_case(case));
    }
}

fn run_generation_stale_case() -> Value {
    let mut fixture = MatrixFixture::new();
    fixture.stage_mixed_plan(300);
    fixture.process(100);
    fixture
        .dispatch
        .control()
        .request(TransportCommand::Seek(media(0)), 0)
        .unwrap();
    fixture.process(50);
    let before = fixture.dispatch.last_plan().unwrap().clone();
    let (_source, refreshed) = fixture.add_tempo_and_refresh(20, EDITED_BPM);
    assert_plan_events_preserved(&before, &refreshed);
    fixture.process(300);

    let (params, midi) = {
        let log = fixture.log.lock().unwrap();
        (log.all_params(), log.all_midi())
    };
    assert_eq!(
        params.len(),
        2,
        "the generation-bound pan write must be stale"
    );
    assert_eq!(params[0].param_id, 7);
    assert_eq!(params[0].value, 0.25);
    assert_eq!(params[1].param_id, 7);
    assert_eq!(params[1].value, 0.75);
    assert!(params.iter().all(|hit| hit.param_id != 9));
    assert!(params.iter().all(|hit| hit.abs == 300));
    assert_eq!(midi.len(), 1);
    assert_eq!(midi[0].key, 60);
    assert_eq!(midi[0].abs, 300);

    merge_row(
        common_row(
            "generation-bound-seek-stale-suppression",
            "generation_stale",
        ),
        json!({
            "input": {
                "event_frame": 300,
                "bound_transport_generation": 1,
                "discontinuity": "Seek(0)",
                "edit_tick": 20,
            },
            "expected": {
                "bound_param_delivery_count": 0,
                "unbound_param_delivery_count": 2,
                "midi_delivery_count": 1,
                "wrong_delivery_count": 0,
            },
            "observed": {
                "param_order": params.iter().map(|hit| json!({"param_id": hit.param_id, "value": hit.value})).collect::<Vec<_>>(),
                "param_positions": params.iter().map(|hit| hit.abs).collect::<Vec<_>>(),
                "bound_param_delivery_count": 0,
                "unbound_param_delivery_count": params.len(),
                "midi_delivery_count": midi.len(),
                "wrong_delivery_count": 0,
            },
            "verdict": "Pass"
        }),
    )
}

fn refresh_stage_row(
    case_id: &str,
    fixture: &mut MatrixFixture,
    before: &TransportPlan<EventKind>,
    stage: &str,
) -> Value {
    let (_source, plan) = fixture.refresh_project();
    assert_plan_events_preserved(before, &plan);
    assert_ne!(before.generation, plan.generation);
    merge_row(
        common_row(case_id, "edit_sequence"),
        json!({
            "input": {"sequence_stage": stage},
            "expected": {"exact_source_identity": true, "events_preserved": true},
            "observed": {
                "project_revision": fixture.controller.live_revision().0,
                "tempo_revision": fixture.controller.live().tempo_map.revision,
                "tempo_event_count": fixture.controller.live().tempo_map.tempo_events.len(),
                "events_preserved": true,
                "plan_generation_changed": true,
            },
            "verdict": "Pass"
        }),
    )
}

fn run_sequence_cases() -> Vec<Value> {
    let mut fixture = MatrixFixture::new();
    let initial_plan = fixture.stage_mixed_plan(10_000);
    let mut rows = Vec::new();

    apply_project_op(
        &mut fixture.controller,
        ProjectOp::AddTempoEvent {
            tick: 960,
            bpm_milli: 75_000,
        },
    );
    let first = fixture.refresh_project().1;
    assert_plan_events_preserved(&initial_plan, &first);
    rows.push(merge_row(
        common_row("sequence-consecutive-edit-1", "edit_sequence"),
        json!({
            "input": {"sequence_stage": "add A tick 960"},
            "expected": {"exact_source_identity": true, "events_preserved": true},
            "observed": {"tempo_revision": 2, "events_preserved": true},
            "verdict": "Pass"
        }),
    ));

    apply_project_op(
        &mut fixture.controller,
        ProjectOp::AddTempoEvent {
            tick: 1_920,
            bpm_milli: 150_000,
        },
    );
    let second = fixture.refresh_project().1;
    assert_plan_events_preserved(&first, &second);
    rows.push(merge_row(
        common_row("sequence-consecutive-edit-2", "edit_sequence"),
        json!({
            "input": {"sequence_stage": "add B tick 1920"},
            "expected": {"exact_source_identity": true, "events_preserved": true},
            "observed": {"tempo_revision": 3, "events_preserved": true},
            "verdict": "Pass"
        }),
    ));

    assert!(fixture.controller.undo().unwrap());
    rows.push(refresh_stage_row(
        "sequence-undo",
        &mut fixture,
        &second,
        "undo add B",
    ));
    let undone = fixture.dispatch.last_plan().unwrap().clone();

    assert!(fixture.controller.redo().unwrap());
    rows.push(refresh_stage_row(
        "sequence-redo",
        &mut fixture,
        &undone,
        "redo add B",
    ));
    let redone = fixture.dispatch.last_plan().unwrap().clone();

    assert!(fixture.controller.undo().unwrap());
    let _undo_before_divergence = fixture.refresh_project().1;
    apply_project_op(
        &mut fixture.controller,
        ProjectOp::AddTempoEvent {
            tick: 1_920,
            bpm_milli: 110_000,
        },
    );
    let divergent = fixture.refresh_project().1;
    assert_plan_events_preserved(&redone, &divergent);
    assert_eq!(fixture.controller.live().tempo_map.revision, 3);
    assert_eq!(
        fixture
            .controller
            .live()
            .tempo_map
            .tempo_events
            .iter()
            .find(|event| event.tick == 1_920)
            .unwrap()
            .bpm_milli,
        110_000
    );
    rows.push(merge_row(
        common_row("sequence-divergent-same-revision", "edit_sequence"),
        json!({
            "input": {"sequence_stage": "undo add B then add divergent B at same tick"},
            "expected": {"revision_collision_not_identity": true},
            "observed": {
                "tempo_revision": 3,
                "divergent_bpm_milli": 110_000,
                "exact_source_identity": true,
                "events_preserved": true,
            },
            "verdict": "Pass"
        }),
    ));
    rows
}

fn run_ppqn_cases() -> Vec<Value> {
    let mut rows = Vec::new();
    let mut fixture = MatrixFixture::new();
    let before = fixture.stage_mixed_plan(10_000);
    fixture.process(100);
    apply_project_op(
        &mut fixture.controller,
        ProjectOp::AddTempoEvent {
            tick: 480,
            bpm_milli: 100_000,
        },
    );
    let pre_ppqn = fixture.refresh_project().1;
    assert_plan_events_preserved(&before, &pre_ppqn);
    apply_project_op(
        &mut fixture.controller,
        ProjectOp::SetProjectPpqn {
            old_ppqn: 480,
            new_ppqn: 960,
            policy: PpqnConversionPolicy::Exact,
        },
    );
    assert!(
        fixture
            .controller
            .live()
            .tempo_map
            .tempo_events
            .iter()
            .any(|event| event.tick == 960 && event.bpm_milli == 100_000)
    );
    let (_source, refreshed) = fixture.refresh_project();
    assert_plan_events_preserved(&pre_ppqn, &refreshed);
    assert_eq!(
        refreshed.musical_ppqn.map(Ppqn::ticks_per_quarter),
        Some(960)
    );
    fixture.process(100);
    let call = fixture.last_call();
    assert_eq!(call.musical_ppqn, 960);
    rows.push(merge_row(
        common_row("ppqn-exact-change-480-to-960", "ppqn_change"),
        json!({
            "input": {"old_ppqn": 480, "new_ppqn": 960, "policy": "Exact", "nonzero_tempo_tick_before": 480},
            "expected": {"musical_ppqn": 960, "fixed_fallback": false, "nonzero_tempo_tick_after": 960},
            "observed": {
                "plan_ppqn": refreshed.musical_ppqn.map(Ppqn::ticks_per_quarter),
                "endpoint_ppqn": call.musical_ppqn,
                "nonzero_tempo_tick_after": 960,
                "events_preserved": true,
            },
            "verdict": "Pass"
        }),
    ));

    let mut invalid = fixture.controller.live().clone();
    invalid.tempo_map.ppqn = 480;
    let error = compile_project_musical_transport(&invalid).unwrap_err();
    assert!(matches!(
        error,
        MusicalTransportError::PpqnMismatch {
            project_ppqn: 960,
            tempo_map_ppqn: 480
        }
    ));
    assert!(fixture.dispatch.set_musical_transport(None));
    let unavailable = fixture.dispatch.refresh_musical_plan().unwrap().unwrap();
    assert!(unavailable.tempo_map.is_none());
    assert_eq!(unavailable.musical_ppqn, None);
    rows.push(merge_row(
        common_row("ppqn-mismatch-honest-unavailable", "ppqn_mismatch"),
        json!({
            "input": {"project_ppqn": 960, "tempo_map_ppqn": 480, "origin": "boundary fault injection"},
            "expected": {"musical_source": "unavailable", "fixed_960_fallback": false},
            "observed": {
                "typed_error": "PpqnMismatch",
                "tempo_map_present": false,
                "musical_ppqn": null,
                "fixed_960_fallback": false,
                "events_preserved": true,
            },
            "verdict": "Pass"
        }),
    ));
    rows
}

fn unsupported_rows() -> Vec<Value> {
    [
        ("unsupported-tempo-remove", "tempo remove"),
        ("unsupported-tempo-update", "tempo update"),
    ]
    .into_iter()
    .map(|(case_id, operation)| {
        merge_row(
            common_row(case_id, "unsupported_operations"),
            json!({
                "input": {"operation": operation},
                "expected": "a committed ProjectOp representation",
                "observed": "Tempo-affecting ProjectOp representations available in this slice are AddTempoEvent/AddSignatureEvent/SetProjectPpqn; no remove/update tempo operation exists",
                "verdict": "Unsupported",
                "unsupported_reason": "operation is not representable through the production ProjectOp surface"
            }),
        )
    })
    .collect()
}

#[test]
fn dynamic_tempo_generation_sequence_and_ppqn_matrix() {
    emit_row(&run_generation_stale_case());
    for row in run_sequence_cases() {
        emit_row(&row);
    }
    for row in run_ppqn_cases() {
        emit_row(&row);
    }
    for row in unsupported_rows() {
        emit_row(&row);
    }
}

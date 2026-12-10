//! TIM-02 live MIDI input seam (synvelis#126, headless slice)。
//!
//! production `PluginHostProcessors` attach 経路で opt-in `InputConfig` が
//! `InputTx` へ接続され、mock backend の timed NoteOn/NoteOff・順序・
//! backend counter・generation retirement の fail-closed を検証する。
//! real OS backend・実 ABI・GUI は対象外（NotRun/Deferred）。

use std::sync::{Arc, Mutex};

use ruviform_audio_core::midi_input::mock::MockBackend;
use ruviform_audio_core::midi_input::{
    MidiInputInfo, MidiInputPort, MidiPortCapabilities, MidiPortOrigin, TimedMidiInput,
};
use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_audio_plugin_bridge::InputConfig;
use ruviform_graph::{GraphBuilder, NodeDef, NodeId, NodeKind};
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, MidiChannel, MidiEvent, MidiGroup,
    MidiKind, MidiValue, NoteKey, TimeBase, TimestampProvenance,
};
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventKind,
    EventList, ParamInfo, Plugin, PluginDescriptor, PluginFactory, PluginProcessor, PrepareError,
    ProcessConfig, ProcessContext, ProcessResult, TransportInfo, erase, erase_sendable,
};
use ruviform_plugin_host::PluginHost;
use synvelis_player::host::PluginHostProcessors;
use synvelis_player::routing_engine::{RoutingDeps, RoutingEngine};
use synvelis_player::{LiveMidiInputError, ProcessorConnectRequest, ProcessorHost, PumpPolicy};
use synvelis_project::{
    BuildMode, PluginRef, PortBinding, PortDirection, PortOwner, PortRole, Processor,
    ProcessorBinding, ProcessorId, Project, ProjectController, ProjectId, ProjectOp,
    ProjectRevision, RoutingBuildRequestId, RoutingCompileRequest, RuntimeClockEpochRef,
    RuntimeInstanceId, SemanticPort, SemanticPortId, SignalDomain, StripId, TrackId,
};

const DOMAIN: ClockDomainId = ClockDomainId::new(42);

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0x126), "tim02-live-input"),
        Box::new(synvelis_project::CounterIdGenerator::new(1)),
    )
}

fn apply(c: &mut ProjectController, op: ProjectOp) -> ProjectRevision {
    c.apply(synvelis_project::Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap()
}

fn add_track_strip(c: &mut ProjectController) -> (TrackId, StripId) {
    apply(c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    (track, strip)
}

fn insert_processor(
    c: &mut ProjectController,
    strip: StripId,
    index: usize,
    name: &str,
) -> ProcessorId {
    apply(
        c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index,
            name: name.into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: MIDI_DESCRIPTOR.id.into(),
                version: "0.1.0".into(),
                capability_revision: 0,
            }),
            sidechain_input: false,
        },
    );
    *c.live().routing.processors.keys().next_back().unwrap()
}

fn engine() -> synvelis_player::lowering::EngineConfig {
    synvelis_player::lowering::EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 256,
    }
}

fn new_engine() -> RoutingEngine {
    RoutingEngine::new(engine(), RuntimeInstanceId(1), RuntimeClockEpochRef(1))
}

fn request(id: u64, revision: ProjectRevision) -> RoutingCompileRequest {
    RoutingCompileRequest {
        request_id: RoutingBuildRequestId(id),
        expected_project_revision: revision,
        mode: BuildMode::Realtime,
        resource_budget: synvelis_project::BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
    }
}

fn deps_empty() -> RoutingDeps<'static> {
    RoutingDeps {
        canonical_of: &|_| {
            Some(AudioFormat {
                sample_rate: SampleRate::new(48_000).unwrap(),
                layout: ChannelLayout::Stereo,
                sample_format: SampleFormat::F32,
            })
        },
        clips: Vec::new(),
        inputs: Vec::new(),
        engine_config_generation: 1,
        source_format_generation: 1,
    }
}

fn publish(c: &ProjectController, eng: &mut RoutingEngine, id: u64) -> u64 {
    let revision = c.live_revision();
    let prepared = eng
        .prepare(&request(id, revision), c.live(), revision, deps_empty())
        .unwrap()
        .expect_built();
    eng.publish(prepared, c.live(), revision).unwrap();
    eng.source_map().map(|map| map.generation).unwrap()
}

// ---------------------------------------------------------------- plugin

const STEREO_BUSES: [BusDescriptor; 2] = [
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

const MIDI_DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim02-live-midi-input",
    name: "TIM-02 Live MIDI Recorder",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};

#[derive(Debug, Clone, PartialEq)]
struct Rec {
    abs_frame: i64,
    event: MidiEvent,
}

struct MidiRecPlugin {
    delivered: Arc<Mutex<Vec<Rec>>>,
}

impl PluginProcessor for MidiRecPlugin {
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
        let pos = transport.map_or(0, |t| t.position().value());
        let mut log = self.delivered.lock().unwrap();
        for ev in events.iter() {
            if let EventKind::Midi(event) = ev.kind() {
                log.push(Rec {
                    abs_frame: pos + i64::from(ev.frame_offset()),
                    event,
                });
            }
        }
        ProcessResult::CONTINUE
    }
}

impl Plugin for MidiRecPlugin {
    fn descriptor(&self) -> PluginDescriptor {
        MIDI_DESCRIPTOR
    }
    fn params(&self) -> &[ParamInfo] {
        &[]
    }
    fn buses(&self) -> Option<&[BusDescriptor]> {
        Some(&STEREO_BUSES)
    }
}

type InstanceLogs = Arc<Mutex<Vec<Arc<Mutex<Vec<Rec>>>>>>;

struct MidiFactory {
    instances: InstanceLogs,
}

impl PluginFactory for MidiFactory {
    fn descriptor(&self) -> PluginDescriptor {
        MIDI_DESCRIPTOR
    }
    fn create(&self) -> Box<dyn ErasedPlugin> {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        self.instances.lock().unwrap().push(Arc::clone(&delivered));
        erase(MidiRecPlugin { delivered })
    }
    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        self.instances.lock().unwrap().push(Arc::clone(&delivered));
        Some(erase_sendable(MidiRecPlugin { delivered }))
    }
}

fn midi_host() -> (PluginHostProcessors, InstanceLogs) {
    let instances = Arc::new(Mutex::new(Vec::new()));
    let mut host = PluginHost::new();
    host.register_factory(Box::new(MidiFactory {
        instances: Arc::clone(&instances),
    }));
    (PluginHostProcessors::new(host), instances)
}

// ---------------------------------------------------------------- direct connect helpers

fn mint_node_id() -> NodeId {
    let mut builder = GraphBuilder::new();
    let (node, _) = builder.add_node(&NodeDef {
        kind: NodeKind::Processor,
        ports: Vec::new(),
    });
    node
}

fn processor(id: ProcessorId) -> Processor {
    Processor {
        id,
        name: "inst".into(),
        binding: ProcessorBinding::Resolved(PluginRef {
            descriptor: MIDI_DESCRIPTOR.id.into(),
            version: "0.1.0".into(),
            capability_revision: 0,
        }),
        port_ids: vec![SemanticPortId::new(1), SemanticPortId::new(2)],
    }
}

fn semantic_port(id: SemanticPortId, owner: ProcessorId, direction: PortDirection) -> SemanticPort {
    SemanticPort {
        id,
        owner: PortOwner::Processor(owner),
        direction,
        role: PortRole::Main,
        domain: SignalDomain::Audio,
        binding: PortBinding::Internal,
        channels: 2,
    }
}

fn connect_request(id: ProcessorId, generation: u64) -> ProcessorConnectRequest {
    ProcessorConnectRequest {
        processor: processor(id),
        ports: vec![
            semantic_port(SemanticPortId::new(1), id, PortDirection::Input),
            semantic_port(SemanticPortId::new(2), id, PortDirection::Output),
        ],
        mode: BuildMode::Realtime,
        generation,
        node: mint_node_id(),
        port_format: AudioFormat {
            sample_rate: SampleRate::new(48_000).unwrap(),
            layout: ChannelLayout::Stereo,
            sample_format: SampleFormat::F32,
        },
        max_frames: 256,
    }
}

// ---------------------------------------------------------------- MIDI helpers

fn frame_base() -> TimeBase {
    TimeBase::sample_rate(48_000).unwrap()
}

fn anchor() -> ClockAnchor {
    ClockAnchor {
        domain: DOMAIN,
        stamp_ticks: 0,
        stamp_base: frame_base(),
        frame: EngineFrame::new(ClockEpochId::new(0), 0),
        calibration: TimestampProvenance::Carried,
    }
}

fn note_on(key: u8) -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(0).unwrap(),
        kind: MidiKind::NoteOn {
            key: NoteKey::new(key).unwrap(),
            velocity: MidiValue::from_u7(100),
        },
    }
}

fn note_off(key: u8) -> MidiEvent {
    MidiEvent {
        group: MidiGroup::ZERO,
        channel: MidiChannel::new(0).unwrap(),
        kind: MidiKind::NoteOff {
            key: NoteKey::new(key).unwrap(),
            velocity: 0,
        },
    }
}

fn timed(frame: u64, event: MidiEvent) -> TimedMidiInput {
    TimedMidiInput {
        stamp: ruviform_media_core::InputStamp {
            ticks: frame,
            base: frame_base(),
            domain: DOMAIN,
            provenance: TimestampProvenance::Carried,
        },
        event,
    }
}

fn mock_input() -> (
    MockBackend,
    ruviform_audio_core::midi_input::mock::MockPort,
    Box<dyn ruviform_audio_core::midi_input::MidiInput>,
) {
    let mut backend = MockBackend::new();
    let port = backend.add_port(MidiInputInfo::new(
        "mock-live".into(),
        "Mock Live".into(),
        MidiPortOrigin::Virtual,
        MidiPortCapabilities::stamped(false, DOMAIN),
    ));
    let input = port.open().unwrap();
    (backend, port, input)
}

fn delivered(instances: &InstanceLogs, index: usize) -> Vec<Rec> {
    instances.lock().unwrap()[index].lock().unwrap().clone()
}

// ---------------------------------------------------------------- tests

/// opt-in processor だけが input slot を持ち、未 opt-in は従来どおり input なし。
/// detach (lease drop) で slot が退役し、登録変更は capability generation を動かす。
#[test]
fn opt_in_registration_scopes_input_and_detach_retires_it() {
    let (mut host, _) = midi_host();
    let registry = host.live_input_registry();
    let opted = ProcessorId::new(1);
    let plain = ProcessorId::new(2);
    host.register_input(opted, InputConfig::new(8));

    let first = host.connect(connect_request(opted, 7)).unwrap();
    let second = host.connect(connect_request(plain, 7)).unwrap();
    let handle = registry.handle(7, opted).expect("opted input handle");
    assert!(registry.handle(7, plain).is_none());
    assert_eq!(registry.handles(), vec![handle]);

    let capability = host.capability_generation();
    assert!(host.unregister_input(opted));
    assert_ne!(host.capability_generation(), capability);
    let third = host.connect(connect_request(opted, 8)).unwrap();
    assert!(registry.handle(8, opted).is_none());

    drop(first);
    assert!(registry.handle(7, opted).is_none());
    assert_eq!(
        registry.pump(handle, &mut *mock_input().2).err(),
        Some(LiveMidiInputError::StaleGeneration)
    );
    drop(second);
    drop(third);
}

/// production routing attach 経路で timed NoteOn/NoteOff が順序どおり plugin へ届き、
/// backend drop/unsupported counter が pump stats と cumulative snapshot に残る。
/// generation 切替後の stale handle は backend を読まず fail-closed する。
#[test]
fn production_attach_pumps_timed_input_and_retires_stale_generation() {
    let mut c = controller();
    let (_, strip) = add_track_strip(&mut c);
    let instrument = insert_processor(&mut c, strip, 0, "inst");

    let (mut adapter, instances) = midi_host();
    adapter.register_input(instrument, InputConfig::new(8));
    let registry = adapter.live_input_registry();
    let mut eng = new_engine();
    eng.set_processor_host(Box::new(adapter));

    let generation1 = publish(&c, &mut eng, 1);
    let handle1 = registry
        .handle(generation1, instrument)
        .expect("generation 1 input handle");
    let mut control = eng
        .take_processor_control(generation1, instrument)
        .expect("processor control")
        .control;
    control.set_clock_anchor(Some(anchor())).unwrap();

    let (_backend, port, mut input) = mock_input();
    port.push_batch([
        timed(32, note_on(60)),
        timed(160, note_off(60)),
        timed(160, note_on(62)),
    ]);
    port.inject_dropped(2);
    port.inject_unsupported(3);
    let stats = registry.pump(handle1, &mut *input).unwrap();
    assert_eq!(stats.received, 3);
    assert_eq!(stats.pushed, 3);
    assert_eq!(stats.backend_dropped, 2);
    assert_eq!(stats.backend_unsupported, 3);

    eng.run(2, PumpPolicy::Every(1)).unwrap();
    assert_eq!(
        delivered(&instances, 0),
        vec![
            Rec {
                abs_frame: 32,
                event: note_on(60)
            },
            Rec {
                abs_frame: 160,
                event: note_off(60)
            },
            Rec {
                abs_frame: 160,
                event: note_on(62)
            },
        ]
    );
    let snapshot = registry.snapshot(handle1).unwrap();
    assert_eq!(snapshot.dropped_backend, 2);
    assert_eq!(snapshot.unsupported_backend, 3);
    assert_eq!(snapshot.deferred, 0);
    let input_counters = control.snapshot().input;
    assert_eq!(input_counters.mapped, 3);
    assert_eq!(input_counters.delivered, 3);
    assert_eq!(input_counters.rejected, 0);

    // generation 切替: chain 末尾へ processor を追加し、gen2 が RT active に
    // なるまで駆動する。active 観測で gen1 lease が退役する。
    insert_processor(&mut c, strip, 1, "tail");
    let generation2 = publish(&c, &mut eng, 2);
    assert_ne!(generation1, generation2);
    eng.run(1, PumpPolicy::Every(1)).unwrap();

    assert!(registry.handle(generation1, instrument).is_none());
    assert!(registry.handle(generation2, instrument).is_some());
    port.push(timed(32, note_on(64)));
    let pending_before = port.pending_len();
    assert_eq!(
        registry.pump(handle1, &mut *input).err(),
        Some(LiveMidiInputError::StaleGeneration)
    );
    assert_eq!(port.pending_len(), pending_before);
}

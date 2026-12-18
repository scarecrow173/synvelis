//! Live MIDI subscription and opt-in stage app acceptance (#126, #1133).
//!
//! production composition (`compose_routing_engine_with_live_inputs`) が
//! 明示 subscription を attach 前 registration・anchor publish・app-owned
//! non-RT pump へ接続することを、fake instrument と mock MIDI backendで
//! 検証する。実OS、GUI、MIDI 2.0、Take登録・保存は対象外。

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ruviform_audio_core::ChannelLayout;
use ruviform_audio_core::midi_input::mock::MockBackend;
use ruviform_audio_core::midi_input::{
    MidiInput, MidiInputInfo, MidiInputPort, MidiPortCapabilities, MidiPortOrigin, TimedMidiInput,
};
use ruviform_audio_plugin_bridge::InputConfig;
use ruviform_media_core::{
    ClockAnchor, ClockDomainId, ClockEpochId, EngineFrame, InputStamp, MidiChannel, MidiEvent,
    MidiGroup, MidiKind, MidiValue, NoteKey, TimeBase, TimestampProvenance,
};
use ruviform_media_reader::PrefetchConfig;
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventKind,
    EventList, ParamInfo, Plugin, PluginDescriptor, PluginFactory, PluginProcessor, PrepareError,
    ProcessConfig, ProcessContext, ProcessResult, TransportInfo, erase, erase_sendable,
};
use ruviform_ui::BackendReport;
use synvelis_app::{
    LiveMidiInput, ProductPlugin, SessionEngineConfig, SessionRoutingEngine, SynvelisApp,
    compose_routing_engine_with_live_inputs,
};
use synvelis_player::{LiveMidiInputError, PumpPolicy};
use synvelis_project::{
    BuildBudget, BuildMode, Command, PluginRef, ProcessorBinding, ProcessorId, ProjectController,
    ProjectOp, ProjectRevision, StripId, TrackId,
};

const DOMAIN: ClockDomainId = ClockDomainId::new(42);
static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "synvelis-tim02liveapp-{}-{}-{}",
        name,
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn apply(c: &mut ProjectController, op: ProjectOp) -> ProjectRevision {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap()
}

fn session_config(media_root: PathBuf) -> SessionEngineConfig {
    SessionEngineConfig {
        media_root,
        engine: synvelis_player::lowering::EngineConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: 256,
        },
        prefetch: PrefetchConfig {
            block_frames: 256,
            block_count: 8,
            channels: 2,
            sample_rate: 48_000,
        },
        budget: BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        mode: BuildMode::Realtime,
        runtime_instance: synvelis_project::RuntimeInstanceId(1),
        device_clock_epoch: synvelis_project::RuntimeClockEpochRef(1),
        engine_config_generation: 1,
    }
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
    id: "org.synvelis.test.tim02-live-midi-input-app",
    name: "TIM-02 Live MIDI App Recorder",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};

#[derive(Debug, Clone, PartialEq)]
struct Rec {
    frame_offset: i64,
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
        let _ = transport;
        let mut log = self.delivered.lock().unwrap();
        for ev in events.iter() {
            if let EventKind::Midi(event) = ev.kind() {
                log.push(Rec {
                    frame_offset: i64::from(ev.frame_offset()),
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

fn delivered(instances: &InstanceLogs, index: usize) -> Vec<Rec> {
    instances.lock().unwrap()[index].lock().unwrap().clone()
}

// ---------------------------------------------------------------- MIDI input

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
        stamp: InputStamp {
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
    Box<dyn MidiInput>,
) {
    let mut backend = MockBackend::new();
    let port = backend.add_port(MidiInputInfo::new(
        "mock-live-app".into(),
        "Mock Live App".into(),
        MidiPortOrigin::Virtual,
        MidiPortCapabilities::stamped(false, DOMAIN),
    ));
    let input = port.open().unwrap();
    (backend, port, input)
}

// ---------------------------------------------------------------- fixture

struct Fixture {
    app: SynvelisApp,
    engine: SessionRoutingEngine,
    instrument: ProcessorId,
    lane: synvelis_project::LaneId,
    reads: Rc<Cell<usize>>,
    plain: ProcessorId,
    strip: StripId,
    instances: InstanceLogs,
    port: ruviform_audio_core::midi_input::mock::MockPort,
}

/// production composition 経路の fixture。subscription backend は caller が
/// 明示注入し、composition は OS port を列挙・open しない。project revision
/// notificationで publish/attach/sync を駆動する。
struct CountReads {
    inner: Box<dyn MidiInput>,
    count: Rc<Cell<usize>>,
}
impl MidiInput for CountReads {
    fn read(
        &mut self,
        out: &mut Vec<TimedMidiInput>,
        max_events: usize,
    ) -> ruviform_audio_core::device::DeviceResult<ruviform_audio_core::midi_input::MidiReadStats>
    {
        self.count.set(self.count.get() + 1);
        self.inner.read(out, max_events)
    }
    fn close(&mut self) {
        self.inner.close();
    }
}
fn fixture() -> Fixture {
    fixture_at(anchor())
}
fn fixture_at(clock: ClockAnchor) -> Fixture {
    let root = scratch("composition");
    fs::create_dir_all(root.join("media")).unwrap();
    let mut app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".into()));
    let (lane, strip, instrument, plain) = {
        let c = app.workspace_mut().session_mut().controller_mut();
        let (track, strip) = add_track_strip(c);
        apply(c, ProjectOp::AddLane { track_id: track });
        let lane = *c.live().lanes.keys().next_back().unwrap();
        let instrument = insert_processor(c, strip, 0, "instrument");
        let plain = insert_processor(c, strip, 1, "plain");
        (lane, strip, instrument, plain)
    };
    let (_backend, port, input) = mock_input();
    let reads = Rc::new(Cell::new(0));
    let input = Box::new(CountReads {
        inner: input,
        count: Rc::clone(&reads),
    });
    let mut subscriptions = BTreeMap::new();
    subscriptions.insert(
        instrument,
        LiveMidiInput::new(input, InputConfig::new(8), clock),
    );
    let instances = Arc::new(Mutex::new(Vec::new()));
    let engine = compose_routing_engine_with_live_inputs(
        &mut app,
        session_config(root.join("media")),
        vec![ProductPlugin {
            factory: Box::new(MidiFactory {
                instances: Arc::clone(&instances),
            }),
            params: Vec::new(),
        }],
        subscriptions,
    );
    let revision = app.workspace().session().revision();
    app.workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "tim02-live-app".into(),
            },
            revision,
        )
        .unwrap();
    Fixture {
        app,
        engine,
        instrument,
        lane,
        reads,
        plain,
        strip,
        instances,
        port,
    }
}

/// generation1 での配線・non-RT pump・順序配送・backend counterを検証する。
fn assert_first_generation_delivery(
    fx: &mut Fixture,
    generation1: u64,
) -> synvelis_player::LiveMidiInputHandle {
    let handle1 = fx
        .app
        .live_midi_input_handle(generation1, fx.instrument)
        .expect("subscribed processor has a generation-scoped input handle");
    assert!(
        fx.app
            .live_midi_input_handle(generation1, fx.plain)
            .is_none(),
        "unsubscribed processor is not wired"
    );

    fx.port.push_batch([
        timed(288, note_on(60)),
        timed(416, note_off(60)),
        timed(416, note_on(62)),
    ]);
    fx.port.inject_dropped(2);
    fx.port.inject_unsupported(3);

    // RT callback は backend subscription を読まない。最初の block 実行後も
    // mock queue と plugin delivery は untouched でなければならない。
    fx.engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(fx.port.pending_len(), 3);
    assert_eq!(delivered(&fx.instances, 0), Vec::<Rec>::new());

    fx.app.ui_pump();
    let status = fx
        .app
        .live_midi_input_status(fx.instrument)
        .expect("subscription status");
    assert!(status.wired);
    assert_eq!(status.attempted, 1);
    assert_eq!(status.succeeded, 1);
    let pump_stats = status
        .last_pump
        .expect("ui_pump recorded a live-input pump")
        .expect("first pump succeeds");
    assert_eq!(pump_stats.received, 3);
    assert_eq!(pump_stats.pushed, 3);
    assert_eq!(pump_stats.deferred, 0);
    assert_eq!(pump_stats.backend_dropped, 2);
    assert_eq!(pump_stats.backend_unsupported, 3);
    assert_eq!(fx.port.pending_len(), 0);

    fx.engine.run(2, PumpPolicy::Every(1)).unwrap();
    assert_eq!(
        delivered(&fx.instances, 0),
        vec![
            Rec {
                frame_offset: 32,
                event: note_on(60),
            },
            Rec {
                frame_offset: 160,
                event: note_off(60),
            },
            Rec {
                frame_offset: 160,
                event: note_on(62),
            },
        ]
    );
    let status = fx
        .app
        .live_midi_input_status(fx.instrument)
        .expect("subscription status after delivery");
    let snapshot = status.snapshot.expect("cumulative input snapshot");
    assert_eq!(snapshot.dropped_backend, 2);
    assert_eq!(snapshot.unsupported_backend, 3);
    assert_eq!(snapshot.deferred, 0);
    handle1
}

/// generation 切替で旧 handle が backend を読まず fail-closed し、
/// 未 subscription processor が新 generationでも非配線のままであることを検証する。
fn assert_generation_switch_fail_closed(
    fx: &mut Fixture,
    generation1: u64,
    handle1: synvelis_player::LiveMidiInputHandle,
) {
    let revision = fx.app.workspace().session().revision();
    fx.app
        .workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::InsertProcessor {
                strip_id: fx.strip,
                index: 2,
                name: "tail".into(),
                binding: ProcessorBinding::Resolved(PluginRef {
                    descriptor: MIDI_DESCRIPTOR.id.into(),
                    version: "0.1.0".into(),
                    capability_revision: 0,
                }),
                sidechain_input: false,
            },
            revision,
        )
        .unwrap();
    let generation2 = fx
        .engine
        .control_generation()
        .expect("control surface attached for generation 2");
    assert_ne!(generation1, generation2);
    fx.engine.run(1, PumpPolicy::Every(1)).unwrap();

    assert!(
        fx.app
            .live_midi_input_handle(generation1, fx.instrument)
            .is_none(),
        "retired generation no longer vends a handle"
    );
    assert!(
        fx.app
            .live_midi_input_handle(generation2, fx.instrument)
            .is_some(),
        "current generation re-mints the subscribed input"
    );
    assert!(
        fx.app
            .live_midi_input_handle(generation2, fx.plain)
            .is_none(),
        "unsubscribed processor stays unwired across generations"
    );

    fx.port.push(timed(1_024, note_on(64)));
    let pending_before = fx.port.pending_len();
    assert_eq!(
        fx.app
            .pump_live_midi_input_handle_for_test(fx.instrument, handle1)
            .err(),
        Some(LiveMidiInputError::StaleGeneration)
    );
    assert_eq!(fx.port.pending_len(), pending_before);
}

/// production composition が live input subscription を配線し、app の
/// non-RT `ui_pump` だけが backend を drain する。timed NoteOn/NoteOff の
/// 順序、backend counter、未 subscription processor の非配線、generation
/// 切替後の stale fail-closedを一つの deterministic traceで確認する。
#[test]
fn production_composition_drives_live_input_and_retires_stale_generation() {
    let mut fx = fixture();
    assert_eq!(fx.app.live_midi_input_subscription_count(), 1);
    let capabilities = fx.app.capabilities();
    assert_eq!(capabilities["midi"]["live_input"]["state"], "available");
    assert_eq!(capabilities["midi"]["live_input"]["subscriptions"], 1);
    assert_eq!(capabilities["midi"]["live_input"]["pump"], "non_rt_ui_pump");
    assert_eq!(capabilities["midi"]["live_input"]["os_backend"], "not_run");
    let generation1 = fx
        .engine
        .control_generation()
        .expect("control surface attached by production rebuild");
    let handle1 = assert_first_generation_delivery(&mut fx, generation1);
    assert_generation_switch_fail_closed(&mut fx, generation1, handle1);
}

fn punch(fx: &Fixture, capacity: usize) -> synvelis_app::midi_input::MidiPunch {
    use synvelis_project::MusicalTick;
    synvelis_app::midi_input::MidiPunch {
        lane: fx.lane,
        transport_start: MusicalTick::new(-1),
        punch_in: MusicalTick::new(0),
        punch_out: MusicalTick::new(2),
        engine_origin: EngineFrame::new(ClockEpochId::new(0), 256),
        capacity,
    }
}

#[test]
fn app_pump_records_native_stamp_order_once_without_changing_monitor_or_project() {
    let mut clock = anchor();
    clock.stamp_base = TimeBase::sample_rate(96_000).unwrap();
    let mut fx = fixture_at(clock);
    let original = fx.app.workspace().session().controller().live().clone();
    let rev = fx.app.workspace().session().revision();
    fx.engine.run(1, PumpPolicy::Every(1)).unwrap();
    let arm = punch(&fx, 4);
    fx.app.start_live_midi_stage(fx.instrument, arm).unwrap();
    assert_eq!(
        fx.app
            .start_live_midi_stage(fx.instrument, arm)
            .unwrap_err(),
        synvelis_app::midi_input::MidiStageError::Busy
    );
    let mut zero = note_on(64);
    zero.kind = MidiKind::NoteOn {
        key: NoteKey::new(64).unwrap(),
        velocity: 0,
    };
    let cc = MidiEvent {
        kind: MidiKind::ControlChange {
            controller: ruviform_media_core::MidiController::new(64).unwrap(),
            value: MidiValue::from_u7(127),
        },
        ..zero
    };
    let bend = MidiEvent {
        kind: MidiKind::PitchBend { value: 7 },
        ..zero
    };
    // 48k engine / 96k native stamp. Project default 960 PPQN at
    // 120 BPM = 25 frames/tick. Pre-roll of one tick: gate [25,75).
    let events = [
        (560, zero),
        (562, zero),
        (563, cc),
        (563, cc),
        (660, bend),
        (662, note_off(64)),
    ]
    .map(|(ticks, event)| TimedMidiInput {
        event,
        stamp: InputStamp {
            ticks,
            base: clock.stamp_base,
            domain: DOMAIN,
            provenance: TimestampProvenance::Carried,
        },
    });
    fx.port.push_batch(events);
    assert_eq!(fx.reads.get(), 0);
    fx.app.ui_pump();
    assert_eq!(fx.reads.get(), 1);
    let recorded = fx.app.stop_live_midi_stage().unwrap();
    assert_eq!(recorded.anchor, clock);
    assert_eq!(recorded.punch.lane, fx.lane);
    assert_eq!(recorded.frame_base, frame_base());
    assert_eq!(fx.reads.get(), 1);
    assert_eq!(recorded.outside_gate, 2);
    assert_eq!(
        recorded
            .events
            .iter()
            .map(|v| (v.ordinal, v.original, v.session.value()))
            .collect::<Vec<_>>(),
        vec![
            (1, events[1], 25),
            (2, events[2], 26),
            (3, events[3], 26),
            (4, events[4], 74)
        ]
    );
    fx.engine.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(
        delivered(&fx.instances, 0)
            .iter()
            .map(|v| (v.frame_offset, v.event))
            .collect::<Vec<_>>(),
        vec![
            (24, zero),
            (25, zero),
            (26, cc),
            (26, cc),
            (74, bend),
            (75, note_off(64))
        ]
    );
    assert_eq!(fx.app.workspace().session().controller().live(), &original);
    assert_eq!(fx.app.workspace().session().revision(), rev);
}

#[test]
fn partial_input_never_seals_after_loss_overflow_or_project_change() {
    use synvelis_app::midi_input::MidiStageError;
    let mut fx = fixture();
    let arm = punch(&fx, 1);
    fx.app.ui_pump();
    assert_eq!(
        fx.app.stop_live_midi_stage().unwrap_err(),
        MidiStageError::NotStarted
    );
    assert_eq!(
        fx.app.start_live_midi_stage(fx.plain, arm).unwrap_err(),
        MidiStageError::Stale
    );
    fx.app.start_live_midi_stage(fx.instrument, arm).unwrap();
    fx.app.ui_pump();
    assert_eq!(fx.app.stop_live_midi_stage().unwrap().events, []);
    for reason in [
        MidiStageError::Dropped,
        MidiStageError::Unsupported,
        MidiStageError::Capacity,
        MidiStageError::Reversed,
        MidiStageError::ReadFailed,
        MidiStageError::Clock(ruviform_media_core::MapRejection::UnmappedDomain),
    ] {
        fx.app.start_live_midi_stage(fx.instrument, arm).unwrap();
        let a = timed(291, note_on(69));
        fx.port.push(a);
        match reason {
            MidiStageError::Dropped => fx.port.inject_dropped(1),
            MidiStageError::Unsupported => fx.port.inject_unsupported(1),
            MidiStageError::Capacity => fx.port.push(a),
            MidiStageError::Reversed => fx.port.push(timed(289, note_off(69))),
            MidiStageError::ReadFailed => fx
                .port
                .fail_next_read(ruviform_audio_core::device::DeviceError::DeviceBusy),
            MidiStageError::Clock(_) => {
                let mut b = a;
                b.stamp.domain = ClockDomainId::UNKNOWN;
                fx.port.push(b);
            }
            _ => unreachable!(),
        }
        fx.app.ui_pump();
        assert_eq!(fx.app.stop_live_midi_stage().unwrap_err(), reason);
        // Drain pending monitor traffic without reopening the recording stage.
        fx.app.ui_pump();
        fx.engine.run(1, PumpPolicy::Every(1)).unwrap();
    }
    fx.app.start_live_midi_stage(fx.instrument, arm).unwrap();
    let revision = fx.app.workspace().session().revision();
    fx.app
        .workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "changed".into(),
            },
            revision,
        )
        .unwrap();
    assert_eq!(
        fx.app.stop_live_midi_stage().unwrap_err(),
        MidiStageError::Stale
    );
}

#[test]
fn deferred_monitor_prefix_is_not_recorded_on_second_read() {
    let mut fx = fixture();
    let arm = punch(&fx, 11);
    fx.app.start_live_midi_stage(fx.instrument, arm).unwrap();
    let events: Vec<_> = (0u8..11).map(|i| timed(291, note_on(40 + i))).collect();
    fx.port.push_batch(events[..10].iter().copied());
    fx.app.ui_pump();
    let first = fx
        .app
        .live_midi_input_status(fx.instrument)
        .unwrap()
        .last_pump
        .unwrap()
        .unwrap();
    assert_eq!(first.received, 10);
    assert!(
        first.deferred > 0,
        "fixture must leave a prefix in the bridge's staging buffer"
    );
    fx.port.push(events[10]);
    fx.app.ui_pump();
    assert_eq!(fx.reads.get(), 2);
    let recorded = fx.app.stop_live_midi_stage().unwrap();
    assert_eq!(
        recorded
            .events
            .iter()
            .map(|e| e.original)
            .collect::<Vec<_>>(),
        events
    );
    assert_eq!(recorded.events.last().unwrap().ordinal, 10);
}

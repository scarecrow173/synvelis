//! TIM-02 MIDI transport matrix (issue #126, headless slice) —
//! app-owned `control_apply_transport` drives Play/Pause/Stop/Seek
//! and loop state for staged MIDI clips while a fake instrument's
//! `EventList` records ordering, release, chase, and hanging-voice
//! evidence in the position domain.
//!
//! MIDI staging must install content only: transport ownership stays
//! with the explicit app control surface. Real OS MIDI backends,
//! offline rendering, GUI hosting, and MIDI 2.0 stay outside this
//! slice (`NotRun`/`Unsupported` as applicable).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use synvelis_app::engine::{MidiClipDelivery, MidiClipEvidence, TransportApplicationCommand};
use synvelis_app::{SessionEngineConfig, SessionRoutingEngine, SynvelisApp};
use synvelis_player::driver::PumpPolicy;
use synvelis_player::host::{BoundaryDeclaration, PluginHostProcessors};
use synvelis_project::{
    BeatPoint, BuildBudget, BuildMode, ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command,
    LaneId, MusicalDuration, MusicalTick, PlaybackMapping, PluginRef, ProcessorBinding,
    ProcessorId, ProjectController, ProjectOp, ProjectRevision, SmfFormat, SourceFrame, SourceId,
    SourceRange, StripId, TimeAnchor, TrackId, parse_smf,
};

use ruviform_audio_core::ChannelLayout;
use ruviform_media_reader::PrefetchConfig;
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventKind,
    EventList, ParamFlags, ParamInfo, Plugin, PluginDescriptor, PluginFactory, PluginProcessor,
    PrepareError, ProcessConfig, ProcessContext, ProcessResult, TransportInfo, erase,
    erase_sendable,
};
use ruviform_plugin_host::PluginHost;
use ruviform_ui::BackendReport;
use synvelis_player::process_boundary::TimingPrecision;

use ruviform_media_core::{
    InBlockTransportSupport, MidiEvent, MidiKind, MidiValue, ScheduleBudget, TransportStatus,
};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-tim02del-{}-{}-{}",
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

// ---------- fake instrument plugin (EventKind::Midi recorder) ----------

/// One delivered MIDI event at its position-domain frame — the log
/// proves the staged clip events reached the chain-head node's
/// `EventList` at their compiled engine frames.
#[derive(Debug, Clone, PartialEq)]
struct Rec {
    abs_frame: i64,
    event: MidiEvent,
}

type InstanceLog = Arc<Mutex<Vec<Arc<Mutex<Vec<Rec>>>>>>;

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

const INSTRUMENT_DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim02del-instrument",
    name: "TIM-02 Delivery Instrument",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};

const INSTRUMENT_PARAMS: [ParamInfo; 1] = [ParamInfo {
    id: ruviform_plugin_core::ParamId(3),
    name: "Cut",
    unit: "",
    min_value: 0.0,
    max_value: 1.0,
    default_value: 0.0,
    flags: ParamFlags::AUTOMATABLE,
}];

struct InstrumentPlugin {
    delivered: Arc<Mutex<Vec<Rec>>>,
}

impl PluginProcessor for InstrumentPlugin {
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

impl Plugin for InstrumentPlugin {
    fn descriptor(&self) -> PluginDescriptor {
        INSTRUMENT_DESCRIPTOR
    }
    fn params(&self) -> &[ParamInfo] {
        &INSTRUMENT_PARAMS
    }
    fn buses(&self) -> Option<&[BusDescriptor]> {
        Some(&STEREO_BUSES)
    }
}

struct InstrumentFactory {
    instances: InstanceLog,
}

impl PluginFactory for InstrumentFactory {
    fn descriptor(&self) -> PluginDescriptor {
        INSTRUMENT_DESCRIPTOR
    }
    fn create(&self) -> Box<dyn ErasedPlugin> {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        self.instances.lock().unwrap().push(Arc::clone(&delivered));
        erase(InstrumentPlugin { delivered })
    }
    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        self.instances.lock().unwrap().push(Arc::clone(&delivered));
        Some(erase_sendable(InstrumentPlugin { delivered }))
    }
}

fn instrument_host() -> (PluginHostProcessors, InstanceLog) {
    let instances = Arc::new(Mutex::new(Vec::new()));
    let mut host = PluginHost::new();
    host.register_factory(Box::new(InstrumentFactory {
        instances: Arc::clone(&instances),
    }));
    (PluginHostProcessors::new(host), instances)
}

fn delivered(log: &InstanceLog, instance: usize) -> Vec<Rec> {
    log.lock().unwrap()[instance].lock().unwrap().clone()
}

// ---------- SMF wire bytes (division 960 == project PPQN) ----------

fn vlq(mut n: u64) -> Vec<u8> {
    let mut out = vec![(n & 0x7F) as u8];
    n >>= 7;
    while n > 0 {
        out.push(((n & 0x7F) as u8) | 0x80);
        n >>= 7;
    }
    out.reverse();
    out
}

fn ev(delta: u64, bytes: &[u8]) -> Vec<u8> {
    let mut v = vlq(delta);
    v.extend_from_slice(bytes);
    v
}

fn note_on(ch: u8, key: u8, vel: u8) -> Vec<u8> {
    vec![0x90 | ch, key, vel]
}

fn note_off(ch: u8, key: u8, vel: u8) -> Vec<u8> {
    vec![0x80 | ch, key, vel]
}

fn tempo(us_per_quarter: u32) -> Vec<u8> {
    let mut v = vec![0xFF, 0x51, 0x03];
    v.extend_from_slice(&us_per_quarter.to_be_bytes()[1..]);
    v
}

fn eot() -> Vec<u8> {
    vec![0xFF, 0x2F, 0x00]
}

fn mtrk(events: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::new();
    for e in events {
        body.extend_from_slice(e);
    }
    let mut v = b"MTrk".to_vec();
    v.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    v.extend_from_slice(&body);
    v
}

/// Format 0, division 960, tempo `500_000` µs/q — at 48 kHz one tick
/// maps to exactly 25 engine frames, so `note_off` at tick 96 lands
/// on frame `2_400` and every compiled frame stays a whole number.
fn note_smf(key: u8, note_ticks: u64) -> Vec<u8> {
    let mut bytes = b"MThd".to_vec();
    bytes.extend_from_slice(&6u32.to_be_bytes());
    bytes.extend_from_slice(&0u16.to_be_bytes());
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&960u16.to_be_bytes());
    bytes.extend_from_slice(&mtrk(&[
        ev(0, &tempo(500_000)),
        ev(0, &note_on(0, key, 100)),
        ev(note_ticks, &note_off(0, key, 64)),
        ev(96, &eot()),
    ]));
    bytes
}

fn cc(ch: u8, controller: u8, value: u8) -> Vec<u8> {
    vec![0xB0 | ch, controller, value]
}

/// Format-0 SMF with absolute-tick channel events. The stable sort
/// keeps same-tick wire order; import/comp ordering is what the
/// assertions observe downstream, never this helper's input order.
fn smf_events(events: &[(u64, Vec<u8>)]) -> Vec<u8> {
    let mut ordered: Vec<(u64, Vec<u8>)> = events.to_vec();
    ordered.sort_by_key(|(tick, _)| *tick);
    let mut body = vec![ev(0, &tempo(500_000))];
    let mut previous = 0_u64;
    for (tick, bytes) in &ordered {
        body.push(ev(tick - previous, bytes));
        previous = *tick;
    }
    body.push(ev(1, &eot()));
    let mut bytes = b"MThd".to_vec();
    bytes.extend_from_slice(&6u32.to_be_bytes());
    bytes.extend_from_slice(&0u16.to_be_bytes());
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&960u16.to_be_bytes());
    bytes.extend_from_slice(&mtrk(&body));
    bytes
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Ev {
    On(u8),
    Off(u8),
    Cc(u8, u8),
}

fn simplify(rec: &Rec) -> Ev {
    match rec.event.kind {
        MidiKind::NoteOn { key, .. } => Ev::On(key.get()),
        MidiKind::NoteOff { key, .. } => Ev::Off(key.get()),
        MidiKind::ControlChange { controller, value } => {
            Ev::Cc(controller.get(), MidiValue::as_u7(value))
        }
        _ => unreachable!("the fixture records channel voice events only"),
    }
}

fn events_at(log: &[Rec], frame: i64) -> Vec<Ev> {
    log.iter()
        .filter(|rec| rec.abs_frame == frame)
        .map(simplify)
        .collect()
}

fn count_event(log: &[Rec], frame: i64, event: Ev) -> usize {
    log.iter()
        .filter(|rec| rec.abs_frame == frame && simplify(rec) == event)
        .count()
}

fn count_kind(log: &[Rec], event: Ev) -> usize {
    log.iter().filter(|rec| simplify(rec) == event).count()
}

fn beat(num: i64, den: u32) -> BeatPoint {
    BeatPoint::new(num, den).unwrap()
}

// ---------- fixture ----------

struct Fixture {
    app: SynvelisApp,
    engine: SessionRoutingEngine,
    instances: Option<InstanceLog>,
}

fn fixture(name: &str) -> Fixture {
    let root = scratch(name);
    let app = SynvelisApp::new(BackendReport::available("gpui", "test-0.1".into()));
    let engine = SessionRoutingEngine::new(session_config(root.join("media")));
    Fixture {
        app,
        engine,
        instances: None,
    }
}

fn controller(f: &mut Fixture) -> &mut ProjectController {
    f.app.workspace_mut().session_mut().controller_mut()
}

/// Import `bytes` as a project MIDI source via the same op the
/// `syn.project.import_smf` service applies.
fn import_midi(f: &mut Fixture, bytes: &[u8]) -> SourceId {
    let document = parse_smf(bytes).unwrap();
    assert_eq!(document.format, SmfFormat::Format0);
    assert_eq!(document.division, 960);
    let c = controller(f);
    apply(c, ProjectOp::ImportMidiSmf { document });
    *c.live().midi_sources.keys().next_back().unwrap()
}

/// Track + strip + lane — the chain-head resolution path needs the
/// strip's chain bound to the clip's track.
fn add_track_strip(f: &mut Fixture) -> (TrackId, StripId, LaneId) {
    let c = controller(f);
    apply(c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: track });
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    apply(c, ProjectOp::AddLane { track_id: track });
    let lane = *c.live().tracks[&track].lane_ids.last().unwrap();
    (track, strip, lane)
}

/// One MIDI clip on `lane` at musical tick `start` spanning `ticks`
/// — the same musical placement `tim02_smf_app` uses (division ==
/// project PPQN keeps the 1:1 comp contract exact).
fn add_midi_clip(
    f: &mut Fixture,
    lane: LaneId,
    source: SourceId,
    start: u64,
    ticks: u64,
) -> ClipId {
    let c = controller(f);
    apply(
        c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: ClipPlacement {
                anchor: TimeAnchor::Musical(MusicalTick::new(i64::try_from(start).unwrap())),
                extent: ClipExtent::Musical(
                    MusicalDuration::new(i64::try_from(ticks).unwrap()).unwrap(),
                ),
            },
            playback: ClipPlayback {
                source_region: SourceRange::try_new(
                    SourceFrame::ZERO,
                    SourceFrame::new(i64::try_from(ticks).unwrap()).unwrap(),
                )
                .unwrap(),
                mapping: PlaybackMapping::Natural,
            },
        },
    );
    *c.live().clips.keys().next_back().unwrap()
}

/// Insert the fake instrument at the strip's chain head — index 0
/// is the only position `instrument_node_for_clip` resolves.
fn insert_instrument(f: &mut Fixture, strip: StripId) -> ProcessorId {
    let c = controller(f);
    apply(
        c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "instrument".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: INSTRUMENT_DESCRIPTOR.id.into(),
                version: "0.1.0".into(),
                capability_revision: 0,
            }),
            sidechain_input: false,
        },
    );
    *c.live().routing.processors.keys().next_back().unwrap()
}

/// Attach the engine and push a no-op revision so the notification
/// drives plan → prepare → publish → attach/sync → MIDI staging.
fn attach_and_rebuild(f: &mut Fixture) {
    f.app.attach_routing_engine(f.engine.clone());
    let rev = f.app.workspace().session().revision();
    f.app
        .workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::SetProjectName {
                name: "tim02del".into(),
            },
            rev,
        )
        .unwrap();
}

fn evidence(f: &Fixture) -> Vec<MidiClipEvidence> {
    f.engine.midi_clip_evidence()
}

/// Bind the instrument host with a frame-accurate process-boundary
/// declaration for `processor` — the production transport seam
/// (`control_apply_transport`) stages only through that session.
fn bind_instrument_host_with_boundary(f: &mut Fixture, processor: ProcessorId) {
    let (mut processors, instances) = instrument_host();
    processors.register_params(INSTRUMENT_DESCRIPTOR.id, INSTRUMENT_PARAMS.to_vec());
    processors.register_boundary(
        processor,
        BoundaryDeclaration {
            precision: TimingPrecision::FrameAccurateEvents,
            in_block: InBlockTransportSupport::Unknown,
            consent: None,
            budget: ScheduleBudget::new(64, 256, 16, 4096),
        },
    );
    let cell = processors.param_catalog_cell();
    f.engine.set_processor_host(Box::new(processors));
    f.engine.set_param_catalog(cell);
    f.instances = Some(instances);
}

/// Build the one-instrument/one-clip transport fixture and stage its
/// MIDI content through the production rebuild path.
fn transport_fixture(name: &str, smf: &[u8], clip_ticks: u64) -> (Fixture, ProcessorId) {
    let mut f = fixture(name);
    let source = import_midi(&mut f, smf);
    let (_track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    add_midi_clip(&mut f, lane, source, 0, clip_ticks);
    bind_instrument_host_with_boundary(&mut f, processor);
    attach_and_rebuild(&mut f);

    let entries = evidence(&f);
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].delivery, MidiClipDelivery::Staged(processor));
    assert_eq!(entries[0].error, None);
    (f, processor)
}

fn apply_transport(f: &Fixture, processor: ProcessorId, commands: &[TransportApplicationCommand]) {
    f.engine
        .control_apply_transport(
            f.app.workspace().session().controller().live(),
            processor,
            commands,
            None,
        )
        .unwrap();
}

fn transport_status(f: &Fixture, processor: ProcessorId) -> Option<TransportStatus> {
    f.engine
        .with_control_dispatch(|dispatch| {
            dispatch
                .last_observed_span(processor)
                .map(|span| span.ctx.status)
        })
        .flatten()
}

// ===========================================================================
// transport ownership boundary
// ===========================================================================

/// Staging a MIDI clip is content installation, not playback
/// authorization. Before the app explicitly applies `Play`, the
/// instrument must observe no events; after the production transport
/// seam applies `Play`, the same staged content delivers.
#[test]
fn staging_does_not_start_transport_until_app_applies_play() {
    let (f, processor) = transport_fixture("ownership", &note_smf(60, 96), 1_920);

    f.engine.run(4, PumpPolicy::Every(1)).unwrap();
    let before = delivered(f.instances.as_ref().unwrap(), 0);
    assert!(
        before.is_empty(),
        "content staging must not fabricate playback: {before:?}"
    );

    apply_transport(&f, processor, &[TransportApplicationCommand::Play]);
    f.engine.run(12, PumpPolicy::Every(1)).unwrap();
    let after = delivered(f.instances.as_ref().unwrap(), 0);
    assert!(
        after.iter().any(|rec| matches!(
            rec.event.kind,
            MidiKind::NoteOn { key, .. } if key.get() == 60
        )),
        "explicit app-owned Play must deliver the staged note: {after:?}"
    );
}

/// A project rebuild mints a fresh node generation. Restaging the
/// unchanged MIDI content on that generation must not resurrect a
/// fabricated Play state behind the app-owned transport surface.
#[test]
fn generation_swap_does_not_fabricate_play() {
    let (mut f, processor) = transport_fixture("generation", &note_smf(60, 96), 1_920);
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    let generation_before = f.engine.control_generation().unwrap();

    // A routing-chain edit forces a fresh published generation without
    // changing the MIDI clip content or the chain-head ownership.
    let strip = f
        .app
        .workspace()
        .session()
        .controller()
        .live()
        .routing
        .strip_of_processor(processor)
        .unwrap();
    let rev = f.app.workspace().session().revision();
    f.app
        .workspace_mut()
        .session_mut()
        .apply(
            ProjectOp::InsertProcessor {
                strip_id: strip,
                index: 1,
                name: "fx".into(),
                binding: ProcessorBinding::Resolved(PluginRef {
                    descriptor: INSTRUMENT_DESCRIPTOR.id.into(),
                    version: "0.1.0".into(),
                    capability_revision: 0,
                }),
                sidechain_input: false,
            },
            rev,
        )
        .unwrap();
    let generation_after = f.engine.control_generation().unwrap();
    assert_ne!(
        generation_before, generation_after,
        "the control-plane edit must publish a fresh generation"
    );

    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    assert_eq!(
        transport_status(&f, processor),
        Some(TransportStatus::Stopped),
        "fresh-generation MIDI restaging must leave transport ownership to the app"
    );
}

// ===========================================================================
// ordering / chase / hanging-voice matrix
// ===========================================================================

/// At one musical instant all note-offs precede controller state
/// and all controller state precedes note-ons. The clip terminal
/// `AllNotesOff` (CC123) is present, and every note-on has a paired
/// note-off — hanging voices: zero.
#[test]
fn same_tick_off_chase_on_order_and_no_hanging_voices() {
    let smf = smf_events(&[
        (0, cc(0, 7, 90)),
        (0, note_on(0, 60, 100)),
        (96, note_off(0, 60, 64)),
        (96, cc(0, 7, 55)),
        (96, note_on(0, 62, 100)),
        (96, note_on(0, 64, 100)),
        (144, note_off(0, 62, 64)),
        (192, note_off(0, 64, 64)),
    ]);
    let (f, processor) = transport_fixture("same-tick", &smf, 1_000);

    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_transport(&f, processor, &[TransportApplicationCommand::Play]);
    // 110 blocks = 28_160 position frames, past the clip end at
    // tick 1_000 / frame 25_000.
    f.engine.run(110, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);

    assert_eq!(
        events_at(&log, 0),
        vec![Ev::Cc(7, 90), Ev::On(60)],
        "region-start chase must precede the first onset: {log:?}"
    );
    assert_eq!(
        events_at(&log, 2_400),
        vec![Ev::Off(60), Ev::Cc(7, 55), Ev::On(62), Ev::On(64)],
        "same-tick ordering must be off before controller state before on: {log:?}"
    );
    assert_eq!(
        count_event(&log, 25_000, Ev::Cc(123, 0)),
        1,
        "the compiled terminal panic must reach the instrument: {log:?}"
    );
    for key in [60, 62, 64] {
        assert_eq!(
            count_kind(&log, Ev::On(key)),
            count_kind(&log, Ev::Off(key)),
            "key {key} must not hang: {log:?}"
        );
    }
}

/// Seeking forward into a sustained note releases the old voice,
/// restores the latest controller value at the target, and retriggers
/// the note before its natural off.
#[test]
fn seek_into_sustained_note_releases_chases_and_retriggers() {
    let smf = smf_events(&[
        (0, cc(0, 7, 20)),
        (40, note_on(0, 60, 100)),
        (300, cc(0, 7, 90)),
        (760, note_off(0, 60, 64)),
    ]);
    let (f, processor) = transport_fixture("seek", &smf, 1_000);

    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_transport(&f, processor, &[TransportApplicationCommand::Play]);
    // Ten blocks sound the note onset at frame 1_000 but stop well
    // before the seek target at frame 10_000.
    f.engine.run(10, PumpPolicy::Every(1)).unwrap();
    apply_transport(
        &f,
        processor,
        &[TransportApplicationCommand::Seek(beat(5, 12))], // tick 400 / frame 10_000
    );
    f.engine.run(4, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);
    assert_eq!(
        events_at(&log, 10_000),
        vec![Ev::Off(60), Ev::Cc(7, 90), Ev::On(60)],
        "seek must release, restore the target CC7, then retrigger: {log:?}"
    );

    f.engine.run(45, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);
    assert_eq!(
        count_event(&log, 19_000, Ev::Off(60)),
        1,
        "the retrigged sustained note must end at its natural off: {log:?}"
    );
}

/// Pause is a discontinuity: the sustained voice releases at the
/// paused position, no content advances while paused, and resuming
/// chases the still-sustained note at the unchanged position.
#[test]
fn pause_releases_and_resume_chases_at_frozen_position() {
    let smf = smf_events(&[(40, note_on(0, 60, 100)), (760, note_off(0, 60, 64))]);
    let (f, processor) = transport_fixture("pause", &smf, 1_000);

    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_transport(&f, processor, &[TransportApplicationCommand::Play]);
    f.engine.run(10, PumpPolicy::Every(1)).unwrap();
    apply_transport(&f, processor, &[TransportApplicationCommand::Pause]);
    f.engine.run(3, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);
    assert_eq!(
        count_event(&log, 2_560, Ev::Off(60)),
        1,
        "pause must release the sounding voice at the frozen position: {log:?}"
    );
    let paused_len = log.len();
    f.engine.run(4, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);
    assert_eq!(
        log.len(),
        paused_len,
        "paused transport must not advance or emit further plan events: {log:?}"
    );

    apply_transport(&f, processor, &[TransportApplicationCommand::Play]);
    f.engine.run(3, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);
    assert_eq!(
        count_event(&log, 2_560, Ev::On(60)),
        1,
        "resume must chase the sustained note at the frozen position: {log:?}"
    );
}

/// Stop releases the sounding voice as the position resets to zero.
/// A later explicit seek+play restores controller state and retriggers
/// the sustained note at the target without releasing the pre-stop
/// voice a second time.
#[test]
fn stop_releases_then_seek_play_reconstructs_target_state() {
    let smf = smf_events(&[
        (0, cc(0, 7, 20)),
        (40, note_on(0, 60, 100)),
        (300, cc(0, 7, 90)),
        (760, note_off(0, 60, 64)),
    ]);
    let (f, processor) = transport_fixture("stop", &smf, 1_000);

    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_transport(&f, processor, &[TransportApplicationCommand::Play]);
    f.engine.run(10, PumpPolicy::Every(1)).unwrap();
    let before_stop = delivered(f.instances.as_ref().unwrap(), 0).len();
    apply_transport(&f, processor, &[TransportApplicationCommand::Stop]);
    f.engine.run(3, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);
    let new = &log[before_stop..];
    assert_eq!(
        new.iter().map(simplify).collect::<Vec<_>>(),
        vec![Ev::Off(60)],
        "stop must produce exactly the sustained voice release: {new:?}"
    );
    assert_eq!(
        new[0].abs_frame, 0,
        "stop resets the position domain before the synthetic release: {new:?}"
    );

    apply_transport(
        &f,
        processor,
        &[
            TransportApplicationCommand::Seek(beat(5, 12)),
            TransportApplicationCommand::Play,
        ],
    );
    f.engine.run(4, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);
    assert_eq!(
        events_at(&log, 10_000),
        vec![Ev::Cc(7, 90), Ev::On(60)],
        "seek+play must restore target CC7 before retriggering, without a second release: {log:?}"
    );
}

/// A loop boundary releases and retriggers a note sustained across
/// the boundary, refires interior notes and in-loop controller
/// events on every lap, and leaves no hanging voice after the loop
/// is cleared and the clip ends. Each wrap restores the loop-start
/// controller value between release and retrigger.
#[test]
fn loop_wrap_release_chase_refire_and_clear_finish_cleanly() {
    let smf = smf_events(&[
        (40, note_on(0, 62, 100)),
        (100, cc(0, 7, 30)),
        (240, note_on(0, 60, 100)),
        (400, note_off(0, 60, 64)),
        (500, cc(0, 7, 90)),
        (800, note_off(0, 62, 64)),
    ]);
    let (f, processor) = transport_fixture("loop", &smf, 1_000);

    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_transport(
        &f,
        processor,
        &[
            TransportApplicationCommand::SetLoop {
                start: beat(5, 24), // tick 200 / frame 5_000
                end: beat(5, 8),    // tick 600 / frame 15_000
            },
            TransportApplicationCommand::Play,
        ],
    );
    // 130 position blocks cross the 10_000-frame loop twice and stop
    // part-way through the third lap.
    f.engine.run(130, PumpPolicy::Every(1)).unwrap();
    apply_transport(&f, processor, &[TransportApplicationCommand::ClearLoop]);
    // Clearing lets the sustained boundary note reach its natural
    // off at frame 20_000 and the clip reach its terminal panic at
    // frame 25_000.
    f.engine.run(60, PumpPolicy::Every(1)).unwrap();
    let log = delivered(f.instances.as_ref().unwrap(), 0);

    assert_eq!(
        events_at(&log, 5_000),
        vec![
            Ev::Off(62),
            Ev::Cc(7, 30),
            Ev::On(62),
            Ev::Off(62),
            Ev::Cc(7, 30),
            Ev::On(62),
        ],
        "both wraps must release, restore loop-start CC7, then retrigger: {log:?}"
    );
    assert!(
        count_event(&log, 6_000, Ev::On(60)) >= 2,
        "the interior note must refire once per loop lap: {log:?}"
    );
    assert!(
        count_event(&log, 12_500, Ev::Cc(7, 90)) >= 2,
        "the in-loop controller event must refire once per loop lap: {log:?}"
    );
    assert_eq!(
        count_event(&log, 20_000, Ev::Off(62)),
        1,
        "the boundary note must reach its natural off after ClearLoop: {log:?}"
    );
    assert_eq!(
        count_event(&log, 25_000, Ev::Cc(123, 0)),
        1,
        "terminal all-notes-off must deliver after the linear tail: {log:?}"
    );
    for key in [60, 62] {
        assert_eq!(
            count_kind(&log, Ev::On(key)),
            count_kind(&log, Ev::Off(key)),
            "key {key} must not hang across loop/clear: {log:?}"
        );
    }
}

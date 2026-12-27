//! TIM-02 clip→node delivery (synvelis#623) — the app production
//! path: `SessionRoutingEngine` rebuild compiles each MIDI clip to
//! engine-frame events, resolves its lane→track→strip chain-head
//! instrument node, stages the set through the control dispatch,
//! and records the per-clip outcome on `midi_clip_evidence()`.
//!
//! A fake instrument plugin at the strip's chain head is the
//! oracle: after `engine.run` pumps the staged plan, the plugin's
//! `EventList` must carry exactly the compiled events whose engine
//! frames the run window covers. Clips with no instrument report
//! `Unresolved`, clips whose surface cannot stage report `Failed` —
//! evidence, never a silent skip.
//!
//! Boundary: headless evidence only. Real OS plugin hosting and GUI
//! acceptance stay `NotRun` (external gate).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use synvelis_app::engine::{MidiClipDelivery, MidiClipEvidence, TransportApplicationCommand};
use synvelis_app::{SessionEngineConfig, SessionRoutingEngine, SynvelisApp};
use synvelis_player::driver::PumpPolicy;
use synvelis_player::host::{BoundaryDeclaration, PluginHostProcessors};
use synvelis_project::{
    BuildBudget, BuildMode, ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command, LaneId,
    MusicalDuration, MusicalTick, PlaybackMapping, PluginRef, ProcessorBinding, ProcessorId,
    ProjectController, ProjectOp, ProjectRevision, SmfFormat, SourceFrame, SourceId, SourceRange,
    StripId, TimeAnchor, TrackId, parse_smf,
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

use ruviform_media_core::{InBlockTransportSupport, MidiEvent, MidiKind, ScheduleBudget};

#[path = "tim02_midi_delivery/receiver.rs"]
mod receiver;

#[path = "tim02_midi_delivery/recorded_projection.rs"]
mod recorded_projection;

#[path = "tim02_midi_delivery/smpte.rs"]
mod smpte;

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
    bend_at_attack: Option<i32>,
    receiver: receiver::Snapshot,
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
    bends: [Option<i32>; 16],
    receiver: receiver::Instrument,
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
        outputs: &mut [O],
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
        let output = &mut outputs[0];
        let mut it = events.iter().peekable();
        for frame in 0..output.frames() {
            while let Some(ev) = it.next_if(|ev| usize::try_from(ev.frame_offset()) == Ok(frame)) {
                let EventKind::Midi(event) = ev.kind() else {
                    continue;
                };
                let slot = &mut self.bends[usize::from(event.channel.get())];
                let bend_at_attack = match event.kind {
                    MidiKind::PitchBend { value } => {
                        *slot = Some(value);
                        None
                    }
                    MidiKind::NoteOn { .. } => *slot,
                    _ => None,
                };
                log.push(Rec {
                    abs_frame: pos + i64::from(ev.frame_offset()),
                    event,
                    bend_at_attack,
                    receiver: self.receiver.receive(event),
                });
            }
            let [left, right] = self.receiver.pcm();
            output.channel_mut(0).unwrap()[frame] = left;
            output.channel_mut(1).unwrap()[frame] = right;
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
        erase(InstrumentPlugin {
            delivered,
            bends: [None; 16],
            receiver: receiver::Instrument::default(),
        })
    }
    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        self.instances.lock().unwrap().push(Arc::clone(&delivered));
        Some(erase_sendable(InstrumentPlugin {
            delivered,
            bends: [None; 16],
            receiver: receiver::Instrument::default(),
        }))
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

fn add_lane(f: &mut Fixture, track: TrackId) -> LaneId {
    let c = controller(f);
    apply(c, ProjectOp::AddLane { track_id: track });
    *c.live().tracks[&track].lane_ids.last().unwrap()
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

/// Bind the instrument host + shared catalog cell before attach —
/// the same composition order `pc_c4_04` uses.
fn bind_instrument_host(f: &mut Fixture, processor: ProcessorId) {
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

/// Start playback through the app-owned production transport seam.
/// MIDI staging itself deliberately does not authorize transport.
fn apply_play(f: &Fixture, processor: ProcessorId) {
    f.engine
        .control_apply_transport(
            f.app.workspace().session().controller().live(),
            processor,
            &[TransportApplicationCommand::Play],
            None,
        )
        .unwrap();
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

// ===========================================================================
// clip→node delivery evidence (AC1)
// ===========================================================================

/// A compiled MIDI clip resolves to its track strip's chain-head
/// instrument and stages there — the plugin's `EventList` then
/// carries exactly the compiled events the run window reaches.
#[test]
fn compiled_clip_stages_on_chain_head_instrument() {
    let mut f = fixture("staged");
    let source = import_midi(&mut f, &note_smf(60, 96));
    let (_track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    bind_instrument_host(&mut f, processor);
    add_midi_clip(&mut f, lane, source, 0, 1_920);
    attach_and_rebuild(&mut f);

    let evidence = evidence(&f);
    assert_eq!(evidence.len(), 1, "{evidence:?}");
    let entry = &evidence[0];
    assert_eq!(entry.error, None);
    assert_eq!(
        entry.delivery,
        MidiClipDelivery::Staged(processor),
        "compiled clip must stage on the chain-head instrument"
    );

    // Activate/observe the generation, start transport through the
    // app-owned seam, then run 12 playing blocks = 3_072 frames —
    // covering the note_off at frame 2_400.
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(12, PumpPolicy::Every(1)).unwrap();
    let got = delivered(f.instances.as_ref().unwrap(), 0);
    let expected: Vec<_> = entry
        .events
        .iter()
        .filter(|(frame, _)| *frame < 3_072)
        .map(|(frame, event)| (*frame, *event, None))
        .collect();
    assert_eq!(
        got.iter()
            .map(|r| (r.abs_frame, r.event, r.bend_at_attack))
            .collect::<Vec<_>>(),
        expected,
        "the instrument's EventList must carry the staged events at their engine frames"
    );
    assert!(
        got.iter().any(|rec| matches!(
            rec.event.kind,
            MidiKind::NoteOn { key, .. } if key.get() == 60
        )),
        "the staged note must deliver: {got:?}"
    );
}

/// Two clips on two lanes of the same track resolve to the same
/// chain-head node — one `sync_midi_plans` call merges their staged
/// sets so neither clip's content is last-writer-wins'd away.
#[test]
fn sibling_clips_merge_into_one_staged_set() {
    let mut f = fixture("merge");
    let source_a = import_midi(&mut f, &note_smf(60, 96));
    let source_b = import_midi(&mut f, &note_smf(64, 96));
    let (track, strip, lane_a) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    bind_instrument_host(&mut f, processor);
    let lane_b = add_lane(&mut f, track);
    add_midi_clip(&mut f, lane_a, source_a, 0, 1_920);
    add_midi_clip(&mut f, lane_b, source_b, 0, 1_920);
    attach_and_rebuild(&mut f);

    let evidence = evidence(&f);
    assert_eq!(evidence.len(), 2, "{evidence:?}");
    for entry in &evidence {
        assert_eq!(
            entry.delivery,
            MidiClipDelivery::Staged(processor),
            "both clips must stage on the shared chain-head node: {entry:?}"
        );
    }

    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(12, PumpPolicy::Every(1)).unwrap();
    let got = delivered(f.instances.as_ref().unwrap(), 0);
    for key in [60u8, 64] {
        assert!(
            got.iter().any(|rec| matches!(
                rec.event.kind,
                MidiKind::NoteOn { key: k, .. } if k.get() == key
            )),
            "key {key} must deliver from the merged stage: {got:?}"
        );
    }
}

/// A MIDI clip whose lane's track has no strip/chain resolves to
/// `None` — the honest `Unresolved` record, never a silent skip.
#[test]
fn clip_without_instrument_reports_unresolved() {
    let mut f = fixture("unresolved");
    let source = import_midi(&mut f, &note_smf(60, 96));
    // Track + lane, deliberately no strip — `strip_of_track` is
    // `None` so the chain-head rule cannot resolve a node.
    let lane = {
        let c = controller(&mut f);
        apply(c, ProjectOp::AddTrack { name: "t".into() });
        let track = *c.live().tracks.keys().next_back().unwrap();
        apply(c, ProjectOp::AddLane { track_id: track });
        *c.live().tracks[&track].lane_ids.last().unwrap()
    };
    add_midi_clip(&mut f, lane, source, 0, 1_920);
    attach_and_rebuild(&mut f);

    let evidence = evidence(&f);
    assert_eq!(evidence.len(), 1, "{evidence:?}");
    assert_eq!(evidence[0].delivery, MidiClipDelivery::Unresolved);
}

/// Resolution succeeds but nothing can stage — no processor host
/// means no vended control node — and the refusal lands as typed
/// `Failed` evidence naming the processor.
#[test]
fn staging_without_control_surface_reports_failed() {
    let mut f = fixture("failed");
    let source = import_midi(&mut f, &note_smf(60, 96));
    let (_track, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    add_midi_clip(&mut f, lane, source, 0, 1_920);
    // Deliberately no `bind_instrument_host` — the engine vends no
    // control node for the resolved processor.
    attach_and_rebuild(&mut f);

    let evidence = evidence(&f);
    assert_eq!(evidence.len(), 1, "{evidence:?}");
    match &evidence[0].delivery {
        MidiClipDelivery::Failed {
            processor: failed, ..
        } => assert_eq!(*failed, processor),
        delivery => panic!("expected Failed delivery evidence, got {delivery:?}"),
    }
}

/// Capture the real player's plugin event list, not the plan it was given.
/// Both clips read the same raw SMF. Only the first clip has an authored edit.
#[test]
fn authored_smf_velocity_reaches_instrument_without_changing_linked_clip_or_pedal() {
    use ruviform_media_core::MidiValue;
    use synvelis_project::smf::{SmfClipNoteVelocityTarget, SmfNoteOccurrence};

    let mut f = fixture("authored-note-and-pedal");
    let mut original_smf = b"MThd\0\0\0\x06\0\0\0\x01\x03\xc0".to_vec();
    original_smf.extend(mtrk(&[
        ev(0, &[0xb3, 64, 127]),
        ev(0, &note_on(3, 60, 100)),
        ev(48, &note_off(3, 60, 0)),
        ev(0, &[0xb3, 64, 0]),
        ev(48, &eot()),
    ]));
    let source = import_midi(&mut f, &original_smf);
    let (_, strip, lane) = add_track_strip(&mut f);
    let processor = insert_instrument(&mut f, strip);
    bind_instrument_host(&mut f, processor);
    let edited = add_midi_clip(&mut f, lane, source, 0, 96);
    let linked = add_midi_clip(&mut f, lane, source, 120, 96);
    attach_and_rebuild(&mut f);
    let session = f.app.workspace().session();
    let target = SmfClipNoteVelocityTarget::from(
        &session
            .project()
            .preview_smf_note_binding(
                source,
                SmfNoteOccurrence {
                    track: 0,
                    ordinal: 1,
                },
            )
            .unwrap(),
    );
    let owner = session.controller().baseline_identity();
    let revision = session.revision();
    f.app
        .set_smf_clip_note_velocity(&owner, revision, edited, target, 113)
        .unwrap();
    for clip in [edited, linked] {
        let stage = evidence(&f)
            .into_iter()
            .find(|item| item.clip_id == clip)
            .unwrap();
        assert_eq!(stage.delivery, MidiClipDelivery::Staged(processor));
    }
    f.engine.run(2, PumpPolicy::Every(1)).unwrap();
    apply_play(&f, processor);
    f.engine.run(22, PumpPolicy::Every(1)).unwrap();

    let wire: Vec<_> = delivered(f.instances.as_ref().unwrap(), 0)
        .into_iter()
        .map(|r| {
            let channel = r.event.channel.get();
            let (status, byte1, byte2) = match r.event.kind {
                MidiKind::NoteOn { key, velocity } => (0x90, key.get(), MidiValue::as_u7(velocity)),
                MidiKind::NoteOff { key, velocity } => {
                    (0x80, key.get(), MidiValue::as_u7(velocity))
                }
                MidiKind::ControlChange { controller, value } => {
                    (0xb0, controller.get(), MidiValue::as_u7(value))
                }
                ref other => panic!("unexpected MIDI event {other:?}"),
            };
            (r.abs_frame, [status | channel, byte1, byte2])
        })
        .collect();
    // PPQN 960 @ 48 kHz/120 bpm -> 25 frames per tick. The second
    // clip starts at 3000, independent of the event compiler's output.
    assert_eq!(
        wire,
        [
            (0, [0xb3, 64, 127]),
            (0, [0x93, 60, 113]),
            (1_200, [0x83, 60, 0]),
            (1_200, [0xb3, 64, 0]),
            (2_400, [0xb3, 123, 0]),
            (3_000, [0xb3, 64, 127]),
            (3_000, [0x93, 60, 100]),
            (4_200, [0x83, 60, 0]),
            (4_200, [0xb3, 64, 0]),
            (5_400, [0xb3, 123, 0]),
        ]
    );
}

#[path = "tim02_midi_delivery/smf_candidate.rs"]
mod smf_candidate;

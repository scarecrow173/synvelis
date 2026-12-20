//! TIM-03 routing-path clock-restart acceptance tests — Issue #127
//! routing clock propagation slice.
//!
//! These tests use fake hosted plugins and the production
//! [`RoutingEngine::run_observed`] window feed. They are headless
//! routing/control evidence only: no real plugin ABI, application L1
//! artifact, GUI-L2, EXT-L3, or Issue-close evidence.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_media_core::{
    ApplyStatus, ClockEpochId, InBlockTransportSupport, MediaDuration, MediaRange, MediaTime,
    MidiChannel, MidiEvent, MidiGroup, MidiKind, MidiValue, NoteKey, RejectReason, ScheduleBudget,
    TimeBase, TransportCommand, TransportStatus,
};
use ruviform_media_reader::PrefetchConfig;
use ruviform_plugin_core::{
    BufferView, BufferViewMut, BusDescriptor, BusDirection, BusRole, ErasedPlugin, EventKind,
    EventList, ParamFlags, ParamId, ParamInfo, Plugin, PluginDescriptor, PluginFactory,
    PluginProcessor, PrepareError, ProcessConfig, ProcessContext, ProcessResult, TransportInfo,
    erase, erase_sendable,
};
use ruviform_plugin_host::PluginHost;
use synvelis_player::lowering::EngineConfig;
use synvelis_player::process_boundary::TimingPrecision;
use synvelis_player::routing_engine::{ObservedBlock, RoutingDeps, RoutingEngine};
use synvelis_player::{
    BoundaryDeclaration, BoundaryStageError, ClockRestartError, DispatchCycle, MidiStageError,
    PluginHostProcessors, RoutingControlDispatch,
};
use synvelis_project::{
    BuildMode, ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command, ControlOwner,
    CounterIdGenerator, LaneId, MediaTimeValue, ParamMapping, ParameterRole, ParameterTargetId,
    PlaybackMapping, ProcessorId, Project, ProjectController, ProjectId, ProjectOp,
    ProjectRevision, RoutingBuildRequestId, RoutingCompileRequest, RuntimeClockEpochRef,
    RuntimeInstanceId, SourceFrame, SourceId, SourceRange, StripId, TargetCapability, TimeAnchor,
    TrackId, ValueKind,
};

// ---------------------------------------------------------------------
// plugin fixture
// ---------------------------------------------------------------------

const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.tim03-routing-clock-restart",
    name: "TIM-03 Routing Clock Recorder",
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

const PARAMS: [ParamInfo; 1] = [ParamInfo {
    id: ParamId(7),
    name: "Gain",
    unit: "",
    min_value: 0.0,
    max_value: 1.0,
    default_value: 0.0,
    flags: ParamFlags::AUTOMATABLE,
}];

#[derive(Debug, Clone, PartialEq)]
struct DeliveredParam {
    abs_frame: u64,
    value: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeliveredMidi {
    abs_frame: u64,
    key: u8,
    on: bool,
}

#[derive(Default)]
struct InstanceLog {
    params: Vec<DeliveredParam>,
    midi: Vec<DeliveredMidi>,
}

type InstanceLogs = Arc<Mutex<Vec<Arc<Mutex<InstanceLog>>>>>;

struct RecPlugin {
    log: Arc<Mutex<InstanceLog>>,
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
        for ev in events.iter() {
            match ev.kind() {
                EventKind::ParamValue(pe) => {
                    self.log.lock().unwrap().params.push(DeliveredParam {
                        abs_frame: u64::try_from(pos + i64::from(ev.frame_offset())).unwrap(),
                        value: pe.value.get(),
                    });
                }
                EventKind::Midi(me) => {
                    if let Some(on) = me.effective_note_state()
                        && let Some(key) = me.ledger_key()
                    {
                        self.log.lock().unwrap().midi.push(DeliveredMidi {
                            abs_frame: u64::try_from(pos + i64::from(ev.frame_offset())).unwrap(),
                            key: key.key.get(),
                            on,
                        });
                    }
                }
                _ => {}
            }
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
    instances: InstanceLogs,
}

impl PluginFactory for RecFactory {
    fn descriptor(&self) -> PluginDescriptor {
        DESCRIPTOR
    }
    fn create(&self) -> Box<dyn ErasedPlugin> {
        let log = Arc::new(Mutex::new(InstanceLog::default()));
        self.instances.lock().unwrap().push(Arc::clone(&log));
        erase(RecPlugin { log })
    }
    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        let log = Arc::new(Mutex::new(InstanceLog::default()));
        self.instances.lock().unwrap().push(Arc::clone(&log));
        Some(erase_sendable(RecPlugin { log }))
    }
}

fn rec_host() -> (PluginHostProcessors, InstanceLogs) {
    let instances = Arc::new(Mutex::new(Vec::new()));
    let mut host = PluginHost::new();
    host.register_factory(Box::new(RecFactory {
        instances: Arc::clone(&instances),
    }));
    (PluginHostProcessors::new(host), instances)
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

fn all_params(instances: &InstanceLogs) -> Vec<DeliveredParam> {
    instances
        .lock()
        .unwrap()
        .iter()
        .flat_map(|log| log.lock().unwrap().params.clone())
        .collect()
}

fn all_midi(instances: &InstanceLogs) -> Vec<DeliveredMidi> {
    instances
        .lock()
        .unwrap()
        .iter()
        .flat_map(|log| log.lock().unwrap().midi.clone())
        .collect()
}

// ---------------------------------------------------------------------
// project/routing fixture (pc_c4_07 / tim03_session shape)
// ---------------------------------------------------------------------

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-tim03rcr-{}-{}-{}",
        name,
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0x127), "tim03-routing-clock-restart"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn apply(c: &mut ProjectController, op: ProjectOp) -> ProjectRevision {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap()
}

fn frame_base() -> TimeBase {
    TimeBase::sample_rate(48_000).unwrap()
}

fn media_time(frame: i64) -> MediaTime {
    MediaTime::new(frame, frame_base())
}

fn media_placement(start_frame: u64, end_frame: u64, rate: u32) -> ClipPlacement {
    ClipPlacement {
        anchor: TimeAnchor::Absolute(
            MediaTimeValue::new(i64::try_from(start_frame).unwrap(), 1, rate).unwrap(),
        ),
        extent: ClipExtent::Absolute(
            synvelis_project::MediaDuration::new(
                i64::try_from(end_frame - start_frame).unwrap(),
                1,
                rate,
            )
            .unwrap(),
        ),
    }
}

fn natural_playback(offset: i64, frames: i64) -> ClipPlayback {
    ClipPlayback {
        source_region: SourceRange::try_new(
            SourceFrame::new(offset).unwrap(),
            SourceFrame::new(offset + frames).unwrap(),
        )
        .unwrap(),
        mapping: PlaybackMapping::Natural,
    }
}

fn new_engine() -> RoutingEngine {
    RoutingEngine::new(
        EngineConfig {
            sample_rate: 48_000,
            channels: 2,
            block_frames: 256,
        },
        RuntimeInstanceId(1),
        RuntimeClockEpochRef(1),
    )
}

fn canonical_format() -> AudioFormat {
    AudioFormat {
        sample_rate: SampleRate::new(48_000).unwrap(),
        layout: ChannelLayout::Stereo,
        sample_format: SampleFormat::F32,
    }
}

fn prefetch() -> PrefetchConfig {
    PrefetchConfig {
        block_frames: 256,
        block_count: 8,
        channels: 2,
        sample_rate: 48_000,
    }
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

fn active_generation(eng: &RoutingEngine) -> Option<u64> {
    let generation = eng.rt_status().active_generation;
    (generation != 0).then_some(generation)
}

fn write_fixture_wav(root: &Path, name: &str, frames: usize) {
    synvelis_player::fixture::write_fixture(&root.join(name), 2, 48_000, frames).unwrap();
}

fn import_stereo(
    c: &mut ProjectController,
    root: &Path,
    name: &str,
    frames: usize,
) -> synvelis_player::ImportOutcome {
    write_fixture_wav(root, name, frames);
    synvelis_player::import::import_local(
        c,
        &synvelis_player::import::ImportRequest {
            path: root.join(name),
            staging_root: root.join("staging"),
            media_root: root.join("media"),
            resume: None,
        },
    )
    .unwrap()
}

fn add_track_strip(c: &mut ProjectController) -> (TrackId, LaneId, StripId) {
    apply(c, ProjectOp::AddTrack { name: "t".into() });
    let track = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: track });
    apply(c, ProjectOp::AddLane { track_id: track });
    let lane = *c.live().tracks[&track].lane_ids.last().unwrap();
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    (track, lane, strip)
}

fn add_clip(
    c: &mut ProjectController,
    lane: LaneId,
    source: SourceId,
    start: u64,
    end: u64,
    offset: i64,
) -> ClipId {
    apply(
        c,
        ProjectOp::AddClip {
            lane_id: lane,
            source_id: source,
            placement: media_placement(start, end, 48_000),
            playback: natural_playback(offset, i64::try_from(end - start).unwrap()),
        },
    );
    *c.live().clips.keys().next_back().unwrap()
}

fn prepared_clips(project: &Project, media_root: &Path) -> Vec<synvelis_player::PreparedClip> {
    project
        .clips
        .values()
        .map(|clip| {
            synvelis_player::resolver::prepare(project, clip.source_id, media_root, &prefetch())
                .unwrap()
        })
        .collect()
}

fn deps_default<'a>(project: &Project, media_root: &Path) -> RoutingDeps<'a> {
    RoutingDeps {
        canonical_of: &|_| Some(canonical_format()),
        clips: prepared_clips(project, media_root),
        inputs: Vec::new(),
        engine_config_generation: 1,
        source_format_generation: 1,
    }
}

fn insert_processor(c: &mut ProjectController, strip: StripId, index: usize) -> ProcessorId {
    apply(
        c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index,
            name: "rec".into(),
            binding: synvelis_project::ProcessorBinding::Resolved(synvelis_project::PluginRef {
                descriptor: DESCRIPTOR.id.into(),
                version: "0.1.0".into(),
                capability_revision: 0,
            }),
            sidechain_input: false,
        },
    );
    *c.live().routing.processors.keys().next_back().unwrap()
}

fn plugin_project(
    root: &Path,
    second_processor: bool,
) -> (ProjectController, PathBuf, ProcessorId, Option<ProcessorId>) {
    let mut c = controller();
    let out = import_stereo(&mut c, root, "a.wav", 4_800);
    let (_track, lane, strip) = add_track_strip(&mut c);
    add_clip(&mut c, lane, out.commit.source_id, 0, 480, 0);
    let media = root.join("media");
    let first = insert_processor(&mut c, strip, 0);
    let second = second_processor.then(|| insert_processor(&mut c, strip, 1));
    (c, media, first, second)
}

fn add_gain_target(c: &mut ProjectController, processor: ProcessorId) -> ParameterTargetId {
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: "gain".into(),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: synvelis_project::AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id: 7,
                flags_bits: ParamFlags::AUTOMATABLE.bits(),
                min_value: 0.0,
                max_value: 1.0,
                default_value: 0.0,
            }),
            base: 0.0,
        },
    );
    c.live()
        .control
        .targets
        .values()
        .find(|t| t.name == "gain")
        .unwrap()
        .id
}

fn catalog(processors: &[ProcessorId]) -> synvelis_player::ParamCatalog {
    processors
        .iter()
        .map(|p| (*p, PARAMS.to_vec()))
        .collect::<BTreeMap<_, _>>()
}

fn boundary_decl() -> BoundaryDeclaration {
    BoundaryDeclaration {
        precision: TimingPrecision::FrameAccurateEvents,
        in_block: InBlockTransportSupport::Unknown,
        consent: None,
        budget: ScheduleBudget::new(64, 256, 16, 4096),
    }
}

fn publish_and_run(eng: &mut RoutingEngine, c: &ProjectController, media: &Path, id: u64) {
    let rev = c.live_revision();
    let prepared = eng
        .prepare(
            &request(id, rev),
            c.live(),
            rev,
            deps_default(c.live(), media),
        )
        .unwrap()
        .expect_built();
    eng.publish(prepared, c.live(), rev).unwrap();
    eng.run(1, synvelis_player::PumpPolicy::Every(1)).unwrap();
}

fn attach_surface(
    eng: &mut RoutingEngine,
    c: &ProjectController,
    processors: &[ProcessorId],
    generation: u64,
) -> RoutingControlDispatch {
    RoutingControlDispatch::attach(eng, generation, c.live(), &catalog(processors)).unwrap()
}

fn fast_write(
    target: ParameterTargetId,
    frame: i64,
    value: f64,
    revision: ProjectRevision,
) -> synvelis_player::FastControlWrite {
    synvelis_player::FastControlWrite {
        target,
        value,
        means: ruviform_plugin_core::ParamWriteMeans::TimedEvent,
        position: media_time(frame),
        project_revision: revision,
        transport_generation: None,
    }
}

/// Runs exactly one production engine-driven block and feeds its
/// `ObservedBlock` frame series into the control surface observer.
fn run_block_observed(
    eng: &mut RoutingEngine,
    dispatch: &mut RoutingControlDispatch,
    generation: u64,
) -> (ObservedBlock, BTreeMap<ProcessorId, DispatchCycle>) {
    let mut window_seen = None;
    let mut observed = None;
    eng.run_observed(1, synvelis_player::PumpPolicy::Every(1), &mut |window| {
        window_seen = Some(window);
        observed = dispatch.observe_block_frames(
            window.generation,
            window.call_start_frame,
            window.call_frames,
        );
    })
    .unwrap();
    let window = window_seen.expect("one observed window");
    assert_eq!(window.generation, generation);
    assert_eq!(window.call_frames, 256);
    (
        window,
        observed.expect("surface observes its active generation"),
    )
}

fn seek_cmd(position: i64) -> TransportCommand {
    TransportCommand::Seek(media_time(position))
}

fn loop_cmd(start: i64, end: i64) -> TransportCommand {
    TransportCommand::SetLoop(MediaRange::new(
        media_time(start),
        MediaDuration::new(end - start, frame_base()),
    ))
}

fn stale_rejections(cycle: &DispatchCycle) -> usize {
    cycle
        .receipts
        .iter()
        .filter(|receipt| {
            receipt.status == ApplyStatus::Rejected
                && receipt.reason == Some(RejectReason::StaleGeneration)
        })
        .count()
}

fn assert_diverged_fail_closed(
    dispatch: &mut RoutingControlDispatch,
    project: &Project,
    processor: ProcessorId,
    target: ParameterTargetId,
    revision: ProjectRevision,
    active: Option<u64>,
) {
    assert!(dispatch.observe_block_frames(1, 256, 256).is_none());
    assert!(matches!(
        dispatch.boundary_loop_wraps_frames(processor, project, 256, 256),
        Err(BoundaryStageError::ClockEpochDiverged)
    ));
    assert!(matches!(
        dispatch.stage_midi_plan(project, processor, &[(512, note_on(64))]),
        Err(MidiStageError::ClockEpochDiverged)
    ));
    assert!(matches!(
        dispatch.boundary_stage_window(
            processor,
            project,
            256,
            vec![],
            &[(TransportCommand::Play, 0)],
            active,
        ),
        Err(BoundaryStageError::ClockEpochDiverged)
    ));
    assert!(matches!(
        dispatch.fast_control(project, fast_write(target, 200_000, 0.7, revision), active,),
        synvelis_player::FastControlOutcome::Blocked(
            synvelis_player::FastControlBlockKind::Dispatch
        )
    ));
}

// ---------------------------------------------------------------------
// acceptance cases
// ---------------------------------------------------------------------

/// Slice (a)+(d)+(e): pending param/MIDI plans and transport controls
/// ahead of a uniform two-node restart are rejected stale; post-restart
/// span evidence uses the new epoch, nothing is misdelivered or minted
/// `Dispatched`, and generation mismatch stays fail-closed.
#[test]
fn tim03_rcr_01_pending_restart_rejects_stale_without_misdelivery() {
    let root = scratch("rcr01");
    let (mut c, media, first, second) = plugin_project(&root, true);
    let second = second.expect("second processor");
    let target = add_gain_target(&mut c, first);
    let (mut adapter, instances) = rec_host();
    adapter.register_boundary(first, boundary_decl());
    adapter.register_boundary(second, boundary_decl());
    let mut eng = new_engine();
    eng.set_processor_host(Box::new(adapter));
    publish_and_run(&mut eng, &c, &media, 1);
    let processors = [first, second];
    let mut dispatch = attach_surface(&mut eng, &c, &processors, 1);

    // Pending at the next head: one MIDI install and one param batch.
    // They are deliberately not run before the restart, so upstream
    // rejects them as stale when `DeviceRestart` drains behind them.
    dispatch
        .stage_midi_plan(c.live(), first, &[(300, note_on(60))])
        .expect("stage midi");
    let rev = c.live_revision();
    assert!(matches!(
        dispatch.fast_control(
            c.live(),
            fast_write(target, 320, 0.8, rev),
            active_generation(&eng)
        ),
        synvelis_player::FastControlOutcome::Delivered
    ));

    let restart = dispatch
        .restart_clock(256, active_generation(&eng))
        .expect("uniform restart");
    assert_eq!(restart.clock_epoch.get(), 1);
    assert_eq!(restart.base_frame, 256);
    assert_eq!(restart.restarted.len(), 2);
    assert!(!dispatch.clock_epoch_diverged());

    let (window, cycles) = run_block_observed(&mut eng, &mut dispatch, 1);
    assert_eq!(window.call_start_frame, 256);
    let cycle = cycles.get(&first).expect("first node cycle");
    assert!(
        stale_rejections(cycle) >= 2,
        "param/MIDI plans and transport controls reject stale: {:?}",
        cycle.receipts
    );
    assert_eq!(all_params(&instances), Vec::<DeliveredParam>::new());
    assert_eq!(all_midi(&instances), Vec::<DeliveredMidi>::new());
    assert!(
        cycle.observations.iter().all(|(_, observation)| !matches!(
            observation.stage,
            ruviform_audio_plugin_bridge::DispatchStage::Dispatched { .. }
        )),
        "rejected staged plans never mint Dispatched: {:?}",
        cycle.observations
    );

    for processor in processors {
        let span = dispatch
            .last_observed_span(processor)
            .expect("post-restart span");
        assert_eq!(span.start.epoch().get(), 1);
        assert_eq!(span.start.frame(), 256);
        assert_eq!(span.ctx.clock_epoch.get(), 1);
        assert_eq!(span.ctx.status, TransportStatus::Stopped);
        assert_eq!(span.ctx.position_ticks, 0);
        assert_eq!(span.ctx.plan_generation.get(), 0);
    }

    // Foreign generations remain fail-closed after restart.
    assert!(dispatch.observe_block_frames(2, 512, 256).is_none());
    assert!(dispatch.observe_block_frames(0, 512, 256).is_none());
}

/// Slice (b)+(c)+(d): restart does not implicitly resume, so a live
/// pre-restart event inside the passing frame range stays silent.
/// Explicit post-restart re-anchor/resume plus an explicit replan then
/// delivers exactly the intended post-restart event exactly once.
#[test]
fn tim03_rcr_02_explicit_replan_resume_exactly_once() {
    let root = scratch("rcr02");
    let (mut c, media, processor, _) = plugin_project(&root, false);
    let target = add_gain_target(&mut c, processor);
    let (mut adapter, instances) = rec_host();
    adapter.register_boundary(processor, boundary_decl());
    let mut eng = new_engine();
    eng.set_processor_host(Box::new(adapter));
    publish_and_run(&mut eng, &c, &media, 1);
    let mut dispatch = attach_surface(&mut eng, &c, &[processor], 1);
    let active = active_generation(&eng);

    // Put transport in the position==frame domain and install a live
    // pre-restart plan containing an event at 600.
    dispatch
        .boundary_stage_window(
            processor,
            c.live(),
            256,
            vec![],
            &[(seek_cmd(256), 0), (TransportCommand::Play, 0)],
            active,
        )
        .expect("initial re-anchor");
    let rev = c.live_revision();
    assert!(matches!(
        dispatch.fast_control(c.live(), fast_write(target, 600, 0.4, rev), active),
        synvelis_player::FastControlOutcome::Delivered
    ));
    let (window, _) = run_block_observed(&mut eng, &mut dispatch, 1);
    assert_eq!(window.call_start_frame, 256);
    assert_eq!(all_params(&instances), Vec::<DeliveredParam>::new());

    dispatch
        .restart_clock(512, active_generation(&eng))
        .expect("restart");
    let (window, cycles) = run_block_observed(&mut eng, &mut dispatch, 1);
    assert_eq!(window.call_start_frame, 512);
    assert_eq!(
        all_params(&instances),
        Vec::<DeliveredParam>::new(),
        "no implicit resume: the live pre-restart event stays silent"
    );
    let cycle = cycles.get(&processor).expect("node cycle");
    assert!(
        cycle.observations.iter().all(|(_, observation)| !matches!(
            observation.stage,
            ruviform_audio_plugin_bridge::DispatchStage::Dispatched { .. }
        )),
        "stopped post-restart transport cannot project Dispatched"
    );
    let span = dispatch
        .last_observed_span(processor)
        .expect("restart span");
    assert_eq!(span.ctx.clock_epoch.get(), 1);
    assert_eq!(span.ctx.status, TransportStatus::Stopped);
    assert_eq!(span.ctx.position_ticks, 0);

    // Explicit re-anchor + resume, then explicit replan. Only the new
    // post-restart event at 800 may reach the plugin.
    dispatch
        .boundary_stage_window(
            processor,
            c.live(),
            256,
            vec![],
            &[(seek_cmd(768), 0), (TransportCommand::Play, 0)],
            active_generation(&eng),
        )
        .expect("post-restart re-anchor/resume");
    let rev = c.live_revision();
    assert!(matches!(
        dispatch.fast_control(
            c.live(),
            fast_write(target, 800, 0.9, rev),
            active_generation(&eng)
        ),
        synvelis_player::FastControlOutcome::Delivered
    ));
    let (window, cycles) = run_block_observed(&mut eng, &mut dispatch, 1);
    assert_eq!(window.call_start_frame, 768);
    let delivered = all_params(&instances);
    assert_eq!(
        delivered,
        vec![DeliveredParam {
            abs_frame: 800,
            value: 0.9,
        }]
    );
    assert_eq!(all_midi(&instances), Vec::<DeliveredMidi>::new());
    let cycle = cycles.get(&processor).expect("post-restart cycle");
    assert!(
        cycle.observations.iter().any(|(_, observation)| matches!(
            observation.stage,
            ruviform_audio_plugin_bridge::DispatchStage::Dispatched { .. }
        )),
        "the explicit replacement plan is observed exactly once"
    );
    let span = dispatch
        .last_observed_span(processor)
        .expect("post-restart span");
    assert_eq!(span.ctx.clock_epoch.get(), 1);
    assert_eq!(span.ctx.status, TransportStatus::Playing);
    assert_eq!(span.ctx.plan_generation.get(), 2);
}

/// Slice (f): restart resets the scalar wrap simulation without
/// clearing the upstream-preserved loop region. A post-restart bare
/// `Play` starts from position zero; the pre-restart anchor is not
/// reused to fabricate a same-window loop wrap.
#[test]
fn tim03_rcr_03_restart_wrapsim_preserves_loop_without_stale_anchor() {
    let root = scratch("rcr03");
    let (c, media, processor, _) = plugin_project(&root, false);
    let (mut adapter, _instances) = rec_host();
    adapter.register_boundary(processor, boundary_decl());
    let mut eng = new_engine();
    eng.set_processor_host(Box::new(adapter));
    publish_and_run(&mut eng, &c, &media, 1);
    let mut dispatch = attach_surface(&mut eng, &c, &[processor], 1);

    // Initial Play anchors position 0 at node frame 256; the loop is
    // position 300..400 and would first wrap at frame 656 without a
    // restart. Run one block so both commands are genuinely live.
    dispatch
        .boundary_stage_window(
            processor,
            c.live(),
            256,
            vec![],
            &[(loop_cmd(300, 400), 0), (TransportCommand::Play, 0)],
            active_generation(&eng),
        )
        .expect("install loop and play");
    let (window, _) = run_block_observed(&mut eng, &mut dispatch, 1);
    assert_eq!(window.call_start_frame, 256);

    dispatch
        .restart_clock(512, active_generation(&eng))
        .expect("restart");
    dispatch
        .boundary_stage_window(
            processor,
            c.live(),
            256,
            vec![],
            &[(TransportCommand::Play, 0)],
            active_generation(&eng),
        )
        .expect("post-restart play");

    // Correct post-restart semantics: Play at 512 re-anchors position
    // zero, so loop end 400 is reached at frame 912 — outside the
    // 512..768 window. Reusing the pre-restart anchor would instead
    // place the position inside/past the loop end and fabricate a wrap
    // inside this window.
    let wraps = dispatch
        .boundary_loop_wraps_frames(processor, c.live(), 512, 256)
        .expect("post-restart wrap derivation");
    assert!(
        wraps.is_empty(),
        "stale pre-restart anchor fabricates wraps: {wraps:?}"
    );

    let (window, _) = run_block_observed(&mut eng, &mut dispatch, 1);
    assert_eq!(window.call_start_frame, 512);
    assert!(!dispatch.observed_loop_discontinuity());
    let span = dispatch.last_observed_span(processor).expect("span");
    assert_eq!(span.ctx.clock_epoch.get(), 1);
    assert_eq!(span.ctx.status, TransportStatus::Playing);
    assert_eq!(span.ctx.loop_ticks, Some((300, 400)));
    assert_eq!(span.ctx.position_ticks, 0);
}

/// Surface safety slice: a bounded-queue partial restart is typed and
/// fail-closed. Queued pre-restart work may drain while observation is
/// closed, but its old-epoch receipts must not regress the recovered
/// post-restart mirror; uniform recovery restarts only the lagging node
/// at the new shared cursor head.
#[test]
fn tim03_rcr_04_partial_restart_fail_closed_until_uniform_recovery() {
    let root = scratch("rcr04");
    let (mut c, media, first, second) = plugin_project(&root, true);
    let second = second.expect("second processor");
    let (leading, lagging) = if first < second {
        (first, second)
    } else {
        (second, first)
    };
    let target = add_gain_target(&mut c, lagging);
    let (mut adapter, instances) = rec_host();
    adapter.register_boundary(first, boundary_decl());
    adapter.register_boundary(second, boundary_decl());
    let mut eng = new_engine();
    eng.set_processor_host(Box::new(adapter));
    publish_and_run(&mut eng, &c, &media, 1);
    let processors = [first, second];
    let mut dispatch = attach_surface(&mut eng, &c, &processors, 1);

    // Saturate only the later-sorting node's bounded control queue.
    // Each successful fast write pushes Play + InstallPlan; the far-future
    // event positions ensure the drain itself cannot deliver audio events.
    let rev = c.live_revision();
    let mut saturated = false;
    for index in 0..80 {
        match dispatch.fast_control(
            c.live(),
            fast_write(target, 100_000 + index, 0.5, rev),
            active_generation(&eng),
        ) {
            synvelis_player::FastControlOutcome::Delivered => {}
            synvelis_player::FastControlOutcome::Queued { .. } => {
                saturated = true;
                break;
            }
            blocked @ synvelis_player::FastControlOutcome::Blocked(_) => {
                panic!("saturation write blocked unexpectedly: {blocked:?}");
            }
        }
    }
    assert!(
        saturated,
        "fixture must fill the bounded node control queue"
    );

    let error = dispatch
        .restart_clock(256, active_generation(&eng))
        .expect_err("the saturated node must refuse the uniform restart");
    let ClockRestartError::QueueFull {
        processor,
        diverged,
    } = error
    else {
        panic!("unexpected restart error");
    };
    assert_eq!(processor, lagging);
    assert!(diverged);
    assert!(dispatch.clock_epoch_diverged());
    assert_eq!(
        dispatch.clock_epoch(leading).map(ClockEpochId::get),
        Some(1)
    );
    assert_eq!(
        dispatch.clock_epoch(lagging).map(ClockEpochId::get),
        Some(0)
    );

    // Divergence closes every delivery/observation/staging path. The
    // engine can still run and drain already queued controls; the surface
    // simply refuses to attribute mixed-epoch windows.
    assert_diverged_fail_closed(
        &mut dispatch,
        c.live(),
        lagging,
        target,
        rev,
        active_generation(&eng),
    );

    // Two callbacks drain the 64 saturated control messages. The queued
    // far-future plans produce old-epoch receipts, but no events.
    eng.run(2, synvelis_player::PumpPolicy::Every(1)).unwrap();
    assert_eq!(all_params(&instances), Vec::<DeliveredParam>::new());
    assert_eq!(all_midi(&instances), Vec::<DeliveredMidi>::new());

    // Recovery at the new shared node-cursor head restarts only the
    // lagging node. Epoch numbers realign without rewinding either cursor.
    let recovery = dispatch
        .restart_clock(768, active_generation(&eng))
        .expect("uniform lagging-node recovery");
    assert!(recovery.recovered_divergence);
    assert_eq!(recovery.clock_epoch.get(), 1);
    assert_eq!(recovery.restarted, vec![lagging]);
    assert!(!dispatch.clock_epoch_diverged());
    assert_eq!(
        dispatch.clock_epoch(leading).map(ClockEpochId::get),
        Some(1)
    );
    assert_eq!(
        dispatch.clock_epoch(lagging).map(ClockEpochId::get),
        Some(1)
    );

    let (window, _) = run_block_observed(&mut eng, &mut dispatch, 1);
    assert_eq!(window.call_start_frame, 768);
    for processor in processors {
        let span = dispatch
            .last_observed_span(processor)
            .expect("post-recovery span");
        assert_eq!(
            span.ctx.clock_epoch.get(),
            1,
            "old pre-restart receipts must not regress the recovered epoch"
        );
    }
    assert_eq!(all_params(&instances), Vec::<DeliveredParam>::new());
    assert_eq!(all_midi(&instances), Vec::<DeliveredMidi>::new());
}

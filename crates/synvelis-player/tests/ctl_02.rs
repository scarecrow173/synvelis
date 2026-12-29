//! CTL-02 acceptance (issue #122): Host Parameter authority —
//! strip/send channel params are persisted `ParameterTarget`s whose
//! delivery is the lowering-time `base` projection (never a plugin
//! `ParamId`), plugin params bind through the verified two-stage
//! path, and generation disagreement classifies `Stale`/`Pending`
//! instead of delivering.
//!
//! Old-raw-`ParamId` misdelivery is zero by construction and pinned
//! here: `fast_control`/`tick` only ever resolve a
//! `ParameterTargetId` → verified [`PluginParameterBinding`], and
//! internal channel targets block `UnboundTarget` — no code path
//! accepts a bare plugin `ParamId`.
//!
//! Headless only: real OS/plugin/GUI paths are `NotRun`.

#[path = "ctl_02/active_retry_queue.rs"]
mod active_retry_queue;
#[path = "ctl_02/verified_readback.rs"]
mod verified_readback;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use synvelis_player::driver::PumpPolicy;
use synvelis_player::fixture::write_fixture;
use synvelis_player::host::PluginHostProcessors;
use synvelis_player::host_param::binding_evidence;
use synvelis_player::import::{ImportRequest, import_local};
use synvelis_player::resolver::{PreparedClip, prepare};
use synvelis_player::routing_control::{FastControlOutcome, ParamCatalog};
use synvelis_player::routing_engine::{RoutingDeps, RoutingEngine};
use synvelis_player::{
    FastControlBlockKind, FastControlDiscardReason, FastControlWrite, HostParamDelivery,
    ProcessOutcomeDrainReport, ReportDrainReport, RoutingControlDispatch,
};
use synvelis_project::host_param::strip_channel_target_id;
use synvelis_project::{
    BeatPoint, ClipExtent, ClipId, ClipPlacement, ClipPlayback, Command, ControlOwner,
    CounterIdGenerator, LaneId, MediaDuration, MediaTimeValue, ParamMapping, ParameterRole,
    ParameterTargetId, PlaybackMapping, ProcessorBinding, ProcessorId, Project, ProjectController,
    ProjectId, ProjectOp, ProjectRevision, RoutingBuildRequestId, RoutingCompileRequest,
    RuntimeClockEpochRef, RuntimeInstanceId, SourceFrame, SourceId, SourceRange, StripId,
    TargetCapability, TimeAnchor, TrackId, ValueKind,
};

use ruviform_audio_core::{AudioFormat, ChannelLayout, SampleFormat, SampleRate};
use ruviform_media_core::{MediaTime, PlanGeneration, TimeBase, TransportCommand};
use ruviform_media_reader::PrefetchConfig;
use ruviform_plugin_core::{
    BusDescriptor, BusDirection, BusRole, ErasedPlugin, Event, EventKind, EventList, ParamEvent,
    ParamFlags, ParamId, ParamInfo, ParamInfoOwned, ParamNotice, ParamValue,
    ParameterEnumerationStatus, Plugin, PluginDescriptor, PluginFactory, PluginProcessor,
    PrepareError, ProcessConfig, ProcessContext, ProcessResult, RescanAspects, TransportInfo,
    erase, erase_sendable,
};
use ruviform_plugin_host::{HostError, PluginHost, ReportDrain};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = synvelis_test_support::test_tmp_dir().join(format!(
        "synvelis-ctl02-{}-{}-{}",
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
        Project::new(ProjectId::new(0x122), "ctl02"),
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

fn media_placement(start_frame: u64, end_frame: u64, rate: u32) -> ClipPlacement {
    ClipPlacement {
        anchor: TimeAnchor::Absolute(
            MediaTimeValue::new(i64::try_from(start_frame).unwrap(), 1, rate).unwrap(),
        ),
        extent: ClipExtent::Absolute(
            MediaDuration::new(i64::try_from(end_frame - start_frame).unwrap(), 1, rate).unwrap(),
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

fn engine() -> synvelis_player::lowering::EngineConfig {
    synvelis_player::lowering::EngineConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 256,
    }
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

fn frame_base() -> TimeBase {
    TimeBase::sample_rate(48_000).unwrap()
}

fn request(id: u64, revision: ProjectRevision) -> RoutingCompileRequest {
    RoutingCompileRequest {
        request_id: RoutingBuildRequestId(id),
        expected_project_revision: revision,
        mode: synvelis_project::BuildMode::Realtime,
        resource_budget: synvelis_project::BuildBudget {
            max_nodes: 4_096,
            max_connections: 16_384,
            max_frames: 512,
        },
        runtime_instance: RuntimeInstanceId(1),
        device_clock_epoch: RuntimeClockEpochRef(1),
    }
}

fn new_engine() -> RoutingEngine {
    RoutingEngine::new(engine(), RuntimeInstanceId(1), RuntimeClockEpochRef(1))
}

/// The RT-observed active generation as the control gate consumes it:
/// `0` means "never observed" → `None` (always gated).
fn active_generation(eng: &RoutingEngine) -> Option<u64> {
    let generation = eng.rt_status().active_generation;
    (generation != 0).then_some(generation)
}

fn import_stereo(
    c: &mut ProjectController,
    root: &Path,
    name: &str,
    frames: usize,
) -> synvelis_player::ImportOutcome {
    let wav = root.join(name);
    write_fixture(&wav, 2, 48_000, frames).unwrap();
    import_local(
        c,
        &ImportRequest {
            path: wav,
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

fn prepared_clips(project: &Project, media_root: &Path) -> Vec<PreparedClip> {
    project
        .clips
        .values()
        .map(|clip| prepare(project, clip.source_id, media_root, &prefetch()).unwrap())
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

/// Minimal project: one stereo import, one track strip, one clip.
fn minimal_project(root: &Path) -> (ProjectController, PathBuf) {
    let mut c = controller();
    let out = import_stereo(&mut c, root, "a.wav", 4_800);
    let (_, lane, _) = add_track_strip(&mut c);
    add_clip(&mut c, lane, out.commit.source_id, 0, 480, 0);
    (c, root.join("media"))
}

/// `minimal_project` plus one chain processor bound to the param
/// recorder plugin.
fn plugin_project(root: &Path) -> (ProjectController, PathBuf, ProcessorId, StripId) {
    let (mut c, media) = minimal_project(root);
    let track = *c.live().tracks.keys().next_back().unwrap();
    let strip = c.live().routing.strip_of_track(track).unwrap().id;
    apply(
        &mut c,
        ProjectOp::InsertProcessor {
            strip_id: strip,
            index: 0,
            name: "rec".into(),
            binding: ProcessorBinding::Resolved(synvelis_project::PluginRef {
                descriptor: REC_DESCRIPTOR.id.into(),
                version: "0.1.0".into(),
                capability_revision: 0,
            }),
            sidechain_input: false,
        },
    );
    let processor_id = *c.live().routing.processors.keys().next_back().unwrap();
    (c, media, processor_id, strip)
}

/// Adds a `ProcessorParam` target on `processor` declaring plugin
/// param `param_id`. Returns the issued target id.
fn add_plugin_param(
    c: &mut ProjectController,
    processor: ProcessorId,
    name: &str,
    param_id: u32,
) -> ParameterTargetId {
    apply(
        c,
        ProjectOp::AddParameterTarget {
            name: name.into(),
            owner: ControlOwner::Processor(processor),
            role: ParameterRole::ProcessorParam,
            time_scope: synvelis_project::AutomationTimeScope::ProjectMusical,
            kind: ValueKind::Continuous,
            mapping: ParamMapping::Linear,
            capability: Some(TargetCapability {
                param_id,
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
        .find(|t| t.name == name)
        .unwrap()
        .id
}

/// The caller-vended catalog the surface binds against — the
/// recorder plugin's live `ParamInfo` enumeration.
fn catalog(processor: ProcessorId) -> ParamCatalog {
    BTreeMap::from([(processor, REC_PARAMS.to_vec())])
}

fn fast_write(
    target: ParameterTargetId,
    frame: i64,
    value: f64,
    revision: ProjectRevision,
) -> FastControlWrite {
    FastControlWrite {
        target,
        value,
        means: ruviform_plugin_core::ParamWriteMeans::TimedEvent,
        position: MediaTime::new(frame, frame_base()),
        project_revision: revision,
        transport_generation: None,
    }
}

// ---------------------------------------------------------------- plugins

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

const REC_DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    id: "org.synvelis.test.ctl02-rec",
    name: "CTL02 Recorder",
    vendor: "Synvelis",
    version: "0.1.0",
    features: &[],
};

const REC_PARAMS: [ParamInfo; 1] = [ParamInfo {
    id: ParamId(7),
    name: "Gain",
    unit: "",
    min_value: 0.0,
    max_value: 1.0,
    default_value: 0.0,
    flags: ParamFlags::AUTOMATABLE,
}];

/// One delivered parameter event at its absolute engine frame.
#[derive(Debug, Clone, PartialEq)]
struct Delivered {
    abs_frame: u64,
    param_id: u32,
    value: f64,
}

struct RecPlugin {
    delivered: Arc<Mutex<Vec<Delivered>>>,
    pending_reports: Vec<Event>,
    fail_scan: Option<Arc<AtomicBool>>,
    report_scale: f64,
    announce_report: Option<Arc<AtomicBool>>,
    malformed_report: Option<Arc<AtomicBool>>,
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
        I: ruviform_plugin_core::BufferView,
        O: ruviform_plugin_core::BufferViewMut,
    {
        let pos = transport.map_or(0, |t| t.position().value());
        for ev in events.iter() {
            if let EventKind::ParamValue(pe) = ev.kind() {
                #[allow(clippy::cast_sign_loss)]
                self.delivered.lock().unwrap().push(Delivered {
                    abs_frame: (pos + i64::from(ev.frame_offset())) as u64,
                    param_id: pe.param_id.0,
                    value: pe.value.get(),
                });
                if self.fail_scan.is_some() {
                    let offset = if self
                        .malformed_report
                        .as_ref()
                        .is_some_and(|flag| flag.swap(false, Ordering::Relaxed))
                    {
                        u32::MAX
                    } else {
                        ev.frame_offset()
                    };
                    self.pending_reports.push(Event::new(
                        offset,
                        EventKind::ParamValue(ParamEvent {
                            param_id: pe.param_id,
                            value: ParamValue::new(pe.value.get() * self.report_scale).unwrap(),
                        }),
                    ));
                }
            }
        }
        if self
            .announce_report
            .as_ref()
            .is_some_and(|flag| flag.swap(false, Ordering::Relaxed))
        {
            self.pending_reports.push(Event::new(
                0,
                EventKind::ParamValue(ParamEvent {
                    param_id: ParamId(7),
                    value: ParamValue::new(0.9).unwrap(),
                }),
            ));
        }
        ProcessResult::CONTINUE
    }

    fn drain_output_reports(&mut self, out: &mut Vec<Event>) {
        out.append(&mut self.pending_reports);
    }
}

impl Plugin for RecPlugin {
    fn descriptor(&self) -> PluginDescriptor {
        REC_DESCRIPTOR
    }
    fn params(&self) -> &[ParamInfo] {
        &REC_PARAMS
    }
    fn enumerate_parameters(&mut self) -> Result<Vec<ParamInfoOwned>, HostError> {
        match &self.fail_scan {
            Some(flag) if flag.load(Ordering::Relaxed) => Err(HostError::PluginFailed),
            Some(_) => Ok(REC_PARAMS.iter().map(ParamInfoOwned::from).collect()),
            None => Err(HostError::Unsupported),
        }
    }
    fn drain_param_notices(&mut self, out: &mut Vec<ParamNotice>) {
        if self
            .fail_scan
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            out.push(ParamNotice::RescanRequested {
                aspects: RescanAspects::ALL,
            });
        }
    }
    fn buses(&self) -> Option<&[BusDescriptor]> {
        Some(&STEREO_BUSES)
    }
}

/// `instances[i]` is the i-th created plugin instance's delivery log.
type InstanceLogs = Arc<Mutex<Vec<Arc<Mutex<Vec<Delivered>>>>>>;

struct RecFactory {
    instances: InstanceLogs,
    fail_scan: Option<Arc<AtomicBool>>,
    report_scale: f64,
    announce_report: Option<Arc<AtomicBool>>,
    malformed_report: Option<Arc<AtomicBool>>,
}

impl PluginFactory for RecFactory {
    fn descriptor(&self) -> PluginDescriptor {
        REC_DESCRIPTOR
    }
    fn create(&self) -> Box<dyn ErasedPlugin> {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        self.instances.lock().unwrap().push(Arc::clone(&delivered));
        erase(RecPlugin {
            delivered,
            pending_reports: Vec::new(),
            fail_scan: self.fail_scan.clone(),
            report_scale: self.report_scale,
            announce_report: self.announce_report.clone(),
            malformed_report: self.malformed_report.clone(),
        })
    }
    fn create_sendable(&self) -> Option<Box<dyn ErasedPlugin + Send>> {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        self.instances.lock().unwrap().push(Arc::clone(&delivered));
        Some(erase_sendable(RecPlugin {
            delivered,
            pending_reports: Vec::new(),
            fail_scan: self.fail_scan.clone(),
            report_scale: self.report_scale,
            announce_report: self.announce_report.clone(),
            malformed_report: self.malformed_report.clone(),
        }))
    }
}

fn rec_host() -> (PluginHostProcessors, InstanceLogs) {
    rec_host_with_scan(None)
}

fn rec_host_with_scan(fail_scan: Option<Arc<AtomicBool>>) -> (PluginHostProcessors, InstanceLogs) {
    rec_host_with_report_fixture(fail_scan, 1.0, None, None)
}

fn rec_host_with_report_fixture(
    fail_scan: Option<Arc<AtomicBool>>,
    report_scale: f64,
    announce_report: Option<Arc<AtomicBool>>,
    malformed_report: Option<Arc<AtomicBool>>,
) -> (PluginHostProcessors, InstanceLogs) {
    let instances = Arc::new(Mutex::new(Vec::new()));
    let mut host = PluginHost::new();
    host.register_factory(Box::new(RecFactory {
        instances: Arc::clone(&instances),
        fail_scan,
        report_scale,
        announce_report,
        malformed_report,
    }));
    (PluginHostProcessors::new(host), instances)
}

#[test]
fn failed_rescan_revokes_old_authority_and_discards_queued_writes() {
    check_invalidated_queue(false);
}

#[test]
fn sync_revokes_queued_writes_when_the_host_invalidates_authority() {
    check_invalidated_queue(true);
}

fn check_invalidated_queue(sync: bool) {
    let root = scratch("failed-scan");
    let (mut controller, media, processor, _) = plugin_project(&root);
    let target = add_plugin_param(&mut controller, processor, "gain", 7);
    let revision = controller.live_revision();
    let project = controller.live();
    let fail_scan = Arc::new(AtomicBool::new(false));
    let (adapter, instances) = rec_host_with_scan(Some(Arc::clone(&fail_scan)));
    let host = adapter.host();
    let mut engine = new_engine();
    engine.set_processor_host(Box::new(adapter));
    let prepared = engine
        .prepare(
            &request(1, revision),
            project,
            revision,
            deps_default(project, &media),
        )
        .unwrap()
        .expect_built();
    engine.publish(prepared, project, revision).unwrap();
    engine.run(1, PumpPolicy::Every(1)).unwrap();
    let mut dispatch =
        RoutingControlDispatch::attach(&mut engine, 1, project, &catalog(processor)).unwrap();
    assert!(dispatch.binding(target).is_some());
    assert_eq!(
        dispatch.fast_control(project, fast_write(target, 300, 0.9, revision), None),
        FastControlOutcome::Queued { depth: 1 }
    );
    fail_scan.store(true, Ordering::Relaxed);
    let handle = engine.plugin_state_handles(1)[0].handle;
    let mut notices = Vec::new();
    assert_eq!(
        host.borrow_mut().drain_param_notices(handle, &mut notices),
        Ok(ReportDrain::Drained)
    );
    assert_eq!(
        notices,
        [ParamNotice::RescanRequested {
            aspects: RescanAspects::ALL
        }]
    );
    assert!(matches!(
        dispatch.parameter_status(processor),
        Some(ParameterEnumerationStatus::Current(_))
    ));

    if sync {
        dispatch
            .sync(&mut engine, 1, project, &catalog(processor))
            .unwrap();
    } else {
        assert_eq!(
            dispatch.reenumerate_parameters(project, processor),
            Err(HostError::PluginFailed)
        );
    }
    assert!(matches!(
        dispatch.parameter_status(processor),
        Some(ParameterEnumerationStatus::Invalidated { .. })
    ));
    assert_eq!(dispatch.queue_depth(), 0);
    assert!(dispatch.binding(target).is_none());
    let tick = |d: &mut RoutingControlDispatch| {
        d.tick(
            project,
            BeatPoint::ZERO,
            MediaTime::new(300, frame_base()),
            None,
        )
    };
    assert_authority_drop(
        &tick(&mut dispatch),
        &fast_write(target, 300, 0.9, revision),
        processor,
    );
    let next = tick(&mut dispatch);
    assert_eq!(next.queue_dropped, 0);
    assert_eq!(next.queue_revoked, []);
    assert_eq!(
        dispatch.fast_control(project, fast_write(target, 300, 0.8, revision), Some(1)),
        FastControlOutcome::Blocked(FastControlBlockKind::Lowering)
    );
    // Admission while inactive does not validate the target yet. A
    // successful scan that restores authority cannot replay this write.
    let pending = fast_write(target, 500, 0.625, revision);
    assert_eq!(
        dispatch.fast_control(project, pending.clone(), None),
        FastControlOutcome::Queued { depth: 1 }
    );
    fail_scan.store(false, Ordering::Relaxed);
    assert!(matches!(
        dispatch.reenumerate_parameters(project, processor),
        Ok(ParameterEnumerationStatus::Current(_))
    ));
    assert_authority_drop(&tick(&mut dispatch), &pending, processor);
    assert_eq!(tick(&mut dispatch).queue_revoked, []);
    engine.run(4, PumpPolicy::Every(1)).unwrap();
    assert!(instances.lock().unwrap()[0].lock().unwrap().is_empty());
}

fn assert_authority_drop(
    tick: &synvelis_player::TickReport,
    write: &FastControlWrite,
    processor: ProcessorId,
) {
    assert_eq!(
        (
            tick.queue_delivered,
            tick.queue_dropped,
            tick.queue_retained
        ),
        (0, 1, 0)
    );
    let [discard] = tick.queue_revoked.as_slice() else {
        panic!("{tick:?}")
    };
    assert_eq!(discard.accepted_generation, 1);
    assert_eq!(discard.generation, 1);
    assert_eq!(
        discard.reason,
        FastControlDiscardReason::ParameterAuthorityChanged(processor)
    );
    assert_eq!(&discard.write, write);
}

/// CTL-02 notice auto-sync: a plugin-originated structural rescan
/// notice drained on the control cadence invalidates the published
/// parameter authority with no explicit re-enumeration — the surface
/// observes `Invalidated`, old capability tokens die, queued writes
/// are discarded and bindings drop before any later scan runs. The
/// pass runs in the production `ui_pump` order — the notice leg
/// ahead of the control tick's write dispatch, the report/outcome
/// legs behind it — through the same `PluginReportDrain` seam
/// `SessionRoutingEngine::control_drain_param_notices` drives, so a
/// write queued ahead of the notice can never reach the stale
/// binding/`ParamId`.
#[test]
fn param_notice_drain_invalidates_authority_without_rescan() {
    let root = scratch("notice-autosync");
    let (mut controller, media, processor, _) = plugin_project(&root);
    let target = add_plugin_param(&mut controller, processor, "gain", 7);
    let revision = controller.live_revision();
    let project = controller.live();
    let fail_scan = Arc::new(AtomicBool::new(false));
    let (adapter, instances) = rec_host_with_scan(Some(Arc::clone(&fail_scan)));
    let report_drain = adapter.report_drain();
    let mut engine = new_engine();
    engine.set_processor_host(Box::new(adapter));
    let prepared = engine
        .prepare(
            &request(1, revision),
            project,
            revision,
            deps_default(project, &media),
        )
        .unwrap()
        .expect_built();
    engine.publish(prepared, project, revision).unwrap();
    engine.run(1, PumpPolicy::Every(1)).unwrap();
    let mut dispatch =
        RoutingControlDispatch::attach(&mut engine, 1, project, &catalog(processor)).unwrap();
    assert!(dispatch.binding(target).is_some());
    assert_eq!(
        dispatch.fast_control(project, fast_write(target, 300, 0.9, revision), None),
        FastControlOutcome::Queued { depth: 1 }
    );
    fail_scan.store(true, Ordering::Relaxed);

    // The drain itself is the only consumer act — no
    // `reenumerate_parameters` call stands between the notice and the
    // invalidation, and it runs before the tick half of the pump.
    let endpoints = engine.plugin_state_handles(1);
    let active = active_generation(&engine);
    let notices = report_drain.drain_param_notices(&mut dispatch, &endpoints, 1, active, project);
    assert!(notices.attached);
    assert!(!notices.generation_gated);
    assert!(!notices.inactive_gated);
    assert_eq!(notices.drained, 1);
    assert_eq!(notices.notices, 1);
    assert_eq!(notices.rescans, 1);
    assert_eq!(notices.authority_changed, [processor]);
    assert_eq!(notices.errors, [] as [(ProcessorId, HostError); 0]);

    assert!(matches!(
        dispatch.parameter_status(processor),
        Some(ParameterEnumerationStatus::Invalidated { .. })
    ));
    assert_eq!(dispatch.queue_depth(), 0);
    assert!(dispatch.binding(target).is_none());

    // The pump's write-dispatch half runs only after the drain: the
    // discarded queue stays empty and the tick stages nothing, so no
    // stale `ParamId` write slips through ahead of invalidation.
    let tick = dispatch.tick(
        project,
        BeatPoint::ZERO,
        MediaTime::new(300, frame_base()),
        active,
    );
    assert_authority_drop(&tick, &fast_write(target, 300, 0.9, revision), processor);
    assert_eq!(tick.events, 0);
    assert_eq!(tick.nodes_dispatched, 0);
    assert_eq!(
        dispatch.fast_control(project, fast_write(target, 300, 0.8, revision), active),
        FastControlOutcome::Blocked(FastControlBlockKind::Lowering)
    );

    // The fixture re-signals while armed: the second pass drains the
    // notice again but the publication is already `Invalidated`, so
    // no new authority change is reported and nothing is re-discarded
    // — the fail-closed state holds until an explicit scan.
    let notices = report_drain.drain_param_notices(&mut dispatch, &endpoints, 1, active, project);
    assert_eq!(notices.drained, 1);
    assert_eq!(notices.notices, 1);
    assert_eq!(notices.rescans, 1);
    assert_eq!(notices.authority_changed, [] as [ProcessorId; 0]);
    let again = dispatch.tick(
        project,
        BeatPoint::ZERO,
        MediaTime::new(300, frame_base()),
        active,
    );
    assert_eq!(again.queue_dropped, 0);
    assert_eq!(again.queue_revoked, []);
    assert!(matches!(
        dispatch.parameter_status(processor),
        Some(ParameterEnumerationStatus::Invalidated { .. })
    ));
    assert_eq!(dispatch.queue_depth(), 0);
    assert!(dispatch.binding(target).is_none());

    engine.run(4, PumpPolicy::Every(1)).unwrap();
    assert!(instances.lock().unwrap()[0].lock().unwrap().is_empty());

    // The combined pass returns both legs as separate typed reports —
    // `ReportDrainReport` itself carries no notice field.
    let pass = report_drain.drain_with_project(&mut dispatch, &endpoints, 1, active, project);
    assert!(pass.report.attached);
    assert!(pass.param_notices.attached);
    assert_eq!(pass.param_notices.drained, 1);
    assert_eq!(pass.param_notices.notices, 1);
}

/// A report already emitted by the hosted endpoint can wait in its
/// queue until the same instance revokes its parameter publication.
/// The old raw ID and an eligible ledger entry are not current authority.
#[test]
fn output_report_queued_before_invalidation_is_not_reported_for_the_old_binding() {
    for (invalidate, combined) in [(false, false), (true, false), (false, true), (true, true)] {
        let root = scratch("report-authority");
        let (mut controller, media, processor, _) = plugin_project(&root);
        let target = add_plugin_param(&mut controller, processor, "gain", 7);
        let revision = controller.live_revision();
        let project = controller.live();
        let fail_scan = Arc::new(AtomicBool::new(false));
        let (adapter, instances) = rec_host_with_scan(Some(Arc::clone(&fail_scan)));
        let report_drain = adapter.report_drain();
        let mut engine = new_engine();
        engine.set_processor_host(Box::new(adapter));
        let prepared = engine
            .prepare(
                &request(1, revision),
                project,
                revision,
                deps_default(project, &media),
            )
            .unwrap()
            .expect_built();
        engine.publish(prepared, project, revision).unwrap();
        engine.run(1, PumpPolicy::Every(1)).unwrap();
        let mut dispatch =
            RoutingControlDispatch::attach(&mut engine, 1, project, &catalog(processor)).unwrap();
        let active = active_generation(&engine);
        assert_eq!(active, Some(1));
        assert_eq!(
            dispatch.fast_control(project, fast_write(target, 300, 0.25, revision), active),
            FastControlOutcome::Delivered
        );
        engine.run(2, PumpPolicy::Every(1)).unwrap();
        let log = instances.lock().unwrap()[0].lock().unwrap().clone();
        assert_eq!(log.len(), 1, "one actual endpoint delivery");
        assert_eq!(log[0].param_id, 7);

        // The report is pending from that real PluginProcessor call.
        // The structural notice is drained first, just as in the
        // production control cadence. There is no synthetic report
        // injected into the ledger or another node.
        let endpoints = engine.plugin_state_handles(1);
        fail_scan.store(invalidate, Ordering::Relaxed);
        let (notices, report) = if combined {
            let pass =
                report_drain.drain_with_project(&mut dispatch, &endpoints, 1, active, project);
            (pass.param_notices, pass.report)
        } else {
            let notices =
                report_drain.drain_param_notices(&mut dispatch, &endpoints, 1, active, project);
            let report = report_drain.drain(&mut dispatch, &endpoints, 1, active);
            (notices, report)
        };
        if invalidate {
            assert_eq!(notices.authority_changed, [processor]);
            assert!(dispatch.binding(target).is_none());
        } else {
            assert_eq!(notices.authority_changed, [] as [ProcessorId; 0]);
            assert!(dispatch.binding(target).is_some());
        }

        assert_eq!(report.drained, 1);
        assert_eq!(report.param_reports, 1);
        assert_eq!(report.reported, usize::from(!invalidate));
        assert_eq!(report.unbound_param, usize::from(invalidate));
        assert_eq!(report.no_pending, 0);
        let repeated = report_drain.drain(&mut dispatch, &endpoints, 1, active);
        assert_eq!(repeated.param_reports, 0, "one report consumed only once");
        assert_eq!(repeated.reported, 0);
    }
}

/// `ReportDrainReport` keeps its pre-slice all-public field set:
/// external crates — this integration test is one — must still build
/// it with a struct literal, spread form included. The notice leg's
/// evidence moved to `DrainPassReport` instead of a private field
/// (synvelis#122 Judge rework).
#[test]
fn report_drain_report_literal_stays_externally_constructible() {
    let full = ReportDrainReport {
        attached: true,
        generation: 7,
        generation_gated: false,
        inactive_gated: true,
        drained: 2,
        unavailable: 1,
        failed: 0,
        events: 3,
        param_reports: 2,
        reported: 1,
        unbound_param: 1,
        no_pending: 0,
        unrouted: 4,
        errors: vec![],
        process_outcomes: ProcessOutcomeDrainReport::default(),
    };
    assert!(full.attached);
    assert!(full.inactive_gated);
    assert_eq!(full.unrouted, 4);

    let spread = ReportDrainReport {
        generation: 9,
        ..Default::default()
    };
    assert_eq!(spread.generation, 9);
    assert!(!spread.attached);
}

// ---------------------------------------------------------------- tests

/// CTL-02-ACC-01: seeded strip channel params are the persisted Host
/// authority but are *internal* — `binding_evidence` reports
/// `Unbound` with no semantic or runtime plugin binding, and a
/// `fast_control` write naming one blocks `UnboundTarget` instead of
/// ever reaching a plugin `ParamId`. The plugin param on the same
/// strip reports the full two-stage binding and `Observed`.
#[test]
fn channel_params_are_internal_and_never_reach_plugin_params() {
    let root = scratch("channel");
    let (mut c, media, processor_id, strip) = plugin_project(&root);
    let plugin_target = add_plugin_param(&mut c, processor_id, "gain", 7);
    let rev = c.live_revision();
    let (adapter, instances) = rec_host();
    let mut eng = new_engine();
    eng.set_processor_host(Box::new(adapter));

    let p1 = eng
        .prepare(
            &request(1, rev),
            c.live(),
            rev,
            deps_default(c.live(), &media),
        )
        .unwrap()
        .expect_built();
    eng.publish(p1, c.live(), rev).unwrap();
    eng.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(active_generation(&eng), Some(1));

    let mut dispatch =
        RoutingControlDispatch::attach(&mut eng, 1, c.live(), &catalog(processor_id)).unwrap();
    let map_generation = eng.source_map().map(|m| m.generation);

    // Every seeded channel role resolves to its persisted target and
    // classifies Unbound — internal delivery is the lowering-time
    // `base` projection, a different binding that never touches a
    // plugin ParamId.
    for role in [
        ParameterRole::Fader,
        ParameterRole::Mute,
        ParameterRole::Solo,
    ] {
        let target = strip_channel_target_id(c.live(), strip, role)
            .unwrap_or_else(|| panic!("strip lacks seeded {role:?}"));
        let evidence = binding_evidence(
            c.live(),
            &dispatch,
            map_generation,
            active_generation(&eng),
            target,
        )
        .unwrap();
        assert_eq!(evidence.delivery(), HostParamDelivery::Unbound, "{role:?}");
        assert!(
            evidence.semantic.is_none(),
            "{role:?} has no plugin binding"
        );
        assert!(
            evidence.runtime.is_none(),
            "{role:?} has no runtime binding"
        );
        assert!(dispatch.binding(target).is_none());

        // The old raw-param path cannot deliver it: `fast_control`
        // resolves `ParameterTargetId` → verified binding only, and
        // an internal target has none.
        let outcome = dispatch.fast_control(
            c.live(),
            fast_write(target, 300, 0.9, rev),
            active_generation(&eng),
        );
        assert_eq!(
            outcome,
            FastControlOutcome::Blocked(FastControlBlockKind::UnboundTarget),
            "{role:?} must never reach a plugin param"
        );
    }
    // Pan is deliberately not seeded — its canonical center is not
    // bit-exact with the legacy bypass, so it registers on first use.
    assert!(strip_channel_target_id(c.live(), strip, ParameterRole::Pan).is_none());

    // Contrast: the processor param carries both binding stages and
    // agrees on every generation axis → Observed.
    let evidence = binding_evidence(
        c.live(),
        &dispatch,
        map_generation,
        active_generation(&eng),
        plugin_target,
    )
    .unwrap();
    let semantic = evidence.semantic.as_ref().expect("stage-1 binding");
    assert_eq!(semantic.param_id, ParamId(7));
    assert_eq!(semantic.processor, processor_id);
    assert_eq!(semantic.plugin.descriptor, REC_DESCRIPTOR.id);
    assert_eq!(
        evidence.delivery(),
        HostParamDelivery::Observed { generation: 1 }
    );
    assert!(evidence.runtime.is_some(), "stage-2 verified binding");

    // Nothing internal ever reached the plugin — the delivery log is
    // empty until a real plugin-param write lands.
    eng.run(3, PumpPolicy::Every(1)).unwrap();
    eng.collect();
    assert!(
        instances.lock().unwrap()[0].lock().unwrap().is_empty(),
        "internal channel params must never be delivered as plugin params"
    );
}

/// CTL-02-ACC-02: generation correlation — the published plan
/// generation (source map), the surface's pinned binding generation
/// and the RT-observed active generation must agree before a plugin
/// param is `Observed`; disagreement is `Stale` (reject, never
/// retarget) and a not-yet-active plan is `Pending` (gated).
#[test]
fn plugin_param_delivery_tracks_generation_axes() {
    let root = scratch("gen");
    let (mut c, media, processor_id, _strip) = plugin_project(&root);
    let target = add_plugin_param(&mut c, processor_id, "gain", 7);
    let rev = c.live_revision();
    let (adapter, _instances) = rec_host();
    let mut eng = new_engine();
    eng.set_processor_host(Box::new(adapter));

    let p1 = eng
        .prepare(
            &request(1, rev),
            c.live(),
            rev,
            deps_default(c.live(), &media),
        )
        .unwrap()
        .expect_built();
    eng.publish(p1, c.live(), rev).unwrap();
    // Published but never processed → RT has observed nothing.
    assert_eq!(eng.rt_status().active_generation, 0);

    let mut dispatch =
        RoutingControlDispatch::attach(&mut eng, 1, c.live(), &catalog(processor_id)).unwrap();
    let map_generation = eng.source_map().map(|m| m.generation);
    assert_eq!(map_generation, Some(1));

    // Pending: every pin agrees but the plan is not RT-active yet —
    // gated, never delivered early.
    let evidence = binding_evidence(c.live(), &dispatch, map_generation, None, target).unwrap();
    assert_eq!(
        evidence.delivery(),
        HostParamDelivery::Pending {
            generation: 1,
            active: None
        }
    );

    // Activate → all three axes name generation 1 → Observed.
    eng.run(1, PumpPolicy::Every(1)).unwrap();
    let evidence = binding_evidence(
        c.live(),
        &dispatch,
        map_generation,
        active_generation(&eng),
        target,
    )
    .unwrap();
    assert_eq!(
        evidence.delivery(),
        HostParamDelivery::Observed { generation: 1 }
    );

    // A newer published plan the surface has not synced to makes the
    // pinned binding stale — reject, never retarget into a delivery.
    let evidence = binding_evidence(c.live(), &dispatch, Some(2), Some(1), target).unwrap();
    assert_eq!(
        evidence.delivery(),
        HostParamDelivery::Stale {
            pinned: 1,
            current: 2
        }
    );

    // And the gate itself: while inactive the same write queues;
    // after activation it delivers through the verified binding.
    let queued = dispatch.fast_control(c.live(), fast_write(target, 300, 0.7, rev), None);
    assert!(matches!(queued, FastControlOutcome::Queued { .. }));
    let delivered = dispatch.fast_control(
        c.live(),
        fast_write(target, 300, 0.8, rev),
        active_generation(&eng),
    );
    assert_eq!(delivered, FastControlOutcome::Delivered);
}

/// CTL-02-ACC-03: old-raw-`ParamId` misdelivery stays zero — a
/// target whose declared capability the plugin does not enumerate
/// (param 99 vs the catalog's param 7) binds nothing, blocks typed,
/// and delivers nothing; a non-existent target is `NotFound`. The
/// unresolved-processor stage-1 rejection is covered project-side
/// (`semantic_plugin_binding` is fail-closed there).
#[test]
fn unbound_and_foreign_targets_never_deliver() {
    let root = scratch("foreign");
    let (mut c, media, processor_id, _strip) = plugin_project(&root);
    let bound = add_plugin_param(&mut c, processor_id, "gain", 7);
    // Same processor, capability names a param the plugin does not
    // have — a raw-ParamId-shaped target that must never bind.
    let ghost_capability = add_plugin_param(&mut c, processor_id, "phantom", 99);

    let rev = c.live_revision();
    let (adapter, instances) = rec_host();
    let mut eng = new_engine();
    eng.set_processor_host(Box::new(adapter));

    let p1 = eng
        .prepare(
            &request(1, rev),
            c.live(),
            rev,
            deps_default(c.live(), &media),
        )
        .unwrap()
        .expect_built();
    eng.publish(p1, c.live(), rev).unwrap();
    eng.run(1, PumpPolicy::Every(1)).unwrap();

    let mut dispatch =
        RoutingControlDispatch::attach(&mut eng, 1, c.live(), &catalog(processor_id)).unwrap();
    let map_generation = eng.source_map().map(|m| m.generation);

    // Stage-1 fails closed: unresolved binding and foreign capability
    // have no semantic binding — never a numeric guess.
    let report = dispatch.report().unwrap();
    assert!(
        report.unbound.contains_key(&ghost_capability),
        "param-99 capability must not bind: {report:?}"
    );
    assert!(dispatch.binding(ghost_capability).is_none());

    // Stage-1 records the *authored* claim (param 99); stage-2's
    // live-catalog verification is what fails closed — no runtime
    // binding, `Unbound`, zero delivery.
    let evidence = binding_evidence(
        c.live(),
        &dispatch,
        map_generation,
        active_generation(&eng),
        ghost_capability,
    )
    .unwrap();
    assert_eq!(
        evidence.semantic.as_ref().map(|s| s.param_id),
        Some(ParamId(99)),
        "stage-1 names the authored param id only"
    );
    assert!(evidence.runtime.is_none());
    assert_eq!(evidence.delivery(), HostParamDelivery::Unbound);

    let outcome = dispatch.fast_control(
        c.live(),
        fast_write(ghost_capability, 300, 0.9, rev),
        active_generation(&eng),
    );
    assert!(
        matches!(
            outcome,
            FastControlOutcome::Blocked(
                FastControlBlockKind::UnboundTarget | FastControlBlockKind::Lowering
            )
        ),
        "phantom capability must never deliver: {outcome:?}"
    );

    // A target id that does not exist is a typed `NotFound`, not a
    // delivery.
    let ghost = ParameterTargetId::new(0xDEAD);
    assert!(binding_evidence(c.live(), &dispatch, map_generation, None, ghost).is_err());
    let blocked = dispatch.fast_control(c.live(), fast_write(ghost, 300, 0.5, rev), None);
    assert!(matches!(
        blocked,
        FastControlOutcome::Blocked(
            FastControlBlockKind::UnboundTarget | FastControlBlockKind::Lowering
        ) | FastControlOutcome::Queued { .. }
    ));

    // The bound target still delivers — proving the rejects above are
    // binding-scoped, not a dead surface.
    let delivered = dispatch.fast_control(
        c.live(),
        fast_write(bound, 300, 0.8, rev),
        active_generation(&eng),
    );
    assert_eq!(delivered, FastControlOutcome::Delivered);
    eng.run(2, PumpPolicy::Every(1)).unwrap();
    eng.collect();
    let log = instances.lock().unwrap()[0].lock().unwrap().clone();
    assert_eq!(log.len(), 1, "only the bound target delivered: {log:?}");
    assert_eq!(log[0].param_id, 7);
    assert!((log[0].value - 0.8).abs() < 1e-9, "{log:?}");
}

/// CTL-02-ACC-03 boundary pin: the node's *unstamped*
/// `PluginNodeControl::install_plan` is the documented legacy seam —
/// a plan carrying bare `ParamValue` events that never passed through
/// `ParamTargetTable`/`ParameterTargetId` is adopted unchecked, and
/// every raw `ParamId` reaches the plugin, including ids the plugin
/// never enumerated. This is upstream's deliberate legacy semantic
/// ("legacy/unstamped planは従来semanticどおり無検査で通す"), not a
/// supported delivery path: every synvelis mint site goes through
/// [`crate::ParamDispatch`], which only emits `ParamValue` for
/// `resolve_write`-bound targets and routes capability-stamped plans
/// through `validate_plan`/`install_validated_plan`. The test exists
/// so a future caller cannot mistake the escape hatch for a param-write
/// API — if param writes ever flow through it, nothing downstream
/// will stop them. The only gate the seam still applies is transport
/// state: plan events fire on `Playing` spans only, which is why the
/// production path stages `Play` before the install.
#[test]
fn unstamped_install_plan_delivers_unvalidated_param_ids() {
    let root = scratch("raw-plan");
    let (mut c, media, processor_id, _strip) = plugin_project(&root);
    let _bound = add_plugin_param(&mut c, processor_id, "gain", 7);
    let rev = c.live_revision();
    let (adapter, instances) = rec_host();
    let mut eng = new_engine();
    eng.set_processor_host(Box::new(adapter));

    let p1 = eng
        .prepare(
            &request(1, rev),
            c.live(),
            rev,
            deps_default(c.live(), &media),
        )
        .unwrap()
        .expect_built();
    eng.publish(p1, c.live(), rev).unwrap();
    eng.run(1, PumpPolicy::Every(1)).unwrap();
    assert_eq!(active_generation(&eng), Some(1));

    // Consumer-side direct injection — the only seam that bypasses
    // ParamDispatch entirely. `Play` is staged first for the same
    // reason `ParamDispatch::dispatch` stages it: plan events only
    // fire on `Playing` spans. Param 7 is enumerated; param 99 is a
    // bare raw id the plugin never declared.
    let mut control = eng
        .take_processor_control(1, processor_id)
        .expect("generation-1 processor control");
    control.control.request(TransportCommand::Play, 0).unwrap();
    let mut builder = control.control.plan_builder(PlanGeneration::new(1));
    for (param_id, value, seq) in [(7_u32, 0.9_f64, 0_u64), (99, 0.5, 1)] {
        builder
            .event(
                MediaTime::new(300, frame_base()),
                seq,
                EventKind::ParamValue(ParamEvent {
                    param_id: ParamId(param_id),
                    value: ParamValue::new(value).unwrap(),
                }),
            )
            .unwrap();
    }
    control
        .control
        .install_plan(Arc::new(builder.build()), 0)
        .unwrap();

    eng.run(2, PumpPolicy::Every(1)).unwrap();
    eng.collect();
    let log = instances.lock().unwrap()[0].lock().unwrap().clone();
    // Both bare ids landed — the unstamped seam performs no
    // target/capability/token check at all.
    assert!(
        log.iter()
            .any(|d| d.param_id == 7 && (d.value - 0.9).abs() < 1e-9),
        "enumerated raw id must deliver through the escape hatch: {log:?}"
    );
    assert!(
        log.iter()
            .any(|d| d.param_id == 99 && (d.value - 0.5).abs() < 1e-9),
        "unenumerated raw id must deliver through the escape hatch: {log:?}"
    );
}
